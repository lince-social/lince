//! Normalize at declared precision boundaries. Decimal quantization applies
//! the ratio first and rounds once, including for tiny exponential inputs.
use super::{DecimalValue, Domain, Rounding, Value, json, numeric};
use num_bigint::{BigInt, Sign};

impl Domain {
    /// Convert outputs of a strictly numerical runtime to their declared
    /// wire types. Never round a fractional class index or recover integers
    /// beyond the contiguous exact range of the runtime.
    pub fn numeric_output(&self, n: f64) -> Result<Value, String> {
        if !n.is_finite() {
            return Err("Non-finite numeric result".into());
        }
        let mut x = match self {
            Self::Number { .. } | Self::Real32 { .. } => json!(n),
            Self::Integer { .. } | Self::Unsigned { .. }
                if n.fract() == 0. && n.abs() <= (1u64 << 53) as f64 => json!(n as i64),
            _ => return Err("Choose an explicit output decoder".into()),
        };
        self.normalize(&mut x)?;
        Ok(x)
    }

    pub(in crate::geist) fn normalize(&self, value: &mut Value) -> Result<(), String> {
        if !self.accepts(value) {
            return Err("Value outside the declared domain".into());
        }
        self.precision(value)
    }

    fn precision(&self, value: &mut Value) -> Result<(), String> {
        match self {
            Self::Real32 { .. } => {
                let n = numeric(value)?;
                let v = n as f32;
                if !v.is_finite() || (v == 0. && n != 0.) {
                    return Err("Value outside the finite binary32 range".into());
                }
                *value = json!(f64::from(v));
            }
            Self::List { element,.. } | Self::Tensor { element,.. } => {
                if let Some(items) = value.as_array_mut() {
                    for item in items { element.precision(item)?; }
                }
            }
            Self::Nullable(inner) if !value.is_null() => inner.precision(value)?,
            Self::Variant(fields) | Self::Object(fields) => {
                if let Some(object) = value.as_object_mut() {
                    for (key,v) in object {
                        fields.get(key).ok_or("Field unavailable")?.precision(v)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub(super) fn decimal(
    v: &Value, numerator: i64, denominator: i64, scale: u8, rounding: Option<Rounding>,
) -> Result<DecimalValue, String> {
    if denominator == 0 || scale > 18 {
        return Err("Choose a nonzero denominator and scale from 0 to 18".into());
    }
    let x = match v {
        Value::String(text) => {
            let n = DecimalValue::parse_inferred(text).map_err(|e|e.to_string())?;
            if n.canonical() != *text { return Err("Use canonical decimal text".into()); }
            n
        }
        Value::Number(n) => {
            if let Some(i) = n.as_i64() { DecimalValue::from_integer(i.into()) }
            else if let Some(i) = n.as_u64() { DecimalValue::from_integer(i.into()) }
            else {
                // The shortest round-trip decimal spelling, expanded before
                // conversion. Rust Display writes the leading fractional zeros.
                let text = numeric(v)?.to_string();
                let Ok(n) = DecimalValue::parse_inferred(&text) else {
                    return wide(&text,numerator,denominator,scale,rounding);
                };
                n
            }
        }
        _ => serde_json::from_value(v.clone()).map_err(|e|e.to_string())?,
    };
    if let Some(q) = x.mul_ratio(numerator.into(), denominator.into(), scale,
        rounding.unwrap_or(Rounding::HalfEven)) {
        if !q.exact && rounding.is_none() { return Err("Select a rounding policy".into()); }
        return Ok(q.value);
    }
    wide(&x.canonical(),numerator,denominator,scale,rounding)
}

/// Bounded slow path when the multiplication exceeds i128 before division
/// or the incoming real has more than 18 fractional places. Only internal
/// renderings of a finite f64 or canonical DecimalValue reach this point.
fn wide(
    text:&str, numerator:i64, denominator:i64, scale:u8, rounding:Option<Rounding>,
) -> Result<DecimalValue,String> {
    let places = text.split_once('.').map_or(0,|(_,f)|f.len());
    let digits = text.replace('.', "");
    let x = digits.parse::<BigInt>().map_err(|_| "Invalid decimal")?;
    let mut a = x * numerator * BigInt::from(10u8).pow(u32::from(scale));
    let mut b = BigInt::from(denominator) * BigInt::from(10u8).pow(places as u32);
    if b.sign() == Sign::Minus { a = -a; b = -b; }
    let mut q = &a / &b;
    let r = &a % &b;
    if r.sign() != Sign::NoSign {
        let twice = r.magnitude() << 1usize;
        let cmp = twice.cmp(b.magnitude());
        let increment = match rounding.ok_or("Select a rounding policy")? {
            Rounding::TowardZero => false,
            Rounding::AwayFromZero => true,
            Rounding::HalfUp => !cmp.is_lt(),
            Rounding::HalfEven => cmp.is_gt() || (cmp.is_eq() && q.magnitude().bit(0)),
        };
        if increment {
            q += if a.sign() == Sign::Minus { -1i32 } else { 1i32 };
        }
    }
    let mantissa = i128::try_from(q).map_err(|_| "Decimal conversion overflow")?;
    DecimalValue::from_mantissa(scale, mantissa).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::direct_domain;

    #[test]
    fn finite_width_and_choice_connections_are_explicit() {
        let real32 = Domain::Real32 { min:-2.,max:2. };
        let number = Domain::Number { min:-2.,max:2.,unit:"1".into() };
        assert!(!direct_domain(&number,&real32,Some("1")));
        assert_eq!(real32.numeric_output(0.2).unwrap(),json!(f64::from(0.2f32)));
        assert!(real32.numeric_output(1e-300).is_err());
        let int = Domain::Unsigned { min:0,max:5 };
        assert_eq!(int.numeric_output(2.).unwrap(),json!(2));
        assert!(int.numeric_output(2.1).is_err());
        assert!(!direct_domain(&Domain::Choice(vec![json!("2")]),&int,None));
        assert!(!direct_domain(&Domain::Choice(vec![json!(true)]),&Domain::Text{bytes:4},None));
    }

    #[test]
    fn decimal_scale_is_applied_once_after_the_ratio() {
        assert_eq!(decimal(&json!(1e-12),1,1,12,None).unwrap().mantissa(),1);
        assert!(decimal(&json!(1e-23),1,1,18,None).is_err());
        assert_eq!(decimal(&json!(-1e-23),1,1,18,Some(Rounding::AwayFromZero)).unwrap().mantissa(),-1);
        assert_eq!(decimal(&json!(5e-19),1,1,18,Some(Rounding::HalfEven)).unwrap().mantissa(),0);
        assert_eq!(decimal(&json!(5e-19),1,1,18,Some(Rounding::HalfUp)).unwrap().mantissa(),1);
        assert_eq!(decimal(&json!(u64::MAX),1,1,0,None).unwrap().mantissa(),i128::from(u64::MAX));
        let max = DecimalValue::from_integer(i128::MAX);
        assert_eq!(decimal(&json!(max),3,3,0,None).unwrap(),max);
        assert!(decimal(&json!(max),2,1,0,None).is_err());
    }
}

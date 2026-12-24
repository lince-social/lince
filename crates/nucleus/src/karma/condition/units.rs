use super::{BinOp, Condition, Expr, TokenKey, UnOp};
use std::collections::BTreeMap;

type Powers = BTreeMap<String, i32>;

#[derive(Default)]
struct Quantity {
    literal: bool,
    powers: Powers,
}

impl Quantity {
    fn measured(unit: Option<String>) -> Self {
        Self { literal:false, powers:unit.into_iter().map(|u|(u,1)).collect() }
    }

    fn like(self, rhs: Self) -> Result<Self,String> {
        if self.literal { return Ok(rhs); }
        if rhs.literal || self.powers==rhs.powers { return Ok(self); }
        Err("Convert the readings to the same unit before adding or comparing them".into())
    }

    fn product(mut self, rhs: Self, divide: bool) -> Self {
        self.literal &= rhs.literal;
        for (unit,n) in rhs.powers {
            *self.powers.entry(unit).or_default() += if divide { -n } else { n };
        }
        self.powers.retain(|_,n|*n!=0);
        self
    }
}

fn infer(e:&Expr, units:&impl Fn(&TokenKey)->Option<String>) -> Result<Quantity,String> {
    match e {
        Expr::Num(_) => Ok(Quantity { literal:true, ..Default::default() }),
        Expr::Dur(_) => Ok(Quantity::measured(Some("seconds".into()))),
        Expr::Text(_) => Err("Text is not a numerical projection".into()),
        Expr::Ref(_) | Expr::Fn(..) => {
            let keys = e.tokens();
            let [key] = keys.as_slice() else {return Err("Choose one declared reading per operand".into())};
            Ok(Quantity::measured(units(key)))
        }
        Expr::Unary(op,x) => {
            let x = infer(x,units)?;
            Ok(if *op == UnOp::Not { Quantity::default() } else { x })
        }
        Expr::Bin(op,a,b) => {
            let a=infer(a,units)?;
            let b=infer(b,units)?;
            match op {
                BinOp::Add|BinOp::Sub|BinOp::Rem => a.like(b),
                BinOp::Mul|BinOp::Div => Ok(a.product(b,*op==BinOp::Div)),
                BinOp::And|BinOp::Or => Ok(Quantity::default()),
                _ => { a.like(b)?; Ok(Quantity::default()) }
            }
        }
    }
}

impl Condition {
    pub fn check_projection_units(&self, unit:impl Fn(&TokenKey)->Option<String>,
        destination: Option<Option<String>>) -> Result<(),String> {
        let result = infer(&self.0.expr,&unit)?;
        if let Some(to)=destination {
            result.like(Quantity::measured(to))
                .map_err(|_| "The Condition result and Carry destination use different units")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn constants_inherit_dimensions_and_comparisons_produce_counts() {
    let allows=|s:&str, target:Option<&str>| {
        let condition=Condition::parse(s).unwrap();
        condition.check_projection_units(|token| match token.slug.as_str() {
            "x" => Some("metres".into()), "t" => Some("seconds".into()), _ => None,
        },Some(target.map(str::to_owned))).is_ok()
    };
    assert!(allows("query_geist(@x) * 2 + 1",Some("metres")));
    assert!(allows("query_geist(@x) > 0.8",None));
    assert!(allows("query_geist(@x) / signal(@x)",None));
    assert!(!allows("query_geist(@x) > signal(@t)",None));
    assert!(!allows("query_geist(@x) + signal(@t)",Some("metres")));
    assert!(!allows("query_geist(@x) > 0.8",Some("metres")));
    assert!(!allows("query_geist(@x)",Some("seconds")));
}

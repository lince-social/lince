pub const METHOD: &str = "study.planet_position/1";
use crate::study_input::*;
use sha2::{Digest, Sha256};
// Horizons geometric vectors, Earth–Moon barycenter relative to the solar system
// barycenter, ICRF axes, km. Julian dates 2451545, 2451546, 2451547 TDB.
// https://ssd.jpl.nasa.gov/planets/eph_export.html gives the scale of the
// DE440/DE441 difference. Use it as an engineering check on the EMB vectors.
const RESIDUAL_LIMIT_KM: f64 = 0.001;
const HORIZONS: [[f64; 3]; 3] = [
    [-27570283.69509406, 132358140.3881496, 57417728.59655909],
    [-30138768.89578947, 131902234.6015298, 57220057.81957312],
    [-32698203.92956006, 131405153.0088336, 57004535.14981357],
];
const SHA256: [u8; 32] = [
    0xc1, 0xc7, 0xfe, 0xea, 0xb8, 0x82, 0x26, 0x3f, 0xc4, 0x93, 0xa9, 0xd5, 0xa5, 0xb2, 0xdd, 0xd7,
    0x1b, 0x54, 0x82, 0x6c, 0xdf, 0x65, 0xd8, 0xd1, 0x7a, 0x76, 0x12, 0x6b, 0x26, 0x0a, 0x49, 0xf2,
];
fn raw<const N: usize>(s: &[u8], at: usize) -> Result<[u8; N], String> {
    s.get(at..)
        .and_then(|r| r.get(..N))
        .ok_or("truncated SPK")?
        .try_into()
        .map_err(|_| "invalid SPK record".into())
}
fn int(s: &[u8], at: usize) -> Result<usize, String> {
    Ok(u32::from_le_bytes(raw(s, at)?) as usize)
}
fn float(s: &[u8], at: usize) -> Result<f64, String> {
    let v = f64::from_le_bytes(raw(s, at)?);
    if v.is_finite() {
        Ok(v)
    } else {
        Err("nonfinite SPK value".into())
    }
}
fn natural(v: f64, cap: usize) -> Result<usize, String> {
    if v < 0. || v > cap as f64 || v.fract() != 0. {
        return Err("invalid SPK directory index".into());
    }
    Ok(v as usize)
}
fn cheb(data: &[u8], et: f64) -> Result<[f64; 3], String> {
    let tail = data
        .len()
        .checked_sub(32)
        .ok_or("missing SPK type-2 directory")?;
    let start = float(data, tail)?;
    let span = float(data, tail + 8)?;
    let words = natural(float(data, tail + 16)?, 1024)?;
    let records = natural(float(data, tail + 24)?, data.len() / 8)?;
    if span <= 0.
        || records == 0
        || words < 5
        || (words - 2) % 3 != 0
        || records.checked_mul(words * 8) != Some(tail)
        || et < start
        || et > start + span * records as f64
    {
        return Err("invalid type-2 segment or uncovered epoch".into());
    }
    let idx = (((et - start) / span).floor() as usize).min(records - 1);
    let record = &data[idx * words * 8..(idx + 1) * words * 8];
    let mid = float(record, 0)?;
    let radius = float(record, 8)?;
    let x = (et - mid) / radius;
    if radius <= 0. || x.abs() > 1.0000000001 {
        return Err("epoch outside Chebyshev record".into());
    }
    let count = (words - 2) / 3;
    let mut xyz = [0.; 3];
    for (axis, v) in xyz.iter_mut().enumerate() {
        let base = 16 + axis * count * 8;
        let (mut b1, mut b2) = (0., 0.);
        for j in (1..count).rev() {
            let b = 2. * x * b1 - b2 + float(record, base + 8 * j)?;
            b2 = b1;
            b1 = b;
        }
        *v = x * b1 - b2 + float(record, base)?;
    }
    Ok(xyz)
}
fn position(bytes: &[u8], et: f64) -> Result<[f64; 3], String> {
    if bytes.get(..8) != Some(&b"DAF/SPK "[..])
        || bytes.get(88..96) != Some(&b"LTL-IEEE"[..])
        || int(bytes, 8)? != 2
        || int(bytes, 12)? != 6
    {
        return Err("expected little-endian DAF/SPK ND=2 NI=6".into());
    }
    let mut record = int(bytes, 76)?;
    let mut found = None;
    let mut visits = 0;
    while record != 0 {
        visits += 1;
        if visits > 256 || record > bytes.len() / 1024 {
            return Err("invalid summary chain".into());
        }
        let at = (record - 1) * 1024;
        let next = natural(float(bytes, at)?, bytes.len() / 1024)?;
        let n = natural(float(bytes, at + 16)?, 25)?;
        for i in 0..n {
            let p = at + 24 + 40 * i;
            if int(bytes, p + 16)? == 3
                && int(bytes, p + 20)? == 0
                && int(bytes, p + 24)? == 1
                && int(bytes, p + 28)? == 2
                && (float(bytes, p)?..=float(bytes, p + 8)?).contains(&et)
            {
                let first = int(bytes, p + 32)?;
                let last = int(bytes, p + 36)?;
                if first == 0 || first > last || last > bytes.len() / 8 {
                    return Err("invalid SPK word address".into());
                }
                found = Some(&bytes[(first - 1) * 8..last * 8]);
            }
        }
        record = next;
    }
    cheb(
        found.ok_or("no EMB/SSB J2000 type-2 segment at this epoch")?,
        et,
    )
}
pub fn run(bytes: &[u8], params: &[u8]) -> Answer {
    if bytes.len() != 32_726_016 || Sha256::digest(bytes)[..] != SHA256[..] {
        return Err("optional kernel does not match DE440s SHA-256 revision".into());
    }
    let [scale, t] = fields(params)?;
    let us = t
        .trim()
        .parse::<i64>()
        .map_err(|_| "expected integer microseconds since J2000 noon in the selected scale")?;
    let seconds = us as f64 * 1e-6;
    let et = match scale.trim() {
        "TDB" => seconds,
        "TAI" => {
            // TT-TAI is fixed; low-order TDB-TT conversion is bounded to this three-epoch window.
            let tt = seconds + 32.184;
            let g = (357.53 + 0.9856003 * tt / 86400.).to_radians();
            tt + 0.001657 * g.sin() + 0.000022 * (2. * g).sin()
        }
        _ => return Err("supported epoch scales: TDB or TAI".into()),
    };
    if !(0.0..=172800.).contains(&et) {
        return Err("outside the reviewed 2000 Jan 1 noon – Jan 3 noon TDB interval".into());
    }
    let coords = position(bytes, et)?;
    let mut out = format!(
        "Earth–Moon barycentre (3) about SSB (0), ICRF axes · DE440s\n{et:.6} TDB s past J2000 · X {:.6} Y {:.6} Z {:.6} km\nHorizons DE441 geometric vector residual · 0.001 km comparison limit",
        coords[0], coords[1], coords[2]
    );
    for (i, reference) in HORIZONS.iter().enumerate() {
        let xyz = position(bytes, i as f64 * 86400.)?;
        let residual = (0..3)
            .map(|k| (xyz[k] - reference[k]).powi(2))
            .sum::<f64>()
            .sqrt();
        let verdict = if residual <= RESIDUAL_LIMIT_KM {
            "within limit"
        } else {
            "outside limit"
        };
        out += &format!("\nJD {} TDB · {residual:.10} km · {verdict}", 2451545 + i);
    }
    out += "\nResiduals compare ephemeris solutions. Physical position uncertainty is not supplied by this kernel. Approximate TAI conversion also contributes timing error.";
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_type_two_segment_includes_both_endpoints() {
        // DAF file, summary, name and data records. Word addresses are
        // one-based. Two 8 s records describe (t, 2t+1, t²) in km.
        let mut kernel = [0u8; 4096];
        kernel[..8].copy_from_slice(b"DAF/SPK ");
        kernel[88..96].copy_from_slice(b"LTL-IEEE");
        let summary = 1024 + 24;
        for (at, value) in [
            (8, 2u32),
            (12, 6),
            (76, 2),
            (80, 2),
            (84, 411),
            (summary + 16, 3),
            (summary + 20, 0),
            (summary + 24, 1),
            (summary + 28, 2),
            (summary + 32, 385),
            (summary + 36, 410),
        ] {
            kernel[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        kernel[1040..1048].copy_from_slice(&1_f64.to_le_bytes());
        kernel[summary..summary + 8].copy_from_slice(&(-8_f64).to_le_bytes());
        kernel[summary + 8..summary + 16].copy_from_slice(&8_f64.to_le_bytes());
        let data = [
            -4_f64, 4., -4., 4., 0., -7., 8., 0., 24., -32., 8., 4., 4., 4., 4., 0., 9., 8., 0.,
            24., 32., 8., -8., 8., 11., 2.,
        ];
        for (dst, value) in kernel[3072..].chunks_exact_mut(8).zip(data) {
            dst.copy_from_slice(&value.to_le_bytes());
        }
        for t in [-8., -4., 0., 4., 8.] {
            assert_eq!(position(&kernel, t).unwrap(), [t, 2. * t + 1., t * t]);
        }
        for t in [-8.000001, 8.000001] {
            assert!(position(&kernel, t).is_err());
            assert!(cheb(&kernel[3072..410 * 8], t).is_err());
        }
        // Synthetic input cannot bypass the production kernel pin.
        assert!(run(&kernel, b"[]").unwrap_err().contains("SHA-256"));
    }
}

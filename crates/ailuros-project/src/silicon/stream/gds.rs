//! Deterministic GDSII stream subset. A single rectangular BOUNDARY
//! per shape, and SREF with an orthogonal transform for each placement.
use super::*;
const STAMP: [u8; 24] = [
    7, 208, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 7, 208, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0,
];
fn record(v: &mut Vec<u8>, tag: u16, data: &[u8]) {
    let n = data.len() + data.len() % 2;
    v.extend_from_slice(&((n + 4) as u16).to_be_bytes());
    v.extend_from_slice(&tag.to_be_bytes());
    v.extend_from_slice(data);
    if n != data.len() {
        v.push(0)
    }
}
fn real(mut value: f64) -> [u8; 8] {
    if value == 0. {
        return [0; 8];
    }
    let mut e = 64u8;
    while value >= 1. {
        value /= 16.;
        e += 1
    }
    while value < 0.0625 {
        value *= 16.;
        e -= 1
    }
    let mut data = ((value * (1u64 << 56) as f64).round() as u64).to_be_bytes();
    data[0] = e;
    data
}
fn coordinates(v: &mut Vec<u8>, points: &[XY]) {
    let data = points
        .iter()
        .flatten()
        .flat_map(|n| n.to_be_bytes())
        .collect::<Vec<_>>();
    record(v, 0x1003, &data)
}
pub(super) fn write(a: &Artwork) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    record(&mut out, 0x0002, &600u16.to_be_bytes());
    record(&mut out, 0x0102, &STAMP);
    record(&mut out, 0x0206, b"Lince");
    record(&mut out, 0x0305, &[real(1e-3), real(1e-9)].concat());
    for (id, cell) in &a.0 {
        if id.len() > 32 {
            return Err(format!(
                "Use a GDSII structure name of at most 32 bytes for {id}."
            ));
        }
        record(&mut out, 0x0502, &STAMP);
        record(&mut out, 0x0606, id.as_bytes());
        for p in &cell.instances {
            record(&mut out, 0x0a00, &[]);
            record(&mut out, 0x1206, p.name.as_bytes());
            record(&mut out, 0x1a01, &[if p.reflect { 0x80 } else { 0 }, 0]);
            record(&mut out, 0x1c05, &real(90. * f64::from(p.quarter)));
            coordinates(&mut out, &[p.at]);
            record(&mut out, 0x1100, &[]);
        }
        for b in &cell.shapes {
            record(&mut out, 0x0800, &[]);
            record(&mut out, 0x0d02, &b.layer.to_be_bytes());
            record(&mut out, 0x0e02, &b.datatype.to_be_bytes());
            let [x, y] = b.rect.lo;
            let [r, t] = b.rect.hi;
            coordinates(&mut out, &[[x, y], [r, y], [r, t], [x, t], [x, y]]);
            record(&mut out, 0x1100, &[]);
        }
        record(&mut out, 0x0700, &[]);
        if out.len() > MAX - 4 {
            return Err("GDSII stream exceeds 64 MiB.".into());
        }
    }
    record(&mut out, 0x0400, &[]);
    Ok(out)
}
fn number(bytes: &[u8]) -> Result<f64, String> {
    let b: [u8; 8] = bytes.try_into().map_err(|_| "Truncated GDSII real.")?;
    let exp = i32::from(b[0] & 127) - 64;
    let mantissa = u64::from_be_bytes(b) & ((1u64 << 56) - 1);
    if b[0] & 128 != 0 || (b != [0; 8] && mantissa < (1u64 << 52)) {
        return Err("Invalid nonnegative GDSII real.".into());
    }
    Ok((mantissa as f64) / (1u64 << 56) as f64 * 16f64.powi(exp))
}
impl<'a> Reader<'a> {
    fn gds(&mut self, expected: u16) -> Result<&'a [u8], String> {
        let hdr = self.take(4)?;
        let len = u16::from_be_bytes([hdr[0], hdr[1]]);
        if len < 4 || len % 2 != 0 || u16::from_be_bytes([hdr[2], hdr[3]]) != expected {
            return Err(format!("Expected GDSII record {expected:04x}."));
        }
        self.take(usize::from(len - 4))
    }
    fn exact(&mut self, tag: u16, n: usize) -> Result<&'a [u8], String> {
        let bytes = self.gds(tag)?;
        if bytes.len() != n {
            return Err(format!("Invalid GDSII length at {tag:04x}."));
        }
        Ok(bytes)
    }
    fn int(&mut self, tag: u16) -> Result<u16, String> {
        let v = self.exact(tag, 2)?;
        Ok(u16::from_be_bytes([v[0], v[1]]))
    }
    fn id(&mut self, tag: u16) -> Result<String, String> {
        let bytes = self.gds(tag)?;
        let name = std::str::from_utf8(bytes.strip_suffix(&[0]).unwrap_or(bytes))
            .map_err(|e| e.to_string())?;
        if !technology::token(name) || name.len() > 32 {
            return Err("Invalid GDSII name.".into());
        }
        Ok(name.into())
    }
    fn xy_gds(&mut self, n: usize) -> Result<Vec<XY>, String> {
        let data = self.exact(0x1003, n * 8)?;
        Ok(data
            .chunks_exact(8)
            .map(|row| {
                [0, 4].map(|i| u32::from_be_bytes([row[i], row[i + 1], row[i + 2], row[i + 3]]))
            })
            .collect())
    }
}
pub(super) fn read(bytes: &[u8]) -> Result<Artwork, String> {
    let mut r = Reader(bytes);
    if r.int(0x0002)? != 600 {
        return Err("Expected GDSII version 600.".into());
    }
    r.exact(0x0102, 24)?;
    r.id(0x0206)?;
    let units = r.exact(0x0305, 16)?;
    if (number(&units[..8])? - 1e-3).abs() > 1e-15 || (number(&units[8..])? - 1e-9).abs() > 1e-21 {
        return Err("GDSII units differ from one nm.".into());
    }
    let mut design = Artwork::default();
    let mut count = 0;
    while r.0.get(2) == Some(&5) {
        r.exact(0x0502, 24)?;
        let name = r.id(0x0606)?;
        let mut cell = Cell::default();
        while r.0.get(2) != Some(&7) {
            count += 1;
            if count > 150000 {
                return Err("Too many GDSII objects.".into());
            }
            match r.0.get(2) {
                Some(10) => {
                    r.exact(0x0a00, 0)?;
                    let name = r.id(0x1206)?;
                    let reflect = match r.int(0x1a01)? {
                        0 => false,
                        0x8000 => true,
                        _ => return Err("Unsupported reference transform.".into()),
                    };
                    let angle = number(r.exact(0x1c05, 8)?)?;
                    let quarter = (0u8..4)
                        .find(|i| f64::from(*i) * 90. == angle)
                        .ok_or("Non-orthogonal reference.")?;
                    let at = r.xy_gds(1)?[0];
                    cell.instances.push(Placement {
                        name,
                        at,
                        quarter,
                        reflect,
                    })
                }
                Some(8) => {
                    r.exact(0x0800, 0)?;
                    let layer = r.int(0x0d02)?;
                    let datatype = r.int(0x0e02)?;
                    let pts = r.xy_gds(5)?;
                    let [x, y] = pts[0];
                    let [right, top] = pts[2];
                    if pts[4] != pts[0] || pts[1] != [right, y] || pts[3] != [x, top] {
                        return Err("Boundary is not the emitted rectangle.".into());
                    }
                    cell.shapes.push(BoxRecord {
                        layer,
                        datatype,
                        rect: Rect {
                            lo: pts[0],
                            hi: pts[2],
                        },
                    });
                }
                _ => return Err("Unsupported GDSII element.".into()),
            }
            r.exact(0x1100, 0)?;
        }
        r.exact(0x0700, 0)?;
        if design.0.len() >= 256 || design.0.insert(name, cell).is_some() {
            return Err("Duplicate or excess GDSII structures.".into());
        }
    }
    r.exact(0x0400, 0)?;
    if !r.0.is_empty() {
        return Err("Unexpected bytes after ENDLIB.".into());
    }
    Ok(design)
}

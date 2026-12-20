//! SEMI P39 subset. Explicit cell names, all coordinates absolute, no
//! repetitions or compression. Geometry is in integer nm throughout.
use super::*;
const START: &[u8] = b"%SEMI-OASIS\r\n\x01\x031.0";
fn uint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 128 {
        out.push(128 | (v as u8 & 127));
        v >>= 7
    }
    out.push(v as u8)
}
fn name(out: &mut Vec<u8>, n: &str) {
    uint(out, n.len() as u32);
    out.extend_from_slice(n.as_bytes())
}
fn xy(out: &mut Vec<u8>, v: XY) {
    for n in v {
        uint(out, n << 1)
    }
}
pub(super) fn write(a: &Artwork) -> Result<Vec<u8>, String> {
    let mut out = START.to_vec();
    out.push(0);
    uint(&mut out, 1000);
    // Six unrestricted name tables with no index. Offsets are here.
    out.extend_from_slice(&[0; 13]);
    for (id, cell) in &a.0 {
        out.push(14);
        name(&mut out, id);
        out.push(15);
        for p in &cell.instances {
            out.extend_from_slice(&[17, 0xb0 | p.quarter << 1 | u8::from(p.reflect)]);
            name(&mut out, &p.name);
            xy(&mut out, p.at);
        }
        for r in &cell.shapes {
            out.extend_from_slice(&[20, 0x7b]);
            uint(&mut out, u32::from(r.layer));
            uint(&mut out, u32::from(r.datatype));
            for n in r.rect.span() {
                uint(&mut out, n)
            }
            xy(&mut out, r.rect.lo);
        }
        if out.len() > MAX - 256 {
            return Err("OASIS stream exceeds 64 MiB.".into());
        }
    }
    out.push(2);
    uint(&mut out, 252);
    out.extend_from_slice(&[0; 253]);
    Ok(out)
}
impl Reader<'_> {
    fn uint(&mut self) -> Result<u32, String> {
        let mut n = 0;
        for i in 0..5 {
            let v = self.byte()?;
            if (i == 4 && v > 15) || (i > 0 && v == 0) {
                return Err("Invalid unsigned OASIS integer.".into());
            }
            n |= u32::from(v & 127) << (7 * i);
            if v & 128 == 0 {
                return Ok(n);
            }
        }
        Err("Overlong OASIS integer.".into())
    }
    fn nstring(&mut self) -> Result<String, String> {
        let len = self.uint()?;
        if !(1..=96).contains(&len) {
            return Err("Invalid artwork name length.".into());
        }
        let v = std::str::from_utf8(self.take(len as usize)?).map_err(|e| e.to_string())?;
        if !technology::token(v) {
            return Err("Invalid cell name.".into());
        }
        Ok(v.into())
    }
    fn xy_oas(&mut self) -> Result<XY, String> {
        let v = [self.uint()?, self.uint()?];
        if v.iter().any(|k| k & 1 != 0) {
            return Err("Negative coordinate outside this die.".into());
        }
        Ok(v.map(|k| k >> 1))
    }
}
pub(super) fn read(bytes: &[u8]) -> Result<Artwork, String> {
    let mut r = Reader(bytes);
    r.expect(START)?;
    if r.uint()? != 0 || r.uint()? != 1000 {
        return Err("OASIS units differ from one nm.".into());
    }
    r.expect(&[0; 13])?;
    let mut design = Artwork::default();
    let mut count = 0;
    while r.0.first() == Some(&14) {
        r.byte()?;
        let id = r.nstring()?;
        r.expect(&[15])?;
        let mut cell = Cell::default();
        while !matches!(r.0.first(), Some(2 | 14)) {
            count += 1;
            if count > 150000 {
                return Err("Too many OASIS objects.".into());
            }
            match r.byte()? {
                17 => {
                    let info = r.byte()?;
                    if info & 0xf8 != 0xb0 {
                        return Err("Use explicit names and translations.".into());
                    }
                    cell.instances.push(Placement {
                        name: r.nstring()?,
                        at: r.xy_oas()?,
                        quarter: (info >> 1) & 3,
                        reflect: info & 1 == 1,
                    })
                }
                20 => {
                    r.expect(&[0x7b])?;
                    let layer = r
                        .uint()?
                        .try_into()
                        .map_err(|_| "OASIS layer exceeds range.")?;
                    let datatype = r
                        .uint()?
                        .try_into()
                        .map_err(|_| "OASIS datatype exceeds range.")?;
                    let span = [r.uint()?, r.uint()?];
                    let lo = r.xy_oas()?;
                    let hi = [
                        lo[0].checked_add(span[0]).ok_or("Width overflow.")?,
                        lo[1].checked_add(span[1]).ok_or("Height overflow.")?,
                    ];
                    cell.shapes.push(BoxRecord {
                        layer,
                        datatype,
                        rect: Rect { lo, hi },
                    });
                }
                other => return Err(format!("Unsupported OASIS record {other}.")),
            }
        }
        if design.0.len() >= 256 || design.0.insert(id, cell).is_some() {
            return Err("Too many or duplicate OASIS cells.".into());
        }
    }
    if r.0.len() != 256 || r.uint()? != 2 || r.uint()? != 252 {
        return Err("Invalid OASIS end record.".into());
    }
    r.expect(&[0; 253])?;
    Ok(design)
}

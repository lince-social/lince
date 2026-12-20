//! Direct writers and readback for the supported rectangular hierarchy.
//! Neither stream is an editable layout. Any conversion must compare
//! both decodes with the same verified hierarchy before it can travel.
mod gds;
mod oasis;
use super::{
    geometry::{Drawing, Rect, Shape, XY},
    layout::{Layout, wiring::Survey},
    library::Technology,
    *,
};
use crate::session::sha256_hex;
const MAX: usize = 64 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Oasis,
    Gdsii,
}
impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Oasis => "oas",
            Self::Gdsii => "gds",
        }
    }
    pub fn select(accepted: &BTreeSet<Self>, qualified: &BTreeSet<Self>) -> Result<Self, String> {
        [Self::Oasis, Self::Gdsii]
            .into_iter()
            .find(|v| accepted.contains(v) && qualified.contains(v))
            .ok_or_else(|| "Choose a common verified recipient and process format.".into())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct BoxRecord {
    layer: u16,
    datatype: u16,
    rect: Rect,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Placement {
    name: String,
    at: XY,
    quarter: u8,
    reflect: bool,
}
impl Placement {
    fn apply(&self, xy: XY) -> Result<XY, String> {
        let [x, mut y] = xy.map(i64::from);
        if self.reflect {
            y = -y
        }
        let point = match self.quarter {
            0 => [x, y],
            1 => [-y, x],
            2 => [-x, -y],
            3 => [y, -x],
            _ => return Err("Invalid quarter turn.".into()),
        };
        let coord = |i: usize| {
            u32::try_from(i64::from(self.at[i]) + point[i])
                .map_err(|_| "Negative or oversize transformed vertex.")
        };
        Ok([coord(0)?, coord(1)?])
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Cell {
    shapes: Vec<BoxRecord>,
    instances: Vec<Placement>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Artwork(BTreeMap<String, Cell>);
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Readback {
    pub format: Format,
    pub sha256: String,
    pub top: String,
    pub dbu_per_um: u32,
    pub cells: usize,
    pub references: usize,
    pub rectangles: usize,
    pub layers: BTreeSet<(u16, u16)>,
}
impl Artwork {
    pub fn from_design(
        l: &Layout,
        t: &Technology,
        masters: &BTreeMap<String, Drawing>,
        survey: &Survey,
    ) -> Result<Self, String> {
        if survey.omitted != 0 || !survey.findings.is_empty() {
            return Err("Repair geometric findings before exchanging artwork.".into());
        }
        let mut design = Self::default();
        let mut top = Cell::default();
        let draw = |s: &Shape| -> Result<BoxRecord, String> {
            let m = t
                .stack
                .layers
                .get(&s.layer)
                .ok_or_else(|| format!("Unmapped layer {}.", s.layer))?;
            s.rect.check()?;
            Ok(BoxRecord {
                layer: m.number,
                datatype: m.datatype,
                rect: s.rect,
            })
        };
        let mut expected = vec![];
        for piece in &survey.pieces {
            let shape = draw(&piece.element.shape)?;
            if piece.owner.is_none() {
                top.shapes.push(shape.clone())
            }
            expected.push(shape)
        }
        for part in l.components.values() {
            let name = &part.cell;
            if name == TOP || !technology::token(name) {
                return Err(format!("Invalid master identity {name}."));
            }
            let d = masters
                .get(name)
                .ok_or_else(|| format!("Missing {name}."))?;
            let c = d.circuit(t)?;
            if !design.0.contains_key(name) {
                let shapes = d.shapes.values().map(draw).collect::<Result<Vec<_>, _>>()?;
                design.0.insert(
                    name.clone(),
                    Cell {
                        shapes,
                        instances: vec![],
                    },
                );
            }
            let (quarter, reflect) = match part.orientation.as_str() {
                "N" => (0, false),
                "S" => (2, false),
                "E" => (3, false),
                "W" => (1, false),
                "FN" => (2, true),
                "FS" => (0, true),
                "FE" => (3, true),
                "FW" => (1, true),
                _ => return Err("Unknown cell orientation.".into()),
            };
            let at = part.at([c.width_nm, c.height_nm], [0, 0])?;
            top.instances.push(Placement {
                name: name.clone(),
                at,
                quarter,
                reflect,
            })
        }
        design.0.insert(TOP.into(), top);
        design.normalize()?;
        expected.sort();
        if design.flatten()? != expected {
            return Err("Cell transforms or top geometry differ from the verified die.".into());
        }
        Ok(design)
    }
    fn normalize(&mut self) -> Result<(), String> {
        if self.0.len() > 256 || !self.0.contains_key(TOP) {
            return Err("Missing top or oversized hierarchy.".into());
        }
        let mut count = 0;
        for (name, cell) in &mut self.0 {
            count += cell.instances.len() + cell.shapes.len();
            if count > 150000
                || !technology::token(name)
                || cell.shapes.is_empty()
                || name != TOP && !cell.instances.is_empty()
            {
                return Err(format!("Incomplete or unsupported hierarchy at {name}."));
            }
            for s in &cell.shapes {
                s.rect.check()?
            }
            cell.shapes.sort();
            cell.instances.sort();
        }
        Ok(())
    }
    fn flatten(&self) -> Result<Vec<BoxRecord>, String> {
        let top = self.0.get(TOP).ok_or("Missing top cell.")?;
        let mut out = top.shapes.clone();
        for instance in &top.instances {
            if instance.name == TOP {
                return Err("Recursive artwork.".into());
            }
            let c = self
                .0
                .get(&instance.name)
                .ok_or("Reference without master.")?;
            if out.len() + c.shapes.len() > 100000 {
                return Err("Limit expanded artwork to 100000 rectangles.".into());
            }
            for shape in &c.shapes {
                let a = instance.apply(shape.rect.lo)?;
                let b = instance.apply(shape.rect.hi)?;
                let rect = Rect {
                    lo: [0, 1].map(|i| a[i].min(b[i])),
                    hi: [0, 1].map(|i| a[i].max(b[i])),
                };
                out.push(BoxRecord {
                    rect,
                    ..shape.clone()
                });
            }
        }
        out.sort();
        Ok(out)
    }
    pub fn readback(&self, format: Format, data: &[u8]) -> Result<Readback, String> {
        if data.len() > MAX {
            return Err("Limit layout exchange to 64 MiB.".into());
        }
        let mut decoded = match format {
            Format::Oasis => oasis::read(data)?,
            Format::Gdsii => gds::read(data)?,
        };
        decoded.normalize()?;
        if decoded != *self {
            return Err("Readback differs in hierarchy, layers, placements or coordinates.".into());
        }
        let pieces = decoded.flatten()?;
        Ok(Readback {
            format,
            top: TOP.into(),
            sha256: sha256_hex(data),
            dbu_per_um: 1000,
            cells: decoded.0.len(),
            references: decoded.0[TOP].instances.len(),
            rectangles: pieces.len(),
            layers: pieces.iter().map(|s| (s.layer, s.datatype)).collect(),
        })
    }
    pub fn emit(&self, format: Format) -> Result<(Vec<u8>, Readback), String> {
        let bytes = match format {
            Format::Oasis => oasis::write(self)?,
            Format::Gdsii => gds::write(self)?,
        };
        let review = self.readback(format, &bytes)?;
        Ok((bytes, review))
    }
    pub fn compare_conversion(
        &self,
        from: Format,
        data: &[u8],
        to: Format,
        converted: &[u8],
    ) -> Result<[Readback; 2], String> {
        if from == to {
            return Err("Select two different formats for conversion review.".into());
        }
        Ok([self.readback(from, data)?, self.readback(to, converted)?])
    }
}
#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (v, tail) = self.0.split_at_checked(n).ok_or("Truncated artwork.")?;
        self.0 = tail;
        Ok(v)
    }
    fn expect(&mut self, v: &[u8]) -> Result<(), String> {
        if self.take(v.len())? != v {
            Err("Unexpected layout record.".into())
        } else {
            Ok(())
        }
    }
    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Artwork {
        let mut a = Artwork::default();
        let rect = BoxRecord {
            layer: 12,
            datatype: 6,
            rect: Rect {
                lo: [1, 2],
                hi: [21, 8],
            },
        };
        a.0.insert(
            "BUF".into(),
            Cell {
                shapes: vec![rect.clone()],
                instances: vec![],
            },
        );
        a.0.insert(
            TOP.into(),
            Cell {
                shapes: vec![rect],
                instances: (0u8..8)
                    .map(|n| Placement {
                        name: "BUF".into(),
                        at: [100 + 100 * u32::from(n), 200],
                        quarter: n % 4,
                        reflect: n > 3,
                    })
                    .collect(),
            },
        );
        a.normalize().unwrap();
        a
    }
    #[test]
    fn only_exchanges_the_same_hierarchy_contacts_and_layer_map() {
        let a = sample();
        let (gds, g) = a.emit(Format::Gdsii).unwrap();
        let (oas, o) = a.emit(Format::Oasis).unwrap();
        assert_eq!(o.references, 8);
        assert_eq!(o.rectangles, 9);
        assert_eq!(g.layers, o.layers);
        assert_eq!(
            a.compare_conversion(Format::Gdsii, &gds, Format::Oasis, &oas)
                .unwrap(),
            [g, o]
        );
        let mut changed = sample();
        changed.0.get_mut("BUF").unwrap().shapes[0].datatype += 1;
        let (wrong, _) = changed.emit(Format::Oasis).unwrap();
        assert!(
            a.compare_conversion(Format::Gdsii, &gds, Format::Oasis, &wrong)
                .is_err()
        );
        assert!(a.readback(Format::Gdsii, &gds[..gds.len() - 1]).is_err());
        assert!(a.readback(Format::Oasis, &oas[..oas.len() - 1]).is_err());
    }
    #[test]
    fn both_recipient_and_process_must_support_the_selected_format() {
        let both = BTreeSet::from([Format::Gdsii, Format::Oasis]);
        let gds = BTreeSet::from([Format::Gdsii]);
        assert_eq!(Format::select(&both, &both), Ok(Format::Oasis));
        assert_eq!(Format::select(&both, &gds), Ok(Format::Gdsii));
        assert!(Format::select(&gds, &BTreeSet::from([Format::Oasis])).is_err())
    }
}

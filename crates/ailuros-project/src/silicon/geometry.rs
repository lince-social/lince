//! A single editable cell. A terminal is a physical point, never a net
//! label on a rectangle. Connected components must be recovered from the
//! drawn material, even when the intended circuit is available.
use super::{
    library::{Material, Technology},
    models::Circuit,
    process::{Process, View},
    *,
};
pub mod check;
pub type XY = [u32; 2];
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub lo: XY,
    pub hi: XY,
}
impl Rect {
    pub fn check(&self) -> Result<(), String> {
        if (0..2).any(|i| self.lo[i] >= self.hi[i] || self.hi[i] > 1_000_000_000) {
            return Err("Use two ordered corners on a nonnegative nm grid.".into());
        }
        Ok(())
    }
    pub fn contains(&self, xy: XY) -> bool {
        (0..2).all(|i| (self.lo[i]..=self.hi[i]).contains(&xy[i]))
    }
    pub fn encloses(&self, other: &Self, border: u32) -> bool {
        (0..2).all(|i| {
            self.lo[i].saturating_add(border) <= other.lo[i]
                && other.hi[i].saturating_add(border) <= self.hi[i]
        })
    }
    pub fn centre(self) -> XY {
        [0, 1].map(|i| self.lo[i] + self.hi[i].saturating_sub(self.lo[i]) / 2)
    }
    pub fn span(self) -> XY {
        [0, 1].map(|i| self.hi[i].saturating_sub(self.lo[i]))
    }
    pub fn gap2(self, b: Self) -> u64 {
        [0, 1]
            .into_iter()
            .map(|i| {
                u64::from(
                    self.lo[i]
                        .saturating_sub(b.hi[i])
                        .max(b.lo[i].saturating_sub(self.hi[i])),
                )
                .pow(2)
            })
            .sum()
    }
    /// A shared edge conducts. A point-only contact does not.
    pub fn touches(&self, b: &Self) -> bool {
        self.gap2(*b) == 0 && (0..2).any(|i| self.lo[i].max(b.lo[i]) < self.hi[i].min(b.hi[i]))
    }
    pub fn overlaps(&self, b: &Self) -> bool {
        (0..2).all(|i| self.lo[i].max(b.lo[i]) < self.hi[i].min(b.hi[i]))
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    pub layer: String,
    pub rect: Rect,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tap {
    pub layer: String,
    pub xy: XY,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    pub cell: String,
    pub exercise_only: bool,
    pub shapes: BTreeMap<String, Shape>,
    pub terminals: BTreeMap<String, Tap>,
}
impl Drawing {
    pub fn blank(cell: &str) -> Self {
        Self {
            cell: cell.into(),
            exercise_only: false,
            shapes: BTreeMap::new(),
            terminals: BTreeMap::new(),
        }
    }
    pub fn read(s: &Session, path: &str) -> Result<Self, String> {
        let d: Self = decode(text(s, path)?.as_bytes())?;
        d.bounded()?;
        Ok(d)
    }
    fn bounded(&self) -> Result<(), String> {
        campaign::name(&self.cell)?;
        if self.shapes.len() > 2048 || self.terminals.len() > 2048 {
            return Err("Use up to 2048 shapes and 2048 terminals per small cell.".into());
        }
        for (id, shape) in &self.shapes {
            campaign::name(id)?;
            shape.rect.check()?;
            if !technology::token(&shape.layer) {
                return Err(format!("Choose a process layer at {id}."));
            }
        }
        for (id, tap) in &self.terminals {
            if id.len() > 210
                || !id.split('.').all(technology::token)
                || !technology::token(&tap.layer)
                || tap.xy.into_iter().any(|n| n > 1_000_000_000)
            {
                return Err(format!("Review terminal {id}."));
            }
        }
        Ok(())
    }
    pub fn save(&self, s: &mut Session, process: &str, key: &str) -> Result<(), String> {
        self.bounded()?;
        let path = View::Geometry.path(process, key)?;
        let edit = crate::session::Edit::Source {
            path,
            bytes: serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        };
        let preview = s.preview(&edit).map_err(|e| e.to_string())?;
        s.apply(preview).map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn circuit<'a>(&self, t: &'a Technology) -> Result<&'a Circuit, String> {
        t.models
            .circuits
            .get(&self.cell)
            .ok_or_else(|| format!("Select an authorized circuit for {}.", self.cell))
    }
    /// Lay out the intended terminals as two-layer test strips with
    /// individually removable contacts. This exercise is deliberately
    /// separate from a foundry's cell master.
    pub fn exercise(tech: &Technology, cell: &str) -> Result<Self, String> {
        let mut d = Self::blank(cell);
        d.exercise_only = true;
        let c = d.circuit(tech)?;
        let v = &tech.kit.routing.vertical;
        let h = &tech.kit.routing.horizontal;
        let cut = tech
            .stack
            .layers
            .iter()
            .find_map(|(id, l)| match &l.material {
                Material::Cut { joins, .. } if joins.contains(v) && joins.contains(h) => Some(id),
                _ => None,
            })
            .ok_or("Choose adjacent upper metal layers with a contact between them.")?;
        let mut groups = BTreeMap::<String, Vec<String>>::new();
        for (terminal, node) in c.terminals(&tech.kit) {
            groups.entry(node).or_default().push(terminal)
        }
        let grid = tech.rules.grid_nm;
        let snap = |v: u32| v.div_ceil(grid) * grid;
        let hole = snap(tech.rules.layers[cut].width_nm);
        let enc = tech.rules.layers[cut].enclosure_nm;
        let width = snap(
            (hole + enc * 2)
                .max(tech.rules.layers[h].width_nm)
                .max(tech.rules.layers[v].width_nm),
        );
        let space = tech.rules.layers[v]
            .spacing_nm
            .max(tech.rules.layers[h].spacing_nm)
            .max(tech.rules.layers[cut].spacing_nm);
        let pitch = width + space;
        if groups.len() as u64 * u64::from(pitch) > u64::from(c.height_nm) || pitch * 3 > c.width_nm
        {
            return Err(
                "Use a larger cell for the contact exercise or draw the terminals manually.".into(),
            );
        }
        for (i, (_, pins)) in groups.into_iter().enumerate() {
            let y = pitch * i as u32;
            let mut put = |id: &str, layer: &str, lo, hi| {
                d.shapes.insert(
                    format!("{id}{i}"),
                    Shape {
                        layer: layer.into(),
                        rect: Rect { lo, hi },
                    },
                );
            };
            let xmax = (c.width_nm / grid) * grid;
            put("bar", h, [0, y], [xmax, y + width]);
            put("pad", v, [0, y], [width, y + width]);
            put("contact", cut, [enc, y + enc], [enc + hole, y + enc + hole]);
            let step = ((xmax - width) / pins.len() as u32) / grid * grid;
            if step == 0 {
                return Err("Not enough room for the device contacts.".into());
            }
            for (n, pin) in pins.into_iter().enumerate() {
                let x = if n == 0 {
                    enc + hole / 2
                } else {
                    width + step * n as u32
                };
                let layer = if n == 0 { v } else { h };
                d.terminals.insert(
                    pin,
                    Tap {
                        layer: layer.clone(),
                        xy: [x / grid * grid, y + width / 2 / grid * grid],
                    },
                );
            }
        }
        d.bounded()?;
        Ok(d)
    }
}

/// A revision can select one geometry per physical master. Experimental
/// drawings outside this selection never replace a routed design.
pub fn masters(
    s: &Session,
    p: &Process,
    c: &Selection,
) -> Result<BTreeMap<String, Drawing>, String> {
    p.freeze(s, c, false)?;
    let mut drawings = BTreeMap::new();
    for k in p.selected(c)? {
        let a = &p.assets[&k];
        if a.view == View::Geometry {
            let d = Drawing::read(s, &a.member)?;
            let cell = d.cell.clone();
            if drawings.insert(cell.clone(), d).is_some() {
                return Err(format!("Choose one master for {cell}."));
            }
        }
    }
    Ok(drawings)
}

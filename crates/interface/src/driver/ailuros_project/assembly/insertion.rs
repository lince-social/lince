//! A saved board insertion starts at the offered position and finishes at
//! the nominal installed pose. Sweep every body continuously between points.
use super::{
    super::studies::{
        Field, Key,
        forms::{self, Study},
        jobs::Job,
    },
    *,
};
use lince_ecad::kicad::{board::BoardFile, finished::Finished};
use lince_world::interference::spatial;
use serde::{Deserialize, Serialize};
type V3 = [f64; 3];
const VERSION: &str = "ailuros.board-insertion/1";

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Path {
    slot: String,
    offsets: Vec<V3>,
}
impl Path {
    fn validate(&self) -> Result<(), String> {
        if !(2..=17).contains(&self.offsets.len())
            || self.offsets.last() != Some(&[0.; 3])
            || self
                .offsets
                .iter()
                .flatten()
                .any(|a| !a.is_finite() || a.abs() > 100_000.)
            || self.offsets.windows(2).any(|w| w[0] == w[1])
        {
            return Err("Use 1–16 nonzero insertion steps ending at 0,0,0 within ±100 m".into());
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
struct Sweep {
    part: String,
    obstacle: String,
    travel: Option<f64>,
    leg: Option<usize>,
    gap: [f64; 2],
    witness: [V3; 2],
    status: String,
}
fn sweep(
    x: &spatial::Body,
    y: &spatial::Body,
    offsets: &[V3],
    limit: f64,
) -> Result<Sweep, String> {
    let first_limit = limit + x.error_mm + y.error_mm;
    let result = spatial::along_path(x, y, offsets, first_limit)?;
    let gap = result.minimum.with_limits(limit);
    let status = if x.preview || y.preview {
        "unresolved · verify dimensions"
    } else if gap.clear() {
        "clear"
    } else if x.envelope || y.envelope {
        "possible interference · envelope"
    } else if gap.interfering() {
        "interference"
    } else {
        "unresolved · contact within limits"
    };
    let (lo, hi) = gap.interval_mm();
    Ok(Sweep {
        part: x.name.clone(),
        obstacle: y.name.clone(),
        travel: result.travel_mm,
        leg: result.first_collision.map(|(n, _)| n + 1),
        gap: [lo, hi],
        witness: gap.witness.map(|p| p.point_mm),
        status: status.into(),
    })
}
#[derive(Serialize, Deserialize)]
struct ResultSet {
    board: String,
    sweeps: Vec<Sweep>,
}
struct Insertion;
impl Study<2> for Insertion {
    const TITLE: &'static str = "Board insertion";
    const KIND: &'static str = "insertion";
    const BUDGET_MS: u64 = 15_000;
    type Config = Path;
    type Output = ResultSet;
    fn parse(&self, shared: &Shared, [n, text]: [String; 2]) -> Result<Path, String> {
        let session = shared.session.borrow();
        let d = session.scene();
        let root = model::assembly(d)?.ok_or("Place the board and its housing in the assembly")?;
        let members = model::members(d, root);
        let entry = members
            .iter()
            .find(|m| n == m.number.to_string() || n == m.slot.to_string())
            .ok_or("Choose the board occurrence by number")?;
        if !entry.design.ends_with(".kicad_pcb") {
            return Err("Choose a board occurrence".into());
        }
        let offsets = text
            .split(';')
            .map(forms::vector::<3>)
            .collect::<Result<Vec<_>, _>>()?;
        let c = Path {
            slot: entry.slot.to_string(),
            offsets,
        };
        c.validate()?;
        Ok(c)
    }
    fn fields(&self, c: &Path) -> [String; 2] {
        [
            c.slot.clone(),
            c.offsets
                .iter()
                .copied()
                .map(forms::list)
                .collect::<Vec<_>>()
                .join("; "),
        ]
    }
    fn prepare(&self, s: &Session, k: Key, c: Path) -> Result<Job, String> {
        c.validate()?;
        let movement = handoff::transfer(s, s.generation().0, &Travel::default())?;
        let member = movement
            .members
            .iter()
            .find(|m| m.slot.to_string() == c.slot)
            .ok_or("Re-select the board after changing the assembly")?;
        let source = &member.design;
        let file = BoardFile::parse(
            source,
            s.bytes_of(source).ok_or("The board needs a layout")?,
        )?;
        let board = Finished::read(&file, [0, 0])?.summary();
        let inputs = k.inputs(
            s,
            s.sources()
                .keys()
                .filter(|p| {
                    p.starts_with("assembly/")
                        || p.starts_with("mechanical/")
                        || p.starts_with("bench/")
                        || p.ends_with(".kicad_pcb")
                })
                .cloned(),
        )?;
        let number = member.number;
        let boxes = movement.boxes;
        Ok(Box::new(move || {
            let mut bodies = vec![];
            for w in &boxes {
                let mut b = w.spatial()?;
                b.name = format!("#{} {} {}", w.number, w.design, w.name);
                bodies.push((w.number == number, w.limit_mm, b))
            }
            let mut sweeps = vec![];
            for (_, a, x) in bodies.iter().filter(|r| r.0) {
                for (_, b, y) in bodies.iter().filter(|r| !r.0) {
                    if sweeps.len() >= 2048 {
                        return Err("Limit insertion to 2048 feature pairs".into());
                    }
                    sweeps.push(sweep(x, y, &c.offsets, a + b)?);
                }
            }
            if sweeps.is_empty() {
                return Err("Place another occurrence to check the insertion against".into());
            }
            sweeps.sort_by(|a, b| {
                a.travel
                    .unwrap_or(f64::INFINITY)
                    .total_cmp(&b.travel.unwrap_or(f64::INFINITY))
                    .then_with(|| a.gap[0].total_cmp(&b.gap[0]))
            });
            k.produce(inputs, VERSION, ResultSet { board, sweeps }, vec![])
        }))
    }
    fn inspect(
        &self,
        _: &Session,
        _: &Path,
        f: &Field<ResultSet>,
        query: &str,
    ) -> Result<String, String> {
        if f.producer != VERSION {
            return Err("Recompute the board insertion".into());
        }
        let mut lines = vec![format!(
            "{} · {} body pairs · {} require review",
            f.data.board,
            f.data.sweeps.len(),
            f.data.sweeps.iter().filter(|e| e.status != "clear").count()
        )];
        for r in f.data.sweeps.iter().filter(|q| {
            query.is_empty()
                || q.part.contains(query)
                || q.obstacle.contains(query)
                || q.status.contains(query)
        }) {
            let at = match (r.travel, r.leg) {
                (Some(d), Some(leg)) => {
                    format!(" · first possible touch on leg {leg} after {d:.4} mm")
                }
                _ => String::new(),
            };
            lines.push(format!(
                "{} ↔ {} · {}{at} · least gap [{:.4}, {:.4}] mm · closest points {:.4?} mm",
                r.part, r.obstacle, r.status, r.gap[0], r.gap[1], r.witness
            ));
        }
        if lines.len() == 1 {
            return Err("No swept feature matches this inspection filter".into());
        }
        Ok(lines.join("\n"))
    }
}
pub(super) fn controls(w: &mut World, parent: NodeIdx, v: &Rc<Castle>) {
    forms::panel(
        w,
        parent,
        v,
        Insertion,
        &[
            "Enter the board occurrence and successive x,y,z offsets from its installed position, in assembly mm. Separate points with semicolons. Other members stay at their nominal poses. Inspect by reference, obstacle or status.",
        ],
        [
            ("Inserted board", "", 128.),
            ("Insertion offsets mm", "0,0,30; 0,0,0", 252.),
        ],
        "",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interference_between_two_clear_positions() {
        let block = |name: &str, x: f64| {
            spatial::Body::placed(
                vec![SlotId::generate()],
                name.into(),
                [x, 0., 0.],
                [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                [0.5; 3],
                &spatial::Geometry::Envelope,
            )
            .unwrap()
        };
        let board = block("connector", 0.);
        let lip = block("lip", 4.);
        let hit = sweep(&board, &lip, &[[10., 0., 0.], [0.; 3]], 0.).unwrap();
        assert!((hit.travel.unwrap() - 5.).abs() < 1e-5);
        assert!(hit.gap[1] < 0.);
        assert!(hit.status.contains("envelope"));
        let clear = sweep(&board, &lip, &[[10., 2., 0.], [0., 2., 0.], [0.; 3]], 0.1).unwrap();
        assert!(clear.travel.is_none());
        assert!((clear.gap[0] - 0.9).abs() < 1e-5);
    }
}

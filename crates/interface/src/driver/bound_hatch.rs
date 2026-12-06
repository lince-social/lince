use crate::{
    lab_form,
    store::{ComponentKinds, Entry},
};
use lince_content::{vocab::ItemId, world::World};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
pub const ENTRY: Entry = Entry {
    kind: "workspace.bound_hatch",
    name: "CAD-bound hatch",
    description: "Inspect and drive a sliding hatch from a source-linked opening dimension.",
    size: [640., 560.],
    group: StoreGroup::Castles,
};
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |k| k == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| vec![],
    seeded: "workspace.bound_hatch.seeded",
    seed_ops: |_, _| vec![],
};
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    lab_form::open(w, item, title, settings, pid, &FORM);
    true
}
use serde::{Deserialize, Serialize};
const WIDTH: &str = "oa.hatch.v1/opening.width";
const INITIAL: &str = "";
#[derive(Clone, Serialize, Deserialize)]
struct Geometry {
    width_mm: f64,
    source: Option<String>,
    frame_boxes: [[f64; 4]; 4],
    travel_mm: f64,
    sensor_x_mm: [f64; 2],
}
impl Geometry {
    fn evaluate(width: f64) -> Result<Self, String> {
        if !(100.0..=4000.).contains(&width) {
            return Err("opening width exceeds shared CAD and actuator range 100–4000 mm".into());
        }
        // Left and right jambs, sill and head; boxes carry x,y,width,height and 40 mm depth.
        let h = 800.;
        let rail = 40.;
        Ok(Self {
            width_mm: width,
            source: Some(WIDTH.into()),
            frame_boxes: [
                [-rail, 0., rail, h],
                [width, 0., rail, h],
                [-rail, -rail, width + 2. * rail, rail],
                [-rail, h, width + 2. * rail, rail],
            ],
            travel_mm: width,
            sensor_x_mm: [0., width],
        })
    }
}
#[derive(Serialize, Deserialize)]
struct Document {
    accepted: Geometry,
    revision: u64,
    preview: Option<(u64, Geometry)>,
    undo: Option<Geometry>,
    pose_mm: f64,
    cycles: u64,
}
impl Document {
    fn read(s: &str) -> Result<Self, String> {
        if s.is_empty() {
            return Ok(Self {
                accepted: Geometry::evaluate(600.)?,
                revision: 1,
                preview: None,
                undo: None,
                pose_mm: 0.,
                cycles: 0,
            });
        }
        serde_json::from_str(s).map_err(|e| e.to_string())
    }
    fn replace(&mut self, next: Geometry) -> Result<(), String> {
        if self.pose_mm > next.travel_mm {
            return Err(
                "new travel excludes the live pose. Close the hatch before applying.".into(),
            );
        }
        self.revision = self.revision.checked_add(1).ok_or("revision exhausted")?;
        self.undo = Some(std::mem::replace(&mut self.accepted, next));
        Ok(())
    }
    fn motion(&mut self, opened: bool) -> Result<(), String> {
        if self.accepted.source.as_deref() != Some(WIDTH) {
            return Err("opening.width is missing; repair the source binding".into());
        }
        self.pose_mm = if opened { self.accepted.travel_mm } else { 0. };
        self.cycles = self.cycles.checked_add(1).ok_or("motion count exhausted")?;
        Ok(())
    }
}
fn mm(s: &str) -> Result<f64, String> {
    let v = s.split_whitespace().collect::<Vec<_>>();
    let &[num, u] = v.as_slice() else {
        return Err("expected a value and mm, cm or m".into());
    };
    Ok(num.parse::<f64>().map_err(|_| "invalid length")?
        * match u {
            "mm" => 1.,
            "cm" => 10.,
            "m" => 1000.,
            _ => return Err("expected a length unit".into()),
        })
}
fn describe(s: &str) -> Result<String, String> {
    let d = Document::read(s)?;
    let g = &d.accepted;
    let mut text = format!(
        "CAD revision {} · four accepted frame solids\nSource {} · opening {} mm → travel {} mm and detector x ∈ [{}, {}] mm\nLeaf pose {:.1} mm · {} motion actions · frame left jamb {:?}",
        d.revision,
        g.source.as_deref().unwrap_or("missing parameter"),
        g.width_mm,
        g.travel_mm,
        g.sensor_x_mm[0],
        g.sensor_x_mm[1],
        d.pose_mm,
        d.cycles,
        g.frame_boxes[0]
    );
    if let Some((r, p)) = d.preview {
        text.push_str(&format!(
            "\nPreview based on revision {r}: opening {} mm, actuator {} mm, detector {:?}",
            p.width_mm, p.travel_mm, p.sensor_x_mm
        ));
    }
    Ok(text)
}
/// The accepted opening width; the sensor position is a probe, not part of the document.
fn fields_of(doc: &str) -> Vec<Option<String>> {
    Document::read(doc).map_or_else(
        |_| Vec::new(),
        |d| vec![Some(format!("{} mm", d.accepted.width_mm))],
    )
}
const FORM: lab_form::Form = lab_form::Form {
    initial: INITIAL,
    fields: &[
        ("Opening width", "0.6 m"),
        ("Sensor position in hatch frame", "100 mm"),
    ],
    actions: &[
        "Preview width",
        "Commit width",
        "Open",
        "Close",
        "Detect",
        "Remove binding",
        "Undo source",
    ],
    describe,
    edit: |s, a, v| {
        let mut d = Document::read(s)?;
        let mut note = String::new();
        match a {
            "Preview width" => d.preview = Some((d.revision, Geometry::evaluate(mm(&v[0])?)?)),
            "Commit width" => {
                let (revision, next) = d.preview.take().ok_or("preview a width first")?;
                if revision != d.revision {
                    return Err("stale CAD preview".into());
                }
                d.replace(next)?
            }
            "Open" => d.motion(true)?,
            "Close" => d.motion(false)?,
            "Detect" => {
                let x = mm(&v[1])?;
                if !x.is_finite() {
                    return Err("invalid sensor position".into());
                }
                let [lo, hi] = d.accepted.sensor_x_mm;
                if d.accepted.source.is_none() {
                    return Err("sensor width source is missing".into());
                }
                let hit = (lo..=hi).contains(&x);
                d.motion(hit)?;
                note = format!(
                    "\nSensor at {x} mm: {}",
                    if hit { "inside" } else { "outside" }
                );
            }
            "Remove binding" => {
                let mut next = d.accepted.clone();
                next.source = None;
                d.replace(next)?
            }
            "Undo source" => {
                let previous = d.undo.take().ok_or("no source edit to undo")?;
                d.replace(previous)?;
                d.undo = None;
            }
            _ => return Err("unknown hatch action".into()),
        }
        let source = serde_json::to_string(&d).map_err(|e| e.to_string())?;
        let shown = describe(&source)? + &note;
        Ok((source, shown))
    },
    fields_of,
};

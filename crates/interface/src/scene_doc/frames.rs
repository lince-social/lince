use std::path::Path;

use lince_journal::model::{Edit, ModelStore};
use lince_scene::doc::{
    self, Calibration, Coordinate, Decimal, DistantCloseups, DocOp, Document, FrameUnit,
    NO_ROTATION, NestedChain,
};
use lince_scene::ids::SlotId;
use lince_scene::model::Text;
use lince_wire::stepping::{Clock, SECOND, SOURCE_INPUT, Stamp};
use lince_workspace::scene::frames as view;
use lince_world::math::DVec3;
use lince_world::scale::closeup;
use lince_world::scale::frame::{MAX_LEVELS, PathError};
use lince_world::scale::unit::{length, trim};

use super::behavior::decimal;

const UNDO_STEPS: usize = 16;
const CLOCK: Clock = Clock::fixed(SECOND / 1_000);
const CARRIER_STEP_KM: i128 = 1_000_000;
const CARRIER_TURN: f64 = 15.0;
const CHAIN_PARTS: [&str; 3] = ["Nested frame", "Step start", "Step end"];

#[derive(Default)]
pub(super) struct State {
    store: Option<ModelStore>,
    selected: Option<SlotId>,
    undo: Vec<Vec<DocOp>>,
    redo: Vec<Vec<DocOp>>,
    tick: u64,
    stamps: Vec<String>,
    note: Option<String>,
}

fn document(s: &State) -> Result<&Document, String> {
    s.store
        .as_ref()
        .map(ModelStore::document)
        .ok_or_else(|| view::NO_CLOSEUPS.to_string())
}

fn accept(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let store = s.store.as_mut().ok_or(view::NO_CLOSEUPS)?;
    store
        .accept(&Edit {
            request: Text::from(nucleus::new_uid("request")),
            actor: None,
            ops,
        })
        .map_err(|e| e.to_string())?;
    if store.snapshot_due() {
        store.snapshot().map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn record(s: &mut State, ops: Vec<DocOp>) -> Result<(), String> {
    let inverse = doc::inverses(&ops);
    accept(s, ops)?;
    if s.undo.len() == UNDO_STEPS {
        s.undo.remove(0);
    }
    s.undo.push(inverse);
    s.redo.clear();
    Ok(())
}

fn positive(text: &str) -> Option<Decimal> {
    decimal(text).filter(|d| d.mantissa > 0)
}

fn in_chain(doc: &Document, slot: SlotId) -> bool {
    doc.placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .is_some_and(|d| CHAIN_PARTS.contains(&&*d.name))
}

fn depth(doc: &Document, slot: SlotId) -> usize {
    let mut n = 0;
    let mut at = doc.placements.get(&slot).and_then(|p| p.parent);
    while let Some(p) = at {
        n += 1;
        if n > doc::MAX_DEPTH + 1 {
            break;
        }
        at = doc.placements.get(&p).and_then(|p| p.parent);
    }
    n
}

fn name(doc: &Document, slot: SlotId) -> String {
    doc.placements
        .get(&slot)
        .and_then(|p| doc.definitions.get(&p.definition))
        .map(|d| d.name.to_string())
        .unwrap_or_else(|| slot.to_string())
}

fn carrier_moved(from: doc::Pose) -> doc::Pose {
    let [x, y, z] = from.coordinates();
    let x = match x.typed {
        Some(d) => 10i128
            .checked_pow(u32::from(d.scale))
            .and_then(|p| CARRIER_STEP_KM.checked_mul(p))
            .and_then(|step| d.mantissa.checked_add(step))
            .map(|mantissa| {
                Coordinate::typed(Decimal {
                    mantissa,
                    scale: d.scale,
                })
            })
            .unwrap_or_else(|| Coordinate::binary(x.metres + CARRIER_STEP_KM as f64)),
        None => Coordinate::binary(x.metres + CARRIER_STEP_KM as f64),
    };
    from.moved_to([x, y, z]).turned_to(doc::multiply(
        doc::from_degrees([0.0, 0.0, CARRIER_TURN]),
        from.rotation,
    ))
}

pub(super) fn open_example(s: &mut State, dir: &Path) -> Result<String, String> {
    *s = State::default();
    let opened = (|| {
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let (doc, ids) = doc::distant_closeups();
        let store = ModelStore::create_dir(dir, doc).map_err(|e| e.to_string())?;
        Ok::<_, String>((store, ids.a))
    })();
    match opened {
        Ok((store, a)) => {
            s.store = Some(store);
            s.selected = Some(a);
            Ok(view::READY.into())
        }
        Err(e) => {
            s.note = Some(e.clone());
            Err(e)
        }
    }
}

pub(super) fn run(s: &mut State, action: &view::Action, dir: &Path) -> Result<String, String> {
    match action {
        view::Action::Open => open_example(s, dir),
        view::Action::Reopen => {
            *s = State::default();
            if !dir.join("chunks").is_dir() {
                return Err(view::NOTHING_TO_REOPEN.into());
            }
            let (store, _) = ModelStore::open_dir(dir).map_err(|e| e.to_string())?;
            let doc = store.document();
            doc.validate().map_err(|e| e.to_string())?;
            let kept = doc.placements.values().filter(|p| p.unit.is_some()).count();
            s.selected = DistantCloseups::find(doc).map(|ids| ids.a);
            s.store = Some(store);
            Ok(view::reopened(kept))
        }
        view::Action::Select { key } => {
            let doc = document(s)?;
            let found = doc
                .placements
                .keys()
                .find(|slot| slot.to_string() == **key)
                .copied()
                .ok_or(view::NO_FRAME)?;
            s.selected = Some(found);
            Ok(view::EDITING.into())
        }
        view::Action::Declare { metres } => {
            let doc = document(s)?;
            let slot = s.selected.ok_or(view::SELECT_FIRST)?;
            let held = doc.placements.get(&slot).ok_or(view::NO_FRAME)?;
            let unit = FrameUnit::of(positive(metres).ok_or(view::NOT_A_UNIT)?);
            if !unit.valid() {
                return Err(view::NOT_A_UNIT.into());
            }
            let ops = vec![DocOp::Declare {
                slot,
                from: held.unit,
                to: Some(unit),
            }];
            record(s, ops)?;
            Ok(view::DECLARED.into())
        }
        view::Action::MoveParent => {
            let doc = document(s)?;
            let ids = DistantCloseups::find(doc).ok_or(view::NO_CLOSEUPS)?;
            let from = doc
                .placements
                .get(&ids.carrier)
                .map(|p| p.pose)
                .ok_or(view::NO_FRAME)?;
            let ops = vec![DocOp::Move {
                slot: ids.carrier,
                from,
                to: carrier_moved(from),
            }];
            record(s, ops)?;
            s.tick += 1;
            let at = CLOCK.time_of(s.tick);
            let mut stamps = [
                (Stamp::new(at, 2, 2), "Camera 2 read both features"),
                (Stamp::new(at, 0, SOURCE_INPUT), "the carrier frame moved"),
                (Stamp::new(at, 1, 1), "Camera 1 read both features"),
            ];
            stamps.sort_by_key(|(stamp, _)| *stamp);
            s.stamps = stamps
                .iter()
                .map(|(stamp, what)| format!("Tick {} · {stamp}: {what}", s.tick))
                .collect();
            Ok(view::MOVED.into())
        }
        view::Action::Calibrate {
            canvas,
            magnification,
        } => {
            let doc = document(s)?;
            let to = Calibration {
                canvas: positive(canvas).ok_or(view::NOT_A_CALIBRATION)?,
                magnification: positive(magnification).ok_or(view::NOT_A_CALIBRATION)?,
            };
            if !to.valid() {
                return Err(view::NOT_A_CALIBRATION.into());
            }
            let ops = vec![DocOp::Calibrate {
                from: doc.calibration,
                to,
            }];
            record(s, ops)?;
            Ok(view::CALIBRATED.into())
        }
        view::Action::Chain => {
            let doc = document(s)?;
            if NestedChain::find(doc).is_some() {
                return Err(view::CHAINED_ALREADY.into());
            }
            let (ops, _) = doc::nested_chain();
            record(s, ops)?;
            Ok(view::CHAINED.into())
        }
        view::Action::MeasureRoot => {
            let doc = document(s)?;
            let chain = NestedChain::find(doc).ok_or(view::NO_CHAIN)?;
            let r = closeup::read_chain(doc, &chain).ok_or(view::NO_CHAIN)?;
            match r.beyond {
                Err(PathError::TooDeep(levels)) => Ok(view::beyond_limit(levels, MAX_LEVELS)),
                Err(PathError::Unrelated) => Err(view::NO_CHAIN.into()),
                Ok(m) => Ok(format!(
                    "The step measures {} in the root frame.",
                    length(m.metres)
                )),
            }
        }
        view::Action::Undo | view::Action::Redo => {
            let undo = matches!(action, view::Action::Undo);
            let steps = if undo { &mut s.undo } else { &mut s.redo };
            let ops = steps.pop().ok_or(if undo {
                view::NOTHING_TO_UNDO
            } else {
                view::NOTHING_TO_REDO
            })?;
            let inverse = doc::inverses(&ops);
            if let Err(e) = accept(s, ops.clone()) {
                let steps = if undo { &mut s.undo } else { &mut s.redo };
                steps.push(ops);
                return Err(e);
            }
            if undo {
                s.redo.push(inverse);
            } else {
                s.undo.push(inverse);
            }
            Ok(if undo { view::UNDONE } else { view::REDONE }.into())
        }
    }
}

fn coordinate(c: &Coordinate) -> String {
    match c.typed {
        Some(d) => d.to_string(),
        None => format!("{}", c.metres),
    }
}

fn row(doc: &Document, slot: SlotId, selected: bool) -> Option<view::Row> {
    let p = doc.placements.get(&slot)?;
    let unit = p.frame_unit();
    let [x, y, z] = p.pose.coordinates().map(|c| coordinate(&c));
    let mut pose = format!("({x}, {y}, {z}) {}", doc.pose_unit(slot).symbol());
    if p.pose.rotation != NO_ROTATION {
        let [rx, ry, rz] = doc::to_degrees(p.pose.rotation).map(trim);
        pose.push_str(&format!(", turned ({rx}°, {ry}°, {rz}°)"));
    }
    Some(view::Row {
        name: name(doc, slot).into(),
        key: slot.to_string().into(),
        selected,
        unit: unit.text().into(),
        metres: unit.metres.to_string().into(),
        parent: p
            .parent
            .map_or_else(|| "the root".to_string(), |parent| name(doc, parent))
            .into(),
        pose: pose.into(),
    })
}

fn tiny(m: f64) -> String {
    format!("{m:.1e} m")
}

fn readings(doc: &Document, ids: &DistantCloseups) -> (Vec<String>, Option<f64>) {
    let features = closeup::b13_features(ids);
    let cameras = closeup::b13_cameras(ids, DVec3::ZERO);
    let r = closeup::read(doc, &features, &cameras);
    let mut lines = Vec::new();
    for shot in &r.shots {
        let Some(cam) = cameras.get(shot.camera) else {
            continue;
        };
        lines.push(format!(
            "{} in {}: render unit {}",
            cam.name,
            shot.root,
            shot.unit.text()
        ));
        for (fi, f) in features.iter().enumerate() {
            let Some(reading) = r.get(shot.camera, fi) else {
                continue;
            };
            let unit = doc.unit_metres(f.frame);
            let drawn = match reading.drawn {
                Some(m) => format!("drawn {}", length(m)),
                None => "not drawn in this close-up".to_string(),
            };
            lines.push(format!(
                "{} measures {}: {} in {}, {drawn} (stated error {})",
                cam.name,
                f.name,
                length(reading.local.metres),
                name(doc, f.frame),
                tiny(reading.local.budget * unit),
            ));
        }
    }
    let same = (0..features.len()).all(|fi| match (r.get(0, fi), r.get(1, fi)) {
        (Some(a), Some(b)) => a.local == b.local,
        _ => false,
    });
    if same {
        let each: Vec<String> = features
            .iter()
            .enumerate()
            .filter_map(|(fi, f)| {
                Some(format!("{} {}", f.name, length(r.get(0, fi)?.local.metres)))
            })
            .collect();
        lines.push(format!(
            "Both cameras read the same in the features' own frames: {}.",
            each.join(", ")
        ));
    }
    let gauge = r.get(0, 0).map(|g| g.local.metres);
    (lines, gauge)
}

fn chain_lines(doc: &Document, chain: &NestedChain) -> Vec<String> {
    let Some(r) = closeup::read_chain(doc, chain) else {
        return Vec::new();
    };
    let deepest = chain.frames.last().copied();
    let first = chain.frames.first().copied();
    let unit_of = |slot: Option<SlotId>| {
        slot.and_then(|s| doc.placements.get(&s))
            .map(|p| p.frame_unit().symbol())
            .unwrap_or_default()
    };
    let verdict = if r.within_budget() { "within" } else { "over" };
    vec![
        format!(
            "Step in Nested frame {} (1 unit = {}): {} units, {}",
            doc::CHAIN_LEVELS,
            unit_of(deepest),
            trim(r.local.units),
            length(r.local.metres)
        ),
        format!(
            "Step through {} levels in Nested frame 1 (1 unit = {}) {verdict} the stated budget: {:.6e} units against {:.6e} authored, error {:.1e}, budget {:.1e}",
            r.through.levels,
            unit_of(first),
            r.through.units,
            r.expected,
            r.error(),
            r.through.budget
        ),
    ]
}

pub(super) fn view(s: &State) -> view::View {
    let note = s.note.as_deref().map(std::sync::Arc::from);
    let Some(store) = &s.store else {
        return view::View {
            note,
            ..view::View::default()
        };
    };
    let doc = store.document();
    let mut slots: Vec<SlotId> = doc
        .placements
        .keys()
        .copied()
        .filter(|slot| !in_chain(doc, *slot))
        .collect();
    slots.sort_by_key(|slot| (depth(doc, *slot), name(doc, *slot)));
    let rows = slots
        .iter()
        .filter_map(|slot| row(doc, *slot, s.selected == Some(*slot)))
        .collect();
    let (readings, gauge) = match DistantCloseups::find(doc) {
        Some(ids) => readings(doc, &ids),
        None => (Vec::new(), None),
    };
    let c = doc.calibration;
    let calibration = view::Calibration {
        line: c.text().into(),
        canvas: c.canvas.to_string().into(),
        magnification: c.magnification.to_string().into(),
        gauge: match gauge {
            Some(m) => format!(
                "Gauge A on the canvas: {} canvas units; in its frame: {}",
                trim(c.canvas_units(m)),
                length(m)
            ),
            None => String::new(),
        }
        .into(),
    };
    let chain = NestedChain::find(doc)
        .map(|chain| chain_lines(doc, &chain))
        .unwrap_or_default();
    let into = |lines: Vec<String>| -> Vec<std::sync::Arc<str>> {
        lines.into_iter().map(std::sync::Arc::from).collect()
    };
    view::View {
        store: Some(view::Store {
            frames: doc.placements.len(),
            revision: store.revision().short().into(),
        }),
        rows,
        readings: into(readings),
        clock: into(s.stamps.clone()),
        calibration: Some(calibration),
        chain: into(chain),
        can_undo: !s.undo.is_empty(),
        can_redo: !s.redo.is_empty(),
        note,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_scene::Pid;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lince-frames-{name}-{}-{}",
            std::process::id(),
            Pid::generate()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn has(lines: &[std::sync::Arc<str>], text: &str) -> bool {
        lines.iter().any(|l| l.contains(text))
    }

    #[test]
    fn the_close_ups_keep_their_measurements_through_a_move_a_calibration_and_a_reopen() {
        let dir = scratch("closeups");
        let mut s = State::default();
        assert_eq!(
            run(&mut s, &view::Action::Reopen, &dir),
            Err(view::NOTHING_TO_REOPEN.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Open, &dir),
            Ok(view::READY.to_string())
        );
        let v = view(&s);
        assert_eq!(v.rows.len(), 8);
        assert!(
            v.rows
                .iter()
                .any(|r| r.selected && &*r.name == "Inspection A")
        );
        assert!(has(
            &v.readings,
            "Both cameras read the same in the features' own frames: Gauge A 7 µm, Gap B 0.25 nm."
        ));
        assert!(has(
            &v.readings,
            "Camera 1 measures Gauge A: 7 µm in Inspection A"
        ));
        assert!(has(
            &v.readings,
            "Camera 2 measures Gap B: 0.25 nm in Inspection B"
        ));
        let before = v.readings.clone();

        assert_eq!(
            run(&mut s, &view::Action::MoveParent, &dir),
            Ok(view::MOVED.to_string())
        );
        let v = view(&s);
        assert_eq!(v.readings, before, "every reading as it was");
        assert_eq!(v.clock.len(), 3);
        assert!(v.clock[0].contains("µ0") && v.clock[0].ends_with("the carrier frame moved"));
        assert!(v.clock[2].contains("µ2"));

        assert_eq!(
            run(
                &mut s,
                &view::Action::Calibrate {
                    canvas: "0.01".into(),
                    magnification: "1000000".into()
                },
                &dir
            ),
            Ok(view::CALIBRATED.to_string())
        );
        let v = view(&s);
        let c = v.calibration.as_ref().expect("calibrated");
        assert_eq!(
            &*c.gauge,
            "Gauge A on the canvas: 700 canvas units; in its frame: 7 µm"
        );
        assert_eq!(v.readings, before, "magnification scales no measurement");
        assert_eq!(
            run(
                &mut s,
                &view::Action::Calibrate {
                    canvas: "-1".into(),
                    magnification: "1".into()
                },
                &dir
            ),
            Err(view::NOT_A_CALIBRATION.to_string())
        );

        assert_eq!(
            run(
                &mut s,
                &view::Action::Declare {
                    metres: "0.001".into()
                },
                &dir
            ),
            Ok(view::DECLARED.to_string())
        );
        assert!(has(&view(&s).readings, "Gauge A: 7 mm in Inspection A"));
        assert_eq!(
            run(&mut s, &view::Action::Undo, &dir),
            Ok(view::UNDONE.to_string())
        );
        assert_eq!(view(&s).readings, before);

        assert_eq!(
            run(&mut s, &view::Action::MeasureRoot, &dir),
            Err(view::NO_CHAIN.to_string())
        );
        assert_eq!(
            run(&mut s, &view::Action::Chain, &dir),
            Ok(view::CHAINED.to_string())
        );
        let v = view(&s);
        assert!(has(&v.chain, "Step through 16 levels in Nested frame 1"));
        assert!(has(&v.chain, "within the stated budget"));
        assert_eq!(
            run(&mut s, &view::Action::MeasureRoot, &dir),
            Ok(view::beyond_limit(17, 16))
        );

        assert_eq!(
            run(&mut s, &view::Action::Reopen, &dir),
            Ok(view::reopened(4 + doc::CHAIN_LEVELS))
        );
        let v = view(&s);
        assert_eq!(
            &*v.calibration.expect("calibrated").gauge,
            "Gauge A on the canvas: 700 canvas units; in its frame: 7 µm"
        );
        assert_eq!(v.readings, before);
        assert!(has(&v.chain, "within the stated budget"));
        drop(s);
        std::fs::remove_dir_all(&dir).expect("removed");
    }
}

//! Assembly 05. The same board-top frame carries the measured envelope, then the layout.
//! Rule areas are drawn on their own faces. They are planar restrictions, with no invented
//! height or mass. The enclosing boxes used for removal remain explicit in the assumptions.

use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::board_measurements::{Envelope, Height, Measurements, PATH};
use lince_ailuros_project::objects::ObjectKey;
use lince_ailuros_project::session::{Edit, Session};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use lince_controls::look;
use lince_ecad::kicad::board::{BoardFile, Placement};
use lince_ecad::kicad::{frame::Frame, layout, mm_to_nm};

use super::model::{Bore, V3};
use super::{Castle, apply_edit, decimal, field, triple, value};

pub(super) fn thickness(board: &BoardFile, fallback: f64) -> Result<(f64, &'static str), String> {
    let source = board.source();
    if !source.find(&["kicad_pcb", "setup", "stackup"]).is_empty() {
        return Ok((
            layout::stack(board)?.thickness() as f64 / 1e6,
            "board stack",
        ));
    }
    if let Some(i) = source.find(&["kicad_pcb", "general", "thickness"]).first() {
        let text = source
            .node(*i)
            .and_then(|n| n.text(1))
            .ok_or("missing board thickness")?;
        let nm = mm_to_nm(text, "board thickness")?;
        if nm <= 0 {
            return Err("board thickness must be positive".into());
        }
        return Ok((nm as f64 / 1e6, "board file"));
    }
    Ok((fallback, "assumed"))
}

pub(super) fn height(
    part: &Placement,
    measured: Option<&Height>,
    fallback: f64,
) -> Result<(f64, String), String> {
    if let Some(h) = measured {
        if h.footprint != part.lib_id
            || h.value.as_deref() != part.footprint.property("Value")
            || (h.bounds_mm.is_some() && h.mirrored != part.mirror)
        {
            return Err(format!(
                "{} changed since its height was measured. Pick its pad and measure again.",
                part.reference().unwrap_or(&part.uuid)
            ));
        }
        return Ok((h.mm, format!("measured from {}", h.source)));
    }
    if let Some(text) = part.footprint.property("Ailuros Body Height") {
        let nm = mm_to_nm(
            text.trim().trim_end_matches("mm").trim(),
            "Ailuros Body Height",
        )?;
        if nm <= 0 {
            return Err(format!("{} needs a positive body height", part.uuid));
        }
        return Ok((nm as f64 / 1e6, "footprint".into()));
    }
    Ok((
        fallback,
        "assumed, verify before relying on clearance".into(),
    ))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Contour {
    pub(super) points: Vec<V3>,
    pub(super) keepout: bool,
}

/// Keep board-local detail on the slab so that rotation, nesting and exploded views carry it.
pub(super) fn contours(
    board: &BoardFile,
    frame: &Frame,
    holes: &[Bore],
    centre: V3,
) -> Arc<[Contour]> {
    let mut lines = Vec::new();
    let copper = board.copper_layers();
    for (face, z) in [("F.Cu", -centre[2]), ("B.Cu", centre[2])] {
        let local =
            |[x, y]: [i64; 2]| [x as f64 / 1e6 - centre[0], -(y as f64) / 1e6 - centre[1], z];
        for path in std::iter::once(&frame.outline).chain(&frame.cutouts) {
            lines.push(Contour {
                points: path.points.iter().copied().map(local).collect(),
                keepout: false,
            });
        }
        for hole in holes {
            let points = (0..32)
                .map(|i| {
                    let [x, y] = hole.rim(std::f64::consts::TAU * (i as f64 + 0.5) / 32.);
                    [x - centre[0], y - centre[1], z]
                })
                .collect();
            lines.push(Contour {
                points,
                keepout: false,
            });
        }
        for area in board.zones().iter().filter(|a| a.keepout.is_some()) {
            if area
                .copper_layers(&copper)
                .iter()
                .any(|layer| layer == face)
            {
                lines.push(Contour {
                    points: area.outline.iter().copied().map(local).collect(),
                    keepout: true,
                });
            }
        }
    }
    lines.into()
}

pub(super) fn measured_polygon(
    session: &Session,
    board: &str,
    part: &Placement,
) -> Result<Option<Vec<[i64; 2]>>, String> {
    let record = measurements(session)?;
    let Some(m) = record.heights.get(board).and_then(|h| h.get(&part.uuid)) else {
        return Ok(None);
    };
    height(part, Some(m), 0.)?;
    let Some([[x0, y0], [x1, y1]]) = m.bounds_mm else { return Ok(None) };
    let (s, c) = (f64::from(part.rotation_mdeg) / 1e3).to_radians().sin_cos();
    Ok(Some([[x0, y0], [x1, y0], [x1, y1], [x0, y1]].into_iter().map(|[x, y]| {
        [
            part.at[0] + ((c * x - s * y) * 1e6).round() as i64,
            part.at[1] - ((s * x + c * y) * 1e6).round() as i64,
        ]
    }).collect()))
}

fn measurements(session: &Session) -> Result<Measurements, String> {
    Measurements::read(session.bytes_of(PATH)).map_err(|e| e.to_string())
}

fn edit(record: Measurements) -> Result<Edit, String> {
    Ok(Edit::Source {
        path: PATH.into(),
        bytes: record.write().map_err(|e| e.to_string())?,
    })
}

fn envelope(
    session: &Session,
    board: &str,
    min: &str,
    max: &str,
    source: &str,
) -> Result<Edit, String> {
    let mut record = measurements(session)?;
    let board = board.trim();
    if session.bytes_of(board).is_some() {
        return Err(format!(
            "{board} already has a layout. Measure individual components there."
        ));
    }
    record.envelopes.insert(
        board.into(),
        Envelope {
            min_mm: triple("Board minimum", min)?.map(|d| d.to_f64()),
            max_mm: triple("Board maximum", max)?.map(|d| d.to_f64()),
            source: source.trim().into(),
        },
    );
    edit(record)
}

fn measure_part(
    session: &Session,
    selected: Option<ObjectKey>,
    mm: &str,
    bounds: &str,
    source: &str,
) -> Result<Edit, String> {
    let Some(ObjectKey::BoardPad {
        board,
        footprint,
        pad,
    }) = selected
    else {
        return Err("Pick a pad in Board or follow the plug to its footprint first.".into());
    };
    let bytes = session
        .bytes_of(&board)
        .ok_or("the selected board is missing")?;
    let file = BoardFile::parse(board.trim_start_matches("electronics/"), bytes)?;
    let part = file
        .placement(&footprint)
        .filter(|p| p.footprint.pad(&pad).is_some())
        .ok_or("the selected footprint or pad is missing")?;
    let mut record = measurements(session)?;
    let bounds_mm = if bounds.trim().is_empty() {
        None
    } else {
        let values = bounds
            .split(',')
            .map(|s| decimal("Body bounds", s).map(|d| d.to_f64()))
            .collect::<Result<Vec<_>, _>>()?;
        let [x0, y0, x1, y1] = values.as_slice() else {
            return Err("Give body bounds as minimum x, minimum y, maximum x, maximum y".into());
        };
        Some([[*x0, *y0], [*x1, *y1]])
    };
    record.heights.entry(board).or_default().insert(
        footprint,
        Height {
            footprint: part.lib_id.clone(),
            value: part.footprint.property("Value").map(str::to_owned),
            mm: decimal("Measured height", mm)?.to_f64(),
            bounds_mm,
            mirrored: part.mirror,
            source: source.trim().into(),
        },
    );
    edit(record)
}

pub(super) fn controls(w: &mut World, section: NodeIdx, view: &Rc<Castle>, design: NodeIdx) {
    super::caption(
        w,
        section,
        "Use the future electronics/<name>.kicad_pcb as Occurrence design.",
    );
    super::caption(
        w,
        section,
        "Enter each bound as x, y, z in mm from the board top · x right, y up, z out.",
    );
    let row = look::wrap_row(w, section);
    let min = field(w, row, "Board minimum", "", 110.);
    let max = field(w, row, "Board maximum", "", 110.);
    let source = field(w, row, "Board measurement source", "", 130.);
    let v = view.clone();
    look::button(w, row, "Save board envelope", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let [key, lo, hi, from] = [design, min, max, source].map(|f| look::field_text(w, f));
        let made = envelope(&shared.session.borrow(), &key, &lo, &hi, &from);
        match made {
            Ok(edit) => apply_edit(w, &v, &shared, "Save board envelope", edit),
            Err(why) => v.say(w, format!("Save board envelope: {why}")),
        }
    });
    let row = look::wrap_row(w, section);
    let mm = field(w, row, "Measured height", "", 85.);
    let bounds = field(w, row, "Body bounds", "", 180.);
    super::caption(
        w,
        section,
        "Optional body bounds in mm from the pad footprint origin, viewed from above with rotation removed. Enter min x, min y, max x, max y. Blank uses pads for preview only.",
    );
    let v = view.clone();
    look::button(w, row, "Measure selected part", move |w| {
        let Some(shared) = v.shared(w) else {
            return v.say(w, "Open a project first.");
        };
        let made = measure_part(
            &shared.session.borrow(),
            shared.selected().map(|s| s.key),
            &look::field_text(w, mm),
            &look::field_text(w, bounds),
            &look::field_text(w, source),
        );
        match made {
            Ok(edit) => apply_edit(w, &v, &shared, "Measure selected part", edit),
            Err(why) => v.say(w, format!("Measure selected part: {why}")),
        }
    });
    let v = view.clone();
    value(w, section, "Board envelopes", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("No project opened.");
        };
        let _ = w.get(shared.turn);
        let session = shared.session.borrow();
        let record = match measurements(&session) {
            Ok(record) => record,
            Err(why) => return Arc::from(why),
        };
        let mut lines = Vec::new();
        for (name, e) in record.envelopes {
            let mode = if session.bytes_of(&name).is_some() {
                "layout supplied"
            } else {
                "measured"
            };
            lines.push(format!(
                "{name} · {mode} · {:?} to {:?} mm · {}",
                e.min_mm, e.max_mm, e.source
            ));
        }
        for (name, parts) in record.heights {
            for (uuid, h) in parts {
                let extent = h.bounds_mm.map_or_else(
                    || "pad preview only".to_owned(),
                    |[lo, hi]| format!("body {lo:?} to {hi:?} mm"),
                );
                lines.push(format!(
                    "{name} · {uuid} · {} mm · {extent} · {}",
                    h.mm, h.source
                ));
            }
        }
        if lines.is_empty() {
            Arc::from(
                "Save measured bounds before layout, then Add occurrence. Orange contours show board keepouts.",
            )
        } else {
            Arc::from(lines.join(" | "))
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::model;
    use super::*;
    use lince_ailuros_package::{Limits, read::Archive};
    use lince_ailuros_project::session::{BoardPlan, Expectation, Seed};
    use lince_ecad::kicad::Identities;

    fn apply(session: &mut Session, edit: Edit) {
        let preview = session.preview(&edit).unwrap();
        session.apply(preview).unwrap();
    }

    #[test]
    fn measured_board_envelope() {
        let (mut session, _) = Session::new_project("Head", Seed::Sheet).unwrap();
        let key = "electronics/Head.kicad_pcb";
        let measure = |s: &Session, max: &str| envelope(s, key, "1, -19, -2", max, "calipers C7");
        assert!(measure(&session, "1, 0, 6").is_err());
        assert!(envelope(&session, key, "0,0,-1", "20,20,2", "").is_err());
        let measured = measure(&session, "39, 1, 6").unwrap();
        apply(&mut session, measured);
        let at = triple("Occurrence at", "0, 0, 2").unwrap();
        let (ops, slot) =
            model::add_occurrence(session.scene(), key, at, decimal("turn", "0").unwrap()).unwrap();
        apply(&mut session, Edit::Scene(ops));
        let design = |s: &Session| model::design("Head", 0, s, key).unwrap();
        let initial = design(&session);
        assert_eq!(initial.blocks[0].centre, [20., -9., 2.]);
        assert_eq!(initial.blocks[0].half, [19., 10., 4.]);
        assert!(
            model::designs("Head", 0, &session)
                .iter()
                .any(|(k, _)| k == key)
        );

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Head.ailuros");
        session
            .save_revision(&path, Expectation::absent())
            .unwrap()
            .receipt()
            .unwrap();
        drop(session);
        let mut archive = Archive::open_path(&path).unwrap();
        let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        assert_eq!(design(&session), initial);
        let scene = session.scene().clone();
        let plan = BoardPlan::two_sided([40_000_000, 25_000_000]);
        let proposal = session.add_board_from_sheet_with(&plan).unwrap();
        session.apply(proposal).unwrap();
        let layout = design(&session);
        assert_eq!(layout.blocks[0].centre[..2], [20., -12.5]);
        assert_eq!(layout.blocks[0].half[..2], [20., 12.5]);
        assert_eq!(session.scene(), &scene);
        let assembly = model::assembly(&scene).unwrap().unwrap();
        assert_eq!(model::members(&scene, assembly)[0].slot, slot);
        assert!(measure(&session, "40, 1, 6").is_err());
        session.undo().unwrap();
        assert_eq!(design(&session), initial);
    }

    #[test]
    fn measured_height_and_keepout_follow_the_layout() {
        let bytes = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../institute/trails/final/ailuros/examples/Divider.ailuros"
        ));
        let mut archive = Archive::from_bytes(bytes.to_vec()).unwrap();
        let (mut session, _) = Session::open(&mut archive, Limits::DEFAULT).unwrap();
        let key = "electronics/divider.kicad_pcb";
        let name = "divider.kicad_pcb";
        let pad = ObjectKey::BoardPad {
            board: key.into(),
            footprint: "9a510d2b-744a-40a6-aaeb-000000000101".into(),
            pad: "1".into(),
        };
        assert!(measure_part(&session, Some(pad.clone()), "-2", "", "C7").is_err());
        use lince_world::interference::spatial::Geometry;
        let preview = measure_part(&session, Some(pad.clone()), "4.2 mm", "", "C7").unwrap();
        apply(&mut session, preview);
        let before = model::design("Divider", 0, &session, key).unwrap();
        assert!(
            before
                .blocks
                .iter()
                .any(|b| b.name == "R1" && b.geometry == Geometry::Preview)
        );
        assert!(measure_part(&session, Some(pad.clone()), "4.2", "2,0,1,2", "C7").is_err());
        let height = measure_part(&session, Some(pad), "4.2 mm", "-3,-2,3,2", "C7").unwrap();
        apply(&mut session, height);
        let file = BoardFile::parse(name, session.bytes_of(key).unwrap()).unwrap();
        let edits = super::super::super::board::add_keepout(
            &file,
            name,
            "B.Cu",
            "25,15; 35,20",
            "footprints",
            &mut Identities::seeded("keepout"),
        )
        .unwrap();
        apply(
            &mut session,
            Edit::Batch(edits.into_iter().map(Edit::Sheet).collect()),
        );
        let design = model::design("Divider", 0, &session, key).unwrap();
        let r1 = design.blocks.iter().find(|b| b.name == "R1").unwrap();
        // The back face is 1.6 mm below the origin. R1 extends another 4.2 mm down.
        assert_eq!(r1.geometry, Geometry::Envelope);
        assert_eq!(r1.half[..2], [3., 2.]);
        assert!((r1.centre[2] + 3.7).abs() < 1e-9);
        assert!((r1.half[2] - 2.1).abs() < 1e-9);
        let slab = &design.blocks[0];
        let areas: Vec<_> = slab.contours.iter().filter(|c| c.keepout).collect();
        assert_eq!(areas.len(), 1);
        // Assembly y points up. Relative to the slab centre (20, -12.5, -0.8), the
        // keepout starts at (5, -2.5, -0.8) on the back and ends at (15, -7.5, -0.8).
        assert!(areas[0].points.contains(&[5., -2.5, -0.8]));
        assert!(areas[0].points.contains(&[15., -7.5, -0.8]));
        assert!(design.holes.iter().any(|h| h.at == [10., -5.]));

        // A rule area can cut a body away from the pad centres. Check it in the
        // same frame as the measured body, even if the footprint origin stays clear.
        let file = BoardFile::parse(name, session.bytes_of(key).unwrap()).unwrap();
        let r1 = file.placement("9a510d2b-744a-40a6-aaeb-000000000101").unwrap();
        let frame = lince_ecad::kicad::frame::frame(&file).unwrap();
        let body = measured_polygon(&session, key, r1).unwrap();
        assert!(body.is_some());
        let crossing = vec![
            [24_000_000, 15_500_000], [26_000_000, 15_500_000],
            [26_000_000, 16_000_000], [24_000_000, 16_000_000],
        ];
        assert!(frame.check_placement(&file, r1, Some(crossing)).unwrap_err().contains("keepout"));
    }
}

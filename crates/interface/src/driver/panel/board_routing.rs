//! The Board routing page (stage 067, Workspace 11a.T04, D11a.1, D11a.2, D11a.4): fixture B43
//! with its output net DRIVE unrouted, routed again from the schematic one segment an edit (a
//! top track, a through via, a bottom track) on the stage 066 document, each edit checked
//! against its revision. The summary says how many connections are left; the inspector gives the
//! routed net's resistance and current capacity as closed forms; "Cross-select D1 pin 1" picks
//! the indicator's anode in the schematic, on the board and in its package and shows the one
//! terminal all three resolve to. "Undo segment" restores the design before the last segment
//! and the disconnection shows.
use lince_content::{
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    world::World,
};
use lince_controls::look;
use lince_ecad::functional::{Movement, Package};
use lince_ecad::routing::{self, B43_DRIVE, Connectivity, NetForms, Stackup, View};
use lince_ecad::rules::Object;
use lince_ecad::{Design, Document, Pin, Point, Side};
use lince_incremental::counts::{self, Measured};
use std::{cell::RefCell, rc::Rc};

pub const TITLE: &str = "Board routing";

/// The indicator's anode: the terminal cross-selected.
const D1_ANODE: Pin = Pin {
    instance: 5,
    terminal: 1,
};

pub struct Bench {
    doc: Option<Document>,
    /// The design before each routed segment, newest last.
    undo: Vec<Design>,
    /// The segments of DRIVE routed so far.
    routed: usize,
    cross: bool,
    status: String,
}

impl Default for Bench {
    fn default() -> Self {
        let opened = Document::reopen(include_bytes!("../../../../ecad/tests/fixtures/b43.json"))
            .and_then(|mut doc| {
                let revision = doc.revision();
                doc.edit(revision, |d| {
                    routing::unroute(d, B43_DRIVE);
                    Package::expose_b43_movement(d)
                })?;
                Ok(doc)
            });
        let (doc, status) = match opened {
            Ok(doc) => (Some(doc), String::new()),
            Err(e) => (None, format!("Fixture B43 did not open: {e}")),
        };
        Self {
            doc,
            undo: Vec::new(),
            routed: 0,
            cross: false,
            status,
        }
    }
}

fn mm(nm: i64) -> String {
    format!("{:.3}", nm as f64 / 1e6)
}

fn at(p: Point) -> String {
    format!("({}, {}) mm", mm(p[0]), mm(p[1]))
}

/// Probe the same source bytes and revision as the layout. The B43 contact controls the
/// ordinary B44 lamp input. This checks the functional binding, not a solved PCB netlist.
fn lamp_probe(doc: &Document, package: &Package) -> Result<String, String> {
    let design = doc.design();
    let input = package.probe(doc, "movement")?;
    let output = package.probe(doc, "out")?;
    let indicator = routing::cross_select(design, D1_ANODE)?;
    let stimulus = input.net.ok_or("missing stimulus")?;
    if design.nets.get(&stimulus).map(|net| net.name.as_str()) != Some("STIM")
        || !routing::connectivity(design, stimulus)?.connected()
    {
        return Err("STIM is not routed".into());
    }
    if output.net != Some(B43_DRIVE)
        || indicator.net != output.net
        || output.pin
            != (Pin {
                instance: 6,
                terminal: 1,
            })
        || !routing::connectivity(design, B43_DRIVE)?.connected()
    {
        return Err("DRIVE is not routed".into());
    }

    // B49's housing is a closed rectangular shell. Compare its measured 3D envelope
    // with the bare substrate, without inferring component clearance or wall thickness.
    let shell = counts::lamp_room().housing_mesh;
    if !matches!(counts::measure(&shell), Measured::Shell { volume: Some(v), .. } if v > 0.) {
        return Err("The housing is not closed".into());
    }
    let bounds = shell.bounds();
    let board = &design.board;
    let size = [
        board.max[0] - board.min[0],
        board.max[1] - board.min[1],
        Stackup::FR4.board_nm,
    ];
    for (axis, extent) in size.iter().enumerate() {
        if *extent as f64 * 1e-9 > bounds.max[axis] - bounds.min[axis] {
            return Err("The board exceeds the housing envelope".into());
        }
    }

    let mut sensor = Movement::default();
    let high = sensor.sample(100_000_000, -0.05, 1.)?;
    let read = |signal, closed| {
        crate::driver::sensor_lamp::power(signal, closed).map_err(|e| format!("{e:?}"))
    };
    let on = read(high, true)?;
    let open = read(high, false)?;
    let after = sensor.sample(300_000_000, 2., 0.)?;
    if !high
        || on.brightness <= 0.98
        || open.brightness != 0.
        || after
        || read(after, true)?.brightness != 0.
    {
        return Err("Unexpected sensor or lamp response".into());
    }
    Ok(format!(
        "Revision {} · D1 and J2 on DRIVE · sensor high · lamp lit · open return dark · closed housing bounds fit {} × {} × {} mm board",
        package.revision(),
        mm(size[0]),
        mm(size[1]),
        mm(size[2])
    ))
}

impl Bench {
    fn check_lamp(&mut self) {
        if let Some(doc) = &self.doc {
            self.status = Package::bind(doc, 1)
                .and_then(|package| lamp_probe(doc, &package))
                .unwrap_or_else(|why| format!("Lamp unavailable · {why}"));
        }
    }

    fn route_next(&mut self) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        let Some(segment) = routing::b43_drive_segments().get(self.routed).cloned() else {
            self.status = "DRIVE is routed: no segment is left.".into();
            return;
        };
        let revision = doc.revision();
        match doc.edit(revision, |d| routing::route(d, &segment).map(|_| ())) {
            Ok(before) => {
                self.undo.push(before);
                self.routed = self.routed.saturating_add(1);
                self.status = format!("Routed segment {} of 3.", self.routed);
            }
            Err(e) => self.status = format!("The segment was refused: {e}"),
        }
    }

    fn undo_segment(&mut self) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        let Some(previous) = self.undo.pop() else {
            self.status = "No segment to undo.".into();
            return;
        };
        let revision = doc.revision();
        let restore = previous.clone();
        match doc.edit(revision, move |d| {
            *d = restore;
            Ok(())
        }) {
            Ok(_) => {
                self.routed = self.routed.saturating_sub(1);
                self.status = "Undid the last segment.".into();
            }
            Err(e) => {
                self.undo.push(previous);
                self.status = format!("The undo did not apply: {e}");
            }
        }
    }

    fn label(design: &Design, pin: Pin) -> String {
        let package = design
            .instances
            .get(&pin.instance)
            .map_or("?", |i| i.label.as_str());
        let symbol = design.select(pin).map_or("?", |s| s.symbol_pin);
        format!("{package} pin {symbol}")
    }

    /// The summary: what is left to route and the revision.
    fn summary(design: &Design, revision: u64, c: &Connectivity) -> String {
        let pins: usize = c.pins_by_island().iter().map(Vec::len).sum();
        if c.connected() {
            format!("DRIVE · {pins} terminals joined · routed · revision {revision}")
        } else {
            let islands: Vec<String> = c
                .islands
                .iter()
                .map(|island| {
                    let mut names = Vec::new();
                    let mut copper = 0usize;
                    for object in island {
                        match object {
                            Object::Pin(pin) => names.push(Bench::label(design, *pin)),
                            Object::Copper(_) => copper = copper.saturating_add(1),
                        }
                    }
                    if copper > 0 {
                        names.push(format!("{copper} copper"));
                    }
                    names.join(" + ")
                })
                .collect();
            format!(
                "DRIVE · {pins} terminals · {} connections unrouted · revision {revision} · islands: {}",
                c.unrouted(),
                islands.join(" | ")
            )
        }
    }
}

/// The inspector's line: the routed net's closed forms.
fn forms_text(forms: &NetForms, stackup: &Stackup) -> String {
    let Some(capacity) = forms.capacity else {
        return "Inspector · DRIVE · no copper".into();
    };
    let mut text = format!(
        "Inspector · DRIVE · {} tracks, {:.3} mm · {} via · {:.3} mΩ in series · carries {:.3} A at a {:.0} K rise (IPC-2221, external)",
        forms.tracks.len(),
        forms.length_m * 1e3,
        forms.vias.len(),
        forms.resistance * 1e3,
        capacity,
        stackup.rise_k
    );
    if let Some(z) = forms.tracks.first().and_then(|t| t.impedance) {
        text.push_str(&format!(" · microstrip {z:.1} Ω"));
    }
    text
}

pub fn show(w: &mut World, body: NodeIdx, b: &Rc<RefCell<Bench>>, changed: Signal<u64>) {
    let s = b.borrow();
    look::label(w, body, look::TITLE, look::INK, TITLE);
    let Some(doc) = s.doc.as_ref() else {
        look::paragraph(w, body, look::BODY, look::INK, &s.status);
        return;
    };
    let design = doc.design();
    let stackup = Stackup::FR4;
    match routing::connectivity(design, B43_DRIVE) {
        Ok(c) => {
            look::label(
                w,
                body,
                look::BODY,
                look::INK,
                &Bench::summary(design, doc.revision(), &c),
            );
        }
        Err(e) => {
            look::paragraph(w, body, look::BODY, look::INK, &e);
        }
    }
    match routing::inspect(design, B43_DRIVE, &stackup) {
        Ok(forms) => {
            look::label(
                w,
                body,
                look::SMALL,
                look::INK,
                &forms_text(&forms, &stackup),
            );
        }
        Err(e) => {
            look::paragraph(w, body, look::SMALL, look::INK, &e);
        }
    }
    if !s.status.is_empty() {
        look::paragraph(w, body, look::SMALL, look::INK, &s.status);
    }
    if s.cross {
        let views = [
            (
                format!("Schematic {}", at([20_000_000, 3_000_000])),
                View::Schematic([20_000_000, 3_000_000]),
            ),
            (
                format!("Board {}, bottom", at([20_000_000, 10_000_000])),
                View::Board {
                    at: [20_000_000, 10_000_000],
                    side: Side::Bottom,
                },
            ),
            (
                "Package D1 pad 11".to_owned(),
                View::Package {
                    instance: 5,
                    pad: "11".into(),
                },
            ),
        ];
        for (name, view) in views {
            let picked = routing::pick(design, &view, 200_000)
                .map_or_else(|| "nothing".to_owned(), |pin| Bench::label(design, pin));
            look::label(
                w,
                body,
                look::SMALL,
                look::INK,
                &format!("{name} → {picked}"),
            );
        }
        match routing::cross_select(design, D1_ANODE) {
            Ok(seen) => {
                let mut text = format!(
                    "{} pin {} · pad {} · net {} · schematic {} · board {} · {} copper on its island",
                    seen.package,
                    seen.symbol_pin,
                    seen.footprint_pad,
                    seen.net_name.as_deref().unwrap_or("none"),
                    at(seen.schematic_at),
                    at(seen.board_at),
                    seen.copper.len()
                );
                if let Some(model) = &seen.model_pin {
                    text.push_str(&format!(" · model {model}"));
                }
                look::label(w, body, look::SMALL, look::INK, &text);
            }
            Err(e) => {
                look::paragraph(w, body, look::SMALL, look::INK, &e);
            }
        }
    }
    let row = look::wrap_row(w, body);
    for label in [
        "Route next segment",
        "Undo segment",
        "Cross-select D1 pin 1",
        "Check routed lamp",
    ] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            {
                let mut s = b.borrow_mut();
                match label {
                    "Route next segment" => s.route_next(),
                    "Undo segment" => s.undo_segment(),
                    "Check routed lamp" => s.check_lamp(),
                    _ => s.cross = true,
                }
            }
            let n = w.get(changed);
            w.set(changed, n.wrapping_add(1));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(b: &Bench) -> String {
        let doc = b.doc.as_ref().expect("B43 opens");
        let c = routing::connectivity(doc.design(), B43_DRIVE).expect("connectivity");
        Bench::summary(doc.design(), doc.revision(), &c)
    }

    fn inspector(b: &Bench) -> String {
        let doc = b.doc.as_ref().expect("B43 opens");
        let forms = routing::inspect(doc.design(), B43_DRIVE, &Stackup::FR4).expect("forms");
        forms_text(&forms, &Stackup::FR4)
    }

    #[test]
    fn the_lamp_requires_the_current_repaired_board() {
        let mut b = Bench::default();
        b.check_lamp();
        assert_eq!(b.status, "Lamp unavailable · DRIVE is not routed");
        for _ in 0..3 {
            b.route_next();
        }
        b.check_lamp();
        assert_eq!(
            b.status,
            "Revision 5 · D1 and J2 on DRIVE · sensor high · lamp lit · open return dark · closed housing bounds fit 30.000 × 14.000 × 1.600 mm board"
        );
        let bound = Package::bind(b.doc.as_ref().unwrap(), 1).unwrap();
        b.undo_segment();
        b.check_lamp();
        assert_eq!(b.status, "Lamp unavailable · DRIVE is not routed");
        b.route_next();
        let doc = b.doc.as_ref().unwrap();
        assert_eq!(
            lamp_probe(doc, &bound).unwrap_err(),
            "board binding needs renewed evidence"
        );
        b.check_lamp();
        assert!(b.status.starts_with("Revision 7 · D1 and J2 on DRIVE"));
    }

    #[test]
    fn drive_is_routed_through_a_via_and_one_segment_undone() {
        let mut b = Bench::default();
        assert!(b.status.is_empty(), "{}", b.status);
        assert!(summary(&b).starts_with("DRIVE · 3 terminals · 2 connections unrouted"));
        assert_eq!(inspector(&b), "Inspector · DRIVE · no copper");
        for _ in 0..3 {
            b.route_next();
        }
        assert_eq!(b.status, "Routed segment 3 of 3.");
        assert_eq!(
            summary(&b),
            "DRIVE · 3 terminals joined · routed · revision 5"
        );
        assert_eq!(
            inspector(&b),
            "Inspector · DRIVE · 2 tracks, 10.000 mm · 1 via · 17.696 mΩ in series · carries 0.999 A at a 10 K rise (IPC-2221, external) · microstrip 127.0 Ω"
        );
        let doc = b.doc.as_ref().expect("B43");
        let design = doc.design();
        for view in [
            View::Schematic([20_000_000, 3_000_000]),
            View::Board {
                at: [20_000_000, 10_000_000],
                side: Side::Bottom,
            },
            View::Package {
                instance: 5,
                pad: "11".into(),
            },
        ] {
            assert_eq!(routing::pick(design, &view, 200_000), Some(D1_ANODE));
        }
        assert_eq!(Bench::label(design, D1_ANODE), "D1 pin 1");
        b.undo_segment();
        assert_eq!(
            summary(&b),
            "DRIVE · 3 terminals · 2 connections unrouted · revision 6 · islands: Q1 pin 2 + 2 copper | D1 pin 1 | J2 pin 1"
        );
    }
}

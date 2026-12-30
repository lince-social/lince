mod cover;
mod handoff;
mod model;
mod view;

use crate::store::{self, ComponentKinds, Entry};
use lince_content::{
    image::ImageFit,
    reactive::{RtExt, Signal},
    rows::{NodeIdx, NodeKind},
    style::{LayoutStyle, Sizing, Visual},
    vocab::ItemId,
    world::World,
};
use lince_controls::{
    look,
    slider::{self, SliderDef},
};
use lince_scene::{Pid, Text, Value};
use lince_workspace::model::StoreGroup;
use model::Setup;
use std::{rc::Rc, sync::Arc};

pub(crate) const ENTRY: Entry = Entry {
    kind: "laboratory.ailuros_workbench",
    name: "Ailuros workbench",
    description: "Repair a sensor lamp, check a circuit board and test a rover under load.",
    size: [1020., 682.],
    group: StoreGroup::Castles,
};

pub(crate) const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind: |kind| kind == ENTRY.kind,
    is_default: |_| false,
    declare,
    forget: |_, _| {},
    starting: |_| Vec::new(),
    seeded: "ailuros_workbench.seeded",
    seed_ops: |_, _| Vec::new(),
};

#[derive(Clone, Default, PartialEq)]
struct History {
    current: Setup,
    past: Vec<Setup>,
    future: Vec<Setup>,
}

impl History {
    fn change(&mut self, edit: impl FnOnce(&mut Setup)) {
        let old = self.current;
        edit(&mut self.current);
        if old != self.current {
            if self.past.len() == 64 {
                self.past.remove(0);
            }
            self.past.push(old);
            self.future.clear();
        }
    }

    fn restore(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        if let Some(s) = from.pop() {
            to.push(std::mem::replace(&mut self.current, s));
        }
    }
}

#[derive(Clone, Copy)]
struct Bench(Signal<History>);

impl Bench {
    fn edit(self, w: &mut World, edit: impl FnOnce(&mut Setup)) {
        if let Some(mut h) = w.peek(self.0) {
            let old = h.current;
            h.change(edit);
            if h.current != old {
                w.set(self.0, h);
            }
        }
    }

    fn action(
        self,
        w: &mut World,
        row: NodeIdx,
        label: &str,
        edit: impl Fn(&mut Setup) + 'static,
    ) -> NodeIdx {
        look::button(w, row, label, move |w| self.edit(w, &edit))
    }
}

fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _: u8,
) -> bool {
    if kind != ENTRY.kind {
        return false;
    }
    let scope = w.kept_scope(item);
    let state = w.within(scope, |w| {
        w.signal(History {
            current: Setup::read(settings),
            ..History::default()
        })
    });
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            w.peek(state)
                .map(|h| h.current.settings())
                .unwrap_or_default()
        }),
    );
    w.add_item(
        item,
        title,
        Rc::new(move |w, item, root| {
            if w.is_inert(item) {
                look::heading(w, root, ENTRY.name);
                return;
            }
            mount(w, item, root, Bench(state));
        }),
    );
    true
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Sensor,
    Board,
    Cover,
    Rover,
    Instruments,
    Workshop,
}

fn mount(w: &mut World, item: ItemId, root: NodeIdx, bench: Bench) {
    let panel = w.node(
        root,
        NodeKind::Box,
        LayoutStyle::column()
            .w(Sizing::Fill(1.))
            .h(Sizing::Fill(1.))
            .pad(14.)
            .gap(12.)
            .clip(),
        look::panel_visual(),
    );
    let page = w.signal(Page::Sensor);
    let nav = look::wrap_row(w, panel);
    let title = look::heading(w, nav, "Ailuros");
    w.rows.handlers.entry(title).or_default().drag = true;
    for (label, p) in [
        ("Sensor bench", Page::Sensor),
        ("Board", Page::Board),
        ("Cover", Page::Cover),
        ("Rover", Page::Rover),
        ("Instruments", Page::Instruments),
        ("Workshop", Page::Workshop),
    ] {
        let n = look::button(w, nav, label, move |w| {
            if w.peek(page) != Some(p) {
                w.set(page, p)
            }
        });
        look::bind_button_selection(w, n, move |w| w.get(page) == p);
    }
    for (label, redo) in [("Undo", false), ("Redo", true)] {
        let n = look::button(w, nav, label, move |w| {
            if let Some(mut h) = w.peek(bench.0) {
                let old = h.current;
                h.restore(redo);
                if old != h.current {
                    w.set(bench.0, h);
                }
            }
        });
        look::bind_action_style(w, n, look::ActionStyle::Normal, move |w| {
            let h = w.get(bench.0);
            if redo {
                h.future.is_empty()
            } else {
                h.past.is_empty()
            }
        });
    }
    bench.action(w, nav, "Reset bench", |s| *s = Setup::default());
    w.effect(move |w| {
        let p = w.get(page);
        if p == Page::Instruments || p == Page::Workshop {
            w.untrack(|w| {
                let body = scroll(w, panel, 1.);
                if p == Page::Instruments {
                    crate::driver::panel::instruments::mount(w, body);
                } else {
                    workshop(w, body, item);
                }
            });
            return;
        }
        let s = w.get(bench.0).current;
        w.untrack(|w| {
            let body = w.node(
                panel,
                NodeKind::Box,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.))
                    .h(Sizing::Fill(1.))
                    .gap(16.),
                Visual::NONE,
            );
            let controls = scroll(w, body, 0.335);
            let output = scroll(w, body, 0.665);
            let result = match p {
                Page::Sensor => sensor(w, controls, output, bench, s),
                Page::Board => board(w, controls, output, bench, s),
                Page::Cover => cover::show(w, controls, output, item, bench, s),
                Page::Rover => rover(w, controls, output, bench, s),
                _ => unreachable!(),
            };
            if let Err(error) = result {
                look::paragraph(w, output, look::BODY, look::DANGER, &error);
            }
        });
    });
}

fn scroll(w: &mut World, parent: NodeIdx, weight: f32) -> NodeIdx {
    w.node(
        parent,
        NodeKind::Scroll,
        LayoutStyle::column()
            .w(Sizing::Fill(weight))
            .h(Sizing::Fill(1.))
            .gap(10.)
            .pad(4.)
            .scroll_y(),
        Visual::NONE,
    )
}

fn note(w: &mut World, parent: NodeIdx, text: &str) {
    look::paragraph(w, parent, look::BODY, look::INK, text);
}

fn readout(
    w: &mut World,
    parent: NodeIdx,
    name: &str,
    f: impl FnMut(&mut World) -> Arc<str> + 'static,
) {
    look::value_label(
        w,
        parent,
        LayoutStyle::default().w(Sizing::Fill(1.)),
        look::BODY,
        look::INK,
        name,
        f,
    );
}

fn picture(
    w: &mut World,
    parent: NodeIdx,
    draw: impl Fn(&mut World) -> Arc<[u8]> + 'static,
) -> NodeIdx {
    let size = view::SIZE;
    let image = w.image_canvas(size);
    let node = w.image(
        parent,
        LayoutStyle::default().fixed(size[0] as f32, size[1] as f32),
        Visual::NONE,
        image,
        ImageFit::Fill,
    );
    w.effect(move |w| {
        let pixels = draw(w);
        w.set_image_pixels(image, size, pixels);
    });
    node
}

fn timeline(w: &mut World, body: NodeIdx, cursor: Signal<f64>, def: SliderDef, advance: f64) {
    let (first, last, step) = (def.start, def.end, def.step);
    let _ = slider::slider(w, body, "Sample time", def, cursor);
    let row = look::wrap_row(w, body);
    let playing = w.signal(false);
    look::button(w, row, "Replay", move |w| {
        w.set(cursor, first);
        w.set(playing, true);
    });
    look::button(w, row, "Pause", move |w| w.set(playing, false));
    for (label, delta) in [("Previous", -step), ("Next", step), ("End", last)] {
        look::button(w, row, label, move |w| {
            w.set(playing, false);
            let current = w.peek(cursor).unwrap_or(first);
            w.set(cursor, (current + delta).clamp(first, last));
        });
    }
    w.effect(move |w| {
        if !w.get(playing) {
            return;
        }
        let current = w.get(cursor);
        if current >= last {
            w.set(playing, false);
            return;
        }
        let next = (current + advance).min(last);
        let timer = w.after(40_000_000, move |w| w.set(cursor, next));
        w.on_cleanup(move |w| w.cancel_timer(timer));
    });
}

fn sensor(
    w: &mut World,
    left: NodeIdx,
    right: NodeIdx,
    bench: Bench,
    s: Setup,
) -> Result<(), String> {
    let board = s.board()?;
    let trace = Rc::new(s.capture(&board)?);
    look::heading(w, left, "01   /   The dark lamp");
    note(
        w,
        left,
        "Pass a target across the sensor. Follow the signal from the gate to the lamp and find the broken connection.",
    );
    let row = look::wrap_row(w, left);
    let target = bench.action(
        w,
        row,
        if s.target {
            "Clear target"
        } else {
            "Pass target"
        },
        |s| s.target = !s.target,
    );
    look::bind_action_style(w, target, look::ActionStyle::Primary, |_| false);
    bench.action(w, row, "Move jumper", |s| s.jumper = !s.jumper);
    let row = look::wrap_row(w, left);
    bench.action(
        w,
        row,
        if s.supply {
            "Unplug supply"
        } else {
            "Restore supply"
        },
        |s| s.supply = !s.supply,
    );
    look::heading(w, left, "Lamp load");
    let row = look::wrap_row(w, left);
    for load in [50, 100, 200, 400] {
        let n = bench.action(w, row, &format!("{load} Ω"), move |s| s.load = load);
        look::set_button_selected(w, n, load == s.load);
    }
    let rail = if s.powered() { 5 } else { 0 };
    let jumper = if s.jumper { "GND" } else { "spare row" };
    readout(w, left, "Probe", move |_| {
        format!(
            "Supply   {rail} V    ·    Return   {jumper}\nLamp   {} Ω",
            s.load
        )
        .into()
    });
    let diagnosis = if let Some(fault) = board.fault {
        format!("Check Board first. {fault}")
    } else if !s.supply {
        "Supply disconnected. Try the sensor again with power.".into()
    } else if !s.target {
        "Waiting for a crossing. The scope records 180 ms per pass.".into()
    } else if !s.jumper {
        "Gate high, no current. Trace the yellow lead back to the blue rail.".into()
    } else {
        "The pulse reached the lamp. Change the resistance and compare the amber trace.".into()
    };
    readout(w, left, "Diagnosis", move |_| diagnosis.as_str().into());
    look::heading(w, right, "Sensor     →     threshold     →     lamp");
    let cursor = w.signal(61.);
    let frames = trace.clone();
    let n = picture(w, right, move |w| {
        view::sensor(s, &frames, w.get(cursor) as usize - 1)
    });
    look::make_button(w, n, Some("Move return lead".into()), move |w| {
        bench.edit(w, |s| s.jumper = !s.jumper)
    });
    readout(w, right, "Scope", move |w| {
        let r = trace[w.get(cursor) as usize - 1];
        format!(
            "{:3} ms    ·    Gate {:.2} V    ·    Lamp {:.2} mA    ·    {:.1} mW    ·    {}",
            r.ns / 1_000_000,
            r.gate_v,
            r.amps * 1000.,
            r.watts * 1000.,
            if r.brightness > 0. { "lit" } else { "dark" }
        )
        .into()
    });
    note(
        w,
        right,
        "Cyan   Gate 0–5 V       Amber   Load 0–100 mA       10 ms per division",
    );
    timeline(w, right, cursor, SliderDef::new(1., 180., 1., 0, " ms"), 2.);
    Ok(())
}

fn board(
    w: &mut World,
    left: NodeIdx,
    right: NodeIdx,
    bench: Bench,
    s: Setup,
) -> Result<(), String> {
    let board = s.board()?;
    look::heading(w, left, "02   /   Repair the board");
    note(
        w,
        left,
        "Break the DRIVE connection, then rebuild it from Q1 to J2 in three steps. Check the lamp on the sensor bench after each edit.",
    );
    let row = look::wrap_row(w, left);
    if s.tracks > 0 {
        bench.action(w, row, "Rip up DRIVE", |s| s.tracks = 0);
    }
    if s.tracks < 3 {
        let label = ["Route top", "Place via", "Route bottom"][s.tracks as usize];
        bench.action(w, row, label, |s| s.tracks = (s.tracks + 1).min(3));
    }
    let row = look::wrap_row(w, left);
    bench.action(
        w,
        row,
        if s.bridge {
            "Remove bridge"
        } else {
            "Bridge power rails"
        },
        |s| s.bridge = !s.bridge,
    );
    look::heading(w, left, "U1   /   Substitute");
    note(
        w,
        left,
        "Two parts fit this footprint. Match all four pads to the symbol before you release the board.",
    );
    let row = look::wrap_row(w, left);
    bench.action(
        w,
        row,
        if s.reversed {
            "Restore driver"
        } else {
            "Swap driver"
        },
        |s| s.reversed = !s.reversed,
    );
    let [a, b, c, d] = s.pinout();
    note(
        w,
        left,
        &format!("11  {a}    12  {b}    13  {c}    14  {d}"),
    );
    let row = look::wrap_row(w, left);
    let report = w.signal(Arc::<str>::from("Run acceptance after every change."));
    look::button(w, row, "Run acceptance", move |w| {
        let result = match s.qualify() {
            Ok(kit) => format!("Passed · {}", kit.report),
            Err(e) => format!("Blocked · {e}"),
        };
        w.set(report, result.into());
    });
    for (caption, issue) in [("Export for diagnosis", false), ("Export repair kit", true)] {
        look::button(w, row, caption, move |w| {
            let result = handoff::export(s, issue).unwrap_or_else(|e| format!("Blocked · {e}"));
            w.set(report, result.into());
        });
    }
    readout(w, left, "Acceptance", move |w| w.get(report));
    look::heading(
        w,
        right,
        "B43     /     Sensor controller     ·     30 × 14 mm",
    );
    let pixels = view::board(s, &board.doc);
    picture(w, right, move |_| pixels.clone());
    note(
        w,
        right,
        "Gold   top copper      Cyan   bottom      White   DRIVE pads      Red   fault",
    );
    let check = board
        .fault
        .unwrap_or_else(|| "Connected · DRIVE to J2. Copper rules and U1 pinout pass.".to_string());
    readout(w, right, "Board check", move |_| check.as_str().into());
    note(
        w,
        right,
        "Export for diagnosis shares the circuit and settings, including faults. The repair kit repeats acceptance and adds fabrication files. Both write a new temporary .sandbox folder with a blank log.",
    );
    Ok(())
}

fn rover(
    w: &mut World,
    left: NodeIdx,
    right: NodeIdx,
    bench: Bench,
    s: Setup,
) -> Result<(), String> {
    look::heading(w, left, "04   /   Stopping test");
    note(
        w,
        left,
        "Two motors drive forward. At 1 s a target crosses the bench sensor. Lamp current triggers the brake. Without a pulse the backup cuts drive at 2 s.",
    );
    let row = look::wrap_row(w, left);
    for (caption, bias) in [("Left", 20), ("Straight", 0), ("Right", -20)] {
        let n = bench.action(w, row, caption, move |s| s.steering = bias);
        look::set_button_selected(w, n, s.steering == bias);
    }
    let row = look::wrap_row(w, left);
    bench.action(
        w,
        row,
        if s.cargo {
            "Unload cargo"
        } else {
            "Load cargo"
        },
        |s| s.cargo = !s.cargo,
    );
    bench.action(
        w,
        row,
        if s.traction == 100 {
            "Wet floor"
        } else {
            "Dry floor"
        },
        |s| s.traction = if s.traction == 100 { 70 } else { 100 },
    );
    let row = look::wrap_row(w, left);
    bench.action(
        w,
        row,
        if s.delay == 0 {
            "Delay sensor"
        } else {
            "Remove delay"
        },
        |s| s.delay = if s.delay == 0 { 300 } else { 0 },
    );
    note(
        w,
        left,
        &format!(
            "Steering {:+}%    ·    Traction {}%\nSensor delay {} ms    ·    {} load",
            s.steering,
            s.traction,
            s.delay,
            if s.cargo { "double" } else { "normal" }
        ),
    );
    look::heading(w, right, "Wheel path     /     top view");
    let data = w.signal(None::<Result<Rc<Vec<model::Frame>>, String>>);
    let id = w
        .try_job(s, model::drive, move |w, r| {
            w.set(data, Some(r.map(Rc::new)))
        })
        .map_err(|_| "Motor solver unavailable")?;
    w.on_cleanup(move |w| w.cancel_job(id));
    w.effect(move |w| {
        let frames = match w.get(data) {
            None => return note(w, right, "Solving both windings…"),
            Some(Err(e)) => return note(w, right, &e),
            Some(Ok(f)) => f,
        };
        let last = frames.len() - 1;
        let final_frame = frames[last];
        let onset = frames.iter().position(|f| f.braking).unwrap_or(last) - 1;
        let source = if onset == 200 { "Backup stop" } else { "Sensor stop" };
        let total = final_frame.pose.body_travel_m;
        let slip = final_frame.ideal.body_travel_m - total;
        let summary = format!(
            "{source} at {} ms\nTravel {:.3} m   ·   After brake {:.3} m\nWheel error {:.3} m   ·   Heat {:.2} J",
            onset * 10, total, total - frames[onset].pose.body_travel_m, slip, final_frame.heat
        );
        readout(w, left, "Stopping test", move |_| summary.as_str().into());
        let guidance = if onset == 200 {
            "Check power, return and routing on the sensor bench before repeating."
        } else {
            "Compare the stopping distance with cargo, a wet floor or a late signal. Heat is the energy lost in both windings."
        };
        note(w, left, guidance);
        let duration = last as f64 * 10.;
        let cursor = w.signal(duration);
        let path = frames.clone();
        picture(w, right, move |w| view::rover(&path, w.get(cursor) as usize / 10, onset));
        readout(w, right, "Motor sample", move |w| {
            let tick = w.get(cursor) as usize / 10;
            let f = frames[tick];
            format!(
                "{:.2} s    ·    {:.3} m/s    ·    {:.2} A    ·    {:.2} J    ·    {:.1}°    ·    {}",
                tick as f64 / 100., f.speed, f.amps, f.heat, f.pose.heading_rad.to_degrees(),
                if f.braking { "braking" } else { "driving" }
            ).into()
        });
        note(w, right, "Cyan   body path       Grey   wheel estimate       Amber   brake command");
        timeline(w, right, cursor, SliderDef::new(0., duration, 10., 0, " ms"), 40.);
    });
    Ok(())
}

fn workshop(w: &mut World, parent: NodeIdx, item: ItemId) {
    use crate::driver::{
        bound_hatch, bracket_editor, filter_bench, firmware_mcu, mechanism, motor_bench,
    };
    look::heading(w, parent, "Build beside the bench");
    note(
        w,
        parent,
        "Each tool opens as a separate editable Castle. Zoom out to see it. These tools start their own projects and leave your bench settings intact.",
    );
    let status = w.signal(Arc::<str>::from(""));
    for (group, entries) in [
        (
            "Electronics and firmware",
            &[super::ENTRY, filter_bench::ENTRY, firmware_mcu::ENTRY][..],
        ),
        (
            "Enclosure and fabrication",
            &[bracket_editor::ENTRY, bound_hatch::ENTRY][..],
        ),
        (
            "Motion and loads",
            &[motor_bench::ENTRY, mechanism::ENTRY][..],
        ),
    ] {
        look::heading(w, parent, group);
        let row = look::wrap_row(w, parent);
        for &e in entries {
            look::button(w, row, e.name, move |w| {
                let text = if store::add_beside(w, store::native_item(&e), item) {
                    format!("Added {} beside the bench.", e.name)
                } else {
                    "Cannot place another Castle here.".into()
                };
                w.set(status, text.into());
            });
        }
    }
    readout(w, parent, "Workshop tools", move |w| w.get(status));
    note(
        w,
        parent,
        "In Ailuros Project, name a new project, choose Place in Workspace, then Use simpler behavior and Fill to 256 lamps. Select copy 17 and cut its power. The other lamps keep running.",
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn undo_then_edit_discards_old_repair_branch() {
        let mut h = History::default();
        h.change(|s| s.jumper = true);
        h.restore(false);
        assert!(!h.current.jumper);
        h.restore(true);
        assert!(h.current.jumper);
        h.restore(false);
        h.change(|s| s.load = 200);
        h.restore(true);
        assert_eq!(
            h.current,
            Setup {
                load: 200,
                ..Setup::default()
            }
        );
    }
}

pub(crate) fn check_module(reversed: bool, jumper: bool) -> Result<(u64, f64), String> {
    let setup = Setup {
        target: true,
        reversed,
        jumper,
        ..Setup::default()
    };
    let board = setup.board()?;
    if let Some(fault) = board.fault {
        return Err(fault);
    }
    Ok((board.doc.revision() as u64, setup.capture(&board)?[60].amps))
}

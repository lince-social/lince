//! A separately placed housing subscribes to a stable source in its own workspace.
//! Only authored bindings are saved. A removed or unloaded driver has no reading.
use super::*;
use lince_content::{
    rows::NodeKind,
    style::{Visual, rgba},
};
use std::cell::RefCell;

pub(super) const KIND: &str = "laboratory.lamp_housing";
pub(crate) const ENTRY: Entry = Entry {
    kind: KIND,
    name: "Lamp housing",
    description: "Place a lens with constant luminous flux or bind it to a sensor and lamp.",
    size: [510., 420.],
    group: StoreGroup::Castles,
};
const KEY: &str = "lamp.lens-binding.v1";
#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum Binding {
    Constant(f64),
    Driven(String),
    Powered(String),
}

#[derive(Clone, Copy)]
struct Source {
    item: ItemId,
    ws: u8,
    pid: Pid,
    flux: Signal<f64>,
    gate: Signal<bool>,
}
struct Bus {
    sources: RefCell<Vec<Source>>,
    revision: Signal<u64>,
}
fn bus(w: &mut World) -> Rc<Bus> {
    if let Some(b) = w.ext::<Bus>() {
        return b;
    }
    let root = w.rt.root();
    let revision = w.within(root, |w| w.signal(0));
    let b = Rc::new(Bus {
        sources: RefCell::new(vec![]),
        revision,
    });
    w.set_ext(b.clone());
    b
}
fn announce(w: &mut World, b: &Bus) {
    let next = w.get(b.revision).wrapping_add(1);
    w.set(b.revision, next)
}
pub(super) fn register(
    w: &mut World,
    item: ItemId,
    ws: u8,
    pid: Pid,
) -> (Signal<f64>, Signal<bool>) {
    let b = bus(w);
    let scope = w.kept_scope(item);
    let flux = w.within(scope, |w| w.signal(0.));
    let gate = w.within(scope, |w| w.signal(false));
    let mut sources = b.sources.borrow_mut();
    sources.retain(|s| s.item != item && (s.ws != ws || s.pid != pid));
    sources.push(Source {
        item,
        ws,
        pid,
        flux,
        gate,
    });
    drop(sources);
    announce(w, &b);
    (flux, gate)
}
pub(super) fn forget(w: &mut World, items: &[ItemId]) {
    if let Some(b) = w.ext::<Bus>() {
        let mut sources = b.sources.borrow_mut();
        let n = sources.len();
        sources.retain(|s| !items.contains(&s.item));
        let changed = n != sources.len();
        drop(sources);
        if changed {
            announce(w, &b)
        }
    }
}
/// Add ordinary editable placements in one undo group on the sensor's workspace.
pub(super) fn place(
    w: &mut World,
    owner: ItemId,
    ws: u8,
    pid: Pid,
    constant: f64,
) -> Result<(), String> {
    use crate::adding::{NewItem, Request, new_placement};
    let placing = w
        .ext::<crate::store::Placing>()
        .ok_or("No active workspace")?;
    let adder = placing.adder.clone().ok_or("Placement unavailable")?;
    let workspace = crate::workspace::pid_of_stage(w, ws).ok_or("Sensor workspace closed")?;
    let mut items = Vec::new();
    for (y, name, binding) in [
        (-440., "Constant lamp", Binding::Constant(constant)),
        (0., "Functional lamp", Binding::Driven(pid.ulid())),
        (440., "Powered lamp", Binding::Powered(pid.ulid())),
    ] {
        let value = serde_json::to_string(&binding).map_err(|e| e.to_string())?;
        items.push(NewItem {
            placement: new_placement(
                lince_scene::Content::Native { kind: KIND.into() },
                [0., y],
                ENTRY.size,
                name,
            ),
            settings: vec![(KEY.into(), Value::Text(value.into()))],
            area: None,
        });
    }
    let added = items.clone();
    let request = Request {
        items,
        groups: Vec::new(),
        world: Default::default(),
        view: placing.view,
        poster: w.poster(),
        done: Box::new(move |w, ids| {
            for (&id, n) in ids.iter().zip(&added) {
                if let Some(id) = id {
                    crate::store::declare_in(w, id, n, Some(ws));
                }
            }
            if ids.iter().flatten().count() != added.len() {
                w.notices
                    .push("Some lamp housings could not be placed.".into());
            }
        }),
    };
    if !adder.add_from(request, owner, workspace, true) {
        return Err("Unable to place lamp housings".into());
    }
    Ok(())
}

const SHAPE: &str = "lamp.square";
const RETURN: &str = "lamp.closed-return";
#[derive(Clone, Copy)]
struct Housing {
    binding: Signal<Binding>,
    square: Signal<bool>,
    closed: Signal<bool>,
}

pub(super) fn declare(
    w: &mut World,
    item: ItemId,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    ws: u8,
) {
    let saved = settings
        .iter()
        .find_map(|(k, v)| match v {
            Value::Text(s) if k.as_ref() == KEY => serde_json::from_str(s).ok(),
            _ => None,
        })
        .unwrap_or(Binding::Constant(120.));
    let scope = w.kept_scope(item);
    let binding = w.within(scope, |w| w.signal(saved));
    let setting = |key: &str, default| {
        settings
            .iter()
            .find_map(|(k, v)| {
                if k.as_ref() == key
                    && let Value::Bool(n) = v
                {
                    Some(*n)
                } else {
                    None
                }
            })
            .unwrap_or(default)
    };
    let square = w.within(scope, |w| w.signal(setting(SHAPE, false)));
    let closed = w.within(scope, |w| w.signal(setting(RETURN, true)));
    let housing = Housing {
        binding,
        square,
        closed,
    };
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            let Some(binding) = w.peek(binding).and_then(|b| serde_json::to_string(&b).ok()) else {
                return Vec::new();
            };
            vec![
                (KEY.into(), Value::Text(binding.into())),
                (SHAPE.into(), Value::Bool(w.peek(square).unwrap_or(false))),
                (RETURN.into(), Value::Bool(w.peek(closed).unwrap_or(true))),
            ]
        }),
    );
    let b = bus(w);
    let title_text = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let panel = look::castle_frame(w, root, &title_text);
            panel_body(w, panel, item, ws, housing, &b)
        }),
    );
}
fn panel_body(w: &mut World, panel: NodeIdx, item: ItemId, ws: u8, housing: Housing, b: &Rc<Bus>) {
    let Housing {
        binding,
        square,
        closed,
    } = housing;
    let reduced = w.signal(false);
    let visual = |lm: f64, square: bool, reduced: bool| {
        let level = (lm.max(0.) / (lm.max(0.) + 200.)).sqrt();
        let channel = |dark: f64, light: f64| (dark + (light - dark) * level).round() as u8;
        Visual {
            fill: rgba(
                channel(44., 255.),
                channel(42., 232.),
                channel(37., 159.),
                255,
            ),
            border: if reduced { 0. } else { 4. },
            border_colour: look::BORDER,
            radius: if reduced {
                0.
            } else if square {
                2.
            } else {
                28.
            },
            ..Visual::NONE
        }
    };
    let lens = w.node(
        panel,
        NodeKind::Box,
        LayoutStyle::default().fixed(64., 56.),
        visual(0., false, false),
    );
    let reading = w.signal(Arc::<str>::from(""));
    let brightness = w.signal(0.);
    let sources = b.clone();
    let version = Rc::new(std::cell::Cell::new(0u64));
    w.effect(move |w| {
        let serial = version.get().wrapping_add(1);
        version.set(serial);
        let chosen = w.get(binding);
        let find = |w: &mut World, id: &str| {
            w.get(sources.revision);
            sources
                .sources
                .borrow()
                .iter()
                .find(|s| s.ws == ws && Some(s.pid) == Pid::from_ulid(id))
                .copied()
        };
        let v = match chosen {
            Binding::Constant(lm) => (Some(lm), String::from("Constant")),
            Binding::Driven(id) => (find(w, &id).map(|s| w.get(s.flux)), format!("Lamp {id}")),
            Binding::Powered(id) => {
                if let Some(source) = find(w, &id) {
                    let active = w.get(source.gate);
                    let connected = w.get(closed);
                    let current = version.clone();
                    w.set(reading, "Solving powered lamp".into());
                    w.job(
                        move || power(active, connected),
                        move |w, result| {
                            if current.get() != serial || w.peek(reading).is_none() {
                                return;
                            }
                            match result {
                                Ok(sample) => {
                                    let lm = 800. * sample.brightness;
                                    w.set(brightness, lm);
                                    w.set(
                                        reading,
                                        format!(
                                            "B44 · {lm:.1} lm · {:.4} W · {:.3} mA · return {}",
                                            sample.watts,
                                            sample.amps * 1000.,
                                            if connected { "closed" } else { "open" },
                                        )
                                        .into(),
                                    );
                                }
                                Err(e) => {
                                    w.set(brightness, 0.);
                                    w.set(
                                        reading,
                                        format!("Powered lamp unavailable · {e:?}").into(),
                                    );
                                }
                            }
                        },
                    );
                    return;
                }
                (None, format!("Powered lamp {id}"))
            }
        };
        w.set(brightness, v.0.unwrap_or(0.));
        let message = match v.0 {
            Some(lm) => format!("{} · {lm:.1} lm", v.1),
            None => format!("{} · source unavailable", v.1),
        };
        w.set(reading, Arc::from(message));
    });
    // Shape changes never trigger a circuit solve or affect another lamp.
    w.effect(move |w| {
        let paint = visual(w.get(brightness), w.get(square), w.get(reduced));
        w.set_visual(lens, paint);
    });
    look::status(w, panel, "Lens brightness", move |w| w.get(reading));
    if w.is_inert(item) {
        return;
    }
    let current = w.get(binding);
    let constant = match &current {
        Binding::Constant(lm) => lm.to_string(),
        _ => "120".into(),
    };
    let id = match &current {
        Binding::Driven(id) | Binding::Powered(id) => id.as_str(),
        _ => "",
    };
    let constant = look::input(
        w,
        panel,
        LayoutStyle::default(),
        "Constant flux in lumens",
        &constant,
        24,
    );
    let driver = look::input(
        w,
        panel,
        LayoutStyle::default(),
        "Source placement ID",
        id,
        26,
    );
    let message = w.signal(Arc::<str>::from(""));
    let row = look::row(w, panel, 4.);
    look::button(w, row, "Set constant", move |w| {
        let lm = look::field_text(w, constant)
            .parse::<f64>()
            .ok()
            .filter(|lm| lm.is_finite() && (0.0..=1e9).contains(lm));
        if let Some(lm) = lm {
            w.set(binding, Binding::Constant(lm));
            w.set(message, Arc::from(""));
        } else {
            w.set(message, Arc::from("Enter 0 to 1 billion lumens."));
        }
    });
    for (label, powered) in [("Bind driver", false), ("Bind B44", true)] {
        let b = b.clone();
        look::button(w, row, label, move |w| {
            let id = look::field_text(w, driver).trim().to_owned();
            let sources = b.sources.borrow();
            let mut same = sources.iter().filter(|s| s.ws == ws);
            let pid = if id.is_empty() {
                let first = same.next().map(|s| s.pid);
                if same.next().is_some() { None } else { first }
            } else {
                Pid::from_ulid(&id).filter(|pid| same.any(|s| s.pid == *pid))
            };
            if let Some(pid) = pid {
                w.set(
                    binding,
                    if powered {
                        Binding::Powered(pid.ulid())
                    } else {
                        Binding::Driven(pid.ulid())
                    },
                );
                w.set(message, Arc::from(""));
            } else {
                w.set(
                    message,
                    Arc::from("Choose the ID of a sensor and lamp in this workspace."),
                );
            }
        });
    }
    let row = look::wrap_row(w, panel);
    look::button(w, row, "Toggle lens detail", move |w| {
        let next = !w.get(reduced);
        w.set(reduced, next);
    });
    let previous = w.signal(None::<bool>);
    look::button(w, row, "Change housing shape", move |w| {
        let before = w.get(square);
        w.set(previous, Some(before));
        w.set(square, !before);
    });
    look::button(w, row, "Undo shape", move |w| {
        if let Some(before) = w.get(previous) {
            w.set(square, before);
            w.set(previous, None);
        }
    });
    look::button(w, row, "Open or close return", move |w| {
        if matches!(w.get(binding), Binding::Powered(_)) {
            let next = !w.get(closed);
            w.set(closed, next);
            w.set(message, Arc::from(""));
        } else {
            w.set(message, Arc::from("Only the B44 lamp has a return."));
        }
    });
    look::status(w, panel, "Binding status", move |w| w.get(message));
}

// Read 20 ms after the input is set, the same observation boundary as
// the B44 bench. This is an on-demand sample with no periodic idle work.
pub(in crate::driver) fn power(
    active: bool,
    connected: bool,
) -> Result<lince_ecad::powered::Reading, lince_network_solver::Error> {
    let mut lamp = lince_ecad::powered::Lamp::new(72)?;
    lamp.return_path(connected)?;
    for i in 0..20 {
        lamp.step(active && i == 0)?;
    }
    lamp.read()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::{
        harness::{StageDouble, headless_content},
        rows::Action,
        vocab::Lod,
    };

    fn named(w: &World, item: ItemId, name: &str) -> NodeIdx {
        w.rows
            .semantics
            .iter()
            .find_map(|(&n, s)| {
                (w.rows.item[n as usize] == item && s.name.as_deref() == Some(name)).then_some(n)
            })
            .expect(name)
    }

    fn press(stage: &mut StageDouble, item: ItemId, label: &str) {
        // All three housings have the same controls. Address this occurrence.
        let w = stage.w();
        let n = named(w, item, label);
        let Some(Action::Fn(click)) = w.rows.handlers[&n].click.clone() else {
            panic!("{label}")
        };
        click(w, n);
        stage.pump();
    }

    fn lamp(stage: &StageDouble, item: ItemId) -> (Visual, Arc<str>) {
        let w = &stage.c.w;
        let lens = w
            .rows
            .item
            .iter()
            .enumerate()
            .position(|(n, &id)| {
                id == item
                    && w.rows.live[n]
                    && w.styles.l(w.rows.lstyle[n]).size == [Sizing::Fixed(64.), Sizing::Fixed(56.)]
            })
            .unwrap();
        let reading = named(w, item, "Lens brightness");
        (
            w.styles.v_src(w.rows.vstyle[lens]),
            w.rows.text[&reading].text.clone(),
        )
    }

    #[test]
    fn one_solve_per_gate_or_return_change_and_none_for_housing_edits() {
        let (content, block) =
            headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut stage = StageDouble::new(content, block, [1800., 1400.]);
        let pid = Pid::generate();
        super::super::declare(stage.w(), 1, super::super::KIND, "Sensor", &[], pid, 0);
        stage.place(1, [0., 0.], [800., 600.], Lod::Live);
        for (item, at, binding) in [
            (2, [900., 0.], Binding::Constant(120.)),
            (3, [0., 700.], Binding::Driven(pid.ulid())),
            (4, [900., 700.], Binding::Powered(pid.ulid())),
        ] {
            let settings = [(
                KEY.into(),
                Value::Text(serde_json::to_string(&binding).unwrap().into()),
            )];
            declare(stage.w(), item, "Housing", &settings, Pid::generate(), 0);
            stage.place(item, at, [800., 600.], Lod::Live);
        }
        stage.pump();
        let constant = lamp(&stage, 2);
        assert!(constant.1.contains("120.0 lm"));
        let dark = lamp(&stage, 4).0;
        assert_ne!(constant.0.fill, dark.fill);
        let initial = stage.w().jobs.stats.started;
        press(&mut stage, 1, "Trigger sensor");
        assert_eq!(stage.w().jobs.stats.started, initial + 1);
        let functional = lamp(&stage, 3);
        assert!(functional.1.contains("800.0 lm"));
        let lit = lamp(&stage, 4);
        let sample = power(true, true).unwrap();
        assert_eq!(sample.ns, 20_000_000);
        assert!((sample.brightness - (100_f64 / 100.2).powi(2)).abs() < 1e-6);
        assert!(
            lit.1
                .contains(&format!("{:.1} lm", 800. * sample.brightness))
        );
        assert_ne!(lit.0.fill, dark.fill);
        press(&mut stage, 4, "Toggle lens detail");
        let reduced = lamp(&stage, 4);
        assert_eq!(reduced.0.border, 0.);
        assert_eq!(reduced.0.fill, lit.0.fill);
        assert_eq!(reduced.1, lit.1);
        press(&mut stage, 4, "Toggle lens detail");
        press(&mut stage, 4, "Open or close return");
        let open = lamp(&stage, 4);
        assert_eq!(open.0, dark);
        assert!(open.1.contains("return open"));
        press(&mut stage, 4, "Change housing shape");
        assert_ne!(lamp(&stage, 4).0.radius, open.0.radius);
        press(&mut stage, 4, "Undo shape");
        assert_eq!(lamp(&stage, 4), open);
        assert_eq!(lamp(&stage, 3), functional);
        assert_eq!(lamp(&stage, 2), constant);
        assert_eq!(stage.w().jobs.stats.started, initial + 2);
        press(&mut stage, 1, "Clear sensor");
        assert_eq!(stage.w().jobs.stats.started, initial + 3);
        assert_eq!(lamp(&stage, 4).0, dark);
        assert_eq!(lamp(&stage, 3).0, dark);
        assert_eq!(lamp(&stage, 2), constant);
    }
}

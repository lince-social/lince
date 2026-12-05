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
    size: [480., 330.],
    group: StoreGroup::Castles,
};
const KEY: &str = "lamp.lens-binding.v1";
#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum Binding {
    Constant(f64),
    Driven(String),
}

#[derive(Clone, Copy)]
struct Source {
    item: ItemId,
    ws: u8,
    pid: Pid,
    flux: Signal<f64>,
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
pub(super) fn register(w: &mut World, item: ItemId, ws: u8, pid: Pid) -> Signal<f64> {
    let b = bus(w);
    let scope = w.kept_scope(item);
    let flux = w.within(scope, |w| w.signal(0.));
    let mut sources = b.sources.borrow_mut();
    sources.retain(|s| s.item != item && (s.ws != ws || s.pid != pid));
    sources.push(Source {
        item,
        ws,
        pid,
        flux,
    });
    drop(sources);
    announce(w, &b);
    flux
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
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w, _| {
            w.peek(binding)
                .and_then(|b| serde_json::to_string(&b).ok())
                .map(|s| vec![(KEY.into(), Value::Text(s.into()))])
                .unwrap_or_default()
        }),
    );
    let b = bus(w);
    let title_text = title.to_owned();
    w.add_item(
        item,
        title,
        Rc::new(move |w, _, root| {
            let panel = look::castle_frame(w, root, &title_text);
            panel_body(w, panel, item, ws, binding, &b)
        }),
    );
}
fn panel_body(
    w: &mut World,
    panel: NodeIdx,
    item: ItemId,
    ws: u8,
    binding: Signal<Binding>,
    b: &Rc<Bus>,
) {
    let visual = |lm: f64| {
        let level = (lm.max(0.) / (lm.max(0.) + 200.)).sqrt();
        let channel = |dark: f64, light: f64| (dark + (light - dark) * level).round() as u8;
        Visual {
            fill: rgba(
                channel(44., 255.),
                channel(42., 232.),
                channel(37., 159.),
                255,
            ),
            border: 4.,
            border_colour: look::BORDER,
            radius: 28.,
            ..Visual::NONE
        }
    };
    let lens = w.node(
        panel,
        NodeKind::Box,
        LayoutStyle::default().fixed(64., 56.),
        visual(0.),
    );
    let reading = w.signal(Arc::<str>::from(""));
    let sources = b.clone();
    w.effect(move |w| {
        let v = match w.get(binding) {
            Binding::Constant(lm) => (Some(lm), String::from("Constant")),
            Binding::Driven(id) => {
                w.get(sources.revision);
                let source = sources
                    .sources
                    .borrow()
                    .iter()
                    .find(|s| s.ws == ws && Some(s.pid) == Pid::from_ulid(&id))
                    .copied();
                (source.map(|s| w.get(s.flux)), format!("Lamp {id}"))
            }
        };
        w.set_visual(lens, visual(v.0.unwrap_or(0.)));
        let message = match v.0 {
            Some(lm) => format!("{} · {lm:.1} lm", v.1),
            None => format!("{} · source unavailable", v.1),
        };
        w.set(reading, Arc::from(message));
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
        Binding::Driven(id) => id.as_str(),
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
    let b = b.clone();
    look::button(w, row, "Bind driver", move |w| {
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
            w.set(binding, Binding::Driven(pid.ulid()));
            w.set(message, Arc::from(""));
        } else {
            w.set(
                message,
                Arc::from("Choose the ID of a sensor and lamp in this workspace."),
            );
        }
    });
    look::status(w, panel, "Binding status", move |w| w.get(message));
}

//! The projection preview (TC62): what a listening Area shows when the entry selected in a Time
//! Castle is a Record the forecast would create.
//!
//! Such an entry has no Record to show yet, so the clock does not emit "Record selected" for it
//! (an Area following that event would ask for a Record that is not there, and lose its query):
//! it emits [`PROJECTION_SELECTED`] with what the preview says, as JSON text ([`payload`]). A
//! Protein Area with "Record selected listener: on" hosts [`listener`] (the Program installs it
//! under `lince_component_hosts::ProjectionPreview`): it hears the event in the Area's event scope and
//! opens the panel as a popup against the Area — "Projection preview · read only", the entry's
//! title, quantity, time and origin, "Close preview" and, for an occurrence of a Karma rule, "Open
//! originating rule" ([`super::OPEN_RULE`]). The Area's query and its cards stay as they are
//! (TC62 changed: the panel is a layer above the Area; nothing is hidden and shown again).

use super::entries::{self, Entry};
use super::panel::stamp;
use lince_content::reactive::RtExt;
use lince_content::rows::{NodeIdx, NodeKind, Role, Semantics};
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, PopupSide, layer};
use lince_content::world::{Builder, World};
use lince_controls::look::{self, INK, MUTED};
use lince_controls::popup::{self, PopupDef};
use serde_json::{Value as J, json};
use std::rc::Rc;
use std::sync::Arc;

/// The event a clock emits in its scope when the selected entry is a projection preview: its
/// payload is JSON text (`Arc<str>`), `{"title", "quantity", "time", "origin", "rule"}` — the
/// first four as the panel shows them, `rule` the uid of the Karma rule behind it or null.
pub const PROJECTION_SELECTED: &str = "Projection selected";

/// The panel's box (TC62: 480 px wide).
pub const SIZE: [f32; 2] = [480.0, 200.0];

/// What [`PROJECTION_SELECTED`] carries for `e`, its times in the clock's zone.
pub fn payload(e: &Entry, offset_ms: i64) -> Arc<str> {
    let time = match e.until_ms {
        Some(until) => format!(
            "{} → {}",
            stamp(e.from_ms, offset_ms),
            stamp(until, offset_ms)
        ),
        None => stamp(e.from_ms, offset_ms),
    };
    Arc::from(json!({ "title": &*e.title, "quantity": &*e.quantity, "time": time, "origin": entries::origin_text(e, offset_ms), "rule": e.rule.as_deref() }).to_string())
}

/// The panel's lines under its heading: the title, "Quantity {quantity}", the time, the origin.
pub fn lines(v: &J) -> [String; 4] {
    let t = |k: &str| v.get(k).and_then(J::as_str).unwrap_or("").to_string();
    [
        t("title"),
        format!("Quantity {}", t("quantity")),
        t("time"),
        t("origin"),
    ]
}

/// The part a listening Area hosts: `(world, anchor, area)` listens, in the scope it is called
/// in, for [`PROJECTION_SELECTED`] and opens the preview against `anchor`, a row of the Area.
#[expect(
    clippy::type_complexity,
    reason = "a host's callback, spelled where it is installed"
)]
pub fn listener() -> Rc<dyn Fn(&mut World, NodeIdx, ItemId)> {
    Rc::new(|w: &mut World, anchor, _area| {
        let name = w.rt.event_name(PROJECTION_SELECTED);
        w.listen(name, move |w, msg| {
            let Some(text) = msg.payload.downcast_ref::<Arc<str>>() else {
                return;
            };
            let Ok(v) = serde_json::from_str::<J>(text) else {
                return;
            };
            let def = PopupDef {
                title: "Projection preview".into(),
                size: SIZE,
                side: PopupSide::Below,
                layer: layer::PANEL,
            };
            popup::open(w, anchor, def, panel(v), None);
        });
    })
}

/// The preview panel's builder.
fn panel(v: J) -> Builder {
    Rc::new(move |w: &mut World, item, root| {
        let card = w.node(
            root,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .pad(12.0)
                .gap(6.0),
            Visual {
                fill: look::SURFACE,
                border: 1.0,
                border_colour: look::BORDER,
                radius: 8.0,
                shadow: None,
            },
        );
        w.semantics(
            card,
            Semantics {
                role: Role::Dialog,
                name: Some("Projection preview".into()),
                ..Default::default()
            },
        );
        look::label(w, card, look::SECTION, INK, "Projection preview · read only");
        let [title, quantity, time, origin] = lines(&v);
        look::label(w, card, look::SMALL, INK, &title);
        for line in [quantity, time, origin] {
            if !line.is_empty() {
                look::label(w, card, look::SMALL, MUTED, &line);
            }
        }
        let row = look::row(w, card, 8.0);
        let close = look::button(w, row, "Close preview", move |w| popup::close(w, item));
        if let Some(rule) = v.get("rule").and_then(J::as_str).filter(|r| !r.is_empty()) {
            let rule: Arc<str> = Arc::from(rule);
            look::button(w, row, "Open originating rule", move |w| {
                let (name, at) = (w.rt.event_name(super::OPEN_RULE), w.rt.root());
                w.emit(at, name, Rc::new(rule.clone()));
                popup::close(w, item);
            });
        }
        popup::escape_closes(w, card, Rc::new(move |w: &mut World| popup::close(w, item)));
        w.set_focus(Some(close));
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::castle::entries::{Category, Origin};

    #[test]
    fn the_payload_says_what_the_panel_shows() {
        let e = Entry {
            key: 1,
            record: 1,
            title: "Future brushing".into(),
            category: Category::Timed,
            origin: Origin::Projection,
            preview: true,
            from_ms: 1_795_773_600_000,
            until_ms: Some(1_795_774_200_000),
            queue: None,
            quantity: "-1".into(),
            estimate_min: None,
            dates: (None, None),
            intended_ms: None,
            rule: Some("rec_1".into()),
            order: 0,
        };
        let v: J = serde_json::from_str(&payload(&e, 0)).expect("JSON");
        let [title, quantity, time, origin] = lines(&v);
        assert_eq!(
            (title.as_str(), quantity.as_str(), origin.as_str()),
            ("Future brushing", "Quantity -1", "Projected by simulation")
        );
        assert!(time.contains(" → "), "{time}");
        assert_eq!(v["rule"], "rec_1");
    }
}

//! The Overview Sand (the old `layout::desktop::overview_sand`): a Sand whose whole content is
//! one button, "Overview", that opens the workspace and window Overview, as the Stage's binding
//! does: it sends the named event [`OPEN_EVENT`], which the workspace components answer.
//!
//! It has the frame of every Sand (`look::sand_visual`: "Sand background", "Sand border" at
//! "Sand border thickness", "Sand roundness") and inside it the old button filling it: the
//! panel background ("Panel background"), the accent border at the control border thickness and
//! the button roundness, its caption 14 px in the interface text colour, centred.

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look::{self, BODY, INK};
use std::rc::Rc;

/// The Overview Sand's size from the store (the old 248 × 184) and its caption and name.
pub const SIZE: [f32; 2] = [248.0, 184.0];
pub const CAPTION: &str = "Overview";
/// The named event the button sends from the root (no payload); the workspace components open
/// Overview when they hear it (`lince_workspace::overview::OPEN_EVENT`, the same name).
pub const OPEN_EVENT: &str = "open-overview";
/// The Sand's accessible name (its button is named [`CAPTION`]).
pub const GROUP: &str = "Overview Sand";

/// The old button's look: the panel background inside the accent border.
fn button_visual() -> Visual {
    Visual {
        fill: look::PANEL,
        border: look::EDGE,
        border_colour: look::ACCENT,
        radius: look::RADIUS,
        shadow: None,
    }
}

/// The Overview Sand's builder.
pub fn overview() -> Builder {
    Rc::new(move |w: &mut World, _item: ItemId, root: NodeIdx| {
        w.set_layout(
            root,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
        );
        let frame = w.node(
            root,
            lince_content::rows::NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0)),
            look::sand_visual(),
        );
        w.semantics(
            frame,
            lince_content::rows::Semantics {
                role: lince_content::rows::Role::Group,
                name: Some(GROUP.into()),
                ..Default::default()
            },
        );
        let b = w.node(
            frame,
            lince_content::rows::NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .align(Align::Centre, Align::Centre),
            button_visual(),
        );
        w.label(b, LayoutStyle::default(), look::text(BODY, INK), CAPTION);
        look::make_button(w, b, Some(CAPTION.into()), |w| {
            let (root, name) = (w.rt.root(), w.rt.event_name(OPEN_EVENT));
            w.emit(root, name, Rc::new(()));
        });
        w.set_navigates(b, true);
    })
}

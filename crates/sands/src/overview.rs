use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::ItemId;
use lince_content::world::{Builder, World};
use lince_controls::look::{self, BODY, INK};
use std::rc::Rc;

pub const SIZE: [f32; 2] = [248.0, 184.0];
pub const CAPTION: &str = "Overview";
pub const OPEN_EVENT: &str = "open-overview";
pub const GROUP: &str = "Overview Sand";

fn button_visual() -> Visual {
    Visual {
        fill: look::PANEL,
        border: look::EDGE,
        border_colour: look::ACCENT,
        radius: look::RADIUS,
        shadow: None,
    }
}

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

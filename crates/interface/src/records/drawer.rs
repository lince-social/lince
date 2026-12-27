use super::{Installed, RECORD_VIEW, add, view};
use lince_components::protein::{Areas, RECORD_SELECTED, View};
use lince_content::reactive::RtExt;
use lince_content::rows::NodeKind;
use lince_content::style::{LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, WorkspaceControl};
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_records::kit;
use lince_scene::{
    Content, NewPlacement, Pid, Pin, Placement, SceneOp, Text, Value, Visibility, WorldPos, ZAt,
};
use lince_wire::screen::{Visible, layer};
use std::rc::Rc;
use std::sync::PoisonError;

pub(super) const HANDLE: &str = "records.drawer-handle";
pub(super) const PANEL: &str = "records.drawer";
const DELAY: u32 = 180;

#[derive(Clone, Copy, Default)]
pub(super) struct Drawer {
    handle: Option<ItemId>,
    panel: Option<ItemId>,
    picked: Option<(ItemId, u64)>,
}

impl Drawer {
    pub(super) fn forget(&mut self, item: ItemId) -> bool {
        self.handle = self.handle.filter(|id| *id != item);
        self.panel = self.panel.filter(|id| *id != item);
        self.handle.is_some() || self.panel.is_some()
    }
}

pub(super) fn seed(workspace: Pid) -> Vec<SceneOp> {
    let make = |kind: &str, title: &str, size, anchor, layer| {
        let mut p = Placement::new(
            Pid::generate(),
            workspace,
            Content::Native {
                kind: Text::from(kind),
            },
            WorldPos::ORIGIN,
            size,
        );
        p.pin = Some(Pin {
            anchor,
            offset: [0.0, 0.0],
            scale: 1.0,
        });
        p.layer = layer;
        p.summary.title = Text::from(title);
        p
    };
    let handle = make(
        HANDLE,
        "Show selected Record",
        [32.0, 48.0],
        [1.0, 0.5],
        layer::MENU,
    );
    let mut panel = make(
        PANEL,
        "Selected Record",
        [450.0, 640.0],
        [1.0, 0.0],
        layer::PANEL,
    );
    panel.visibility = Visibility::Reveal {
        trigger: handle.pid,
        hide_ms: DELAY,
    };
    let add = |placement| {
        SceneOp::AddPlacement(Box::new(NewPlacement {
            placement,
            at: ZAt::Top,
            area: None,
            settings: Vec::new(),
        }))
    };
    vec![
        add(handle),
        add(panel),
        SceneOp::Setting {
            pid: workspace,
            key: super::SEEDED.into(),
            value: Some(Value::Bool(true)),
        },
    ]
}

fn show(w: &mut World, ws: u8, pin: bool) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let Some(drawer) = i.drawers.borrow().get(&ws).copied() else {
        return;
    };
    let Some(panel) = drawer.panel else { return };
    if let Some(handle) = drawer.handle {
        w.set_visible(handle, Visible::Shown(!pin));
        if !pin {
            w.reveal(panel, handle, DELAY);
            return;
        }
    }
    w.set_visible(panel, Visible::Shown(pin));
}

pub(super) fn declare(w: &mut World, i: &Installed, ws: u8, item: ItemId, kind: &str, title: &str) {
    let builder: Builder = if kind == HANDLE {
        i.drawers.borrow_mut().entry(ws).or_default().handle = Some(item);
        Rc::new(move |w, _, root| {
            let b = look::named_button(w, root, "◀", "Show selected Record", move |w| {
                show(w, ws, true)
            });
            w.set_layout(
                b,
                LayoutStyle::row()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .align(
                        lince_content::style::Align::Centre,
                        lince_content::style::Align::Centre,
                    ),
            );
        })
    } else {
        i.drawers.borrow_mut().entry(ws).or_default().panel = Some(item);
        w.workspace_control(item, WorkspaceControl::Drawer);
        panel_builder(ws, None)
    };
    w.add_item(item, title, builder);
}

fn panel_builder(ws: u8, selected: Option<(ItemId, view::ViewDef)>) -> Builder {
    Rc::new(move |w, item, root| {
        let frame = kit::frame(w, root);
        let bar = kit::row(w, frame, 8.0);
        kit::title(w, bar, "Record");
        w.node(
            bar,
            NodeKind::Box,
            LayoutStyle::default().w(Sizing::Fill(1.0)),
            Visual::NONE,
        );
        kit::named_button(w, bar, "×", "Hide selected Record", move |w| {
            show(w, ws, false)
        });
        if let Some((owner, def)) = &selected {
            let bar = look::wrap_row(w, frame);
            let (area, record) = (*owner, def.record);
            if Areas::def(w, area)
                .and_then(|s| w.peek(s))
                .is_some_and(|d| d.view == View::Relation)
            {
                kit::button(w, bar, "Use as trail root", move |w| {
                    travel(w, area, record)
                });
            }
            kit::button(w, bar, "Send selection", move |w| {
                let event = w.rt.event_name(RECORD_SELECTED);
                let scope = w.kept_scope(item);
                w.emit(scope, event, Rc::new(record));
            });
        }
        if let Some((_, def)) = &selected {
            let Some(i) = w.ext::<Installed>() else {
                return;
            };
            let body = w.node(
                frame,
                NodeKind::Box,
                LayoutStyle::column()
                    .w(Sizing::Fill(1.0))
                    .h(Sizing::Fill(1.0))
                    .clip(),
                Visual::NONE,
            );
            view::view(def.clone(), i.records.views())(w, item, body);
        } else {
            look::paragraph(
                w,
                frame,
                look::BODY,
                look::MUTED,
                "Select a Record in a Relation Castle or open a Kanban card.",
            );
        }
    })
}

pub(super) fn travel(w: &mut World, area: ItemId, record: u64) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let Some(def) = Areas::def(w, area).and_then(|sig| w.peek(sig)) else {
        return;
    };
    if def.view != View::Relation || !def.enabled {
        return;
    }
    let Some(sub) = w.store.subs.get(&def.sub) else {
        return;
    };
    let demand = sub.demand.clone();
    let Ok(mut query) = serde_json::from_str::<serde_json::Value>(&def.query) else {
        return;
    };
    if query["source"] != "record"
        || !query["aggregate"].is_null()
        || !query["include"]["links"].is_object()
    {
        return;
    }
    let Some(uid) = i
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .uid(record)
        .cloned()
    else {
        return;
    };
    query["include"]["trail_root"] = serde_json::Value::String(uid.to_string());
    let query = query.to_string();
    if sub.query.as_ref() == query.as_str() {
        return;
    }
    w.keep_rows_on_reissue(def.sub);
    w.hold_query(area, def.sub, query.into(), demand);
    i.records.relations().refresh(w, area);
}

pub(super) fn pick(w: &mut World, area: ItemId, record: u64) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let ws = w
        .ext::<lince_workspace::areas::Areas>()
        .and_then(|areas| areas.entry(area))
        .map_or(w.location.workspace, |e| e.workspace);
    let drawer = i.drawers.borrow().get(&ws).copied().unwrap_or_default();
    let remote = i
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .source(record)
        .is_some();
    let Some(panel) = drawer.panel.filter(|_| !remote) else {
        travel(w, area, record);
        return add(w, RECORD_VIEW, record, view::SIZE, "Record");
    };
    if let Some((_, old)) = drawer.picked
        && old != record
        && ["head", "body"]
            .iter()
            .filter_map(|key| w.schema.id(key))
            .any(|field| {
                w.save_status(old, field) != lince_content::text::session::SaveStatus::Clean
            })
    {
        show(w, ws, true);
        w.notices
            .push("Save the current Record before opening another.".into());
        return;
    }
    if drawer.picked != Some((area, record)) {
        i.drawers.borrow_mut().entry(ws).or_default().picked = Some((area, record));
        let views = i.records.views();
        if let Some(old) = views.def(panel) {
            w.unsubscribe(old.sub);
        }
        views.forget(w, panel);
        let state = views.record(w, record);
        w.set(state.title_only, false);
        w.item_record(panel, Some(record));
        let def = view::ViewDef::new(record, w.own_sub());
        w.set_builder(panel, panel_builder(ws, Some((area, def))));
    }
    show(w, ws, true);
    travel(w, area, record);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::bus::FieldCatalogue;
    use lince_content::harness::{StageDouble, headless_content};
    use lince_content::vocab::Lod;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_pick_reuses_the_drawer_and_changes_only_the_live_trail() {
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(c, block, [1600., 900.]);
        let fields = crate::fields::FIELDS
            .iter()
            .map(|(id, name)| (*name, *id))
            .collect::<Vec<_>>();
        d.w().schema = FieldCatalogue::new(&fields);
        let ids = Arc::new(Mutex::new(crate::adapter::rows::Interner::default()));
        let first = ids.lock().unwrap().id("r_first");
        let next = ids.lock().unwrap().id("r_next");
        let i = super::super::install(d.w(), ids);
        let _components = lince_components::Components::install(d.w());
        declare(d.w(), &i, 0, 2, HANDLE, "Show selected Record");
        declare(d.w(), &i, 0, 3, PANEL, "Selected Record");
        let mut relation = super::super::relation_area();
        let query = serde_json::json!({"source":"record","where":[{"file_origin_eq":"institute"}],"include":{"links":{"kinds":["*"],"direction":"both","depth":1},"trail_root":"philosophy"},"limit":100});
        relation.settings[0].1 = Value::Text(query.to_string().as_str().into());
        let sub = d.w().own_sub();
        assert!(super::super::declare_drawn_protein(
            d.w(),
            1,
            &relation,
            0,
            sub
        ));
        assert!(
            d.w()
                .ext::<lince_workspace::areas::Areas>()
                .unwrap()
                .entry(1)
                .is_some()
        );
        d.place(1, [0., 0.], [1000., 800.], Lod::Live);
        d.place(3, [1100., 0.], [450., 900.], Lod::Live);
        d.pump();
        for (id, uid) in [(first, "r_first"), (next, "r_next")] {
            lince_components::protein::pick_record(d.w(), 1, id);
            d.pump();
            assert_eq!(i.records.views().def(3).unwrap().record, id);
            let live: serde_json::Value =
                serde_json::from_str(&d.c.w.store.subs[&sub].query).unwrap();
            assert_eq!(live["include"]["trail_root"], uid);
            assert_eq!(live["where"], query["where"]);
            assert_eq!(live["limit"], 100);
            let saved = d.c.w.peek(Areas::def(&d.c.w, 1).unwrap()).unwrap();
            assert_eq!(&*saved.query, query.to_string());
        }
        assert!(Areas::edit(d.w(), 1, |def| def.listen_record_selection = true));
        d.pump();
        let event = d.w().rt.event_name(RECORD_SELECTED);
        let scope = d.w().kept_scope(3);
        d.w().emit(scope, event, Rc::new(first));
        d.pump();
        let live: serde_json::Value = serde_json::from_str(&d.c.w.store.subs[&sub].query).unwrap();
        assert_eq!(live["include"]["trail_root"], "r_first");
        show(d.w(), 0, false);
        d.pump();
        assert_eq!(i.records.views().def(3).unwrap().record, next);
    }
}

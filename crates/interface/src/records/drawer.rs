use super::{Installed, RECORD_VIEW, add, create, view};
use lince_components::protein::{Areas, RECORD_SELECTED, View};
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeKind;
use lince_content::style::{Align, LayoutStyle, Sizing, Visual};
use lince_content::vocab::{ItemId, WorkspaceControl};
use lince_content::world::{Builder, World};
use lince_controls::look;
use lince_records::{Kind, kit};
use lince_scene::{
    Content, NewPlacement, Pid, Pin, Placement, SceneOp, Text, Value, Visibility, WorldPos, ZAt,
};
use lince_wire::screen::{Visible, layer};
use lince_workspace::toolbar;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::PoisonError;

pub(crate) const HANDLE: &str = "records.drawer-handle";
pub(super) const PANEL: &str = "records.drawer";
const DELAY: u32 = 180;

#[derive(Clone)]
struct Panel {
    item: ItemId,
    state: Rc<create::CastleState>,
    origin: Signal<Option<(ItemId, u64)>>,
}

#[derive(Default)]
pub(super) struct Drawer {
    handle: Option<ItemId>,
    panel: Option<Panel>,
}

impl Drawer {
    pub(super) fn forget(&mut self, item: ItemId) -> bool {
        self.handle = self.handle.filter(|id| *id != item);
        self.panel.take_if(|p| p.item == item);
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
        "Show Record",
        [toolbar::CORNER; 2],
        [1.0, 1.0],
        layer::CORNER,
    );
    let mut panel = make(
        PANEL,
        "Record",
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
    let drawers = i.drawers.borrow();
    let Some(drawer) = drawers.get(&ws) else {
        return;
    };
    let Some(panel) = &drawer.panel else { return };
    if pin {
        w.set_visible(panel.item, Visible::Shown(true));
    } else {
        w.dismiss(panel.item);
        if let Some(handle) = drawer.handle {
            w.reveal(panel.item, handle, DELAY);
        }
    }
}

pub(super) fn declare(w: &mut World, i: &Installed, ws: u8, item: ItemId, kind: &str, title: &str) {
    let builder: Builder = if kind == HANDLE {
        i.drawers.borrow_mut().entry(ws).or_default().handle = Some(item);
        w.workspace_control(item, WorkspaceControl::DrawerCorner);
        toolbar::corner_button(Align::End, toolbar::CORNER_COLOUR, "Show Record", move |w| {
            show(w, ws, true)
        })
    } else {
        w.workspace_control(item, WorkspaceControl::Drawer);
        let def = create::CastleDef {
            record: None,
            mode: create::Mode::Record,
            sub: w.own_sub(),
            find: w.own_sub(),
        };
        let state = i.records.castle_state(w, item, &def);
        let record = state.record;
        let scope = w.kept_scope(item);
        let origin = w.within(scope, |w| w.signal(None));
        i.drawers.borrow_mut().entry(ws).or_default().panel = Some(Panel { item, state, origin });
        panel_builder(ws, record, origin, i.records.builder(Kind::Castle(def)))
    };
    w.add_item(item, title, builder);
}

fn panel_builder(
    ws: u8,
    record: Signal<Option<u64>>,
    origin: Signal<Option<(ItemId, u64)>>,
    castle: Builder,
) -> Builder {
    Rc::new(move |w, item, root| {
        let frame = kit::frame(w, root);
        let bar = kit::row(w, frame, 8.0);
        let actions = look::wrap_row(w, bar);
        w.effect(move |w| {
            let Some(record) = w.get(record) else { return };
            if let Some((area, selected)) = w.get(origin)
                && selected == record
                && let Some(def) = Areas::def(w, area)
                && w.get(def).view == View::Relation
            {
                kit::button(w, actions, "Use as trail root", move |w| {
                    travel(w, area, record)
                });
            }
            kit::button(w, actions, "Send selection", move |w| {
                let event = w.rt.event_name(RECORD_SELECTED);
                let scope = w.kept_scope(item);
                w.emit(scope, event, Rc::new(record));
            });
        });
        kit::named_button(w, bar, "×", "Hide Record", move |w| show(w, ws, false));
        let body = w.node(
            frame,
            NodeKind::Box,
            LayoutStyle::column()
                .w(Sizing::Fill(1.0))
                .h(Sizing::Fill(1.0))
                .clip(),
            Visual::NONE,
        );
        castle(w, item, body);
    })
}

pub(super) fn deleted(w: &mut World, records: &[crate::adapter::selection::Deleted]) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let uids: HashSet<_> = records.iter().map(|r| r.uid.as_str()).collect();
    let slugs: HashSet<_> = records.iter().filter_map(|r| r.slug.as_deref()).collect();
    let panels = {
        let ids = i.uids.lock().unwrap_or_else(PoisonError::into_inner);
        i.drawers
            .borrow()
            .iter()
            .filter_map(|(&ws, d)| {
                let panel = d.panel.as_ref()?;
                let record = w.peek(panel.state.record).flatten()?;
                (ids.source(record).is_none() && uids.contains(ids.uid(record)?.as_ref()))
                    .then(|| (ws, panel.clone(), record))
            })
            .collect::<Vec<_>>()
    };
    for (ws, panel, record) in panels {
        w.set(panel.origin, None);
        if panel.state.clear_deleted(w, record) {
            show(w, ws, false);
        }
    }
    let affected = |query: &str| {
        let mut query: serde_json::Value = serde_json::from_str(query).ok()?;
        let include = query.get_mut("include")?.as_object_mut()?;
        let root = include
            .get("trail_root")
            .and_then(|v| v.as_str())
            .is_some_and(|s| {
                let token = s.trim().trim_start_matches('@');
                uids.contains(token) || slugs.contains(token)
            });
        let after = include
            .get("record_after")
            .and_then(|v| v.as_str())
            .is_some_and(|s| uids.contains(s));
        if root {
            include.remove("trail_root");
        }
        if root || after {
            include.remove("record_after");
            Some(query)
        } else {
            None
        }
    };
    let areas = i.followed.borrow().iter().copied().collect::<Vec<_>>();
    for area in areas {
        let Some(def) = Areas::def(w, area).and_then(|sig| w.peek(sig)) else {
            continue;
        };
        if def.view != View::Relation {
            continue;
        }
        if let Some(clean) = affected(&def.query) {
            let query: std::sync::Arc<str> = clean.to_string().into();
            Areas::edit(w, area, |d| d.query = query.clone());
            if def.enabled {
                i.records.relations().refresh(w, area, &query);
            }
        } else if def.enabled
            && let Some(sub) = w.store.subs.get(&def.sub)
            && sub.owner == Some(area)
            && sub.query != def.query
            && affected(&sub.query).is_some()
        {
            let demand = sub.demand.clone();
            w.keep_rows_on_reissue(def.sub);
            w.hold_query(area, def.sub, def.query.clone(), demand);
            i.records.relations().refresh(w, area, &def.query);
        }
    }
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
    let root_first = def.orbit && query["include"]["record_after"].is_null();
    let query: std::sync::Arc<str> = query.to_string().into();
    if sub.query == query {
        return;
    }
    w.keep_rows_on_reissue(def.sub);
    w.hold_query(area, def.sub, query.clone(), demand);
    if root_first {
        w.expect_trail_root(def.sub, record);
    }
    i.records.relations().refresh(w, area, &query);
}

pub(super) fn pick(w: &mut World, area: ItemId, record: u64) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let ws = w
        .ext::<lince_workspace::areas::Areas>()
        .and_then(|areas| areas.entry(area))
        .map_or(w.location.workspace, |e| e.workspace);
    let panel = i.drawers.borrow().get(&ws).and_then(|d| d.panel.clone());
    let remote = i
        .uids
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .source(record)
        .is_some();
    let follow = Areas::def(w, area)
        .and_then(|sig| w.peek(sig))
        .is_some_and(|def| def.listen_record_selection);
    let Some(panel) = panel.filter(|_| !remote) else {
        if follow {
            travel(w, area, record);
        }
        return add(w, RECORD_VIEW, record, view::SIZE, "Record");
    };
    show(w, ws, true);
    if panel.state.select(w, record) {
        w.set(panel.origin, Some((area, record)));
        let state = i.records.views().record(w, record);
        w.set(state.title_only, false);
        if follow {
            travel(w, area, record);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_content::bus::FieldCatalogue;
    use lince_content::harness::{StageDouble, headless_content};
    use lince_content::rows::Role;
    use lince_content::vocab::Lod;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_deleted_trail_root_rejoins_the_configured_query_and_leaves_other_trails_live() {
        let (c, block) = headless_content(lince_stage::text::font::ui_font_db().unwrap()).unwrap();
        let mut d = StageDouble::new(c, block, [1600., 900.]);
        let fields = crate::fields::FIELDS
            .iter()
            .map(|(id, name)| (*name, *id))
            .collect::<Vec<_>>();
        d.w().schema = FieldCatalogue::new(&fields);
        let ids = Arc::new(Mutex::new(crate::adapter::rows::Interner::default()));
        let removed = ids.lock().unwrap().id("r_removed");
        let next = ids.lock().unwrap().id("r_other");
        let _installed = super::super::install(d.w(), ids);
        let _components = lince_components::Components::install(d.w());
        let query = serde_json::json!({
            "source":"record", "where":[{"file_origin_eq":"institute"}], "limit":100,
            "include":{"links":{"kinds":["*"], "direction":"both", "depth":1},"trail_root":"home"}
        });
        let mut subs = Vec::new();
        for (area, root) in [(1, "home"), (2, "home"), (3, "@removed")] {
            let mut relation = super::super::relation_area();
            let mut q = query.clone();
            q["include"]["trail_root"] = root.into();
            relation.settings[0].1 = Value::Text(q.to_string().as_str().into());
            let sub = d.w().own_sub();
            subs.push(sub);
            assert!(super::super::declare_drawn_protein(
                d.w(),
                area,
                &relation,
                0,
                sub
            ));
            d.place(area, [0., 0.], [1000., 800.], Lod::Live);
        }
        d.pump();
        travel(d.w(), 1, removed);
        travel(d.w(), 2, next);
        let other = d.c.w.store.subs[&subs[1]].query.clone();
        deleted(
            d.w(),
            &[crate::adapter::selection::Deleted {
                uid: "r_removed".into(),
                slug: Some("removed".into()),
            }],
        );
        d.pump();
        let live = &d.c.w.store.subs;
        assert_eq!(live[&subs[0]].query.as_ref(), query.to_string());
        assert_eq!(live[&subs[1]].query, other);
        let mut expected = query.clone();
        expected["include"]
            .as_object_mut()
            .unwrap()
            .remove("trail_root");
        assert_eq!(live[&subs[2]].query.as_ref(), expected.to_string());
    }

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
        declare(d.w(), &i, 0, 2, HANDLE, "Show Record");
        declare(d.w(), &i, 0, 3, PANEL, "Record");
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
        d.attach();
        assert!(d.find(Role::TextInput, "Slug").is_some());
        assert!(d.find(Role::Button, "Create").is_some());
        assert!(d.c.w.focus.is_none_or(|(item, _)| item != 3));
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
        assert!(
            d.c.w
                .peek(Areas::def(&d.c.w, 1).unwrap())
                .unwrap()
                .listen_record_selection
        );
        d.pump();
        let event = d.w().rt.event_name(RECORD_SELECTED);
        let scope = d.w().kept_scope(3);
        d.w().emit(scope, event, Rc::new(first));
        d.pump();
        let live: serde_json::Value = serde_json::from_str(&d.c.w.store.subs[&sub].query).unwrap();
        assert_eq!(live["include"]["trail_root"], "r_first");
        assert!(Areas::edit(d.w(), 1, |def| def.listen_record_selection = false));
        d.pump();
        let before = d.c.w.store.subs[&sub].query.clone();
        lince_components::protein::pick_record(d.w(), 1, first);
        d.pump();
        assert_eq!(i.records.views().def(3).unwrap().record, first);
        assert_eq!(d.c.w.store.subs[&sub].query, before);
        lince_components::protein::pick_record(d.w(), 1, next);
        d.pump();
        d.click(Role::Button, "Hide Record").unwrap();
        d.pump();
        assert_eq!(i.records.views().def(3).unwrap().record, next);
        show(d.w(), 0, true);
        d.pump();
        d.click(Role::Button, create::NEW_RECORD).unwrap();
        d.pump();
        assert!(d.find(Role::TextInput, "Slug").is_some());
        assert!(d.find(Role::Button, "Send selection").is_none());
        assert!(i.records.views().def(3).is_none());
        lince_components::protein::pick_record(d.w(), 1, next);
        d.pump();
        assert_eq!(i.records.views().def(3).unwrap().record, next);
        assert!(d.find(Role::Button, "Send selection").is_some());
    }
}

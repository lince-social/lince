//! Links open in the originating Castle's local workspace. Each completion
//! configures the placement the Stage actually created.
use crate::adding::{NewItem, Request, new_placement};
use lince_content::{vocab::ItemId, world::World};
use lince_records::{protein, view};
use lince_scene::{Content, Text, Value};
use std::path::Path;

enum Open {
    View,
    LiveQuery,
    Rule(u64),
}

fn place(w: &mut World, owner: ItemId, mut entry: NewItem, action: Open) {
    let Some(store) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let Some(adder) = &store.adder else { return };
    let ws = store.canvas.get();
    let Some(workspace) = crate::workspace::pid_of_stage(w, ws) else {
        return;
    };
    if crate::workspace::active(w) != Some(workspace)
        || crate::practice::source(w, workspace).is_some()
        || w.cell_source(owner).is_some()
        || !w.items.contains_key(&owner)
    {
        return;
    }
    entry.placement.workspace = workspace;
    let beside = matches!(action, Open::LiveQuery);
    let request = Request {
        items: vec![entry.clone()],
        groups: Vec::new(),
        world: Default::default(),
        view: store.view,
        poster: w.poster(),
        done: Box::new(move |w, placed| {
            let Some(&Some(item)) = placed.first() else {
                w.notices
                    .push("The originating workspace is no longer available.".into());
                return;
            };
            if crate::workspace::pid_of_stage(w, ws) != Some(workspace)
                || crate::practice::source(w, workspace).is_some()
                || w.cell_source(item).is_some()
            {
                return;
            }
            if let Open::Rule(rule) = action {
                crate::life::declare_rule(w, item, &entry, ws, rule);
            } else {
                crate::store::declare_in(w, item, &entry, Some(ws));
                if matches!(action, Open::LiveQuery)
                    && let Some(records) = w.ext::<crate::records::Installed>()
                {
                    records.records.proteins().run_on_open(w, item);
                }
            }
        }),
    };
    if !adder.add_from(request, owner, workspace, beside) {
        w.notices
            .push("The Stage could not open the placement.".into());
    }
}

fn native(kind: &str, size: [f32; 2], title: &str, settings: Vec<(Text, Value)>) -> NewItem {
    let placement = new_placement(Content::Native { kind: kind.into() }, [0., 0.], size, title);
    NewItem {
        placement,
        area: None,
        settings,
    }
}

pub(super) fn open_record(w: &mut World, item: ItemId, uid: &str) {
    if !nucleus::valid_uid(uid, "r") {
        return;
    }
    let settings = vec![("record.uid".into(), Value::Text(uid.into()))];
    place(
        w,
        item,
        native(crate::records::RECORD_VIEW, view::SIZE, "Record", settings),
        Open::View,
    );
}

pub(super) fn shopping(w: &mut World, item: ItemId, title: &str, query: &str) {
    if !serde_json::from_str(query).is_ok_and(|q| lince_records::query::storable(&q)) {
        w.notices
            .push("The shopping Protein could not read this plan's query.".into());
        return;
    }
    let settings = vec![
        ("protein.name".into(), Value::Text(title.into())),
        ("protein.query".into(), Value::Text(query.into())),
    ];
    place(
        w,
        item,
        native(crate::records::PROTEIN, protein::SIZE, title, settings),
        Open::LiveQuery,
    );
}

pub(super) fn sources(w: &mut World, item: ItemId) {
    const SOURCE: &str = "ergon/gaia/nutrition/Meal-preparation.lingua";
    let installed = lince_practice::content::location()
        .and_then(|s| lince_resources::address(&s).ok()?.to_file_path().ok())
        .and_then(|entry| {
            let folder = entry.parent()?;
            let root = if folder.file_name()?.to_str()? == "instinct" {
                folder.parent()?
            } else {
                folder
            };
            Some(root.join(SOURCE))
        });
    let file = installed.filter(|p| p.is_file()).unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../institute/trails")
            .join(SOURCE)
    });
    let Ok(file) = file.canonicalize() else {
        w.notices
            .push("The Meal-preparation.lingua source is unavailable.".into());
        return;
    };
    let Ok(address) = lince_resources::Reference::path(&file) else {
        return;
    };
    let settings = vec![
        ("source.address".into(), Value::Text(address.target.into())),
        ("source.open".into(), Value::Bool(true)),
    ];
    place(
        w,
        item,
        native(
            crate::insight::SOURCE,
            lince_insight::source::SIZE,
            "Meal preparation source",
            settings,
        ),
        Open::View,
    );
}

pub(super) fn rule(w: &mut World, item: ItemId, uid: &str) {
    if !nucleus::valid_uid(uid, "rec") || w.cell_source(item).is_some() {
        return;
    }
    let rule = nucleus::rows::key_of(uid).0;
    place(
        w,
        item,
        native(
            crate::life::KARMA,
            lince_life::karma::SIZE,
            "Karma Castle",
            Vec::new(),
        ),
        Open::Rule(rule),
    );
}

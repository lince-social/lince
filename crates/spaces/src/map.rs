//! Map sources belong to the Cell. New packs are selected with folder grants.
use lince_content::{
    bus::MutationId,
    reactive::{RtExt, Signal},
    rows::NodeIdx,
    runs::RunState,
    style::{LayoutStyle, Sizing},
    vocab::{FileMode, FileScope, ItemId},
    world::{ShellEvent, World},
};
use lince_controls::look;
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

pub const PREFIX: &str = "spaces.map.settings ";
/// The libraries and data the map is made with.
pub const CREDITS: crate::parts::Credits = &[
    (
        "Galileo",
        "Maxim Gritsenko and contributors",
        include_str!("../../map/licenses/galileo-MIT.txt"),
    ),
    (
        "Natural Earth",
        "Tom Patterson, Nathaniel Vaughn Kelso and contributors",
        include_str!("../../map/licenses/natural-earth.txt"),
    ),
    (
        "PMTiles for Rust",
        "Luke Seelenbinder, Yuri Astrakhan and contributors",
        include_str!("../../map/licenses/pmtiles-MIT.txt"),
    ),
    (
        "GeoZero",
        "Pirmin Kalberer and contributors",
        include_str!("../../map/licenses/geozero-MIT.txt"),
    ),
    (
        "GeoJSON for Rust",
        "GeoRust contributors",
        include_str!("../../map/licenses/geojson-MIT.txt"),
    ),
    (
        "OpenStreetMap",
        "OpenStreetMap contributors",
        include_str!("../../map/licenses/ODbL.txt"),
    ),
    (
        "ESA WorldCover",
        "ESA WorldCover consortium",
        include_str!("../../map/licenses/ESA-WorldCover.txt"),
    ),
    (
        "wgpu",
        "gfx-rs developers",
        include_str!("../../map/licenses/wgpu-MIT.txt"),
    ),
];
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Source {
    Saved(usize),
    Pack { name: String, grant: String },
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Draft {
    pub directory: Option<Source>,
    pub archives: Vec<Source>,
    pub server: String,
    pub version: String,
    pub zoom: u8,
    pub storage: u64,
    pub online: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub enum Request {
    Load,
    Save { revision: u64, draft: Draft },
}
pub struct Snapshot {
    pub revision: u64,
    pub names: Vec<String>,
    pub draft: Draft,
    pub preset: (String, String),
    pub warning: Option<String>,
}

pub struct Editor {
    item: ItemId,
    snapshot: RefCell<Option<Arc<Snapshot>>>,
    directory: RefCell<Option<Source>>,
    archives: RefCell<Vec<Source>>,
    online: Cell<bool>,
    fields: [NodeIdx; 4],
    picking_archive: Cell<Option<bool>>,
    changed: Signal<()>,
    status: Signal<Arc<str>>,
    // Cleanup runs after the editor's signals have been disposed. Keep the
    // in-flight handle alive until cleanup can stop the request and its reply.
    job: Cell<Option<MutationId>>,
}

impl Editor {
    fn fields(&self, w: &World) -> [String; 4] {
        self.fields
            .map(|n| w.field_text(n).unwrap_or_default().to_owned())
    }
    fn draft(&self, w: &World) -> Result<Draft, &'static str> {
        let [server, version, zoom, storage] = self.fields(w);
        Ok(Draft {
            server,
            version,
            zoom: zoom
                .trim()
                .parse()
                .map_err(|_| "Enter a whole zoom level")?,
            storage: storage
                .trim()
                .parse()
                .map_err(|_| "Enter a storage limit in MiB")?,
            online: self.online.get(),
            directory: self.directory.borrow().clone(),
            archives: self.archives.borrow().clone(),
        })
    }
    pub fn ready(&self, request: &Request) -> bool {
        self.job.get().is_none() && match request {
            Request::Load => true,
            Request::Save {revision, ..} => self.snapshot.borrow().as_ref()
                .is_some_and(|current| current.revision == *revision),
        }
    }
    pub fn request(self: &Rc<Self>, w: &mut World, request: Request) {
        if self.job.get().is_some() {
            return;
        }
        let Some(request) = crate::behavior::review(w, self.item, self, request) else { return };
        let Ok(json) = serde_json::to_string(&request) else {
            return;
        };
        let id = w.run(Some(self.item), None, &format!("{PREFIX}{json}"));
        self.job.set(Some(id));
        w.notify(self.status.id);
        let before = self.fields(w);
        let sources = (
            self.directory.borrow().clone(),
            self.archives.borrow().clone(),
            self.online.get(),
        );
        let p = self.clone();
        w.on_run_end(id, move |w, state| {
            p.job.set(None);
            w.notify(p.status.id);
            if let Some(snapshot) = state.reply().and_then(|r| r.get::<Arc<Snapshot>>()) {
                let after = p.fields(w);
                let draft = &snapshot.draft;
                for (i, value) in [
                    &draft.server,
                    &draft.version,
                    &draft.zoom.to_string(),
                    &draft.storage.to_string(),
                ]
                .into_iter()
                .enumerate()
                {
                    if after[i] == before[i] {
                        w.set_field_text(p.fields[i], value);
                    }
                }
                let old = p.snapshot.borrow().clone();
                let remap = |source: &Source| {
                    if let Source::Saved(idx) = source {
                        let name = old.as_ref()?.names.get(*idx)?;
                        return snapshot
                            .names
                            .iter()
                            .position(|v| v == name)
                            .map(Source::Saved);
                    }
                    Some(source.clone())
                };
                let current = p.directory.borrow().clone();
                p.directory.replace(if current == sources.0 {
                    draft.directory.clone()
                } else {
                    current.as_ref().and_then(remap)
                });
                let current = p.archives.borrow().clone();
                p.archives.replace(if current == sources.1 {
                    draft.archives.clone()
                } else {
                    current.iter().filter_map(remap).collect()
                });
                if p.online.get() == sources.2 {
                    p.online.set(draft.online);
                }
                p.snapshot.replace(Some(snapshot.clone()));
                let note =
                    snapshot
                        .warning
                        .as_deref()
                        .unwrap_or(if matches!(request, Request::Load) {
                            "Map sources loaded"
                        } else {
                            "Map sources verified and saved"
                        });
                w.set(p.status, note.into());
                w.notify(p.changed.id);
            } else {
                w.set(
                    p.status,
                    match state {
                        RunState::Failed(e) => e.clone(),
                        _ => "Map request stopped".into(),
                    },
                );
            }
            w.forget_run(id);
        });
    }
    fn pick(&self, w: &mut World, archive: bool) {
        if self.picking_archive.get().is_some() || self.job.get().is_some() {
            return;
        }
        self.picking_archive.set(Some(archive));
        w.pick_file(self.item, FileMode::Read, FileScope::Folder, false);
    }
    fn name(&self, s: &Source) -> String {
        match s {
            Source::Pack { name, .. } => name.clone(),
            Source::Saved(i) => self
                .snapshot
                .borrow()
                .as_ref()
                .and_then(|s| s.names.get(*i))
                .cloned()
                .unwrap_or_default(),
        }
    }
}

pub fn settings(w: &mut World, parent: NodeIdx) {
    let item = w.rows.item[parent as usize];
    let parent = look::column(w, parent, 8.);
    w.part_key(parent, "geist-authority");
    look::label(w, parent, look::SECTION, look::INK, "Map sources");
    let fields = [
        "Supporting HTTPS tile server with {z}/{x}/{y}",
        "External dataset version",
        "Maximum data zoom",
        "Downloaded map storage limit (MiB)",
    ]
    .map(|name| crate::parts::field(w, parent, name, "", 2048));
    let p = Rc::new(Editor {
        item,
        fields,
        snapshot: Default::default(),
        directory: Default::default(),
        archives: Default::default(),
        online: Cell::new(false),
        picking_archive: Cell::new(None),
        changed: w.signal(()),
        status: w.signal("Loading map sources".into()),
        job: Cell::new(None),
    });
    crate::behavior::mount(w, item, parent, &p);
    let panel = p.clone();
    w.on_shell(Rc::new(move |w, event| match event {
        ShellEvent::FileGranted { item, grants } if *item == panel.item => {
            if let (Some(archive), Some(g)) = (panel.picking_archive.take(), grants.first()) {
                let source = Source::Pack {
                    name: g.name.to_string(),
                    grant: g.source.to_string(),
                };
                if archive {
                    if panel.archives.borrow().len() >= 16 {
                        w.set(panel.status, "At most 16 archives".into());
                        return;
                    }
                    panel.archives.borrow_mut().push(source);
                } else {
                    panel.directory.replace(Some(source));
                }
                w.notify(panel.changed.id);
            }
        }
        ShellEvent::FileRefused { item, reason }
            if *item == panel.item && panel.picking_archive.take().is_some() =>
        {
            w.set(panel.status, reason.clone().into())
        }
        _ => (),
    }));
    let controls = crate::parts::row(w, parent);
    for (label, archive) in [
        ("Choose tile pack folder", false),
        ("Add PMTiles pack folder", true),
    ] {
        let panel = p.clone();
        crate::parts::button(w, controls, label, false, move |w| panel.pick(w, archive));
    }
    let panel = p.clone();
    w.effect(move |w| {
        w.get(panel.changed);
        if let Some(source) = panel.directory.borrow().as_ref() {
            look::label(w, parent, look::SMALL, look::INK, &panel.name(source));
            let p = panel.clone();
            crate::parts::button(w, parent, "Remove tile folder", false, move |w| {
                p.directory.take();
                w.notify(p.changed.id);
            });
        }
        for (i, source) in panel.archives.borrow().iter().enumerate() {
            let p = panel.clone();
            crate::parts::button(
                w,
                parent,
                &format!("Remove archive · {}", panel.name(source)),
                false,
                move |w| {
                    let mut a = p.archives.borrow_mut();
                    if i < a.len() {
                        a.remove(i);
                    }
                    drop(a);
                    w.notify(p.changed.id);
                },
            );
        }
        let p = panel.clone();
        crate::parts::button(
            w,
            parent,
            if p.online.get() {
                "External downloads: on"
            } else {
                "External downloads: off"
            },
            false,
            move |w| {
                p.online.set(!p.online.get());
                w.notify(p.changed.id);
            },
        );
    });
    let panel = p.clone();
    crate::parts::button(w, parent, "Use public VersaTiles source", false, move |w| {
        if let Some(s) = panel.snapshot.borrow().as_ref() {
            w.set_field_text(panel.fields[0], &s.preset.0);
            w.set_field_text(panel.fields[1], &s.preset.1);
        }
    });
    let row = crate::parts::row(w, parent);
    let panel = p.clone();
    crate::parts::button(w, row, "Save", false, move |w| {
        let revision = panel.snapshot.borrow().as_ref().map(|s| s.revision);
        if let Some(revision) = revision {
            match panel.draft(w) {
                Ok(draft) => panel.request(w, Request::Save { revision, draft }),
                Err(e) => w.set(panel.status, e.into()),
            }
        }
    });
    let panel = p.clone();
    crate::parts::button(w, row, "Reload map sources", false, move |w| {
        panel.request(w, Request::Load)
    });
    let panel = p.clone();
    crate::parts::button(w, row, "Cancel import", false, move |w| {
        if let Some(id) = panel.job.get() {
            w.stop(id);
        }
    });
    look::paragraph(
        w,
        parent,
        crate::parts::CAPTION,
        look::INK,
        "Zooming downloads missing detail automatically when external downloads are on. Local tiles are used first. The overview always works offline.",
    );
    let panel = p.clone();
    look::status(w, parent, "Map sources", move |w| {
        let status = w.get(panel.status);
        if let Some(state) = panel.job.get().and_then(|id| w.run_state(id)) {
            if let Some(progress) = state.progress() {
                return progress
                    .note
                    .clone()
                    .unwrap_or_else(|| "Checking map sources…".into());
            }
        }
        status
    });
    let panel = p.clone();
    w.on_cleanup(move |w| {
        if let Some(id) = panel.job.take() {
            w.forget_run(id);
        }
    });
    p.request(w, Request::Load);
}

pub mod castle;
pub mod feed;
pub mod navigation;

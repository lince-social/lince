//! The Sands (`lince-sands`) in the program, on the component seam (P-69, `store::COMPONENTS`):
//! installed once in Content; the Square, the Plain text Sand, the Editable text Sand, the Image
//! Sand and the Link Sand added from the store and saved with their settings; what a drop becomes
//! placed where it was dropped — dropped text as an Editable text Sand, a dropped picture as an
//! Image Sand, a dropped address as a Link Sand (the file components' chooser asks, `files`); a Link
//! Sand's address opened in the user's browser.
//!
//! **A dropped 3D model** (GLB, glTF with its resources embedded, `.gcloud`) is read through its
//! grant, written into the data directory's asset folder under a new id on a worker, and placed as
//! the saved scene's model or splat cloud with its 3D record (`Content::Model`, `Content::Splat`,
//! `Spatial::Instance`): the Stage imports it as it does a saved one (`world3d`, P-47). It shows
//! in a 3D workspace; in a flat one it is its card until the workspace is turned to 3D.
//!
//! **A Sand's settings are read only when they changed**: the Sands count every change of what an
//! item saves (`Sands::version`), and the reader gives back what it made last until that count
//! moves, so a turn pays one comparison per Sand and typing pays one settings list per turn.
//!
//! **An Image Sand's picture is saved as its source**: a grant's (`file:<token>`, which says
//! nothing of the path) or an address. The grant itself lives in the backend: after a restart it
//! is there again only for a pinned element (`grants`, P-39); any other Image Sand of a file
//! shows its placeholder until the picture is chosen again.
//!
//! The Sands have no default elements.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_files::drop::{self, Choice, Dropped, PlaceDropped, Shape};
use lince_sands::media::{self, ImageDef, LinkDef};
use lince_sands::sand::{self, SandDef};
use lince_sands::{Kind, Sands};
use lince_scene::{Content, InstanceSpec, Pid, SceneOp, Spatial, Text, Value};
use lince_workspace::model::StoreGroup;

use crate::adding::{NewItem, Request, World3d};
use crate::saving::Settings;
use crate::store::{ComponentKinds, Entry};

/// The saved scene's kinds of the Sands (`Content::Native`). The first three are one component with
/// different starting settings.
pub const SQUARE: &str = "sands.square";
pub const TEXT: &str = "sands.text";
pub const EDITABLE: &str = "sands.editable";
pub const IMAGE: &str = "sands.image";
pub const LINK: &str = "sands.link";
pub const OVERVIEW: &str = "sands.overview";
/// The workspace setting that says the Sands have seen it (they have no default elements).
pub const SEEDED: &str = "sands.seeded";

/// The store's entries of the Sands.
pub const ENTRIES: [Entry; 6] = [
    Entry {
        kind: SQUARE,
        name: "Square",
        description: "Empty space, or a button that sends its event.",
        size: sand::SQUARE_SIZE,
        group: StoreGroup::Sands,
    },
    Entry {
        kind: TEXT,
        name: "Plain text",
        description: "Text to read.",
        size: sand::TEXT_SAND_SIZE,
        group: StoreGroup::Sands,
    },
    Entry {
        kind: EDITABLE,
        name: "Editable text",
        description: "Text you can type into, up to 4096 characters.",
        size: sand::TEXT_SAND_SIZE,
        group: StoreGroup::Sands,
    },
    Entry {
        kind: IMAGE,
        name: "Image Sand",
        description: "A PNG, JPEG, GIF or WebP picture. Display only; no Record is created.",
        size: media::IMAGE_SIZE,
        group: StoreGroup::Sands,
    },
    Entry {
        kind: LINK,
        name: "Link Sand",
        description: "A web address that opens in your browser.",
        size: media::LINK_SIZE,
        group: StoreGroup::Sands,
    },
    Entry {
        kind: OVERVIEW,
        name: "Overview",
        description: "Open the workspace and window overview.",
        size: lince_sands::overview::SIZE,
        group: StoreGroup::Sands,
    },
];

/// The Sands on the component seam.
pub const COMPONENTS: ComponentKinds = ComponentKinds {
    is_kind,
    is_default,
    declare,
    forget,
    starting: starting_settings,
    seeded: SEEDED,
    seed_ops,
};

/// The settings of the Sands' items.
pub mod key {
    /// A Square's name, the event a click sends, the name of the Squares a click shows or hides,
    /// and whether it sends hover events.
    pub const NAME: &str = "sand.name";
    pub const EVENT: &str = "sand.event";
    pub const TOGGLES: &str = "sand.toggles";
    pub const LOCAL_TARGET: &str = "sand.local-target";
    pub const HOVER: &str = "sand.hover";
    /// A Sand's text areas, as JSON (`[{"editable","rect","wrap","overflow","text"}]`, at most
    /// 128).
    pub const AREAS: &str = "sand.areas";
    /// An Image Sand's source and the name shown for it.
    pub const IMAGE_SOURCE: &str = "image.source";
    pub const IMAGE_NAME: &str = "image.name";
    /// A Link Sand's address.
    pub const LINK_URL: &str = "link.url";
}

/// The largest saved list of areas read, and the longest source kept.
const MAX_AREAS_BYTES: usize = 4 << 20;
const MAX_SOURCE_BYTES: usize = 8192;
const MAX_NAME_BYTES: usize = 255;
/// The most bytes of a dropped 3D model that are read (the backend's limit for a local file).
const MAX_MODEL_BYTES: u64 = 64 << 20;
/// The size of a model's card, and the scale a dropped model starts at (units a metre).
const MODEL_SIZE: [f32; 2] = [100.0, 100.0];
const MODEL_SCALE: f32 = 100.0;
const EMBEDDED: &str =
    "This glTF names files beside it. Drop a GLB, or a glTF with its resources embedded.";

pub fn is_kind(kind: &str) -> bool {
    matches!(kind, SQUARE | TEXT | EDITABLE | IMAGE | LINK | OVERVIEW)
}

pub fn is_default(_kind: &str) -> bool {
    false
}

pub fn seed_ops(_workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    Vec::new()
}

/// What a new Sand of the store starts with (S1, S20, S21): a Square nothing, a text Sand its one
/// area.
pub fn starting_settings(kind: &str) -> Settings {
    match kind {
        TEXT => sand_settings(&SandDef::plain_text()),
        EDITABLE => sand_settings(&SandDef::editable_text(sand::EDITABLE_TEXT_START)),
        _ => Vec::new(),
    }
}

/// What the program keeps of the Sands in Content (`World::ext`).
pub struct Installed {
    pub sands: Sands,
    /// What each item's reader made last, with the count of changes it was made at.
    read: RefCell<HashMap<ItemId, (u64, Settings)>>,
    /// Where another program's drag was just dropped on the bare canvas, until what it becomes
    /// is placed ([`outside_drop_at`], [`take_outside_drop`]).
    dropped_at: Cell<Option<[f64; 2]>>,
    /// The data directory's asset folder, where a dropped model is written.
    assets: std::path::PathBuf,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("sands::Installed").finish_non_exhaustive()
    }
}

/// Installs the Sands in Content: their part of the drop chooser (the file components host it), what
/// the chooser's choice places of theirs, and a Link Sand's "Open in browser". `assets`: the data
/// directory's asset folder (`world3d::assets_dir`), for a dropped 3D model.
pub fn install(w: &mut World, assets: std::path::PathBuf) -> Rc<Installed> {
    let installed = Rc::new(Installed {
        sands: Sands::install(w),
        read: RefCell::default(),
        dropped_at: Cell::new(None),
        assets,
    });
    w.set_ext(installed.clone());
    w.set_ext(Rc::new(lince_component_hosts::DroppedModels));
    let preview = installed.sands.clone();
    w.set_ext(Rc::new(lince_component_hosts::DroppedSands(Rc::new(
        move |w: &mut World, parent: NodeIdx, source: &str, name: &str| {
            preview.drop_preview(w, parent, source, name)
        },
    ))));
    let squares = installed.sands.squares().clone();
    w.set_ext(Rc::new(lince_component_hosts::SandSettings(Rc::new(
        move |w: &mut World, parent: NodeIdx, item: ItemId| {
            lince_sands::settings::panel(w, parent, &squares, item)
        },
    ))));
    let squares = installed.sands.squares().clone();
    w.set_ext(Rc::new(lince_component_hosts::SandText(Rc::new(
        move |w: &mut World, parent: NodeIdx, item: ItemId| {
            lince_sands::settings::text_page(w, parent, &squares, item)
        },
    ))));
    let root = w.rt.root();
    let place = w.rt.event_name(drop::PLACE_DROPPED);
    let open = w.rt.event_name(media::OPEN_IN_BROWSER);
    w.within(root, |w| {
        w.listen(place, |w, msg| {
            if let Some(choice) = msg.payload.downcast_ref::<PlaceDropped>() {
                place_dropped(w, choice);
            }
        });
        w.listen(open, |w, msg| {
            if let Some(url) = msg.payload.downcast_ref::<Arc<str>>()
                && let Err(why) = open_in_browser(url)
            {
                w.notices.push(Arc::from(format!("Link Sand: {why}")));
            }
        });
    });
    installed
}

/// Another program's drag was dropped on the bare canvas at `at` of its world (posted by the
/// Program's Stage side before what was dropped): what comes of it is placed there.
pub fn outside_drop_at(w: &mut World, at: [f64; 2]) {
    if let Some(i) = w.ext::<Installed>() {
        i.dropped_at.set(Some(at));
    }
}

/// Where the last drop from another program landed, once.
pub fn take_outside_drop(w: &mut World) -> Option<[f64; 2]> {
    w.ext::<Installed>().and_then(|i| i.dropped_at.take())
}

/// An Editable text Sand holding `text` (its first 4,096 characters), at `at` of the canvas's
/// world, or at the centre of the view: what dropped text, a text file or a kept address becomes
/// (the file components' ED8).
pub fn text_sand(w: &mut World, text: &str, at: Option<[f64; 2]>) {
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(EDITABLE),
        },
        [0.0, 0.0],
        sand::DROPPED_TEXT_SIZE,
        "Text",
    );
    crate::store::add_at(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings: sand_settings(&SandDef::editable_text(text)),
        }],
        at,
    );
}

/// The last part of an address's path, to show as a picture's name.
fn name_of_url(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(url)
}

/// The Sands' share of the chooser's choice (the file components place the rest): a picture — a
/// granted file's or an address's — as an Image Sand, an address as a Link Sand; where it was
/// dropped, as one user action.
fn place_dropped(w: &mut World, choice: &PlaceDropped) {
    if let (Dropped::File { place, name }, Choice::Show(Shape::Model)) =
        (&choice.what, choice.choice)
    {
        if !place.is_empty() {
            place_model(w, place, name, choice.at);
        }
        return;
    }
    let (kind, size, title, settings) = match (&choice.what, choice.choice) {
        (Dropped::File { place, name }, Choice::Show(Shape::Image)) if !place.is_empty() => (
            IMAGE,
            media::IMAGE_SIZE,
            &**name,
            image_settings(&ImageDef {
                source: place.clone(),
                name: name.clone(),
            }),
        ),
        (Dropped::Link(url), Choice::Show(Shape::Image)) => (
            IMAGE,
            media::IMAGE_SIZE,
            name_of_url(url),
            image_settings(&ImageDef {
                source: url.clone(),
                name: Arc::from(name_of_url(url)),
            }),
        ),
        (Dropped::Link(url), Choice::Link) => (
            LINK,
            media::LINK_SIZE,
            media::LINK_TITLE,
            link_settings(&LinkDef { url: url.clone() }),
        ),
        _ => return,
    };
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(kind),
        },
        [0.0, 0.0],
        size,
        title,
    );
    crate::store::add_at(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings,
        }],
        choice.at,
    );
}

/// A dropped 3D model (M34): its file read through its grant, written into the asset folder on a
/// worker, then placed where it was dropped.
pub(crate) fn place_model(w: &mut World, place: &Arc<str>, name: &Arc<str>, at: Option<[f64; 2]>) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let extension = name
        .rsplit_once('.')
        .map_or("", |(_, e)| e)
        .to_ascii_lowercase();
    if !matches!(extension.as_str(), "glb" | "gltf" | "gcloud") {
        return;
    }
    let (fetch, root, name) = (w.fetch(place, MAX_MODEL_BYTES), w.rt.root(), name.clone());
    let done = Cell::new(false);
    w.within(root, |w| {
        w.effect(move |w| {
            if done.get() {
                return;
            }
            let Some(got) = w.fetched(fetch) else { return };
            done.set(true);
            let (assets, name, extension) = (i.assets.clone(), name.clone(), extension.clone());
            w.untrack(move |w| {
                w.cancel_fetch(fetch);
                match got {
                    Ok(bytes) => {
                        let kind = extension.clone();
                        w.job(
                            move || {
                                store_model(&assets, &bytes, &kind).map(|asset| {
                                    (
                                        asset,
                                        (kind != "gcloud")
                                            .then(|| {
                                                crate::model_picture::footprint(&bytes, MODEL_SCALE)
                                            })
                                            .flatten(),
                                    )
                                })
                            },
                            move |w, stored| match stored {
                                Ok((asset, size)) => {
                                    add_model(w, &asset, &extension, &name, at, true, size)
                                }
                                Err(why) => w.notices.push(Arc::from(why)),
                            },
                        );
                    }
                    Err(why) => w.notices.push(why),
                }
            });
        });
    });
}

/// Checks a dropped model's bytes by its extension — a GLB by its magic, a glTF as JSON whose
/// buffers and images are embedded (a file's grant reaches that one file) — and writes them as
/// `<assets>/<new 32-hex id>/source.<extension>`; the id, or why not. Runs on a worker.
fn store_model(assets: &std::path::Path, bytes: &[u8], extension: &str) -> Result<String, String> {
    match extension {
        "glb" if !bytes.starts_with(b"glTF") => return Err("This file is not a GLB model.".into()),
        "gltf" => {
            let json: serde_json::Value = serde_json::from_slice(bytes)
                .map_err(|_| "This file is not a glTF model.".to_string())?;
            let beside = |list: &str| {
                json.get(list)
                    .and_then(serde_json::Value::as_array)
                    .is_some_and(|l| {
                        l.iter().any(|e| {
                            e.get("uri")
                                .and_then(serde_json::Value::as_str)
                                .is_some_and(|uri| !uri.starts_with("data:"))
                        })
                    })
            };
            if beside("buffers") || beside("images") {
                return Err(EMBEDDED.into());
            }
        }
        _ => {}
    }
    let id = format!("{:032x}", Pid::generate().0);
    let dir = assets.join(&id);
    let written = std::fs::create_dir_all(&dir).and_then(|()| {
        let part = dir.join("source.part");
        std::fs::write(&part, bytes)?;
        std::fs::rename(&part, dir.join(format!("source.{extension}")))
    });
    match written {
        Ok(()) => Ok(id),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dir);
            Err(format!("The model could not be kept ({e})."))
        }
    }
}

/// The data directory's asset folder, where models are kept.
pub(crate) fn assets(w: &World) -> Option<std::path::PathBuf> {
    w.ext::<Installed>().map(|i| i.assets.clone())
}

/// A GLB model the program carries (the Showoff's sculpture): written into the asset folder on a
/// worker, then placed at `at` of the canvas's world as a dropped one is, without a word.
pub(crate) fn place_model_bytes(
    w: &mut World,
    bytes: &'static [u8],
    name: &'static str,
    at: [f64; 2],
) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let assets = i.assets.clone();
    w.job(
        move || {
            store_model(&assets, bytes, "glb")
                .map(|asset| (asset, crate::model_picture::footprint(bytes, MODEL_SCALE)))
        },
        move |w, stored| match stored {
            Ok((asset, size)) => add_model(w, &asset, "glb", name, Some(at), false, size),
            Err(why) => w.notices.push(Arc::from(why)),
        },
    );
}

/// Places several copies of one model package: `bytes` stored once, then one placement of that
/// asset per name, each at its point of the canvas's world (the Laboratory's mesh copies).
pub(crate) fn place_model_copies(
    w: &mut World,
    bytes: &'static [u8],
    copies: &'static [(&'static str, [f64; 2])],
) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let assets = i.assets.clone();
    w.job(
        move || {
            store_model(&assets, bytes, "glb")
                .map(|asset| (asset, crate::model_picture::footprint(bytes, MODEL_SCALE)))
        },
        move |w, stored| match stored {
            Ok((asset, size)) => {
                for (name, at) in copies {
                    add_model(w, &asset, "glb", name, Some(*at), false, size);
                }
            }
            Err(why) => w.notices.push(Arc::from(why)),
        },
    );
}

/// Adds the model of asset `asset` at `at` of the canvas's world (the centre of the view without
/// one), as one user action: the placement and its 3D record in one batch. `say`: a flat
/// workspace says where it shows. `size`: the model seen from above at its scale
/// (`model_picture::footprint`), its element's size; the card's without one.
fn add_model(
    w: &mut World,
    asset: &str,
    extension: &str,
    name: &str,
    at: Option<[f64; 2]>,
    say: bool,
    size: Option<[f32; 2]>,
) {
    let Some(p) = w.ext::<crate::store::Placing>() else {
        return;
    };
    let Some(adder) = p.adder.clone() else { return };
    let source = Text::from(asset);
    let content = if extension == "gcloud" {
        Content::Splat { source }
    } else {
        Content::Model { source }
    };
    let placement = crate::adding::new_placement(
        content,
        [0.0, 0.0],
        size.filter(|s| s.iter().all(|v| v.is_finite() && *v >= 1.0))
            .unwrap_or(MODEL_SIZE),
        name,
    );
    let kept = NewItem {
        placement: placement.clone(),
        area: None,
        settings: Vec::new(),
    };
    let record = (
        placement.pid,
        Spatial::Instance(InstanceSpec {
            scale: MODEL_SCALE,
            budget: None,
        }),
    );
    let sent = adder.send_at(
        at,
        Request {
            items: vec![NewItem {
                placement,
                area: None,
                settings: Vec::new(),
            }],
            groups: Vec::new(),
            world: World3d {
                materials: Vec::new(),
                records: vec![record],
            },
            view: p.view,
            poster: w.poster(),
            done: Box::new(move |w: &mut World, ids: &[Option<ItemId>]| {
                if let Some(item) = ids.first().copied().flatten() {
                    crate::store::declare(w, item, &kept);
                }
            }),
        },
    );
    let spatial = w
        .peek(p.workspace.model().spatial)
        .is_some_and(|shown| shown.get(&p.canvas.get()).copied().unwrap_or(false));
    if sent && !spatial && say {
        w.notices.push(Arc::from(
            "The 3D model is placed. It shows when this workspace is in 3D.",
        ));
    }
}

/// Opens `url` in the user's browser (M24): checked again here, since any component may send the
/// event; started as a program of the user's, at the process's own priority and without the
/// Stage's driver settings, and reaped by a short thread.
fn open_in_browser(url: &str) -> Result<(), String> {
    let url = media::web_url(url).map_err(str::to_string)?;
    let mut command = std::process::Command::new("xdg-open");
    command
        .arg(&*url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    lince_stage::gpu::driver_env::remove_from(&mut command);
    let mut child = crate::launch::at_base(|| command.spawn())
        .map_err(|e| format!("the browser could not be started ({e})"))?;
    std::thread::Builder::new()
        .name("open-link".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn text<'a>(settings: &'a [(Text, Value)], key: &str) -> Option<&'a str> {
    settings
        .iter()
        .find(|(k, _)| &**k == key)
        .and_then(|(_, v)| {
            if let Value::Text(t) = v {
                Some(&**t)
            } else {
                None
            }
        })
}

/// A Sand from its saved settings (S26); `kind`: the store kind, whose starting areas a Sand
/// without saved ones gets. What does not read comes back as a new Sand's.
pub fn sand_def(kind: &str, settings: &[(Text, Value)]) -> SandDef {
    let name = |key: &str| sand::name(text(settings, key).unwrap_or(""));
    let areas = match text(settings, key::AREAS) {
        Some(json) if json.len() <= MAX_AREAS_BYTES => sand::areas_from_json(json),
        Some(_) => Vec::new(),
        None => match kind {
            TEXT => SandDef::plain_text().areas,
            EDITABLE => SandDef::editable_text("").areas,
            _ => Vec::new(),
        },
    };
    SandDef {
        name: name(key::NAME),
        event: name(key::EVENT),
        toggles: name(key::TOGGLES),
        local_target: settings.iter().find_map(|(k, v)| match v {
            Value::Pid(p) if &**k == key::LOCAL_TARGET => Some(p.0),
            _ => None,
        }),
        hover: settings
            .iter()
            .any(|(k, v)| &**k == key::HOVER && matches!(v, Value::Bool(true))),
        areas,
    }
    .cleaned()
}

/// The settings that save a Sand (S26).
pub fn sand_settings(d: &SandDef) -> Settings {
    let mut saved = vec![
        (Text::from(key::NAME), Value::Text(Text::from(&*d.name))),
        (Text::from(key::EVENT), Value::Text(Text::from(&*d.event))),
        (
            Text::from(key::TOGGLES),
            Value::Text(Text::from(&*d.toggles)),
        ),
        (Text::from(key::HOVER), Value::Bool(d.hover)),
        (
            Text::from(key::AREAS),
            Value::Text(Text::from(sand::areas_json(&d.areas).as_str())),
        ),
    ];
    if let Some(target) = d.local_target {
        saved.push((key::LOCAL_TARGET.into(), Value::Pid(Pid(target))));
    }
    saved
}

/// An Image Sand from its saved settings (M8): a source over its limit is none.
pub fn image_def(settings: &[(Text, Value)]) -> ImageDef {
    let source = text(settings, key::IMAGE_SOURCE)
        .filter(|s| s.len() <= MAX_SOURCE_BYTES && !s.contains('\0'))
        .unwrap_or("");
    let name = text(settings, key::IMAGE_NAME)
        .filter(|n| n.len() <= MAX_NAME_BYTES)
        .unwrap_or("");
    ImageDef {
        source: Arc::from(source),
        name: Arc::from(name),
    }
}

pub fn image_settings(d: &ImageDef) -> Settings {
    vec![
        (
            Text::from(key::IMAGE_SOURCE),
            Value::Text(Text::from(&*d.source)),
        ),
        (
            Text::from(key::IMAGE_NAME),
            Value::Text(Text::from(&*d.name)),
        ),
    ]
}

/// A Link Sand from its saved settings (M25): an address that is not one is none.
pub fn link_def(settings: &[(Text, Value)]) -> LinkDef {
    LinkDef {
        url: text(settings, key::LINK_URL)
            .and_then(|u| media::web_url(u).ok())
            .unwrap_or_default(),
    }
}

pub fn link_settings(d: &LinkDef) -> Settings {
    vec![(Text::from(key::LINK_URL), Value::Text(Text::from(&*d.url)))]
}

fn settings_of(kind: &Kind) -> Settings {
    match kind {
        Kind::Sand(d) => sand_settings(d),
        Kind::Image(d) => image_settings(d),
        Kind::Link(d) => link_settings(d),
        Kind::Overview => Vec::new(),
    }
}

/// Declares item `item` of a Sand's kind, the placement `pid` with `settings`: its builder from
/// its kind and settings, its settings watched for saving; false for another kind (or before the
/// Sands are installed).
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    ws: u8,
) -> bool {
    let Some(i) = w.ext::<Installed>() else {
        return false;
    };
    let declared = match kind {
        SQUARE | TEXT | EDITABLE => Kind::Sand(sand_def(kind, settings)),
        IMAGE => Kind::Image(image_def(settings)),
        LINK => Kind::Link(link_def(settings)),
        OVERVIEW => Kind::Overview,
        _ => return false,
    };
    if matches!(declared, Kind::Sand(_)) {
        i.sands.squares().placed(w, item, pid.0, ws);
    }
    let builder = i.sands.declare(w, item, declared.clone());
    if kind == SQUARE {
        crate::geist::media::register_square(w, item);
    }
    let (installed, kept) = (i.clone(), declared);
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w: &mut World, item| {
            let version = installed.sands.version(w, item);
            if let (Some(v), Some((at, made))) = (version, installed.read.borrow().get(&item))
                && v == *at
            {
                return made.clone();
            }
            let made = settings_of(
                &installed
                    .sands
                    .settings(w, item)
                    .unwrap_or_else(|| kept.clone()),
            );
            if let Some(v) = version {
                installed.read.borrow_mut().insert(item, (v, made.clone()));
            }
            made
        }),
    );
    w.add_item(item, title, builder);
    true
}

/// Items removed: what the Sands kept for them goes.
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    for &item in items {
        crate::geist::media::forget(w, item);
        i.sands.close(w, item);
        i.read.borrow_mut().remove(&item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lince_sands::sand::{TextArea, TextOverflow};

    #[test]
    fn a_sands_settings_round_trip() {
        let d = SandDef {
            name: "reply".into(),
            event: "asked".into(),
            toggles: "answer".into(),
            local_target: None,
            hover: true,
            areas: vec![
                TextArea::new(false, "Read \"me\""),
                TextArea {
                    wrap: false,
                    overflow: TextOverflow::Grow,
                    ..TextArea::placed(true)
                },
            ],
        };
        assert_eq!(sand_def(SQUARE, &sand_settings(&d)), d, "S26");
        assert_eq!(
            sand_def(SQUARE, &starting_settings(SQUARE)),
            SandDef::square()
        );
        assert_eq!(
            sand_def(TEXT, &starting_settings(TEXT)),
            SandDef::plain_text()
        );
        assert_eq!(
            sand_def(EDITABLE, &[]),
            SandDef::editable_text(""),
            "no saved areas: the kind's own"
        );
        let bad = [
            (Text::from(key::AREAS), Value::Text(Text::from("not json"))),
            (Text::from(key::NAME), Value::Text(Text::from("a\nb"))),
        ];
        assert_eq!(sand_def(TEXT, &bad), SandDef::square());
        assert!(is_kind(SQUARE) && is_kind(LINK) && !is_kind("editor") && !is_default(SQUARE));
        assert!(ENTRIES.iter().all(|e| is_kind(e.kind)));
    }

    #[test]
    fn a_picture_and_a_link_come_back() {
        let image = ImageDef {
            source: "file:0123456789abcdef0123456789abcdef".into(),
            name: "cat.png".into(),
        };
        assert_eq!(image_def(&image_settings(&image)), image, "M8");
        assert_eq!(image_def(&[]), ImageDef::default());
        let link = LinkDef {
            url: "https://example.org/a".into(),
        };
        assert_eq!(link_def(&link_settings(&link)), link, "M25");
        assert_eq!(
            link_def(&[(
                Text::from(key::LINK_URL),
                Value::Text(Text::from("ftp://example.org"))
            )]),
            LinkDef::default()
        );
        assert_eq!(
            (
                name_of_url("https://example.org/a/cat.png?x=1"),
                name_of_url("https://example.org/")
            ),
            ("cat.png", "example.org")
        );
        assert!(
            open_in_browser("file:///etc/passwd").is_err(),
            "only a web address opens"
        );
    }

    #[test]
    fn a_dropped_model_is_checked_and_written_under_a_new_id() {
        let dir = std::env::temp_dir().join(format!("lince-sands-{:032x}", Pid::generate().0));
        assert_eq!(
            store_model(&dir, b"not a model", "glb"),
            Err("This file is not a GLB model.".into())
        );
        assert_eq!(
            store_model(&dir, br#"{"buffers":[{"uri":"mesh.bin"}]}"#, "gltf"),
            Err(EMBEDDED.into())
        );
        assert!(store_model(&dir, b"{", "gltf").is_err());
        let id = store_model(&dir, br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"data:application/octet-stream;base64,AA=="}]}"#, "gltf").expect("an embedded glTF");
        assert_eq!(id.len(), 32);
        assert!(
            dir.join(&id).join("source.gltf").is_file()
                && !dir.join(&id).join("source.part").exists()
        );
        let glb = store_model(&dir, b"glTF\x02\0\0\0", "glb").expect("a GLB");
        assert!(glb != id && dir.join(&glb).join("source.glb").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

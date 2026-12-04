//! The Insight components (`lince-insight`) in the program (P-69's seam, as `life`): installed
//! once in Content, their pages given to the edit panel through the shared keys
//! (`lince_component_hosts`, EL-57) — the Information page, Inspection's toggles and the influence
//! report — and the Source view placed when a component emits "open-source", saved with its address.
//!
//! What the components ask of the program by events is heard here too: a web page a source names
//! ("open-link") goes to the file components' chooser as a dropped link does; a media file
//! ("open-resource") opens in the component that shows it, as far as that component exists; "Save and
//! restart" ("restart-for-update") ends the run once the user's work is saved, and the main thread
//! starts the new program file ([`Restart`]); the Laboratory ("open-laboratory") runs the driver's
//! interface suite in a process and on a Cell of its own and says its result
//! (`driver::laboratory`).
//!
//! Insight has no default elements and no store entry (SV1: references open a Source view); its
//! seeding only marks a workspace as seen.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use lince_content::reactive::RtExt;
use lince_content::rows::NodeIdx;
use lince_content::text::session::SaveStatus;
use lince_content::vocab::ItemId;
use lince_content::world::World;
use lince_insight::information;
use lince_insight::source::{self, SourceDef};
use lince_insight::{Insight, Kind};
use lince_scene::{Content, Pid, SceneOp, Text, Value};

use crate::adapter::rows::Interner;
use crate::adding::NewItem;
use crate::saving::Settings;

/// The saved scene's kind of a Source view (`Content::Native`).
pub const SOURCE: &str = "insight.source";
/// The workspace setting that says Insight has seen it (it has no default elements).
pub const SEEDED: &str = "insight.seeded";

/// A Source view's settings (SV81): its address, and whether it opens it when first built — set
/// for a view placed by a reference and cleared at the first save, so a restored view waits for
/// "Open source" (SV83).
const ADDRESS: &str = "source.address";
const OPEN: &str = "source.open";

pub fn is_kind(kind: &str) -> bool {
    kind == SOURCE
}

pub fn is_default(_kind: &str) -> bool {
    false
}

/// Insight has no default elements: the marker alone.
pub fn seed_ops(workspace: Pid, _corner: Option<Pid>) -> Vec<SceneOp> {
    vec![SceneOp::Setting {
        pid: workspace,
        key: Text::from(SEEDED),
        value: Some(Value::Bool(true)),
    }]
}

pub fn starting_settings(_kind: &str) -> Settings {
    Vec::new()
}

/// What the program keeps of Insight in Content (`World::ext`).
pub struct Installed {
    pub insight: Insight,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("insight::Installed").finish_non_exhaustive()
    }
}

/// Installs Insight in Content, gives the edit panel its pages and hears the events that open a
/// Source view or a Record a source names. `session`: the program runs as the desktop session, so
/// an installed update waits for the user to log out (IF16, IF20); `uids` is the adapter's map.
/// The field catalogue must name `lince_insight::FIELDS` already (`fields::FIELDS` does).
pub fn install(w: &mut World, session: bool, uids: Arc<Mutex<Interner>>) -> Rc<Installed> {
    let insight = Insight::install(w);
    insight.set_park_session(w, session);
    let (information, inspection, influence) = (insight.clone(), insight.clone(), insight.clone());
    w.set_ext(Rc::new(lince_component_hosts::InformationPage(Rc::new(
        move |w: &mut World, page: NodeIdx| information.information_page(w, page),
    ))));
    w.set_ext(Rc::new(lince_component_hosts::InspectionToggles(Rc::new(
        move |w: &mut World, row: NodeIdx, workspace: u8| {
            inspection.inspection_toggles(w, row, workspace)
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::InfluenceReport(Rc::new(
        move |w: &mut World, section: NodeIdx, workspace: u8| {
            influence.influence_report(w, section, workspace)
        },
    ))));
    let (card, sync, sources, hand) = (
        insight.clone(),
        insight.clone(),
        insight.clone(),
        insight.clone(),
    );
    w.set_ext(Rc::new(lince_component_hosts::RecordSourceCard(Rc::new(
        move |w: &mut World, parent: NodeIdx, record: u64| {
            card.record_source_card(w, parent, record)
        },
    ))));
    w.set_ext(Rc::new(lince_component_hosts::SyncSources(Rc::new(
        move |w: &mut World, parent: NodeIdx| sources.sources_section(w, parent),
    ))));
    w.set_ext(Rc::new(lince_component_hosts::SyncActivity(Rc::new(
        move |w: &mut World, parent: NodeIdx| sync.sync_activity(w, parent),
    ))));
    w.set_ext(Rc::new(lince_component_hosts::SourcePreview(Rc::new(
        |w: &mut World, parent: NodeIdx, resource: &str| {
            lince_insight::preview::resource_preview(w, parent, resource);
        },
    ))));
    let installed = Rc::new(Installed { insight });
    w.set_ext(installed.clone());
    let root = w.rt.root();
    let open_source = w.rt.event_name(source::OPEN_SOURCE);
    let open_uid = w.rt.event_name(source::OPEN_RECORD_UID);
    let open_record = w.rt.event_name(lince_records::view::OPEN_RECORD);
    let open_link = w.rt.event_name(source::OPEN_LINK);
    let open_resource = w.rt.event_name(source::OPEN_RESOURCE);
    let open_laboratory = w.rt.event_name(information::OPEN_LABORATORY);
    let import_through_sync = w.rt.event_name(lince_insight::sources::IMPORT_THROUGH_SYNC);
    w.within(root, |w| {
        w.listen(import_through_sync, move |w, msg| {
            if let Some(address) = msg.payload.downcast_ref::<Arc<str>>() {
                hand.hand_source(address.clone());
                let castle = crate::sync::SYNC;
                let placement = crate::adding::new_placement(
                    Content::Native {
                        kind: Text::from(castle.kind),
                    },
                    [0.0, 0.0],
                    castle.size,
                    castle.name,
                );
                crate::store::add(
                    w,
                    vec![NewItem {
                        placement,
                        area: None,
                        settings: Vec::new(),
                    }],
                );
            }
        });
        w.listen(open_link, |w, msg| {
            if let Some(address) = msg.payload.downcast_ref::<Arc<str>>() {
                crate::files::canvas_drop(w, "text/uri-list", address.as_bytes());
            }
        });
        w.listen(open_resource, |w, msg| {
            if let Some(resource) = msg.payload.downcast_ref::<Arc<str>>() {
                open_resource_in(w, resource);
            }
        });
        w.listen(open_laboratory, |w, _| crate::driver::laboratory::open(w));
        w.listen(open_source, |w, msg| {
            if let Some(address) = msg.payload.downcast_ref::<Arc<str>>() {
                add_source(w, address);
            }
        });
        w.listen(open_uid, move |w, msg| {
            if let Some(uid) = msg.payload.downcast_ref::<Arc<str>>() {
                let id = uids.lock().unwrap_or_else(PoisonError::into_inner).id(uid);
                w.emit(root, open_record, Rc::new(id));
            }
        });
    });
    installed
}

/// Adds a Source view for `address` at the centre of the view, as one user action.
fn add_source(w: &mut World, address: &Arc<str>) {
    place_source(w, address, true);
}

/// Adds a Source view for `address`; `open`: it opens the address when first built.
fn place_source(w: &mut World, address: &str, open: bool) {
    if address.len() > source::MAX_SAVED_BYTES {
        return;
    }
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(SOURCE),
        },
        [0.0, 0.0],
        source::SIZE,
        "Source",
    );
    let settings = vec![
        (Text::from(ADDRESS), Value::Text(Text::from(address))),
        (Text::from(OPEN), Value::Bool(open)),
    ];
    crate::store::add(
        w,
        vec![NewItem {
            placement,
            area: None,
            settings,
        }],
    );
}

pub const NO_RESOURCE: &str = "This reference names no address to open.";

/// Where a resource a source names opens (SV56–SV58), by its media type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opens {
    /// A Lingua document: a new Source view, filled in and not opened (SV56).
    Source,
    /// Audio, video, a picture or a model (SV56, SV57): the media components'.
    Media,
    /// A PDF, an EPUB and anything else (SV58): the document viewer.
    Document,
}

fn opens(media_type: &str) -> Opens {
    let t = media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match &*t {
        "text/x-lingua" => Opens::Source,
        _ if t.starts_with("audio/")
            || t.starts_with("video/")
            || t.starts_with("image/")
            || t.starts_with("model/") =>
        {
            Opens::Media
        }
        _ => Opens::Document,
    }
}

/// Opens the resource of an "open-resource" event — the backend's resource as JSON text, with
/// its `uri` and `media_type` — at the centre of the view, as one user action.
fn open_resource_in(w: &mut World, resource: &str) {
    let data: serde_json::Value = serde_json::from_str(resource).unwrap_or_default();
    let (Some(uri), media_type) = (
        data["uri"].as_str().filter(|u| !u.is_empty()),
        data["media_type"].as_str().unwrap_or(""),
    ) else {
        return w.notices.push(Arc::from(NO_RESOURCE));
    };
    match opens(media_type) {
        Opens::Source => place_source(w, uri, false),
        Opens::Media => crate::media::embedded::place(w, resource),
        Opens::Document => {
            use lince_files::document;
            let placement = crate::adding::new_placement(
                Content::Native {
                    kind: Text::from(crate::files::DOCUMENT),
                },
                [0.0, 0.0],
                document::SIZE,
                data["title"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .unwrap_or("Document"),
            );
            let settings = vec![(
                Text::from(crate::files::key::DOC_SOURCE),
                Value::Text(Text::from(uri)),
            )];
            crate::store::add(
                w,
                vec![NewItem {
                    placement,
                    area: None,
                    settings,
                }],
            );
        }
    }
}

/// The program's way out for a restart after an update (IF18–IF21): asked for on the Content
/// thread once the user's work is saved, done by the main thread after its normal exit, so what
/// is saved is saved. **Written and compiled, never run.**
#[derive(Clone, Debug)]
pub struct Restart {
    wanted: Arc<AtomicBool>,
    /// Ends the main thread's wait, as a logout does.
    end: mpsc::Sender<()>,
}

impl Restart {
    pub fn new(end: mpsc::Sender<()>) -> Restart {
        Restart {
            wanted: Arc::default(),
            end,
        }
    }

    /// The restart was asked for: after its normal exit the program starts its new file.
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }

    fn ask(&self) {
        self.wanted.store(true, Ordering::Release);
        let _ = self.end.send(());
    }
}

/// How often the restart looks again while text is still being saved, and for how long.
const RESTART_RETRY_NS: u64 = 250_000_000;
const RESTART_TRIES: u32 = 240;
pub const RESTART_WAITS: &str = "The restart is still waiting for text to be saved. Look at the fields that report an error, then choose \"Save and restart\" again.";

/// The user's work is saved (IF19): no text field is composing, no change waits for the backend's
/// answer, and every Record text is on disk (saved, or saved here and still syncing).
pub(crate) fn work_saved(w: &World) -> bool {
    w.fields.values().all(|f| !f.field.is_composing())
        && w.store.pending_mutations() == 0
        && w.store
            .sessions
            .values()
            .all(|s| matches!(s.status, SaveStatus::Clean | SaveStatus::Journaled))
}

/// Hears "Save and restart" (IF18): once the user's work is saved the run ends and the main
/// thread starts the program again from its new file. In a Park session nothing restarts: the new
/// version runs after logging out (IF20). While text is still being saved it looks again four
/// times a second, for a minute; then it says so and waits for the user.
pub fn hear_restart(w: &mut World, session: bool, restart: Restart) {
    let root = w.rt.root();
    let name = w.rt.event_name(information::RESTART_FOR_UPDATE);
    let waiting = Rc::new(Cell::new(false));
    w.within(root, |w| {
        w.listen(name, move |w, _| {
            if session || restart.wanted() || waiting.replace(true) {
                return;
            }
            restart_when_saved(w, restart.clone(), waiting.clone(), RESTART_TRIES);
        });
    });
}

fn restart_when_saved(w: &mut World, restart: Restart, waiting: Rc<Cell<bool>>, tries: u32) {
    if work_saved(w) {
        waiting.set(false);
        return restart.ask();
    }
    if tries == 0 {
        waiting.set(false);
        return w.notices.push(Arc::from(RESTART_WAITS));
    }
    w.after(RESTART_RETRY_NS, move |w| {
        restart_when_saved(w, restart, waiting, tries - 1)
    });
}

/// Starts the program again from `program` with this run's arguments, in this process's place
/// (IF19). Called by the main thread after everything has stopped and saved; it returns only when
/// the new file could not be started, with why.
pub fn start_again(program: &Path) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    std::process::Command::new(program)
        .args(std::env::args_os().skip(1))
        .exec()
}

/// A Source view's settings as the saved scene holds them: a view that was saved never opens by
/// itself again.
pub fn source_settings(d: &SourceDef) -> Settings {
    vec![
        (Text::from(ADDRESS), Value::Text(Text::from(&*d.address))),
        (Text::from(OPEN), Value::Bool(false)),
    ]
}

/// A Source view from its saved settings: an address over its limit comes back empty (SV81).
pub fn source_def(settings: &[(Text, Value)]) -> SourceDef {
    let find = |key: &str| settings.iter().find(|(k, _)| &**k == key).map(|(_, v)| v);
    let address = match find(ADDRESS) {
        Some(Value::Text(t)) if t.len() <= source::MAX_SAVED_BYTES && !t.contains('\0') => {
            Arc::<str>::from(&**t)
        }
        _ => Arc::from(""),
    };
    SourceDef {
        address,
        open: matches!(find(OPEN), Some(Value::Bool(true))),
    }
}

/// Declares item `item` of an Insight kind, the placement `pid` with `settings`: its builder from
/// its settings, its settings watched for saving; false for another kind (or before Insight is
/// installed).
pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != SOURCE {
        return false;
    }
    let Some(i) = w.ext::<Installed>() else {
        return false;
    };
    let insight = i.insight.clone();
    w.add_item(
        item,
        title,
        i.insight.builder(Kind::Source(source_def(settings))),
    );
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w: &mut World, item| {
            insight
                .source_settings(w, item)
                .map(|d| source_settings(&d))
                .unwrap_or_default()
        }),
    );
    true
}

/// Items removed: what Insight kept for them goes (SV85).
pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    for &item in items {
        i.insight.close(w, item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_views_settings_round_trip_and_a_saved_view_does_not_open() {
        let placed = vec![
            (
                Text::from(ADDRESS),
                Value::Text(Text::from("file:///trails/Lince.lingua#intro")),
            ),
            (Text::from(OPEN), Value::Bool(true)),
        ];
        let def = source_def(&placed);
        assert!(
            def.open && &*def.address == "file:///trails/Lince.lingua#intro",
            "SV75"
        );
        assert!(!source_def(&source_settings(&def)).open, "SV83");
        let long = "x".repeat(source::MAX_SAVED_BYTES + 1);
        assert!(
            source_def(&[(Text::from(ADDRESS), Value::Text(Text::from(long.as_str())))])
                .address
                .is_empty(),
            "SV81"
        );
    }

    #[test]
    fn a_resource_opens_by_its_media_type() {
        assert_eq!(opens("text/x-lingua"), Opens::Source, "SV56");
        assert_eq!(opens("Text/X-Lingua; charset=utf-8"), Opens::Source);
        for media in ["audio/mpeg", "video/webm", "image/png", "model/gltf-binary"] {
            assert_eq!(opens(media), Opens::Media, "SV56, SV57: {media}");
        }
        for other in [
            "application/pdf",
            "application/epub+zip",
            "application/zip",
            "",
        ] {
            assert_eq!(opens(other), Opens::Document, "SV58: {other}");
        }
    }

    #[test]
    fn asking_for_the_restart_ends_the_wait_and_is_remembered() {
        let (end, ended) = mpsc::channel();
        let restart = Restart::new(end);
        assert!(!restart.wanted() && ended.try_recv().is_err());
        restart.clone().ask();
        assert!(restart.wanted(), "the main thread's copy sees it");
        assert!(ended.try_recv().is_ok(), "the wait ends as at a logout");
    }
}

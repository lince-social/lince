//! The shapes of components hosted inside other components' views (P-74): the assertion editor in the
//! Record card and in Records' full Record view, its draft mode in a creation form, the date
//! picker of a Record's date fields, Life's work-timer field and logs, Boards' threads view, and
//! the pages and sections of the edit panel that another component crate builds (Information,
//! Inspection's toggles, the influence report).
//!
//! A component that provides a part and the component that hosts it never depend on each other. This crate
//! holds only the keys and the handle traits between them, no logic, and depends on
//! `lince-content` only:
//!
//! - **the host** (components, lince-records, lince-life) depends on this crate and looks the part
//!   up with `World::ext::<Key>()`; with none installed, it shows what it can without it;
//! - **the provider** (lince-boards, lince-life) does not depend on it: the Program adapts the
//!   provider's own functions into these shapes and installs them with `World::set_ext` when it
//!   installs the provider (`lince-interface`'s `boards::install_hosts`).
//!
//! **A new hosted part is three small edits:** one key here (a newtype around the call, and a
//! handle trait when the host keeps talking to the part), one install line in the Program, and one
//! lookup in the host. Component workstreams add their keys through `main`; the crate is the Program's
//! (07 §2: the wiring of components into the program).
//!
//! **The calls' shapes have names** ([`ForRecord`] and the others below). A key with a new shape
//! names it the same way: written out inside the key, such a type is over clippy's
//! `type_complexity` limit, which the workspace denies.

use lince_content::bus::RecordId;
use lince_content::rows::NodeIdx;
use lince_content::world::World;
use std::rc::Rc;
use std::sync::Arc;

/// The component library owns the save dialog. The workspace owns its anchor.
pub struct SaveCastle(pub fn(&mut World, NodeIdx));

/// The call of a part built for one Record: `(world, parent, record)` builds it under `parent`.
pub type ForRecord = dyn Fn(&mut World, NodeIdx, RecordId);

/// The call of a part built for one Record with one choice of its host's: `(world, parent,
/// record, choice)`. Each key says what its choice is.
pub type ForRecordWith = dyn Fn(&mut World, NodeIdx, RecordId, bool);

/// The call of the draft-mode assertion editor: `(world, parent)` builds it under `parent` and
/// gives the host its handle.
pub type ForDraft = dyn Fn(&mut World, NodeIdx) -> Rc<dyn AssertionDraftHandle>;

/// What a date field shows now, read by the date picker when it opens: a day (days since
/// 1970-01-01), or none.
pub type DayNow = dyn Fn(&mut World) -> Option<i32>;

/// The day clicked in the date picker (days since 1970-01-01), given to its host.
pub type DayChosen = dyn Fn(&mut World, i32);

/// The call of the date picker that gives a day to its host: `(world, parent, name, current,
/// chosen)`.
pub type ForDateChoice = dyn Fn(&mut World, NodeIdx, &str, Rc<DayNow>, Rc<DayChosen>);

/// The call of a page of a panel that belongs to no Record: `(world, page)` builds the page's
/// rows under `page`.
pub type ForPage = dyn Fn(&mut World, NodeIdx);

/// The call of a part built for the canvas of one Stage workspace: `(world, parent, workspace)`
/// builds it under `parent`, `workspace` being the Stage's index of the workspace whose panel
/// hosts it (the one `ShellEvent::CanvasZoom` and `ShellEvent::WorkspaceShown` name).
pub type ForCanvas = dyn Fn(&mut World, NodeIdx, u8);

/// The assertion editor in saved mode (Boards' E1–E48), hosted by the Record card and the full
/// Record view: `(world, parent, record, editable)` builds it under `parent` for `record` — one
/// line per assertion when not `editable` (E3). Its queries are of Content's own range and end
/// with the host's scope.
#[derive(Clone)]
pub struct AssertionEditor(pub Rc<ForRecordWith>);

/// The assertion editor in draft mode (Boards' E4, E39, E42–E44), hosted by "Find or create a
/// Record" and an Area's creation defaults: `(world, parent)` builds it under `parent` and gives
/// the host its handle. Nothing is sent until the host takes the chips.
#[derive(Clone)]
pub struct AssertionDraft(pub Rc<ForDraft>);

/// What a host reads and sets of a draft-mode assertion editor. Entries are plain data, each a
/// JSON object `{"concept","pinned","target","address","amount","unit"}` (strings or null): the
/// fields of the backend's assertion as Boards' `outbox::Action::Assert` carries them.
pub trait AssertionDraftHandle {
    /// The chips and whatever parses in the input, for the host to use (E42); a syntax error
    /// names the problem.
    fn take_json(&self, w: &mut World) -> Result<Vec<String>, Arc<str>>;
    /// While the host creates its Record ("Creating…"), the input takes nothing (E44).
    fn set_disabled(&self, w: &mut World, on: bool);
    /// Empties the chips and the input (the host used them).
    fn clear(&self, w: &mut World);
    /// The chips now, tracked: a host narrows what it finds by them (E43).
    fn entries(&self, w: &mut World) -> Vec<String>;
}

/// The date picker of a Record's date field (Boards' B-52), hosted by the date fields of the Record
/// card and the full Record view: `(world, parent, record, due)` builds the "▦" button under
/// `parent` that opens a month popup writing the Record's start date (its due date when `due`) at
/// once.
#[derive(Clone)]
pub struct DatePicker(pub Rc<ForRecordWith>);

/// The date picker giving a day to its host (Boards' B-61), for a date field whose Record does not
/// exist yet (Records' creation form): `(world, parent, name, current, chosen)` builds a "▦" button
/// named `name` under `parent`; its month popup opens on the day `current` gives (else this month),
/// gives the day clicked (days since 1970-01-01) to `chosen` and closes. Nothing is written.
#[derive(Clone)]
pub struct DateChoice(pub Rc<ForDateChoice>);

impl std::fmt::Debug for DateChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DateChoice")
    }
}

/// Boards' threads of a Record (T1–T91), hosted by the full Record view (RV47): `(world, parent,
/// record)` builds them under `parent`; their queries belong to `parent`'s item.
#[derive(Clone)]
pub struct Threads(pub Rc<ForRecord>);

impl std::fmt::Debug for Threads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Threads")
    }
}

impl std::fmt::Debug for DatePicker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DatePicker")
    }
}

impl std::fmt::Debug for AssertionEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AssertionEditor")
    }
}

impl std::fmt::Debug for AssertionDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AssertionDraft")
    }
}

/// Life's work timer of a Record (WT3; Records' RV46), hosted by the full Record view: `(world,
/// parent, record)` builds "Work timer", "Total HH:MM:SS", "Start" or "Pause" and a status line for
/// `record`, whose `work_logs` the host's query reads; Start and Pause go to the backend as Life's
/// typed actions. Its running total re-encodes once a second only while it is shown.
#[derive(Clone)]
pub struct WorkTimer(pub Rc<ForRecord>);

/// Life's work-log list (WT16–WT21), hosted by the full Record view (Records' RV44–RV45): `(world,
/// parent, record)` builds `record`'s intervals — newest first, each with its Start and End fields and
/// "Delete this time entry" — and the "New entry" box.
#[derive(Clone)]
pub struct WorkLogs(pub Rc<ForRecord>);

/// A short sound a component asks for (the Time Castle's blip, an Area's sound when an item crosses
/// it): one channel of samples at its own rate, as the media core's clip is, and how loud it plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub samples: Arc<[f32]>,
    /// Samples per second.
    pub rate: u32,
    /// 0 to 1.
    pub gain: f32,
}

/// The call that plays a cue: `(world, cue)` starts it and returns at once; the reason when it
/// cannot play (too many sounds waiting), in words to show.
pub type ForCue = dyn Fn(&mut World, &Cue) -> Result<(), Arc<str>>;

/// The sound output for cues, so that no component crate depends on the media core. The Program
/// installs it with the mixer's `play` once the media components are in (`crates/av/HANDOFF.md`, "A
/// sound cue"); a component asks through [`SoundCue::play`], which is silent until then.
#[derive(Clone)]
pub struct SoundCue(pub Rc<ForCue>);

impl SoundCue {
    /// Plays `cue` through the installed output. With none installed nothing sounds and the
    /// answer is `Ok`: a component never waits for a cue and shows nothing for a missing output.
    pub fn play(w: &mut World, cue: &Cue) -> Result<(), Arc<str>> {
        match w.ext::<SoundCue>() {
            Some(output) => (output.0)(w, cue),
            None => Ok(()),
        }
    }
}

impl std::fmt::Debug for SoundCue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SoundCue")
    }
}

/// The call of a part that stands against a row of an Area: `(world, anchor, area)`.
pub type ForAreaRow = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId);

/// Life's projection preview (Life's TC62), hosted by a Protein Area that listens for selections
/// ("Record selected listener: on"): `(world, anchor, area)` listens, in the scope it is called in,
/// for the Time Castle's "Projection selected" and opens the read-only preview against `anchor`, a
/// row of the Area. With none installed a selected projection shows nothing in the Area.
#[derive(Clone)]
pub struct ProjectionPreview(pub Rc<ForAreaRow>);

impl std::fmt::Debug for ProjectionPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProjectionPreview")
    }
}

/// The call of a source's preview: `(world, parent, resource)` builds it under `parent` for the
/// media reference `resource`, the backend's resource as JSON text.
pub type ForResource = dyn Fn(&mut World, NodeIdx, &str);

/// Insight's preview of a media reference (the old `resource_preview`), hosted wherever a
/// reference is named — a video's poster, an embedded media card: "Loading source preview…", then
/// a picture (an image, a video's frame, a document's excerpt) or "Preview unavailable: {reason}",
/// made off the Content thread. A reference without a previewable media type builds nothing.
#[derive(Clone)]
pub struct SourcePreview(pub Rc<ForResource>);

impl std::fmt::Debug for SourcePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SourcePreview")
    }
}

/// The named event the Program sends from the root after a file or a folder was moved or renamed
/// (the file explorer's "file-moved", passed on in a shape no component crate has to depend on another
/// for), carrying a [`SourceMoved`]: whoever shows a file at or under `from` follows it to `to`.
pub const SOURCE_MOVED: &str = "source-moved";

/// What [`SOURCE_MOVED`] carries: the entry's old and new place, each a grant's source with the
/// path inside it (`file:<grant>/<path>`), as `Fetch` and `SaveFile` take them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceMoved {
    pub from: Arc<str>,
    pub to: Arc<str>,
}

/// Records' Information (IF1–IF54), hosted by the edit panel as its Information tab's page:
/// `(world, page)` builds the page's rows under the panel's page, below the page's heading. The
/// page is built each time the tab is chosen and its rows go when another is; what it keeps
/// (its queries, what the user typed) lives outside those rows, as every component's view state does.
/// With none installed the page shows its heading only.
#[derive(Clone)]
pub struct InformationPage(pub Rc<ForPage>);

impl std::fmt::Debug for InformationPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InformationPage")
    }
}

/// Desktop automation as the edit panel's Park page shows it (the Program's, from the glue of
/// other programs' windows): who is connected, as a sentence kept current, and what "Revoke
/// automation connections" does. With none installed the page shows its introduction only.
#[derive(Clone)]
pub struct ParkAutomation {
    pub status: lince_content::reactive::Signal<std::sync::Arc<str>>,
    pub revoke: Rc<dyn Fn()>,
}

impl std::fmt::Debug for ParkAutomation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ParkAutomation")
    }
}

/// Inspection's toggles (Records' IN1–IN3), hosted by the edit panel's General page:
/// `(world, row, workspace)` builds "Click", "Hover", "Groups", "Events" and "Hidden" under the
/// page's row, for the canvas of the panel's workspace. Installed, it takes the place of the
/// panel's own five toggles; what they choose is the provider's view state (off at every start,
/// never saved, IN2). The element a click inspects comes from the Stage's selection, which any
/// component hears itself (`World::on_shell`: `ShellEvent::Selection`, `ShellEvent::Mode`).
#[derive(Clone)]
pub struct InspectionToggles(pub Rc<ForCanvas>);

/// The influence report (Records' IR1, IR6–IR27), hosted by the edit panel's General page under
/// its heading "Rules affecting a Sand" and its note: `(world, section, workspace)` builds the
/// report's text and its controls for the canvas of the panel's workspace. Its subject (IR3) comes
/// from the Stage's selection, which the provider hears itself (`World::on_shell`). With none
/// installed the section says "Select a Sand to inspect its evaluated rules.". The report narrowed
/// to one Area (IR2) gets a key of its own with the Areas page.
#[derive(Clone)]
pub struct InfluenceReport(pub Rc<ForCanvas>);

/// Insight's Record source card (Records' SV65–SV74), hosted by a Record's card and its full
/// view: `(world, parent, record)` builds, for a Record that has them, its media reference with
/// "Open source", the sources and Records related to it, its exact-quantity buttons and its
/// declared changes, with "Refresh state" and one status line. It asks the backend when built and
/// keeps nothing once its rows go. With none installed the host shows nothing there.
#[derive(Clone)]
pub struct RecordSourceCard(pub Rc<ForRecord>);

/// Insight's "Sync activity" (Records' IF26–IF41), hosted at the end of the Sync Castle:
/// `(world, parent)` builds the section — summary, limits, the history toggle, queues, pending
/// items and the history — under `parent`. It is the section of the edit panel's Information
/// page: both copies share one query, open while either shows.
#[derive(Clone)]
pub struct SyncActivity(pub Rc<ForPage>);

/// Insight's "Sources" section (SV5, SV37–SV55), hosted by the Sync Castle after its folder
/// syncs, where the old Castle had it: `(world, parent)` builds it under `parent`.
#[derive(Clone)]
pub struct SyncSources(pub Rc<ForPage>);

impl std::fmt::Debug for SyncSources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncSources")
    }
}

impl std::fmt::Debug for RecordSourceCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecordSourceCard")
    }
}

impl std::fmt::Debug for SyncActivity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SyncActivity")
    }
}

impl std::fmt::Debug for InspectionToggles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InspectionToggles")
    }
}

impl std::fmt::Debug for InfluenceReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InfluenceReport")
    }
}

impl std::fmt::Debug for WorkTimer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorkTimer")
    }
}

impl std::fmt::Debug for WorkLogs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorkLogs")
    }
}

/// The Record, saved-place and live-location Visibility Castle controls for a Record.
pub struct VisibilityControls(pub Rc<ForRecord>);
pub struct FioteControls(pub Rc<ForRecord>);
/// The private login terminal supplied by the Program, identified by the owning Record and the
/// opaque login session from the agent. Its lifetime follows the visible sign-in form.
pub struct FioteLoginTerminal(pub Rc<dyn Fn(&mut World, NodeIdx, &str, &str)>);
pub struct FioteAppearance(pub Rc<ForPage>);

/// Map display and location preferences, shared with the Cell configuration screen.
pub struct MapSettings(pub Rc<ForPage>);
/// The authenticated source controls for the Protein currently being edited.
pub type ForRemoteProtein = dyn Fn(&mut World, NodeIdx, &serde_json::Value);
pub struct RemoteProtein(pub Rc<ForRemoteProtein>);
/// Saved places and live location sharing for the Record being viewed.
pub struct LocationControls(pub Rc<ForRecord>);
/// Owner backup export and restore, mounted on the Storage page.
pub struct OwnerBackup(pub Rc<ForPage>);
/// The Sync Castle embedded in the Cell's Storage page.
pub struct SyncControls(pub Rc<ForPage>);

/// The call of a part built for one Area of Influence: `(world, parent, area)` builds it under
/// `parent` for the Area whose item is `area`.
pub type ForArea = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId);

/// The call of a part built for one Area with one choice of its host's: `(world, parent, area,
/// choice)`. Each key says what its choice is.
pub type ForAreaWith = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId, bool);

/// Records' controls of a Protein Area (Records' PC72, RL56), hosted by the Protein Area under its
/// own title: `(world, parent, area, arrows)` builds "Configure Protein" and, for an Area that
/// draws its Records' links (`arrows`), "Configure color rules". With none installed the Area
/// shows its title and status only.
#[derive(Clone)]
pub struct AreaControls(pub Rc<ForAreaWith>);

/// The call of a column added to an Area's cards: `(world, cell, card, record, binding)` builds
/// the column `binding` names for `record` under `cell`, a box of the card whose item is `card`.
pub type ForColumn = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId, RecordId, &str);

/// Records' extension column (Records' RX70–RX72), hosted by a Protein Area's cards: for each
/// binding of the Area's columns (`lince_content::columns::Columns`) the card makes a cell 180 px
/// tall and `(world, cell, card, record, binding)` builds the field's control for the card's
/// Record there, with its preview and its apply buttons. Its query is the card's and pauses with
/// it. With none installed a card shows no added column.
#[derive(Clone)]
pub struct ExtensionColumn(pub Rc<ForColumn>);

impl std::fmt::Debug for ExtensionColumn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExtensionColumn")
    }
}

/// The assistant's conversations in a Fiote Castle (Records' RV70), hosted by Records' full
/// Record view in its Fiote arrangement, under the Record's title and in place of its sections:
/// `(world, parent, record)` builds the conversations of the Fiote whose Record is `record` and
/// their controls ("Manage Fiote", "New thread") under `parent`. With none installed the view
/// says the conversations are not available yet.
#[derive(Clone)]
pub struct FioteCastle(pub Rc<ForRecord>);

impl std::fmt::Debug for FioteCastle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FioteCastle")
    }
}

/// Records' relation colour rules of one Area (RL55–RL69), for the edit panel's Areas page:
/// `(world, section, area)` builds the heading "Relation color rules", the saved rules' lines
/// with "Configure color rules", and the open editor. The draft is the provider's view state,
/// kept while the page's rows are gone (RL68); the same rules show in Records' own window.
#[derive(Clone)]
pub struct RelationRules(pub Rc<ForArea>);

/// The Protein controls of one Area (ProteinControls; the Protein Area's own, `lince-components`),
/// hosted by Records' window of an Area's settings: `(world, section, area)` builds the Area's
/// status, "Stop Protein", the match-only filter, the row template and "Change presentation" —
/// or, for an Area the user drew that has no Protein, "Make this a Protein Area" (ProteinControls).
/// With none installed the window shows the colour rules only.
#[derive(Clone)]
pub struct ProteinControls(pub Rc<ForArea>);

impl std::fmt::Debug for ProteinControls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProteinControls")
    }
}

/// What a Protein Castle opened for a host's selector hands back: its draft, compiled as a Record
/// query.
pub type SelectorChosen = dyn Fn(&mut World, &serde_json::Value);

/// The call of [`ProteinSelector`]: `(world, near, name, query, label, chosen)`.
pub type ForProteinSelector = dyn Fn(
    &mut World,
    Option<lince_content::vocab::ItemId>,
    &str,
    &serde_json::Value,
    &str,
    Rc<SelectorChosen>,
);

/// A Protein Castle named `name` opened on `query` (a Record Protein as JSON), with the control
/// `label` under its form giving `chosen` the castle's compiled Record query (the old Access
/// Control's "Edit selector with Protein" and "Use this selector in the policy"). `near`: the
/// element that asks, whose centre the castle's is placed 80 × 40 from (the old Access Control's
/// rule); none: at the view's centre. With none installed the host offers no such button.
pub struct ProteinSelector(pub Rc<ForProteinSelector>);

impl std::fmt::Debug for AreaControls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AreaControls")
    }
}

impl std::fmt::Debug for RelationRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RelationRules")
    }
}

/// The contents box of the Fiote balloon, including its accessible character control.
pub struct FioteBalloon(pub Rc<dyn Fn(&mut World, NodeIdx) -> NodeIdx>);

/// The selected tab of a Record's thread section, for a Fiote dashboard.
pub type ThreadSelected = Rc<dyn Fn(&mut World, RecordId)>;
pub type ThreadSection = dyn Fn(&mut World, NodeIdx, RecordId, Option<RecordId>, ThreadSelected);
pub struct ThreadsAt(pub Rc<ThreadSection>);

/// The call of the preview of something dropped: `(world, parent, source, name)` builds it under
/// `parent` for the source to fetch (a granted file's, or an address) and the name to show.
pub type ForDropped = dyn Fn(&mut World, NodeIdx, &str, &str);

/// The Sands' part of the file components' drop chooser (Sands' M30–M32). Installed, the chooser
/// offers the Image Sand for a dropped picture and the Link Sand for a dropped address, and
/// `(world, parent, source, name)` builds what was dropped as a preview under the chooser's card
/// (a picture; nothing for anything else). With none installed the chooser says those Sands are
/// not available. What the user chooses is placed by the Program, which hears the chooser's event.
#[derive(Clone)]
pub struct DroppedSands(pub Rc<ForDropped>);

impl std::fmt::Debug for DroppedSands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DroppedSands")
    }
}

/// A dropped 3D model can be placed (the file components' drop chooser offers "3D model" then): the
/// Program installs it when its import of a dropped model is wired. A marker, with no call: the
/// Program places the model when it hears the chooser's event.
#[derive(Clone, Copy, Debug)]
pub struct DroppedModels;

/// The call of a part built for one element: `(world, parent, item)` builds it under `parent` for
/// the element `item`.
pub type ForItem = dyn Fn(&mut World, NodeIdx, lince_content::vocab::ItemId);

/// A Sand's own settings (the Sands' `settings::panel`), hosted by the workspace components' Item
/// controls for the selected element: `(world, parent, item)` builds "Wrap text", "Overflow",
/// "Reset", the text areas and a Square's name and events under `parent` when `item` is a Sand,
/// and nothing when it is not. With none installed the panel shows no Sand section.
#[derive(Clone)]
pub struct SandSettings(pub Rc<ForItem>);

/// A Sand's text page alone ("Text inside this Sand": its text areas, the Sands'
/// `settings::text_page`), hosted by the edit panel when "Edit text in …" is pressed in its
/// store's "In this workspace" list: `(world, parent, item)`; nothing when `item` is no Sand.
#[derive(Clone)]
pub struct SandText(pub Rc<ForItem>);

/// The uid of the Record attached to an element or a window, tracked (`None`: none attached).
pub type AttachedRecord = dyn Fn(&mut World, lince_content::vocab::Placed) -> Option<Arc<str>>;
/// Attaches the Record a typed uid names to an element or a window; `Err` says why not.
pub type AttachRecord =
    dyn Fn(&mut World, lince_content::vocab::Placed, &str) -> Result<(), Arc<str>>;
/// A call about one element or window.
pub type ForPlaced = dyn Fn(&mut World, lince_content::vocab::Placed);
/// A part built for one element or window: `(world, parent, target)`.
pub type ForPlacedIn = dyn Fn(&mut World, NodeIdx, lince_content::vocab::Placed);

/// A Record's properties attached to any element or program window, hosted by the workspace components' Item controls on its "Record properties" page.
/// The Program keeps which Record is attached to what and reads the Record through the adapter;
/// the page builds the field, the buttons and the status itself. With none installed the page
/// says Record properties are not available.
#[derive(Clone)]
pub struct ItemRecords {
    /// The attached Record's uid (tracked: the page follows an attachment made elsewhere).
    pub attached: Rc<AttachedRecord>,
    pub attach: Rc<AttachRecord>,
    pub detach: Rc<ForPlaced>,
    /// Opens the attached Record's full view.
    pub open: Rc<ForPlaced>,
    /// Builds the attached Record's values under a parent, kept live while those rows exist.
    pub properties: Rc<ForPlacedIn>,
}

/// The Park desktop's settings sections (displays and magnification, the keyboard, the pointer,
/// touch and tablets, window focus, gestures, Overview, external programs, session programs),
/// hosted by the edit panel's Customization page after the theme: `(world, page)` builds them
/// under the page. Their drafts are the provider's view state, kept while the page's rows are
/// gone; each "Save" goes to the Program, which writes the settings file and applies the change.
/// With none installed the page shows the theme only.
#[derive(Clone)]
pub struct DesktopSettings(pub Rc<ForPage>);

impl std::fmt::Debug for DesktopSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DesktopSettings")
    }
}

/// An in-memory request to open a map. Private invitation text stays outside the saved scene.
#[derive(Default, Clone)]
pub struct MapTarget {
    pub records: Vec<String>,
    pub person: String,
    pub authority: Option<String>,
    pub invitation: Option<String>,
}
pub struct OpenMap(pub Rc<dyn Fn(&mut World, MapTarget)>);

/// A player for a source in the requesting item's Cell. The calling view owns its lifetime.
pub type ForMediaPreview = dyn Fn(&mut World, lince_content::vocab::ItemId, NodeIdx, &str);
pub struct MediaPreview(pub Rc<ForMediaPreview>);

pub type InsertTranscript = Rc<dyn Fn(&mut World, &str) -> Result<(), Arc<str>>>;
pub type ForDictation = dyn Fn(&mut World, lince_content::vocab::ItemId, NodeIdx, InsertTranscript);
pub struct Dictation(pub Rc<ForDictation>);

pub struct EmbeddedResource(pub Rc<dyn Fn(&mut World, NodeIdx, &str)>);

/// A pair of coarse public transport areas, valid until the supplied Unix time.
pub struct PublicMap(pub Rc<dyn Fn(&mut World, [(f64, f64, u32); 2], i64)>);
pub struct DrawingDescription(
    pub Rc<dyn Fn(&mut World, NodeIdx, NodeIdx, lince_content::bus::RecordId)>,
);
pub struct DrawingAsset(pub Rc<dyn Fn(&mut World, NodeIdx, &str, &str)>);
pub struct OpenSimulation(pub Rc<dyn Fn(&mut World, String)>);
pub struct SimulationDiscussion(pub Rc<dyn Fn(&mut World, String, String)>);
pub struct TransferSimulation(pub Rc<dyn Fn(&mut World, TransferSimulationRequest)>);

#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
pub enum TransferSimulationRequest {
    Promise {
        transfer: serde_json::Value,
        promise_uid: String,
        person: String,
        shared: Option<String>,
        assumption: usize,
        loan: bool,
    },
    Balance(serde_json::Value),
    Group {
        rows: Vec<serde_json::Value>,
        root: String,
        person: String,
    },
}

/// A conversation known to the Fiote even before its thread view is mounted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationTab {
    pub thread: RecordId,
    pub task: Option<RecordId>,
    pub title: String,
    pub working: bool,
}
pub type ThreadCatalog = Rc<dyn Fn(&mut World) -> Vec<ConversationTab>>;
pub type CatalogThreadSection =
    dyn Fn(&mut World, NodeIdx, RecordId, Option<RecordId>, ThreadSelected, ThreadCatalog);
pub struct ThreadsWithCatalog(pub Rc<CatalogThreadSection>);

/// The capture controls in Edit mode and the sound cues attached to an Area.
pub struct CapturePage(pub Rc<ForPage>);
pub struct AreaSounds(pub Rc<ForArea>);

/// The "Rendering" diagnostics of the edit panel's Park tab (the old `topology/surface_budget`
/// readout): what the interface holds of GPU memory, by what it is for. The Program builds it
/// from the Stage's memory ledger (`crates/interface/src/rendering.rs`).
pub struct RenderingPage(pub Rc<ForPage>);

/// The "Representation tree" section of the edit panel's Workspaces tab (Workspace stage 018): a
/// supplied ground and sculpture opened coarse and refined as the view moves, with what became
/// resident or obsolete and the payload sizes. The Program builds it
/// (`crates/interface/src/representations.rs`).
pub struct RepresentationPage(pub Rc<ForPage>);

/// The "Shared geometry" section of the edit panel's Workspaces tab (Workspace stage 019): many
/// occurrences of one definition drawn from a World instance table in two views, one source
/// edited, the views closed, and the same with 100,000 occurrences — with what was made, reused,
/// invalidated and released. The Program builds it (`crates/interface/src/shared_geometry.rs`).
pub struct SharedGeometryPage(pub Rc<ForPage>);

/// The "Scale route" section of the edit panel's Workspaces tab (Workspace stage 019a): one view
/// travelling from an orbit of a formula ellipsoid down to a 40 mm ball in a supplied house and out
/// to an invented sparse structure, each frame in the render unit of the frame the camera is in,
/// with a second view and the empty extent widened. The Program builds it
/// (`crates/interface/src/scale_route.rs`).
pub struct ScaleRoutePage(pub Rc<ForPage>);

/// The "Offline package" section of the edit panel's Workspaces tab (Workspace stage 020): a
/// scene's profile and its permitted dependency closure exported to a Workspace package in the
/// packed and directory forms, inspected, reopened with the network off, opened with a required
/// payload missing, one payload located with one range read, and a transfer interrupted and
/// resumed. The Program builds it (`crates/interface/src/offline_package.rs`).
pub struct OfflinePackagePage(pub Rc<ForPage>);

/// The "Area influence" section of the edit panel's Workspaces tab (Workspace stage 021): an
/// Area's influence on two otherwise identical objects, one immune to it, while its target moves,
/// and an idle Area's cost, measured on the physics world. The Program builds it
/// (`crates/interface/src/area_influence.rs`); the Area's own controls are its Areas tab's.
pub struct AreaInfluencePage(pub Rc<ForPage>);

/// The "Supplied character" section of the edit panel's Workspaces tab (Workspace stage 036): two
/// copies of a supplied character on the one store, one copy's declared material, size or
/// attachment changed as a variant of the shared definition, saved, reopened and compared with
/// the shared definition unchanged. The Program builds it
/// (`crates/interface/src/character_appearance.rs`).
pub struct CharacterAppearancePage(pub Rc<ForPage>);

/// The "Orbit, Fly and Walk" section of the edit panel's Workspaces tab (Workspace stage 023):
/// one camera in a standalone room switched between the native Orbit, Fly and Walk controllers,
/// the selected item kept, Walk on the room's declared support with absent support, focus loss
/// and the previous viewpoint, and a Dynamics world beside it that walking wakes nothing in. The
/// Program builds it (`crates/interface/src/orbit_fly_walk.rs`).
pub struct OrbitFlyWalkPage(pub Rc<ForPage>);

/// The "Content inside the room" section of the edit panel's Workspaces tab (Workspace stage
/// 024): panels mounted on the room's walls take the pointer and the keys as the walker
/// approaches, give them back to navigation when left or out of reach, and get no frame while
/// hidden or too far to read. The Program builds it (`crates/interface/src/room_content.rs`).
pub struct RoomContentPage(pub Rc<ForPage>);

/// The "Room wall" section of the edit panel's Workspaces tab (Workspace stage 028): the room's
/// dividing wall as an analytic wall on the one store, a measured opening saved, inspected from
/// both rooms, reopened and undone, and a length change that keeps the untouched faces' ids. The
/// Program builds it (`crates/interface/src/room_wall.rs`).
pub struct RoomWallPage(pub Rc<ForPage>);

/// The "Observe and Follow" section of the edit panel's Workspaces tab (Workspace stage 043): an
/// ordinary moving box followed from behind, object- or world-relative, and released with its
/// source and accepted pose unchanged; a lamp observed from its declared viewpoint and the box
/// from its bounds; loss of the subject and of access. The Program builds it
/// (`crates/interface/src/observe_follow.rs`).
pub struct ObserveFollowPage(pub Rc<ForPage>);

/// The call that asks for the creation defaults of the Areas a form is in: `(world, form,
/// identity)`, `form` being the form's own item and `identity` the identity of the Record it is
/// about to make.
pub type ForCreation =
    dyn Fn(&mut World, lince_content::vocab::ItemId, &str) -> Result<Vec<String>, Arc<str>>;

/// An Area's creation defaults for new Records (Elements' AR100–AR106), asked by Records' "Find
/// or create a Record" before it sends its creation. The answer is the Assertions to add, each an
/// entry as the draft assertion editor gives them ([`AssertionDraftHandle::take_json`]); the file
/// origin is noted with the Program for that identity. An error says, in words, why the Record
/// cannot be made where the form stands (Areas with different file origins). With none installed
/// a form creates what was typed.
#[derive(Clone)]
pub struct CreationDefaults(pub Rc<ForCreation>);

/// What the saved scene holds of an element's placement in 3D and its look there, as Item controls
/// show it (the old Item controls' readout, depth field, "Material and attached light").
#[derive(Clone, Debug, PartialEq)]
pub struct ItemFacts {
    pub item: lince_content::vocab::ItemId,
    /// The slab's depth, in units.
    pub depth: f64,
    pub material: Option<MaterialFacts>,
    /// The light that follows the element (a light placement in its group), if any.
    pub light: Option<LightFacts>,
    /// The element's Room: the Room it is, or the Room it is a member of; `None`: neither.
    pub room: Option<RoomFacts>,
    /// The Rooms of its workspace it can join, and their anchors it can be aligned with, by
    /// caption (the old room parents); none for a Room.
    pub room_choices: Vec<RoomChoice>,
}

/// A Room the element can join where it stands (`anchor: None`, the old "Parent to"), or one of
/// its anchors (a floor, wall, desk or computer) it can be placed onto (the old "Align with").
#[derive(Clone, Debug, PartialEq)]
pub struct RoomChoice {
    /// "Room name · its id's last six digits", and for an anchor " / Role · its title".
    pub caption: Arc<str>,
    /// The Room's placement id.
    pub room: u128,
    /// The anchor's placement id.
    pub anchor: Option<u128>,
}

/// An element's Room, as the old "Room and local placement" rows showed it (the scene's `Room`
/// and `RoomMember`).
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub enum RoomFacts {
    /// The element is a Room: its name, and whether its ambient light is on.
    Room { name: Arc<str>, ambient: bool },
    /// The element is a member of Room `name` with its anchor `role` ("Content", "Floor", "Wall",
    /// "Desk" or "Computer"), at `local` from the Room's home in the Room's frame (x, y and
    /// height, in units), turned from the Room's home orientation by `turn` (degrees about x, y
    /// and the vertical).
    Member {
        name: Arc<str>,
        role: Arc<str>,
        local: [f64; 3],
        turn: [f64; 3],
    },
}

/// The anchors a Room makes in front of its home (the old "Add floor proxy", "Add wall proxy",
/// "Add desk anchor", "Add computer anchor").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RoomAnchor {
    Floor,
    Wall,
    Desk,
    Computer,
}

/// A material's values (the scene's `MaterialSpec`).
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct MaterialFacts {
    pub lit: bool,
    /// "Plain", "Grain", "Tiles", "Brushed" or "Asset".
    pub texture: Arc<str>,
    /// A local texture's state where it is not drawn (the old texture status: its file missing
    /// from the asset store), else `None`.
    pub texture_status: Option<Arc<str>>,
    pub colour: [f32; 4],
    pub repeat: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: f32,
    pub cast_shadows: bool,
    pub receive_shadows: bool,
}

/// An attached light's values (the scene's `LightSpec` and its place beside the element).
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Serialize)]
pub struct LightFacts {
    pub enabled: bool,
    /// From the element's centre, in units: x, y and height.
    pub offset: [f64; 3],
    pub colour: [f32; 3],
    pub intensity: f32,
    pub range: f32,
    /// Its shadow map's side, if it casts one.
    pub shadow: Option<u32>,
    /// What drives its intensity (the old light driver): "Constant", "Pending", "Completed" or
    /// "Progress".
    pub drive: Arc<str>,
}

/// The fields of the old "Apply material and light fields": each applied to what the element has
/// (its material, its attached light), all or nothing.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppearanceFields {
    pub colour: [f32; 4],
    pub repeat: f32,
    pub roughness: f32,
    pub metallic: f32,
    pub emissive: f32,
    pub light_offset: [f64; 3],
    pub light_colour: [f32; 3],
    pub light_intensity: f32,
    pub light_range: f32,
}

/// A change to an element's placement in 3D or its look there, saved as one undo step.
#[derive(Clone, Debug, PartialEq)]
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(tag = "op", content = "args", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PlacementEdit {
    /// The slab's depth set (1–100,000), stepped by this many units, or back to the default.
    Depth(f64),
    DepthStep(f64),
    DepthReset,
    /// The element and its group moved by x, y and height, in units.
    Move([f64; 3]),
    /// The element and its group turned about axis 0 (x), 1 (y) or 2 (the vertical) by radians,
    /// around their middle.
    Rotate(usize, f64),
    EnableMaterial,
    DisableMaterial,
    ResetMaterial,
    ToggleLit,
    NextTexture,
    ToggleCast,
    ToggleReceive,
    /// A light made beside the element in its group, or the one there enabled.
    EnableLight,
    DisableLight,
    ResetLight,
    NextShadow,
    /// The attached light's next driver (the old "Next light driver"): Constant, Pending,
    /// Completed, Progress.
    NextLightDrive,
    /// The picture granted as `source` (a picker's grant, never a path; `name` its file name)
    /// made the element's material's texture (the old "Import texture"): checked, kept in the
    /// asset store at most 1,024 px a side, then [`PlacementEdit::Texture`].
    ImportTexture {
        source: Arc<str>,
        name: Arc<str>,
    },
    /// The element's material shows asset texture `id` (32 hex digits), a material made when it
    /// has none.
    Texture(Arc<str>),
    /// The element's material's texture loaded again (the old "Retry missing texture").
    RetryTexture,
    Fields(Box<AppearanceFields>),
    /// The element becomes a Room, its home where it stands (the old "Make this Sand a room").
    MakeRoom,
    /// The element's Room renamed (the old "Apply room name").
    RoomName(Arc<str>),
    /// The element's Room adds an anchor in front of its home.
    RoomAnchor(RoomAnchor),
    /// The element's Room back at its home position and orientation.
    ResetRoom,
    /// The element's Room's ambient light on or off.
    ToggleAmbient,
    /// The element's anchor role in its Room, the next one: Content, Floor, Wall, Desk, Computer.
    NextRoomRole,
    /// The element (and its group) at `local` from its Room's home, turned by `turn` degrees,
    /// in the Room's frame, as [`RoomFacts::Member`] has them (the old "Apply placement").
    RoomLocal {
        local: [f64; 3],
        turn: [f64; 3],
    },
    /// The element (and its group) at its Room's home (the old "Reset local placement").
    ResetLocal,
    /// The element leaves its Room (the old "Detach from room").
    DetachRoom,
    /// The element joins Room `room` where it stands (the old "Parent to").
    JoinRoom {
        #[serde(deserialize_with = "placement_key")]
        #[schemars(with = "String")]
        room: u128,
    },
    /// The element (and its group) stands on anchor `anchor` of Room `room`, turned as it is, and
    /// joins the Room (the old "Align with": 12 units off a floor or wall, 80 above a desk or
    /// computer).
    AlignWith {
        #[serde(deserialize_with = "placement_key")]
        #[schemars(with = "String")]
        room: u128,
        #[serde(deserialize_with = "placement_key")]
        #[schemars(with = "String")]
        anchor: u128,
    },
}

// Placement IDs are wider than JSON integers. Adapters resolve external
// placement UIDs before passing decimal keys to this wire boundary.
fn placement_key<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u128, D::Error> {
    let key = <String as serde::Deserialize>::deserialize(d)?;
    key.parse().map_err(serde::de::Error::custom)
}

/// Reads and changes an element's placement in 3D and its look there in the saved scene, hosted by
/// the workspace components' Item controls; the Program installs it with its scene worker
/// (`crates/interface/src/canvas_host/item.rs`). An answer lands in `facts` (the newest read or
/// edit's, for the element it names) and a refusal in `status`. With none installed Item controls
/// show no depth, move, turn, material or light rows.
#[derive(Clone)]
pub struct ItemPlacement {
    /// Reads `item`'s facts.
    pub read: Rc<dyn Fn(&mut World, lince_content::vocab::ItemId)>,
    /// Changes `item`, then reads it again.
    pub edit: Rc<dyn Fn(&mut World, lince_content::vocab::ItemId, PlacementEdit)>,
    pub facts: lince_content::reactive::Signal<Option<Arc<ItemFacts>>>,
    pub status: lince_content::reactive::Signal<Arc<str>>,
}

/// Opens the floor editor of Stage workspace `ws` (the toolbar's "Edit floor topology": the
/// Topology Castle's Floor editor, placed in that workspace when it has none). With none installed
/// the toolbar has no floor button.
#[derive(Clone)]
pub struct FloorEditor(pub Rc<dyn Fn(&mut World, u8)>);

/// What one thread shown alone gives its host (Boards' single-thread view, which the Fiote Castle
/// hosts): the thread's Record, its "Delete this thread?" question, its composer and its calls.
#[derive(Clone)]
pub struct ThreadHandle {
    /// The thread's Record: its `head` is the thread's title.
    pub thread: RecordId,
    /// Asks "Delete this thread?"; deleting it runs the view's `left`.
    pub delete: Rc<dyn Fn(&mut World)>,
    /// Sends `text` as the composer sends what was typed and sent with Enter.
    pub submit: Rc<dyn Fn(&mut World, &str)>,
    /// Puts the caret in the message field.
    pub focus: Rc<dyn Fn(&mut World)>,
    /// Opens a Record as the thread's own links do.
    pub open: Rc<dyn Fn(&mut World, RecordId)>,
    /// The thread's call controls under a node (Boards' call bar).
    pub call: Rc<ForPage>,
    /// One line under a node while a call is live in the thread: who is in it and "Join call".
    pub live_call: Rc<ForPage>,
    /// Adds `text` to the end of the message field, for review before it is sent.
    pub draft: Rc<dyn Fn(&mut World, &str)>,
}

/// `(world, parent, record, thread, left)`: thread `thread` of `record` alone under `parent`, its
/// messages and composer without the threads' header, tabs or settings; `left` runs when the
/// thread is deleted from it.
pub type ForThreadView =
    dyn Fn(&mut World, NodeIdx, RecordId, RecordId, Rc<dyn Fn(&mut World)>) -> ThreadHandle;
pub struct ThreadView(pub Rc<ForThreadView>);

/// One workspace grant a Fiote holds now (Fiote Settings → Permissions): who holds it, in which
/// thread, on what, and what it allows, in words.
#[derive(Clone, PartialEq)]
pub struct FioteGrant {
    pub key: String,
    pub who: String,
    pub thread: String,
    pub target: String,
    pub shares_view: bool,
    pub has_sketch: bool,
}
/// The grants a Fiote Castle's Cell holds, as a tracked read.
pub type ListFioteGrants = dyn Fn(&mut World, lince_content::vocab::ItemId) -> Vec<FioteGrant>;
/// Local workspace requests (thread, Fiote Record) waiting for a decision, oldest first.
pub type PendingFioteGrants =
    dyn Fn(&mut World, lince_content::vocab::ItemId) -> Vec<(String, String)>;
/// Revokes grant `key` at once.
pub type RevokeFioteGrant = dyn Fn(&mut World, &str);
/// Reveal the local sketch of grant `key` beside the requesting conversation.
pub type ShowFioteSketch = dyn Fn(&mut World, lince_content::vocab::ItemId, &str);
/// Interrupt one Fiote in one thread, or revoke all local access on Stop everything.
pub type StopFioteGrants = dyn Fn(&mut World, Option<(&str, &str)>);
/// The live workspace grants of Fiotes, and how to revoke one. With none installed, Permissions
/// lists only outside connections.
pub struct FioteGrants {
    pub list: Rc<ListFioteGrants>,
    pub pending: Rc<PendingFioteGrants>,
    pub show_sketch: Rc<ShowFioteSketch>,
    pub revoke: Rc<RevokeFioteGrant>,
    pub stop: Rc<StopFioteGrants>,
}

/// Opens Configuration at its Fiote appearance page. With none installed, Fiote Settings shows
/// the appearance page itself ([`FioteAppearance`]).
pub struct OpenFioteAppearance(pub Rc<dyn Fn(&mut World)>);

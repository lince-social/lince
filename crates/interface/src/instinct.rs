use std::rc::Rc;
use std::sync::Arc;

use lince_content::reactive::RtExt;
use lince_content::vocab::ItemId;
use lince_content::world::{ShellEvent, World};
use lince_instinct::book::{Book, Page, valid_page};
use lince_instinct::{Instinct, Kind, ReaderDef, StartLesson};
use lince_practice::practice::{LearningProgress, Mode, Operation};
use lince_scene::{Content, Pid, SceneOp, Text, Value};

use crate::adding::NewItem;
use crate::saving::Settings;

pub const READER: &str = "instinct.reader";
pub const SEEDED: &str = "instinct.seeded";
pub(crate) const PAGE: &str = "instinct.page";

pub const OP_OPEN_EDIT: &str = "open edit mode";

pub fn is_kind(kind: &str) -> bool {
    kind == READER
}

pub fn is_default(_kind: &str) -> bool {
    false
}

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

pub struct Installed {
    pub instinct: Instinct,
}

impl std::fmt::Debug for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("instinct::Installed")
            .finish_non_exhaustive()
    }
}

pub fn install(w: &mut World) -> Rc<Installed> {
    let installed = Rc::new(Installed {
        instinct: Instinct::install(w),
    });
    w.set_ext(installed.clone());
    let root = w.rt.root();
    let start = w.rt.event_name(lince_instinct::START_LESSON);
    let record = w.rt.event_name(lince_instinct::OPEN_RECORD);
    let reference = w.rt.event_name(lince_instinct::OPEN_REFERENCE);
    let karma = w.rt.event_name(lince_instinct::OPEN_KARMA);
    w.within(root, |w| {
        w.listen(start, |w, msg| {
            if let Some(s) = msg.payload.downcast_ref::<StartLesson>() {
                crate::lesson::start(
                    w,
                    &s.page,
                    if s.assisted {
                        Mode::Assisted
                    } else {
                        Mode::Free
                    },
                );
            }
        });
        w.listen(record, |w, msg| {
            if let Some(r) = msg.payload.downcast_ref::<Arc<str>>() {
                open_record(w, r);
            }
        });
        w.listen(reference, |w, msg| {
            if let Some(r) = msg.payload.downcast_ref::<Arc<str>>() {
                if r.trim().is_empty() || r.len() > lince_insight::source::MAX_SAVED_BYTES {
                    w.notices.push("This source reference is invalid.".into());
                } else {
                    crate::insight::add_source(w, r);
                }
            }
        });
        w.listen(karma, |w, msg| {
            if let Some(search) = msg.payload.downcast_ref::<Arc<str>>() {
                let placement = crate::adding::new_placement(
                    Content::Native {
                        kind: Text::from(crate::life::KARMA),
                    },
                    [0.0, 0.0],
                    [980.0, 620.0],
                    "Karma Castle",
                );
                let settings = vec![(
                    Text::from(crate::life::key::KARMA_FILTER),
                    Value::Text(Text::from(&**search)),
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
        });
    });
    w.on_shell(Rc::new(|w: &mut World, ev: &ShellEvent| {
        if let ShellEvent::Mode { edit: true, .. } = *ev {
            w.report_operation(0, OP_OPEN_EDIT);
        }
    }));
    installed
}

fn open_record(w: &mut World, reference: &str) {
    let spec = lince_instinct::runs::InstinctRun::Resolve {
        reference: reference.into(),
    }
    .spec();
    let id = w.run(None, None, &spec);
    w.on_run_end(id, move |w, result| {
        w.forget_run(id);
        if let Some(uid) = result.reply().and_then(|r| r.get::<String>()) {
            place_record(w, uid);
        } else {
            w.notices.push("Record not found or unavailable.".into());
        }
    });
}

fn place_record(w: &mut World, reference: &str) {
    let id = nucleus::rows::key_of(reference).0;
    let placement = crate::adding::new_placement(
        Content::Native {
            kind: Text::from(crate::records::RECORD_VIEW),
        },
        [0.0, 0.0],
        lince_records::view::SIZE,
        "Record",
    );
    let settings = vec![
        (Text::from("record.id"), Value::Int(id as i64)),
        (Text::from("record.uid"), Value::Text(Text::from(reference))),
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

pub fn reader_def(settings: &[(Text, Value)]) -> ReaderDef {
    let page = settings
        .iter()
        .find(|(k, _)| &**k == PAGE)
        .and_then(|(_, v)| match v {
            Value::Text(t) if valid_page(t) => Some(Arc::<str>::from(&**t)),
            _ => None,
        });
    ReaderDef { page }
}

pub fn reader_settings(d: &ReaderDef) -> Settings {
    d.page
        .iter()
        .map(|p| (Text::from(PAGE), Value::Text(Text::from(&**p))))
        .collect()
}

pub fn declare(
    w: &mut World,
    item: ItemId,
    kind: &str,
    title: &str,
    settings: &[(Text, Value)],
    pid: Pid,
    _ws: u8,
) -> bool {
    if kind != READER {
        return false;
    }
    let Some(i) = w.ext::<Installed>() else {
        return false;
    };
    let instinct = i.instinct.clone();
    crate::saving::watch(
        w,
        item,
        pid,
        settings,
        Rc::new(move |w: &mut World, item| {
            instinct
                .settings(w, item)
                .map(|d| reader_settings(&d))
                .unwrap_or_default()
        }),
    );
    w.add_item(
        item,
        title,
        i.instinct.builder(Kind::Reader(reader_def(settings))),
    );
    true
}

pub fn forget(w: &mut World, items: &[ItemId]) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    for &item in items {
        i.instinct.close(w, item);
    }
}

fn teaching_text(body: &str) -> &str {
    let body = body.trim();
    body.strip_prefix("\"\"\"")
        .and_then(|b| b.strip_suffix("\"\"\""))
        .map_or(body, str::trim)
}

pub fn read_book() -> Book {
    let records = match engine::instinct::records() {
        Ok(records) => records,
        Err(error) => return no_book(&error.to_string()),
    };
    let declared = lince_practice::handbook::pages();
    let lessons: Vec<&'static lince_practice::practice::Lesson> =
        lince_practice::practice::lessons()
            .iter()
            .chain(lince_practice::handbook::reading())
            .collect();
    let starts = |slug: &str| {
        lince_practice::content::start(slug).is_some()
            || lessons
                .iter()
                .any(|l| l.subject == slug || l.steps.iter().any(|s| s.slug == slug))
    };
    let by_slug = |slug: &str| records.iter().find(|r| r.slug.as_deref() == Some(slug));
    let mut pages = Vec::new();
    for d in declared {
        let Some(r) = by_slug(d.slug) else { continue };
        pages.push(Page {
            id: Arc::from(d.slug),
            uid: Arc::from(r.projection.uid.as_str()),
            title: Arc::from(r.head.as_str()),
            chapter: Arc::from(by_slug(d.chapter).map_or(d.chapter, |c| c.head.as_str())),
            body: Arc::from(teaching_text(&r.body)),
            lesson: starts(d.slug),
            foundations: lince_practice::handbook::foundations(d.slug)
                .iter()
                .map(|f| Arc::from(*f))
                .collect(),
            reference: d.reference.map(Arc::from),
            habit: r.projection.uid == engine::karma_habits::GUIDE,
        });
    }
    for r in &records {
        let slug = r.slug.as_deref();
        if slug.is_some_and(|s| {
            declared.iter().any(|d| d.slug == s)
                || s.starts_with("step-")
                || s.starts_with("instinct-")
        }) {
            continue;
        }
        pages.push(Page {
            id: Arc::from(slug.unwrap_or(r.projection.uid.as_str())),
            uid: Arc::from(r.projection.uid.as_str()),
            title: Arc::from(r.head.as_str()),
            chapter: Arc::from("Reference"),
            body: Arc::from(teaching_text(&r.body)),
            lesson: false,
            foundations: slug
                .map(|s| {
                    lince_practice::handbook::foundations(s)
                        .iter()
                        .map(|f| Arc::from(*f))
                        .collect()
                })
                .unwrap_or_default(),
            reference: None,
            habit: r.projection.uid == engine::karma_habits::GUIDE,
        });
    }
    Book {
        loaded: true,
        pages,
        error: None,
    }
}

pub fn no_book(error: &str) -> Book {
    Book {
        loaded: true,
        pages: Vec::new(),
        error: Some(Arc::from(error)),
    }
}

pub fn set_book(w: &mut World, book: Book) {
    if let Some(i) = w.ext::<Installed>() {
        i.instinct.set_book(w, book);
    }
}

pub fn progress(w: &mut World, p: &LearningProgress) {
    let Some(i) = w.ext::<Installed>() else {
        return;
    };
    let shown =
        p.0.iter()
            .map(|(page, state)| {
                (
                    Arc::<str>::from(page.as_str()),
                    Arc::<str>::from(format!("{state:?}")),
                )
            })
            .collect();
    i.instinct.set_progress(w, shown);
}

const NAMES: [(&str, Operation); 88] = [
    (OP_OPEN_EDIT, Operation::OpenEdit),
    ("place a Sand", Operation::PlaceSand),
    ("compose a Castle", Operation::ComposeCastle),
    ("ungroup a Castle", Operation::UngroupCastle),
    ("place an Area", Operation::PlaceArea),
    ("attract with an Area", Operation::Attract),
    ("repel with an Area", Operation::Repel),
    ("create a Protein Area", Operation::CreateProteinArea),
    ("preview a Protein", Operation::PreviewProtein),
    ("present Record properties", Operation::PresentProperties),
    ("match a Record with an Area", Operation::MatchRecord),
    ("enter an Area", Operation::EnterArea),
    ("leave an Area", Operation::LeaveArea),
    ("create a workspace", Operation::CreateWorkspace),
    ("frame the canvas", Operation::FrameCanvas),
    ("move a Sand", Operation::MoveSand),
    ("edit a text Sand", Operation::EditText),
    ("set an appearance", Operation::SetAppearance),
    ("reset an appearance", Operation::ResetAppearance),
    ("inspect the shortcuts", Operation::InspectShortcuts),
    ("scale with an Area", Operation::ScaleArea),
    ("disable an Area effect", Operation::DisableAreaEffect),
    ("inspect an Area", Operation::InspectArea),
    ("read a Record", Operation::ReadRecord),
    ("open the Record views", Operation::OpenRecordViews),
    ("read a Record's Facts", Operation::ReadFacts),
    ("arrange a Protein", Operation::ArrangeProtein),
    ("move a task", Operation::MoveTask),
    ("start the stopwatch", Operation::StartTimer),
    ("stop the stopwatch", Operation::StopTimer),
    ("submit an operation", Operation::SetOperation),
    ("save a Frequency", Operation::CreateFrequency),
    ("save a rule", Operation::RunRule),
    ("pause a rule", Operation::PauseRule),
    (lince_instinct::OP_HABIT_PREVIEW, Operation::PreviewHabit),
    (lince_instinct::OP_HABIT_IMPORT, Operation::ImportHabit),
    (lince_instinct::OP_HABIT_COMPLETE, Operation::CompleteHabit),
    ("save a Command", Operation::SaveCommand),
    ("run a Command", Operation::RunCommand),
    ("step a simulation", Operation::StepSimulation),
    ("stop a simulation", Operation::StopSimulation),
    ("inspect a Fiote", Operation::InspectFiote),
    ("open a file", Operation::OpenPracticeFile),
    ("save a file", Operation::EditSavePracticeFile),
    (
        "inspect the language tools",
        Operation::InspectLanguageTools,
    ),
    ("turn a document page", Operation::NextDocumentPage),
    ("inspect a terminal", Operation::InspectTerminal),
    ("open the file chooser", Operation::InspectFileChoices),
    ("cancel the file chooser", Operation::CancelFileChoices),
    ("inspect an Organ", Operation::InspectOrgan),
    ("switch the Organ", Operation::SwitchOrgan),
    ("pair a contact", Operation::PairContact),
    ("inspect access", Operation::InspectAccess),
    ("share Records", Operation::ShareRecords),
    ("inspect the devices", Operation::InspectDevices),
    ("inspect the mail", Operation::InspectMail),
    ("search discovery", Operation::SearchDiscovery),
    ("prepare an announcement", Operation::PrepareAnnouncement),
    ("open a discovery request", Operation::OpenDiscoveryRequest),
    ("inspect the calls", Operation::InspectCalls),
    ("inspect the backup", Operation::InspectBackup),
    ("check a transfer", Operation::CheckTransfer),
    ("agree to a transfer", Operation::AgreeTransfer),
    ("activate a transfer", Operation::ActivateTransfer),
    ("pause a transfer rule", Operation::PauseTransferRule),
    (
        lince_instinct::OP_PREVIEW_CONFLICT,
        Operation::PreviewImportConflict,
    ),
    (
        lince_instinct::OP_CANCEL_PREVIEW,
        Operation::CancelImportPreview,
    ),
    (
        lince_instinct::OP_PREVIEW_CLEAN,
        Operation::PreviewCleanImport,
    ),
    (lince_instinct::OP_IMPORT, Operation::ImportPreparedRecords),
    ("export Records to files", Operation::ExportPracticeFiles),
    ("apply a file edit", Operation::EditPracticeFile),
    ("stop a folder sync", Operation::StopPracticeSync),
    ("send a file copy", Operation::SendPracticeCopy),
    ("accept a file copy", Operation::AcceptPracticeCopy),
    ("play a recording", Operation::PreviewRecording),
    ("stop a recording", Operation::StopRecordingPlayback),
    ("enable an Area sound", Operation::EnableAreaSound),
    ("assign an Area sound", Operation::AssignAreaSound),
    ("preview an Area sound", Operation::PreviewAreaSound),
    ("add a shader example", Operation::AddShaderExample),
    ("switch to the spatial view", Operation::SwitchSpatialView),
    ("return to the flat view", Operation::ReturnFlatView),
    ("save a custom Castle", Operation::SaveCustomCastle),
    ("add a custom Castle", Operation::AddCustomCastle),
    ("inspect a control", Operation::InspectControl),
    ("inspect the information", Operation::InspectInformation),
    ("inspect a Sand's credits", Operation::InspectSandCredits),
    ("inspect the Laboratory", Operation::InspectLaboratory),
];

pub fn of_the_screen(operation: Operation) -> bool {
    matches!(
        operation,
        Operation::InspectFileChoices
            | Operation::CancelFileChoices
            | Operation::SaveCustomCastle
            | Operation::AddCustomCastle
    )
}

pub fn performs(name: &str) -> Option<Operation> {
    NAMES
        .iter()
        .find(|(named, _)| *named == name)
        .map(|(_, operation)| *operation)
}

pub fn confirmable(operation: Operation) -> bool {
    use Operation as O;
    matches!(
        operation,
        O::OpenEdit
            | O::PreviewHabit
            | O::ImportHabit
            | O::CompleteHabit
            | O::PreviewImportConflict
            | O::PreviewCleanImport
            | O::CancelImportPreview
            | O::ImportPreparedRecords
            | O::PlaceSand
            | O::PlaceArea
            | O::ComposeCastle
            | O::UngroupCastle
            | O::Attract
            | O::Repel
            | O::CreateProteinArea
            | O::PreviewProtein
            | O::PresentProperties
            | O::MatchRecord
            | O::EnterArea
            | O::LeaveArea
            | O::CreateWorkspace
            | O::FrameCanvas
            | O::MoveSand
            | O::EditText
            | O::SetAppearance
            | O::ResetAppearance
            | O::InspectShortcuts
            | O::ScaleArea
            | O::DisableAreaEffect
            | O::InspectArea
            | O::OpenRecordViews
            | O::ReadFacts
            | O::ArrangeProtein
            | O::MoveTask
            | O::SetOperation
            | O::CreateFrequency
            | O::RunRule
            | O::PauseRule
            | O::SaveCommand
            | O::RunCommand
            | O::StepSimulation
            | O::StopSimulation
            | O::OpenPracticeFile
            | O::EditSavePracticeFile
            | O::InspectLanguageTools
            | O::NextDocumentPage
            | O::InspectTerminal
            | O::InspectFileChoices
            | O::CancelFileChoices
            | O::InspectCalls
            | O::SendPracticeCopy
            | O::AcceptPracticeCopy
            | O::InspectOrgan
            | O::SwitchOrgan
            | O::PairContact
            | O::InspectAccess
            | O::ShareRecords
            | O::InspectDevices
            | O::InspectMail
            | O::SearchDiscovery
            | O::PrepareAnnouncement
            | O::OpenDiscoveryRequest
            | O::InspectBackup
            | O::CheckTransfer
            | O::AgreeTransfer
            | O::ActivateTransfer
            | O::PauseTransferRule
            | O::ExportPracticeFiles
            | O::EditPracticeFile
            | O::StopPracticeSync
            | O::PreviewRecording
            | O::StopRecordingPlayback
            | O::EnableAreaSound
            | O::AssignAreaSound
            | O::PreviewAreaSound
            | O::SwitchSpatialView
            | O::ReturnFlatView
            | O::SaveCustomCastle
            | O::AddCustomCastle
            | O::InspectControl
            | O::InspectInformation
            | O::InspectSandCredits
            | O::InspectLaboratory
    )
}

pub fn target(operation: Operation) -> Option<lince_workspace::tutorial::Target> {
    use Operation as O;
    use lince_content::lang::{Token, tr};
    use lince_content::rows::Role;
    use lince_workspace::edit::Tab;
    let (role, name) = match operation {
        O::OpenEdit => (Role::Button, tr(Token::EditMode)),
        O::FrameCanvas => (Role::Button, tr(Token::Recenter)),
        O::MoveSand => (Role::Button, tr(Token::BringHere)),
        O::SwitchSpatialView => (Role::Button, lince_workspace::toolbar::VIEW),
        O::ReturnFlatView => (Role::Button, lince_workspace::toolbar::VIEW),
        O::ComposeCastle => (Role::Button, "Group selected Sands"),
        O::UngroupCastle => (Role::Button, "Ungroup Sands"),
        O::InspectShortcuts => (Role::Button, Tab::Shortcuts.name()),
        O::InspectInformation => (Role::Button, Tab::Information.name()),
        O::InspectSandCredits => (Role::Button, Tab::Licenses.name()),
        O::InspectArea => (Role::Button, Tab::Areas.name()),
        O::CreateProteinArea => (Role::Button, lince_components::protein::panel::MAKE),
        O::PreviewProtein => (Role::Button, lince_records::protein::RUN),
        O::StartTimer | O::StopTimer => (Role::Button, "Start"),
        O::StepSimulation => (Role::Button, "Next event"),
        O::StopSimulation => (Role::Button, "Stop"),
        O::PreviewRule => (Role::Button, "Simulation"),
        O::RunRule => (Role::Button, "Save"),
        O::SaveCommand => (Role::Button, "Save command"),
        O::PreviewHabit => (Role::Button, "Preview daily task"),
        O::ImportHabit => (Role::Button, "Import daily task"),
        O::PreviewImportConflict | O::PreviewCleanImport => {
            (Role::Button, lince_instinct::import::PREVIEW)
        }
        O::CancelImportPreview => (Role::Button, "Cancel import"),
        O::ImportPreparedRecords => (Role::Button, "Import these Records"),
        O::OpenPracticeFile => (Role::Button, "Open…"),
        O::InspectLanguageTools => (Role::Button, "Language tools"),
        O::SetOperation => (Role::TextInput, lince_files::operation::FIELD_NAME),
        O::SendPracticeMessage => (Role::Button, "Send message"),
        O::InspectOrgan => (Role::Button, "Inspect this Organ"),
        O::SwitchOrgan => (Role::Button, "Switch to Organ"),
        O::PairContact => (Role::Button, "Add known contact"),
        O::InspectAccess => (Role::Button, "Inspect effective authority"),
        O::ShareRecords => (Role::Button, "Sync and inspect shared Record"),
        O::InspectDevices => (Role::Button, "Refresh device status and waiting visitors"),
        O::InspectMail => (Role::Button, "Refresh outgoing mail"),
        O::SearchDiscovery => (Role::Button, "Search discovery"),
        O::PrepareAnnouncement => (Role::Button, "Save announcement draft"),
        O::OpenDiscoveryRequest => (Role::Button, "Open discovery request"),
        O::InspectBackup => (Role::Button, "Inspect owner backup"),
        O::CheckTransfer => (Role::Button, "Check transfer"),
        O::AgreeTransfer => (Role::Button, "Agree to transfer"),
        O::ActivateTransfer => (Role::Button, "Activate occurrence"),
        O::PauseTransferRule => (Role::Button, "Pause transfer rule"),
        O::ExportPracticeFiles => (Role::Button, "Export practice Records"),
        O::EditPracticeFile => (Role::Button, "Apply the example file edit"),
        O::StopPracticeSync => (Role::Button, "File sync: on"),
        O::PreviewRecording => (Role::Button, "▶ Preview FX"),
        O::StopRecordingPlayback => (Role::Button, "■ Stop playback"),
        O::EnableAreaSound => (Role::Button, "Enable sound area"),
        O::AssignAreaSound => (
            Role::Button,
            "Assign enter sound · recordings/instinct-demo.wav",
        ),
        O::PreviewAreaSound => (Role::Button, "Preview enter sound"),
        O::SaveCustomCastle => (Role::Button, "Save the selection"),
        O::InspectLaboratory => (Role::Button, "Laboratory"),
        _ => return None,
    };
    Some(lince_workspace::tutorial::Target {
        role,
        name: Arc::from(name),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_readers_entry_round_trips_and_a_bad_one_opens_the_first() {
        let d = ReaderDef {
            page: Some(Arc::from("karma")),
        };
        assert_eq!(reader_def(&reader_settings(&d)), d);
        assert_eq!(
            reader_settings(&ReaderDef::default()).len(),
            0,
            "the first entry saves nothing"
        );
        let long = "x".repeat(257);
        for bad in [
            Value::Text(Text::from("")),
            Value::Text(Text::from(long.as_str())),
            Value::Text(Text::from("a\nb")),
            Value::Int(3),
        ] {
            assert_eq!(
                reader_def(&[(Text::from(PAGE), bad)]),
                ReaderDef::default(),
                "I26"
            );
        }
        assert!(is_kind(READER) && !is_kind("life.karma") && !is_default(READER));
    }

    #[test]
    fn every_name_is_one_operations_and_none_repeats_the_components_own() {
        for (i, (name, operation)) in NAMES.iter().enumerate() {
            assert!(
                NAMES[..i].iter().all(|(n, o)| n != name && o != operation),
                "{name} is listed once"
            );
            assert_eq!(performs(name), Some(*operation));
            assert_eq!(
                crate::lesson::performs(name),
                Some(*operation),
                "{name} reaches the lesson engine"
            );
        }
        assert_eq!(NAMES.iter().filter(|(_, o)| confirmable(*o)).count(), 83);
        assert!(
            confirmable(Operation::InspectOrgan)
                && confirmable(Operation::CheckTransfer)
                && confirmable(Operation::PreviewRecording)
        );
        assert_eq!(
            performs("complete a task"),
            None,
            "the Todo's is the lesson engine's own"
        );
    }

    #[test]
    fn a_target_is_named_only_for_an_operation_that_is_waited_for() {
        for (name, operation) in NAMES {
            if let Some(t) = target(operation) {
                assert!(
                    confirmable(operation) || crate::lesson::performs(name).is_some(),
                    "{name}"
                );
                assert!(!t.name.is_empty(), "{name}");
            }
        }
        assert_eq!(
            target(Operation::StartTimer),
            target(Operation::StopTimer),
            "one control starts and pauses the stopwatch"
        );
        assert_eq!(
            target(Operation::CompleteTask),
            None,
            "a task's control is named after its Record"
        );
        assert!(of_the_screen(Operation::CancelFileChoices) && !of_the_screen(Operation::RunRule));
    }

    #[test]
    fn the_teaching_text_drops_the_triple_quotes() {
        assert_eq!(teaching_text("\"\"\"\nHello.\n\"\"\""), "Hello.");
        assert_eq!(teaching_text("  Plain.  "), "Plain.");
    }
}

//! A tutorial command controls a card. The named operation on a practice
//! step is an observation the runner expects, never permission to bypass
//! the caller's active lesson, execute a shell or contact a real peer.
use super::*;
use lince_practice::practice::{
    Effect, Lesson as Book, Mode as PracticeMode, Observation, Operation, Progress, Runner, Step,
    Ticket,
};
use lince_workspace::tutorial::{Lesson, LessonPage, Mode, TutorialOp as T};

fn card() -> Lesson {
    Lesson {
        title: "Guided".into(),
        mode: Mode::Free,
        intro: None,
        instructions: "First action".into(),
        status: "Ready".into(),
        can_perform: true,
        next_page: None,
        can_retry: false,
        closed_summary: None,
        target: None,
        practice: true,
        samples: Vec::new(),
    }
}

fn request(op: &T) -> Call {
    desktop("workspace/tutorial", json!(op))
}

pub(super) fn exercise(w: &mut World, cases: &mut Cases) {
    let model = workspace::model(w).unwrap();
    let saved_pages = w.peek(model.lesson_pages).unwrap();
    let saved_lesson = w.peek(model.lesson).unwrap();
    w.set(
        model.lesson_pages,
        vec![LessonPage {
            page: "guide".into(),
            title: "Guided".into(),
        }],
    );
    w.set(model.lesson, None);
    let mut operations = json!({});
    for (name, op) in [
        (
            "Start",
            T::Start {
                page: "guide".into(),
                mode: Mode::Free,
            },
        ),
        ("Mode", T::Mode(Mode::Assisted)),
        ("Perform", T::Perform),
        ("Next", T::Next),
        ("Skip", T::Skip),
        ("Retry", T::Retry),
        ("Continue", T::Continue),
        ("Close", T::Close),
        ("Keep", T::Keep),
        ("Discard", T::Discard),
    ] {
        let live = match &op {
            T::Start { .. } => None,
            T::Retry => Some(Lesson {
                can_perform: false,
                can_retry: true,
                ..card()
            }),
            T::Continue => Some(Lesson {
                can_perform: false,
                next_page: Some("Next".into()),
                ..card()
            }),
            T::Keep | T::Discard => Some(Lesson {
                can_perform: false,
                closed_summary: Some("Stopped".into()),
                ..card()
            }),
            _ => Some(card()),
        };
        w.set(model.lesson, live);
        let call = request(&op);
        let offer = handle(w, Intent::Check(call.clone()), true).unwrap();
        let proof = outbox(w, &call, Op::Tutorial(op)).unwrap();
        assert_eq!(proof["review"], true);
        let mut changed = card();
        changed.instructions = "Other step".into();
        w.set(model.lesson, Some(changed));
        assert!(handle(w, apply(&call, offer["guard"].clone()), true).is_err());
        assert!(model.take_ops().is_empty());
        operations[name] = json!({"digest":proof["receipt"],"refusal":"the active lesson step changed before delivery"});
    }
    w.set(model.lesson, Some(card()));
    let next = handle(w, Intent::Check(request(&T::Next)), true).unwrap();
    assert!(handle(w, apply(&request(&T::Skip), next["guard"].clone()), true).is_err());
    for unavailable in [
        T::Retry,
        T::Continue,
        T::Keep,
        T::Discard,
        T::Start {
            page: "missing".into(),
            mode: Mode::Free,
        },
    ] {
        assert!(handle(w, Intent::Check(request(&unavailable)), true).is_err());
    }
    assert!(model.take_ops().is_empty());
    w.set(model.lesson_pages, saved_pages);
    w.set(model.lesson, saved_lesson);
    let digest = nucleus::json::sha256_hex(&operations).unwrap();
    cases.save(
        "workspace",
        "tutorial",
        json!({"receipt":digest,"operations":operations,
        "kind":"guided practice card dispatched to the Workspace outbox",
        "refusal":"stale step, substituted action, missing page or unavailable card option"}),
    );
}

#[test]
fn a_practice_step_accepts_only_its_own_confirmation() {
    macro_rules! lessons {
        ($($operation:ident),+) => {
            static STEPS:&[Step]=&[$(Step{slug:stringify!($operation),subject:"handbook",
                operation:Some(Operation::$operation)}),+];
            // A new confirmation type needs to participate here too.
            fn slug(op:Operation)->&'static str {
                match op {$(Operation::$operation=>stringify!($operation)),+}
            }
        };
    }
    lessons!(
        OpenEdit,
        PlaceSand,
        ComposeCastle,
        UngroupCastle,
        PlaceArea,
        Attract,
        Repel,
        CreateProteinArea,
        PreviewProtein,
        PresentProperties,
        MatchRecord,
        EnterArea,
        LeaveArea,
        CreateWorkspace,
        FrameCanvas,
        MoveSand,
        EditText,
        SetAppearance,
        ResetAppearance,
        InspectShortcuts,
        ScaleArea,
        DisableAreaEffect,
        InspectArea,
        ReadRecord,
        ApplyAssertion,
        ReadVocabulary,
        OpenRecordViews,
        ReadFacts,
        ArrangeProtein,
        CompleteTask,
        UndoTask,
        MoveTask,
        StartTimer,
        StopTimer,
        OpenDatedRecord,
        SetOperation,
        ShowNotice,
        DismissNotice,
        CreateFrequency,
        PreviewRule,
        RunRule,
        PauseRule,
        PreviewHabit,
        ImportHabit,
        CompleteHabit,
        SaveCommand,
        RunCommand,
        StepSimulation,
        StopSimulation,
        InspectFiote,
        InspectOrgan,
        SwitchOrgan,
        PairContact,
        InspectAccess,
        ShareRecords,
        InspectDevices,
        InspectMail,
        SearchDiscovery,
        PrepareAnnouncement,
        OpenDiscoveryRequest,
        SendPracticeMessage,
        InspectCalls,
        CheckTransfer,
        AgreeTransfer,
        ActivateTransfer,
        PauseTransferRule,
        PreviewImportConflict,
        CancelImportPreview,
        PreviewCleanImport,
        ImportPreparedRecords,
        ExportPracticeFiles,
        EditPracticeFile,
        StopPracticeSync,
        SendPracticeCopy,
        AcceptPracticeCopy,
        InspectBackup,
        OpenPracticeFile,
        EditSavePracticeFile,
        InspectLanguageTools,
        NextDocumentPage,
        InspectTerminal,
        InspectFileChoices,
        CancelFileChoices,
        PreviewRecording,
        StopRecordingPlayback,
        EnableAreaSound,
        AssignAreaSound,
        PreviewAreaSound,
        AddShaderExample,
        SwitchSpatialView,
        ReturnFlatView,
        SaveCustomCastle,
        AddCustomCastle,
        InspectControl,
        InspectInformation,
        InspectSandCredits,
        InspectLaboratory
    );
    static LESSON: Book = Book {
        subject: "handbook",
        prerequisites: &[],
        steps: STEPS,
    };
    let mut runner = Runner::start(11, &LESSON, PracticeMode::Free, Default::default());
    for (index, step) in STEPS.iter().enumerate() {
        let Effect::Execute { ticket, operation } = runner.next(Observation::Waiting, 0, 100)
        else {
            panic!("unavailable step {}", step.slug);
        };
        assert_eq!(slug(operation), step.slug);
        let other = Ticket {
            session: ticket.session + 1,
            ..ticket
        };
        assert_eq!(runner.response(other, Observation::Complete), Effect::None);
        assert_eq!(runner.step, index);
        let completed = runner.response(ticket, Observation::Complete);
        assert_eq!(
            completed,
            if index + 1 == STEPS.len() {
                Effect::Finished
            } else {
                Effect::Advanced
            }
        );
        assert_eq!(runner.progress.0[step.slug], Progress::Practiced);
        assert_eq!(runner.response(ticket, Observation::Complete), Effect::None);
    }
}

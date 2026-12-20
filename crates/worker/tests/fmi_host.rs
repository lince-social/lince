//! The FMI 3 host (Ailuros FMI, "Add … a distinct Co-Simulation job to `crates/worker`. Keep the
//! FMU binary and its state handles inside the worker."), run through the launcher exactly as the
//! app runs it: a confined worker of this crate's `lince-bounded-worker`, one call per frame.
//!
//! The model is `tests/fmu/insulated_body.c`, compiled here with the system C compiler (`$CC`, or
//! `cc`) and packed with `tests/fmu/modelDescription.xml` into a `.fmu`. Every expected number is
//! a hand calculation of dT/dt = P / C, never a value read back from the code under test:
//!
//! - 0.8 W into 10 J/K for one second in ten 0.1 s steps: 300 + 0.8 × 1 / 10 = 300.08 K;
//! - the loss switched off at its event at 0.35 s: 300 + 0.8 × 0.35 / 10 = 300.028 K, held to 1 s;
//! - the library's digest is BLAKE3 of the file the compiler wrote, computed here.
//!
//! The Dahlquist reference (`#[ignore]`, the `fmi-reference` job of `.github/workflows/ailuros.yml`)
//! runs the released Reference FMUs v0.0.42 through the same host and reports two independent
//! claims: the exchange reproduces the model's own Euler sequence, 0.9¹⁰ = 0.34867844, within
//! 1e−8, and that same answer misses the analytical e⁻¹ = 0.36787944 by more than 0.001.
//!
//! A kernel that cannot hold Landlock and the system-call filter cannot run foreign code at all;
//! such a test says so on its error output and passes without claiming it, as fixture B53 does.

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use lince_worker::fmi::{self, Call, Open, Reply, StateOffer, Stepped, UnpackLimits};
use lince_worker::launcher::{CallError, Closed, Session};
use lince_worker::{
    Budget, CHILD_COMMAND, Cancel, Input, Job, Launcher, Limits, MIB, Request, Requirement,
    SealedBlob,
};

const TOKEN: &str = "{lince-insulated-body-1}";
const TIME: u32 = 0;
const POWER: u32 = 1;
const TEMPERATURE: u32 = 2;
const EVENT_TIME: u32 = 4;
const CRASH: u32 = 5;

fn reference_host() -> bool {
    std::env::var_os("LINCE_TEST_SIBLING_WORKER").as_deref() == Some(std::ffi::OsStr::new("1"))
}

fn launcher(scratch: &Path) -> Launcher {
    let program = if reference_host() {
        std::env::current_exe()
            .expect("the test executable")
            .with_file_name("lince-bounded-worker")
    } else {
        env!("CARGO_BIN_EXE_lince-bounded-worker").into()
    };
    Launcher::new(program, vec![CHILD_COMMAND.into()], scratch)
}

fn skip(test: &str, why: &str) {
    eprintln!("{test}: not proved on this kernel: {why}");
}

/// Compiles the test model and packs it as an `.fmu`; returns the archive and the library's
/// BLAKE3, computed here from the compiler's output.
fn insulated_body(dir: &Path) -> (Vec<u8>, String) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fmu");
    let library = dir.join("insulated_body.so");
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let status = Command::new(&compiler)
        .args(["-shared", "-fPIC", "-O1", "-o"])
        .arg(&library)
        .arg(here.join("insulated_body.c"))
        .status()
        .unwrap_or_else(|e| panic!("the C compiler {compiler} could not be started: {e}"));
    assert!(status.success(), "the test model did not compile: {status}");
    let bytes = std::fs::read(&library).expect("the compiled model");
    let digest = blake3::hash(&bytes).to_hex().to_string();
    let platform = fmi::platform().expect("a platform this host loads binaries for");
    let description = std::fs::read(here.join("modelDescription.xml")).expect("the description");
    (
        pack(&[
            ("modelDescription.xml", &description),
            ("sources/buildDescription.xml", include_bytes!("fmu/buildDescription.xml")),
            ("sources/insulated_body.c", include_bytes!("fmu/insulated_body.c")),
            (&fmi::library_member(platform, "insulated_body"), &bytes),
            ("resources/readme.txt", b"an insulated body"),
        ]),
        digest,
    )
}

fn pack(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .expect("an entry");
        writer.write_all(bytes).expect("written");
    }
    writer.finish().expect("an archive").into_inner()
}

fn open_job(state: StateOffer, early: bool, identifier: &str, token: &str) -> Job {
    Job::Fmi(Open {
        archive: 0,
        model_identifier: identifier.to_string(),
        instantiation_token: token.to_string(),
        instance_name: "housing".to_string(),
        state,
        early_return_allowed: early,
        limits: UnpackLimits::DEFAULT,
    })
}

const BOTH: StateOffer = StateOffer {
    get_and_set: true,
    serialize: true,
};

/// Opens a session on `archive`; `None` (said on the error output) where this kernel cannot
/// confine foreign code.
fn open(
    test: &str,
    launcher: &Launcher,
    archive: Vec<u8>,
    job: Job,
    cancel: &Cancel,
) -> Result<Option<Session>, Closed> {
    let limits = Limits {
        memory: 256 * MIB,
        cores: 1,
        processes: 8,
        wall: Duration::from_secs(60),
    };
    let budget = Budget::new(limits.memory, limits.cores);
    let lease = budget.reserve(&limits).expect("a lease");
    let blob = SealedBlob::from_bytes("fmu", &archive).expect("sealed");
    let request = Request {
        name: "fmi".into(),
        job,
        inputs: vec![Input::Sealed(blob)],
        limits,
        readable: fmi::library_paths(),
        requirement: Requirement::Confined,
    };
    match launcher.open_fmi(request, lease, cancel) {
        Ok(session) => Ok(Some(session)),
        Err(closed)
            if closed
                .failure
                .as_deref()
                .is_some_and(|why| why.contains("runs only confined")) =>
        {
            skip(test, closed.failure.as_deref().unwrap_or_default());
            Ok(None)
        }
        Err(closed) => Err(closed),
    }
}

fn values(session: &mut Session, cancel: &Cancel, references: &[u32]) -> Vec<f64> {
    match session.call(
        &Call::GetFloat64 {
            references: references.to_vec(),
        },
        cancel,
    ) {
        Ok(Reply::Values(values)) => values,
        other => panic!("expected values, got {other:?}"),
    }
}

fn set(session: &mut Session, cancel: &Cancel, reference: u32, value: f64) {
    assert_eq!(
        session.call(
            &Call::SetFloat64 {
                references: vec![reference],
                values: vec![value],
            },
            cancel,
        ),
        Ok(Reply::Done)
    );
}

fn step(session: &mut Session, cancel: &Cancel, at: f64, step: f64) -> Stepped {
    match session.call(&Call::DoStep { at, step }, cancel) {
        Ok(Reply::Stepped(stepped)) => stepped,
        other => panic!("expected a step from {at} s, got {other:?}"),
    }
}

fn initialize(session: &mut Session, cancel: &Cancel, parameters: &[(u32, f64)]) {
    assert_eq!(
        session.call(
            &Call::EnterInitialization {
                start: 0.0,
                stop: Some(1.0),
                tolerance: None,
            },
            cancel,
        ),
        Ok(Reply::Done)
    );
    for &(reference, value) in parameters {
        set(session, cancel, reference, value);
    }
    assert_eq!(
        session.call(&Call::ExitInitialization, cancel),
        Ok(Reply::Done)
    );
}

fn close(session: Session, cancel: &Cancel) {
    let closed = session.close(cancel);
    assert_eq!(closed.failure, None, "{:?}", closed.log);
    let ending = closed.ending.expect("an ending");
    assert!(ending.lease_released >= ending.worker_ended);
}

#[test]
fn an_fmu_runs_confined_and_takes_an_insulated_body_to_300_08_k() {
    let scratch = tempfile::tempdir().expect("scratch");
    let (archive, digest) = insulated_body(scratch.path());
    let cancel = Cancel::new().expect("a cancel");
    let launcher = launcher(&scratch.path().join("workers"));
    let job = open_job(BOTH, true, "insulated_body", TOKEN);
    let Some(mut session) = open("300.08 K", &launcher, archive, job, &cancel).expect("opened")
    else {
        return;
    };
    // The binary and platform actually used, recorded by the host.
    let opened = session.opened().clone();
    assert_eq!(Some(opened.platform.as_str()), fmi::platform());
    assert_eq!(
        opened.library,
        fmi::library_member(fmi::platform().unwrap(), "insulated_body")
    );
    assert_eq!(opened.library_blake3, digest);
    assert!(opened.fmi_version.starts_with('3'));
    assert_eq!(opened.state, BOTH);
    assert!(session.enforcement().files.is_held());
    assert!(session.enforcement().system_calls.is_held());
    assert!(session.enforcement().staging.is_executable());

    initialize(&mut session, &cancel, &[]);
    set(&mut session, &cancel, POWER, 0.8);
    for k in 0..10 {
        let at = f64::from(k) * 0.1;
        let stepped = step(&mut session, &cancel, at, 0.1);
        assert!(!stepped.early && !stepped.event && !stepped.terminate);
        assert!((stepped.last_successful - (at + 0.1)).abs() < 1e-12);
    }
    let &[time, temperature] = &values(&mut session, &cancel, &[TIME, TEMPERATURE])[..] else {
        panic!("two values");
    };
    assert!((time - 1.0).abs() < 1e-12, "{time}");
    // By hand: 300 K + 0.8 W × 1 s / 10 J/K.
    assert!((temperature - 300.08).abs() < 1e-9, "{temperature}");
    // The model logged into the session, not onto the terminal.
    assert!(session.log().iter().any(|line| line.contains("instantiated")));
    close(session, &cancel);
}

#[test]
fn an_fmu_returns_early_at_its_event_and_its_state_goes_back() {
    let scratch = tempfile::tempdir().expect("scratch");
    let (archive, _) = insulated_body(scratch.path());
    let cancel = Cancel::new().expect("a cancel");
    let launcher = launcher(&scratch.path().join("workers"));
    let job = open_job(BOTH, true, "insulated_body", TOKEN);
    let Some(mut session) = open("early return", &launcher, archive, job, &cancel).expect("opened")
    else {
        return;
    };
    initialize(&mut session, &cancel, &[(EVENT_TIME, 0.35)]);
    set(&mut session, &cancel, POWER, 0.8);
    for k in 0..3 {
        step(&mut session, &cancel, f64::from(k) * 0.1, 0.1);
    }
    let Ok(Reply::State { handle: at_300_ms }) = session.call(&Call::GetState, &cancel) else {
        panic!("a state at 0.3 s");
    };
    // The step to 0.4 s stops at the event, early, and says where.
    let stepped = step(&mut session, &cancel, 0.3, 0.1);
    assert!(stepped.early && !stepped.event, "{stepped:?}");
    assert!((stepped.last_successful - 0.35).abs() < 1e-12);
    let at_event = values(&mut session, &cancel, &[TEMPERATURE])[0];
    assert_eq!(values(&mut session, &cancel, &[EVENT_TIME]), [0.35]);
    // By hand: 300 + 0.8 × 0.35 / 10.
    assert!((at_event - 300.028).abs() < 1e-9, "{at_event}");
    // The loss switches off at the event; the body holds its heat to 1 s.
    set(&mut session, &cancel, POWER, 0.0);
    let mut at = 0.35;
    for end in [0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0] {
        let stepped = step(&mut session, &cancel, at, end - at);
        assert!(!stepped.early, "the event fires once");
        at = end;
    }
    assert!((values(&mut session, &cancel, &[TEMPERATURE])[0] - 300.028).abs() < 1e-9);

    // Back to 0.3 s: 300 + 0.8 × 0.3 / 10, and the event is due again.
    assert_eq!(
        session.call(&Call::SetState { handle: at_300_ms }, &cancel),
        Ok(Reply::Done)
    );
    let &[time, temperature] = &values(&mut session, &cancel, &[TIME, TEMPERATURE])[..] else {
        panic!("two values");
    };
    assert!((time - 0.3).abs() < 1e-12 && (temperature - 300.024).abs() < 1e-9);
    set(&mut session, &cancel, POWER, 0.8);
    assert!(step(&mut session, &cancel, 0.3, 0.1).early);

    // A serialized state is bytes that come back as a state of their own.
    let Ok(Reply::Bytes(bytes)) =
        session.call(&Call::SerializeState { handle: at_300_ms }, &cancel)
    else {
        panic!("serialized bytes");
    };
    let Ok(Reply::State { handle: restored }) =
        session.call(&Call::DeserializeState { bytes }, &cancel)
    else {
        panic!("a deserialized state");
    };
    assert_eq!(
        session.call(&Call::SetState { handle: restored }, &cancel),
        Ok(Reply::Done)
    );
    assert!((values(&mut session, &cancel, &[TEMPERATURE])[0] - 300.024).abs() < 1e-9);
    for handle in [at_300_ms, restored] {
        assert_eq!(
            session.call(&Call::FreeState { handle }, &cancel),
            Ok(Reply::Done)
        );
    }
    assert!(matches!(
        session.call(&Call::SetState { handle: restored }, &cancel),
        Err(CallError::Refused(_))
    ));
    close(session, &cancel);
}

#[test]
fn state_capture_is_served_only_where_it_was_agreed() {
    let scratch = tempfile::tempdir().expect("scratch");
    let (archive, _) = insulated_body(scratch.path());
    let cancel = Cancel::new().expect("a cancel");
    let launcher = launcher(&scratch.path().join("workers"));
    // The opener says the description declares neither flag: the host offers neither, though
    // the library exports both.
    let job = open_job(StateOffer::default(), false, "insulated_body", TOKEN);
    let Some(mut session) = open("no capture", &launcher, archive, job, &cancel).expect("opened")
    else {
        return;
    };
    assert_eq!(session.opened().state, StateOffer::default());
    initialize(&mut session, &cancel, &[(EVENT_TIME, 0.35)]);
    let Err(CallError::Refused(why)) = session.call(&Call::GetState, &cancel) else {
        panic!("state capture was never agreed");
    };
    assert!(why.contains("not agreed"), "{why}");
    // Without early return allowed, the step does not stop at the event.
    set(&mut session, &cancel, POWER, 0.8);
    for k in 0..4 {
        assert!(!step(&mut session, &cancel, f64::from(k) * 0.1, 0.1).early);
    }
    close(session, &cancel);
}

#[test]
fn a_crashed_fmu_worker_is_lost_and_never_a_reached_step() {
    let scratch = tempfile::tempdir().expect("scratch");
    let (archive, _) = insulated_body(scratch.path());
    let cancel = Cancel::new().expect("a cancel");
    let launcher = launcher(&scratch.path().join("workers"));
    let job = open_job(BOTH, true, "insulated_body", TOKEN);
    let Some(mut session) = open("worker loss", &launcher, archive, job, &cancel).expect("opened")
    else {
        return;
    };
    initialize(&mut session, &cancel, &[]);
    set(&mut session, &cancel, POWER, 0.8);
    step(&mut session, &cancel, 0.0, 0.1);
    set(&mut session, &cancel, CRASH, 1.0);
    let lost = session.call(&Call::DoStep { at: 0.1, step: 0.1 }, &cancel);
    let Err(CallError::Lost(why)) = lost else {
        panic!("a crashed worker is lost, got {lost:?}");
    };
    assert!(why.contains("signal"), "{why}");
    assert_eq!(session.lost(), Some(why.as_str()));
    // Every later call says the same; nothing is reached.
    assert_eq!(
        session.call(&Call::GetFloat64 { references: vec![TEMPERATURE] }, &cancel),
        Err(CallError::Lost(why.clone()))
    );
    let closed = session.close(&cancel);
    assert_eq!(closed.failure.as_deref(), Some(why.as_str()));
}

#[test]
fn an_fmu_without_a_binary_for_this_platform_or_with_a_wrong_token_is_not_opened() {
    let scratch = tempfile::tempdir().expect("scratch");
    let (archive, _) = insulated_body(scratch.path());
    let cancel = Cancel::new().expect("a cancel");
    let launcher = launcher(&scratch.path().join("workers"));
    let description = b"<fmiModelDescription/>".as_slice();
    let empty = pack(&[("modelDescription.xml", description)]);
    for (name, archive, token, expected) in [
        ("no binary", empty, TOKEN, "no binary for this platform"),
        (
            "wrong token",
            archive,
            "{another-build}",
            "refused to instantiate",
        ),
    ] {
        let job = open_job(BOTH, true, "insulated_body", token);
        match open(name, &launcher, archive, job, &cancel) {
            Ok(None) => return,
            Ok(Some(_)) => panic!("{name}: opened"),
            Err(closed) => {
                let why = closed.failure.expect("why");
                assert!(why.contains(expected), "{name}: {why}");
            }
        }
    }
}

/// The released Reference FMUs v0.0.42, unpacked where `LINCE_REFERENCE_FMUS` points.
fn reference_fmu(name: &str) -> PathBuf {
    let root = std::env::var_os("LINCE_REFERENCE_FMUS")
        .expect("LINCE_REFERENCE_FMUS names the unpacked Reference FMUs v0.0.42");
    PathBuf::from(root).join("3.0").join(format!("{name}.fmu"))
}

/// One attribute of the first element of `tag` whose `name` is `variable` (or of the root
/// element when `variable` is empty), read from the description as plain text.
fn attribute(description: &str, tag: &str, variable: &str, attribute: &str) -> String {
    let element = description
        .split('<')
        .find(|element| {
            element.starts_with(tag)
                && (variable.is_empty() || element.contains(&format!("name=\"{variable}\"")))
        })
        .unwrap_or_else(|| panic!("no <{tag}> for {variable:?}"));
    let key = format!("{attribute}=\"");
    let start = element.find(&key).expect("the attribute") + key.len();
    element[start..].split('"').next().unwrap().to_string()
}

#[test]
#[ignore = "needs the Reference FMUs v0.0.42 (the fmi-reference job fetches them)"]
fn dahlquist_reference_reproduces_its_euler_sequence_and_misses_the_analytical_answer() {
    let path = reference_fmu("Dahlquist");
    let archive = std::fs::read(&path).expect("Dahlquist.fmu");
    let description = {
        let mut zip = zip::ZipArchive::new(Cursor::new(archive.as_slice())).expect("an archive");
        let mut text = String::new();
        std::io::Read::read_to_string(
            &mut zip.by_name("modelDescription.xml").expect("a description"),
            &mut text,
        )
        .expect("UTF-8");
        text
    };
    assert_eq!(attribute(&description,"fmiModelDescription","","fmiVersion"),"3.0");
    assert_eq!(attribute(&description,"CoSimulation","","canGetAndSetFMUState"),"true");
    assert_eq!(attribute(&description,"CoSimulation","","fixedInternalStepSize").parse::<f64>().unwrap(),0.1);
    let token = attribute(&description, "fmiModelDescription", "", "instantiationToken");
    let identifier = attribute(&description, "CoSimulation", "", "modelIdentifier");
    let x: u32 = attribute(&description, "Float64", "x", "valueReference")
        .parse()
        .expect("x's value reference");
    let scratch = tempfile::tempdir().expect("scratch");
    let cancel = Cancel::new().expect("a cancel");
    let launcher = launcher(&scratch.path().join("workers"));
    let job = open_job(BOTH, false, &identifier, &token);
    let mut session = open("Dahlquist", &launcher, archive, job, &cancel)
        .expect("opened")
        .expect("the reference job runs where foreign code can be confined");
    initialize(&mut session, &cancel, &[]);
    assert_eq!(values(&mut session, &cancel, &[x]), [1.0]);
    // Ten steps of 0.1 s, saving the state at 0.5 s.
    let mut saved = None;
    let mut sequence = vec![1.0_f64];
    for k in 0..10 {
        if k == 5 {
            let Ok(Reply::State { handle }) = session.call(&Call::GetState, &cancel) else {
                panic!("a state at 0.5 s");
            };
            saved = Some(handle);
        }
        let stepped = step(&mut session, &cancel, f64::from(k) * 0.1, 0.1);
        assert!(!stepped.early && !stepped.terminate && !stepped.event);
        assert!((stepped.last_successful - f64::from(k+1)*0.1).abs() < 1e-12);
        sequence.push(values(&mut session, &cancel, &[x])[0]);
    }
    let finished = sequence[10];
    // Restore 0.5 s and replay the last five steps.
    let handle = saved.expect("saved");
    assert_eq!(
        session.call(&Call::SetState { handle }, &cancel),
        Ok(Reply::Done)
    );
    let mut repeated = vec![values(&mut session,&cancel,&[x])[0]];
    for k in 5..10 {
        let point=step(&mut session, &cancel, f64::from(k) * 0.1, 0.1);
        assert!(!point.early && !point.event && !point.terminate);
        assert!((point.last_successful-f64::from(k+1)*0.1).abs()<1e-12);
        repeated.push(values(&mut session,&cancel,&[x])[0]);
    }
    assert_eq!(session.call(&Call::FreeState{handle}, &cancel), Ok(Reply::Done));
    close(session, &cancel);

    // Two independent claims, each against an answer obtained without this code.
    let analytical = (-1.0f64).exp();
    assert!(sequence.iter().chain(&repeated).all(|x|x.is_finite()));
    let exchange = sequence.iter().enumerate().map(|(k,x)|(x-0.9f64.powi(k as i32)).abs()).fold(0.,f64::max);
    let replay = sequence[5..].iter().zip(&repeated).map(|(a,b)|(a-b).abs()).fold(0.,f64::max);
    let numerical = (finished - analytical).abs();
    eprintln!(
        "Reference FMUs v0.0.42 · Dahlquist x(1 s) = {finished:.10}\nExchange · {} · max |x[k] − 0.9^k| = {exchange:.3e} · limit 1e-8\nReplay from 0.5 s · {} · max |x' − x| = {replay:.3e}\nNumerical accuracy · {} · |x − exp(−1)| = {numerical:.6} · limit 0.001",
        if exchange<=1e-8 {"passed"}else{"failed"},
        if replay<=1e-8 {"passed"}else{"failed"},
        if numerical<=0.001 {"passed"}else{"failed"}
    );
    assert!(exchange <= 1e-8, "the exchange check: {exchange}");
    assert!(replay <= 1e-8, "the replay from 0.5 s: {replay}");
    assert!(
        numerical > 1e-3,
        "the same answer misses the analytical solution: {numerical}"
    );
}

#[test]
fn the_source_body_tracks_held_power_at_three_communication_intervals() {
    let scratch=tempfile::tempdir().unwrap();
    let (archive,digest)=insulated_body(scratch.path());
    let launcher=launcher(&scratch.path().join("workers"));
    for (interval,off) in [None,Some(350u32)].into_iter().flat_map(|off|[100u32,50,25].map(|rate|(rate,off))) {
        let cancel=Cancel::new().unwrap();
        let job=open_job(BOTH,false,"insulated_body",TOKEN);
        let Some(mut worker)=open("thermal intervals",&launcher,archive.clone(),job,&cancel).unwrap() else{return};
        assert_eq!(worker.opened().library_blake3,digest);
        initialize(&mut worker,&cancel,&[(POWER,0.8),(3,10.)]);
        assert_eq!(values(&mut worker,&cancel,&[TIME,POWER,TEMPERATURE]),[0.,0.8,300.]);
        let mut points=(0..=1000u32).step_by(interval as usize).collect::<std::collections::BTreeSet<_>>();
        points.extend(off);
        let mut start=0;
        for end in points.into_iter().skip(1) {
            if Some(start)==off {set(&mut worker,&cancel,POWER,0.)}
            let advance=step(&mut worker,&cancel,f64::from(start)*1e-3,f64::from(end-start)*1e-3);
            assert!(!advance.early && !advance.terminate && !advance.event);
            assert!((advance.last_successful-f64::from(end)*1e-3).abs()<=1e-12);
            let t=values(&mut worker,&cancel,&[TEMPERATURE])[0];
            let active=end.min(off.unwrap_or(1000));
            assert!((t-(300.+f64::from(active)*0.00008)).abs()<=0.001);
            start=end;
        }
        close(worker,&cancel);
    }
}

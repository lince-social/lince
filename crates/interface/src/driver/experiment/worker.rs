//! The isolated ngspice worker behind the Castle's reference run (Ailuros 13, "Add an isolated
//! ngspice worker for reference runs. Keep the passive subcircuit importer in
//! `crates/mixed-signal/src/dialect.rs` bounded. Generate control commands locally. Never execute
//! imported control sections automatically. Record the solver version and report an unavailable
//! worker as an unverified comparison.").
//!
//! This is the app side of `lince-worker`'s reviewed `ngspice.batch` adapter. The adapter itself
//! (fixed `argv`, no `spinit`, a captured `print` block, confinement, limits, termination of
//! descendants) is `lince_worker::tool`'s; nothing here widens it.
//!
//! | Step | Where | What it guarantees |
//! | --- | --- | --- |
//! | The deck | `selected::Setup::reference_deck` | Generated here from the checked circuit by `ngspice::deck`: the only control commands are the ones Lince wrote. No imported deck is ever run |
//! | The installation | [`installation`] | The Tools view's selection, verified against its reference digest and self-tested, with a stated version among the adapter's reviewed ones. Its path comes from the file grant the builder made ([`ProgramGrants`]), never from `PATH` and never from text a component wrote. The confining shim must be answered by this program ([`ConfiningShim`]) |
//! | The dispatch | [`dispatch`] | The deck travels in the job's settings and must hash to the digest the job froze: the worker runs the bytes the project staged and nothing else. One waiting thread per run; the Content thread never blocks |
//! | The reply | [`arrive`] | Posted back to the Content thread and handed to the landing the caller registered ([`on_reply`]): there it is delivered into the session, which rechecks access before anything is adopted |
//!
//! **An unavailable worker is an unverified comparison.** Every way this can fail to run —
//! nothing selected, an unreviewed version, no grant behind the selection, a kernel that will not
//! confine it — is [`Outcome::Unavailable`] with its reason, which the experiment view reads as
//! *unverified*, never as a disagreement.
//!
//! **The solver version is recorded.** A completed reply carries [`Tool`] with the version the
//! run was admitted under; the experiment view keeps it with the comparison it landed.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use lince_ailuros_project::Error;
use lince_ailuros_project::jobs::{JobKind, JobSpec, Outcome, Reply, Running, Tool, check_inputs};
use lince_ailuros_project::session::sha256_hex;
use lince_content::jobs::Poster;
use lince_content::world::World;
use lince_worker::tool::profile::Profile;
use lince_worker::tool::{self, ngspice};
use lince_worker::{Budget, Cancel, ContentDir, Input, Outcome2, Refused, SealedBlob};

/// The reviewed capability every reference run uses.
pub const CAPABILITY: &str = ngspice::BATCH.id;

/// What the reference runs here may hold together: one `ngspice.batch` at a time.
static BUDGET: LazyLock<Budget> =
    LazyLock::new(|| Budget::new(ngspice::BATCH.limits.memory, ngspice::BATCH.limits.cores));

/// The runs still going, by id, so a cancel reaches the right one.
static RUNS: Mutex<BTreeMap<u64, Arc<Cancel>>> = Mutex::new(BTreeMap::new());

/// Ids of this process's reference runs.
static NEXT: AtomicU64 = AtomicU64::new(1);

/// A local ngspice the reference run may use: the program the builder's grant names and the
/// version they stated. Local to this installation; never saved with a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Installation {
    program: PathBuf,
    expected: Option<String>,
    version: String,
    /// The program that answers `lince_worker::TOOL_COMMAND` and confines the tool.
    shim: PathBuf,
}

/// The program that answers the confining shim's command, `lince_worker::TOOL_COMMAND`
/// (`bounded-tool`): both entries route it to `lince_worker::child::exec_tool` first thing
/// (`lince_interface::development`, `lince`'s `main`). Installed with the Content World; where it
/// is absent no external tool is started, because starting a program again with a command it does
/// not answer would open a second Lince, not a confined ngspice.
pub(crate) struct ConfiningShim(pub(crate) PathBuf);

/// Install the confining shim: `program` answers `bounded-tool` (`std::env::current_exe()` when
/// this very program routes it).
pub(crate) fn install_confining_shim(w: &mut World, program: PathBuf) {
    w.set_ext(Rc::new(ConfiningShim(program)));
}

/// The glue's answer to "which program does this file grant name?". The engine keeps the grants;
/// a component never sees a path, so the Castle asks through this World extension, which the
/// Content thread's setup installs over the engine's grants ([`install_program_grants`]).
pub(crate) struct ProgramGrants(Box<dyn Fn(&str) -> Result<PathBuf, String>>);

/// Install the resolver over the engine's file grants. The selection must be a grant of **one
/// file**: a folder grant names no program.
pub(crate) fn install_program_grants(w: &mut World, grants: crate::carry::GrantsSlot) {
    w.set_ext(Rc::new(ProgramGrants(Box::new(
        move |source: &str| -> Result<PathBuf, String> {
            let grants = grants.get().ok_or("the file grants are not open yet")?;
            program_path(grants, source)
        },
    ))));
}

/// The program a file grant names: a grant of one file, canonical when it was made.
pub(crate) fn program_path(
    grants: &engine::file_grants::FileGrants,
    source: &str,
) -> Result<PathBuf, String> {
    use engine::file_grants::{GrantToken, Scope};
    let token = source
        .strip_prefix("file:")
        .filter(|rest| !rest.contains('/'))
        .and_then(GrantToken::parse)
        .ok_or("the selection is not a grant of one file; pick the program itself")?;
    let grant = grants
        .grant(token)
        .ok_or("the grant behind the selection was withdrawn")?;
    if grant.scope != Scope::File {
        return Err("the selection grants a folder; pick the program itself".to_owned());
    }
    Ok(grant.path)
}

/// The program a Tools selection's grant names, through the resolver the Content thread installs.
pub(crate) fn program_of(w: &World, source: &str) -> Result<PathBuf, String> {
    let grants = w.ext::<ProgramGrants>().ok_or(
        "this program does not turn a file grant into a program path here, so no external \
         program can be named",
    )?;
    (grants.0)(source)
}

/// Whether the Tools view's ngspice selection can run here, and why not.
///
/// `source` is the selection, `version` the version the builder stated. Both are required, the
/// version must be one `ngspice.batch` was reviewed against, and the selection must resolve to a
/// program named `ngspice`.
pub(crate) fn installation(
    w: &World,
    source: Option<&str>,
    version: Option<&str>,
    digest: Option<&str>,
) -> Result<Installation, String> {
    let source = source.ok_or("no local ngspice installation has been selected here")?;
    let version = version
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or("state the selected ngspice's version; the worker refuses an unstated one")?;
    if !ngspice::BATCH.reviewed.contains(&version) {
        return Err(format!(
            "ngspice {version} was not reviewed; the reviewed versions are {}",
            ngspice::BATCH.reviewed.join(", ")
        ));
    }
    let program = program_of(w, source)?;
    if program.file_name().and_then(|n| n.to_str()) != Some(ngspice::BATCH.program) {
        return Err(format!(
            "the selection is {}, not a program named {}",
            program.display(),
            ngspice::BATCH.program
        ));
    }
    let shim = w.ext::<ConfiningShim>().ok_or(
        "this build does not yet answer the confining shim's `bounded-tool`, so no external tool \
         can be started confined",
    )?;
    Ok(Installation {
        expected: Some(digest.ok_or("Verify the ngspice installation in Tools.")?.into()),
        program,
        version: version.to_owned(),
        shim: shim.0.clone(),
    })
}

/// Dispatch one reference run to the confined worker and return at once.
///
/// The deck is `spec.settings["deck_text"]`; it must hash to the digest the job froze for
/// `spec.settings["deck"]`, so the worker runs exactly the staged bytes. The run waits on a thread
/// of its own, and its reply is posted to the Content thread ([`arrive`]).
pub(crate) fn dispatch(
    poster: &Poster,
    installation: &Installation,
    spec: &JobSpec,
) -> Result<Running, Error> {
    let unavailable = |reason: String| Error::Unavailable {
        capability: spec.kind.id(),
        reason,
    };
    check_inputs(spec)?;
    let text = frozen_deck(spec).map_err(unavailable)?;
    let cancel = Arc::new(
        Cancel::new().map_err(|e| unavailable(format!("no cancel channel could be made: {e}")))?,
    );
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let running = Running {
        id,
        kind: JobKind::Ngspice,
        read_digest: spec.read_digest(),
    };
    RUNS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(id, cancel.clone());
    let (deck, installation, poster, answered) = (
        text.as_bytes().to_vec(),
        installation.clone(),
        poster.clone(),
        running.clone(),
    );
    let started = std::thread::Builder::new()
        .name("ngspice-reference".into())
        .spawn(move || {
            let outcome = execute(&installation, &deck, &cancel);
            RUNS.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&answered.id);
            let reply = Reply {
                running: answered,
                outcome,
            };
            poster.post(move |w: &mut World| arrive(w, reply));
        });
    if let Err(e) = started {
        RUNS.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        return Err(unavailable(format!("the run could not wait for its worker: {e}")));
    }
    Ok(running)
}

/// The deck a job carries, when it is the one the job froze and one Lince generated.
fn frozen_deck(spec: &JobSpec) -> Result<&str, String> {
    if spec.kind != JobKind::Ngspice {
        return Err(format!("{} is not an ngspice run", spec.kind.id()));
    }
    let path = spec.settings["deck"]
        .as_str()
        .ok_or("the job names no deck")?;
    let text = spec.settings["deck_text"]
        .as_str()
        .ok_or("the job carries no deck")?;
    let frozen = spec
        .read
        .get(path)
        .ok_or_else(|| format!("{path} is not in the job's frozen read set"))?;
    if &sha256_hex(text.as_bytes()) != frozen {
        return Err(format!(
            "the deck carried is not the {path} the job froze; nothing was run"
        ));
    }
    generated_only(text).map_err(|why| {
        format!("only a deck Lince generated is run, and {path} is not one: {why}")
    })?;
    Ok(text)
}

/// Whether `text` is the shape [`ngspice::deck`] writes for a reference run, so that no imported
/// control section can run: the fixed title, element cards whose only directives are the ones a
/// circuit study writes ([`study_directive`]), then one control block of
/// the commands this build generates (`op`, `tran` with or without `uic`, `ac` at one frequency,
/// `noise` at a `v(node)`, `meas tran … find … at=`, `let` of one vector, `option` of the three
/// tolerances, `print` of bounded vector names, `quit`) and `.end`.
pub(super) fn generated_only(text: &str) -> Result<(), String> {
    let body = text
        .strip_prefix("Lince generated deck\n")
        .ok_or("it does not carry the generated title")?;
    let mut lines = body.lines();
    for line in lines.by_ref() {
        let lowered = line.trim().to_ascii_lowercase();
        if lowered == ".control" {
            break;
        }
        if lowered.starts_with('.') && !study_directive(&lowered) {
            return Err(format!("its cards carry the directive `{}`", line.trim()));
        }
    }
    let mut closed = false;
    for line in lines.by_ref() {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            [".endc"] => {
                closed = true;
                break;
            }
            ["op"] | ["quit"] => {}
            ["tran", step, stop] | ["tran", step, stop, "uic"]
                if numbers(&[*step, *stop]) => {}
            ["print", vectors @ ..]
                if !vectors.is_empty() && vectors.iter().all(|v| ngspice::vector_name(v)) => {}
            ["ac", "lin", "1", from, to] if numbers(&[*from, *to]) => {}
            ["noise", output, source, "dec" | "lin", points, from, to]
                if output.starts_with("v(")
                    && ngspice::vector_name(output)
                    && plain(source)
                    && points.parse::<u32>().is_ok()
                    && numbers(&[*from, *to]) => {}
            ["meas", "tran", name, "find", vector, at]
                if plain(name)
                    && ngspice::vector_name(vector)
                    && at.strip_prefix("at=").is_some_and(|t| numbers(&[t])) => {}
            ["let", name, "=", vector] if plain(name) && ngspice::vector_name(vector) => {}
            ["option", settings @ ..]
                if !settings.is_empty()
                    && settings.iter().all(|s| {
                        s.split_once('=').is_some_and(|(key, value)| {
                            matches!(key, "reltol" | "vntol" | "abstol") && numbers(&[value])
                        })
                    }) => {}
            _ => return Err(format!("its control block carries `{}`", line.trim())),
        }
    }
    if !closed {
        return Err("its control block is not closed".to_owned());
    }
    match (lines.next().map(str::trim), lines.next()) {
        (Some(".end"), None) => Ok(()),
        _ => Err("something follows its control block".to_owned()),
    }
}

/// Whether every word is one finite number.
fn numbers(words: &[&str]) -> bool {
    words
        .iter()
        .all(|w| w.parse::<f64>().is_ok_and(f64::is_finite))
}

/// Whether a word is a plain name: letters and digits, starting with a letter, at most 32.
fn plain(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= 32
        && word.starts_with(|c: char| c.is_ascii_alphabetic())
        && word.chars().all(|c| c.is_ascii_alphanumeric())
}

/// The directives a circuit study's deck carries (`super::study::reference_deck`), and nothing
/// else: `.temp` with one number, and `.model` of a diode or a bipolar transistor whose every
/// parameter is a bounded name and one number. None of them reads, writes or runs anything.
fn study_directive(lowered: &str) -> bool {
    let words: Vec<&str> = lowered.split_whitespace().collect();
    match words.as_slice() {
        [".temp", celsius] => celsius.parse::<f64>().is_ok_and(f64::is_finite),
        [".model", name, rest @ ..] => {
            let named = !name.is_empty()
                && name.len() <= 32
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let card = rest.join(" ");
            let Some((kind, parameters)) = card.split_once('(') else {
                return false;
            };
            let Some(parameters) = parameters.strip_suffix(')') else {
                return false;
            };
            named
                && matches!(kind.trim(), "d" | "npn" | "pnp")
                && parameters.split_whitespace().all(|pair| {
                    pair.split_once('=').is_some_and(|(key, value)| {
                        !key.is_empty()
                            && key.len() <= 8
                            && key.chars().all(|c| c.is_ascii_alphabetic())
                            && value.parse::<f64>().is_ok_and(f64::is_finite)
                    })
                })
        }
        _ => false,
    }
}

/// Ask a run to stop. Its lease is returned by the worker on every path; a run already finished
/// is simply not found.
pub(crate) fn cancel(id: u64) {
    if let Some(cancel) = RUNS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
    {
        cancel.cancel();
    }
}

/// One reference run, start to finish, on this thread: the deck `spec` froze, through the same
/// confined `ngspice.batch` the Castle dispatches, with `program` at `version` confined by `shim`.
/// For the tests that need a real ngspice; the app always runs it on a waiting thread
/// ([`dispatch`]).
#[cfg(test)]
pub(crate) fn run_now(spec: &JobSpec, program: PathBuf, version: &str, shim: PathBuf) -> Outcome {
    let installation = Installation {
        program,
        expected: None,
        version: version.to_owned(),
        shim,
    };
    let deck = match frozen_deck(spec) {
        Ok(deck) => deck,
        Err(why) => return Outcome::Unavailable(why),
    };
    match Cancel::new() {
        Ok(cancel) => execute(&installation, deck.as_bytes(), &cancel),
        Err(e) => Outcome::Unavailable(format!("no cancel channel could be made: {e}")),
    }
}

/// Check the current executable against the file verified in Tools. Stream the
/// digest on the waiting thread, retaining no private path in project evidence.
pub(crate) fn verify_program(program: &std::path::Path, expected: &str) -> Result<String, String> {
    use std::io::Read;
    use sha2::{Digest, Sha256};

    const LIMIT: u64 = 256 * 1024 * 1024;
    let file = std::fs::File::open(program).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > LIMIT {
        return Err("Select a nonempty program file of at most 256 MiB.".into());
    }
    let mut input = file.take(LIMIT + 1);
    let (mut selected, mut evidence) = (blake3::Hasher::new(), Sha256::new());
    let mut block = [0u8; 32768];
    let mut size = 0;
    loop {
        let n = input.read(&mut block).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        size += n as u64;
        selected.update(&block[..n]);
        evidence.update(&block[..n]);
    }
    if size != meta.len() || selected.finalize().to_hex().as_str() != expected {
        return Err("The selected program changed. Verify the installation in Tools again.".into());
    }
    Ok(super::super::verification::finish_sha256(evidence))
}

/// One run through `lince-worker`, start to finish, on the waiting thread.
fn execute(installation: &Installation, deck: &[u8], cancel: &Cancel) -> Outcome {
    let Some(adapter) = tool::adapter(CAPABILITY) else {
        return Outcome::Unavailable(format!("{CAPABILITY} is not registered in this build"));
    };
    let scratch = match tempfile::tempdir() {
        Ok(scratch) => scratch,
        Err(e) => return Outcome::Unavailable(format!("no scratch folder could be made: {e}")),
    };
    let mut profile = Profile::empty();
    if let Err(refused) = profile.select(CAPABILITY, installation.program.clone()) {
        return Outcome::Unavailable(refused.words());
    }
    let Some(provider) = profile
        .retest(CAPABILITY, Some(installation.version.clone()))
        .cloned()
    else {
        return Outcome::Unavailable("the selection was not recorded".to_owned());
    };
    let input = match SealedBlob::from_bytes("deck", deck) {
        Ok(blob) => Input::Sealed(blob),
        Err(e) => return Outcome::Unavailable(format!("the deck could not be sealed: {e}")),
    };
    let invocation = match tool::prepare(
        adapter,
        BTreeMap::from([("deck", input)]),
        BTreeMap::new(),
        scratch.path(),
    ) {
        Ok(invocation) => invocation
            .provided_by(&provider)
            .confined_by(installation.shim.clone()),
        Err(refused) => return Outcome::Unavailable(refused.words()),
    };
    let mut store = match ContentDir::new(scratch.path().join("store")) {
        Ok(store) => store,
        Err(e) => return Outcome::Unavailable(format!("no store could be made: {e}")),
    };
    let identity = match installation.expected.as_deref() {
        Some(expected) => match verify_program(&installation.program, expected) {
            Ok(pin) => Some(format!("sha256:{pin}")),
            Err(why) => return Outcome::Unavailable(why),
        },
        None => None,
    };
    let ran = tool::run(invocation, &BUDGET, cancel, &mut store);
    let mut reply = reply_of(ran, installation);
    if let Outcome::Completed {tool: Some(tool), ..} = &mut reply {
        tool.provider = identity;
    }
    reply
}

/// What the worker's outcome means to the project session.
fn reply_of(ran: Outcome2, installation: &Installation) -> Outcome {
    match ran {
        Outcome2::Completed {
            outputs,
            diagnostics,
            version,
            ..
        } => {
            let mut read = BTreeMap::new();
            for adopted in &outputs {
                match std::fs::read(&adopted.kept) {
                    Ok(bytes) => {
                        read.insert(adopted.name.clone(), bytes);
                    }
                    Err(e) => {
                        return Outcome::Failed(format!(
                            "the adopted {} could not be read back: {e}",
                            adopted.name
                        ));
                    }
                }
            }
            Outcome::Completed {
                outputs: read,
                diagnostics,
                tool: Some(Tool {
                    id: ngspice::BATCH.program,
                    version: version.or_else(|| Some(installation.version.clone())),
                    provider: None,
                    self_tested: true,
                }),
            }
        }
        Outcome2::Unavailable(why) => Outcome::Unavailable(why),
        Outcome2::Refused(
            refused @ (Refused::OversizedOutput { .. } | Refused::MalformedOutput { .. }),
        ) => Outcome::Failed(refused.words()),
        Outcome2::Refused(refused) => Outcome::Unavailable(refused.words()),
        Outcome2::Stopped(limit) => Outcome::Failed(format!("stopped at its {}", limit.words())),
        Outcome2::Cancelled => Outcome::Cancelled,
        Outcome2::Failed(why) => Outcome::Failed(why),
    }
}

type Landing = Box<dyn FnOnce(&mut World, Reply)>;

/// The landings waiting for their replies, and the replies nobody waited for.
#[derive(Default)]
struct Waiting {
    landings: RefCell<BTreeMap<u64, Landing>>,
    unclaimed: RefCell<BTreeMap<u64, Reply>>,
}

fn waiting(w: &mut World) -> Rc<Waiting> {
    if let Some(waiting) = w.ext::<Waiting>() {
        return waiting;
    }
    let waiting = Rc::new(Waiting::default());
    w.set_ext(waiting.clone());
    waiting
}

/// Run `landing` on the Content thread when run `id` replies. Registered by whoever dispatched it,
/// in the same turn, so it is always in place before the reply is processed. A reply that came
/// first is handed over at once.
pub(crate) fn on_reply(w: &mut World, id: u64, landing: impl FnOnce(&mut World, Reply) + 'static) {
    let waiting = waiting(w);
    let early = waiting.unclaimed.borrow_mut().remove(&id);
    match early {
        Some(reply) => landing(w, reply),
        None => {
            waiting
                .landings
                .borrow_mut()
                .insert(id, Box::new(landing));
        }
    }
}

/// A reply, on the Content thread: to its landing, or kept until one is registered.
fn arrive(w: &mut World, reply: Reply) {
    let waiting = waiting(w);
    let landing = waiting.landings.borrow_mut().remove(&reply.running.id);
    match landing {
        Some(landing) => landing(w, reply),
        None => {
            waiting
                .unclaimed
                .borrow_mut()
                .insert(reply.running.id, reply);
        }
    }
}

#[cfg(test)]
mod revocation;

#[cfg(test)]
mod tests {
    use super::*;
    use lince_worker::limits::Interfaces;
    use lince_worker::{Enforcement, Hold, Limit, Staging};

    fn installed() -> Installation {
        Installation {
            program: PathBuf::from("/nonexistent/ngspice"),
            expected: None,
            version: "44.2".to_owned(),
            shim: PathBuf::from("/nonexistent/lince"),
        }
    }

    /// Every way the worker can decline is unavailable or failed, never a completed comparison;
    /// a completed run records the version it ran under.
    #[test]
    fn worker_outcomes_map_to_unverified_or_recorded_results() {
        let i = installed();
        assert!(matches!(
            reply_of(Outcome2::Unavailable("no cgroup".into()), &i),
            Outcome::Unavailable(_)
        ));
        assert!(matches!(
            reply_of(
                Outcome2::Refused(Refused::UnreviewedVersion("43".into())),
                &i
            ),
            Outcome::Unavailable(_)
        ));
        assert!(matches!(
            reply_of(
                Outcome2::Refused(Refused::MalformedOutput {
                    name: "print.txt".into(),
                    reason: "no value".into()
                }),
                &i
            ),
            Outcome::Failed(_)
        ));
        assert!(matches!(
            reply_of(Outcome2::Stopped(Limit::Memory), &i),
            Outcome::Failed(_)
        ));
        assert_eq!(reply_of(Outcome2::Cancelled, &i), Outcome::Cancelled);
        let done = reply_of(
            Outcome2::Completed {
                outputs: Vec::new(),
                diagnostics: vec!["v(n2_j1_2) = 2.5e0".into()],
                version: Some("44.2".into()),
                enforcement: Enforcement {
                    memory: Hold::Kernel("held".into()),
                    cpu: Hold::Kernel("held".into()),
                    processes: Hold::Kernel("held".into()),
                    files: Hold::Kernel("held".into()),
                    system_calls: Hold::Kernel("held".into()),
                    network: Hold::Kernel("held".into()),
                    staging: Staging::NoExecute,
                    interfaces: Interfaces::None,
                },
                ending: None,
            },
            &i,
        );
        let Outcome::Completed { tool, .. } = done else {
            panic!("a completion: {done:?}");
        };
        let tool = tool.expect("the tool is recorded");
        assert_eq!(tool.id, "ngspice");
        assert_eq!(tool.version.as_deref(), Some("44.2"));
    }

    /// A deck that is not the frozen one, or not one Lince generated, is never dispatched.
    #[test]
    fn only_the_frozen_generated_deck_is_dispatched() {
        let deck = ngspice::deck(
            "R1 n1 0 1000",
            &[ngspice::Command::Op, ngspice::Command::Quit],
        );
        let spec_for = |text: &str, frozen: &str| {
            JobSpec::new(
                JobKind::Ngspice,
                BTreeMap::from([("experiments/x.reference.cir".to_owned(), frozen.to_owned())]),
                serde_json::json!({
                    "experiment": "x.reference",
                    "deck": "experiments/x.reference.cir",
                    "deck_text": text,
                }),
            )
        };
        let frozen = spec_for(&deck, &sha256_hex(deck.as_bytes()));
        assert_eq!(frozen_deck(&frozen), Ok(deck.as_str()), "the staged deck passes");
        let tampered = spec_for(&deck.replace("1000", "2000"), &sha256_hex(deck.as_bytes()));
        assert!(frozen_deck(&tampered).is_err(), "a changed deck is not the frozen one");
        let imported = "* imported\nR1 n1 0 1k\n.control\nshell rm -rf ~\n.endc\n.end\n";
        let foreign = spec_for(imported, &sha256_hex(imported.as_bytes()));
        assert!(frozen_deck(&foreign).is_err(), "an imported control section never runs");
        // The generated title alone proves nothing: the control block itself is read.
        let forged = "Lince generated deck\nR1 n1 0 1k\n.control\nop\nshell rm -rf ~\n.endc\n.end\n";
        let forged = spec_for(forged, &sha256_hex(forged.as_bytes()));
        assert!(frozen_deck(&forged).is_err(), "a command this build never writes is refused");
        let included = "Lince generated deck\n.include /etc/passwd\n.control\nop\n.endc\n.end\n";
        let included = spec_for(included, &sha256_hex(included.as_bytes()));
        assert!(frozen_deck(&included).is_err(), "a directive among the cards is refused");
    }

    /// A circuit study's temperature and device models pass; any other directive, or a model
    /// card carrying anything but numbers, does not.
    #[test]
    fn a_study_deck_carries_its_temperature_and_models_and_nothing_else() {
        let study = ngspice::deck(
            ".temp 27\nQ1 n1 n2 0 LQ1\n.model LQ1 NPN(IS=1e-14 BF=100 BR=1 TNOM=27)\n\
             D2 0 n3 LD2\n.model LD2 D(IS=1e-12 N=1 BV=3.3 IBV=1e-15 TNOM=27)",
            &[ngspice::Command::Op, ngspice::Command::Quit],
        );
        assert_eq!(generated_only(&study), Ok(()), "{study}");
        for card in [
            ".model LQ1 NPN(IS=1e-14 BF={bf})",
            ".model LQ1 SW(RON=1)",
            ".model ../x D(IS=1)",
            ".model LQ1 NPN IS=1e-14",
            ".temp hot",
            ".param bf=100",
            ".func f(x)=x",
        ] {
            let deck =
                format!("Lince generated deck\nR1 n1 0 1k\n{card}\n.control\nop\n.endc\n.end\n");
            assert!(generated_only(&deck).is_err(), "{card} is refused");
        }
    }
}

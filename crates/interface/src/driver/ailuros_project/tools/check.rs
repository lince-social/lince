//! **Check with KiCad** (Authoring, "Support independent checks with KiCad CLI … Run only
//! explicitly requested jobs against immutable staged inputs. Constrain time, resources, file
//! access and outputs. If the required isolation is unavailable, report that job unavailable."):
//! the session's sheet exported by the builder's own `kicad-cli`, confined, and its netlist
//! compared with the sheet graph by terminal identity.
//!
//! - **Only when asked.** A job is built and dispatched by the `Check with KiCad` button and by
//!   nothing else: opening, reopening or joining a project runs no tool.
//! - **Immutable staged inputs.** The job freezes the digests of the one sheet and the project
//!   file it reads ([`for_kind`]) and carries their bytes; the worker runs only bytes that hash to
//!   what was frozen ([`frozen`]). The verdict is reached against those same bytes, never against
//!   the sheet as it stands when the reply arrives, and the session lands the reply against its
//!   own read set: a reply to a sheet that changed since is offered for inspection and never
//!   replaces a newer result.
//! - **Constrained.** The run is `lince-worker`'s reviewed `kicad.sch.netlist` adapter, under its
//!   own `CAD_KERNEL` time and memory limits, with its fixed arguments, the two sealed inputs as
//!   its only files and one declared, size-bounded output, confined by the shim.
//! - **Unavailable, not failed.** No verified, self-tested `kicad-cli`, a version the adapter was
//!   not reviewed against, a program of another name or no confining shim each make the job
//!   unavailable with that reason ([`installation`]), and nothing is started.
//!
//! The reviewed adapter takes one sheet and its project file, so a hierarchical project is
//! refused before dispatch with that reason rather than checked partly. Power symbols (`#PWR`,
//! `#FLG`) are no components to KiCad's netlist, so they are left out of the sheet side of the
//! comparison too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use lince_worker::Cancel;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use lince_ailuros_project::Error;
use lince_ailuros_project::jobs::{JobKind, JobSpec, Outcome, Reply, Running, Tool, check_inputs};
use lince_ailuros_project::session::{Session, sha256_hex};
use lince_content::jobs::Poster;
use lince_content::world::World;
use lince_ecad::kicad::circuit::{ProjectSheet, compare};
use lince_worker::tool::kicad;

use super::known;
use crate::driver::experiment::worker as experiment_worker;

/// Where the KiCad project of a package lives.
const ELECTRONICS: &str = "electronics/";
/// The name the session adopts this kind's output under ([`JobKind::outputs`]).
pub(crate) const ADOPTED: &str = "netlist.net";
/// Run ids of this check: far from the reference ngspice run's, so one runner never hands the
/// session two runs with the same id.
static NEXT: AtomicU64 = AtomicU64::new(1 << 48);

/// Whether a driven case holds every check at its start (`emit "ailuros-hold-run"`), an injected
/// delay outside the edit path: a held check is still pending when the case looks at it.
static HELD: Mutex<bool> = Mutex::new(false);
/// Wakes held checks when the hold is released or one of them is stopped.
static WAKE: Condvar = Condvar::new();
/// Every queued or running check shares its stop channel with the launcher.
static ACTIVE: Mutex<BTreeMap<u64, Arc<Cancel>>> = Mutex::new(BTreeMap::new());
/// The spec each check in flight was dispatched with, so a resumed run is compared with exactly
/// the bytes it froze ([`spec_of`]).
static SPECS: Mutex<BTreeMap<u64, JobSpec>> = Mutex::new(BTreeMap::new());
/// How long a held check waits before it goes on regardless.
const HOLD_LIMIT: Duration = Duration::from_secs(60);

/// Holds every check dispatched from now at its start, or lets the held ones go.
pub(crate) fn hold(on: bool) {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    *held = on;
    WAKE.notify_all();
}

/// Stop the launcher too when the check already started.
pub(crate) fn cancel(id: u64) {
    let _held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(cancel) = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner).get(&id) {
        cancel.cancel();
    }
    WAKE.notify_all();
}

/// The spec check `id` was dispatched with, while it is in flight.
pub(crate) fn spec_of(id: u64) -> Option<JobSpec> {
    SPECS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .cloned()
}

/// Forgets the spec of check `id` once its answer is taken.
pub(crate) fn landed(id: u64) {
    ACTIVE.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
    SPECS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

/// Waits while checks are held; whether check `id` was stopped meanwhile.
fn stopped_while_held(cancel: &Cancel) -> bool {
    let held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = WAKE
        .wait_timeout_while(held, HOLD_LIMIT, |held| *held && !cancel.is_cancelled())
        .unwrap_or_else(PoisonError::into_inner);
    cancel.is_cancelled()
}

/// A `kicad-cli` that may run here: the program its grant names, the version stated for it, the
/// selection it came from and the shim that confines it.
#[derive(Clone, Debug)]
pub(crate) struct Installation {
    program: known::Program,
    expected: String,
    source: String,
    shim: PathBuf,
}

/// Whether the Tools view's `kicad-cli` selection can run the check here, and why not.
pub(crate) fn installation(
    w: &World,
    source: Option<&str>,
    version: Option<&str>,
    digest: Option<&str>,
) -> Result<Installation, String> {
    let source = source.ok_or("no local kicad-cli installation has been selected here")?;
    let version = version
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or("state the selected kicad-cli's version; the worker refuses an unstated one")?;
    if !kicad::NETLIST.reviewed.contains(&version) {
        return Err(format!(
            "kicad-cli {version} was not reviewed; the reviewed versions are {}",
            kicad::NETLIST.reviewed.join(", ")
        ));
    }
    let path = experiment_worker::program_of(w, source)?;
    if path.file_name().and_then(|n| n.to_str()) != Some(kicad::NETLIST.program) {
        return Err(format!(
            "the selection is {}, not a program named {}",
            path.display(),
            kicad::NETLIST.program
        ));
    }
    let shim = w.ext::<experiment_worker::ConfiningShim>().ok_or(
        "the required isolation is unavailable: this build does not answer the confining shim's \
         `bounded-tool`, so kicad-cli cannot be started confined",
    )?;
    Ok(Installation {
        expected: digest.ok_or("Verify the KiCad installation in Tools.")?.into(),
        program: known::Program {
            path,
            version: version.to_owned(),
        },
        source: source.to_owned(),
        shim: shim.0.clone(),
    })
}

/// The check of `session` as it stands: one sheet and its project file, frozen by digest, their
/// bytes carried with the job. A project with no sheet, more than one sheet or no project file is
/// refused with the reason.
#[cfg(test)]
pub(crate) fn spec(session: &Session) -> Result<JobSpec, String> {
    for_kind(session, JobKind::KicadNetlist)
}

pub(crate) fn for_kind(session: &Session, kind: JobKind) -> Result<JobSpec, String> {
    let experiment = match kind {
        JobKind::KicadNetlist => "kicad-check",
        JobKind::KicadErc => "kicad-erc",
        _ => return Err("Select an independent KiCad schematic check".into()),
    };
    let pick = |suffix: &str| -> Vec<(&String, &lince_ailuros_project::session::Staged)> {
        session
            .sources()
            .iter()
            .filter(|(path, _)| path.starts_with(ELECTRONICS) && path.ends_with(suffix))
            .collect()
    };
    let (sheets, projects) = (pick(".kicad_sch"), pick(".kicad_pro"));
    let (sheet, sheet_staged) = match sheets.as_slice() {
        [one] => *one,
        [] => return Err("the project has no sheet to check yet".to_owned()),
        many => {
            return Err(format!(
                "the reviewed KiCad check takes one sheet, and this project has {}; \
                 a hierarchical project is not checked partly",
                many.len()
            ));
        }
    };
    let (project, project_staged) = match projects.as_slice() {
        [one] => *one,
        [] => return Err("the project has no KiCad project file beside its sheet".to_owned()),
        many => return Err(format!("the project has {} KiCad project files", many.len())),
    };
    let text = |path: &str, bytes: &[u8]| {
        String::from_utf8(bytes.to_vec()).map_err(|_| format!("{path} is not UTF-8 text"))
    };
    let read: BTreeMap<String, String> = [
        (sheet.clone(), sheet_staged.digest.clone()),
        (project.clone(), project_staged.digest.clone()),
    ]
    .into_iter()
    .collect();
    Ok(JobSpec::new(
        kind,
        read,
        serde_json::json!({
            "experiment": experiment,
            "sheet": sheet,
            "sheet_text": text(sheet, &sheet_staged.bytes)?,
            "project": project,
            "project_text": text(project, &project_staged.bytes)?,
        }),
    ))
}

/// The sheet and project bytes `spec` carries, when each hashes to the digest the job froze.
fn frozen(spec: &JobSpec) -> Result<[(String, Vec<u8>); 2], String> {
    if !matches!(spec.kind, JobKind::KicadNetlist | JobKind::KicadErc)
        || spec.read.len() != 2 || spec.expect.as_slice() != spec.kind.outputs() {
        return Err("This job does not specify a single complete KiCad check".into());
    }
    let one = |name: &str| -> Result<(String, Vec<u8>), String> {
        let path = spec.settings[name]
            .as_str()
            .ok_or_else(|| format!("the job names no {name}"))?;
        let suffix = if name == "sheet" { ".kicad_sch" } else { ".kicad_pro" };
        if !path.starts_with(ELECTRONICS) || !path.ends_with(suffix) {
            return Err(format!("Invalid {name} input {path}"));
        }
        let text = spec.settings[format!("{name}_text")]
            .as_str()
            .ok_or_else(|| format!("the job carries no {name}"))?;
        let digest = spec
            .read
            .get(path)
            .ok_or_else(|| format!("{path} is not in the job's frozen read set"))?;
        if &sha256_hex(text.as_bytes()) != digest {
            return Err(format!(
                "the {name} carried is not the {path} the job froze; nothing was run"
            ));
        }
        Ok((path.to_owned(), text.as_bytes().to_vec()))
    };
    Ok([one("sheet")?, one("project")?])
}

/// Dispatch one check to the confined worker and return at once. The run waits on a thread of its
/// own; its reply is posted to the Content thread, where `land` takes it.
pub(crate) fn dispatch(
    poster: &Poster,
    installation: &Installation,
    spec: &JobSpec,
    land: fn(&mut World, Reply),
) -> Result<Running, Error> {
    let unavailable = |reason: String| Error::Unavailable {
        capability: spec.kind.id(),
        reason,
    };
    check_inputs(spec)?;
    let [(_, sheet), (_, project)] = frozen(spec).map_err(unavailable)?;
    let stop = Arc::new(Cancel::new().map_err(|e| unavailable(e.to_string()))?);
    let running = Running {
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        kind: spec.kind,
        read_digest: spec.read_digest(),
    };
    let (installation, poster, answered) = (installation.clone(), poster.clone(), running.clone());
    SPECS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(running.id, spec.clone());
    let id = running.id;
    ACTIVE.lock().unwrap_or_else(PoisonError::into_inner).insert(id, stop.clone());
    std::thread::Builder::new()
        .name("kicad-check".into())
        .spawn(move || {
            // A check stopped while it was held never runs: nothing is exported or adopted.
            let outcome = if stopped_while_held(&stop) {
                Outcome::Cancelled
            } else {
                execute(&installation, sheet, project, answered.kind, &stop)
            };
            let reply = Reply {
                running: answered,
                outcome,
            };
            poster.post(move |w: &mut World| land(w, reply));
        })
        .map_err(|e| {
            landed(id);
            unavailable(format!("the check could not wait for its worker: {e}"))
        })?;
    Ok(running)
}

/// One confined KiCad check on the waiting thread.
fn execute(
    installation: &Installation,
    sheet: Vec<u8>,
    project: Vec<u8>,
    kind: JobKind,
    cancel: &Cancel,
) -> Outcome {
    if let Err(why) = experiment_worker::verify_program(&installation.program.path, &installation.expected) {
        return Outcome::Unavailable(why);
    }
    let (adapter, output, adopted) = match kind {
        JobKind::KicadNetlist => (kicad::NETLIST.id, "netlist.xml", ADOPTED),
        JobKind::KicadErc => (kicad::ERC.id, "erc.json", "erc.json"),
        _ => return Outcome::Unavailable("Unsupported KiCad job".into()),
    };
    match known::confined_with(
        adapter,
        vec![("sheet", sheet), ("project", project)],
        BTreeMap::new(),
        &installation.program,
        &installation.shim,
        cancel,
    ) {
        _ if cancel.is_cancelled() => Outcome::Cancelled,
        Ok(mut outputs) => match outputs.remove(output) {
            Some(netlist) => Outcome::Completed {
                outputs: [(adopted.to_owned(), netlist)].into_iter().collect(),
                diagnostics: Vec::new(),
                tool: Some(Tool {
                    id: kicad::NETLIST.program,
                    version: Some(installation.program.version.clone()),
                    provider: Some(installation.source.clone()),
                    self_tested: true,
                }),
            },
            None => Outcome::Failed(format!("kicad-cli wrote no {output}")),
        },
        Err(known::RunError::Cancelled) => Outcome::Cancelled,
        Err(known::RunError::Unavailable(why)) => Outcome::Unavailable(why),
        Err(known::RunError::Failed(why)) => Outcome::Failed(why),
    }
}

/// What KiCad's netlist says of the sheet the job froze: agreement, or each terminal it groups
/// otherwise, by identity. `spec` is the job the reply answers, so the comparison reads exactly
/// the bytes KiCad read.
pub(crate) fn verdict(spec: &JobSpec, netlist: &[u8]) -> Result<String, String> {
    let files: BTreeMap<String, Vec<u8>> = frozen(spec)?
        .into_iter()
        .filter_map(|(path, bytes)| {
            path.strip_prefix(ELECTRONICS)
                .map(|name| (name.to_owned(), bytes))
        })
        .collect();
    if spec.kind == JobKind::KicadErc {
        let findings = kicad::read_erc(netlist, kicad::ReadLimits::DEFAULT)?;
        let count = findings.len();
        let mut lines = vec![format!("KiCad ERC · {count} finding(s)")];
        lines.extend(findings.into_iter().take(64));
        if count > 64 {
            lines.push("All findings are retained in erc.json.".into());
        }
        return Ok(lines.join("\n"));
    }
    compared(&files, netlist)
}

/// [`verdict`] over the KiCad files themselves, by their name inside the KiCad project.
fn compared(files: &BTreeMap<String, Vec<u8>>, netlist: &[u8]) -> Result<String, String> {
    let sheet = ProjectSheet::read(files)?;
    let read = kicad::read_kicadxml(netlist, kicad::ReadLimits::DEFAULT)
        .map_err(|why| format!("KiCad's netlist does not read: {why}"))?;
    let groups: Vec<BTreeSet<String>> = read
        .nets
        .values()
        .map(|nodes| nodes.iter().map(|(r, p)| format!("{r}.{p}")).collect())
        .collect();
    let realized = sheet.realized(&groups);
    // KiCad's netlist lists components only: a power symbol's pin is no node of it.
    let component = |pin: &lince_ecad::kicad::sheet::PinId| {
        sheet.label(pin).is_some_and(|label| !label.starts_with('#'))
    };
    let intended: Vec<_> = sheet
        .intended()
        .into_iter()
        .map(|group| group.into_iter().filter(|p| component(p)).collect::<BTreeSet<_>>())
        .filter(|group| !group.is_empty())
        .collect();
    let divergences = compare(&intended, &realized.groups);
    let name = |pin: &lince_ecad::kicad::sheet::PinId| {
        sheet
            .label(pin)
            .unwrap_or_else(|| format!("sheet port {}", pin.number))
    };
    let names = |pins: &BTreeSet<lince_ecad::kicad::sheet::PinId>| {
        pins.iter().map(|p| name(p)).collect::<Vec<_>>().join(", ")
    };
    let mut said = if divergences.is_empty() {
        format!(
            "KiCad agrees with the sheet · {} net(s) · {} terminal(s) compared by identity",
            read.nets.len(),
            read.terminals()
        )
    } else {
        let each: Vec<String> = divergences
            .iter()
            .map(|d| {
                let mut words = vec![name(&d.pin)];
                if !d.seated {
                    words.push("in no net of KiCad's".to_owned());
                }
                if !d.joined.is_empty() {
                    words.push(format!("joined to {}", names(&d.joined)));
                }
                if !d.left.is_empty() {
                    words.push(format!("apart from {}", names(&d.left)));
                }
                words.join(" ")
            })
            .collect();
        format!(
            "KiCad disagrees with the sheet at {} terminal(s): {}",
            divergences.len(),
            each.join("; ")
        )
    };
    if !realized.unknown.is_empty() {
        said.push_str(&format!(
            " · KiCad names terminals the sheet does not have: {}",
            realized.unknown.join("; ")
        ));
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `kicadxml` netlist of `groups` of `REF.PIN` labels, the shape `kicad-cli` writes.
    fn xml(groups: &[Vec<String>]) -> Vec<u8> {
        let mut out = String::from("<?xml version=\"1.0\"?>\n<export version=\"E\">\n  <nets>\n");
        for (i, group) in groups.iter().enumerate() {
            out.push_str(&format!("    <net code=\"{}\" name=\"N{}\">\n", i + 1, i + 1));
            for label in group {
                let (r, p) = label.rsplit_once('.').expect("REF.PIN");
                out.push_str(&format!("      <node ref=\"{r}\" pin=\"{p}\"/>\n"));
            }
            out.push_str("    </net>\n");
        }
        out.push_str("  </nets>\n</export>\n");
        out.into_bytes()
    }

    fn divider() -> BTreeMap<String, Vec<u8>> {
        let (sheet, project) = known::divider_sources().expect("the published Divider");
        [
            ("divider.kicad_sch".to_owned(), sheet),
            ("divider.kicad_pro".to_owned(), project),
        ]
        .into_iter()
        .collect()
    }

    /// The Divider's own groups, as KiCad would list them: components only.
    fn groups_of(files: &BTreeMap<String, Vec<u8>>) -> Vec<Vec<String>> {
        let sheet = ProjectSheet::read(files).expect("the Divider reads");
        sheet
            .intended()
            .iter()
            .map(|g| {
                g.iter()
                    .filter_map(|p| sheet.label(p))
                    .filter(|l| !l.starts_with('#'))
                    .collect::<Vec<_>>()
            })
            .filter(|g| !g.is_empty())
            .collect()
    }

    #[test]
    fn kicads_netlist_is_compared_with_the_sheet_by_terminal_identity() {
        let files = divider();
        let groups = groups_of(&files);
        assert!(groups.len() >= 2, "{groups:?}");
        let agrees = compared(&files, &xml(&groups)).expect("a verdict");
        assert!(agrees.starts_with("KiCad agrees with the sheet"), "{agrees}");

        // One terminal moved to another net: named, with what it joined and what it left.
        let mut moved = groups.clone();
        let terminal = moved[0].pop().expect("a terminal");
        moved[1].push(terminal.clone());
        let disagrees = compared(&files, &xml(&moved)).expect("a verdict");
        assert!(disagrees.starts_with("KiCad disagrees with the sheet at "), "{disagrees}");
        assert!(disagrees.contains(&format!("{terminal} ")), "{disagrees}");
        assert!(disagrees.contains("joined to"), "{disagrees}");

        // A lead the sheet does not have is named, never dropped.
        let mut extra = groups.clone();
        extra[0].push("Z9.1".to_owned());
        let unknown = compared(&files, &xml(&extra)).expect("a verdict");
        assert!(unknown.contains("the sheet has no terminal Z9.1"), "{unknown}");

        // A netlist that does not read is no verdict.
        assert!(compared(&files, b"<html/>").is_err());
    }

    #[test]
    fn the_check_runs_only_the_bytes_it_froze_and_refuses_a_project_it_cannot_check_whole() {
        let example = super::super::super::validated(
            super::super::super::EXAMPLE.to_vec(),
            super::super::super::EXAMPLE_NAME,
        )
        .expect("the published example");
        let spec = spec(&example.session).expect("the Divider has one sheet and its project");
        assert_eq!(spec.kind, JobKind::KicadNetlist);
        assert_eq!(spec.read.len(), 2, "{:?}", spec.read);
        let [(sheet, _), (project, _)] = frozen(&spec).expect("the carried bytes are frozen");
        assert!(sheet.ends_with(".kicad_sch") && project.ends_with(".kicad_pro"));

        let mut erc = for_kind(&example.session, JobKind::KicadErc).expect("electrical rules");
        assert_eq!(erc.read, spec.read);
        assert_ne!(erc.settings["experiment"], spec.settings["experiment"]);
        assert_eq!(erc.expect, vec!["erc.json"]);
        assert!(verdict(&erc, b"<netlist/>").is_err());
        erc.expect = spec.expect.clone();
        assert!(frozen(&erc).is_err());

        // Bytes other than the frozen ones are never run.
        let mut altered = spec.clone();
        altered.settings["sheet_text"] = serde_json::json!("(kicad_sch)");
        let refused = frozen(&altered).expect_err("not the frozen sheet");
        assert!(refused.contains("nothing was run"), "{refused}");
        assert!(matches!(
            dispatch_refused(&altered),
            Err(Error::Unavailable { .. })
        ));

        // The verdict reads exactly what KiCad read.
        let groups = groups_of(&divider());
        assert!(
            verdict(&spec, &xml(&groups))
                .expect("a verdict")
                .starts_with("KiCad agrees")
        );
    }

    #[test]
    fn opening_a_project_dispatches_nothing_and_the_check_waits_to_be_asked() {
        use lince_ailuros_project::jobs::Jobs;
        use lince_ailuros_project::session::Capability;
        /// A runner that offers the check and counts every dispatch.
        struct Counting(std::cell::Cell<u32>, &'static str);
        impl Jobs for Counting {
            fn provider_key(&self, _: JobKind) -> Option<String> {
                Some(self.1.into())
            }
            fn capabilities(&self) -> Vec<Capability> {
                vec![Capability {
                    id: JobKind::KicadNetlist.id(),
                    available: true,
                    reason: None,
                }]
            }
            fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
                self.0.set(self.0.get() + 1);
                Ok(Running {
                    id: 1,
                    kind: spec.kind,
                    read_digest: spec.read_digest(),
                })
            }
            fn cancel(&self, _: &Running) -> Result<(), Error> {
                Ok(())
            }
        }
        let runner = Counting(std::cell::Cell::new(0), "first");
        // What the Castle does on open: read and validate the archive, then offer the runner.
        let mut example = super::super::super::validated(
            super::super::super::EXAMPLE.to_vec(),
            super::super::super::EXAMPLE_NAME,
        )
        .expect("the published example");
        example.session.offer(&runner);
        assert_eq!(runner.0.get(), 0, "opening ran a job");
        // Only an explicit request dispatches, and exactly once.
        let asked = spec(&example.session).expect("the Divider's check");
        let running = example.session.run(asked, &runner).expect("the check starts when asked");
        assert_eq!(runner.0.get(), 1);
        example.session.offer(&Counting(std::cell::Cell::new(0), "replacement"));
        let result = example.session.deliver(Reply {
            running,
            outcome: Outcome::Completed {
                outputs: [(ADOPTED.into(), xml(&groups_of(&divider())))].into(),
                diagnostics: vec![],
                tool: None,
            },
        });
        assert!(matches!(result, Err(Error::Unavailable { .. })));
    }

    /// The check with KiCad present: the Divider's frozen sheet and project file exported by
    /// `kicad-cli` in the confined worker, adopted under the session's name, and compared with
    /// the sheet: they agree.
    #[test]
    #[ignore = "needs kicad-cli on PATH and LINCE_BOUNDED_WORKER: nix develop .#ailuros-tools"]
    fn the_divider_checked_with_kicad_cli_agrees_with_its_sheet() {
        let program = std::env::var_os("PATH")
            .and_then(|path| {
                std::env::split_paths(&path)
                    .map(|dir| dir.join(kicad::NETLIST.program))
                    .find(|p| p.is_file())
            })
            .expect("kicad-cli is not on PATH: run inside `nix develop .#ailuros-tools`");
        let reported = std::process::Command::new(&program)
            .arg("version")
            .output()
            .expect("kicad-cli answers `version`");
        let reported = String::from_utf8_lossy(&reported.stdout).trim().to_owned();
        let version = kicad::NETLIST
            .reviewed
            .iter()
            .rev()
            .find(|v| reported.starts_with(**v))
            .unwrap_or_else(|| panic!("kicad-cli {reported} is not a reviewed version"));
        let shim = std::env::var_os("LINCE_BOUNDED_WORKER")
            .map(PathBuf::from)
            .expect("LINCE_BOUNDED_WORKER names the bounded-worker shim");
        let installation = Installation {
            expected: super::super::digest_of(&std::fs::read(&program).expect("program")),
            program: known::Program {
                path: program,
                version: (*version).to_owned(),
            },
            source: "this test's own kicad-cli".to_owned(),
            shim,
        };
        let example = super::super::super::validated(
            super::super::super::EXAMPLE.to_vec(),
            super::super::super::EXAMPLE_NAME,
        )
        .expect("the published example");
        let spec = spec(&example.session).expect("the Divider's check");
        let [(_, sheet), (_, project)] = frozen(&spec).expect("frozen");
        let outcome = execute(&installation, sheet, project, spec.kind, &Cancel::new().unwrap());
        let netlist = outcome
            .outputs()
            .and_then(|outputs| outputs.get(ADOPTED))
            .unwrap_or_else(|| panic!("kicad-cli's netlist is adopted: {outcome:?}"));
        let said = verdict(&spec, netlist).expect("a verdict");
        assert!(said.starts_with("KiCad agrees with the sheet"), "{said}");
    }

    /// [`dispatch`]'s refusal before anything starts, without a poster or a program.
    fn dispatch_refused(spec: &JobSpec) -> Result<(), Error> {
        check_inputs(spec)?;
        frozen(spec)
            .map(|_| ())
            .map_err(|reason| Error::Unavailable {
                capability: spec.kind.id(),
                reason,
            })
    }
}

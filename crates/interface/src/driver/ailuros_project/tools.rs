//! The **Tools** view and the composed [`Jobs`] runner.
//!
//! Each requested capability is shown with its compatible versions, the local provider that was
//! detected, the rights review, the last self-test and, when it cannot run, the reason. For an
//! external job a builder selects a local installation, verifies it against a reference and reruns
//! after an upgrade.
//!
//! **The installation is picked, never typed.** `Select local installation` opens the file picker,
//! which grants the one chosen file for reading; the selection is that grant (`Ask::Installation`),
//! and Lince never searches `PATH` or any folder for a tool. Picking again, after an upgrade or for
//! another build, replaces the selection whole: its verification and self-test start over.
//!
//! **Executable paths and trust decisions stay local.** Nothing in [`Providers`] is written to the
//! settings this Castle saves: a reopened view starts with no provider selected and no trust
//! decision carried over, so a shared project can never arrive carrying somebody else's idea of
//! which binary to run.
//!
//! **Bundled evaluators work on a clean installation.** The same composition reports
//! capabilities to the session and Tools. External jobs still need a selected and
//! verified provider. Each unavailable kind explains its own missing requirement.
//!
//! **Install guidance is on demand.** A capability that is unavailable here, and that this build
//! has a reviewed adapter for, shows what to install on the detected system (Arch Linux or
//! NixOS), the literal line to copy and what still works without it. A capability that is
//! available, and every kind the bundled native evaluators serve, shows none of it: Commodity
//! needs no external tool, and an absent provider is an unverified comparison, never a failure.
//! Nothing here runs a package manager; the builder copies the line and runs it themselves. See
//! [`install_guidance`] and `institute/trails/ailuros/Tools.md`.
//!
//! **Verification executes nothing.** `Verify provider` reads the selected installation's bytes
//! through its grant and compares their digest with the reference a builder states. Running a tool
//! is a separate, explicit dispatch against immutable staged inputs; no command, plugin, build
//! script or model runs on open.
//!
//! **The self-test runs the program.** `Run self-test`, pressed only after a verification, reviews
//! the stated version against the adapters that run the tool and then executes the granted
//! program confined through `lince-worker` on a tiny input with a known answer and compares the
//! answer ([`known`]): a program that runs but answers wrong fails. Its time and result are shown until the selection changes. Every external tool
//! this build offers has one: ngspice, Icarus, kicad-cli, cargo, espflash and esptool. A tool
//! without one cannot pass.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use lince_worker::tool::profile::Pins;
use std::rc::Rc;
use std::sync::Arc;

use lince_ailuros_project::Error;
use lince_ailuros_project::jobs::{JobKind, JobSpec, Jobs, KINDS, Landed, Reply, Running};
use lince_ailuros_project::objects::ObjectRef;
use lince_ailuros_project::session::{Capability, Started};
use lince_content::jobs::Poster;
use lince_content::reactive::{RtExt, Signal};
use lince_content::rows::NodeIdx;
use lince_content::style::{LayoutStyle, Sizing};
use lince_content::world::World;
use lince_controls::look;
// Per-system install guidance for the optional external tools: data only, shown on demand. The
// Tools view never runs a package manager, and never shows guidance for a capability it can
// already serve.
use lince_worker::tool::install::{self, Install, System};
use lince_worker::tool::profile::Profile;

use super::{Castle, caption, group, row_button};
use crate::driver::experiment::worker as experiment_worker;

mod check;
pub(super) mod replay;
mod known;
mod external;
pub(super) use external::External;

/// Reviewed programs no job kind or firmware chain names, selected here like any tool: `vvp` runs
/// what `iverilog` compiled, so Icarus is selected, verified and self-tested as both; `esptool`
/// writes the application image an ESP32 boot ROM loads (`esptool.elf2image`).
const RUNTIMES: [(&str, &str); 6] = [
    ("openroad", "openroad.flow · placement, routing and extraction"),
    ("sta", "opensta.timing · static timing at one operating point"),
    ("nextpnr-ice40", "nextpnr.ice40 · placement, routing and timing"),
    ("icepack", "icepack.bitstream · configuration image only"),
    ("vvp", "icarus.simulate · runs what iverilog compiled"),
    (
        "esptool",
        "esptool.elf2image · the application image an ESP32 boot ROM loads",
    ),
];

/// The last self-test of a selection: when it ran, whether it passed, and what it found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LastTest {
    /// Local wall-clock time, to the second.
    pub(crate) at: String,
    pub(crate) passed: bool,
    pub(crate) detail: String,
}

impl LastTest {
    fn words(this: Option<&LastTest>) -> String {
        match this {
            None => "never run".to_owned(),
            Some(test) if test.passed => format!("passed at {}", test.at),
            Some(test) => format!("failed at {}: {}", test.at, test.detail),
        }
    }
}

/// One external tool as this installation knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Provider {
    /// What the builder selected, as a grant source the file picker minted. Never a path, never
    /// typed, and never persisted.
    pub(crate) source: Option<String>,
    /// The selected file's name, as the picker granted it: what the view shows.
    pub(crate) name: Option<String>,
    /// The digest of the selected bytes, once they have been read.
    pub(crate) digest: Option<String>,
    pub(crate) pins: Option<Pins>,
    /// The reference digest the builder stated to compare against.
    pub(crate) reference: Option<String>,
    /// Whether the comparison agreed.
    pub(crate) verified: bool,
    /// Whether the self-test has passed since the last change to the selection.
    pub(crate) self_tested: bool,
    /// The last self-test of this selection, passed or not. A new selection starts with none.
    pub(crate) last_test: Option<LastTest>,
    /// What the rights review decided, as a builder recorded it.
    pub(crate) rights: Option<String>,
    /// The version the builder stated with the selection. A reviewed adapter runs only a version
    /// it was reviewed against; a changed selection takes the version stated with it.
    pub(crate) version: Option<String>,
}

/// The local tool registry, a World extension. Local only: never saved, never shared.
#[derive(Default)]
pub(crate) struct Providers {
    tools: RefCell<BTreeMap<&'static str, Provider>>,
    /// The version stated when the picker was asked for each tool's installation, until the
    /// picker answers ([`selected`]).
    asked: RefCell<BTreeMap<&'static str, Option<String>>>,
}

impl Providers {
    fn of(w: &mut World) -> Rc<Providers> {
        if let Some(p) = w.ext::<Providers>() {
            return p;
        }
        let providers = Rc::new(Providers::default());
        w.set_ext(providers.clone());
        providers
    }

    fn get(&self, tool: &'static str) -> Provider {
        self.tools.borrow().get(tool).cloned().unwrap_or_default()
    }

    fn set(&self, tool: &'static str, provider: Provider) {
        self.tools.borrow_mut().insert(tool, provider);
    }

    /// The picker granted `source` (named `name`) for `tool`: it becomes the selection, with the
    /// version stated when the picker was asked, unverified and never self-tested.
    fn picked(&self, tool: &'static str, source: &str, name: &str) {
        let version = self.asked.borrow_mut().remove(tool).flatten();
        self.set(
            tool,
            Provider {
                source: Some(source.to_owned()),
                name: Some(name.to_owned()),
                version,
                rights: Some("recorded here, local to this installation".to_owned()),
                ..Provider::default()
            },
        );
    }

    fn key(&self, kind: JobKind) -> Option<String> {
        let one = |tool| {
            self.admits(tool).ok()?;
            let provider = self.get(tool);
            let companion = provider.pins.as_ref()
                .and_then(|pins| pins.compiler().or_else(|| pins.icarus()))
                .unwrap_or_default();
            Some(format!("{tool}@{}#{}+{companion}", provider.version?.trim(), provider.digest?))
        };
        let mut key = one(kind.tool()?)?;
        if kind == JobKind::CargoBuild {
            key.push_str(&format!("+{}", one("espflash")?));
        }
        if kind == JobKind::IcarusSimulate {
            key.push_str(&format!("+{}", one("vvp")?));
        }
        Some(key)
    }

    /// Whether the external tool may be dispatched here.
    fn admits(&self, tool: &'static str) -> Result<(), String> {
        let provider = self.get(tool);
        match (&provider.source, provider.verified, provider.self_tested) {
            (None, _, _) => Err(format!(
                "no local {tool} installation has been selected here"
            )),
            (Some(_), false, _) => Err(format!(
                "the selected {tool} installation has not been verified against a reference"
            )),
            (Some(_), true, false) => Err(format!(
                "the selected {tool} installation has not passed its self-test since it changed"
            )),
            (Some(_), true, true) => Ok(()),
        }
    }
}

/// Whether the evaluators bundled in this Castle answer `kind`.
///
/// [`JobKind::native`] says which kinds need no external tool; it does not say which ones this
/// Castle can solve. Here they are the circuit kinds only: the operating point and the sampled
/// run of the mounted experiment view, its As wired against As drawn comparison, and the lamp's
/// time-domain solve (`lamps`). Mesh, heat, elasticity and motion have solvers in other crates
/// but no evaluator in this Castle, so the Tools view reports them as not answered rather than
/// as bundled.
pub(crate) fn bundled(kind: JobKind) -> bool {
    matches!(
        kind,
        JobKind::NativeDc | JobKind::NativeTransient | JobKind::NativeBench
    )
}

/// What a kind needs that no tool supplies: why the bundled evaluators do not answer it.
fn unanswered(kind: JobKind) -> String {
    format!(
        "no provider · the bundled evaluator does not answer {} yet",
        kind.model()
    )
}

/// The availability a row of the Tools view states for `kind`.
fn state(kind: JobKind, providers: &Providers) -> String {
    match kind.tool() {
        None if bundled(kind) => "bundled with Lince · native · self-test not required".to_owned(),
        None => unanswered(kind),
        Some(t) => {
            let provider = providers.get(t);
            format!(
                "{t} · versions {} · provider {} · digest {} · rights {} · last self-test {} · {}",
                versions_of(t),
                if provider.source.is_some() {
                    "selected"
                } else {
                    "not detected"
                },
                provider
                    .digest
                    .as_deref()
                    .map(|d| &d[..d.len().min(12)])
                    .unwrap_or("unread"),
                rights_of(t),
                LastTest::words(provider.last_test.as_ref()),
                providers
                    .admits(t)
                    .err()
                    .unwrap_or_else(|| "available".to_owned())
            )
        }
    }
}

/// The versions of `tool` the adapters that run it were reviewed against: the compatible ones.
fn versions_of(tool: &str) -> String {
    let mut versions: Vec<&'static str> = Vec::new();
    for adapter in lince_worker::tool::adapters().iter().filter(|a| a.program == tool) {
        for version in adapter.reviewed {
            if !versions.contains(version) {
                versions.push(version);
            }
        }
    }
    if versions.is_empty() {
        "none reviewed in this build".to_owned()
    } else {
        versions.join(", ")
    }
}

/// The rights review of `tool`, as the adapters that run it record it: its licence and whether
/// its bytes may travel with a project.
fn rights_of(tool: &str) -> String {
    match lince_worker::tool::adapters().iter().find(|a| a.program == tool) {
        Some(adapter) => format!(
            "{}, redistribution {}",
            adapter.rights.licence,
            adapter.rights.redistribute.word()
        ),
        None => "not reviewed".to_owned(),
    }
}

/// Always offer the native jobs, even before the first external tool is configured.
pub(crate) fn runner(w: &mut World) -> Box<dyn Jobs> {
    runner_with_fetch(w, lince_ailuros::project::c3::chain::Fetch::Never)
}

/// One local button may authorize the networked vendor step. A stored
/// recipe, a retry and the general job runner have no such grant.
pub(super) fn runner_with_fetch(
    w: &mut World,
    fetch: lince_ailuros::project::c3::chain::Fetch,
) -> Box<dyn Jobs> {
    let providers = Providers::of(w);
    // The reference ngspice run (Ailuros 13): the selection resolved to its program through the
    // builder's grant, with the version they stated, or why it cannot run.
    let spice = providers.get("ngspice");
    let ngspice = experiment_worker::installation(
        w,
        spice.source.as_deref(),
        spice.version.as_deref(),
        spice.digest.as_deref(),
    );
    // The independent KiCad check: the selected kicad-cli, its reviewed version and the shim.
    let cli = providers.get("kicad-cli");
    let kicad = check::installation(w, cli.source.as_deref(), cli.version.as_deref(), cli.digest.as_deref());
    // The pinned firmware chain: cargo and espflash admitted in Tools and the confining shim.
    let cargo = super::firmware::build::installation(w, fetch);
    let selected = KINDS.into_iter().filter_map(|kind| {
        providers.key(kind).map(|key| (kind, key))
    }).collect();
    Box::new(Composed {
        selected,
        providers,
        poster: Some(w.poster()),
        ngspice,
        kicad,
        cargo,
    })
}

/// The composed runner: the bundled native evaluators, and each reviewed external adapter once its
/// provider has been selected, verified and self-tested here.
struct Composed {
    selected: BTreeMap<JobKind, String>,
    providers: Rc<Providers>,
    /// Where a run's reply is posted: the Content thread.
    poster: Option<Poster>,
    /// The ngspice installation the reference run uses, or why there is none.
    ngspice: Result<experiment_worker::Installation, String>,
    /// The kicad-cli installation the independent KiCad check uses, or why there is none.
    kicad: Result<check::Installation, String>,
    /// The firmware chain a C3 build runs with, or why there is none.
    cargo: Result<super::firmware::build::Chain, String>,
}

impl Composed {
    /// Whether `kind`'s reviewed adapter can run here, beyond the provider's own trust: today the
    /// reference ngspice run, which also needs its program and a reviewed version.
    fn ready(&self, kind: JobKind) -> Result<(), String> {
        let tool = kind.tool().ok_or("no reviewed adapter is registered for this job")?;
        self.providers.admits(tool)?;
        if self.providers.key(kind).as_ref() != self.selected.get(&kind) {
            return Err("The selected tool changed. Start the check again.".into());
        }
        match kind {
            JobKind::IcarusSimulate => self.providers.admits("vvp"),
            JobKind::Synthesize => Ok(()),
            JobKind::Ngspice => self.ngspice.as_ref().map(|_| ()).map_err(Clone::clone),
            JobKind::KicadNetlist | JobKind::KicadErc => self.kicad.as_ref().map(|_| ()).map_err(Clone::clone),
            JobKind::CargoBuild => self.cargo.as_ref().map(|_| ()).map_err(Clone::clone),
            _ => Err(format!("no reviewed {tool} adapter is registered in this build")),
        }
    }
}

impl Jobs for Composed {
    fn provider_key(&self, kind: JobKind) -> Option<String> {
        self.selected.get(&kind).cloned()
    }

    fn capabilities(&self) -> Vec<Capability> {
        KINDS
            .into_iter()
            .map(|kind| match (bundled(kind), kind.tool()) {
                // A bundled kind is available because the mounted experiment view serves it, not
                // because this runner does.
                (true, _) => Capability {
                    id: kind.id(),
                    available: true,
                    reason: None,
                },
                (false, None) if kind.native() => Capability {
                    id: kind.id(),
                    available: false,
                    reason: Some(unanswered(kind)),
                },
                (false, Some(_)) => match self.ready(kind) {
                    Ok(()) => Capability {
                        id: kind.id(),
                        available: true,
                        reason: None,
                    },
                    Err(reason) => Capability {
                        id: kind.id(),
                        available: false,
                        reason: Some(reason),
                    },
                },
                (false, None) => Capability {
                    id: kind.id(),
                    available: false,
                    reason: Some("no reviewed adapter is registered for this job".to_owned()),
                },
            })
            .collect()
    }

    fn dispatch(&self, spec: &JobSpec) -> Result<Running, Error> {
        // Counted at the owner, one add per dispatch asked for (`super::workload`).
        super::workload::job();
        // The input set is bounded before anything is dispatched, never after.
        lince_ailuros_project::jobs::check_inputs(spec)?;
        let reason = match spec.kind.tool() {
            Some(_) => match (self.ready(spec.kind), &self.ngspice, &self.poster) {
                // The reference ngspice run, through lince-worker's confined adapter.
                (Ok(()), Ok(installation), Some(poster)) if spec.kind == JobKind::Ngspice => {
                    return experiment_worker::dispatch(poster, installation, spec);
                }
                // The independent KiCad check, through lince-worker's confined netlist adapter.
                (Ok(()), _, Some(poster)) if matches!(spec.kind, JobKind::KicadNetlist | JobKind::KicadErc) => {
                    match &self.kicad {
                        Ok(installation) => {
                            return check::dispatch(poster, installation, spec, kicad_landed);
                        }
                        Err(reason) => reason.clone(),
                    }
                }
                // The firmware build, through the pinned chain and its confining shim.
                (Ok(()), _, Some(poster)) if spec.kind == JobKind::CargoBuild => match &self.cargo {
                    Ok(chain) => return super::firmware::build::dispatch(poster, chain, spec),
                    Err(reason) => reason.clone(),
                },
                (Ok(()), _, _) if matches!(spec.kind, JobKind::IcarusSimulate | JobKind::Synthesize) =>
                    "Choose a saved Logic study to dispatch the selected implementation with its bindings.".into(),
                (Ok(()), _, None) => "this runner has no Content thread to answer to".to_owned(),
                (Ok(()), _, _) => format!("{} has no dispatch in this build", spec.kind.id()),
                (Err(reason), _, _) => reason,
            },
            // The bundled native evaluators are the mounted experiment view's: it holds the
            // document they compile and solves one connected group through
            // `experiment::circuit::compile`. This runner does not keep a second one, so a native
            // job dispatched here is reported unavailable rather than answered twice.
            None => format!(
                "{} is served by the mounted experiment view, which holds the document it \
                 compiles; this runner dispatches reviewed external tools only",
                spec.kind.model()
            ),
        };
        Err(Error::Unavailable {
            capability: spec.kind.id(),
            reason,
        })
    }

    fn cancel(&self, running: &Running) -> Result<(), Error> {
        // A reference ngspice run is the one external job dispatched here: its worker is asked to
        // stop and returns its lease on every path. A run the mounted experiment view started is
        // stopped by that view, which owns it.
        if running.kind == JobKind::Ngspice {
            experiment_worker::cancel(running.id);
        }
        if running.kind == JobKind::CargoBuild {
            super::firmware::build::cancel(running.id);
        }
        if matches!(running.kind, JobKind::KicadNetlist | JobKind::KicadErc) {
            check::cancel(running.id);
        }
        Ok(())
    }
}

/// The Tools panel.
pub(crate) fn panel(w: &mut World, parent: NodeIdx, view: &Rc<Castle>) -> NodeIdx {
    let section = group(w, parent, "Tools");
    let row = look::wrap_row(w, section);
    caption(w, row, "Reference digest");
    let reference = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(220.)),
        "Reference digest",
        "",
        64,
    );
    caption(w, row, "Installation version");
    let version = look::input(
        w,
        row,
        LayoutStyle::default().w(Sizing::Fixed(80.)),
        "Installation version",
        "",
        32,
    );
    let chosen = w.signal(Arc::<str>::from("kicad-cli"));
    {
        // The selected installation, as the picker granted it: a name, never a path.
        let v = view.clone();
        look::status(w, section, "Local installation", move |w| {
            let _ = w.get(v.tab);
            // A selection moves the session's turn ([`selected`]), so this follows it.
            if let Some(shared) = v.shared(w) {
                let _ = w.get(shared.turn);
            }
            let tool = tool_named(&w.get(chosen));
            let provider = Providers::of(w).get(tool);
            Arc::from(match provider.name {
                Some(name) => format!("{tool} · {name}, granted through the file picker"),
                None => format!("{tool} · none selected"),
            })
        });
    }
    let row = look::wrap_row(w, section);
    {
        // The installation is chosen in the file picker, which grants that one file for reading:
        // the view never takes a typed path or a typed grant.
        let v = view.clone();
        look::button(w, row, "Select local installation", move |w| {
            let tool = tool_named(&w.get(chosen));
            if tool == "native" {
                return v.say(
                    w,
                    "Select a capability that names an external tool first; a bundled evaluator \
                     needs no installation.",
                );
            }
            let stated = look::field_text(w, version);
            Providers::of(w)
                .asked
                .borrow_mut()
                .insert(tool, Some(stated.trim().to_owned()).filter(|v| !v.is_empty()));
            super::pick(w, v.item, super::Ask::Installation(tool));
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Clear local installation", move |w| {
            let tool = tool_named(&w.get(chosen));
            let providers = Providers::of(w);
            providers.set(tool, Provider::default());
            withdraw(w, tool);
            v.say(
                w,
                format!("Cleared the local {tool} selection. Its jobs are unavailable again."),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Verify provider", move |w| {
            let tool = tool_named(&w.get(chosen));
            let stated = look::field_text(w, reference);
            let providers = Providers::of(w);
            let mut provider = providers.get(tool);
            let Some(source) = provider.source.clone() else {
                return v.say(w, format!("Select a local {tool} installation first."));
            };
            if stated.len() != 64 || !stated.chars().all(|c| c.is_ascii_hexdigit()) {
                return v.say(
                    w,
                    "State the reference digest as 64 hexadecimal BLAKE3 characters. A version \
                     string alone earns no approval.",
                );
            }
            provider.reference = Some(stated.to_ascii_lowercase());
            provider.verified = false;
            provider.self_tested = false;
            provider.pins = None;
            provider.digest = None;
            provider.last_test = None;
            providers.set(tool, provider);
            withdraw(w, tool);
            verify(w, &v, tool, &source);
            v.say(
                w,
                format!("Reading the selected {tool} bytes through their grant to compare them."),
            );
        });
    }
    {
        let v = view.clone();
        look::button(w, row, "Run self-test", move |w| {
            let tool = tool_named(&w.get(chosen));
            run_self_test(w, &v, tool);
        });
    }
    let host = look::column(w, section, 2.);
    let keys = view.clone();
    let built = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let _ = w.get(keys.tab);
            let providers = Providers::of(w);
            let mut rows: Vec<String> = KINDS
                .into_iter()
                .map(|kind| {
                    let tool = kind.tool();
                    let state = state(kind, &providers);
                    format!(
                        "{}\u{1f}{} · model {} · outputs {} · {state}",
                        tool.unwrap_or("native"),
                        kind.id(),
                        kind.model(),
                        kind.outputs().join(", ")
                    )
                })
                .collect();
            // The firmware chain's tools (Ailuros 14): selected, verified and self-tested here,
            // run by the Program.
            rows.extend(RUNTIMES.iter().map(|&(tool, serves)| {
                let provider = providers.get(tool);
                format!(
                    "{tool}\u{1f}{serves} · versions {} · rights {} · last self-test {} · {}",
                    versions_of(tool),
                    rights_of(tool),
                    LastTest::words(provider.last_test.as_ref()),
                    providers
                        .admits(tool)
                        .err()
                        .unwrap_or_else(|| "available".into())
                )
            }));
            rows.extend(crate::firmware_tools::TOOLS.iter().map(|(tool, caps)| {
                format!(
                    "{tool}\u{1f}{} · firmware chain · {}",
                    caps.join(", "),
                    providers
                        .admits(*tool)
                        .err()
                        .unwrap_or_else(|| "available".into())
                )
            }));
            rows
        },
        move |w, parent, line| {
            let (tool, shown) = match line.split_once('\u{1f}') {
                Some((tool, shown)) => (tool.to_owned(), shown.to_owned()),
                None => ("native".to_owned(), line.clone()),
            };
            let v = built.clone();
            // Each adapter and its runtime have their own selectable row.
            // The same tool can also serve several different jobs.
            let capability = shown.split(" · ").next().unwrap_or(&shown);
            let name = format!("Select {tool} for {capability}");
            row_button(w, parent, &name, &shown, move |w| {
                w.set(chosen, Arc::from(tool.as_str()));
                v.say(
                    w,
                    format!("Selected {tool} for Select local installation, Verify provider and Run self-test."),
                );
            })
        },
    );
    let v = view.clone();
    look::status(w, section, "Tool availability", move |w| {
        let _ = w.get(v.tab);
        // Selecting, verifying and self-testing move the session's turn, so this follows them.
        if let Some(shared) = v.shared(w) {
            let _ = w.get(shared.turn);
        }
        let tool = tool_named(&w.get(chosen));
        let providers = Providers::of(w);
        let provider = providers.get(tool);
        let compatible: Vec<&'static str> = KINDS
            .into_iter()
            .filter(|k| k.tool() == Some(tool))
            .map(JobKind::id)
            .collect();
        Arc::from(format!(
            "{tool} · serves {} · versions {} · provider {} · verified {} · self-test {} · rights {} · {}",
            match RUNTIMES.iter().find(|(name, _)| *name == tool) {
                _ if !compatible.is_empty() => compatible.join(", "),
                Some((_, serves)) => (*serves).to_owned(),
                None => "no job of this build".to_owned(),
            },
            versions_of(tool),
            if provider.source.is_some() {
                "selected locally"
            } else {
                "not detected"
            },
            provider.verified,
            LastTest::words(provider.last_test.as_ref()),
            rights_of(tool),
            providers
                .admits(tool)
                .err()
                .unwrap_or_else(|| "available for dispatch".to_owned())
        ))
    });
    replay::controls(w, section, view);
    kicad_check(w, section, view);
    super::superseded::controls(w, section, view);
    install_guidance(w, section, view, chosen);
    section
}

/// What each project's last KiCad check said, and the checks still out, by run id: the session
/// they were asked in and the job they froze. A World extension, local to this program.
#[derive(Default)]
struct Checks {
    asked: RefCell<BTreeMap<u64, (Rc<super::Shared>, JobSpec)>>,
    said: RefCell<BTreeMap<lince_ailuros_project::ProjectId, String>>,
    /// The verdict each current KiCad result gave, so a reuse can say it again.
    verdicts: RefCell<BTreeMap<ObjectRef, String>>,
}

impl Checks {
    fn of(w: &mut World) -> Rc<Checks> {
        if let Some(c) = w.ext::<Checks>() {
            return c;
        }
        let checks = Rc::new(Checks::default());
        w.set_ext(checks.clone());
        checks
    }
}

/// `Check with KiCad` and its answer. The one way this job starts: the builder asks.
fn kicad_check(w: &mut World, section: NodeIdx, view: &Rc<Castle>) {
    let row = look::wrap_row(w, section);
    for (label, kind) in [
        ("Check with KiCad", JobKind::KicadNetlist),
        ("Check electrical rules with KiCad", JobKind::KicadErc),
    ] {
        let v = view.clone();
        look::button(w, row, label, move |w| {
            let Some(shared) = v.shared(w) else {
                return v.say(w, "Open or start a project before checking it with KiCad.");
            };
            if shared.running.borrow().is_some() {
                return v.say(w, "Wait for the current job or stop it before starting another.");
            }
            let spec = match check::for_kind(&shared.session.borrow(), kind) {
                Ok(spec) => spec,
                Err(why) => return v.say(w, format!("Not checked: {why}.")),
            };
            // Access is rechecked now, at execution: the runner's report is offered again first. The
            // same sheet and project at the same digests reuse the current result, grant checked.
            let runner = runner(w);
            let started = {
                let mut session = shared.session.borrow_mut();
                session.offer(runner.as_ref());
                session.run_or_reuse(spec.clone(), runner.as_ref())
            };
            let said = match started {
                Ok(Started::Reused(result)) => {
                    let verdict = Checks::of(w).verdicts.borrow().get(&result).cloned();
                    format!(
                        "KiCad check reused, inputs unchanged · {}",
                        verdict.unwrap_or_else(|| format!("the current result {result}"))
                    )
                }
                Ok(Started::Running(running)) => {
                    Checks::of(w)
                        .asked
                        .borrow_mut()
                        .insert(running.id, (shared.clone(), spec));
                    // The run going now, which `Stop work at the selection` and `Stop orphaned work`
                    // end through the runner.
                    *shared.running.borrow_mut() = Some(running);
                    shared.owner.set(Some(v.item));
                    "Checking with KiCad: the staged sheet and project file, frozen by digest, are \
                     checked by the selected kicad-cli in a confined worker."
                        .to_owned()
                }
                Err(e) => format!("Not checked: {e}. Nothing was started."),
            };
            Checks::of(w)
                .said
                .borrow_mut()
                .insert(shared.project.clone(), said.clone());
            shared.changed(w);
            v.say(w, said);
        });
    }
    let v = view.clone();
    look::status(w, section, "KiCad check", move |w| {
        let Some(shared) = v.shared(w) else {
            return Arc::from("no project opened");
        };
        let _ = w.get(shared.turn);
        Arc::from(
            Checks::of(w)
                .said
                .borrow()
                .get(&shared.project)
                .cloned()
                .unwrap_or_else(|| {
                    "not run · press Check with KiCad; opening a project runs no tool".to_owned()
                }),
        )
    });
}

/// A KiCad check's reply, on the Content thread: access rechecked at publication, delivered
/// against the inputs it froze, and compared with exactly those bytes.
fn kicad_landed(w: &mut World, reply: Reply) {
    check::landed(reply.running.id);
    let checks = Checks::of(w);
    let Some((shared, spec)) = checks.asked.borrow_mut().remove(&reply.running.id) else {
        return;
    };
    let finished = shared
        .running
        .borrow()
        .as_ref()
        .is_some_and(|running| running.id == reply.running.id);
    if finished {
        shared.running.borrow_mut().take();
    }
    let runner = runner(w);
    let outcome = reply.outcome.clone();
    let delivered = {
        let mut session = shared.session.borrow_mut();
        session.offer(runner.as_ref());
        session.deliver(reply)
    };
    let said = match (delivered, outcome.refusal()) {
        (Err(e), _) => format!("KiCad's answer was not published: {e}"),
        (Ok(_), Some(why)) => format!("The KiCad check did not complete: {why}"),
        (Ok(Landed::Superseded { result, .. }), None) => {
            super::superseded::kept(w, &shared, &result);
            "KiCad answered a sheet that changed since it was asked: the answer is kept against \
             those inputs and replaces nothing newer. Press Inspect to see what moved, or Check \
             with KiCad again."
                .to_owned()
        }
        (Ok(Landed::Stale { reason }), None) => {
            format!("KiCad's answer was not attached: {reason}")
        }
        (Ok(Landed::Current { result }), None) => {
            let verdict = match outcome
                .outputs()
                .and_then(|outputs| outputs.get(*spec.expect.first()?))
            {
                Some(netlist) => check::verdict(&spec, netlist).unwrap_or_else(|why| {
                    format!("KiCad's report was adopted but could not be interpreted: {why}")
                }),
                None => "KiCad completed but adopted no report".to_owned(),
            };
            checks.verdicts.borrow_mut().insert(result, verdict.clone());
            verdict
        }
    };
    checks.said.borrow_mut().insert(shared.project.clone(), said);
    shared.changed(w);
}

/// Every check holds at its start, or the held ones go: a driven case's `ailuros-hold-run` and
/// `ailuros-release-run`.
pub(crate) fn hold_checks(on: bool) {
    check::hold(on);
}

/// `run` was started again by `Resume stopped work`: a KiCad check is followed to its answer
/// like one `Check with KiCad` started, compared with exactly the bytes it froze. Any other kind
/// is left to the view that runs it. Whether it is followed here.
pub(crate) fn resumed(w: &mut World, shared: &Rc<super::Shared>, run: &Running) -> bool {
    if run.kind == JobKind::Ngspice {
        return replay::resume(w, shared, run);
    }
    if !matches!(run.kind, JobKind::KicadNetlist | JobKind::KicadErc) {
        return false;
    }
    let Some(spec) = check::spec_of(run.id) else {
        return false;
    };
    let checks = Checks::of(w);
    checks
        .asked
        .borrow_mut()
        .insert(run.id, (shared.clone(), spec));
    checks.said.borrow_mut().insert(
        shared.project.clone(),
        "Checking with KiCad again: the stopped check resumed with the inputs it froze.".to_owned(),
    );
    *shared.running.borrow_mut() = Some(run.clone());
    true
}

/// `run` was stopped at the selection: its answer, if one still comes, is followed by nothing,
/// and the KiCad check says how to start it again.
pub(crate) fn stopped(w: &mut World, shared: &Rc<super::Shared>, run: &Running) {
    if run.kind == JobKind::Ngspice {
        replay::stopped(shared,run);
        return;
    }
    if !matches!(run.kind, JobKind::KicadNetlist | JobKind::KicadErc) {
        return;
    }
    let checks = Checks::of(w);
    checks.asked.borrow_mut().remove(&run.id);
    checks.said.borrow_mut().insert(
        shared.project.clone(),
        "KiCad check stopped before it answered · nothing was adopted · Resume stopped work in \
         the Inspector starts it again"
            .to_owned(),
    );
}

/// Install guidance, built **on demand**: these controls exist only while the selected
/// capability is unavailable here *and* this build has a reviewed adapter whose program a
/// builder could install.
///
/// A capability that is available, and every kind the bundled native evaluators serve, builds
/// none of them: a builder who stays in Commodity is never shown a thing to install, because
/// Commodity asks for no external tool. An absent provider stays an unverified comparison, never
/// a failure, so each entry also says what still works without it.
///
/// Nothing here runs a package manager. `Install command` holds the literal line as text for the
/// builder to select, copy and run themselves.
fn install_guidance(w: &mut World, section: NodeIdx, view: &Rc<Castle>, chosen: Signal<Arc<str>>) {
    let host = look::column(w, section, 2.);
    // Read once, when the panel is built: `/etc/os-release` is the distribution's own public
    // description, and an unreadable one is simply an unrecognised system, which shows both
    // recipes rather than guessing one.
    let system = std::fs::read_to_string("/etc/os-release")
        .map(|text| install::detect(&text))
        .unwrap_or(System::Other);
    // Which capability's command the builder asked to see, so selecting another row hides it
    // again. Empty means nothing has been revealed.
    let revealed = w.signal(Arc::<str>::from(""));
    let keys = view.clone();
    look::keyed(
        w,
        host,
        move |w| {
            let _ = w.get(keys.tab);
            let _ = w.get(keys.notice);
            let tool = tool_named(&w.get(chosen));
            let providers = Providers::of(w);
            if providers.admits(tool).is_ok() {
                // Available here: there is nothing to install, so nothing is said.
                return Vec::new();
            }
            match guidance(tool) {
                Some(entry) => vec![entry.capability.to_owned()],
                // The bundled native evaluators, and a kind this build registers no reviewed
                // adapter for: there is nothing truthful to offer, so the view stays silent
                // rather than naming a package that would not be run.
                None => Vec::new(),
            }
        },
        move |w, parent, capability| {
            let column = look::column(w, parent, 2.);
            let Some(entry) = install::install(capability) else {
                return column;
            };
            look::status(w, column, "Install guidance", move |_w| {
                Arc::from(format!(
                    "{} is not available here. Installing it would add: {}. Detected system: \
                     {}.",
                    entry.program,
                    entry.gains,
                    system.label()
                ))
            });
            let row = look::wrap_row(w, column);
            look::button(w, row, "Show install command", move |w| {
                w.set(revealed, Arc::from(entry.capability));
            });
            look::status(w, column, "Install command", move |w| {
                if &*w.get(revealed) != entry.capability {
                    return Arc::from(format!(
                        "Hidden. Show install command writes the line for {} here; Lince never \
                         runs it.",
                        system.label()
                    ));
                }
                Arc::from(command_text(entry, system))
            });
            look::status(w, column, "Without it", move |_w| {
                Arc::from(format!("Without it: {}", entry.without))
            });
            column
        },
    );
}

/// The literal line for the detected system, with its packages and the one thing to know about
/// it. An unrecognised system gets both lines and is told so, rather than being guessed into one.
fn command_text(entry: &'static Install, system: System) -> String {
    match entry.recipe(system) {
        Some(recipe) => format!(
            "{} · copy and run it yourself: {} · packages: {} · {}",
            system.label(),
            recipe.command,
            if recipe.packages.is_empty() {
                "none in the official repositories".to_owned()
            } else {
                recipe.packages.join(", ")
            },
            recipe.note
        ),
        None => format!(
            "The system was not recognised, so both are shown; copy the one for your system and \
             run it yourself. Arch Linux: {} · NixOS: {}",
            entry.arch.command, entry.nixos.command
        ),
    }
}

/// The install guidance for the tool a capability row named, when this build has a reviewed
/// adapter for it.
///
/// `native` is the bundled path and asks for nothing. `fmi` has no reviewed
/// adapter in this build, so there is no program to name: the view says nothing for them rather
/// than inventing one.
fn guidance(tool: &str) -> Option<&'static Install> {
    let capability = match tool {
        "kicad-cli" => "kicad.sch.erc",
        "ipc2581" => "kicad.pcb.ipc2581",
        "ngspice" => "ngspice.batch",
        "iverilog" => "icarus.compile",
        "yosys" => "yosys.synthesize",
        "nextpnr-ice40" => "nextpnr.ice40",
        "icepack" => "icepack.bitstream",
        "openroad" => "openroad.flow",
        "sta" => "opensta.timing",
        "cargo" => "cargo.build",
        _ => return None,
    };
    install::install(capability)
}

/// The self-test of the selected `tool`: the granted `program`, selected for every reviewed
/// adapter that runs a program of that name and retested at the `version` the builder stated.
/// It passes only when the program is there and every such adapter was reviewed against that
/// version. Nothing is executed: running the tool is the confined worker's, never this view's.
fn self_test(tool: &str, program: &Path, version: Option<&str>) -> Result<String, String> {
    let version = version
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or("state the installation's version; an unstated version is never reviewed")?;
    if !program.is_file() {
        return Err(format!("{} is not a file here", program.display()));
    }
    let adapters: Vec<&'static lince_worker::Adapter> = lince_worker::tool::adapters()
        .iter()
        .filter(|adapter| adapter.program == tool)
        .collect();
    if adapters.is_empty() {
        return Err(format!("no reviewed adapter runs a program named {tool}"));
    }
    let mut profile = Profile::empty();
    for adapter in &adapters {
        profile
            .select(adapter.id, program.to_path_buf())
            .map_err(|refused| refused.words())?;
        let reviewed = profile
            .retest(adapter.id, Some(version.to_owned()))
            .is_some_and(|provider| provider.reviewed);
        if !reviewed {
            return Err(format!(
                "{tool} {version} is not a version {} was reviewed against (reviewed: {})",
                adapter.id,
                adapter.reviewed.join(", ")
            ));
        }
    }
    Ok(format!(
        "{tool} {version} passed its self-test for {}",
        adapters
            .iter()
            .map(|adapter| adapter.id)
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// Installation grants are shared across this World. Stop every affected
/// dispatch, including work whose starting view has since been closed.
/// Session::deliver independently rechecks access at publication.
fn withdraw(w: &mut World, tool: &'static str) {
    crate::firmware_tools::withdraw(tool);
    let current = runner(w);
    for shared in super::open_projects(w) {
        let withdrawn = shared.session.borrow_mut().refresh_access(current.as_ref());
        for (run, result) in withdrawn {
            if shared.running.borrow().as_ref() == Some(&run) {
                shared.running.borrow_mut().take();
            }
            stopped(w, &shared, &run);
            let outcome = match result {
                Ok(()) => "stopping the worker".to_owned(),
                Err(why) => format!("the worker could not confirm the stop: {why}"),
            };
            w.notices.push(Arc::from(format!(
                "Access to {} changed, {outcome}. Nothing from this run can be adopted.", run.kind
            )));
        }
        shared.changed(w);
    }
}

/// The file picker granted `source` (named `name`) as the local installation of `tool`: it is
/// selected with the version stated when the picker was asked. A changed selection drops the
/// earlier verification and self-test: trust is not inherited by a different installation.
pub(crate) fn selected(w: &mut World, view: &Rc<Castle>, tool: &'static str, source: &str, name: &str) {
    Providers::of(w).picked(tool, source, name);
    withdraw(w, tool);
    view.say(
        w,
        format!(
            "Selected {name} as the local {tool} installation, granted for reading. It stays local \
             and is never saved with the project. Verify it before it can run anything."
        ),
    );
}

/// `Run self-test`: the stated version is reviewed against the adapters that run `tool`, then,
/// where this build has a known-answer run for it ([`known`]), the granted program is executed
/// confined on that input on a thread of its own and its answer compared. A tool without one is
/// reviewed only, and the result says so.
fn run_self_test(w: &mut World, view: &Rc<Castle>, tool: &'static str) {
    let providers = Providers::of(w);
    let provider = providers.get(tool);
    if !provider.verified {
        return view.say(
            w,
            format!(
                "Verify the {tool} installation against a reference first. A self-test on \
                 an unverified binary proves nothing."
            ),
        );
    }
    let Some(source) = provider.source.clone() else {
        return view.say(w, format!("Select a local {tool} installation first."));
    };
    let reviewed = experiment_worker::program_of(w, &source).and_then(|program| {
        self_test(tool, &program, provider.version.as_deref()).map(|words| (program, words))
    });
    let (program, reviewed) = match reviewed {
        Ok(found) => found,
        Err(why) => return tested(w, view, tool, &source, Err(why)),
    };
    let Some(input) = known::input_of(tool) else {
        // A version review alone proves nothing about the program: no pass without a run.
        let why = format!(
            "{reviewed}, but this build has no known-answer run for {tool}, so it cannot pass"
        );
        return tested(w, view, tool, &source, Err(why));
    };
    let Some(shim) = w
        .ext::<experiment_worker::ConfiningShim>()
        .map(|shim| shim.0.clone())
    else {
        let why = "this build does not answer the confining shim's `bounded-tool`, so the \
                   self-test cannot run the program confined"
            .to_owned();
        return tested(w, view, tool, &source, Err(why));
    };
    let resolve = |w: &World, provider: &Provider| -> Result<known::Program, String> {
        let source = provider.source.as_deref().ok_or("not selected")?;
        Ok(known::Program {
            path: experiment_worker::program_of(w, source)?,
            version: provider.version.clone().unwrap_or_default(),
        })
    };
    let mut programs = vec![(program.clone(), provider.digest.clone().unwrap_or_default())];
    let mut companion = None;
    let mine = known::Program {
        path: program,
        version: provider.version.clone().unwrap_or_default(),
    };
    // Every program the run needs, resolved here, on the Content thread, from its grant.
    let run = match tool {
        "ngspice" => known::Known::Ngspice(mine),
        "yosys" => known::Known::Yosys(mine),
        "nextpnr-ice40" => known::Known::Route(mine),
        "icepack" => known::Known::Pack(mine),
        "openroad" => known::Known::Openroad(mine),
        "sta" => known::Known::Sta(mine),
        // Icarus is two programs: its self-test runs the selected iverilog and the selected vvp.
        "iverilog" | "vvp" => {
            let name = if tool == "iverilog" { "vvp" } else { "iverilog" };
            let theirs = providers.get(name);
            if !theirs.verified {
                let why = format!(
                    "select and verify {name} as well: Icarus is two programs, and its self-test \
                     compiles with iverilog and runs the result with vvp"
                );
                return tested(w, view, tool, &source, Err(why));
            }
            let other = match resolve(&*w, &theirs) {
                Ok(program) => program,
                Err(why) => return tested(w, view, tool, &source, Err(why)),
            };
            programs.push((other.path.clone(), theirs.digest.clone().unwrap_or_default()));
            companion = Some((name, theirs));
            if tool == "iverilog" {
                known::Known::Icarus {
                    iverilog: mine,
                    vvp: other,
                }
            } else {
                known::Known::Icarus {
                    iverilog: other,
                    vvp: mine,
                }
            }
        }
        "kicad-cli" => match known::divider_sources() {
            Ok((sheet, project)) => known::Known::Kicad {
                program: mine,
                sheet,
                project,
            },
            Err(why) => return tested(w, view, tool, &source, Err(why)),
        },
        "cargo" => known::Known::Cargo(mine),
        "espflash" => known::Known::Espflash(mine),
        "esptool" => known::Known::Esptool(mine),
        _ => {
            let why = format!("this build has no known-answer run for {tool}");
            return tested(w, view, tool, &source, Err(why));
        }
    };
    view.say(
        w,
        format!("Running the {tool} self-test confined: {input}…"),
    );
    let (poster, item, answered) = (w.poster(), view.item, source.clone());
    let started = std::thread::Builder::new()
        .name("tool-self-test".into())
        .spawn(move || {
            let result = (|| -> Result<_, String> {
                let pins = programs.iter()
                    .map(|(path, expected)| Pins::capture(path, expected))
                    .collect::<Result<Vec<_>, _>>()?;
                let answer = run.run(&shim)?;
                for ((path, _), fingerprints) in programs.iter().zip(&pins) {
                    fingerprints.verify(path)?;
                }
                Ok((format!("{reviewed}, and {answer}"), pins[0].clone()))
            })();
            poster.post(move |w: &mut World| {
                if let Some(view) = super::view_of(w, item) {
                    let services = Providers::of(w);
                    if services.get(tool) != provider
                        || companion.is_some_and(|(name, before)| services.get(name) != before)
                    {
                        return view.say(w, "The selection changed. Run the self-test again.");
                    }
                    let result = result.map(|(message, pins)| {
                        let mut current = services.get(tool);
                        current.pins = Some(pins);
                        services.set(tool, current);
                        message
                    });
                    tested(w, &view, tool, &answered, result);
                }
            });
        });
    if let Err(e) = started {
        tested(
            w,
            view,
            tool,
            &source,
            Err(format!("the self-test could not start its thread: {e}")),
        );
    }
}

/// A self-test of the selection `source` of `tool` ended: its result is recorded with the time,
/// and the tool is admitted only when it passed. A result for a selection that changed while it
/// ran is dropped.
fn tested(
    w: &mut World,
    view: &Rc<Castle>,
    tool: &'static str,
    source: &str,
    result: Result<String, String>,
) {
    let providers = Providers::of(w);
    let mut provider = providers.get(tool);
    if provider.source.as_deref() != Some(source) {
        return view.say(
            w,
            format!(
                "The {tool} selection changed while its self-test ran; nothing was recorded. Run \
                 it again."
            ),
        );
    }
    provider.self_tested = result.is_ok();
    provider.last_test = Some(LastTest {
        at: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        passed: result.is_ok(),
        detail: match &result {
            Ok(words) | Err(words) => words.clone(),
        },
    });
    let version = provider.version.clone();
    let pins = provider.pins.clone();
    providers.set(tool, provider);
    if result.is_ok() {
        crate::firmware_tools::admit(tool, source, version.as_deref(), pins);
        for shared in super::open_projects(w) {
            shared.changed(w);
        }
    } else {
        withdraw(w, tool);
    }
    view.say(
        w,
        match result {
            Ok(passed) => format!(
                "{passed}. Its jobs may be dispatched against immutable staged inputs now; \
                 upgrading the installation clears this."
            ),
            Err(why) => format!("The {tool} self-test failed: {why}"),
        },
    );
}

/// The tool a capability row named, as a static name the registry is keyed by.
fn tool_named(text: &str) -> &'static str {
    KINDS
        .into_iter()
        .filter_map(JobKind::tool)
        .chain(crate::firmware_tools::TOOLS.iter().map(|(t, _)| *t))
        .chain(RUNTIMES.iter().map(|(t, _)| *t))
        .find(|t| *t == text)
        .unwrap_or("native")
}

/// Reads the selected installation's bytes through its grant and compares their digest with the
/// reference. Nothing is executed.
fn verify(w: &mut World, view: &Rc<Castle>, tool: &'static str, source: &str) {
    let before = Providers::of(w).get(tool);
    if before.source.as_deref() != Some(source) {
        return view.say(w, "The selection changed. Verify the selected file again.");
    }
    let id = w.fetch(source, 256 * 1024 * 1024);
    let root = w.rt.root();
    let done = Cell::new(false);
    let item = view.item;
    w.within(root, move |w| {
        w.effect(move |w| {
            if done.get() {
                return;
            }
            let Some(got) = w.fetched(id) else { return };
            done.set(true);
            let before = before.clone();
            w.untrack(move |w| {
                let Some(view) = super::view_of(w, item) else {
                    return;
                };
                let providers = Providers::of(w);
                let mut provider = providers.get(tool);
                if provider != before {
                    return view.say(w, "The selection changed. Verify the selected file again.");
                }
                provider.self_tested = false;
                provider.pins = None;
                provider.last_test = None;
                match got {
                    Ok(bytes) => {
                        let digest = digest_of(&bytes);
                        let agreed = provider.reference.as_deref() == Some(digest.as_str());
                        provider.digest = Some(digest.clone());
                        provider.verified = agreed;
                        provider.self_tested = false;
                        providers.set(tool, provider);
                        withdraw(w, tool);
                        view.say(
                            w,
                            if agreed {
                                format!(
                                    "The selected {tool} bytes match the stated reference \
                                     ({digest}). Run its self-test before dispatching a job."
                                )
                            } else {
                                format!(
                                    "The selected {tool} bytes are {digest}, which is not the \
                                     stated reference. Its jobs stay unavailable."
                                )
                            },
                        );
                    }
                    Err(why) => {
                        provider.verified = false;
                        providers.set(tool, provider);
                        withdraw(w, tool);
                        view.say(
                            w,
                            format!("The {tool} installation could not be read: {why}"),
                        );
                    }
                }
            });
        });
    });
}

/// The digest of an installation's bytes: BLAKE3, 64 hexadecimal characters, as this program
/// hashes local bytes elsewhere. It identifies the binary a builder selected; it establishes
/// nothing about its publisher, which needs separate evidence.
fn digest_of(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Authoring, "Keep device access outside simulation and compilation workers": no reviewed
    /// worker invocation can reach a device. Each may read and execute only the loader and its
    /// declared runtime paths, and none of those is a device node, a device's sysfs or udev entry
    /// or a bus, `/dev/null` (empty, read only) excepted. No argument is a free path, so no port
    /// can be named: every argument is a fixed word, a staged input, a declared output or a
    /// choice from a closed set, and no fixed word or choice names a port or a device. Installing
    /// an image on a device is Karma's own action, outside every worker.
    #[test]
    fn no_worker_invocation_can_reach_a_device() {
        use lince_worker::tool::{Arg, adapters, declared_readable};
        let reaches_a_device = |path: &str| {
            (path.starts_with("/dev") && path != "/dev/null")
                || path.starts_with("/sys")
                || path.starts_with("/run/udev")
                || path.starts_with("/proc/bus")
        };
        // The words esptool and espflash take to reach a board, and any device node.
        let names_a_device = |word: &str| {
            let word = word.to_ascii_lowercase();
            word.starts_with("/dev")
                || word.starts_with("--port")
                || word.starts_with("--baud")
                || word.contains("tty")
                || ["flash", "write-flash", "write_flash", "monitor", "board-info"]
                    .contains(&word.as_str())
        };
        assert!(!adapters().is_empty());
        for adapter in adapters() {
            for path in declared_readable(adapter) {
                assert!(!reaches_a_device(path), "{} may read {path}", adapter.id);
            }
            for arg in adapter.arguments {
                match arg {
                    Arg::Word(word) => {
                        assert!(!names_a_device(word), "{} passes {word}", adapter.id);
                    }
                    Arg::Choice { name, allowed } => {
                        for word in allowed.iter().chain(std::iter::once(name)) {
                            assert!(!names_a_device(word), "{} offers {word}", adapter.id);
                        }
                    }
                    Arg::Input(_) | Arg::Output(_) => {}
                }
            }
        }
        // The rule above is a real rule: it refuses a port and a device node.
        assert!(names_a_device("--port") && reaches_a_device("/dev/ttyACM0"));
    }

    /// The Tools rows tell the truth about the bundled evaluator: the three circuit kinds the
    /// Castle solves are bundled, the native kinds it has no evaluator for say so, and an external
    /// kind names its tool and why it is unavailable.
    #[test]
    fn the_tools_rows_name_only_what_the_bundled_evaluator_answers() {
        let providers = Providers::default();
        for kind in KINDS {
            let row = state(kind, &providers);
            match kind {
                JobKind::NativeDc | JobKind::NativeTransient | JobKind::NativeBench => {
                    assert_eq!(row, "bundled with Lince · native · self-test not required")
                }
                JobKind::Mesh
                | JobKind::SteadyHeat
                | JobKind::TransientHeat
                | JobKind::Elasticity
                | JobKind::Motion => {
                    assert!(kind.native() && kind.tool().is_none(), "{kind}");
                    assert_eq!(
                        row,
                        format!(
                            "no provider · the bundled evaluator does not answer {} yet",
                            kind.model()
                        )
                    );
                }
                _ => {
                    let tool = kind.tool().expect("an external kind names its tool");
                    assert!(row.starts_with(&format!("{tool} · versions ")), "{row}");
                    assert!(row.contains(" · provider not detected · "), "{row}");
                    assert!(row.contains(" · last self-test never run · "), "{row}");
                    assert!(
                        row.ends_with(&format!("no local {tool} installation has been selected here")),
                        "{row}"
                    );
                }
            }
        }
        // The composed runner reports the same: a native kind without an evaluator here is
        // unavailable with the reason the row shows, never available because it needs no tool.
        let composed = Composed {
            selected: BTreeMap::new(),
            providers: Rc::new(Providers::default()),
            poster: None,
            ngspice: Err("no local ngspice installation has been selected here".to_owned()),
            kicad: Err("no local kicad-cli installation has been selected here".to_owned()),
            cargo: Err("no local cargo installation has been selected here".to_owned()),
        };
        for capability in composed.capabilities() {
            let kind = KINDS
                .into_iter()
                .find(|k| k.id() == capability.id)
                .expect("a capability of a known kind");
            assert_eq!(capability.available, bundled(kind), "{}", capability.id);
            if kind.native() && !bundled(kind) {
                assert_eq!(capability.reason, Some(unanswered(kind)));
            }
        }
    }

    /// Each row states the compatible versions and the rights review from the reviewed adapters,
    /// and the last self-test with its time and result.
    #[test]
    fn a_row_states_versions_rights_and_the_last_self_test_with_its_time() {
        assert_eq!(versions_of("ngspice"), "44, 44.2, 45, 45.2");
        assert_eq!(versions_of("vvp"), "12.0, 13.0");
        assert_eq!(versions_of("yosys"), "0.52, 0.62");
        assert_eq!(versions_of("nextpnr-ice40"), "0.8, 0.10");
        assert_eq!(versions_of("icepack"), "f31c39cc2eadd0ab7f29f34becba1348ae9f8721");
        assert!(rights_of("iverilog").starts_with("GPL-2.0-or-later, redistribution "));
        assert_eq!(rights_of("fmi"), "not reviewed");
        assert_eq!(LastTest::words(None), "never run");
        let failed = LastTest {
            at: "2026-12-18 10:00:00".into(),
            passed: false,
            detail: "ngspice answered v(mid) = 4 V where 5 V is known".into(),
        };
        assert_eq!(
            LastTest::words(Some(&failed)),
            "failed at 2026-12-18 10:00:00: ngspice answered v(mid) = 4 V where 5 V is known"
        );
        let providers = Providers::default();
        providers.set(
            "ngspice",
            Provider {
                source: Some("grant".into()),
                verified: true,
                last_test: Some(failed),
                ..Provider::default()
            },
        );
        let row = state(JobKind::Ngspice, &providers);
        assert!(row.contains(" · versions 44, 44.2, 45, 45.2 · "), "{row}");
        assert!(row.contains(" · last self-test failed at 2026-12-18 10:00:00: "), "{row}");
        assert!(row.ends_with("has not passed its self-test since it changed"), "{row}");
        assert_eq!(tool_named("vvp"), "vvp", "the Icarus runtime is selectable");
        assert_eq!(tool_named("esptool"), "esptool", "esptool is selectable");
        // Every external tool this view offers has a known-answer run: none passes on a review.
        for tool in KINDS
            .into_iter()
            .filter_map(JobKind::tool)
            .chain(crate::firmware_tools::TOOLS.iter().map(|(t, _)| *t))
            .chain(RUNTIMES.iter().map(|(t, _)| *t))
            .filter(|t| lince_worker::tool::adapters().iter().any(|a| a.program == *t))
        {
            assert!(known::input_of(tool).is_some(), "{tool} has no known-answer run");
        }
    }

    /// A picked installation is the grant the picker minted, with the version stated when it was
    /// asked; it replaces the earlier one whole, so a verification and a self-test are never
    /// inherited, and the tool stays unavailable until both are done again.
    #[test]
    fn a_picked_installation_is_a_grant_that_starts_unverified() {
        let providers = Providers::default();
        providers.asked.borrow_mut().insert("ngspice", Some("45.2".to_owned()));
        providers.picked("ngspice", "grant:one", "ngspice");
        let picked = providers.get("ngspice");
        assert_eq!(picked.source.as_deref(), Some("grant:one"));
        assert_eq!(picked.name.as_deref(), Some("ngspice"));
        assert_eq!(picked.version.as_deref(), Some("45.2"));
        assert!(providers.asked.borrow().is_empty(), "the stated version is taken once");
        assert!(
            providers.admits("ngspice").unwrap_err().contains("not been verified"),
            "a selection alone admits nothing"
        );
        let mut trusted = picked;
        trusted.verified = true;
        trusted.self_tested = true;
        trusted.digest = Some("ab".repeat(32));
        providers.set("ngspice", trusted);
        assert!(providers.admits("ngspice").is_ok());
        // Another installation picked: nothing of the earlier trust carries over.
        providers.picked("ngspice", "grant:two", "ngspice");
        let again = providers.get("ngspice");
        assert_eq!(again.source.as_deref(), Some("grant:two"));
        assert!(!again.verified && !again.self_tested && again.digest.is_none());
        assert_eq!(again.version, None, "no version was stated for this pick");
        assert!(providers.admits("ngspice").is_err());
    }

    /// The self-test passes only for a program that is there, at a version every adapter running
    /// it was reviewed against; each other case fails with its reason.
    #[test]
    fn the_self_test_retests_the_granted_program_at_its_stated_version() {
        let dir = tempfile::tempdir().expect("a folder");
        let ngspice = dir.path().join("ngspice");
        std::fs::write(&ngspice, b"stand-in bytes; never executed").expect("written");
        let passed = self_test("ngspice", &ngspice, Some("44.2")).expect("44.2 is reviewed");
        assert!(passed.contains("ngspice.batch"), "{passed}");
        let unreviewed = self_test("ngspice", &ngspice, Some("43")).expect_err("43 is not");
        assert!(unreviewed.contains("not a version"), "{unreviewed}");
        assert!(self_test("ngspice", &ngspice, None).is_err(), "an unstated version");
        assert!(
            self_test("ngspice", &dir.path().join("absent/ngspice"), Some("44.2")).is_err(),
            "a program that is not there"
        );
        let wrong = dir.path().join("sh");
        std::fs::write(&wrong, b"x").expect("written");
        assert!(self_test("ngspice", &wrong, Some("44.2")).is_err(), "another program's name");
        assert!(self_test("native", &ngspice, Some("44.2")).is_err(), "no adapter runs it");
    }
}

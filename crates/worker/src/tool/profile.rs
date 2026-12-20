//! Tool discovery, self-test and trust: what a Tools view shows for each requested capability.
//!
//! **Discovery never searches `PATH` on its own.** There is no scan, no probe of well-known
//! folders and no environment variable that selects a tool. The builder selects an installation
//! with [`Profile::select`], which is the only way a path enters a profile. A capability with no
//! selected installation is simply unavailable, with that as its reason.
//!
//! **A path and a trust decision stay local.** [`Profile`], [`Provider`] and [`SelfTest`] are
//! deliberately not serialisable: nothing here can travel in a project, and a recipient's
//! profile is their own. A project records *which capability* a result needed and *which
//! version* answered, never where the executable was.
//!
//! **A version change clears the self-test.** [`Profile::retest`] after an upgrade drops the
//! previous result rather than inheriting it: the evidence belonged to the version that produced
//! it. A provider whose version is not among its adapter's reviewed versions is not available at
//! all, and [`crate::tool::run`] refuses it as [`Refused::UnreviewedVersion`].
//!
//! **Native work is distinguished from an external provider.** The Record asks for the required
//! native functionality to be packaged with Lince. [`native`] and [`native_for`] say which
//! capabilities registered Rust methods ([`crate::child::Method`]) already serve, so the Tools
//! view can show that a design is checkable with nothing installed and that an external provider
//! only ever adds an *independent* comparison.

mod pins;
pub use pins::Pins;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::tool::{Adapter, Refused, Rights, adapter, adapters};

/// The capabilities Lince serves with its own registered Rust methods: no external provider to
/// select, no rights review, nothing to discover. Each is the native counterpart of an external
/// comparison, never a substitute for one: an independent check is independent because a
/// different implementation produced it.
pub const NATIVE: [(&str, &str); 6] = [
    ("lince.sch.erc", "kicad.sch.erc"),
    ("lince.sch.netlist", "kicad.sch.netlist"),
    ("lince.pcb.drc", "kicad.pcb.drc"),
    ("lince.circuit.operating-point", "ngspice.batch"),
    ("lince.logic.simulate", "icarus.simulate"),
    ("lince.firmware.rv32i", "cargo.build"),
];

/// Whether `id` is served by a registered Rust method packaged with Lince.
pub fn native(id: &str) -> bool {
    NATIVE.iter().any(|(mine, _)| *mine == id)
}

/// The bundled native capability that answers the same question as the external `id`, when there
/// is one. A Tools view shows it beside an unavailable external provider: the design stays
/// checkable, only the independent comparison is missing.
pub fn native_for(id: &str) -> Option<&'static str> {
    NATIVE
        .iter()
        .find(|(_, external)| *external == id)
        .map(|(mine, _)| *mine)
}

/// A local provider for one capability: where it was found, what version it reports, and when it
/// last passed its own self-test. The path and the trust decision stay local and never travel in
/// a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub path: PathBuf,
    pub version: Option<String>,
    /// Whether `version` is among the adapter's reviewed versions.
    pub reviewed: bool,
    pub self_tested: Option<SelfTest>,
    pub pins: Option<Pins>,
    pub rights: Rights,
}

/// The result of verifying an installation against a reference the adapter names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelfTest {
    pub passed: bool,
    /// What it was verified against, e.g. "the divider sheet's three nets".
    pub reference: &'static str,
    pub detail: String,
}

/// Every installation this machine has selected, by capability.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Profile {
    providers: BTreeMap<&'static str, Provider>,
}

impl Profile {
    pub fn empty() -> Profile {
        Profile {
            providers: BTreeMap::new(),
        }
    }

    /// Record an explicitly selected local installation. Discovery never searches `PATH` on its
    /// own: the builder selects the installation.
    ///
    /// Refuses a capability with no adapter, a path whose basename is not the adapter's program,
    /// and a symlink that leaves its own directory — a `kicad-cli` that is a link to a sibling
    /// `kicad-cli-10.0` is an ordinary installation, while one pointing at `/usr/bin/sh` or
    /// `../elsewhere` is a different program wearing the name. A path that does not exist is
    /// recorded, so the Tools view can say the selected installation is absent rather than
    /// forgetting the selection.
    pub fn select(&mut self, id: &'static str, path: PathBuf) -> Result<&Provider, Refused> {
        let adapter = adapter(id).ok_or_else(|| Refused::Argument {
            name: "capability".into(),
            value: id.into(),
        })?;
        let basename = path.file_name().and_then(|name| name.to_str());
        if basename != Some(adapter.program) {
            return Err(Refused::Argument {
                name: "program".into(),
                value: format!(
                    "{}: {} expects a file named {:?}",
                    path.display(),
                    adapter.id,
                    adapter.program
                ),
            });
        }
        if let Ok(meta) = fs::symlink_metadata(&path)
            && meta.file_type().is_symlink()
        {
            let target = fs::read_link(&path).map_err(|e| Refused::Argument {
                name: "program".into(),
                value: format!("{}: its link could not be read: {e}", path.display()),
            })?;
            if !inside_its_directory(&target) {
                return Err(Refused::Argument {
                    name: "program".into(),
                    value: format!(
                        "{} is a link to {}, which leaves its directory",
                        path.display(),
                        target.display()
                    ),
                });
            }
        }
        let provider = Provider {
            id: adapter.id,
            path,
            version: None,
            reviewed: false,
            self_tested: None,
            pins: None,
            rights: adapter.rights,
        };
        self.providers.insert(adapter.id, provider);
        Ok(self
            .providers
            .get(adapter.id)
            .expect("the selection just recorded"))
    }

    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.get(id)
    }

    /// Forget a selection. The capability becomes unavailable again; nothing already adopted
    /// changes.
    pub fn release(&mut self, id: &str) -> Option<Provider> {
        self.providers.remove(id)
    }

    /// Every requested capability, its compatible versions, the detected provider, the rights
    /// review, the last self-test and the reason it is unavailable. This is what the Tools view
    /// shows.
    ///
    /// Each row also answers for the two capability-level grants —
    /// [`Capability::runs_what_it_writes`] and [`Capability::needs_network`] — read from the
    /// registry by capability, so a reader of the Tools view sees both in the same place and
    /// neither can be claimed by a row built elsewhere.
    pub fn report(&self) -> Vec<Capability> {
        adapters()
            .iter()
            .map(|adapter| self.capability(adapter))
            .collect()
    }

    fn capability(&self, adapter: &'static Adapter) -> Capability {
        let provider = self.providers.get(adapter.id);
        let unavailable = match provider {
            None => Some(format!(
                "no local installation of {} is selected{}",
                adapter.program,
                match native_for(adapter.id) {
                    Some(mine) => format!("; {mine} answers natively, without the comparison"),
                    None => String::new(),
                }
            )),
            // The reason never carries the path: a row may be shown, printed or sent on, and
            // where an executable sits is this machine's business. The path stays in
            // `Capability::provider`, which a travelling report drops.
            Some(found) if !found.path.is_file() => Some(format!(
                "the selected {} is not present any more",
                adapter.program
            )),
            Some(found) if !found.reviewed => Some(match &found.version {
                Some(version) => format!(
                    "it reports {version}, which is not among the reviewed versions ({})",
                    adapter.reviewed.join(", ")
                ),
                None => "it has not reported a version, so it has not been verified".into(),
            }),
            Some(found) if !found.self_tested.as_ref().is_some_and(|test| test.passed) => {
                Some("its self-test has not passed since the last change".into())
            }
            Some(_) => None,
        };
        Capability {
            id: adapter.id,
            versions: adapter.reviewed,
            provider: provider.map(|found| found.path.clone()),
            version: provider.and_then(|found| found.version.clone()),
            rights: adapter.rights,
            self_tested: provider.and_then(|found| found.self_tested.clone()),
            available: unavailable.is_none(),
            unavailable,
        }
    }

    /// Re-run the self-test after an upgrade; a changed version clears the previous result rather
    /// than inheriting it. The returned provider is the one to test again: recording the new
    /// result is [`Profile::record_self_test`].
    pub fn retest(&mut self, id: &str, version: Option<String>) -> Option<&Provider> {
        let adapter = adapter(id)?;
        let reviewed = version
            .as_deref()
            .is_some_and(|given| adapter.reviewed.contains(&given));
        let provider = self.providers.get_mut(adapter.id)?;
        if provider.version != version {
            provider.self_tested = None;
            provider.pins = None;
        }
        provider.version = version;
        provider.reviewed = reviewed;
        Some(&*provider)
    }

    /// Attach the local fingerprints taken during the explicit self-test.
    pub fn pin(&mut self, id: &str, pins: Pins) -> Option<&Provider> {
        let provider = self.providers.get_mut(id)?;
        provider.pins = Some(pins);
        Some(provider)
    }

    /// Record what verifying this installation against its reference found.
    pub fn record_self_test(&mut self, id: &str, test: SelfTest) -> Option<&Provider> {
        let provider = self.providers.get_mut(id)?;
        provider.self_tested = Some(test);
        Some(&*provider)
    }
}

/// Whether a symlink target stays in the directory the link itself is in: one plain component,
/// not absolute, no `..`.
fn inside_its_directory(target: &Path) -> bool {
    let mut components = target.components();
    let first = components.next();
    components.next().is_none() && matches!(first, Some(Component::Normal(_)))
}

/// One row of the Tools view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capability {
    pub id: &'static str,
    pub versions: &'static [&'static str],
    pub provider: Option<PathBuf>,
    pub version: Option<String>,
    pub rights: Rights,
    pub self_tested: Option<SelfTest>,
    pub available: bool,
    pub unavailable: Option<String>,
}

impl Capability {
    /// Whether this tool compiles a program into its staging folder and then runs it
    /// ([`Adapter::runs_what_it_writes`]), one of the two capability-level grants that differ
    /// between reviewed tools: such a job's staging tree is executable as well as writable.
    /// Everything else about the confinement is identical — no network, the same ceilings, and no
    /// path outside the job's own disposable folder and its declared read-only inputs.
    ///
    /// Read from the registry by capability, not stored on the row, so that a row built by hand
    /// elsewhere cannot claim the grant: the answer is the adapter's declaration or nothing.
    pub fn runs_what_it_writes(&self) -> bool {
        crate::tool::RUNS_WHAT_IT_WRITES.contains(&self.id)
    }

    /// Whether this tool may reach a network ([`Adapter::needs_network`]), the other of the two
    /// capability-level grants: such a job keeps this program's network namespace instead of one
    /// with no interfaces, **and** its system-call filter admits `socket`, `connect` and `bind`
    /// ([`crate::seccomp::NETWORK_CALLS`]). Both sides are that one capability's declaration, and
    /// every other refusal of the filter stands for it too.
    ///
    /// Everything else about the confinement is identical — the same ceilings, the same staging
    /// tree it alone may write, the declared read-only paths, no `$HOME` and no credential.
    ///
    /// Read from the registry by capability, like [`Capability::runs_what_it_writes`] and for the
    /// same reason: a row built by hand elsewhere cannot claim a grant the adapter did not
    /// declare.
    pub fn needs_network(&self) -> bool {
        crate::tool::NEEDS_NETWORK.contains(&self.id)
    }

    /// The row in one line, without the path: a report that leaves a machine never names where
    /// an executable was. Both declared grants are named here, so the Tools view shows a reader
    /// the executable staging tree and the reachable network in the same place.
    pub fn words(&self) -> String {
        let state = match &self.unavailable {
            None => format!("available ({})", self.version.as_deref().unwrap_or("?")),
            Some(why) => format!("unavailable: {why}"),
        };
        format!(
            "{} · reviewed for {} · {} · {state}{}{}",
            self.id,
            self.versions.join(", "),
            self.rights.licence,
            if self.runs_what_it_writes() {
                " · runs what it writes: its staging folder is executable"
            } else {
                ""
            },
            if self.needs_network() {
                " · reaches the network: its namespace has interfaces and its filter admits \
                 sockets"
            } else {
                ""
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_native_capability_is_distinguished_from_an_external_provider() {
        assert!(native("lince.sch.netlist"));
        assert!(!native("kicad.sch.netlist"));
        assert_eq!(native_for("kicad.sch.netlist"), Some("lince.sch.netlist"));
        assert_eq!(native_for("openroad.flow"), None);
        for (mine, external) in NATIVE {
            assert!(!native(external), "{external} is the external capability");
            assert!(
                adapter(external).is_some(),
                "{external} must be a registered adapter"
            );
            assert!(adapter(mine).is_none(), "{mine} needs no adapter");
        }
    }

    #[test]
    fn every_capability_reports_a_reason_before_anything_is_selected() {
        let profile = Profile::empty();
        let report = profile.report();
        assert_eq!(report.len(), adapters().len());
        for row in &report {
            assert!(!row.available, "{} cannot be available unselected", row.id);
            assert!(row.unavailable.is_some());
            assert!(row.provider.is_none());
            assert!(row.words().contains(row.rights.licence));
        }
    }

    #[test]
    fn the_tools_view_names_the_one_capability_that_runs_what_it_writes() {
        let report = Profile::empty().report();
        let declaring: Vec<&str> = report
            .iter()
            .filter(|row| row.runs_what_it_writes())
            .map(|row| row.id)
            .collect();
        assert_eq!(
            declaring,
            ["cargo.build", "cargo.test"],
            "a reader sees exactly the two Cargo jobs that compile and run"
        );
        for row in &report {
            let named = row.words().contains("runs what it writes");
            assert_eq!(
                named,
                row.runs_what_it_writes(),
                "{}: the row must say it, and only when it is true",
                row.id
            );
        }
    }

    #[test]
    fn the_tools_view_names_the_one_capability_that_reaches_the_network() {
        let report = Profile::empty().report();
        let declaring: Vec<&str> = report
            .iter()
            .filter(|row| row.needs_network())
            .map(|row| row.id)
            .collect();
        assert_eq!(declaring, ["cargo.vendor"], "a reader sees exactly one");
        for row in &report {
            let named = row.words().contains("reaches the network");
            assert_eq!(
                named,
                row.needs_network(),
                "{}: the row must say it, and only when it is true",
                row.id
            );
        }
    }

    /// Both grants are reported by the same kind of row, in the same words, and no capability
    /// holds both: a reviewer reading the Tools view sees each grant once, beside the tool that
    /// declared it.
    #[test]
    fn the_tools_view_reports_both_grants_and_exactly_one_capability_reports_each() {
        let report = Profile::empty().report();
        let compiling: Vec<&str> = report
            .iter()
            .filter(|row| row.runs_what_it_writes())
            .map(|row| row.id)
            .collect();
        let reaching: Vec<&str> = report
            .iter()
            .filter(|row| row.needs_network())
            .map(|row| row.id)
            .collect();
        assert_eq!(compiling, ["cargo.build", "cargo.test"]);
        assert_eq!(reaching, ["cargo.vendor"]);
        for row in &report {
            assert!(
                !(row.runs_what_it_writes() && row.needs_network()),
                "{}: a fetch compiles nothing and a build has no network",
                row.id
            );
            // A row that declares neither says nothing about either, and one that declares a
            // grant says that one and not the other.
            let words = row.words();
            assert_eq!(
                words.contains("runs what it writes"),
                row.runs_what_it_writes()
            );
            assert_eq!(words.contains("reaches the network"), row.needs_network());
        }
    }
}

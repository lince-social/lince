mod pins;
pub use pins::Pins;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::tool::{Adapter, Refused, Rights, adapter, adapters};

pub const NATIVE: [(&str, &str); 6] = [
    ("lince.sch.erc", "kicad.sch.erc"),
    ("lince.sch.netlist", "kicad.sch.netlist"),
    ("lince.pcb.drc", "kicad.pcb.drc"),
    ("lince.circuit.operating-point", "ngspice.batch"),
    ("lince.logic.simulate", "icarus.simulate"),
    ("lince.firmware.rv32i", "cargo.build"),
];

pub fn native(id: &str) -> bool {
    NATIVE.iter().any(|(mine, _)| *mine == id)
}

pub fn native_for(id: &str) -> Option<&'static str> {
    NATIVE
        .iter()
        .find(|(_, external)| *external == id)
        .map(|(mine, _)| *mine)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub path: PathBuf,
    pub version: Option<String>,
    pub reviewed: bool,
    pub self_tested: Option<SelfTest>,
    pub pins: Option<Pins>,
    pub rights: Rights,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelfTest {
    pub passed: bool,
    pub reference: &'static str,
    pub detail: String,
}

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

    pub fn release(&mut self, id: &str) -> Option<Provider> {
        self.providers.remove(id)
    }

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

    pub fn pin(&mut self, id: &str, pins: Pins) -> Option<&Provider> {
        let provider = self.providers.get_mut(id)?;
        provider.pins = Some(pins);
        Some(provider)
    }

    pub fn record_self_test(&mut self, id: &str, test: SelfTest) -> Option<&Provider> {
        let provider = self.providers.get_mut(id)?;
        provider.self_tested = Some(test);
        Some(&*provider)
    }
}

fn inside_its_directory(target: &Path) -> bool {
    let mut components = target.components();
    let first = components.next();
    components.next().is_none() && matches!(first, Some(Component::Normal(_)))
}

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
    pub fn runs_what_it_writes(&self) -> bool {
        crate::tool::RUNS_WHAT_IT_WRITES.contains(&self.id)
    }

    pub fn needs_network(&self) -> bool {
        crate::tool::NEEDS_NETWORK.contains(&self.id)
    }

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
            let words = row.words();
            assert_eq!(
                words.contains("runs what it writes"),
                row.runs_what_it_writes()
            );
            assert_eq!(words.contains("reaches the network"), row.needs_network());
        }
    }
}

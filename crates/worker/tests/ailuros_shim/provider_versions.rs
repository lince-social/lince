//! Check exact releases through the confined executable, including another
//! version on the review list with the same installation and digest.

use lince_worker::tool::{self, Outcome2, profile::Profile};
use lince_worker::{Budget, Cancel, ContentDir};
use std::path::Path;

pub(super) fn check_release(path: &Path, actual: &str, other: &str) {
    let name = path.file_name().unwrap().to_str().unwrap();
    for stated in [actual, other] {
        let dir = tempfile::tempdir().unwrap();
        let invocation = tool::prepare_version(name, dir.path()).unwrap();
        let adapter = invocation.adapter();
        let mut profile = Profile::empty();
        profile.select(adapter.id, path.to_owned()).unwrap();
        let provider = profile.retest(adapter.id, Some(stated.into())).unwrap();
        assert!(provider.reviewed);
        let invocation = invocation.provided_by(provider).confined_by(super::shim());
        let mut store = ContentDir::new(dir.path().join("store")).unwrap();
        let budget = Budget::new(adapter.limits.memory, adapter.limits.cores);
        let result = tool::run(invocation, &budget, &Cancel::new().unwrap(), &mut store);
        if stated == actual {
            assert!(
                matches!(result, Outcome2::Completed { .. }),
                "{name}: {}",
                result.words()
            );
        } else {
            assert!(
                matches!(&result, Outcome2::Failed(why)
                if why.contains(&format!("{name} reports {actual}"))),
                "{}",
                result.words()
            );
        }
        assert!(result.adopted().is_empty());
    }
}

#[test]
#[ignore = "needs the tools shell's ngspice and kicad-cli and a delegated cgroup"]
fn selected_circuit_and_board_tools_must_match_their_exact_versions() {
    let spice = std::env::var("LINCE_NGSPICE_VERSION").unwrap_or_else(|_| "45".into());
    let other = if spice == "45" { "45.2" } else { "45" };
    for (name, version, other) in [
        ("ngspice", spice.as_str(), other),
        ("kicad-cli", "10.0.3", "10.0.1"),
    ] {
        let binary = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join(name))
            .find(|file| file.is_file())
            .unwrap();
        check_release(&binary, version, other);
    }
}

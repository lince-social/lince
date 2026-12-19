//! Ailuros 14 (Devices, lines 71 and 72): a firmware project's tree travels to its Cargo jobs as
//! one input. A spec whose `settings["tree"]` names a folder is bounded at 256 files under that
//! folder instead of the launcher's 32 handles, keeps one digest per file, and refuses by name any
//! path outside the folder. A spec with no tree keeps the handle bound.
//!
//! The bound is written here as the number the firmware chain states, not read from this crate.

use std::collections::BTreeMap;

use lince_ailuros_project::Error;
use lince_ailuros_project::jobs::{self, JobKind, JobSpec};
use serde_json::json;

fn tree_spec(paths: impl IntoIterator<Item = String>, tree: serde_json::Value) -> JobSpec {
    let read: BTreeMap<String, String> = paths
        .into_iter()
        .enumerate()
        .map(|(n, path)| (path, format!("{n:064x}")))
        .collect();
    JobSpec::new(JobKind::CargoBuild, read, json!({ "tree": tree }))
}

fn files(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("firmware/c3/src/f{i:03}.rs")).collect()
}

fn refusal(spec: &JobSpec) -> String {
    match jobs::check_inputs(spec) {
        Err(Error::Refused(why)) => why,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_tree_travels_as_one_input_of_at_most_256_files() {
    // 40 files: past the 32 handles, inside one tree.
    let forty = tree_spec(files(40), json!("firmware/c3"));
    assert!(forty.read.len() > jobs::Budget::MAX_INPUTS);
    jobs::check_inputs(&forty).expect("forty files of one tree pass");
    assert_eq!(forty.read.len(), 40, "each file keeps its own digest");
    // A trailing slash names the same folder.
    jobs::check_inputs(&tree_spec(files(40), json!("firmware/c3/"))).expect("the same tree");
    // Exactly 256 pass; 257 are refused, naming the one past the bound.
    jobs::check_inputs(&tree_spec(files(256), json!("firmware/c3"))).expect("256 pass");
    let why = refusal(&tree_spec(files(257), json!("firmware/c3")));
    assert!(why.contains("257") && why.contains("256"), "{why}");
    assert!(why.contains("firmware/c3/src/f256.rs"), "the excess is named: {why}");
}

#[test]
fn a_path_outside_the_tree_or_a_tree_that_is_no_folder_is_refused() {
    let mut paths = files(3);
    paths.push("electronics/divider.kicad_sch".to_owned());
    let why = refusal(&tree_spec(paths, json!("firmware/c3")));
    assert!(why.contains("electronics/divider.kicad_sch"), "{why}");
    // A sibling folder sharing the prefix is outside.
    let why = refusal(&tree_spec(
        vec!["firmware/c3x/src/main.rs".to_owned()],
        json!("firmware/c3"),
    ));
    assert!(why.contains("firmware/c3x/src/main.rs"), "{why}");
    for tree in [json!(""), json!("/firmware"), json!("firmware/../bench"), json!(3)] {
        refusal(&tree_spec(files(1), tree));
    }
}

#[test]
fn without_a_tree_the_handle_bound_stands() {
    let read: BTreeMap<String, String> = files(33)
        .into_iter()
        .map(|path| (path, "0".repeat(64)))
        .collect();
    let spec = JobSpec::new(JobKind::CargoBuild, read, json!({}));
    let why = refusal(&spec);
    assert!(why.contains("input handles") && why.contains("32"), "{why}");
}

//! Check the actual contents of each timed run in a fresh process, after timing
//! and before evaluating deadlines. A slow write must still be recoverable.

use std::env;
use std::path::Path;
use std::process::Command;

use crate::model::ModelStore;

/// The whole document and every acknowledged receipt in sequence order.
pub fn model_digest(store: &ModelStore) -> blake3::Hash {
    let revision = crate::model::tree::Tree::of(store.document()).revision(store.document());
    assert_eq!(revision, store.revision());
    let mut bytes = revision.0.to_vec();
    let mut writer = crate::codec::Writer { buf: &mut bytes };
    writer.var(store.next_seq());
    let mut receipts: Vec<_> = store.receipts().collect();
    receipts.sort_unstable_by_key(|receipt| receipt.seq);
    for receipt in receipts {
        writer.put(receipt);
    }
    blake3::hash(&bytes)
}

const KIND: &str = "LINCE_JOURNAL_REOPEN_KIND";

pub fn check_reopen(dir: &Path, kind: &str, expected: blake3::Hash) {
    let output = Command::new(env::current_exe().expect("test binary"))
        .args([
            "--ignored",
            "--exact",
            "testkit::measure::reopen",
            "--nocapture",
        ])
        .current_dir(dir)
        .env(KIND, kind)
        .output()
        .expect("start recovery process");
    let stderr = String::from_utf8_lossy(&output.stderr);
    // An obsolete test filter would select zero tests and still exit successfully.
    let marker = format!("recovered {kind} {expected}");
    assert!(
        output.status.success() && stderr.lines().any(|line| line == marker),
        "expected {marker}, got {}\n{stderr}",
        output.status
    );
    eprintln!("{marker} in a fresh process");
}

#[test]
#[ignore = "child process of the real-directory measurements"]
fn reopen() {
    let Ok(kind) = env::var(KIND) else { return };
    let dir = Path::new(".");
    let digest = match kind.as_str() {
        "model" => {
            let (store, opened) = ModelStore::open_dir(dir).expect("reopen measured document");
            assert!(opened.notices.is_empty(), "{opened:?}");
            assert!(!opened.torn_tail);
            assert_eq!(opened.replayed, store.receipts().count() as u64);
            model_digest(&store)
        }
        "scene" => {
            let disk = crate::DirStorage::open(dir).expect("reopen measured journal");
            let saved = crate::recover(&disk).expect("recover measured scene");
            assert!(saved.notices.is_empty(), "{:?}", saved.notices);
            assert!(!saved.torn_tail);
            assert_eq!(saved.dropped_entries, 0);
            blake3::hash(&crate::snapshot::encode(
                &saved.scene,
                saved.next_seq - 1,
                0,
            ))
        }
        _ => panic!("unknown measurement {kind}"),
    };
    eprintln!("recovered {kind} {digest}");
}

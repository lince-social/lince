// non-lean-yet

//! `module_transfer` from Ailuros 15, with two scratch records standing in for
//! two Cells. Nothing here touches a device, a drive or a credential.

#![cfg(test)]

use lince_ailuros::transfer::{Generation, Transfer, TransferState, Verified};

fn verified(revision: &str, fill: char) -> Verified {
    Verified {
        revision: revision.to_owned(),
        digest: fill.to_string().repeat(96),
    }
}

/// Persist and reload, the way an interruption leaves it.
fn interrupt(transfer: &Transfer) -> Transfer {
    Transfer::restore(&transfer.record().unwrap()).unwrap()
}

#[test]
fn an_interruption_before_retiring_the_writer_resumes_the_original_host() {
    let mut transfer = Transfer::propose("transfer-1", "desk", "base", Generation(3)).unwrap();
    assert_eq!(transfer.writer_host(), Some("desk"));
    transfer.admit_write("desk", Generation(3)).unwrap();
    assert!(transfer.admit_write("base", Generation(3)).is_err());

    transfer.snapshot(verified("r100", 'a')).unwrap();
    assert_eq!(transfer.state, TransferState::SnapshotTaken);
    // Writes are blocked on both copies while the backup is consistent.
    assert!(!transfer.may_write("desk") && !transfer.may_write("base"));

    // Interrupted here: the record is all that survives the power cut.
    let mut resumed = interrupt(&transfer);
    assert_eq!(resumed.state, TransferState::SnapshotTaken);
    assert_eq!(resumed.last_acknowledged().unwrap().revision, "r100");
    assert_eq!(resumed.writer, Generation(3));

    // Before retirement the transfer can be cancelled and the original host
    // resumes at the same generation.
    resumed.cancel("the link dropped").unwrap();
    assert_eq!(resumed.state, TransferState::Proposed);
    assert_eq!(resumed.writer_host(), Some("desk"));
    resumed.admit_write("desk", Generation(3)).unwrap();
    assert!(resumed.admit_write("base", Generation(3)).is_err());
    // The acknowledged save is still recoverable after the cancellation.
    assert_eq!(resumed.last_acknowledged().unwrap().revision, "r100");
}

#[test]
fn an_interruption_after_retiring_the_writer_requires_a_new_generation() {
    let mut transfer = Transfer::propose("transfer-2", "desk", "base", Generation(3)).unwrap();
    transfer.snapshot(verified("r100", 'a')).unwrap();
    transfer.begin_retirement().unwrap();
    transfer.retire().unwrap();
    assert_eq!(transfer.state, TransferState::WriterRetired);

    // Interrupted after retirement: ownership is uncertain, so both copies
    // stay read-only and neither generation may write.
    let mut resumed = interrupt(&transfer);
    assert_eq!(resumed.writer_host(), None);
    assert!(resumed.admit_write("desk", Generation(3)).is_err());
    assert!(resumed.admit_write("base", Generation(3)).is_err());
    assert!(resumed.admit_write("base", Generation(4)).is_err());
    // A return to the original host also needs a new generation.
    assert!(resumed.cancel("operator changed their mind").is_err());

    resumed.accept(verified("r100", 'a')).unwrap();
    assert_eq!(resumed.writer, Generation(4));
    assert_eq!(resumed.writer_host(), Some("base"));
    // The generation is granted once.
    assert!(resumed.accept(verified("r101", 'b')).is_err());
    assert_eq!(resumed.writer, Generation(4));
}

#[test]
fn a_late_write_from_the_retired_host_is_rejected_naming_the_generation() {
    let mut transfer = Transfer::propose("transfer-3", "desk", "base", Generation(9)).unwrap();
    transfer.snapshot(verified("r7", 'c')).unwrap();
    transfer.retire().unwrap();
    transfer.accept(verified("r7", 'c')).unwrap();

    let rejected = transfer.admit_write("desk", Generation(9)).unwrap_err();
    assert!(rejected.contains("desk"));
    assert!(rejected.contains("retired generation 9"));
    assert!(rejected.contains("generation 10"));
    // Even the new host cannot write under the old generation.
    assert!(transfer.admit_write("base", Generation(9)).is_err());
    transfer.admit_write("base", Generation(10)).unwrap();

    // An edit saved on the new host is the recoverable one on return.
    let saved = verified("r8", 'd');
    assert_eq!(transfer.last_acknowledged().unwrap().revision, "r7");
    let mut back = Transfer::propose("transfer-4", "base", "desk", transfer.writer).unwrap();
    back.snapshot(saved).unwrap();
    back.retire().unwrap();
    back.accept(verified("r8", 'd')).unwrap();
    assert_eq!(back.writer, Generation(11));
    assert_eq!(back.last_acknowledged().unwrap().revision, "r8");
    // Never promote the older backup over the newer work.
    assert_ne!(back.last_acknowledged(), transfer.last_acknowledged());
}

#[test]
fn reconnecting_never_reactivates_a_device_and_the_record_carries_no_secrets() {
    let mut transfer = Transfer::propose("transfer-5", "desk", "base", Generation(1)).unwrap();
    assert!(!transfer.reactivates());
    transfer.snapshot(verified("r1", 'e')).unwrap();
    transfer.retire().unwrap();
    transfer.accept(verified("r1", 'e')).unwrap();
    assert!(!transfer.reactivates());

    let record = transfer.record().unwrap();
    // The record is the transfer id, the writer generation, the verified
    // snapshot and the retirement state. Nothing else belongs in it.
    for field in ["transfer-5", "writer", "snapshot", "state"] {
        assert!(record.contains(field), "{field} is missing from the record");
    }
    for absent in [
        "password",
        "secret",
        "token",
        "key",
        "credential",
        "recovery",
        ".ailuros",
    ] {
        assert!(!record.contains(absent), "{absent} leaked into the record");
    }

    // A record naming one host twice, or an unverifiable snapshot, is refused.
    assert!(Transfer::propose("transfer-6", "desk", "desk", Generation(1)).is_err());
    assert!(Transfer::propose("", "desk", "base", Generation(1)).is_err());
    assert!(
        transfer
            .clone()
            .accept(Verified {
                revision: "r2".into(),
                digest: "short".into()
            })
            .is_err()
    );
}

#[test]
fn a_failed_transfer_leaves_both_copies_read_only() {
    let mut transfer = Transfer::propose("transfer-7", "desk", "base", Generation(2)).unwrap();
    transfer.snapshot(verified("r3", 'f')).unwrap();
    transfer.fail("the destination reported a duplicate identity");
    assert!(!transfer.may_write("desk") && !transfer.may_write("base"));
    assert_eq!(transfer.writer_host(), None);
    assert!(transfer.admit_write("desk", Generation(2)).is_err());
    // The acknowledged save survives the failure.
    assert_eq!(transfer.last_acknowledged().unwrap().revision, "r3");
    assert!(matches!(transfer.state, TransferState::Failed(_)));
}

//! A module exchange uses the same writer decision as the scene and the Cell.

pub use lince_journal::transfer::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn verified(revision: &str) -> Verified {
        Verified {
            revision: revision.to_owned(),
            digest: "a".repeat(96),
        }
    }

    #[test]
    fn at_most_one_host_writes_at_every_point_of_a_move() {
        let mut transfer = Transfer::propose("move-1", "desk", "base", Generation(7)).unwrap();
        assert!(transfer.may_write("desk") && !transfer.may_write("base"));
        transfer.snapshot(verified("r41")).unwrap();
        assert!(!transfer.may_write("desk") && !transfer.may_write("base"));
        transfer.begin_retirement().unwrap();
        assert_eq!(transfer.writer_host(), None);
        transfer.retire().unwrap();
        assert!(transfer.accept(verified("r41")).is_ok());
        assert_eq!(transfer.writer, Generation(8));
        assert!(transfer.may_write("base") && !transfer.may_write("desk"));
        assert!(!transfer.reactivates());
        let late = transfer.admit_write("desk", Generation(7)).unwrap_err();
        assert!(late.contains("retired generation 7") && late.contains("generation 8"));
        transfer.admit_write("base", Generation(8)).unwrap();
    }

    #[test]
    fn an_interruption_keeps_the_last_acknowledged_save_recoverable() {
        let mut transfer = Transfer::propose("move-2", "desk", "base", Generation(1)).unwrap();
        assert!(transfer.retire().is_err());
        transfer.snapshot(verified("r9")).unwrap();
        transfer.begin_retirement().unwrap();
        // Interrupted mid-retirement: the record is all that survives.
        let resumed = Transfer::restore(&transfer.record().unwrap()).unwrap();
        assert_eq!(resumed.state, TransferState::WriterRetiring);
        assert_eq!(resumed.last_acknowledged().unwrap().revision, "r9");
        let mut resumed = resumed;
        assert!(resumed.cancel("link lost").is_err());
        resumed.retire().unwrap();
        // Interrupted after retirement: ownership is still uncertain.
        let after = Transfer::restore(&resumed.record().unwrap()).unwrap();
        assert_eq!(after.writer_host(), None);
        assert_eq!(after.writer, Generation(1));
        assert!(after.admit_write("desk", Generation(1)).is_err());
    }
}

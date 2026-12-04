//! Mailboxes between threads (design: `02a` §1.1 "Communication primitives").
//!
//! The rings are part of the contract with Content and Dynamics, so they live in `lince-wire`
//! and are re-exported here: wait-free single-producer rings whose producer spills instead of
//! blocking, an eventfd wake for the Stage's `epoll` loop and parked wakes for the other threads.

pub use lince_wire::sync::{
    LossySender, Receiver, Sender, SnapshotPublisher, SnapshotReader, ThreadStats, Wake,
    lossy_ring, mailbox, merge_unread, snapshot_slot,
};

//! One opened Ailuros project and working branch: the session, its commands and its adapters.
//!
//! A builder opens a `.ailuros` snapshot or starts an empty project and then edits, checks, runs
//! and saves it. Everything that answers *which object*, *at which revision*, *read from which
//! bytes* and *decided by whom* lives here. Nothing here draws, spawns a process, opens a device
//! or names a path of its own: the interface composes a [`session::Session`] with granted storage,
//! injected job runners ([`jobs::Jobs`]) and device services, so the whole surface is testable
//! headless and a clean installation with no providers still answers every command — by reporting
//! the capability unavailable rather than by failing.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`acceptance`] | Typed verdicts over criteria and observations (20) |
//! | [`bench`] | The workbench: `bench/layout.json`, `bench/contacts.csv`, As wired against As drawn |
//! | [`bench_devices`] | `bench/devices.json`: which enrolled device stands in which bench placement (03) |
//! | [`bindings`] | `assembly/bindings.json`: occurrence and port identity (02) |
//! | [`check`] | Findings with severity, object references and expected against observed |
//! | [`connectors`] | `assembly/connectors.json`: connectors, matings and replacement trials (02) |
//! | [`coupled`] | The graph compiler over `lince_kernel::ports` (17) |
//! | [`dependencies`] | The Openness review: keyed by item, adoption and release gating |
//! | [`endpoints`] | Bound occurrence ports as `lince_kernel::ports` endpoints, with their sheet pin, socket and pads (02) |
//! | [`exchange`] | `mechanical/imports/*.step`, and the derived STEP AP242 and 3MF exports (04) |
//! | [`material_evidence`] | `evidence/materials/`: coupon tables, their metadata and supplier packs (06) |
//! | [`fidelity`] | `ailuros.fidelity/1` policy resolution |
//! | [`firmware_records`] | `firmware/<folder>/installation.json` and `enrollment.json`: records that never enable anything (14) |
//! | [`fmi`] | The optional FMI 3 provider: a second opinion, never a requirement |
//! | [`jobs`] | The injected computation seam and where a late reply lands |
//! | [`ledger`] | The time-ordered service study (21) |
//! | [`objects`] | [`objects::ObjectRef`] and resolution |
//! | [`opening`] | `mechanical/opening.json`: the housing opening and plug widths (05) |
//! | [`parts`] | Kept supplier parts: closure, fork, 3D and SPICE files under `electronics/parts/` (09) |
//! | [`assembly_experiment`] | The selected assembly's keyed devices and mated contacts as one coupled experiment, compiled (17) |
//! | [`port_bench`] | Keyed occurrences on a `lince_kernel::ports` bench; mated connectors checked contact by contact (02) |
//! | [`power`] | Supply and return path compilation (12) |
//! | [`requirements`] | Requirements with units, conditions, tolerances, method and evidence, traced both ways (01) |
//! | [`release`] | One manufacturing handoff and its independent readback (19) |
//! | [`removals`] | `assembly/removals.json`: removal steps (05) |
//! | [`replacement`] | Replacing one part: the preview of every area it changes, its adoption and the restore (02) |
//! | [`scene`] | `assembly/scene.json`: definitions, placements and installed units as `ailuros.scene/1` (01) |
//! | [`schema1`] | A schema 1 design converted into a KiCad project, read back and verified (01) |
//! | [`session`] | [`session::Session`]: open, new project, preview, apply, check, run, save |
//! | [`sources`] | The per-source-family reader, writer, validator and selection resolver |
//! | [`structure`] | Root sheets, sub-sheets and boards of one revision, read from its sources (01) |
//! | [`study`] | `experiments/*.json` recipes and their results |
//! | [`units`] | Fitting, moving, removing and calibrating a serialized unit and recording its wear (01) |
//!
//! **Three identities, never one.** A [`ProjectId`] survives every revision and is never a file
//! name; a [`RevisionId`] is immutable within one project; a [`Generation`] counts accepted edits
//! of the working draft and is local to this process. A save turns a generation into a revision;
//! it never reuses one.
//!
//! **What this crate must not depend on.** The interface, Laboratory, Content, the worker and the
//! device installer. Job dispatch and device access arrive as trait objects so that opening a
//! snapshot executes nothing: no command, plugin, build script or model runs on open.

#![forbid(unsafe_code)]

pub mod acceptance;
pub mod bench;
pub mod bench_devices;
pub mod cables;
pub mod assembly_experiment;
pub mod bindings;
pub mod board_measurements;
pub mod check;
pub mod connectors;
pub mod coupled;
pub mod dependencies;
pub mod endpoints;
pub mod error;
pub mod exchange;
pub mod material_evidence;
pub mod motion;
pub mod fidelity;
pub mod firmware_records;
pub mod fmi;
pub mod jobs;
pub mod ledger;
pub mod logic;
pub mod objects;
pub mod opening;
pub mod parts;
pub mod port_bench;
pub mod power;
pub mod release;
pub mod removals;
pub mod replacement;
pub mod requirements;
pub mod scene;
pub mod schema1;
pub mod service;
pub mod session;
pub mod silicon;
pub mod sources;
pub mod stock;
pub mod structure;
pub mod study;
pub mod system;
pub mod units;

pub use error::Error;

/// A project identity, stable across revisions. Never a file name.
///
/// Two archives that carry this same id are two revisions of one project, whatever they are
/// called on disk; two archives with the same id *and* the same [`RevisionId`] but different bytes
/// are a conflict ([`session::Conflict::Destination`]), never a newer version of each other.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectId(pub String);

/// An immutable revision identity within one project.
///
/// Changed contents get a fresh revision; an unchanged byte copy keeps the one it has.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RevisionId(pub String);

/// The working draft generation: bumped on every accepted edit.
///
/// A [`session::Preview`] carries the generation it was built at and [`session::Session::apply`]
/// refuses one built at an earlier generation, because the fields it read may have moved. The
/// counter is process-local and means nothing in a saved snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Generation(pub u64);

impl Generation {
    /// The generation of a draft with no accepted edit yet.
    pub const START: Generation = Generation(0);

    /// The next generation after an accepted edit.
    pub fn next(self) -> Generation {
        Generation(self.0 + 1)
    }
}

impl std::fmt::Display for ProjectId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Display for RevisionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Display for Generation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

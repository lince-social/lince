//! Operational scenarios (Workspace Operations 13.T02; stage 105): a bounded delay calculation
//! over an accepted operational plan, kept apart from it.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`quantity`] | Exact rationals: quantities, rates, yields, money and working time (D13.2) |
//! | [`calendar`] | Working weekdays and holidays (D13.8) |
//! | [`plan`] | The accepted plan and ledger, snapshots, scenarios as overlays and the proposal sink (D13.4); fixture B14's delay case |
//! | [`sweep`] | Analytic stock timelines that resume after a change (D13.5) |
//! | [`preview`] | The delay preview: pegging, scheduling, ranges and cost (D13.6, D13.8 to D13.10) |
//! | [`drafts`] | Draft Needs and tasks derived from a design's takeoff by a work recipe (stage 106, D13.11) |
//! | [`federation`] | Two independently governed sources in one desktop: sessions per Organ, version vectors, k-way paging, a bounded out-of-order window, drafts never replayed by themselves (stage 109, D14.1 to D14.3, D14.5) |
//! | [`civic`] | A site observation on stage 103's corridor turned into a reviewed proposal; reviewer and visitor views, public aggregates by cube-face cell (stage 108, D14.4) |
//! | [`scene`] | A scenario's future in the scene: a model-store overlay of kind Scenario shown ghosted by date, kept part by part or discarded (stage 105a, D13.12) |
//!
//! What it does not do: substitution and allocation by linear programming (no substitute is
//! both qualified and disclosed in the fixture; `microlp` stays behind the nucleus's feature),
//! chained production lines, and any physical prediction beyond declared quantities, calendars
//! and yields (R0971).

pub mod calendar;
pub mod civic;
pub mod drafts;
pub mod federation;
pub mod plan;
pub mod preview;
pub mod quantity;
pub mod scene;
pub mod sweep;

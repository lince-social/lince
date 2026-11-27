//! The time and habit tools on the content core (`05q` package E, order 6): the Time Castle with
//! the work timer and time limits, the Karma Castle, frequency, trust and instinct. Each tool
//! depends on `lince-content` (and the shared controls of `lince-controls`) only (`05x`).
//!
//! What each tool can do is its parity list (`PARITY.md`); how it does it follows the design: a
//! tool is rows, bindings, handlers and requests (`05ah` step 2). It never runs every frame, never
//! knows where it is on the canvas, never keeps its own copy of a Record, never calls the backend
//! and waits, and owns nothing that outlives its scope. Time passes through one shared second
//! ([`clock::Clock`]) that ticks only while a readout on screen reads it (`05ab` §3).
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`clock`] | the shared second, armed only while read |
//! | [`civil`] | civil time without a zone database; the countdown text |
//! | [`draw`] | curves as strokes, joints closed at any zoom |
//! | [`castle`] | the Time Castle: its face, schedule, countdowns, work timer and time limits |
//!
//! The Program installs the tools once ([`Life::install`]).

pub mod castle;
pub mod civil;
pub mod clock;
pub mod draw;

/// Fields the tools read beyond the Program's Record fields, by name: the Program's catalogue must
/// name them (`05x`: Content never hard-codes an id).
pub const FIELDS: [&str; 0] = [];

use lince_content::reactive::{RtExt, ScopeId};
use lince_content::world::World;
use std::rc::Rc;

/// What the tools share apart from any item's rows.
struct Shared {
    /// Owns the state that outlives items (the clock's second).
    #[expect(dead_code, reason = "the tools' kept state is made under it as they land")]
    scope: ScopeId,
    clock: Rc<clock::Clock>,
}

/// The installed tools and the state they keep apart from their rows.
#[derive(Clone)]
pub struct Life {
    shared: Rc<Shared>,
}

impl std::fmt::Debug for Life {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Life").finish_non_exhaustive()
    }
}

impl Life {
    /// Installs the tools into Content's state.
    pub fn install(w: &mut World) -> Life {
        let root = w.rt.root();
        let scope = w.new_scope_in(root);
        let clock = w.within(scope, clock::Clock::new);
        Life { shared: Rc::new(Shared { scope, clock }) }
    }

    /// The shared second (a test replaces its wall clock with [`clock::Clock::set_source`]).
    pub fn clock(&self) -> Rc<clock::Clock> {
        self.shared.clock.clone()
    }
}

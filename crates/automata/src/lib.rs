//! Cellular automata as an ordinary activity (Workspace stage 046a, AUT.T01): a rule stepping a
//! field of cells on the one stencil kernel of architecture M7 (`lince_world::field::stencil`),
//! with the one clock and master of the time and event kernel of M5 (`lince-kernel`).
//!
//! - **A rule** ([`rule::RuleDef`]) names its neighbourhood, its states and its next state as a
//!   bounded expression in the event kernel's typed form. The kernel's one checker types it — a
//!   rule with mismatched types is refused there, with the kernel's own reason — and its one
//!   evaluator fills the rule's transition table over every state and count of neighbours
//!   ([`rule::CellRule`]): no second evaluator, no second checker.
//! - **The field** is a sparse typed field of one component, unit `1`, whose samples hold the
//!   cells' states in the plane z = 0 of its bricks; the region is whole bricks, and outside it
//!   the field's background (empty) is a fixed boundary. The rule is a rule of the one stencil
//!   kernel, which walks rows of eight cells and gathers the diagonal rows across brick edges.
//! - **The activity** ([`garden::Garden`]) implements the stepping interface: one generation a
//!   tick of its own clock ([`garden::CLOCK`]), ports to paint a cell and to read the live count
//!   and the generation, state as a [`garden::Pattern`] and a generation, a state hash. Run,
//!   Pause, Step and Reset are the master's shared controls. A field that a generation left
//!   unchanged is at rest: nothing is due until a cell is painted, and a paused field is not due
//!   at all, so neither makes a wake-up.
//!
//! | Module | Contents |
//! | --- | --- |
//! | [`rule`] | rule definitions, the presets (Life-like, Two species), the checked and tabulated rule |
//! | [`garden`] | the activity: patterns, seeds, the stepping interface, the state hash |

pub mod garden;
pub mod rule;

pub use garden::{CLOCK, GENERATION, Garden, GardenState, Pattern};
pub use rule::{CellRule, Neighbourhood, RuleDef, RuleError, compile};

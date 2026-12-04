//! KMS: the device's resources as data, the rules that choose modes, CRTCs and planes, atomic
//! commits as data, and the device behind a trait.

pub mod assign;
pub mod commit;
pub mod device;
pub mod formats;
pub mod model;
pub mod modes;
pub mod probe;
#[allow(
    unsafe_code,
    reason = "the mapping of dumb buffers; each block carries its SAFETY argument"
)]
pub mod real;

pub use assign::{Assignment, assign, connector_order};
pub use commit::{AtomicRequest, CommitFlags, CursorPlane, OutputProps, PlaneProps};
pub use device::{DumbBuffer, FbPlanes, FlipEvent, KmsDevice, Pixels};
pub use model::{Connector, Crtc, KmsSnapshot, Mode, Plane, PlaneKind};
pub use modes::{ModeChoice, ModeRequest, select_mode};

pub mod bindings;
pub mod camera;
pub mod camera3d;
pub mod gesture;
pub mod held;
pub mod hits;
pub mod keyboard;
#[cfg(feature = "measure")]
pub mod latency;
pub mod programs;
pub mod route;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum InputClass {
    Key,
    Button,
    Motion,
    Wheel,
    Command,
}

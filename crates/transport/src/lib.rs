#![recursion_limit = "256"]

pub mod command;
mod connection_task;
pub mod fiote;
pub mod lane;
pub mod live;
pub mod live_client;
#[cfg(feature = "mcp")]
pub mod mcp;
pub mod native;
pub mod protocol;
pub mod session;
pub mod speech;
pub mod sync_events;
#[cfg(feature = "terminal")]
pub mod terminal;
pub mod text_replica;
#[cfg(feature = "axum")]
pub mod ws;

pub use lane::{LaneEvent, LaneHub};
pub use protocol::{ClientMessage, ServerMessage};
pub use session::Session;
pub use sync_events::{SyncEvent, SyncEvents};

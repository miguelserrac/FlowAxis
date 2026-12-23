//! Shared state of the application and its local Model Context Protocol server.
//!
//! The desktop window and the MCP endpoint operate on the same [`hub::Hub`], so
//! a change made by a protocol client is visible on screen immediately.

pub mod bridge;
pub mod hub;
pub mod history;
pub mod http;
pub mod live;
pub mod server;

pub use hub::{EventSink, Hub, HubEvent, Origin};

/// Default port of the Streamable HTTP endpoint.
pub const DEFAULT_PORT: u16 = 7420;

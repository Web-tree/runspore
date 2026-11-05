//! The frozen contract every Runspore crate builds against.
//!
//! - [`artifact`]: the workflow artifact's manifest and entry-path rules.
//! - [`capabilities`]: what a host offers, and how an action falls short of it.
//! - [`canonical`]: the one JSON encoding used for anything hashed or stored.
//! - [`digest`]: digests and derived identities.
//! - [`model`]: workflow document, run state, event and command payloads.
//! - [`parallel`]: splits and gathers, the static rules of 0.3 documents.
//! - [`reducer`]: the pure kernel boundary (mirrors the WIT).
//! - [`store`]: the semantic store protocol.
//! - [`failpoint`]: crash injection for durability tests (native targets only).
//!
//! Changing a wire shape or an identity derivation here changes
//! [`model::SEMANTICS_VERSION`]. Behavior lives in `spec/`.

pub mod artifact;
pub mod canonical;
pub mod capabilities;
pub mod digest;
#[cfg(not(target_family = "wasm"))]
pub mod failpoint;
pub mod model;
pub mod parallel;
pub mod reducer;
pub mod store;

pub use serde_json::Value;

//! Cedr Guard core: discovery of the skills and MCP servers an AI coding agent
//! loads, lint rules over that setup, the `.cedr/guard.lock` pin file, tool surface
//! extraction from npm packages, and surface diffs. The `cedr` binary is a thin
//! layer over this crate; every JSON shape here is fixed by `docs/design.md`.

pub mod canonical;
pub mod config;
pub mod diff;
pub mod discovery;
pub mod error;
pub mod finding;
mod hidden;
pub mod hooks;
mod introspect;
pub mod lint;
pub mod lock;
mod npm;
pub mod outdated;
mod patterns;
pub mod remote;
pub mod report;
pub mod risk;
pub mod skill;
pub mod source;
pub mod surface;
pub mod verify;
mod yaml;

pub use error::{Error, Result};

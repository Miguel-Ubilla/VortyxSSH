//! Core of Vortyx SSH — the engine that is independent of any frontend.
//!
//! It contains the SSH engine, the configuration handling, the domain events, and
//! the release check. Frontends (today the desktop app, other ones later) depend
//! on this crate, never the reverse: nothing in here may depend on crates for
//! terminal rendering, input, or the CLI.

pub mod backup;
pub mod config;
pub mod notices;
pub mod paths;
pub mod releases;
pub mod ssh;

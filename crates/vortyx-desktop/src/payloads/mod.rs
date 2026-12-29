//! Payload types that travel over the IPC boundary. Each one derives serde and
//! `specta::Type`, so `contract.ts` is produced by generation and never written by
//! hand. Secret fields (`password`, key material) are never present in these types.

mod backup;
mod fleet;
mod library;
mod system;
mod telemetry;
mod transfer;

pub use backup::*;
pub use fleet::*;
pub use library::*;
pub use system::*;
pub use telemetry::*;
pub use transfer::*;

#[cfg(test)]
mod tests;

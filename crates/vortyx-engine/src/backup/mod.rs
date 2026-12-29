//! Export and import of the whole configuration as a single JSON file.
//!
//! - [`envelope`] — the file format and its optional password protection
//! - [`bundle`]   — what goes in, how it is gathered and merged back
//! - [`compat`]   — how the version that wrote a file relates to the one reading it
//! - [`preview`]  — what the user sees after choosing a file, before importing it

pub mod bundle;
pub mod compat;
pub mod envelope;
pub mod error;
pub mod preview;

pub use bundle::{BackupData, Contents, ImportReport, apply, collect, read_file, write_file};
pub use compat::{Compat, compare};
pub use envelope::{Header, MIN_PASSWORD_CHARS, open, read_header, seal};
pub use error::BackupError;
pub use preview::{Preview, PreviewState, preview};

//! Handlers for IPC commands, with one module for each domain. Commands are
//! kept thin: they validate input, call the core, and return a payload or an error.

pub mod backup;
pub mod credentials;
pub mod files;
pub mod forwards;
pub mod inventory;
pub mod keystore;
pub mod provision;
pub mod recipes;
pub mod release;
pub mod security;
pub mod shell;
pub mod tray_settings;

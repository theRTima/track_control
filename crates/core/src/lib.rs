//! Platform-independent part of Track Control: the gesture state machine, the
//! mapping from swipes to settings, and the preferences model.
//!
//! Nothing here touches macOS, Windows or Linux; the OS specifics live behind
//! [`Controls`] and in the platform crates.

pub mod recognizer;
pub mod runner;
pub mod settings;
pub mod types;
pub mod ui;

// No re-export façade: each item is used through the module that defines it,
// so it is clear where to look and no module pretends to be the whole crate.

//! A shutdown timer for Windows, Linux and macOS.
//!
//! The crate is split so that the parts worth testing can be tested. Deciding
//! *what* command to run is pure ([`backend::plan_schedule`] and friends) and
//! takes the platform as an argument, so every platform's commands are checked
//! from every platform. Running it is behind [`backend::ShutdownBackend`], so
//! the application's state machine can be driven end to end without a single
//! machine powering off.

pub mod app;
pub mod backend;
pub mod schedule;
pub mod theme;
pub mod ui;

/// Printed by `--version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

//! The real backend: runs the argv the pure half produced.

use super::{Armed, CommandError, Plan, Platform, ShutdownBackend};

/// Runs commands against the host operating system.
#[derive(Debug, Default)]
pub struct SystemBackend;

impl ShutdownBackend for SystemBackend {
    fn platform(&self) -> Platform {
        Platform::HOST
    }

    fn schedule(&mut self, _plan: &Plan) -> Result<Armed, CommandError> {
        unimplemented!()
    }

    fn cancel(&mut self, _armed: Armed) -> Result<(), CommandError> {
        unimplemented!()
    }

    fn immediate(&mut self) -> Result<(), CommandError> {
        unimplemented!()
    }
}

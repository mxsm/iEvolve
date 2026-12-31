//! Bind the MCP SDK to the ordinary local command service.
use ievolve_commands::Stdio;
use std::io;

pub struct Local(pub Stdio);

impl ievolve_mcp::Lines for Local {
    fn send(&self, line: &[u8]) -> io::Result<()> {
        self.0.send(line)
    }
    fn try_line(&mut self) -> io::Result<Option<Vec<u8>>> {
        self.0.try_line()
    }
}

mod config;
mod discovery;
#[cfg(test)]
pub(crate) mod tests;
mod tools;
mod transport;
use crate::CloudAccess;
pub use config::{Plan, ServerState, ServerStatus};
use ievolve_core::RunError;
type Result<T> = std::result::Result<T, RunError>;
fn error(code: &str) -> RunError {
    RunError { code: code.into() }
}
fn failed<T>(_: T) -> RunError {
    error("mcp_unavailable")
}

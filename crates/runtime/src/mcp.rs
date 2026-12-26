//! Bind the MCP SDK to the ordinary command sandbox.
use ievolve_sandbox::Stdio;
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

#[cfg(test)]
mod tests;

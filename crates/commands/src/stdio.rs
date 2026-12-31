//! Bounded, line-oriented protocol pipe. The job owns its temporary working directory.
use super::Job;
use std::{collections::BTreeMap, io, time::Duration};

pub struct Stdio {
    job: Job,
    pending: Vec<u8>,
}

const MAX_CAPTURE: usize = 4 * 1024 * 1024;
const MAX_LINE: usize = 1024 * 1024;

impl Stdio {
    #[cfg(not(target_os = "linux"))]
    pub fn open(
        _files: Vec<(String, String)>,
        _args: &[String],
        _env: &BTreeMap<String, String>,
        _tools: &[String],
        _timeout: Duration,
        _cancelled: impl Fn() -> bool,
    ) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "stdio servers require the Linux command bridge",
        ))
    }

    #[cfg(target_os = "linux")]
    /// Launch a program directly, with exactly the specified environment.
    /// All executable lookup happens using the configured tool path.
    pub fn open(
        files: Vec<(String, String)>,
        args: &[String],
        env: &BTreeMap<String, String>,
        tools: &[String],
        timeout: Duration,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<Self> {
        if timeout.is_zero()
            || timeout > Duration::from_secs(300)
            || args.first().is_none_or(|p| p.trim().is_empty())
            || args.iter().any(|a| a.contains('\0'))
            || env
                .iter()
                .any(|(k, v)| k.is_empty() || k.contains(['=', '\0']) || v.contains('\0'))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let command = serde_json::to_string(&(args, env))?;
        let mut spec = super::launcher("stdio", tools)?;
        spec.timeout = timeout;
        spec.output_limit = MAX_CAPTURE + 1;
        let job = super::launch(spec, files, &command, true, &cancelled)?;
        Ok(Self {
            job,
            pending: Vec::new(),
        })
    }
    pub fn send(&self, line: &[u8]) -> io::Result<()> {
        if line.len() > 32 * 1024
            || line.is_empty()
            || line.iter().any(|c| matches!(c, b'\n' | b'\r' | 0))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.job
            .process
            .as_ref()
            .ok_or_else(super::unavailable)?
            .send(&[line, b"\n"].concat())
    }
    pub fn try_line(&mut self) -> io::Result<Option<Vec<u8>>> {
        let process = self.job.process.as_ref().ok_or_else(super::unavailable)?;
        let done = process.is_finished();
        let data = process.output_since(self.job.offset)?;
        self.job.offset += data.len();
        if self.job.offset > MAX_CAPTURE {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.pending.extend_from_slice(&data);
        if let Some(pos) = self.pending.iter().position(|b| *b == b'\n') {
            if pos > MAX_LINE {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut line = self.pending.drain(..=pos).collect::<Vec<_>>();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Ok(Some(line));
        }
        if done || self.pending.len() > MAX_LINE {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(None)
    }
}
#[cfg(all(test, target_os = "linux"))]
mod tests;

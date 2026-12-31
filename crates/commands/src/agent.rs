use super::{Process, Update};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{collections::BTreeMap, io, time::Duration};

pub struct Agent {
    process: Process,
    #[cfg(target_os = "linux")]
    _stage: tempfile::TempDir,
    offset: usize,
    pending: Vec<u8>,
    done: bool,
}

#[derive(Debug)]
pub enum Frame {
    Model(Vec<u8>),
    Mcp(Vec<u8>),
    Line(Vec<u8>),
    Finished,
}
#[cfg(all(test, target_os = "linux"))]
mod tests;
#[cfg(target_os = "linux")]
pub(super) const BRIDGE: &str = "import sys;exec(compile(sys.stdin.buffer.read(int(sys.stdin.buffer.readline())), '<command-bridge>', 'exec'))";
// Send code as a fixed, length-delimited prefix before any caller data.
#[cfg(target_os = "linux")]
const CODE: &str = concat!(
    include_str!("writable.py"),
    "\n",
    include_str!("proxy.py"),
    "\n",
    include_str!("agent_proxy.py"),
    "\n",
    include_str!("agent.py"),
    "\n",
    include_str!("host.py")
);
#[cfg(target_os = "linux")]
const LIMIT: usize = 16 * 1024 * 1024;
type Files = Vec<(String, String)>;

enum Endpoint {
    Off,
    TaskChat,
    TaskResponses,
    Chat,
    Responses,
}

// The last line and the collection marker can arrive in a single read.
// The marker is trusted only at a frame boundary, never inside a worker line.
fn needs_signal(frames: &[u8]) -> bool {
    !frames.starts_with(b"Z\n") && !frames.windows(3).any(|window| window == b"\nZ\n")
}

impl Agent {
    pub fn open(
        files: Files,
        args: &[String],
        env: &BTreeMap<String, String>,
        tools: &[String],
        limit: Duration,
    ) -> io::Result<Self> {
        Self::launch(files, args, env, tools, limit, Endpoint::Off)
    }

    pub fn open_proxied(
        files: Files,
        args: &[String],
        env: &BTreeMap<String, String>,
        tools: &[String],
        limit: Duration,
    ) -> io::Result<Self> {
        Self::launch(files, args, env, tools, limit, Endpoint::Chat)
    }

    pub fn open_responses(
        files: Files,
        args: &[String],
        env: &BTreeMap<String, String>,
        tools: &[String],
        limit: Duration,
    ) -> io::Result<Self> {
        Self::launch(files, args, env, tools, limit, Endpoint::Responses)
    }

    pub fn open_task(
        files: Files,
        args: &[String],
        env: &BTreeMap<String, String>,
        tools: &[String],
        limit: Duration,
        responses: bool,
    ) -> io::Result<Self> {
        Self::launch(
            files,
            args,
            env,
            tools,
            limit,
            if responses {
                Endpoint::TaskResponses
            } else {
                Endpoint::TaskChat
            },
        )
    }
    #[cfg(not(target_os = "linux"))]
    fn launch(
        _files: Files,
        _args: &[String],
        _env: &BTreeMap<String, String>,
        _tools: &[String],
        _limit: Duration,
        _endpoint: Endpoint,
    ) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "external agents require the Linux command bridge",
        ))
    }

    #[cfg(target_os = "linux")]
    fn launch(
        files: Files,
        args: &[String],
        env: &BTreeMap<String, String>,
        tools: &[String],
        limit: Duration,
        endpoint: Endpoint,
    ) -> io::Result<Self> {
        if limit.is_zero()
            || limit > Duration::from_secs(3600)
            || args.first().is_none_or(|p| p.is_empty())
            || args.iter().any(|s| s.contains('\0'))
            || env
                .iter()
                .any(|(k, v)| k.is_empty() || k.contains(['=', '\0']) || v.contains('\0'))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        super::writable::validate(&files)?;
        let proxy = match endpoint {
            Endpoint::Off => "",
            Endpoint::TaskChat | Endpoint::Chat => "chat/completions",
            Endpoint::TaskResponses | Endpoint::Responses => "responses",
        };
        let task = if matches!(endpoint, Endpoint::TaskChat | Endpoint::TaskResponses) {
            include_str!("task.py")
        } else {
            ""
        };
        let setup = serde_json::to_string(&(args, env, proxy, task))?;
        if setup.len() > 32768 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut spec = super::launcher("agent", tools)?;
        spec.timeout = limit + Duration::from_secs(12);
        spec.output_limit = LIMIT + super::snapshot::MAX_BYTES + super::snapshot::MAX_NAMES + 65536;
        let stage = super::linux::stage(&mut spec)?;
        let process = Process::spawn(spec)?;
        process.send(format!("{}\n", CODE.len()).as_bytes())?;
        process.send(CODE.as_bytes())?;
        let mut input = serde_json::to_vec(&(setup, true, files, limit.as_millis()))?;
        input.push(b'\n');
        for chunk in input.chunks(65536) {
            process.send(chunk)?;
        }
        let mut job = super::started(process, true, 0, &|| false)?;
        Ok(Self {
            process: job.process.take().ok_or_else(super::unavailable)?,
            _stage: stage,
            offset: job.offset,
            pending: vec![],
            done: false,
        })
    }
    pub fn send(&self, line: &[u8]) -> io::Result<()> {
        if self.done
            || line.is_empty()
            || line.len() > 128 * 1024
            || line.iter().any(|c| matches!(c, b'\n' | b'\r' | 0))
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.process.send(&[b"A".as_slice(), line, b"\n"].concat())
    }
    pub fn respond(&self, status: u16, body: &[u8]) -> io::Result<()> {
        if self.done || !(200..=599).contains(&status) || body.len() > 1024 * 1024 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let frame = format!("R{status} {}\n", STANDARD.encode(body));
        for chunk in frame.as_bytes().chunks(65536) {
            self.process.send(chunk)?;
        }
        Ok(())
    }
    pub fn reply_mcp(&self, reply: &[u8]) -> io::Result<()> {
        if self.done || reply.len() > 65536 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        for part in format!("T{}\n", STANDARD.encode(reply))
            .as_bytes()
            .chunks(65536)
        {
            self.process.send(part)?;
        }
        Ok(())
    }
    fn read_pending(&mut self) -> io::Result<()> {
        let data = self.process.output_since(self.offset)?;
        self.offset += data.len();
        self.pending.extend(data);
        Ok(())
    }
    pub fn poll(&mut self) -> io::Result<Option<Frame>> {
        if self.done {
            return Ok(Some(Frame::Finished));
        }
        let finished = self.process.is_finished();
        self.read_pending()?;
        if let Some(pos) = self.pending.iter().position(|b| *b == b'\n') {
            if pos > 1_500_000 {
                return Err(super::unavailable());
            }
            let line = self.pending.drain(..=pos).collect::<Vec<_>>();
            if line == b"Z\n" {
                self.done = true;
                return Ok(Some(Frame::Finished));
            }
            if matches!(line[0], b'P' | b'M') {
                let body = STANDARD
                    .decode(&line[1..pos])
                    .map_err(|_| super::unavailable())?;
                return Ok(Some(if line[0] == b'M' {
                    Frame::Mcp(body)
                } else {
                    Frame::Model(body)
                }));
            }
            if line[0] != b'A' {
                return Err(super::unavailable());
            }
            return Ok(Some(Frame::Line(line[1..pos].to_vec())));
        }
        if finished || self.pending.len() > 1_500_000 {
            return Err(super::unavailable());
        }
        Ok(None)
    }
    /// Close input or stop just this worker tree, then read the supervisor's
    /// collection frame. Agent output is always framed separately.
    pub fn finish(mut self, kill: bool) -> io::Result<(Update, Files)> {
        if !self.done && !self.process.is_finished() {
            self.read_pending()?;
            if needs_signal(&self.pending) {
                let _ = self.process.send(if kill { b"K\n" } else { b"Q\n" });
            }
        }
        let report = self.process.wait()?;
        if report.outcome != super::Outcome::Exited(0) || report.total != report.output.len() as u64
        {
            return Err(super::unavailable());
        }
        let mut wire = report
            .output
            .strip_prefix(super::START)
            .ok_or_else(super::unavailable)?;
        while wire.starts_with(b"A") || wire.starts_with(b"P") || wire.starts_with(b"M") {
            let end = wire
                .iter()
                .position(|b| *b == b'\n')
                .ok_or_else(super::unavailable)?;
            wire = &wire[end + 1..];
        }
        super::writable::decode(wire.strip_prefix(b"Z\n").ok_or_else(super::unavailable)?)
    }
}

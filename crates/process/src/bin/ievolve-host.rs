#[cfg(target_os = "linux")]
#[path = "host/linux.rs"]
mod bridge;

#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    std::process::exit(1);
}

#[cfg(any(windows, target_os = "linux"))]
fn main() {
    match bridge::run() {
        Ok(code) => std::process::exit(code),
        Err(_) => {
            // The underlying error may include private command arguments.
            eprintln!("Process host failed");
            std::process::exit(1);
        }
    }
}

#[cfg(windows)]
mod bridge {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    use std::{
        env,
        ffi::{OsStr, OsString},
        io::{self, Read, Write},
        path::PathBuf,
        sync::mpsc,
        thread,
        time::Duration,
    };

    fn dimension(value: OsString) -> Option<u16> {
        let n = value.to_str()?.parse::<u16>().ok()?;
        (1..=i16::MAX as u16).contains(&n).then_some(n)
    }

    fn arguments() -> Option<(PtySize, CommandBuilder)> {
        let mut args = env::args_os().skip(1);
        let size = PtySize {
            cols: dimension(args.next()?)?,
            rows: dimension(args.next()?)?,
            ..PtySize::default()
        };
        let program = PathBuf::from(args.next()?);
        if !program.is_absolute()
            || !program.extension()?.eq_ignore_ascii_case("exe")
            || program.file_name()?.as_encoded_bytes().contains(&b':')
            || !program.is_file()
        {
            return None;
        }
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        // portable-pty imports additional registry values by default. Only
        // pass the environment supplied by the owner of this job.
        cmd.env_clear();
        for (key, value) in env::vars_os() {
            if key.eq_ignore_ascii_case(OsStr::new("IEVOLVE_PTY_PATH")) {
                cmd.env("PATH", value);
            } else if !key.eq_ignore_ascii_case(OsStr::new("PATH")) {
                cmd.env(key, value);
            }
        }
        Some((size, cmd))
    }

    fn forward_output(
        mut reader: impl Read,
        mut writer: impl Write + Send + 'static,
    ) -> io::Result<()> {
        // portable-pty requests cursor inheritance. Answer ConPTY's startup
        // query before forwarding input so the first keystrokes aren't lost.
        let mut query = [0; 4];
        reader.read_exact(&mut query)?;
        if &query != b"\x1b[6n" {
            return Err(io::ErrorKind::InvalidData.into());
        }
        writer.write_all(b"\x1b[1;1R")?;
        thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut writer);
        });
        let mut bytes = [0; 8192];
        let mut stdout = io::stdout().lock();
        loop {
            let n = reader.read(&mut bytes)?;
            if n == 0 {
                return Ok(());
            }
            stdout.write_all(&bytes[..n])?;
            stdout.flush()?;
        }
    }

    pub(super) fn run() -> io::Result<i32> {
        // portable-pty looks for an optional conpty.dll. Leave the project
        // directory before loading it. The child's cwd is set separately.
        let cwd = env::current_dir()?;
        let helper = env::current_exe()?;
        env::set_current_dir(helper.parent().ok_or(io::ErrorKind::NotFound)?)?;
        let Some((size, mut cmd)) = arguments() else {
            return Ok(2);
        };
        cmd.cwd(cwd);
        let pair = native_pty_system()
            .openpty(size)
            .map_err(io::Error::other)?;
        let reader = pair.master.try_clone_reader().map_err(io::Error::other)?;
        let writer = pair.master.take_writer().map_err(io::Error::other)?;
        let (done, drained) = mpsc::channel();
        thread::spawn(move || {
            let _ = forward_output(reader, writer);
            let _ = done.send(());
        });
        let mut child = pair.slave.spawn_command(cmd).map_err(io::Error::other)?;
        drop(pair.slave);
        let status = child.wait()?;
        // Descendants may keep the terminal open. Let ConPTY flush final
        // output, but never wait indefinitely for ClosePseudoConsole or stdin.
        thread::spawn(move || drop(pair.master));
        let _ = drained.recv_timeout(Duration::from_millis(250));
        Ok(status.exit_code() as i32)
    }
}

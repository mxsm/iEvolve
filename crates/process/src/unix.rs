use super::*;
use nix::{errno::Errno, sys::signal::Signal, unistd::Pid};
use std::{
    fs::File,
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
};

pub(super) struct Tree {
    child: Child,
    done: bool,
}

pub(super) fn spawn(spec: ProcessSpec) -> io::Result<Running> {
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut cmd = Command::new(helper()?);
        cmd.arg(spec.program);
        cmd
    };
    #[cfg(not(target_os = "linux"))]
    let mut command = Command::new(spec.program);
    command
        .args(spec.args)
        .env_clear()
        .envs(spec.env)
        .current_dir(spec.cwd)
        .process_group(0);
    if let Some((cols, rows)) = spec.pty {
        use nix::pty::{Winsize, openpty};
        let pair = openpty(
            Some(&Winsize {
                ws_col: cols,
                ws_row: rows,
                ws_xpixel: 0,
                ws_ypixel: 0,
            }),
            None,
        )?;
        use nix::fcntl::{FcntlArg, FdFlag, fcntl};
        for fd in [&pair.master, &pair.slave] {
            fcntl(fd, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC))?;
        }
        let slave = File::from(pair.slave);
        let master = File::from(pair.master);
        command
            .stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave);
        Ok(Running {
            input: Box::new(master.try_clone()?),
            outputs: vec![Box::new(master)],
            tree: Tree {
                child: command.spawn()?,
                done: false,
            },
        })
    } else {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut tree = Tree {
            child: command.spawn()?,
            done: false,
        };
        let input = tree.child.stdin.take().ok_or_else(missing_pipe)?;
        let out = tree.child.stdout.take().ok_or_else(missing_pipe)?;
        let err = tree.child.stderr.take().ok_or_else(missing_pipe)?;
        Ok(Running {
            tree,
            input: Box::new(input),
            outputs: vec![Box::new(out), Box::new(err)],
        })
    }
}

impl Tree {
    fn pid(&self) -> Pid {
        Pid::from_raw(self.child.id() as i32)
    }

    #[cfg(target_os = "linux")]
    pub(super) fn leader_done(&mut self) -> io::Result<bool> {
        use nix::sys::wait::{Id, WaitPidFlag as Flags, WaitStatus, waitid};
        // Reserve the host PID until we are done sending stop requests.
        Ok(waitid(
            Id::Pid(self.pid()),
            Flags::WEXITED | Flags::WNOHANG | Flags::WNOWAIT,
        )? != WaitStatus::StillAlive)
    }
    #[cfg(not(target_os = "linux"))]
    pub(super) fn leader_done(&mut self) -> io::Result<bool> {
        Ok(self.child.try_wait()?.is_some())
    }
    pub(super) fn finish(&mut self) -> io::Result<std::process::ExitStatus> {
        #[cfg(target_os = "linux")]
        while !self.leader_done()? {
            // The host reaps descendants even after they change process groups.
            // SIGURG is harmless before its signalfd has been installed.
            match nix::sys::signal::kill(self.pid(), Signal::SIGURG) {
                Ok(()) => {}
                Err(Errno::ESRCH) => break,
                Err(err) => return Err(err.into()),
            }
            thread::sleep(Duration::from_millis(5));
        }
        #[cfg(not(target_os = "linux"))]
        match nix::sys::signal::killpg(self.pid(), Signal::SIGKILL) {
            Ok(()) | Err(Errno::ESRCH) => {}
            Err(e) => return Err(e.into()),
        }
        let status = self.child.wait()?;
        self.done = true;
        Ok(status)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.finish();
        }
    }
}

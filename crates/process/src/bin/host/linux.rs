//! A dedicated single-threaded subreaper per command. Neither sibling jobs nor
//! the application's unrelated children can be adopted here.
use nix::{
    errno::Errno,
    sys::{
        prctl::set_child_subreaper,
        signal::{SigSet, Signal, kill},
        signalfd::{SfdFlags, SignalFd},
        wait::{WaitPidFlag, WaitStatus, waitpid},
    },
    unistd::{Pid, getppid},
};
use std::{fs, io, os::unix::process::ExitStatusExt, process::Command, thread, time::Duration};

const CHILDREN: &str = "/proc/thread-self/children";
const POLL: Duration = Duration::from_millis(5);

fn reap() -> io::Result<()> {
    loop {
        match waitpid(None, Some(WaitPidFlag::WNOHANG)) {
            Err(Errno::ECHILD) => return Ok(()),
            Err(Errno::EINTR) => continue,
            Err(e) => return Err(e.into()),
            Ok(WaitStatus::StillAlive) => {}
            Ok(_) => continue,
        }
        // Only our direct children. No other thread can reap or recycle
        // their PIDs between the read and kill. Repeat for newly adopted orphans.
        for word in fs::read_to_string(CHILDREN)?.split_whitespace() {
            let id = word.parse::<i32>().map_err(io::Error::other)?;
            if id <= 1 {
                return Err(io::Error::other("invalid child id"));
            }
            match kill(Pid::from_raw(id), Signal::SIGKILL) {
                Ok(()) | Err(Errno::ESRCH) => {}
                Err(e) => return Err(e.into()),
            }
        }
        thread::sleep(POLL);
    }
}

pub(super) fn run() -> io::Result<i32> {
    let owner = getppid();
    let mut args = std::env::args_os().skip(1);
    let exe = args.next().ok_or(io::ErrorKind::InvalidInput)?;
    if !std::path::Path::new(&exe).is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    set_child_subreaper(true)?;
    fs::read_to_string(CHILDREN)?;
    let mut mask = SigSet::empty();
    mask.add(Signal::SIGURG);
    let stop = SignalFd::with_flags(&mask, SfdFlags::SFD_NONBLOCK | SfdFlags::SFD_CLOEXEC)?;
    let mut child = Command::new(exe).args(args).spawn()?;
    let result = (|| {
        // Do not let the command inherit a blocked signal.
        mask.thread_block()?;
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status
                    .code()
                    .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)));
            }
            if owner != getppid() || stop.read_signal()?.is_some() {
                return Ok(1);
            }
            thread::sleep(POLL);
        }
    })();
    reap()?;
    result
}

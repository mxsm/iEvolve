use super::*;
use process_wrap::std::{ChildWrapper, CommandWrap, CreationFlags, JobObject, KillOnDrop};
use std::{
    any::Any,
    process::{Child, Command, Stdio},
};

pub(super) struct Tree(Box<dyn ChildWrapper>);

pub(super) fn spawn(spec: ProcessSpec) -> io::Result<Running> {
    let (exe, entry) = launcher::resolve(&spec.program)?;
    let root =
        std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("missing SystemRoot"))?;
    let mut command = if let Some((cols, rows)) = spec.pty {
        let mut command = Command::new(helper()?);
        command.arg(cols.to_string()).arg(rows.to_string()).arg(exe);
        command
    } else {
        Command::new(exe)
    };
    command
        .env_clear()
        .env("SystemRoot", &root)
        .current_dir(spec.cwd);
    for (name, value) in spec.env {
        if name.eq_ignore_ascii_case("SystemRoot") || name.eq_ignore_ascii_case("IEVOLVE_PTY_PATH")
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "reserved environment variable",
            ));
        }
        if spec.pty.is_some() && name.eq_ignore_ascii_case("PATH") {
            command.env("IEVOLVE_PTY_PATH", value);
        } else {
            command.env(name, value);
        }
    }
    if spec.pty.is_some() {
        command.env("PATH", PathBuf::from(root).join("System32"));
    }
    command
        .args(entry)
        .args(spec.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // process-wrap suspends the leader until assignment. KillOnDrop sets
    // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE as well as covering setup errors.
    // Redirection alone still leaves CONIN$ attached. A launcher such as
    // wsl.exe can change input processing and swallow the controller's Esc.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = CommandWrap::from(command)
        .wrap(CreationFlags(CREATE_NO_WINDOW))
        .wrap(JobObject)
        .wrap(KillOnDrop)
        .spawn()?;
    let input = child.stdin().take().ok_or_else(missing_pipe)?;
    let out = child.stdout().take().ok_or_else(missing_pipe)?;
    let err = child.stderr().take().ok_or_else(missing_pipe)?;
    Ok(Running {
        tree: Tree(child),
        input: Box::new(input),
        outputs: vec![Box::new(out), Box::new(err)],
    })
}

impl Tree {
    pub(super) fn leader_done(&mut self) -> io::Result<bool> {
        // JobObject::try_wait waits for descendants too. Poll the native
        // leader so an orphaned descendant cannot delay a normal exit.
        let mut node = self.0.as_mut();
        while !(node as &dyn Any).is::<Child>() {
            node = node.inner_mut();
        }
        Ok(node.try_wait()?.is_some())
    }

    pub(super) fn finish(&mut self) -> io::Result<std::process::ExitStatus> {
        self.0.start_kill()?;
        self.0.wait()
    }
}

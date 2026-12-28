use crate::confirm::{self, attended};
use ievolve_core::{AgentEvent, RunError};
use ievolve_runtime::{ApprovalReply, Control, Offer, User};
use std::{
    io::{self, BufRead, Write},
    process,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

struct Terminal;

/// A task that includes piped text. Nobody can answer, and the text was not typed.
struct Piped;

impl User for Piped {
    fn pasted(&self) -> bool {
        true
    }
}

static ASKING: AtomicBool = AtomicBool::new(false);

/// Stop the task on Ctrl+C and keep the work that is already done. Exit at once
/// on a second Ctrl+C, or while a question waits for an answer.
pub(super) fn stop_on_interrupt(control: Control) {
    thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        runtime.block_on(async {
            if tokio::signal::ctrl_c().await.is_err() {
                return;
            }
            if ASKING.load(Ordering::Acquire) {
                process::exit(INTERRUPTED.into());
            }
            control.cancel();
            eprintln!("Stopping. Press Ctrl+C again to exit now.");
            let _ = tokio::signal::ctrl_c().await;
            process::exit(INTERRUPTED.into());
        });
    });
}

pub(super) const INTERRUPTED: u8 = 130;

/// The person who can answer while a task runs.
pub(super) fn user(piped: bool) -> Option<&'static dyn User> {
    if piped {
        Some(&Piped)
    } else if attended() {
        Some(&Terminal)
    } else {
        None
    }
}

impl User for Terminal {
    fn interactive(&self) -> bool {
        attended()
    }
    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError> {
        match event {
            AgentEvent::Question { .. } => ask(event),
            _ => Ok(None),
        }
    }
    fn approve(&self, event: &AgentEvent, _: Offer<'_>) -> Result<Option<ApprovalReply>, RunError> {
        let AgentEvent::ApprovalRequested { .. } = event else {
            return Ok(None);
        };
        Ok(ask(event)?.map(|text| ApprovalReply::typed(&text)))
    }
}

fn ask(event: &AgentEvent) -> Result<Option<String>, RunError> {
    if !attended() {
        return Ok(None);
    }
    ASKING.store(true, Ordering::Release);
    let answer = prompt(event, io::stdin().lock(), io::stderr().lock());
    ASKING.store(false, Ordering::Release);
    answer.map_err(|_| RunError {
        code: "input_failed".into(),
    })
}

fn prompt(
    event: &AgentEvent,
    input: impl BufRead,
    mut out: impl Write,
) -> io::Result<Option<String>> {
    // Quote untrusted content, including controls, before writing it to the terminal.
    match event {
        AgentEvent::ApprovalRequested { request, effects } => {
            writeln!(out, "Request  {request:?}")?;
            writeln!(out, "Effects  {effects:?}")?;
            write!(
                out,
                "Approve this request? Type yes to approve or no with an optional reason [no] "
            )?;
        }
        AgentEvent::Question { question, options } => {
            writeln!(out, "Model question  {question:?}")?;
            for option in options {
                writeln!(out, "  - {option:?}")?;
            }
            write!(out, "Your answer (no permissions granted) > ")?;
        }
        _ => return Ok(None),
    }
    out.flush()?;
    confirm::line(input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_core::Effect;
    use std::{
        io::IsTerminal,
        process::{Command, Stdio},
    };

    fn approval() -> AgentEvent {
        AgentEvent::ApprovalRequested {
            request: format!("{}\n\x1b[2J\u{202e}end", "a".repeat(6000)),
            effects: vec![Effect::Write("src/lib.rs".into())],
        }
    }

    #[test]
    fn approvals_require_exact_yes_and_show_all_details_safely() -> io::Result<()> {
        for (input, expected) in [
            ("yes\n", true),
            ("yes\r\n", true),
            (" yes\n", false),
            ("yes \n", false),
            ("YES\n", false),
            ("\n", false),
        ] {
            let mut out = Vec::new();
            let answer = prompt(&approval(), input.as_bytes(), &mut out)?;
            assert_eq!(
                answer.map(|text| ApprovalReply::typed(&text).allows()),
                Some(expected)
            );
            let text = String::from_utf8_lossy(&out);
            assert!(
                text.contains("Approve") && text.contains("end") && text.contains("src/lib.rs")
            );
            assert!(text.contains(&"a".repeat(6000)));
            assert!(!text.contains(['\x1b', '\u{202e}']));
        }
        assert_eq!(prompt(&approval(), io::empty(), io::sink())?, None);
        Ok(())
    }

    #[test]
    fn model_questions_are_distinct_from_permission_prompts() -> io::Result<()> {
        let event = AgentEvent::Question {
            question: "Which?\x1b".into(),
            options: vec!["a\nb".into(), "文档".into()],
        };
        let mut out = Vec::new();
        assert_eq!(
            prompt(&event, &b" free text \r\n"[..], &mut out)?.as_deref(),
            Some(" free text ")
        );
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Model question") && text.contains("文档"));
        assert!(!text.contains("Approve") && !text.contains('\x1b') && !text.contains("a\nb"));
        Ok(())
    }

    #[test]
    fn piped_yes_cannot_approve() -> Result<(), Box<dyn std::error::Error>> {
        if std::env::var_os("IEVOLVE_TEST_PIPE").is_some() && !io::stdin().is_terminal() {
            assert!(user(false).is_none());
            assert_eq!(Terminal.approve(&approval(), Offer::default())?, None);
            let mut remaining = String::new();
            io::stdin().read_line(&mut remaining)?;
            assert_eq!(remaining, "yes\n");
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let mut child = Command::new(std::env::current_exe()?)
            .current_dir(dir.path())
            .env_clear()
            .env("IEVOLVE_TEST_PIPE", "1")
            .args(["--exact", "interactive::tests::piped_yes_cannot_approve"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or("missing input pipe")?
            .write_all(b"yes\n")?;
        let result = child.wait_with_output()?;
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
        Ok(())
    }
}

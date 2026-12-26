use ievolve_core::{AgentEvent, RunError};
use ievolve_runtime::User;
use std::io::{self, BufRead, IsTerminal, Write};

struct Terminal;

pub(super) fn user() -> Option<&'static dyn User> {
    if io::stdin().is_terminal() && io::stderr().is_terminal() {
        Some(&Terminal)
    } else {
        None
    }
}

impl User for Terminal {
    fn interactive(&self) -> bool {
        user().is_some()
    }
    fn answer(&self, event: &AgentEvent) -> Result<Option<String>, RunError> {
        if user().is_none() {
            return Ok(None);
        }
        prompt(event, io::stdin().lock(), io::stderr().lock()).map_err(|_| RunError {
            code: "input_failed".into(),
        })
    }
}

fn prompt(
    event: &AgentEvent,
    mut input: impl BufRead,
    mut out: impl Write,
) -> io::Result<Option<String>> {
    // Quote untrusted content, including controls, before writing it to the terminal.
    let approval = match event {
        AgentEvent::ApprovalRequested { request, effects } => {
            writeln!(out, "Request  {request:?}")?;
            writeln!(out, "Effects  {effects:?}")?;
            write!(
                out,
                "Approve this request? Type yes to approve or no with an optional reason [no] "
            )?;
            true
        }
        AgentEvent::Question { question, options } => {
            writeln!(out, "Model question  {question:?}")?;
            for option in options {
                writeln!(out, "  - {option:?}")?;
            }
            write!(out, "Your answer (no permissions granted) > ")?;
            false
        }
        _ => return Ok(None),
    };
    out.flush()?;
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    if let Some(body) = line.strip_suffix('\n') {
        line.truncate(body.strip_suffix('\r').unwrap_or(body).len());
    }
    if approval && line != "yes" && !line.starts_with("no ") {
        return Ok(Some("no".into()));
    }
    Ok(Some(line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ievolve_core::Effect;
    use std::process::{Command, Stdio};

    fn approval() -> AgentEvent {
        AgentEvent::ApprovalRequested {
            request: format!("{}\n\x1b[2J\u{202e}end", "a".repeat(6000)),
            effects: vec![Effect::Write("src/lib.rs".into())],
        }
    }

    #[test]
    fn approvals_require_exact_yes_and_show_all_details_safely() -> io::Result<()> {
        for (input, expected) in [
            ("yes\n", "yes"),
            ("yes\r\n", "yes"),
            (" yes\n", "no"),
            ("yes \n", "no"),
            ("YES\n", "no"),
            ("\n", "no"),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                prompt(&approval(), input.as_bytes(), &mut out)?.as_deref(),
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
            assert!(user().is_none());
            assert_eq!(Terminal.answer(&approval())?, None);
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

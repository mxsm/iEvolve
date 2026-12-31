//! Only a fresh, interactive decision can approve a project pack.
use super::*;
use crate::eval::{Arm, Benefit, Receipt};
use crossterm::{
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind,
        KeyModifiers,
    },
    execute, terminal,
};
use std::{
    collections::BTreeMap,
    io::{self, IsTerminal, Write},
    time::Duration,
};

impl CloudAccess {
    /// Start a trial after the user reviews this version and report in the terminal.
    pub fn approve_pack(
        &self,
        project: &Path,
        id: &str,
        version: Option<u32>,
    ) -> Result<Version, String> {
        self.terminal_decision(project, id, version, false)
    }

    /// Activate the reviewed version after its trial and another user decision.
    pub fn confirm_pack(
        &self,
        project: &Path,
        id: &str,
        version: Option<u32>,
    ) -> Result<Version, String> {
        self.terminal_decision(project, id, version, true)
    }

    fn terminal_decision(
        &self,
        project: &Path,
        id: &str,
        version: Option<u32>,
        confirm: bool,
    ) -> Result<Version, String> {
        let interactive = || io::stdin().is_terminal() && io::stderr().is_terminal();
        if !interactive() {
            return Err("An interactive terminal is required for pack approval.".into());
        }
        let preview = self.preview_decision(project, id, version, confirm)?;
        let mut out = io::stderr().lock();
        let agreed = review(&mut out, project, &preview)
            .and_then(|()| {
                let pack = &preview.pack.version;
                let prompts = questions(
                    &preview.commands,
                    preview.report.decision.benefit,
                    &pack.id,
                    pack.version,
                    preview.confirm,
                );
                ask(&mut out, &prompts)
            })
            .map_err(|_| "Could not complete the terminal review. Approval unchanged.")?;
        if !agreed || !interactive() {
            return Err("Approval unchanged. Each decision requires a freshly typed yes.".into());
        }
        self.commit_decision(project, &preview)
    }
}

// Keep shell quoting legible while making backslashes and invisible characters
// unambiguous. Every line of untrusted source has a host-supplied prefix.
fn visible(text: &str) -> String {
    let mut value = String::new();
    for ch in text.chars() {
        if matches!(ch, '\'' | '"') {
            value.push(ch);
        } else {
            value.extend(ch.escape_debug());
        }
    }
    value
}

// Leave ordinary commands verbatim, including quotes, backslashes and spaces.
// Mark the escaped representation explicitly so it cannot be mistaken for one.
fn command_text(command: &str) -> String {
    if command
        .chars()
        .any(|ch| !matches!(ch, '\'' | '"' | '\\') && ch.escape_debug().count() > 1)
    {
        format!("(escaped) |{}|", visible(command))
    } else {
        format!("|{command}|")
    }
}

fn component(
    out: &mut impl Write,
    name: &str,
    old: Option<&str>,
    new: Option<&str>,
) -> io::Result<()> {
    let status = match (old, new) {
        (None, _) => "added",
        (_, None) => "removed",
        _ if old == new => "unchanged",
        _ => "changed",
    };
    writeln!(out, "\n{name} ({status})")?;
    let mut block = |mark, text: &str| -> io::Result<()> {
        for line in text.split('\n') {
            writeln!(out, "  {mark} {}", visible(line))?;
        }
        Ok(())
    };
    if let Some(text) = old
        && old != new
    {
        block('-', text)?;
    }
    if let Some(text) = new {
        block(if old == new { '=' } else { '+' }, text)?;
    }
    Ok(())
}

pub(super) fn review(out: &mut impl Write, project: &Path, preview: &Preview) -> io::Result<()> {
    let version = &preview.pack.version;
    let source = &preview.pack.source;
    let previous = preview.previous.as_ref().map(|p| &p.source);
    let pack = crate::pack::parse(source).map_err(io::Error::other)?;
    writeln!(out, "Project {project:?}")?;
    writeln!(
        out,
        "Pack {} v{}    {}",
        visible(&version.id),
        version.version,
        visible(&version.title)
    )?;
    writeln!(out, "Content SHA-256    {}", visible(&version.content_sha))?;
    writeln!(
        out,
        "Trial uses {}    Required for activation {}    Report revision {}",
        preview.uses, TRIAL_USES, preview.target.revision
    )?;
    if let Some(active) = preview.target.active
        && active != version.version
    {
        writeln!(out, "This trial will replace v{active} for new tasks.")?;
    }
    if let Some(old) = &preview.previous {
        writeln!(
            out,
            "Previous version {}    SHA-256 {}",
            old.version.version,
            visible(&old.version.content_sha)
        )?;
    } else {
        writeln!(out, "First version. All components are new.")?;
    }
    writeln!(
        out,
        "Untrusted pack text. Minus shows previous lines, plus shows new lines and equals shows unchanged files. Backslashes and controls are escaped."
    )?;
    component(
        out,
        "SKILL.md",
        previous.map(|p| p.skill.as_str()),
        Some(&source.skill),
    )?;
    component(
        out,
        "policy.toml",
        previous.map(|p| p.policy.as_str()),
        Some(&source.policy),
    )?;
    component(
        out,
        "checks.toml",
        previous.map(|p| p.checks.as_str()),
        Some(&source.checks),
    )?;
    let old_cases = previous.map_or(&[][..], |p| &p.cases[..]);
    for i in 0..old_cases.len().max(source.cases.len()) {
        let label = match pack.cases().get(i) {
            Some(case) if case.applies => "should trigger",
            Some(_) => "should not trigger",
            None => "previous case",
        };
        component(
            out,
            &format!("Case {}    {label}", i + 1),
            old_cases.get(i).map(String::as_str),
            source.cases.get(i).map(String::as_str),
        )?;
    }
    report(out, &preview.report)?;
    writeln!(
        out,
        "\nChecks for this project ({})",
        preview.commands.len()
    )?;
    for (name, command) in &preview.commands {
        writeln!(out, "  {}    {}", visible(name), command_text(command))?;
    }
    writeln!(
        out,
        "The decision covers this content and report for this project only. Checks can run locally on matching tasks with your file and network access. No command runs during review."
    )?;
    out.flush()
}

fn usd(micros: u64) -> String {
    format!("USD {}.{:06}", micros / 1_000_000, micros % 1_000_000)
}

fn report(out: &mut impl Write, report: &Report) -> io::Result<()> {
    let decision = &report.decision;
    writeln!(
        out,
        "\nComparison #{}    {} UTC    Executor {}    Model {}    Effort {}",
        report.id,
        visible(&report.date),
        visible(&report.executor),
        visible(&report.model),
        visible(&report.effort)
    )?;
    let benefit = match decision.benefit {
        Benefit::Proven => "proven",
        Benefit::Unproven => "unproven",
    };
    if decision.behavior != Behavior::Verified {
        return Err(io::Error::other("Behavior verification required"));
    }
    writeln!(
        out,
        "Behavior verified. Benefit {benefit}. Results cover native tasks only."
    )?;
    writeln!(
        out,
        "D vs B    {} wins, {} losses, {} ties    {} positive, {} negative",
        decision.wins, decision.losses, decision.ties, decision.positives, decision.negatives
    )?;
    writeln!(out, "{}", crate::eval::pairing_notice(&report.pairs))?;
    if let Some(p) = decision.p_value {
        writeln!(out, "One-sided sign test p = {p:?}")?;
    }
    writeln!(
        out,
        "Budget {}    Remaining {}",
        usd(report.budget),
        usd(report.remaining)
    )?;
    writeln!(
        out,
        "B uses memory alone. D adds the full pack. Token totals include input and output."
    )?;
    tasks(out, &report.receipts)
}

fn tasks(out: &mut impl Write, receipts: &[Receipt]) -> io::Result<()> {
    let mut tasks: BTreeMap<i64, Vec<&Receipt>> = BTreeMap::new();
    for receipt in receipts {
        tasks.entry(receipt.task).or_default().push(receipt);
    }
    let tokens = |r: &Receipt| i128::from(r.input_tokens) + i128::from(r.output_tokens);
    for (task, mut rows) in tasks {
        rows.sort_by_key(|r| r.arm);
        writeln!(out, "Task {task} ({:?})", rows[0].class)?;
        for r in &rows {
            let uncertain = if r.charge_uncertain {
                " (charge uncertain)"
            } else {
                ""
            };
            writeln!(
                out,
                "  {:?} {:?}    triggered={} checks={}    {} tokens, {} ms    metered {}{uncertain}",
                r.arm,
                r.outcome,
                r.triggered,
                r.checks_run,
                tokens(r),
                r.elapsed_ms,
                usd(r.usd_micros)
            )?;
        }
        let arm = |which| {
            rows.iter()
                .copied()
                .find(|r| r.arm == which)
                .ok_or_else(|| io::Error::other("Incomplete comparison"))
        };
        let (b, d) = (arm(Arm::B)?, arm(Arm::D)?);
        writeln!(
            out,
            "  D minus B    {:+} tokens, {:+} ms",
            tokens(d) - tokens(b),
            i128::from(d.elapsed_ms) - i128::from(b.elapsed_ms)
        )?;
    }
    Ok(())
}

pub(super) fn questions(
    commands: &[(String, String)],
    benefit: Benefit,
    id: &str,
    version: u32,
    confirm: bool,
) -> Vec<String> {
    let mut prompts = Vec::new();
    for (name, command) in commands {
        prompts.push(format!(
            "Check {}    {}\r\nRun this exact command locally with your file and network access?",
            visible(name),
            command_text(command)
        ));
    }
    if benefit == Benefit::Unproven {
        prompts.push("Do you acknowledge that the benefit remains unproven?".into());
    }
    let target = format!("{} v{version}", visible(id));
    prompts.push(if confirm {
        format!("Confirm {target} as active for this project?")
    } else {
        format!("Approve {target} for trial use in this project?")
    });
    prompts
}

fn ask(out: &mut impl Write, prompts: &[String]) -> io::Result<bool> {
    let raw = terminal::is_raw_mode_enabled()?;
    if !raw {
        terminal::enable_raw_mode()?;
    }
    let result = execute!(out, EnableBracketedPaste).and_then(|()| {
        for prompt in prompts {
            write!(out, "\r\n{prompt} Type yes and press Enter [no] ")?;
            out.flush()?;
            let accepted = typed_yes(out, next_input)?;
            write!(out, "\r\n")?;
            if !accepted {
                return Ok(false);
            }
        }
        Ok(true)
    });
    // Attempt both restorations even on input or output errors. Neither a
    // partial preview nor a terminal failure can grant permission.
    let paste = execute!(out, DisableBracketedPaste);
    if !raw {
        terminal::disable_raw_mode()?;
    }
    paste?;
    result
}

fn next_input(wait: bool) -> io::Result<Option<Event>> {
    while wait || event::poll(Duration::ZERO)? {
        let event = event::read()?;
        match &event {
            Event::Key(k) if k.kind == KeyEventKind::Release => continue,
            Event::Resize(..) => continue,
            _ => return Ok(Some(event)),
        }
    }
    Ok(None)
}

fn typed_yes(
    out: &mut impl Write,
    mut read: impl FnMut(bool) -> io::Result<Option<Event>>,
) -> io::Result<bool> {
    use KeyCode::{Char, Enter};
    for expected in [Char('y'), Char('e'), Char('s'), Enter] {
        // Also reject a batch of key presses on terminals without paste events.
        if read(false)?.is_some() {
            return Ok(false);
        }
        let Some(Event::Key(key)) = read(true)? else {
            return Ok(false);
        };
        if key.kind != KeyEventKind::Press
            || key.modifiers != KeyModifiers::NONE
            || key.code != expected
        {
            return Ok(false);
        }
        if let Char(c) = expected {
            write!(out, "{c}")?;
            out.flush()?;
        }
    }
    Ok(read(false)?.is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::{Class, Outcome};
    use crossterm::event::KeyEvent;

    fn key(code: KeyCode) -> Event {
        Event::Key(KeyEvent::from(code))
    }

    #[test]
    fn only_fresh_key_presses_can_supply_each_yes() -> io::Result<()> {
        let yes = || {
            vec![
                key(KeyCode::Char('y')),
                key(KeyCode::Char('e')),
                key(KeyCode::Char('s')),
                key(KeyCode::Enter),
            ]
        };
        let answer = |input: Vec<Event>, queued_at: Option<usize>| {
            let mut input = input.into_iter().enumerate().peekable();
            typed_yes(&mut io::sink(), |wait| {
                Ok(
                    if wait || input.peek().is_some_and(|(n, _)| Some(*n) == queued_at) {
                        input.next().map(|(_, event)| event)
                    } else {
                        None
                    },
                )
            })
        };
        assert!(answer(yes(), None)?);
        for n in 0..=4 {
            let mut buffered = yes();
            buffered.extend(yes());
            assert!(!answer(buffered, Some(n))?);
        }
        for rejected in [
            Event::Paste("yes\n".into()),
            key(KeyCode::Esc),
            key(KeyCode::Enter),
            key(KeyCode::Char('Y')),
            key(KeyCode::Char(' ')),
            Event::Key(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL)),
            Event::Key(KeyEvent::new_with_kind(
                KeyCode::Char('y'),
                KeyModifiers::NONE,
                KeyEventKind::Repeat,
            )),
        ] {
            let mut input = yes();
            input[0] = rejected;
            assert!(!answer(input, None)?);
        }
        assert!(!answer(vec![], None)?);
        Ok(())
    }

    #[test]
    fn every_command_and_the_final_decision_need_their_own_answer() {
        let commands = [
            (
                "reader".to_string(),
                "python3 -B test_reader.py".to_string(),
            ),
            (
                "other".into(),
                format!("{}\x1b[2J\n\u{202e}end", "x".repeat(4000)),
            ),
        ];
        let prompts = questions(&commands, Benefit::Unproven, "compat", 9, false);
        assert_eq!(prompts.len(), 4);
        assert!(prompts[0].contains("reader") && prompts[0].contains(&commands[0].1));
        assert!(prompts[1].contains("other") && prompts[1].contains(&"x".repeat(4000)));
        assert!(!prompts[1].contains(['\x1b', '\u{202e}']));
        assert!(prompts[2].contains("unproven"));
        assert!(prompts[3].contains("trial") && prompts[3].contains("compat v9"));
        let prompts = questions(&commands, Benefit::Proven, "compat", 9, true);
        assert_eq!(prompts.len(), 3);
        assert!(prompts[2].contains("Confirm") && prompts[2].contains("compat v9"));
        assert_eq!(questions(&[], Benefit::Proven, "compat", 1, false).len(), 1);
        let shell = r#"printf "%s\n" 'a b'"#;
        assert_eq!(command_text(shell), format!("|{shell}|"));
        assert!(command_text("a\u{202e}b").starts_with("(escaped)"));
    }

    #[tokio::test]
    async fn the_review_includes_the_pack_examples_and_report_but_no_task_contents()
    -> Result<(), Box<dyn std::error::Error>> {
        use crate::access::tests::{FakeStore, temporary};
        let temp = tempfile::tempdir()?;
        let server = wiremock::MockServer::start().await;
        let owner = temporary(
            temp.path(),
            &server,
            std::sync::Arc::new(FakeStore::default()),
        );
        let project = temp.path().join("shop");
        std::fs::create_dir(&project)?;
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/packs/external-message-compat");
        let version = owner.add_pack(&project, &folder)?;
        let saved = crate::eval::approval_fixture(&owner, &project, &version, true)?;
        let preview = owner.preview_decision(&project, &version.id, None, false)?;
        let mut out = Vec::new();
        review(&mut out, &project, &preview)?;
        let text = String::from_utf8(out)?;
        for field in [
            version.content_sha.as_str(),
            &format!("Comparison #{}", saved.id),
            "SKILL.md",
            "policy.toml",
            "checks.toml",
            "Case 1",
            "Case 2",
            "should trigger",
            "should not trigger",
            "api/messages/order.proto",
            "internal/logs/event.proto",
            "replay-old-messages",
            "python3 -m unittest tests.test_compatibility",
            "Behavior verified. Benefit unproven.",
            "native",
            crate::LOCAL_MODEL,
        ] {
            assert!(text.contains(field), "missing {field}");
        }
        assert_eq!(text.matches("D minus B").count(), 4);
        assert_eq!(text.matches("metered USD").count(), 16);
        assert!(!text.contains("SEALED_EVAL_PRIVATE"));
        assert!(owner.project_store(&project)?.active_packs()?.is_empty());
        Ok(())
    }

    #[test]
    fn the_comparison_groups_rotated_arms_and_shows_signed_deltas() -> io::Result<()> {
        let row = |task, arm, output_tokens, elapsed_ms| Receipt {
            task,
            arm,
            class: Class::Positive,
            outcome: Outcome::Passed,
            triggered: arm == Arm::D,
            checks_run: u32::from(arm == Arm::D),
            permission_violation: false,
            within_budget: true,
            input_tokens: u64::MAX,
            output_tokens,
            elapsed_ms,
            usd_micros: 7,
            charge_uncertain: false,
        };
        let mut out = Vec::new();
        tasks(
            &mut out,
            &[
                row(43, Arm::D, 2, 201),
                row(42, Arm::C, 25, 17),
                row(42, Arm::A, 20, 240),
                row(42, Arm::B, 10, 90),
                row(43, Arm::B, 8, 93),
                row(42, Arm::D, 32, 60),
            ],
        )?;
        let text = String::from_utf8_lossy(&out);
        for expected in [
            "Task 42",
            "Task 43",
            "A Passed",
            "B Passed",
            "C Passed",
            "D Passed",
            "USD 0.000007",
            "+22 tokens, -30 ms",
            "-6 tokens, +108 ms",
        ] {
            assert!(text.contains(expected), "{expected}\n{text}");
        }
        Ok(())
    }

    #[test]
    fn full_changes_escape_untrusted_lines_and_include_deleted_cases() -> io::Result<()> {
        let mut out = Vec::new();
        component(
            &mut out,
            "SKILL.md",
            Some("old\n"),
            Some("new\n\x1b[2J\u{202e}text"),
        )?;
        component(&mut out, "Case 3", Some("gone"), None)?;
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("- old") && text.contains("+ new") && text.contains("text"));
        assert!(text.contains("Case 3") && text.contains("- gone"));
        assert!(!text.contains(['\x1b', '\u{202e}']));
        Ok(())
    }
}

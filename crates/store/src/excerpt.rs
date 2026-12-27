//! Fit a piece of evidence into a prompt without losing its point.
use crate::evidence::Kind;
use serde::Deserialize;

/// Marks left out text. A quote must not reach across it.
pub(crate) const GAP: &str = "\n[...]\n";

fn cost(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' => 2,
        '\0'..='\x1f' => 6,
        _ => c.len_utf8(),
    }
}

/// Bytes of the text inside a JSON string.
pub(crate) fn size(text: &str) -> usize {
    text.chars().map(cost).sum()
}

fn head(text: &str, mut room: usize) -> &str {
    let end = text
        .char_indices()
        .find(|(_, c)| match room.checked_sub(cost(*c)) {
            Some(left) => {
                room = left;
                false
            }
            None => true,
        })
        .map_or(text.len(), |(i, _)| i);
    &text[..end]
}

fn tail(text: &str, mut room: usize) -> &str {
    let mut start = text.len();
    for (i, c) in text.char_indices().rev() {
        let Some(left) = room.checked_sub(cost(c)) else {
            break;
        };
        room = left;
        start = i;
    }
    &text[start..]
}

/// The first line that reports a problem, with one line before it.
fn problem(output: &str) -> Option<usize> {
    let (mut offset, mut previous) = (0, 0);
    for line in output.split_inclusive('\n') {
        let text = line.trim_end().to_lowercase();
        if [
            "error",
            "fail",
            "panic",
            "assert",
            "exception",
            "traceback",
            "not ok",
        ]
        .iter()
        .any(|word| text.contains(word))
            && !text.contains("0 failed")
            && !text.contains("0 errors")
            && !text.ends_with("... ok")
        {
            return Some(previous);
        }
        previous = offset;
        offset += line.len();
    }
    None
}

/// Prefer the first problem and the end of a command's output.
fn output(text: &str, room: usize) -> String {
    if size(text) <= room {
        return text.into();
    }
    let Some(start) = problem(text) else {
        return tail(text, room).into();
    };
    if size(&text[start..]) <= room {
        return tail(text, room).into();
    }
    let end = tail(text, room / 3);
    let first = head(&text[start..], room.saturating_sub(size(end) + size(GAP)));
    if start + first.len() >= text.len() - end.len() {
        return tail(text, room).into();
    }
    format!("{first}{GAP}{end}")
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Criterion {
    requirement: String,
    command: String,
}

#[derive(Deserialize)]
struct Check {
    #[serde(default)]
    check: Criterion,
    verdict: String,
    #[serde(default)]
    output: String,
}

fn check(value: &Check, room: usize) -> String {
    let parts = [
        &value.check.requirement,
        &value.check.command,
        &value.verdict,
    ];
    let title = parts
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(|s| head(s, room / 6))
        .collect::<Vec<_>>()
        .join(" | ");
    let left = room.saturating_sub(size(&title) + 2);
    format!("{title}\n{}", output(&value.output, left))
}

/// Text that fits stays unchanged. `room` counts bytes inside a JSON string.
pub(crate) fn excerpt(kind: Kind, text: &str, room: usize) -> String {
    if text.contains("PRIVATE KEY-----") {
        return "[REDACTED]".into();
    }
    if size(text) <= room {
        return text.into();
    }
    // A repair holds the failed check and then the passed one.
    let failed = match kind {
        Kind::Check => serde_json::from_str::<Check>(text).ok(),
        Kind::Repair => serde_json::from_str::<Vec<Check>>(text)
            .ok()
            .and_then(|checks| checks.into_iter().next()),
        _ => None,
    };
    let Some(value) = failed else {
        return head(text, room).into();
    };
    let note = if kind == Kind::Repair {
        "Passed after a repair. It first reported: "
    } else {
        ""
    };
    format!("{note}{}", check(&value, room.saturating_sub(note.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run() -> String {
        let cases = (0..13).map(|i| format!("test totals::case_{i} ... ok\n"));
        format!(
            "   Compiling cart v0.1.0 (/work/project)\n    Finished `test` profile\n     Running unittests src/lib.rs\n\nrunning 14 tests\n{}test totals::empty_cart ... FAILED\n\nfailures:\n\n---- totals::empty_cart stdout ----\nthread 'totals::empty_cart' panicked at src/lib.rs:41:9:\nassertion failed: total(&[]) == 0\n{}test result: FAILED. 13 passed; 1 failed\n",
            cases.collect::<String>(),
            "note: a long trace line follows here\n".repeat(120)
        )
    }

    #[test]
    fn a_failed_check_keeps_the_failure_instead_of_the_build_log() {
        let body = |output: &str| {
            serde_json::json!({"check":{"requirement":"Tests pass","command":"cargo test"},
                "started_ms":1,"duration_ms":2,"verdict":"failed","output":output})
        };
        for room in [360, 1500, 3000] {
            for (kind, text) in [
                (Kind::Check, body(&run()).to_string()),
                (
                    Kind::Repair,
                    serde_json::json!([body(&run()), body("ok")]).to_string(),
                ),
            ] {
                let short = excerpt(kind, &text, room);
                assert!(size(&short) <= room, "{room}");
                assert!(short.contains("Tests pass | cargo test | failed"));
                assert!(short.contains("totals::empty_cart ... FAILED"), "{short}");
                assert!(short.contains("1 failed"), "{short}");
                assert!(!short.contains("Compiling"));
                if room > 360 {
                    assert!(short.contains("assertion failed: total(&[]) == 0"));
                }
            }
        }
        let quiet = "line\n".repeat(400) + "last words";
        assert!(excerpt(Kind::Check, &body(&quiet).to_string(), 400).ends_with("last words"));
    }

    #[test]
    fn short_or_unknown_text_stays_verbatim_and_secrets_never_leave() {
        let check = r#"{"verdict":"failed","output":"error"}"#;
        assert_eq!(excerpt(Kind::Check, check, 100), check);
        assert_eq!(excerpt(Kind::Goal, "é\"\n文", 9), "é\"\n文");
        assert_eq!(excerpt(Kind::Goal, "é\"\n文", 8), "é\"\n");
        assert_eq!(excerpt(Kind::Check, "not json at all", 3), "not");
        let key = "-----BEGIN PRIVATE KEY-----";
        assert_eq!(excerpt(Kind::Paste, key, 1000), "[REDACTED]");
    }
}

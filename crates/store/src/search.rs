//! Shared FTS vocabulary for human text and source identifiers.
use std::collections::HashSet;

fn han(c: char) -> bool {
    matches!(c as u32,0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af)
}

/// The lowercase words in an identifier, such as `read` and `v1` in `readV1`.
fn parts(word: &str) -> Vec<String> {
    let mut found = vec![];
    for part in word.split('_').filter(|s| !s.is_empty()) {
        let mut start = 0;
        let mut prev = None::<char>;
        let mut iter = part.char_indices().peekable();
        while let Some((at, c)) = iter.next() {
            if c.is_uppercase()
                && prev.is_some_and(|p| {
                    !p.is_uppercase() || iter.peek().is_some_and(|(_, n)| n.is_lowercase())
                })
            {
                found.push(part[start..at].to_lowercase());
                start = at;
            }
            prev = Some(c);
        }
        found.push(part[start..].to_lowercase());
    }
    found
}

fn identifier(word: &str, terms: &mut Vec<String>) {
    let parts = parts(word);
    if parts.is_empty() {
        return;
    }
    let word = word.to_lowercase();
    if parts != [word.as_str()] {
        terms.push(word);
        terms.extend(parts);
    } else {
        terms.push(word);
    }
}

/// Words in reading order with a space around each, so that a cue can be found
/// as a phrase. Different spellings of a path or name become equal.
pub(crate) fn phrase(text: &str) -> String {
    let mut out = String::from(" ");
    let mut word = String::new();
    for c in text.chars().chain([' ']) {
        if c.is_alphanumeric() && !han(c) {
            word.push(c);
            continue;
        }
        for part in parts(&word) {
            out.push_str(&part);
            out.push(' ');
        }
        word.clear();
        if han(c) {
            out.push(c);
            out.push(' ');
        }
    }
    out
}

/// Words that appear in almost any text and say nothing about a rule.
const COMMON: &[&str] = &[
    "a", "all", "an", "and", "any", "are", "as", "at", "be", "by", "do", "for", "from", "if", "in",
    "is", "it", "keep", "never", "no", "not", "of", "on", "only", "or", "that", "the", "this",
    "to", "use", "when", "with", "不 要", "使 用", "需 要",
];

/// A cue as a phrase, or nothing if it is too general to recall an entry.
pub(crate) fn cue(text: &str) -> Option<String> {
    let phrase = phrase(text);
    let words = phrase.trim();
    (words.chars().filter(|c| *c != ' ').count() > 1 && !COMMON.contains(&words)).then_some(phrase)
}

/// Paths, file names, identifiers and quoted code in a plain sentence.
pub(crate) fn code_names(text: &str) -> Vec<&str> {
    let quoted = text.split('`').skip(1).step_by(2).filter(|s| !s.is_empty());
    let words = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || "_/.:-".contains(c)))
        .map(|w| w.trim_matches(['.', ':', '-', '/']))
        .filter(|w| {
            let letters = w.as_bytes();
            // A file name such as `cart.rs`, but not `3.50` or `e.g.`
            let file = w.rsplit_once('.').is_some_and(|(stem, kind)| {
                kind.starts_with(|c: char| c.is_ascii_alphabetic()) && stem.len() + kind.len() > 2
            });
            w.contains(['/', '_'])
                || w.contains("::")
                || file
                || letters
                    .windows(2)
                    .any(|w| w[0].is_ascii_lowercase() && w[1].is_ascii_uppercase())
                || w.starts_with(|c: char| c.is_ascii_alphabetic())
                    && letters.iter().any(u8::is_ascii_digit)
        });
    quoted.chain(words).collect()
}

pub(crate) fn terms(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut prior = None;
    let mut word = String::new();
    let mut pair = false;
    for c in text.chars().chain([' ']) {
        if han(c) {
            identifier(&word, &mut out);
            word.clear();
            if let Some(left) = prior {
                out.push(format!("{left}{c}"));
                pair = true;
            }
            prior = Some(c);
        } else {
            if let Some(left) = prior.take()
                && !pair
            {
                out.push(String::from(left));
            }
            pair = false;
            if c.is_alphanumeric() || c == '_' {
                word.push(c);
            } else if !word.is_empty() {
                identifier(&word, &mut out);
                word.clear();
            }
        }
    }
    out
}

/// The share of distinct terms that two texts have in common, from 0 to 1.
pub(crate) fn overlap(a: &str, b: &str) -> f64 {
    let set = |text| terms(text).into_iter().collect::<HashSet<_>>();
    let (a, b) = (set(a), set(b));
    let all = a.union(&b).count();
    if all == 0 {
        return 0.0;
    }
    a.intersection(&b).count() as f64 / all as f64
}

/// A new task can match any informative term. Unlike an explicit search,
/// question words and generic file references do not establish relevance.
pub(crate) fn task_query(text: &str) -> Option<String> {
    let mut seen = HashSet::new();
    let terms = terms(text)
        .into_iter()
        .filter(|word| cue(word).is_some())
        .filter(|s| {
            !matches!(
                s.as_str(),
                "what"
                    | "how"
                    | "where"
                    | "which"
                    | "why"
                    | "can"
                    | "could"
                    | "should"
                    | "please"
                    | "file"
                    | "files"
                    | "explain"
                    | "these"
                    | "those"
                    | "you"
                    | "your"
                    | "about"
                    | "does"
                    | "here"
                    | "there"
                    | "什么"
                    | "文件"
                    | "如何"
                    | "这个"
                    | "请问"
            )
        })
        .filter(|word| seen.insert(word.clone()))
        .take(128)
        .map(|word| format!("\"{word}\""))
        .collect::<Vec<_>>();
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

// Only alphanumeric characters and underscores can reach this expression.
pub(crate) fn query(text: &str, operator: &str) -> Option<String> {
    let words = terms(text);
    (!words.is_empty()).then(|| {
        words
            .iter()
            .take(128)
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(operator)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cue_matches_other_spellings_but_not_common_words() {
        let text = phrase("at src\\message\\decode.rs: read_v1 failed, 旧版兼容问题");
        for name in [
            "src/message",
            "decode.rs",
            "readV1",
            "ReadV1",
            "read v1",
            "兼容",
        ] {
            assert!(cue(name).is_some_and(|c| text.contains(&c)), "{name}");
        }
        for name in ["message/src", "read", "v1 read", "code.rs", "兼容性"] {
            assert_eq!(
                cue(name).is_some_and(|c| text.contains(&c)),
                name == "read",
                "{name}"
            );
        }
        for name in ["the", "Use", "不要", "a", "版", "--", ""] {
            assert_eq!(cue(name), None, "{name}");
        }
    }

    #[test]
    fn code_names_leave_out_ordinary_words_and_numbers() {
        assert_eq!(
            code_names(
                "Keep totalCents and read_v1 in src/api.rs, run `cargo fmt` for v2 clients."
            ),
            ["cargo fmt", "totalCents", "read_v1", "src/api.rs", "v2"]
        );
        assert_eq!(
            code_names("不要改 src/message 里的readV1"),
            ["src/message", "readV1"]
        );
        assert!(
            code_names("Use tabs. Round 3.50 euros, e.g. in the YAML API - always.").is_empty()
        );
    }
}

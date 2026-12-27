//! Shared FTS vocabulary for human text and source identifiers.
use std::collections::HashSet;

fn han(c: char) -> bool {
    matches!(c as u32,0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x323af)
}

fn identifier(word: &str, terms: &mut Vec<String>) {
    if word.trim_matches('_').is_empty() {
        return;
    }
    terms.push(word.to_lowercase());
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
                terms.push(part[start..at].to_lowercase());
                start = at;
            }
            prev = Some(c);
        }
        if start > 0 || part != word {
            terms.push(part[start..].to_lowercase());
        }
    }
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

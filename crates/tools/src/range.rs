//! Page complete lines only. Output positions are one based, while edit
//! coverage uses byte offsets in the original file, including CRLF.
use super::{MAX_OUTPUT, Observation, Observer, image_path, invalid, scan};
use ievolve_core::RunError;
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Page {
    pub path: String,
    start_line: usize,
    max_lines: usize,
    revision: Option<String>,
}

impl Page {
    pub fn parse(raw: &str) -> Result<Self, RunError> {
        let mut page: Self = serde_json::from_str(raw).map_err(|_| invalid())?;
        page.path = scan::relative(page.path)?;
        if page.start_line == 0
            || !(1..=1000).contains(&page.max_lines)
            || image_path(&page.path)
            || page
                .revision
                .as_ref()
                .is_some_and(|r| r.len() != 64 || !r.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(invalid());
        }
        Ok(page)
    }

    pub fn render(
        &self,
        text: &str,
        observe: Option<(&Observer, &str)>,
    ) -> Result<String, &'static str> {
        let revision = hex::encode(Sha256::digest(text.as_bytes()));
        if self
            .revision
            .as_ref()
            .is_some_and(|expected| expected != &revision)
        {
            return Err("File revision changed. Start a new read without the old revision.");
        }
        let mut lines = text.split_inclusive('\n');
        let mut start = 0;
        for _ in 1..self.start_line {
            start += lines.next().ok_or("Start line is beyond EOF.")?.len();
        }
        if start == text.len() && start != 0 {
            return Err("Start line is beyond EOF.");
        }
        let mut end = start;
        let mut last = self.start_line - 1;
        let mut body = String::new();
        for raw in lines.take(self.max_lines) {
            let line = raw
                .strip_suffix('\n')
                .map_or(raw, |s| s.strip_suffix('\r').unwrap_or(s));
            let number = last + 1;
            // Reserve the fixed maximum header size before adding a whole line.
            if body.len() + line.len() + 16 + 256 > MAX_OUTPUT {
                if body.is_empty() {
                    return Err(
                        "This line is too long for a complete page. No part of it was read.",
                    );
                }
                break;
            }
            body.push_str(&format!("{number}: {line}\n"));
            end += raw.len();
            last = number;
        }
        let eof = end == text.len();
        let header = json!({
            "start_line": (!text.is_empty()).then_some(self.start_line),
            "end_line": (!text.is_empty()).then_some(last),
            "revision": revision,
            "eof": eof,
            "next_line": (!eof).then_some(last + 1),
        });
        let output = format!("{header}\n{body}");
        if output.len() > MAX_OUTPUT {
            return Err("Page exceeds the output limit.");
        }
        if let Some((observe, call_id)) = observe {
            observe(Observation {
                path: &self.path,
                bytes: text.as_bytes(),
                call_id,
                rendered: Some((&output, start..end)),
            });
        }
        Ok(output)
    }
}

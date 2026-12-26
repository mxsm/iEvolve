use super::{Connection, ConsentError, ConsentStore, checked_file, domain};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

const MAX_LINE: u64 = 12288;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Row {
    project: String,
    connection: Connection,
}

impl Connection {
    fn validate(&self) -> Result<(), ConsentError> {
        fn tag(value: &str) -> bool {
            (1..=32).contains(&value.len())
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        }
        if let Some(address) = &self.address {
            let valid = matches!(self.kind.as_str(), "web_fetch" | "web_source")
                && address.len() <= 8192
                && address.bytes().all(|c| c.is_ascii_graphic())
                && !address.contains(['?', '#', '\\', '"'])
                && ["http", "https"]
                    .iter()
                    .any(|scheme| address.starts_with(&format!("{scheme}://{}/", self.domain)));
            if !valid {
                return Err(ConsentError::Invalid);
            }
        }
        if !tag(&self.kind) || !tag(&self.outcome) || !domain(&self.domain) {
            return Err(ConsentError::Invalid);
        }
        Ok(())
    }
}

fn parse(line: &[u8], id: &str) -> Result<Connection, ConsentError> {
    if line.last() != Some(&b'\n') || line.len() as u64 > MAX_LINE {
        return Err(ConsentError::Invalid);
    }
    let row: Row = serde_json::from_slice(line).map_err(|_| ConsentError::Invalid)?;
    if row.project != id {
        return Err(ConsentError::Invalid);
    }
    row.connection.validate()?;
    Ok(row.connection)
}

impl ConsentStore {
    /// Only web records may include a sanitized path. Never log queries, headers or bodies.
    pub fn log(&self, project: &Path, entry: &Connection) -> Result<(), ConsentError> {
        entry.validate()?;
        let (_, id) = self.location(project, true)?;
        let path = self.home.join(format!("{id}.connections"));
        let mut file = checked_file(&path, true)?.ok_or(ConsentError::Access)?;
        file.lock()?;
        // Refuse to append to a torn or misplaced log. Only read the last
        // bounded row so recording one connection stays constant time.
        let end = file.seek(SeekFrom::End(0))?;
        if end > 0 {
            file.seek(SeekFrom::Start(end.saturating_sub(MAX_LINE)))?;
            let mut tail = Vec::new();
            Read::by_ref(&mut file)
                .take(MAX_LINE)
                .read_to_end(&mut tail)?;
            let start = tail[..tail.len().saturating_sub(1)]
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |i| i + 1);
            parse(&tail[start..], &id)?;
        }
        let row = Row {
            project: id,
            connection: entry.clone(),
        };
        let mut bytes = serde_json::to_vec(&row).map_err(|_| ConsentError::Invalid)?;
        bytes.push(b'\n');
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    }

    pub fn connections(&self, project: &Path) -> Result<Vec<Connection>, ConsentError> {
        let (_, id) = self.location(project, false)?;
        let Some(file) = checked_file(&self.home.join(format!("{id}.connections")), false)? else {
            return Ok(Vec::new());
        };
        file.lock_shared()?;
        let mut rows = Vec::new();
        let mut input = BufReader::new(file);
        let mut bytes = Vec::new();
        while input
            .by_ref()
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut bytes)?
            != 0
        {
            rows.push(parse(&bytes, &id)?);
            bytes.clear();
        }
        Ok(rows)
    }
}

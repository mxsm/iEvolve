use crate::Recording;
use ievolve_core::ModelError;
use serde::de::{Deserialize, Error, MapAccess, SeqAccess, Visitor};
use std::{fs, io::Write, path::Path};

fn error(message: &str) -> ModelError {
    ModelError::Replay(message.into())
}

// Visit keys and values directly so a duplicate key cannot conceal an earlier value.
struct Scanned;

fn check_string<E: serde::de::Error>(s: &str) -> Result<(), E> {
    let lower = s.to_ascii_lowercase();
    if [
        "bearer ",
        "sk-",
        "ghp_",
        "github_pat_",
        "private key-----",
        "x-request-id:",
        "req_",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        return Err(E::custom("sensitive value"));
    }
    Ok(())
}

impl<'de> Deserialize<'de> for Scanned {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Scanned)
    }
}

impl<'de> Visitor<'de> for Scanned {
    type Value = Self;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("sanitized recording")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<Self, M::Error> {
        while let Some(key) = fields.next_key::<String>()? {
            check_string(&key)?;
            match key.to_ascii_lowercase().replace('-', "_").as_str() {
                "headers" | "request_headers" | "authorization" | "api_key" | "request_id"
                | "x_request_id" | "response_id" => return Err(M::Error::custom("private field")),
                "encrypted_content" => {
                    if fields.next_value::<String>()? != "[redacted]" {
                        return Err(M::Error::custom("unredacted reasoning"));
                    }
                }
                _ => {
                    fields.next_value::<Scanned>()?;
                }
            }
        }
        Ok(self)
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Self, S::Error> {
        while seq.next_element::<Scanned>()?.is_some() {}
        Ok(self)
    }
    fn visit_str<E: serde::de::Error>(self, s: &str) -> Result<Self, E> {
        check_string(s)?;
        Ok(self)
    }
    fn visit_unit<E>(self) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self, E> {
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self, E> {
        Ok(self)
    }
}

fn check(bytes: &[u8]) -> Result<(), ModelError> {
    serde_json::from_slice::<Scanned>(bytes)
        .map(|_| ())
        .map_err(|_| {
            error("expected sanitized recording without credentials, headers or request IDs")
        })
}

impl Recording {
    pub fn save(&self, path: &Path) -> Result<(), ModelError> {
        self.write(path, true)
    }

    /// A new live recording must never overwrite a previous result.
    pub fn save_new(&self, path: &Path) -> Result<(), ModelError> {
        self.write(path, false)
    }

    fn write(&self, path: &Path, replace: bool) -> Result<(), ModelError> {
        self.validate()?;
        let mut bytes = serde_json::to_vec_pretty(self).map_err(|_| error("invalid recording"))?;
        bytes.push(b'\n');
        check(&bytes)?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp =
            tempfile::NamedTempFile::new_in(parent).map_err(|_| error("cannot stage recording"))?;
        tmp.write_all(&bytes)
            .and_then(|()| tmp.as_file().sync_all())
            .map_err(|_| error("cannot write recording"))?;
        if replace {
            tmp.persist(path)
                .map_err(|_| error("cannot replace recording"))?;
        } else {
            tmp.persist_noclobber(path)
                .map_err(|_| error("cannot create recording"))?;
        }
        Ok(())
    }

    pub fn load(path: &Path) -> Result<Self, ModelError> {
        let bytes = fs::read(path).map_err(|_| error("cannot read recording"))?;
        check(&bytes)?;
        let recording: Self =
            serde_json::from_slice(&bytes).map_err(|_| error("invalid recording"))?;
        recording.validate()?;
        Ok(recording)
    }
}

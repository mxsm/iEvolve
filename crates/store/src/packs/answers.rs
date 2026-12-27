use super::{Store, StoreError};
use rusqlite::OptionalExtension;

impl Store {
    fn pack_answer_context(&self, key: &str) -> Result<String, StoreError> {
        if !crate::blob::valid_hash(key) {
            return Err(StoreError::InvalidPack);
        }
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS pack_answer(
                digest TEXT PRIMARY KEY CHECK(length(digest)=64 AND instr(digest,char(0))=0
                    AND digest NOT GLOB '*[^0-9a-f]*'),
                answer BLOB NOT NULL CHECK(length(answer) BETWEEN 1 AND 128)
             ) STRICT, WITHOUT ROWID;",
        )?;
        Ok(format!("pack-answer/{key}"))
    }

    /// Look up an authenticated answer by the digest of the question, change and model.
    pub fn pack_answer(&self, key: &str) -> Result<Option<String>, StoreError> {
        let context = self.pack_answer_context(key)?;
        let sealed = self
            .db
            .query_row(
                "SELECT answer FROM pack_answer WHERE digest=?1",
                [key],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()?;
        let Some(sealed) = sealed else {
            return Ok(None);
        };
        let code = self.cipher.open(context.as_bytes(), &sealed)?;
        let answer = match code.as_slice() {
            b"y" => "yes",
            b"n" => "no",
            b"?" => "uncertain",
            _ => return Err(StoreError::Corrupt),
        };
        Ok(Some(answer.to_owned()))
    }

    /// Keep the first answer. A fixed-width encoding hides the choice's length.
    pub fn cache_pack_answer(&self, key: &str, answer: &str) -> Result<(), StoreError> {
        let answer = match answer {
            "yes" => b"y",
            "no" => b"n",
            "uncertain" => b"?",
            _ => return Err(StoreError::InvalidPack),
        };
        let context = self.pack_answer_context(key)?;
        let sealed = self.cipher.seal(context.as_bytes(), answer)?;
        self.db.execute(
            "INSERT INTO pack_answer(digest,answer) VALUES(?1,?2) ON CONFLICT(digest) DO NOTHING",
            (key, sealed),
        )?;
        Ok(())
    }
}

//! Each record contains a sealed little-endian u32 length and a sealed body.
//! Authenticating the length before trusting it distinguishes a torn final
//! write from a bit flip that would otherwise hide complete records.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

use crate::{Cipher, StoreError};

const MAX_RECORD: usize = 16 * 1024 * 1024;
const TAG: usize = 16;
const OVERHEAD: usize = 24 + TAG;
const HEADER: usize = size_of::<u32>() + OVERHEAD;

pub struct Journal<'a> {
    file: File,
    pub(super) cipher: Key<'a>,
    id: String,
    records: Vec<Vec<u8>>,
    previous: [u8; TAG],
    failed: bool,
    _lock: Option<crate::Exclusive>,
}

pub(crate) enum Key<'a> {
    Borrowed(&'a Cipher),
    Owned(Cipher),
}

impl std::ops::Deref for Key<'_> {
    type Target = Cipher;
    fn deref(&self) -> &Cipher {
        match self {
            Key::Borrowed(cipher) => cipher,
            Key::Owned(cipher) => cipher,
        }
    }
}

impl<'a> Journal<'a> {
    fn header_context(&self) -> Vec<u8> {
        [
            b"ievolve/journal/v1/length\0".as_slice(),
            self.id.as_bytes(),
            &(self.records.len() as u64).to_le_bytes(),
            &self.previous,
        ]
        .concat()
    }

    fn body_context(header: &[u8]) -> Vec<u8> {
        [b"ievolve/journal/v1/body\0".as_slice(), header].concat()
    }

    pub(crate) fn writer(
        file: File,
        lock: crate::Exclusive,
        cipher: Key<'a>,
        id: &str,
    ) -> Result<Self, StoreError> {
        let mut journal = Self::read(file, cipher, id, true)?;
        journal._lock = Some(lock);
        Ok(journal)
    }

    pub(crate) fn observe(
        file: File,
        cipher: &'a Cipher,
        id: &str,
    ) -> Result<Vec<Vec<u8>>, StoreError> {
        Ok(Self::read(file, Key::Borrowed(cipher), id, false)?.records)
    }

    #[cfg(test)]
    pub(crate) fn load(file: File, cipher: &'a Cipher, id: &str) -> Result<Self, StoreError> {
        Self::read(file, Key::Borrowed(cipher), id, true)
    }

    fn read(file: File, cipher: Key<'a>, id: &str, repair: bool) -> Result<Self, StoreError> {
        let mut journal = Self {
            file,
            cipher,
            id: id.into(),
            records: Vec::new(),
            previous: [0; TAG],
            failed: false,
            _lock: None,
        };
        journal.file.rewind()?;
        let size = journal.file.metadata()?.len();
        let mut complete = 0;
        while size - complete >= HEADER as u64 {
            let mut header = [0; HEADER];
            journal.file.read_exact(&mut header)?;
            let raw = journal.cipher.open(&journal.header_context(), &header)?;
            let len = u32::from_le_bytes(raw.try_into().map_err(|_| StoreError::Corrupt)?) as usize;
            if len > MAX_RECORD {
                return Err(StoreError::Corrupt);
            }
            let frame_size = (HEADER + len + OVERHEAD) as u64;
            if size - complete < frame_size {
                break;
            }
            let mut body = vec![0; len + OVERHEAD];
            journal.file.read_exact(&mut body)?;
            let bytes = journal.cipher.open(&Self::body_context(&header), &body)?;
            journal.previous.copy_from_slice(&body[body.len() - TAG..]);
            journal.records.push(bytes);
            complete += frame_size;
        }
        if repair && complete < size {
            journal.file.set_len(complete)?;
            journal.file.sync_all()?;
            journal.file.seek(SeekFrom::Start(complete))?;
        }
        Ok(journal)
    }

    /// Commit a record of up to 16 MiB. Reopen after any I/O error to
    /// authenticate the file and recover an incomplete write before retrying.
    pub fn append(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        self.append_with(bytes, || {})
    }

    pub(super) fn append_with<F: FnOnce()>(
        &mut self,
        bytes: &[u8],
        after_header: F,
    ) -> Result<(), StoreError> {
        if self.failed {
            return Err(io::Error::other("reopen the journal after a failed write").into());
        }
        if bytes.len() > MAX_RECORD {
            return Err(
                io::Error::new(io::ErrorKind::InvalidInput, "journal record too large").into(),
            );
        }
        let header = self
            .cipher
            .seal(&self.header_context(), &(bytes.len() as u32).to_le_bytes())?;
        let body = self.cipher.seal(&Self::body_context(&header), bytes)?;
        // Do not append more data after a partial write or an uncertain sync.
        self.failed = true;
        self.file.write_all(&header)?;
        after_header();
        self.file.write_all(&body)?;
        self.file.sync_all()?;
        self.previous.copy_from_slice(&body[body.len() - TAG..]);
        self.records.push(bytes.to_vec());
        self.failed = false;
        Ok(())
    }

    pub fn records(&self) -> &[Vec<u8>] {
        &self.records
    }
}

#[cfg(test)]
mod tests;

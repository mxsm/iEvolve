use std::io::{Read, Seek, Write};

use super::*;

const SESSION: &str = "test-session";
const FIRST: &[u8] = b"synthetic private conversation";
const SECOND: &[u8] = b"synthetic private output";

fn fixture(cipher: &Cipher) -> Result<(Vec<u8>, usize), StoreError> {
    let mut file = tempfile::tempfile()?;
    let mut journal = Journal::load(file.try_clone()?, cipher, SESSION)?;
    journal.append(FIRST)?;
    let split = file.metadata()?.len() as usize;
    journal.append(SECOND)?;
    drop(journal);
    let mut bytes = Vec::new();
    file.rewind()?;
    file.read_to_end(&mut bytes)?;
    assert!(bytes.len() > split && split > FIRST.len());
    Ok((bytes, split))
}

fn replace(file: &mut File, bytes: &[u8]) -> Result<(), StoreError> {
    file.rewind()?;
    file.set_len(0)?;
    file.write_all(bytes)?;
    Ok(())
}

#[test]
fn keeps_plaintext_off_disk_and_round_trips_binary_and_empty_records() -> Result<(), StoreError> {
    let cipher = Cipher::new(&[42; 32]);
    let (bytes, _) = fixture(&cipher)?;
    for secret in [FIRST, SECOND] {
        assert!(!bytes.windows(secret.len()).any(|chunk| chunk == secret));
    }
    let mut file = tempfile::tempfile()?;
    replace(&mut file, &bytes)?;
    let mut log = Journal::load(file.try_clone()?, &cipher, SESSION)?;
    assert_eq!(log.records(), &[FIRST, SECOND]);
    log.append(b"")?;
    log.append(&[0, 255])?;
    drop(log);
    let reopened = Journal::load(file, &cipher, SESSION)?;
    assert_eq!(reopened.records(), &[FIRST, SECOND, b"", &[0, 255]]);
    Ok(())
}

#[test]
fn rejects_corruption_at_every_byte_including_frame_lengths() -> Result<(), StoreError> {
    let cipher = Cipher::new(&[42; 32]);
    let (mut bytes, _) = fixture(&cipher)?;
    let mut file = tempfile::tempfile()?;
    for i in 0..bytes.len() {
        bytes[i] ^= 1;
        replace(&mut file, &bytes)?;
        assert!(
            matches!(
                Journal::load(file.try_clone()?, &cipher, SESSION),
                Err(StoreError::Corrupt)
            ),
            "corruption at {i} accepted"
        );
        assert_eq!(file.metadata()?.len(), bytes.len() as u64);
        bytes[i] ^= 1;
    }
    Ok(())
}

#[test]
fn rejects_reordering_duplication_and_splicing_between_histories() -> Result<(), StoreError> {
    let cipher = Cipher::new(&[42; 32]);
    let (bytes, split) = fixture(&cipher)?;
    let (other, _) = fixture(&cipher)?;
    let (first, second) = bytes.split_at(split);
    let mut file = tempfile::tempfile()?;
    for invalid in [
        [second, first].concat(),
        [first, first].concat(),
        [first, &other[split..]].concat(),
    ] {
        replace(&mut file, &invalid)?;
        assert!(matches!(
            Journal::load(file.try_clone()?, &cipher, SESSION),
            Err(StoreError::Corrupt)
        ));
    }
    replace(&mut file, &bytes)?;
    assert!(matches!(
        Journal::load(file.try_clone()?, &cipher, "other-session"),
        Err(StoreError::Corrupt)
    ));
    assert!(matches!(
        Journal::load(file, &Cipher::new(&[99; 32]), SESSION),
        Err(StoreError::Corrupt)
    ));
    Ok(())
}

#[test]
fn resumes_after_every_possible_partial_write() -> Result<(), StoreError> {
    let cipher = Cipher::new(&[42; 32]);
    let (bytes, split) = fixture(&cipher)?;
    let mut file = tempfile::tempfile()?;
    for end in 0..bytes.len() {
        replace(&mut file, &bytes[..end])?;
        let log = Journal::load(file.try_clone()?, &cipher, SESSION)?;
        assert_eq!(log.records().len(), usize::from(end >= split));
        assert_eq!(
            file.metadata()?.len(),
            if end < split { 0 } else { split as u64 }
        );
    }
    replace(&mut file, &bytes[..bytes.len() - 1])?;
    let mut log = Journal::load(file.try_clone()?, &cipher, SESSION)?;
    log.append(b"replacement")?;
    drop(log);
    let after = Journal::load(file, &cipher, SESSION)?;
    assert_eq!(after.records(), &[FIRST, b"replacement"]);
    Ok(())
}

#[test]
fn oversized_append_changes_nothing() -> Result<(), StoreError> {
    let cipher = Cipher::new(&[42; 32]);
    let file = tempfile::tempfile()?;
    let mut log = Journal::load(file.try_clone()?, &cipher, SESSION)?;
    assert!(log.append(&vec![0; MAX_RECORD + 1]).is_err());
    assert!(log.records().is_empty());
    assert_eq!(file.metadata()?.len(), 0);
    log.append(FIRST)?;
    assert_eq!(log.records(), &[FIRST]);
    Ok(())
}

#[test]
fn oversized_authenticated_length_is_not_a_crash_tail() -> Result<(), StoreError> {
    let cipher = Cipher::new(&[42; 32]);
    let mut file = tempfile::tempfile()?;
    let log = Journal::load(file.try_clone()?, &cipher, SESSION)?;
    let header = cipher.seal(&log.header_context(), &u32::MAX.to_le_bytes())?;
    drop(log);
    replace(&mut file, &header)?;
    assert!(matches!(
        Journal::load(file, &cipher, SESSION),
        Err(StoreError::Corrupt)
    ));
    Ok(())
}

#[test]
fn failed_write_never_appears_in_memory() -> Result<(), StoreError> {
    let cipher = Cipher::new(&[42; 32]);
    let path = tempfile::NamedTempFile::new()?;
    let mut log = Journal::load(File::open(path.path())?, &cipher, SESSION)?;
    assert!(matches!(log.append(FIRST), Err(StoreError::Io(_))));
    assert!(log.append(SECOND).is_err());
    assert!(log.records().is_empty());
    Ok(())
}

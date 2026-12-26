use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use rusqlite::{Connection, OptionalExtension};
use secrecy::{ExposeSecret, ExposeSecretMut, SecretBox, SecretString};

use crate::{StoreError, credentials::Credentials};

pub(crate) struct Cipher(XChaCha20Poly1305);

pub(crate) fn random_id() -> Result<String, StoreError> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| StoreError::Credential)?;
    Ok(hex::encode(bytes))
}

pub(crate) fn valid_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Cipher {
    pub(crate) fn new(key: &[u8; 32]) -> Self {
        Self(XChaCha20Poly1305::new(key.into()))
    }

    pub(crate) fn load(db: &Connection, vault: &dyn Credentials) -> Result<Self, StoreError> {
        let id = db
            .query_row("SELECT id FROM store_key WHERE singleton=1", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?;
        if let Some(id) = id {
            return Self::existing(&id, vault);
        }
        let mut key = SecretBox::new(Box::new([0u8; 32]));
        let id = random_id()?;
        getrandom::fill(key.expose_secret_mut()).map_err(|_| StoreError::Credential)?;
        let secret = SecretString::from(hex::encode(key.expose_secret()));
        vault
            .save(&format!("storage-{id}"), &secret)
            .map_err(|_| StoreError::Credential)?;
        db.execute("INSERT INTO store_key(singleton,id) VALUES(1,?1)", [&id])?;
        Ok(Self::new(key.expose_secret()))
    }

    pub(crate) fn existing(id: &str, vault: &dyn Credentials) -> Result<Self, StoreError> {
        if !valid_id(id) {
            return Err(StoreError::Corrupt);
        }
        let mut key = SecretBox::new(Box::new([0u8; 32]));
        let secret = vault
            .get(&format!("storage-{id}"))
            .map_err(|_| StoreError::Credential)?;
        hex::decode_to_slice(secret.expose_secret(), key.expose_secret_mut())
            .map_err(|_| StoreError::Credential)?;
        Ok(Self::new(key.expose_secret()))
    }

    pub(crate) fn seal(&self, context: &[u8], bytes: &[u8]) -> Result<Vec<u8>, StoreError> {
        let mut nonce = XNonce::default();
        getrandom::fill(&mut nonce).map_err(|_| StoreError::Credential)?;
        let encrypted = self
            .0
            .encrypt(
                &nonce,
                Payload {
                    msg: bytes,
                    aad: context,
                },
            )
            .map_err(|_| StoreError::Corrupt)?;
        let mut out = Vec::with_capacity(nonce.len() + encrypted.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&encrypted);
        Ok(out)
    }

    pub(crate) fn open(&self, context: &[u8], bytes: &[u8]) -> Result<Vec<u8>, StoreError> {
        let (nonce, data) = bytes.split_at_checked(24).ok_or(StoreError::Corrupt)?;
        let nonce = XNonce::try_from(nonce).map_err(|_| StoreError::Corrupt)?;
        self.0
            .decrypt(
                &nonce,
                Payload {
                    msg: data,
                    aad: context,
                },
            )
            .map_err(|_| StoreError::Corrupt)
    }
}

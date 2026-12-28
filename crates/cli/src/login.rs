//! Saves and removes the OpenAI key. The key never reaches an argument or a message.

use crate::{
    args::{Login, usage},
    confirm,
};
use ievolve_runtime::CloudAccess;
use secrecy::{ExposeSecret, ExposeSecretMut, SecretBox};
use std::{
    error::Error,
    io::{self, IsTerminal},
};

const LONGEST: usize = 4096;

pub(super) async fn login(login: &Login) -> Result<(), Box<dyn Error>> {
    let client = CloudAccess::system()?;
    if let Some(path) = &login.from_file {
        client.import(path).await?;
        println!(
            "OpenAI key saved in the system credential store. Delete the original file when ready."
        );
        return Ok(());
    }
    if login.with_api_key {
        if io::stdin().is_terminal() {
            return Err(usage("Pipe the key into ievolve login --with-api-key").into());
        }
        client.import_from(io::stdin().lock()).await?;
    } else {
        if !confirm::attended() {
            return Err(usage("Without a terminal, use --with-api-key or --from-file").into());
        }
        eprint!("Paste your OpenAI API key and press Enter. It stays hidden: ");
        let mut key = SecretBox::new(Box::new(Vec::with_capacity(LONGEST)));
        let entered = ievolve_tui::read_hidden(key.expose_secret_mut());
        eprintln!();
        if !entered? || key.expose_secret().is_empty() {
            return Err("No key was entered. Nothing changed.".into());
        }
        eprintln!("Checking the key with OpenAI.");
        client.import_from(key.expose_secret().as_slice()).await?;
    }
    println!("OpenAI key saved in the system credential store.");
    Ok(())
}

pub(super) fn logout() -> Result<(), Box<dyn Error>> {
    let client = CloudAccess::system()?;
    if !client.has_key()? {
        println!("No OpenAI key is saved.");
        return Ok(());
    }
    confirm::confirm(
        "Remove the OpenAI key from the system credential store.\n\
         Projects keep their permissions. Revoke one with ievolve egress revoke openai.",
        "every project",
    )?;
    client.remove_key()?;
    println!("OpenAI key removed.");
    Ok(())
}

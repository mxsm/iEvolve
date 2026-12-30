//! Signing in and allowing a project to use a cloud model.
use super::{
    App, Sandbox,
    choices::{Ask, Picker},
    modes::Next,
};
use crate::{command, keymap::Action};
use ievolve_runtime::{CloudAccess, OPENAI_NOTICE, Readiness, Selection, Submission, select};
use secrecy::{ExposeSecret, ExposeSecretMut, SecretBox};
use std::{
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    thread,
    time::Duration,
};

/// Runs on this computer through Ollama.
pub(super) const LOCAL: &str = "qwen3:1.7b";
const LONGEST: usize = 4096;

/// A key that the user is typing. It never reaches the draft.
pub(super) struct Key(SecretBox<Vec<u8>>);

/// A saved key that OpenAI has to accept first. Dropping this cancels it.
pub(super) struct Check {
    result: Receiver<Result<(), String>>,
    _alive: Arc<()>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Need {
    Key,
    Access,
}

/// What a message to OpenAI still needs. A command that the user typed runs
/// without a model, but its output goes out with the next message.
pub(super) fn need(ready: Readiness, command: bool) -> Option<Need> {
    if !command && ready.key != Some(true) {
        Some(Need::Key)
    } else if !ready.allowed {
        Some(Need::Access)
    } else {
        None
    }
}

impl Key {
    pub fn new() -> Self {
        // The buffer never grows, so no copy stays behind in memory.
        Self(SecretBox::new(Box::new(Vec::with_capacity(LONGEST))))
    }

    /// Add typed or pasted text. Spaces and line breaks around a pasted key are
    /// easy to miss when nothing shows.
    pub fn add(&mut self, text: &str) {
        let key = self.0.expose_secret_mut();
        for c in text.chars().filter(|c| !c.is_whitespace()) {
            let mut bytes = [0; 4];
            let bytes = c.encode_utf8(&mut bytes).as_bytes();
            if key.len() + bytes.len() <= key.capacity() {
                key.extend_from_slice(bytes);
            }
        }
    }

    fn remove(&mut self) {
        let key = self.0.expose_secret_mut();
        while key.pop().is_some_and(|byte| byte & 0xc0 == 0x80) {}
    }

    fn is_empty(&self) -> bool {
        self.0.expose_secret().is_empty()
    }

    /// Shows only that something was entered.
    pub fn masked(&self) -> String {
        "•".repeat(self.0.expose_secret().len().min(32))
    }

    fn check(self, client: CloudAccess) -> Check {
        let (tx, result) = channel();
        let alive = Arc::new(());
        let watched = Arc::downgrade(&alive);
        thread::spawn(move || {
            let cancelled = async {
                while watched.strong_count() > 0 {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            };
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build();
            let checked = match runtime {
                Err(_) => Err("worker_failed".into()),
                Ok(runtime) => runtime.block_on(async {
                    tokio::select! {
                        biased;
                        _ = cancelled => Err("interrupted".into()),
                        done = client.import_from(self.0.expose_secret().as_slice()) => {
                            done.map_err(|e| e.to_string())
                        }
                    }
                }),
            };
            let _ = tx.send(checked);
        });
        Check {
            result,
            _alive: alive,
        }
    }
}

impl App {
    fn local(&self) -> bool {
        self.options
            .selection
            .as_ref()
            .is_some_and(Selection::local)
    }

    fn needs(&self, command: bool) -> Option<Need> {
        if !self.wants_cloud
            && (self.local()
                || self
                    .options
                    .selection
                    .as_ref()
                    .is_some_and(Selection::deepseek))
        {
            return None;
        }
        need(self.client.readiness(&self.options.project), command)
    }

    /// Offer the first steps when the interface opens with a new session.
    pub(crate) fn first_steps(&mut self) {
        let idle = self.worker.is_none() && self.picker.is_none();
        if idle && self.options.id.is_none() {
            self.continue_setup();
        }
    }

    /// Keep a message that cannot go out yet, and ask for what is missing.
    pub(super) fn hold(&mut self, goal: &str, pasted: bool) -> bool {
        let command = command::typed(goal, pasted).is_some();
        if self.needs(command).is_none() {
            return false;
        }
        self.held = Some(Submission {
            text: goal.into(),
            pasted,
        });
        self.continue_setup();
        true
    }

    pub(super) fn sign_in(&mut self) {
        self.signing_in = true;
        let ready = self.client.readiness(&self.options.project);
        self.picker = Some(Picker::ask(Ask::Provider {
            saved: ready.key == Some(true),
        }));
    }

    /// Ask for the next missing step, or finish.
    fn continue_setup(&mut self) {
        // The key only matters for a command after its output goes out.
        let command = |held: &Submission| command::typed(&held.text, held.pasted).is_some();
        let command = self.held.as_ref().is_some_and(command);
        match self.needs(command) {
            Some(Need::Key) => {
                self.signing_in = true;
                self.picker = Some(Picker::ask(Ask::Provider { saved: false }));
            }
            Some(Need::Access) => {
                self.signing_in = true;
                self.chat.push(format!("Access  {OPENAI_NOTICE}"));
                self.picker = Some(Picker::ask(Ask::Access));
            }
            None if self.signing_in => {
                if let Err(code) = self.setup_done() {
                    self.show_error(&code);
                }
            }
            None => {}
        }
    }

    fn setup_done(&mut self) -> Result<(), String> {
        self.signing_in = false;
        if std::mem::take(&mut self.wants_cloud)
            && (self.local()
                || self
                    .options
                    .selection
                    .as_ref()
                    .is_some_and(Selection::deepseek))
        {
            let cloud = Selection::default();
            self.change_model(cloud.clone())?;
            self.client.save_default_model(&cloud).map_err(|e| e.code)?;
        }
        let model = self.options.selection.clone().unwrap_or_default().model;
        if self.local() {
            self.chat.push_localized(
                "Setup",
                format!("New sessions use {model} on this computer. Ollama has to run. Change the model with /model."),
                format!("新会话使用本机的 {model}，需要先启动 Ollama。可用 /model 更换模型。"),
            );
        } else {
            self.chat.push_localized(
                "Setup",
                format!("Messages in this project go to OpenAI with {model}. Change the model with /model."),
                format!("本项目的消息会发送给 OpenAI，使用 {model}。可用 /model 更换模型。"),
            );
        }
        // Commands need the sandbox. Report a problem now, not in the middle
        // of the first task.
        if matches!(self.sandbox, Sandbox::Unknown) {
            self.automatic(Next::Report);
        }
        match self.held.take() {
            Some(held) => self.send(held.text, held.pasted),
            None => Ok(()),
        }
    }

    /// Nothing was allowed or sent. The message goes back to the draft.
    pub(super) fn leave_setup(&mut self) {
        self.picker = None;
        self.wants_cloud = false;
        if !std::mem::take(&mut self.signing_in) {
            return;
        }
        if let Some(held) = self.held.take()
            && self.input.text.is_empty()
        {
            self.input.set(held.text, held.pasted);
        }
        if self.needs(false).is_some() {
            self.chat.push_localized(
                "Setup",
                "Nothing was sent. Continue with /login, or choose a local model with /model."
                    .into(),
                "没有发送任何内容。可用 /login 继续设置，或用 /model 选择本机模型。".into(),
            );
        }
    }

    /// With a saved key, the first answer uses it and the next one replaces it.
    pub(super) fn picked_provider(&mut self, saved: bool, n: usize) -> Result<(), String> {
        match n + usize::from(!saved) {
            0 => {
                self.wants_cloud = true;
                self.continue_setup();
            }
            1 => {
                self.wants_cloud = true;
                self.picker = Some(Picker::Key(Key::new()));
            }
            2 => self.use_local()?,
            _ => self.leave_setup(),
        }
        Ok(())
    }

    pub(super) fn picked_access(&mut self, n: usize) -> Result<(), String> {
        match n {
            0 => {
                self.client
                    .set(&self.options.project, true)
                    .map_err(|e| e.to_string())?;
                self.continue_setup();
            }
            1 => self.use_local()?,
            _ => self.leave_setup(),
        }
        Ok(())
    }

    fn use_local(&mut self) -> Result<(), String> {
        let local = select(LOCAL, None).map_err(|e| e.code)?;
        self.change_model(local.clone())?;
        self.client.save_default_model(&local).map_err(|e| e.code)?;
        self.wants_cloud = false;
        self.setup_done()
    }

    /// Handle every key while the user enters an API key.
    pub(super) fn secret_key(&mut self, action: Option<Action>, pressed: bool) {
        let Some(Picker::Key(key)) = &mut self.picker else {
            return;
        };
        match action {
            Some(Action::Escape | Action::Interrupt | Action::Leave) => self.leave_setup(),
            Some(Action::Type(c)) => key.add(c.encode_utf8(&mut [0; 4])),
            Some(Action::Backspace) => key.remove(),
            Some(Action::DeleteToStart) => *key = Key::new(),
            Some(Action::Enter) if pressed && !key.is_empty() => {
                if let Some(Picker::Key(key)) = self.picker.take() {
                    self.picker = Some(Picker::Checking(key.check(self.client.clone())));
                }
            }
            _ => {}
        }
    }

    /// Continue once OpenAI has answered about the key.
    pub(super) fn key_checked(&mut self) -> bool {
        let Some(Picker::Checking(check)) = &self.picker else {
            return false;
        };
        let result = match check.result.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("worker_failed".into()),
            Ok(result) => result,
        };
        match result {
            Ok(()) => {
                self.picker = None;
                self.chat.push_localized(
                    "Setup",
                    "The OpenAI key is saved in the system credential store.".into(),
                    "OpenAI 密钥已保存到系统凭据库。".into(),
                );
                self.continue_setup();
            }
            Err(reason) => {
                let (en, zh) = if reason.contains("invalid_api_key") {
                    ("OpenAI does not accept it.", "OpenAI 不接受这个密钥。")
                } else {
                    (&*reason, &*reason)
                };
                self.chat.push_localized(
                    "Error",
                    format!("The key was not saved. {en}"),
                    format!("密钥没有保存。{zh}"),
                );
                self.picker = Some(Picker::Key(Key::new()));
            }
        }
        true
    }

    pub(super) fn sign_out(&mut self) -> Result<(), String> {
        if self.client.has_key().map_err(|e| e.to_string())? {
            self.picker = Some(Picker::ask(Ask::SignOut));
        } else {
            self.chat.push_localized(
                "Notice",
                "No OpenAI key is saved.".into(),
                "没有保存过 OpenAI 密钥。".into(),
            );
        }
        Ok(())
    }

    pub(super) fn remove_key(&mut self) -> Result<(), String> {
        self.client.remove_key().map_err(|e| e.to_string())?;
        self.chat.push_localized(
            "Notice",
            "The OpenAI key is removed. Projects keep their permissions. Revoke one with ievolve egress revoke openai.".into(),
            "OpenAI 密钥已删除。各项目的授权仍然保留，可用 ievolve egress revoke openai 撤回。".into(),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_asks_only_for_what_is_missing() {
        let state = |key, allowed| Readiness { key, allowed };
        for (ready, message, command) in [
            (
                state(Some(false), false),
                Some(Need::Key),
                Some(Need::Access),
            ),
            (state(None, true), Some(Need::Key), None),
            (
                state(Some(true), false),
                Some(Need::Access),
                Some(Need::Access),
            ),
            (state(Some(true), true), None, None),
        ] {
            assert_eq!((need(ready, false), need(ready, true)), (message, command));
        }
    }

    #[test]
    fn a_key_is_never_shown_and_ignores_spaces() {
        let mut key = Key::new();
        key.add(" sk-test\r\n");
        assert_eq!(key.masked(), "•••••••");
        assert_eq!(key.0.expose_secret().as_slice(), b"sk-test");
        key.add("é");
        key.remove();
        assert_eq!(key.0.expose_secret().as_slice(), b"sk-test");
        key.add(&"x".repeat(5000));
        assert_eq!(key.0.expose_secret().len(), LONGEST);
        assert_eq!(key.masked().chars().count(), 32);
    }
}

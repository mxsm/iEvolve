//! Recover a terminal journal locally under the same controller and workspace locks.
use super::*;
use crate::{changes::Files, desktop::prompts::Dialog, interface::Feed};
use ievolve_core::AgentEvent;

impl Desktop {
    pub(crate) fn take_over(
        &self,
        id: &str,
        after: Sequence,
        mode: GrantMode,
    ) -> Result<ActionResult> {
        let ask = match mode {
            GrantMode::Read => false,
            GrantMode::Each => true,
            GrantMode::Auto => return Err(refused("invalid_mode")),
        };
        let (project, session) = route(id)?;
        let path = self.access.recent_project(project).map_err(reason)?;
        // Never infer ownership from the last status observed by the renderer.
        let (client, _) = self.access.claim(&path, Some(session)).map_err(reason)?;
        let pages = client.session_pages(&path, session).map_err(reason)?;
        if after != pages.sequence()
            || pages.transcript.agent.is_some()
            || pages.transcript.scope.is_some()
        {
            return Ok(ActionResult::Stale);
        }
        self.tasks.space(&client, &path)?;
        let selection = crate::switching::restore(pages.transcript.selection).map_err(reason)?;
        client.check_native(&path, &selection).map_err(reason)?;
        let task = Conversation {
            client: client.with_model(selection),
            path,
            id: session.into(),
            route: format!("{project}-"),
            // Keep persisted checks and any existing pack pins. A transfer cannot
            // grant access to additional memory, packs or optional hook checks.
            scope: Arc::new(Context {
                ask,
                ..Default::default()
            }),
        };
        // Acquire both locks before returning success. Carry the open journal
        // into the worker so observers never race a second database open.
        let mut journal = task.journal()?;
        if journal.last_sequence() != u64::from(after) {
            return Ok(ActionResult::Stale);
        }
        let control = Control::default();
        let dialog = self
            .tasks
            .prompts
            .dialog(id, id, control.clone(), false)
            .for_turn(&task.client, &task.path)
            .map_err(reason)?;
        let mut tasks = self
            .tasks
            .live
            .lock()
            .map_err(|_| refused("session_failed"))?;
        if tasks.contains_key(id) {
            return Ok(ActionResult::Stale);
        }
        tasks.insert(
            id.into(),
            Live {
                exclusive: true,
                client: task.client.clone(),
                control: control.clone(),
            },
        );
        drop(tasks);
        let running = Running {
            finished: false,
            id: id.into(),
            tasks: self.tasks.clone(),
        };
        std::thread::Builder::new()
            .name("desktop-takeover".into())
            .spawn(move || {
                let _running = running;
                if let Err(error) = task.take_over(&mut journal, control, dialog) {
                    let _ =
                        journal.desktop_failure(crate::desktop::problems::public_code(&error.code));
                }
            })
            .map_err(|_| refused("runtime_unavailable"))?;
        Ok(done())
    }
}

impl Conversation {
    fn take_over(&self, journal: &mut Session, control: Control, dialog: Dialog) -> Result<()> {
        let client = &self.client;
        #[cfg(feature = "learning")]
        let _foreground = client
            .foreground(&self.path)
            .map_err(|_| refused("session_failed"))?;
        let selection = client
            .selection
            .as_ref()
            .ok_or_else(|| refused("model_unavailable"))?;
        client.check_native(&self.path, selection).map_err(reason)?;
        let vault = client.redaction(selection);
        let key = vault
            .redaction_key()
            .map_err(|_| refused("credential_unavailable"))?;
        let root = client
            .consent
            .state_root(&self.path, false)
            .map_err(|_| refused("session_missing"))?;
        let files = Files::open(&self.path, &root).map_err(reason)?;
        let hooks =
            crate::hooks::load(client.consent.config_root(), &self.path, &key).map_err(reason)?;
        journal
            .set_recovery_guard(hooks.enabled())
            .map_err(reason)?;
        let mut feed = Feed::new(key);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| refused("runtime_unavailable"))?;
        runtime
            .block_on(crate::recovery::recover(
                &self.path,
                &files,
                journal,
                &*vault,
                Some(&dialog),
                &mut |journal, event| feed.record(journal, event).map(|_| ()),
            ))
            .map_err(reason)?;
        if control.cancelled() {
            return Err(refused("recovery_required"));
        }
        client.check_native(&self.path, selection).map_err(reason)?;
        journal
            .desktop_scope((*self.scope).clone())
            .map_err(reason)?;
        journal
            .record_event(&AgentEvent::Notice(
                "Desktop control ready. No task was submitted.".into(),
            ))
            .map_err(reason)?;
        Ok(())
    }
}

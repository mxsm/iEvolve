//! Review proposals exclusively through the existing typed controller path.
use super::{CloudAccess, MemoryView, Result, Store, id, invalid, parse, store_error};
use ievolve_store::memory::Decision;

fn list(store: &Store) -> Result<MemoryView> {
    let pending = store.candidates().map_err(store_error)?;
    if pending.is_empty() {
        return Ok(MemoryView::line("No pending memory proposals.".into()));
    }
    let mut view = MemoryView::default();
    for item in pending {
        let proposal = item.proposal;
        let draft = proposal.draft;
        view.lines.push(format!(
            "Proposal #{} · batch #{} · {:?} · target entries {:?}",
            item.id, item.batch, proposal.action, proposal.targets
        ));
        // Debug quoting keeps untrusted source strings on a single line.
        view.lines.push(format!(
            "Topic {:?} · scope {:?} · cues {:?}",
            draft.topic, draft.scope, draft.cues
        ));
        view.lines.push(format!("Draft  {:?}", draft.text));
        for source in proposal.quotes {
            view.lines
                .push(format!("Evidence #{}  {:?}", source.id, source.quote));
        }
    }
    view.lines.push(
        "Use /memory confirm-proposal ID, /memory edit-proposal ID --confirm <draft> or /memory ignore-proposal ID.".into(),
    );
    Ok(view)
}

pub(super) fn command(access: &CloudAccess, store: &Store, parts: &[&str]) -> Result<MemoryView> {
    let (number, edit) = match parts {
        ["candidates"] => return list(store),
        ["ignore-proposal", n] => {
            let number = id(n)?;
            store
                .review_candidate(number, Decision::Ignore, &"".into())
                .map_err(store_error)?;
            return Ok(MemoryView::line(format!("Ignored proposal #{number}.")));
        }
        ["undo-batch", n] => {
            let batch = id(n)?;
            store.undo_batch(batch).map_err(|err| match err {
                ievolve_store::StoreError::InvalidMemory => super::RunError {
                    code: "memory_batch_changed_or_missing".into(),
                },
                other => store_error(other),
            })?;
            return Ok(MemoryView::line(format!("Undid memory batch #{batch}.")));
        }
        ["confirm-proposal", n] => (id(n)?, None),
        ["edit-proposal", n, rest] => {
            let body = rest.strip_prefix("--confirm ").ok_or_else(invalid)?.trim();
            if body.is_empty() {
                return Err(invalid());
            }
            (id(n)?, Some(body))
        }
        _ => return Err(invalid()),
    };
    let candidate = store
        .candidates()
        .map_err(store_error)?
        .into_iter()
        .find(|item| item.id == number)
        .ok_or_else(invalid)?;
    let decision = if let Some(body) = edit {
        use ievolve_store::consolidation::Action;
        if !matches!(candidate.proposal.action, Action::Add | Action::Merge) {
            return Err(invalid());
        }
        let mut draft = candidate.proposal.draft;
        if body.contains('|') {
            draft = parse(body)?;
        } else {
            draft.text = body.into();
        }
        Decision::Edit(draft)
    } else {
        Decision::Confirm
    };
    let entry = store
        .review_candidate(number, decision, &access.memory_key(store)?)
        .map_err(store_error)?
        .ok_or_else(invalid)?;
    let item = super::find(store, entry)?;
    if item.status == "conflict" {
        return MemoryView::show(store, &item);
    }
    Ok(MemoryView::line(format!(
        "Applied proposal #{number} to entry #{entry}. Use /memory show {entry} to inspect it or /memory undo-batch {} to undo this batch.",
        candidate.batch
    )))
}

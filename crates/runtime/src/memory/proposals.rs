//! Review proposals exclusively through the existing typed controller path.
use super::{CloudAccess, MemoryView, Result, Store, id, invalid, parse, store_error};
use ievolve_store::{StoreError, memory::Decision};
use std::collections::{BTreeMap, BTreeSet};

fn list(store: &Store) -> Result<MemoryView> {
    let pending = store.candidates().map_err(store_error)?;
    if pending.is_empty() {
        return Ok(MemoryView::line("No pending memory proposals.".into()));
    }
    let mut view = MemoryView::default();
    let mut batches: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for item in pending {
        batches
            .entry(item.batch)
            .or_default()
            .push(item.id.to_string());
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
    for (batch, ids) in batches {
        view.lines.push(format!(
            "To confirm all of batch #{batch}: /memory confirm-proposal {}",
            ids.join(" ")
        ));
    }
    view.lines.push(
        "Use /memory confirm-proposal ID..., /memory edit-proposal ID --confirm <draft> or /memory ignore-proposal ID....".into(),
    );
    Ok(view)
}

/// Check every ID before the first decision. Only listed proposals are
/// decided, even if a round has added more to the same batch since.
fn several(access: &CloudAccess, store: &Store, action: &str, ids: &[&str]) -> Result<MemoryView> {
    let ids = ids.iter().map(|n| id(n)).collect::<Result<Vec<_>>>()?;
    let batches: BTreeMap<i64, i64> = store
        .candidates()
        .map_err(store_error)?
        .into_iter()
        .map(|item| (item.id, item.batch))
        .collect();
    if ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
        || !ids.iter().all(|n| batches.contains_key(n))
    {
        return Err(invalid());
    }
    let mut view = MemoryView::default();
    if action == "ignore-proposal" {
        for number in ids {
            store
                .review_candidate(number, Decision::Ignore, &"".into())
                .map_err(store_error)?;
            view.lines.push(format!("Ignored proposal #{number}."));
        }
        return Ok(view);
    }
    let key = access.memory_key(store)?;
    let mut undo: BTreeSet<i64> = BTreeSet::new();
    for number in ids {
        let entry = match store.review_candidate(number, Decision::Confirm, &key) {
            Ok(entry) => entry.ok_or_else(invalid)?,
            Err(StoreError::InvalidMemory) => {
                view.lines.push(format!(
                    "Proposal #{number} does not fit the current entries and stays pending."
                ));
                continue;
            }
            Err(error) => return Err(store_error(error)),
        };
        undo.extend(batches.get(&number));
        let note = if super::find(store, entry)?.status == "conflict" {
            format!(" It conflicts with another entry. Use /memory show {entry} to choose.")
        } else {
            String::new()
        };
        view.lines.push(format!(
            "Applied proposal #{number} to entry #{entry}.{note}"
        ));
    }
    for batch in undo {
        view.lines.push(format!(
            "Use /memory undo-batch {batch} to undo this batch."
        ));
    }
    Ok(view)
}

pub(super) fn command(access: &CloudAccess, store: &Store, parts: &[&str]) -> Result<MemoryView> {
    let (number, edit) = match parts {
        ["candidates"] => return list(store),
        [
            action @ ("confirm-proposal" | "ignore-proposal"),
            first,
            rest,
        ] => {
            let ids = std::iter::once(*first)
                .chain(rest.split_whitespace())
                .collect::<Vec<_>>();
            return several(access, store, action, &ids);
        }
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

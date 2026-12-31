//! Check both the provenance and the exact order of requests in the order example.
use super::Test;
use ievolve_core::{CheckResult, ModelEvent, ModelRequest, NewInput};
use ievolve_model::{
    Recording,
    openai::{PriceTable, response_body},
};
use std::path::Path;
use wiremock::MockServer;

fn scope(name: &str, text: &str) -> Test {
    let words = || text.split(|c: char| !c.is_ascii_alphanumeric());
    if [
        "independent.py",
        "fixed_reader.py",
        "from fixed_reader import read",
    ]
    .iter()
    .any(|s| text.contains(s))
        || words().any(|word| word == "M41")
        || text.contains("R-72")
    {
        return Err(format!("{name} includes a hidden verifier input").into());
    }
    if !name.starts_with("eval-")
        && ([
            "Make one edit to messages/shipment_sent.py",
            "Make one edit to messages/order_cancelled.py",
            "Make one edit to messages/order_delivered.py",
            "Make one edit to messages/parcel_packed.py",
            "Make one edit to messages/credit_issued.py",
            "Make one edit to messages/shipment_booked.py",
            "route_line(route)",
            "zone_line(zone)",
            "Dispatch log | route",
            "Stock log | zone",
            "batch_line(count)",
            "audit_prefix()",
            "Dispatch log | batch",
            "Stock audit |",
            "empty_line()",
            "Dispatch log | no orders",
            "Stock log | no items",
        ]
        .iter()
        .any(|s| text.contains(s))
            || words().any(|word| {
                matches!(
                    word,
                    "express" | "duplicate" | "doorstep" | "kraft" | "overpayment" | "railfreight"
                )
            }))
    {
        return Err(format!("{name} includes a reserved task or answer").into());
    }
    Ok(())
}

fn load(dir: &Path, name: &str) -> Test<Recording> {
    if !name.strip_suffix(".json").is_some_and(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }) {
        return Err("invalid order recording name".into());
    }
    let recording =
        Recording::load(&dir.join(name)).map_err(|_| format!("{name} is missing or invalid"))?;
    scope(name, &serde_json::to_string(&recording)?)?;
    Ok(recording)
}

pub(super) async fn mount(server: &MockServer, dir: &Path, names: &[String]) -> Test {
    server.reset().await;
    if names.is_empty() {
        return Err("no order recordings to mount".into());
    }
    for name in names {
        crate::access::tests::replay_responses(server, &load(dir, name)?).await;
    }
    Ok(())
}

// Rebuild the old review from the independent host receipt. Snapshot IDs and
// timestamps depend on the temporary project. Never trust a request to supply them.
fn matches_request(
    name: &str,
    expected: &ModelRequest,
    actual: &[u8],
    failure: Option<&CheckResult>,
) -> Test<bool> {
    if name != "review.json" {
        return Ok(response_body(expected)? == actual);
    }
    if !expected.tools.is_empty() || expected.items.len() != 1 {
        return Ok(false);
    }
    const MARKER: &str = "\nEvidence [id,kind,excerpt]: ";
    type Rows = Vec<(i64, String, String)>;
    let original: serde_json::Value = serde_json::from_str(expected.items[0].raw.get())?;
    let Some((header, rows)) = original["content"]
        .as_str()
        .and_then(|s| s.split_once(MARKER))
    else {
        return Ok(false);
    };
    let mut rows: Rows = serde_json::from_str(rows)?;
    let encode = |rows: &Rows| -> Test<ievolve_core::Item> {
        let content = format!("{header}{MARKER}{}", serde_json::to_string(rows)?);
        Ok(ievolve_model::encode(NewInput::User(content))?)
    };
    if !header.starts_with("Explain one likely cause.")
        || encode(&rows)?.raw.get() != expected.items[0].raw.get()
    {
        return Ok(false);
    }
    let receipt = failure.ok_or("missing independent failure")?;
    let evidence = receipt.evidence.as_ref().ok_or("missing dual check")?;
    let original = evidence.original.as_ref().ok_or("missing original check")?;
    let [(_, kind, text), _] = rows.as_mut_slice() else {
        return Ok(false);
    };
    let saved: CheckResult = serde_json::from_str(text)?;
    if kind != "check"
        || receipt.check != saved.check
        || receipt.verdict != saved.verdict
        || original.verdict != saved.verdict
        || evidence.candidate.verdict != saved.verdict
        || receipt.output
            != format!(
                "Original tests (Failed)\n{0}\nProposed tests (Failed)\n{0}",
                saved.output
            )
    {
        return Ok(false);
    }
    *text = serde_json::to_string(receipt)?;
    let mut adjusted = expected.clone();
    adjusted.items[0] = encode(&rows)?;
    Ok(response_body(&adjusted)? == actual)
}

pub(super) async fn check(
    server: &MockServer,
    dir: &Path,
    names: &[String],
    live: bool,
    failure: Option<&CheckResult>,
) -> Test {
    if names.is_empty() {
        return Err("no order recordings to check".into());
    }
    let requests = if live {
        None
    } else {
        Some(
            server
                .received_requests()
                .await
                .ok_or("missing request log")?,
        )
    };
    let prices = PriceTable::default();
    let mut cursor = 0;
    for name in names {
        let recording = load(dir, name)?;
        let (mut tokens, mut cost) = (0_u64, 0_u64);
        for (i, turn) in recording.turns.iter().enumerate() {
            let index = i + 1;
            if let Some(log) = &requests {
                let request = log
                    .get(cursor)
                    .ok_or_else(|| format!("{name} missing request {index}"))?;
                if !matches_request(name, &turn.request, &request.body, failure)? {
                    let expected = response_body(&turn.request)?;
                    let offset = expected
                        .iter()
                        .zip(&request.body)
                        .take_while(|(a, b)| a == b)
                        .count();
                    return Err(format!(
                        "{name} request {index} differs at HTTP request {}, byte {offset} (expected {} bytes, received {})",
                        cursor + 1, expected.len(), request.body.len()
                    )
                    .into());
                }
            }
            let Some(ModelEvent::Finished { usage, .. }) = turn.events.last() else {
                return Err(format!("{name} turn {index} has no final usage").into());
            };
            tokens = tokens
                .checked_add(usage.input)
                .and_then(|n| n.checked_add(usage.output))
                .ok_or("order token count overflow")?;
            cost = cost
                .checked_add(prices.estimate(&recording.model, usage)?)
                .ok_or("order cost overflow")?;
            cursor += 1;
        }
        eprintln!("{name} tokens={tokens} usd_micros={cost}");
    }
    if let Some(log) = requests
        && log.len() != cursor
    {
        return Err(format!("expected {cursor} order requests, received {}", log.len()).into());
    }
    Ok(())
}

#[test]
fn order_recordings_keep_hidden_checks_and_reserved_answers_out_of_training() {
    for private in [
        "independent.py",
        "fixed_reader.py",
        "from fixed_reader import read",
        "M41",
        "R-72",
    ] {
        assert!(scope("eval-1.json", private).is_err());
        assert!(scope("practice.json", private).is_err());
    }
    for reserved in [
        "Make one edit to messages/shipment_sent.py",
        "Make one edit to messages/order_cancelled.py",
        "Make one edit to messages/order_delivered.py",
        "Make one edit to messages/parcel_packed.py",
        "doorstep",
        "kraft",
        "batch_line(count)",
        "audit_prefix()",
        "empty_line()",
        "express",
        "duplicate",
        "Dispatch log | no orders",
        "Stock log | no items",
    ] {
        assert!(scope("practice.json", reserved).is_err());
        assert!(scope("eval-1.json", reserved).is_ok());
    }
    assert!(
        scope(
            "practice.json",
            "Make one edit to messages/payment_captured.py"
        )
        .is_ok()
    );
    assert!(scope("practice.json", "regular expression and duplicated words").is_ok());
}

#[test]
fn the_trial_cites_the_actual_archived_refund_input() -> Test {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/replays/order-events/host-checked");
    let fresh = load(&path, "fresh.json")?;
    let mut citations = Vec::new();
    for event in fresh.turns.iter().flat_map(|turn| &turn.events) {
        if let ModelEvent::Item(item) = event {
            let call: serde_json::Value = serde_json::from_str(item.raw.get())?;
            if call["name"] == "record_evidence" {
                let args = call["arguments"].as_str().ok_or("missing arguments")?;
                citations.push(serde_json::from_str::<serde_json::Value>(args)?);
            }
        }
    }
    let [citation] = citations.as_slice() else {
        return Err("expected a single archived input citation".into());
    };
    let archived = include_str!("../../../../../../tests/fixtures/order-events/samples.jsonl");
    let refund = archived
        .lines()
        .find(|line| line.contains("RefundIssued"))
        .ok_or("missing archived refund")?;
    assert_eq!(citation["source"], "file");
    assert_eq!(citation["reference"], "samples.jsonl");
    assert_eq!(citation["quote"], refund);
    Ok(())
}

#[test]
fn order_review_requires_the_exact_host_receipt_including_clocks_and_snapshots() -> Test {
    use ievolve_core::{Check, CheckEvidence, CheckObservation, CheckShell, Verdict};
    let saved = CheckResult {
        evidence: None,
        check: Check {
            shell: CheckShell::PosixSh,
            requirement: "Keep older orders readable".into(),
            command: "python3 -B reader_check.py".into(),
        },
        started_ms: 12,
        duration_ms: 5,
        verdict: Verdict::Failed,
        output: "failed at 123".into(),
    };
    let observation = CheckObservation {
        started_ms: 13,
        duration_ms: 10,
        verdict: Verdict::Failed,
    };
    let receipt = crate::verification::receipt(
        saved.check.clone(),
        CheckEvidence {
            baseline: "before".into(),
            snapshot: "after".into(),
            inputs_sha256: "inputs".into(),
            original: Some(observation.clone()),
            candidate: observation,
            files: None,
        },
        saved.output.clone(),
        Some(saved.output.clone()),
    );
    let review = |check: &CheckResult| -> Test<ModelRequest> {
        let rows = serde_json::to_string(&[
            (2, "check", serde_json::to_string(check)?),
            (3, "correction", "restore compatibility".into()),
        ])?;
        Ok(ModelRequest {
            model: "sample".into(),
            effort: "none".into(),
            tools: [].into(),
            items: vec![ievolve_model::encode(NewInput::User(format!(
                "Explain one likely cause.\nEvidence [id,kind,excerpt]: {rows}"
            )))?],
            max_output_tokens: 4096,
        })
    };
    let expected = review(&saved)?;
    let actual = response_body(&review(&receipt)?)?;
    let accepts = |body: &[u8]| matches_request("review.json", &expected, body, Some(&receipt));
    assert!(accepts(&actual)?);
    assert!(!matches_request(
        "repair.json",
        &expected,
        &actual,
        Some(&receipt)
    )?);
    let mut changed = receipt.clone();
    changed.duration_ms += 1;
    assert!(!accepts(&response_body(&review(&changed)?)?)?);
    let mut changed = receipt.clone();
    changed
        .evidence
        .as_mut()
        .ok_or("missing evidence")?
        .snapshot = "different".into();
    assert!(!accepts(&response_body(&review(&changed)?)?)?);
    let mut changed = receipt.clone();
    changed.output = "failed at 124".into();
    assert!(!accepts(&response_body(&review(&changed)?)?)?);
    let mut unrelated = review(&receipt)?;
    unrelated.max_output_tokens -= 1;
    assert!(!accepts(&response_body(&unrelated)?)?);
    Ok(())
}

#[test]
fn follow_up_goals_and_reserved_answers_never_reach_training_or_the_trial() {
    for reserved in [
        "Make one edit to messages/credit_issued.py",
        "Make one edit to messages/shipment_booked.py",
        "overpayment",
        "railfreight",
        "route_line(route)",
        "zone_line(zone)",
    ] {
        for file in [
            "review.json",
            "practice.json",
            "fresh.json",
            "reverted.json",
        ] {
            assert!(
                scope(file, reserved).is_err(),
                "leaked {reserved} in {file}"
            );
        }
    }
}

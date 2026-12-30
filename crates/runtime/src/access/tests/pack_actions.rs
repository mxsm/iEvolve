use super::*;
use crate::{PermissionMode, SessionOptions, Writes};
use ievolve_core::{AgentEvent, Check, Verdict};
use serde_json::{Value, json};

fn call(id: &str, name: &str, arguments: Value) -> Value {
    json!({"type":"function_call","call_id":id,"name":name,"arguments":arguments.to_string()})
}

async fn reply(server: &MockServer, items: Value) {
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(answer_with_calls(items))
        .up_to_n_times(1)
        .mount(server)
        .await;
}

async fn end(server: &MockServer) {
    let content = json!([{"type":"output_text","text":"Done"}]);
    let message = json!({"type":"message","role":"assistant","content":content});
    reply(server, json!([message])).await;
}

fn project(dir: &Path, server: &MockServer) -> Result<(CloudAccess, PathBuf)> {
    let root = dir.join("repo");
    fs::create_dir(&root)?;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(dir, server, vault);
    access.set(&root, true)?;
    Ok((access, root))
}

#[tokio::test]
async fn only_a_pinned_evidence_requirement_adds_the_tool_and_references() -> Result {
    let tmp = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root) = project(tmp.path(), &server)?;
    let draft = super::pins::fixture(&access, &root)?;
    for n in 0..2 {
        if n == 1 {
            super::pins::activate(&access, &root, &draft)?;
        }
        end(&server).await;
        access
            .run_session(
                &root,
                None,
                "Review messages/order.proto",
                crate::DEFAULT_LIMITS,
                None,
                |_| Ok(()),
            )
            .await?;
    }
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 2);
    for (n, request) in requests.into_iter().enumerate() {
        let data: Value = serde_json::from_slice(&request.body)?;
        let tools = data["tools"].as_array().ok_or("tools")?;
        assert_eq!(
            tools
                .iter()
                .filter(|t| t["name"] == "record_evidence")
                .count(),
            n
        );
        let text = String::from_utf8_lossy(&request.body);
        assert!(!text.contains("python3 -m unittest"));
        assert_eq!(text.contains("external-message-compat"), n == 1);
        if n == 1 {
            for item in data["input"].as_array().ok_or("input")? {
                if item["role"] == "user" {
                    assert!(!item.to_string().contains("external-message-compat"));
                }
            }
        }
    }
    Ok(())
}

// A single path decides every match, so an extra model request is observable.
fn fixture(
    dir: &Path,
    server: &MockServer,
    command: Option<&str>,
) -> Result<(CloudAccess, PathBuf)> {
    configured(dir, server, command, "before_finish", "")
}

fn configured(
    dir: &Path,
    server: &MockServer,
    command: Option<&str>,
    moment: &str,
    more: &str,
) -> Result<(CloudAccess, PathBuf)> {
    let (access, root) = project(dir, server)?;
    fs::write(root.join("order.proto"), "reader-v1")?;
    let folder = dir.join("compat");
    fs::create_dir_all(folder.join("cases"))?;
    fs::write(
        folder.join("SKILL.md"),
        "---\nname: compat\ndescription: Check readers.\n---\nKeep old readers working.",
    )?;
    fs::write(
        folder.join("cases/public.toml"),
        "paths = ['order.proto']\napplies = true",
    )?;
    fs::write(
        folder.join("cases/internal.toml"),
        "paths = ['log.txt']\napplies = false",
    )?;
    let (action, checks) = match command {
        Some(command) => (
            format!(
                "at = '{moment}'
do = 'run_check'
check = 'reader'
on_missing = 'report_unknown'"
            ),
            format!("[checks]\nreader = {command:?}"),
        ),
        None => (
            "at = 'before_first_write'
do = 'require_evidence'
key = 'versions'
prompt = 'Cite the oldest reader.'"
                .into(),
            "[checks]".into(),
        ),
    };
    fs::write(folder.join("checks.toml"), checks)?;
    fs::write(
        folder.join("policy.toml"),
        format!(
            "schema = 1
id = 'compat'
version = 1
title = 'Reader compatibility'
[match]
paths = ['order.proto']
[budget]
extra_tokens = 4000
extra_seconds = 180
[[action]]
{action}
{more}
"
        ),
    )?;
    let draft = access.add_pack(&root, &folder)?;
    super::pins::activate(&access, &root, &draft)?;
    Ok((access, root))
}

fn edit(id: &str, old: &str, new: &str) -> Value {
    call(
        id,
        "edit",
        json!({"path":"order.proto","old_string":old,"new_string":new}),
    )
}

async fn attempt(server: &MockServer) {
    reply(
        server,
        json!([
            call("read", "read", json!({"path":"order.proto"})),
            edit("first", "reader-v1", "draft")
        ]),
    )
    .await;
}

fn writable(id: Option<&str>, checks: Vec<Check>) -> SessionOptions<'_> {
    SessionOptions {
        id,
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: PermissionMode::Auto,
        writes: Writes::Project { denied: vec![] },
        checks,
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: None,
    }
}

async fn run(access: &CloudAccess, root: &Path, expected: Verdict) -> Result<Vec<AgentEvent>> {
    // Deliberately use the same name as the pack's check.
    let required = Check {
        shell: ievolve_core::CheckShell::PosixSh,
        requirement: "reader".into(),
        command: "test -s order.proto".into(),
    };
    let options = writable(None, vec![required.clone()]);
    let mut events = vec![];
    let result = access
        .run(root, "Update order.proto", options, |e| {
            events.push(e);
            Ok(())
        })
        .await;
    if expected == Verdict::Passed {
        result?;
    } else {
        assert!(
            matches!(result, Err(e) if e.code == "not_verified"),
            "{events:?}"
        );
    }
    assert!(events.contains(&AgentEvent::Acceptance(vec![required.clone()])));
    for event in &events {
        if let AgentEvent::Checked(receipt) = event {
            assert_eq!(receipt.check, required);
            assert_eq!(receipt.verdict, Verdict::Passed);
        }
    }
    let Some(AgentEvent::Summary {
        changed,
        checks,
        verdict,
    }) = events.last()
    else {
        return Err("no final report".into());
    };
    assert_eq!(changed, &["order.proto"]);
    assert_eq!(*verdict, expected);
    assert_eq!(checks.len(), 1);
    assert!(events.contains(&AgentEvent::Checked(checks[0].clone())));
    // Successful repairs and incomplete pack checks cannot seed a suspension.
    let Some(AgentEvent::Session { id }) = events.first() else {
        return Err("missing session".into());
    };
    let state = access.consent.state_root(root, false)?;
    let session = ievolve_supervisor::Session::open(&state, &*access.credentials, Some(id))?;
    assert!(session.pack_failure().is_none());
    Ok(events)
}

#[tokio::test]
#[ignore = "requires Bubblewrap and the local process helper"]
async fn opt_out_suspends_only_after_fresh_checks_on_the_original_failed_revision() -> Result {
    for case in [
        "read",
        "same",
        "checks",
        "workspace",
        "unrelated",
        "unavailable",
        "reapproved",
    ] {
        let dir = tempfile::tempdir()?;
        let server = MockServer::start().await;
        let moment = if case == "read" {
            "after_tool"
        } else {
            "before_finish"
        };
        let (access, root) = configured(dir.path(), &server, Some("exit 7"), moment, "")?;
        access.set_collection(&root, true)?;
        let required = Check {
            shell: ievolve_core::CheckShell::PosixSh,
            requirement: "reader".into(),
            command: match case {
                "unrelated" => "exit 1",
                "unavailable" => "missing-required-program",
                _ => "test -s order.proto",
            }
            .into(),
        };
        let options = writable(None, vec![required.clone()]);
        if case == "read" {
            reply(
                &server,
                json!([call("read", "read", json!({"path":"order.proto"}))]),
            )
            .await;
        } else {
            attempt(&server).await;
        }
        end(&server).await;
        end(&server).await;
        let mut id = None;
        let mut status = Vec::new();
        let result = access
            .run(&root, "Update order.proto", options, |event| {
                match event {
                    AgentEvent::Session { id: session } => id = Some(session),
                    AgentEvent::Pack(p) => status.push(format!("{} {}", p.action, p.result)),
                    AgentEvent::Checked(c) => status.push(format!("required {:?}", c.verdict)),
                    _ => {}
                }
                Ok(())
            })
            .await;
        assert!(
            matches!(&result, Err(e) if e.code == "verification_failed"),
            "{case} {result:?} {status:?}"
        );
        assert!(access.pack_status(&root)?[0].selected);
        if case == "workspace" {
            fs::write(root.join("order.proto"), "other")?;
        }
        if case == "reapproved" {
            let version = &access.pack_versions(&root)?[0];
            super::pins::canary(&access, &root, version)?;
        }

        let mut resumed = writable(Some(id.as_deref().ok_or("session")?), vec![]);
        if case == "checks" {
            resumed.remove_checks.push(required.requirement.clone());
            resumed.checks.push(Check {
                shell: ievolve_core::CheckShell::PosixSh,
                requirement: required.requirement.clone(),
                command: "true".into(),
            });
        }
        end(&server).await;
        let mut checks = vec![];
        access
            .run_numbered(
                &root,
                "Continue",
                resumed,
                crate::Control::default().without_packs(),
                |u| {
                    if let AgentEvent::Checked(result) = u.event {
                        checks.push(result);
                    }
                    Ok(())
                },
            )
            .await?;
        if matches!(case, "same" | "read") {
            assert_eq!(checks.len(), 1, "{case} {status:?}");
            assert_eq!(checks[0].check, required);
            assert_eq!(checks[0].verdict, Verdict::Passed);
            assert_eq!(access.pack_status(&root)?[0].version.state, "suspended");
        } else {
            assert!(checks.is_empty(), "{case}");
            assert!(access.pack_status(&root)?[0].selected, "{case}");
        }
        assert_eq!(access.pack_uses(&root, "compat")?.len(), 1);
    }
    Ok(())
}

#[tokio::test]
#[ignore = "requires Bubblewrap and the local process helper"]
async fn a_zero_retry_limit_stops_repair_of_a_failed_supplemental_check() -> Result {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root) = configured(
        dir.path(),
        &server,
        Some("exit 7"),
        "before_finish",
        "[[action]]\nat = 'on_failure'\ndo = 'limit_retry'\nmax = 0",
    )?;
    attempt(&server).await;
    end(&server).await;
    end(&server).await;
    let options = writable(None, vec![]);
    let result = access
        .run(&root, "Update order.proto", options, |_| Ok(()))
        .await;
    assert!(matches!(result, Err(e) if e.code == "pack_retry_limit"));
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 2);
    Ok(())
}

#[tokio::test]
#[ignore = "requires Bubblewrap and the local process helper"]
async fn the_first_edit_waits_for_an_exact_visible_quote() -> Result {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root) = fixture(dir.path(), &server, None)?;
    attempt(&server).await;
    for (id, quote, retry) in [
        ("wrong", "reader-v9", "blocked"),
        ("exact", "reader-v1", "saved"),
    ] {
        let citation = json!({
            "pack":"compat","key":"versions","source":"file",
            "reference":"order.proto","quote":quote,"reason":""
        });
        reply(
            &server,
            json!([
                call(id, "record_evidence", citation),
                edit(retry, "reader-v1", "reader-v2")
            ]),
        )
        .await;
    }
    end(&server).await;
    let events = run(&access, &root, Verdict::Passed).await?;
    let outcomes = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Pack(p) if p.action == "record_evidence" => Some(p.result.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(outcomes, ["rejected", "confirmed"]);
    for id in ["first", "wrong", "blocked", "exact", "saved"] {
        assert!(
            events.contains(&AgentEvent::ToolFinished {
                id: id.into(),
                ok: matches!(id, "exact" | "saved")
            }),
            "{id}"
        );
    }
    let requests = server.received_requests().await.ok_or("requests")?;
    assert_eq!(requests.len(), 4);
    assert!(std::str::from_utf8(&requests[1].body)?.contains("Cite the oldest reader."));
    assert!(std::str::from_utf8(&requests[2].body)?.contains("Quote not confirmed"));
    assert_eq!(fs::read(root.join("order.proto"))?, b"reader-v2");
    Ok(())
}

#[tokio::test]
#[ignore = "requires Bubblewrap and the local process helper"]
async fn an_unavailable_reason_releases_the_edit_but_cannot_verify_it() -> Result {
    let dir = tempfile::tempdir()?;
    let server = MockServer::start().await;
    let (access, root) = fixture(dir.path(), &server, None)?;
    attempt(&server).await;
    let missing = json!({
        "pack":"compat","key":"versions","source":"unavailable",
        "reference":"","quote":"","reason":"No release list exists."
    });
    reply(
        &server,
        json!([
            call("missing", "record_evidence", missing),
            edit("retry", "reader-v1", "reader-v2")
        ]),
    )
    .await;
    end(&server).await;
    let events = run(&access, &root, Verdict::NotVerified).await?;
    assert!(events.iter().any(|e| matches!(e,AgentEvent::Pack(p) if p.action == "record_evidence" && p.result=="unverified")));
    for id in ["first", "missing", "retry"] {
        assert!(events.contains(&AgentEvent::ToolFinished {
            id: id.into(),
            ok: id != "first"
        }));
    }
    assert_eq!(server.received_requests().await.ok_or("requests")?.len(), 3);
    assert_eq!(fs::read(root.join("order.proto"))?, b"reader-v2");
    Ok(())
}

#[tokio::test]
#[ignore = "requires Bubblewrap and the local process helper"]
async fn only_a_failed_pack_check_starts_repair_and_its_writes_are_discarded() -> Result {
    for (command, expected) in [
        (
            "touch pack-scratch; grep -q reader-v2 order.proto || { echo reader_mismatch; exit 7; }",
            Verdict::Passed,
        ),
        ("missing-pack-reader", Verdict::NotVerified),
    ] {
        let dir = tempfile::tempdir()?;
        let server = MockServer::start().await;
        let (access, root) = fixture(dir.path(), &server, Some(command))?;
        attempt(&server).await;
        end(&server).await;
        if expected == Verdict::Passed {
            reply(
                &server,
                json!([
                    call("inspect", "read", json!({"path":"order.proto"})),
                    edit("repair", "draft", "reader-v2")
                ]),
            )
            .await;
            end(&server).await;
        }
        let events = run(&access, &root, expected).await?;
        assert!(!serde_json::to_string(&events)?.contains(command));
        let history = access.pack_uses(&root, "compat")?;
        assert_eq!(history.len(), 1);
        let usage = &history[0].measured;
        assert_eq!(usage.findings, u64::from(expected == Verdict::Passed));
        assert!(usage.extra_ms > 0);
        if expected == Verdict::Passed {
            assert_eq!(usage.unchanged, Some(false));
            assert!(!history[0].misfire());
        }
        let stored = serde_json::to_string(&history)?;
        for hidden in [command, "reader_mismatch", "order.proto", "pack-scratch"] {
            assert!(!stored.contains(hidden));
        }
        let requests = server.received_requests().await.ok_or("requests")?;
        for request in &requests {
            let text = std::str::from_utf8(&request.body)?;
            assert!(!text.contains(command) && !text.contains("pack-scratch"));
            assert!(!text.contains("record_evidence"));
        }
        assert!(!root.join("pack-scratch").try_exists()?);
        let file = fs::read_to_string(root.join("order.proto"))?;
        if expected == Verdict::Passed {
            assert_eq!(requests.len(), 4);
            let repair: Value = serde_json::from_slice(&requests[2].body)?;
            let input = repair["input"].as_array().ok_or("repair context")?;
            assert!(input.iter().any(|item| {
                item["role"] == "developer" && item.to_string().contains("reader_mismatch")
            }));
            assert_eq!(file, "reader-v2");
        } else {
            assert_eq!(requests.len(), 2);
            assert_eq!(file, "draft");
        }
    }
    Ok(())
}

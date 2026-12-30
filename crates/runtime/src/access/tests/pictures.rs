use super::*;
use ievolve_core::{AgentEvent, RunError};
use serde_json::{Value, json};

#[tokio::test]
async fn a_clipboard_picture_becomes_image_input_but_never_evidence_text() -> Result {
    struct Owner(crate::Picture);
    impl crate::User for Owner {
        fn pictures(&self) -> &[crate::Picture] {
            std::slice::from_ref(&self.0)
        }
        fn approve(
            &self,
            _: &AgentEvent,
            _: crate::Offer<'_>,
        ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
            Ok(None)
        }
    }
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("cart");
    fs::create_dir(&p)?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&p, true)?;
    access.set_collection(&p, true)?;
    let owner = Owner(crate::Picture::rgba(2, 2, vec![255; 16])?);
    let opts = crate::SessionOptions {
        id: None,
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: crate::PermissionMode::ReadOnly,
        writes: crate::Writes::Disabled,
        checks: vec![],
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: Some(&owner),
    };
    Mock::given(method("POST")).respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"white"}]}]))).mount(&server).await;
    access.run(&p, "color?", opts, |_| Ok(())).await?;
    let log = server.received_requests().await.ok_or("requests")?;
    let body: Value = serde_json::from_slice(&log[0].body)?;
    let content = &body["input"]
        .as_array()
        .and_then(|v| v.last())
        .ok_or("message")?["content"];
    assert_eq!(content[0]["text"], "color?");
    assert_eq!(content[1]["image_url"], owner.0.url());
    assert!(!format!("{:?}", access.evidence(&p, None)?).contains("base64"));
    Ok(())
}
#[tokio::test]
async fn an_unconfirmed_image_read_never_sends_pixels() -> Result {
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("cart");
    fs::create_dir(&p)?;
    fs::write(
        p.join("sample.png"),
        include_bytes!("../../../../../tests/fixtures/images/red.png"),
    )?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let access = temporary(temp.path(), &server, vault);
    access.set(&p, true)?;
    let call = json!([{"type":"function_call","name":"read","call_id":"a","arguments":json!({"path":"sample.png"}).to_string()}]);
    Mock::given(method("POST"))
        .respond_with(answer_with_calls(call))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST")).respond_with(answer_with_calls(json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"No approval"}]}]))).mount(&server).await;
    access
        .run_session(
            &p,
            None,
            "read sample.png",
            crate::DEFAULT_LIMITS,
            None,
            |_| Ok(()),
        )
        .await?;
    let req = server.received_requests().await.ok_or("requests")?;
    let last = String::from_utf8_lossy(&req[1].body);
    assert!(!last.contains("base64") && last.contains("Image read not approved"));
    Ok(())
}
#[tokio::test]
async fn replay_two_images_from_the_example_and_match_the_exact_requests() -> Result {
    use ievolve_model::{Recording, openai::response_body};
    struct Approve;
    impl crate::User for Approve {
        fn approve(
            &self,
            e: &AgentEvent,
            _: crate::Offer<'_>,
        ) -> std::result::Result<Option<crate::ApprovalReply>, RunError> {
            Ok(matches!(e,AgentEvent::ApprovalRequested{request,..} if request.contains("two.png")).then_some(crate::ApprovalReply::Once))
        }
    }
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let recording = Recording::load(&base.join("replays/images.json"))?;
    let temp = tempfile::tempdir()?;
    let p = temp.path().join("cart");
    fs::create_dir(&p)?;
    fs::copy(base.join("fixtures/images/red.png"), p.join("one.png"))?;
    fs::copy(base.join("fixtures/images/blue.png"), p.join("two.png"))?;
    let server = MockServer::start().await;
    let vault = Arc::new(FakeStore::default());
    vault.save(NAME, &FAKE.into())?;
    let mut access = temporary(temp.path(), &server, vault).for_recording(&recording);
    access.bundled_skills = crate::skills::BUNDLED;
    access.set(&p, true)?;
    super::interface::replay_responses(&server, &recording).await;
    let opts = crate::SessionOptions {
        id: None,
        limits: crate::DEFAULT_LIMITS,
        record: None,
        mode: crate::PermissionMode::ReadOnly,
        writes: crate::Writes::Disabled,
        checks: vec![],
        remove_checks: vec![],
        plan: false,
        approve_plan: false,
        user: Some(&Approve),
    };
    let mut answer = String::new();
    access.run(&p,"Name the solid color of @one.png then use read once to inspect two.png. Reply with the two colors in that order, in English, separated by a comma. Do not use any other tools.",opts,|event|{
       if let AgentEvent::Text(text)=event{answer.push_str(&text);}
       Ok(())
    }).await?;
    assert_eq!(answer, "red, blue");
    let sent = server.received_requests().await.ok_or("requests")?;
    assert_eq!(sent.len(), 2);
    for (req, turn) in sent.iter().zip(&recording.turns) {
        assert!(req.body == response_body(&turn.request)?);
    }
    Ok(())
}

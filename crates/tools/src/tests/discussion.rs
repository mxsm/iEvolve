use super::*;
use std::thread;

struct Mock(thread::ThreadId);

impl Discussion for Mock {
    fn ask(
        &self,
        question: &str,
        options: &[String],
    ) -> std::result::Result<Option<String>, RunError> {
        assert_ne!(thread::current().id(), self.0);
        if question == "Unavailable" {
            return Ok(None);
        }
        assert_eq!(question, "Choose a path");
        if options.is_empty() {
            return Ok(Some("Another path".into()));
        }
        assert_eq!(options, ["左", "右"]);
        Ok(Some("右".into()))
    }

    fn update(&self, steps: &[String]) -> std::result::Result<(), RunError> {
        assert_ne!(thread::current().id(), self.0);
        assert_eq!(steps, ["Inspect", "Test"]);
        Ok(())
    }
}

#[tokio::test(flavor = "current_thread")]
async fn discussion_is_stable_and_absence_never_selects_an_answer() -> Result {
    let mock = Arc::new(Mock(thread::current().id()));
    let tools = discussion(mock.clone())?;
    let again = discussion(mock)?;
    assert_eq!(tools.len(), 2);
    for (index, name, list, required) in [
        (0, "ask_user", "options", json!(["question", "options"])),
        (1, "update_plan", "steps", json!(["steps"])),
    ] {
        let spec = tools[index].spec();
        assert_eq!(spec.name, name);
        assert_eq!(spec.retry, RetrySafety::Repeatable);
        assert_eq!(spec.parameters.get(), again[index].spec().parameters.get());
        let schema: Value = serde_json::from_str(spec.parameters.get())?;
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["required"], required);
        assert_eq!(schema["properties"][list]["items"]["type"], "string");
    }
    for (index, args, ok, answer) in [
        (
            0,
            json!({"question":"Unavailable","options":["Approve","Reject"]}),
            false,
            "No user is available to answer.",
        ),
        (
            0,
            json!({"question":"Choose a path","options":[]}),
            true,
            "Another path",
        ),
        (
            0,
            json!({"question":"Choose a path","options":["左","右"]}),
            true,
            "右",
        ),
        (
            1,
            json!({"steps":["Inspect","Test"]}),
            true,
            "Plan updated.",
        ),
    ] {
        let tool = &tools[index];
        let request = call(&tool.spec().name, args)?;
        assert!(tool.effects(&request)?.is_empty());
        assert_eq!(
            tool.run(&request).await?,
            ToolOutput {
                image: None,
                ok,
                output: answer.into()
            }
        );
    }
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn malformed_discussion_is_rejected_before_dispatch() -> Result {
    let tools = discussion(Arc::new(Mock(thread::current().id())))?;
    assert_eq!(tools.len(), 2);
    for (i, args) in [
        (0, json!({"question":"x"})),
        (0, json!({"question":"  ","options":[]})),
        (0, json!({"question":"x".repeat(1025),"options":[]})),
        (0, json!({"question":"x","options":["a\nb"]})),
        (0, json!({"question":"x","options":vec!["a";9]})),
        (0, json!({"question":"x","options":[],"approved":true})),
        (0, json!({"steps":["read"]})),
        (1, json!({"steps":[]})),
        (1, json!({"steps":[""]})),
        (1, json!({"steps":["x".repeat(257)]})),
        (1, json!({"steps":vec!["x";17]})),
        (1, json!({"steps":["ok"],"allow":true})),
        (1, json!([["read"]])),
    ] {
        let request = call(&tools[i].spec().name, args)?;
        assert!(tools[i].effects(&request).is_err());
        assert_eq!(tools[i].run(&request).await.err(), Some(invalid()));
    }
    Ok(())
}

#[tokio::test]
async fn only_new_plan_tools_accept_linked_steps_and_reject_claimed_verification() -> Result {
    let mock = Arc::new(Mock(thread::current().id()));
    let old = discussion_for(mock.clone(), ievolve_core::NativeTools::Results)?;
    let tools = discussion_for(mock, ievolve_core::NativeTools::Plans)?;
    assert_eq!(old.len(), 2);
    assert_eq!(tools.len(), 3);
    assert_eq!(tools[2].spec().name, "plan_status");
    assert!(
        tools[2]
            .effects(&call("plan_status", json!({}))?)?
            .is_empty()
    );
    assert!(
        tools[2]
            .effects(&call("plan_status", json!({"extra":true}))?)
            .is_err()
    );
    let change = |state: &str, links: Value, refs: Value| {
        call(
            "update_plan",
            json!({"revision":0,"steps":[{
                "id":"","title":"Investigate","state":state,"requirement_ids":links,"references":refs
            }]}),
        )
    };
    let valid = change("reported", json!([]), json!(["docs/cli.md"]))?;
    assert!(tools[1].effects(&valid)?.is_empty());
    assert!(old[1].effects(&valid).is_err());
    for request in [
        change("verified", json!(["r1"]), json!([]))?,
        change("reported", json!([]), json!([]))?,
        change("reported", json!(["r1"]), json!(["src"]))?,
        change("reported", json!([]), json!(["src\nother"]))?,
        change("awaiting_verification", json!([]), json!([]))?,
    ] {
        assert!(tools[1].effects(&request).is_err());
    }
    Ok(())
}

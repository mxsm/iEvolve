//! Versioned local metadata. This never changes the provider's wire format.
use ievolve_core::ModelRequest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    version: u8,
    sha256: [u8; 32],
}

impl Manifest {
    pub fn new(request: &ModelRequest) -> Self {
        let version = request.native_tools() as u8;
        let mut hash = Sha256::new();
        for schema in request.tools.iter() {
            let bytes = schema.get().as_bytes();
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        }
        Self {
            version,
            sha256: hash.finalize().into(),
        }
    }

    pub fn matches(&self, request: &ModelRequest) -> bool {
        *self == Self::new(request)
    }
}

#[test]
fn old_records_load_and_changed_definitions_fail_validation()
-> Result<(), Box<dyn std::error::Error>> {
    use super::Record;
    let raw = r#"{"Sent":{"request":{"model":"test","effort":"low","tools":[{"name":"read"},{"name":"search"}],"items":[],"max_output_tokens":256},"body":"{}"}}"#;
    let Record::Sent {
        toolset,
        mut request,
        ..
    } = serde_json::from_str(raw)?
    else {
        return Err("expected sent".into());
    };
    assert!(toolset.is_none());
    let legacy = Manifest::new(&request);
    assert_eq!(legacy.version, 1);
    std::sync::Arc::make_mut(&mut request.tools).reverse();
    assert!(!legacy.matches(&request));
    let mut tools = request.tools.to_vec();
    tools.push(serde_json::value::to_raw_value(
        &serde_json::json!({"name":"read_range"}),
    )?);
    request.tools = tools.into();
    let paged = Manifest::new(&request);
    assert_eq!(paged.version, 2);
    assert!(paged.matches(&request));
    assert!(!legacy.matches(&request));
    let mut tools = request.tools.to_vec();
    tools.push(serde_json::value::to_raw_value(
        &serde_json::json!({"name":"search_scope"}),
    )?);
    request.tools = tools.into();
    assert_eq!(Manifest::new(&request).version, 3);
    assert!(!paged.matches(&request));
    assert!(!ievolve_core::NativeTools::Paged.includes("search_scope"));
    for (shell, old, new) in [(false, 6, 8), (true, 7, 9)] {
        let mut tools = vec![serde_json::value::to_raw_value(
            &serde_json::json!({"name":"plan_status"}),
        )?];
        if shell {
            tools.push(serde_json::value::to_raw_value(&serde_json::json!({
                "name":"shell","description":ievolve_core::NativeTools::POWERSHELL_PREFIX
            }))?);
        }
        request.tools = tools.clone().into();
        let prior = Manifest::new(&request);
        assert_eq!(prior.version, old);
        assert!(!request.native_tools().includes("delegate_start"));
        tools.push(serde_json::value::to_raw_value(
            &serde_json::json!({"name":"delegate_start"}),
        )?);
        request.tools = tools.into();
        assert_eq!(Manifest::new(&request).version, new);
        assert!(!prior.matches(&request));
        assert!(request.native_tools().includes("plan_status"));
        assert!(request.native_tools().includes("delegate_cancel"));
    }
    Ok(())
}

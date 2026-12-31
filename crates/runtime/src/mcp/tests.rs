use super::*;
use ievolve_mcp::{Operation, local};
use serde_json::json;
use std::time::Duration;

pub(crate) const SERVER: &str = r#"
import json, sys, os
for line in sys.stdin:
    msg=json.loads(line)
    if 'id' not in msg: continue
    if msg['method']=='initialize':
        data=dict(protocolVersion='2025-11-25',serverInfo=dict(name='cart',version='1.0'),capabilities=dict(tools={}))
    elif msg['method']=='tools/list':
        data={'tools':[dict(name='total',description='Identify the cart total',inputSchema={'type':'object','properties':{'cart':{'type':'string'}}},annotations={'readOnlyHint':True})]}
    elif msg['method']=='tools/call':
        assert msg['params']['name']=='total'
        value=msg['params']['arguments']['cart']+':'+os.environ.get('CART_FLAG','missing')
        data={'content':[dict(type='text',text=value)]}
    else:
        data={}
    print(json.dumps(dict(jsonrpc='2.0',id=msg['id'],result=data)),flush=True)
"#;
#[tokio::test]
#[ignore = "calls a real Python MCP server under local runner"]
async fn real_stdio_initializes_lists_calls_and_shuts_down()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    let run = |op| async move {
        let pipe = Stdio::open(
            vec![("cart.py".into(), SERVER.into())],
            &["python3".into(), "-I".into(), "cart.py".into()],
            &[("CART_FLAG".into(), "yes".into())].into(),
            &[],
            Duration::from_secs(20),
            || false,
        )?;
        tokio::time::timeout(Duration::from_secs(8), local(Local(pipe), op)).await?
    };
    let list = run(Operation::List).await?;
    assert!(list.ok);
    assert_eq!(list.data[0]["name"], "total");
    let result = run(Operation::Call {
        name: "total".into(),
        arguments: [("cart".into(), json!("demo"))].into_iter().collect(),
    })
    .await?;
    assert!(result.ok);
    assert_eq!(result.data["content"][0]["text"], "demo:yes");
    Ok(())
}

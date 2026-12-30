//! MCP client transport and response limits. The host owns permissions and process lifetime.
use serde_json::Value;
mod http;
pub mod server;
pub use http::remote;
use std::io;
pub trait Lines: Send + 'static {
    fn send(&self, line: &[u8]) -> io::Result<()>;
    fn try_line(&mut self) -> io::Result<Option<Vec<u8>>>;
}
pub enum Operation {
    List,
    Call {
        name: String,
        arguments: serde_json::Map<String, Value>,
    },
}
#[derive(Debug)]
pub struct Response {
    pub ok: bool,
    pub data: Value,
}

use rmcp::{
    RoleClient, ServiceExt,
    model::{
        CallToolRequestParams, ClientJsonRpcMessage, PaginatedRequestParams, ServerJsonRpcMessage,
    },
    transport::Transport,
};

struct Pipe<L>(Option<L>);

impl<L: Lines> Transport<RoleClient> for Pipe<L> {
    type Error = io::Error;
    fn send(
        &mut self,
        item: ClientJsonRpcMessage,
    ) -> impl Future<Output = io::Result<()>> + Send + 'static {
        let result = serde_json::to_vec(&item)
            .map_err(io::Error::from)
            .and_then(|line| {
                self.0
                    .as_ref()
                    .ok_or(io::ErrorKind::BrokenPipe)?
                    .send(&line)
            });
        std::future::ready(result)
    }
    async fn receive(&mut self) -> Option<ServerJsonRpcMessage> {
        loop {
            if let Some(line) = self.0.as_mut()?.try_line().ok()? {
                return serde_json::from_slice(&line).ok();
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
    async fn close(&mut self) -> io::Result<()> {
        self.0.take();
        Ok(())
    }
}

pub async fn local(lines: impl Lines, op: Operation) -> io::Result<Response> {
    exchange(Pipe(Some(lines)), op).await
}

fn failed<T>(_: T) -> io::Error {
    io::Error::other("MCP request failed")
}

/// Combined encoded size of all retained definitions, before host redaction.
pub const DIRECTORY_BYTES: usize = 512 * 1024;
pub const DEFINITION_BYTES: usize = 64 * 1024;

async fn directory(service: &rmcp::Peer<RoleClient>) -> io::Result<Response> {
    let mut tools = Vec::new();
    let mut bytes = 2; // JSON array brackets
    let mut params = None;
    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..8 {
        let page = service.list_tools(params).await.map_err(failed)?;
        for tool in page.tools {
            let item = serde_json::to_value(tool)?;
            let size = serde_json::to_vec(&item)?.len();
            bytes += size + usize::from(!tools.is_empty());
            if size > DEFINITION_BYTES || bytes > DIRECTORY_BYTES || tools.len() == 512 {
                return Err(io::ErrorKind::InvalidData.into());
            }
            tools.push(item);
        }
        let Some(cursor) = page.next_cursor else {
            return Ok(Response {
                ok: true,
                data: Value::Array(tools),
            });
        };
        if cursor.len() > 4096 || !seen.insert(cursor.clone()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        params = Some(PaginatedRequestParams::default().with_cursor(Some(cursor)));
    }
    Err(io::ErrorKind::InvalidData.into())
}

async fn exchange(
    transport: impl Transport<RoleClient> + 'static,
    op: Operation,
) -> io::Result<Response> {
    let service = ().serve(transport).await.map_err(failed)?;
    let response = async {
        match op {
            Operation::List => directory(&service).await,
            Operation::Call { name, arguments } => {
                let params = CallToolRequestParams::new(name).with_arguments(arguments);
                let res = service.call_tool(params).await.map_err(failed)?;
                Ok(Response {
                    ok: !res.is_error.unwrap_or(false),
                    data: serde_json::to_value(res)?,
                })
            }
        }
    }
    .await;
    service.cancel().await.map_err(failed)?;
    response
}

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
    model::{CallToolRequestParams, ClientJsonRpcMessage, ServerJsonRpcMessage},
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

async fn exchange(
    transport: impl Transport<RoleClient> + 'static,
    op: Operation,
) -> io::Result<Response> {
    let service = ().serve(transport).await.map_err(failed)?;
    let response = async {
        match op {
            Operation::List => {
                let tools = service
                    .list_all_tools_with_max_pages(8)
                    .await
                    .map_err(failed)?
                    .items;
                if tools.len() > 512 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                Ok(Response {
                    ok: true,
                    data: serde_json::to_value(tools)?,
                })
            }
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

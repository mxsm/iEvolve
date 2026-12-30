use std::{future::Future, pin::Pin, sync::Arc, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// One entry of the conversation, kept exactly as the provider sent it or will receive it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Item {
    pub raw: Box<RawValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ItemKind {
    Message,
    Reasoning,
    ToolCall {
        call_id: String,
        name: String,
        arguments: String,
    },
    ToolResult {
        call_id: String,
    },
    Other,
}

/// What the kernel wants to add. Only the provider knows how to write it down.
#[derive(Clone, Debug)]
pub enum NewInput {
    Guidance(String),
    User(String),
    Pictures {
        text: String,
        images: Vec<String>,
    },
    ToolImage {
        call_id: String,
        output: String,
        image: String,
    },
    ToolResult {
        call_id: String,
        output: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRequest {
    pub model: String,
    pub effort: String,
    pub tools: Arc<[Box<RawValue>]>,
    pub items: Vec<Item>,
    pub max_output_tokens: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ModelEvent {
    /// Clear provisional text and thinking from the previous attempt.
    Discarded,
    Text(String),
    Thinking(String),
    Item(Item),
    Finished {
        stop: Stop,
        usage: Usage,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stop {
    Complete,
    OutputLimit,
    Filtered,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub cache_write: u64,
    pub output: u64,
    pub reasoning: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    #[error("replay: {0}")]
    Replay(String),
    #[error("invalid conversation item")]
    InvalidItem,
    /// Worth trying again after the delay.
    #[error("provider busy")]
    Busy { retry_after: Option<Duration> },
    /// The connection broke before the reply was complete.
    #[error("interrupted response")]
    Interrupted,
    /// The user has to act: add credit, raise a limit, or replace the key.
    #[error("user action required: {code}")]
    NeedsUser { code: String },
    /// The request itself is wrong. Sending it again will not help.
    #[error("request rejected: {code}")]
    Rejected { code: String, message: String },
}

pub trait ModelProvider: Send + Sync {
    fn encode(&self, input: NewInput) -> Result<Item, ModelError>;
    /// No tool may run before `Finished` arrives. Dropping the stream cancels the request.
    fn stream<'a>(
        &'a self,
        request: &'a ModelRequest,
    ) -> BoxFut<'a, Result<Box<dyn ModelStream>, ModelError>>;
}

pub trait ModelStream: Send {
    fn next(&mut self) -> BoxFut<'_, Option<Result<ModelEvent, ModelError>>>;
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        self.raw.get() == other.raw.get()
    }
}

/// Native tool families. The actual definition list remains authoritative
/// for a restored request, including task-specific restrictions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum NativeTools {
    Original = 1,
    Paged = 2,
    Scoped = 3,
    Results = 4,
    PowerShell = 5,
    Plans = 6,
    PowerShellPlans = 7,
    #[cfg_attr(not(windows), default)]
    Background = 8,
    #[cfg_attr(windows, default)]
    PowerShellBackground = 9,
}

impl NativeTools {
    // Part of the versioned tool definition, like the names below. Never
    // infer the shell from a user message, command text or the current host.
    pub const POWERSHELL_PREFIX: &str = "Windows PowerShell 5.1. ";

    pub const fn shell(self) -> crate::CheckShell {
        match self {
            Self::PowerShell | Self::PowerShellPlans | Self::PowerShellBackground => {
                crate::CheckShell::PowerShell
            }
            _ => crate::CheckShell::PosixSh,
        }
    }

    pub fn includes(self, name: &str) -> bool {
        match name {
            "read_range" => self != Self::Original,
            "search_scope" => !matches!(self, Self::Original | Self::Paged),
            "read_result" => !matches!(self, Self::Original | Self::Paged | Self::Scoped),
            "plan_status" => matches!(
                self,
                Self::Plans | Self::PowerShellPlans | Self::Background | Self::PowerShellBackground
            ),
            "delegate_start" | "delegate_status" | "delegate_wait" | "delegate_cancel" => {
                matches!(self, Self::Background | Self::PowerShellBackground)
            }
            _ => true,
        }
    }
}

impl ModelRequest {
    pub fn native_tools(&self) -> NativeTools {
        #[derive(Deserialize)]
        struct Shell<'a> {
            name: &'a str,
            description: &'a str,
        }
        if self.tools.iter().any(|definition| {
            serde_json::from_str::<Shell<'_>>(definition.get()).is_ok_and(|tool| {
                tool.name == "shell" && tool.description.starts_with(NativeTools::POWERSHELL_PREFIX)
            })
        }) {
            if self.has_tool("delegate_start") {
                NativeTools::PowerShellBackground
            } else if self.has_tool("plan_status") {
                NativeTools::PowerShellPlans
            } else {
                NativeTools::PowerShell
            }
        } else if self.has_tool("delegate_start") {
            NativeTools::Background
        } else if self.has_tool("plan_status") {
            NativeTools::Plans
        } else if self.has_tool("read_result") {
            NativeTools::Results
        } else if self.has_tool("search_scope") {
            NativeTools::Scoped
        } else if self.has_tool("read_range") {
            NativeTools::Paged
        } else {
            NativeTools::Original
        }
    }

    /// Read the capabilities actually recorded for this request. The kernel
    /// still validates the complete definitions and their order before use.
    pub fn has_tool(&self, name: &str) -> bool {
        #[derive(Deserialize)]
        struct ToolName<'a> {
            name: &'a str,
        }
        self.tools.iter().any(|definition| {
            serde_json::from_str::<ToolName<'_>>(definition.get())
                .is_ok_and(|tool| tool.name == name)
        })
    }
}

impl Item {
    /// Classifies the item by its JSON `type` field without changing the original bytes.
    ///
    /// If `type` is missing, `null`, or an unknown string such as `"future"`,
    /// this method returns [`Ok(ItemKind::Other)`](ItemKind::Other).
    ///
    /// # Errors
    ///
    /// Returns [`ModelError::InvalidItem`] if the item cannot be decoded, if
    /// `type` is neither a string nor `null`, or if a required field of a
    /// `function_call` or `function_call_output` is missing or has the wrong type.
    ///
    /// For example, `{"type":"function_call"}` lacks `call_id`, `name`, and
    /// `arguments`, so this method returns `Err(ModelError::InvalidItem)`.
    pub fn kind(&self) -> Result<ItemKind, ModelError> {
        // Read only the discriminator before decoding fields specific to a known item.
        #[derive(Deserialize)]
        struct Tag {
            r#type: Option<String>,
        }
        #[derive(Deserialize)]
        struct Call {
            call_id: String,
            name: String,
            arguments: String,
        }
        #[derive(Deserialize)]
        struct Output {
            call_id: String,
        }
        let raw = self.raw.get();
        let tag: Tag = serde_json::from_str(raw).map_err(|_| ModelError::InvalidItem)?;
        Ok(match tag.r#type.as_deref() {
            Some("message") => ItemKind::Message,
            Some("reasoning") => ItemKind::Reasoning,
            Some("function_call") => {
                let Call {
                    call_id,
                    name,
                    arguments,
                } = serde_json::from_str(raw).map_err(|_| ModelError::InvalidItem)?;
                ItemKind::ToolCall {
                    call_id,
                    name,
                    arguments,
                }
            }
            Some("function_call_output") => {
                let Output { call_id } =
                    serde_json::from_str(raw).map_err(|_| ModelError::InvalidItem)?;
                ItemKind::ToolResult { call_id }
            }
            _ => ItemKind::Other,
        })
    }
}

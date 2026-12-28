//! MCP search/execute tool definitions, dispatch, and bounded output serialization.

mod definitions;
mod execution;
mod output;
mod truncate;

/// JSON-RPC `-32602 Invalid params` error payload returned for malformed `tools/call` arguments.
#[derive(Debug, Clone)]
pub struct ToolParamError {
    /// Human-readable diagnostic message.
    pub message: String,
}

pub use definitions::list_tools_value;
pub use execution::call_tool;

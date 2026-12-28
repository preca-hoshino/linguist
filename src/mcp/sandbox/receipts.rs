//! Bounded host-side receipts that survive a rejected or timed-out snippet.

use std::sync::Mutex;

use serde_json::{Value, json};

use crate::mcp::dispatcher::{McpApiRequest, McpApiResponse};
use crate::mcp::operations::lookup;

/// Maximum number of calls retained in an invocation report.
const MAX_RECEIPTS: usize = 32;

/// Invocation-local tracker shared between the caller and sandbox worker.
#[derive(Debug, Default)]
pub(in crate::mcp) struct Receipts(Mutex<State>);

/// Mutable receipt data protected by the tracker lock.
#[derive(Debug, Default)]
struct State {
    /// Whether the invocation has returned to the caller.
    closed: bool,
    /// Number of admitted requests.
    calls: usize,
    /// Retained receipts in request order.
    entries: Vec<Value>,
    /// Requests beyond the entry cap.
    omitted: usize,
}

impl Receipts {
    /// Records an admitted request before dispatch.
    pub(in crate::mcp) fn start(&self, req: &McpApiRequest) -> Option<(usize, bool)> {
        let mut state = self.0.lock().ok()?;
        if state.closed {
            return None;
        }
        state.calls += 1;
        let index = state.calls;
        // Record canonical routes, never user-supplied URLs, query values or bodies.
        let operation = lookup(&req.method, req.path.trim());
        let mut entry = json!({"index":index,"outcome":"unknown"});
        let write = operation.is_some_and(|op| !op.side_effect.allowed(true));
        if let Some(op) = operation {
            entry["operation"] = json!(op.id);
            entry["method"] = json!(op.method);
            entry["path"] = json!(op.path);
        }
        if state.entries.len() < MAX_RECEIPTS {
            state.entries.push(entry);
        } else {
            state.omitted += 1;
        }
        Some((index, write))
    }

    /// Records an admitted typed operation call before execution.
    pub(in crate::mcp) fn start_typed(
        &self,
        operation: &str,
        write: bool,
    ) -> Option<(usize, bool)> {
        let mut state = self.0.lock().ok()?;
        if state.closed {
            return None;
        }
        state.calls += 1;
        let index = state.calls;
        let entry = json!({
            "index": index,
            "operation": operation,
            "method": "OP",
            "path": operation,
            "outcome": "unknown",
        });
        if state.entries.len() < MAX_RECEIPTS {
            state.entries.push(entry);
        } else {
            state.omitted += 1;
        }
        Some((index, write))
    }

    /// Records the observed API response for a retained request.
    pub(in crate::mcp) fn finish(&self, index: usize, write: bool, response: &McpApiResponse) {
        if let Ok(mut state) = self.0.lock()
            && let Some(entry) = state.entries.get_mut(index - 1)
        {
            entry["status"] = json!(response.status);
            entry["outcome"] = json!(if response.is_ok() {
                if write { "committed" } else { "succeeded" }
            } else if write && response.status >= 500 {
                "unknown"
            } else {
                "failed"
            });
            if !response.is_ok() {
                let message = response.body["message"]
                    .as_str()
                    .map(|s| s.chars().take(384).collect::<String>());
                entry["error"] = json!({"error":response.body["error"],"message":message});
            } else if write {
                for key in ["revision", "id", "affectedCount"] {
                    if let Some(value) = response.body.get(key) {
                        entry[key] = value.clone();
                    }
                }
            }
        }
    }

    /// Stops new dispatches and takes a snapshot of their known outcomes.
    pub(in crate::mcp) fn close(&self) -> (usize, Option<Value>) {
        let Ok(mut state) = self.0.lock() else {
            return (0, None);
        };
        state.closed = true;
        let report = (state.calls != 0)
            .then(|| json!({"items":std::mem::take(&mut state.entries),"omitted":state.omitted}));
        (state.calls, report)
    }
}

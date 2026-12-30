use serde::{Deserialize, Serialize};

/// Definition of a tool the agent can invoke.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// A tool invocation requested by the model.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: serde_json::Value,
}

/// The result of executing a tool.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ToolResult {
    pub call_id: String,
    pub success: bool,
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ToolResult {
    /// What the call says: its output, or why it failed. A command that ran
    /// and failed has no `error`, only its output (the failing tests).
    pub fn text(&self) -> &str {
        match &self.error {
            Some(e) if !self.success => e,
            None if !self.success && self.output.trim().is_empty() => "failed",
            _ => &self.output,
        }
    }
}

/// Permission tier for a tool or command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionTier {
    Allowed,
    Ask,
    Denied,
}

/// Pseudo-tool for a tool call the model wrote but that could not be parsed;
/// executing it returns the parse error so the model can retry.
pub const INVALID_TOOL_CALL: &str = "invalid_tool_call";

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_failed_command_says_what_it_printed() {
        let mut r = ToolResult {
            call_id: "1".into(),
            success: false,
            output: "1 test failed: total".into(),
            error: None,
        };
        assert_eq!(r.text(), "1 test failed: total");
        r.error = Some("timed out".into());
        assert_eq!(r.text(), "timed out");
        (r.error, r.output) = (None, " ".into());
        assert_eq!(r.text(), "failed");
        r.success = true;
        assert_eq!(r.text(), " ");
    }
}

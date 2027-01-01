use dcode_ai_common::tool::{ToolCall, ToolDefinition, ToolResult};

use super::ToolExecutor;

pub struct DeletePathTool {
    workspace_root: std::path::PathBuf,
}

impl DeletePathTool {
    pub fn new(workspace_root: std::path::PathBuf) -> Self {
        Self { workspace_root }
    }
}

#[async_trait::async_trait]
impl ToolExecutor for DeletePathTool {
    fn definition(&self) -> ToolDefinition {
        ToolDefinition {
            name: "delete_path".into(),
            description: "Delete a file or directory within the workspace. This is destructive and not undoable — be certain before calling it.".into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "Path to the file or directory to delete, relative to the workspace root."
                    },
                    "recursive": {
                        "type": "boolean",
                        "description": "Required to be true to delete a non-empty directory and everything inside it; a non-empty directory fails to delete when false (default). Has no effect when path is a file."
                    }
                },
                "required": ["path"]
            }),
        }
    }

    async fn execute(&self, call: &ToolCall) -> ToolResult {
        let path = call.input["path"].as_str().unwrap_or("");
        let recursive = call.input["recursive"].as_bool().unwrap_or(false);
        let full_path = self.workspace_root.join(path);

        let canonical = match dcode_ai_common::config::canonicalize_simplified(&full_path) {
            Ok(path) if dcode_ai_common::workspace_scope::allows(&self.workspace_root, &path) => {
                path
            }
            _ => {
                return ToolResult {
                    call_id: call.id.clone(),
                    success: false,
                    output: String::new(),
                    error: Some("Path is outside the workspace".into()),
                };
            }
        };

        let home = dcode_ai_common::config::home_dir();
        if recursive
            && let Some(why) = dcode_ai_common::delete_guard::protected(&canonical, home.as_deref())
        {
            return ToolResult {
                call_id: call.id.clone(),
                success: false,
                output: String::new(),
                error: Some(dcode_ai_common::delete_guard::message(&why)),
            };
        }

        let metadata = match tokio::fs::metadata(&canonical).await {
            Ok(metadata) => metadata,
            Err(err) => {
                return ToolResult {
                    call_id: call.id.clone(),
                    success: false,
                    output: String::new(),
                    error: Some(format!("Failed to stat path: {err}")),
                };
            }
        };

        let result = if metadata.is_dir() {
            if recursive {
                tokio::fs::remove_dir_all(&canonical).await
            } else {
                tokio::fs::remove_dir(&canonical).await
            }
        } else {
            tokio::fs::remove_file(&canonical).await
        };

        match result {
            Ok(()) => ToolResult {
                call_id: call.id.clone(),
                success: true,
                output: format!("Deleted {}", canonical.display()),
                error: None,
            },
            Err(err) => ToolResult {
                call_id: call.id.clone(),
                success: false,
                output: String::new(),
                error: Some(format!("Failed to delete path: {err}")),
            },
        }
    }
}

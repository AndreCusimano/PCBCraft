//! MCP tools for autosave and backups: `list_backups`, `backup_now`, `restore_backup`.
//! The logic is in `backup.rs`.
#![allow(clippy::match_single_binding)]

use super::*;
use serde_json::{json, Value};
use std::time::SystemTime;

/// Tool schemas of this area (same shape as `mcp::tools()` entries).
pub(super) fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "list_backups",
            "description": "List the backup copies of the open project group (autosave and backup_now write them to the History folder, or the Backup folder set in Preferences > Data Management > Backup), newest first, with the folder and the autosave settings.",
            "inputSchema": {"type": "object", "properties": {}, "required": []}
        }),
        json!({
            "name": "backup_now",
            "description": "Write a backup copy of the whole workspace now (even when nothing is modified) and prune the old copies to the number kept. Returns the new file.",
            "inputSchema": {"type": "object", "properties": {}, "required": []}
        }),
        json!({
            "name": "restore_backup",
            "description": "Load a backup copy (a path from list_backups) as the workspace, through the same path as opening a project group. The project group keeps its own file name, so Save writes back to it; every document is marked modified. Fails when documents have unsaved changes unless confirm is true. Not undoable: it replaces the whole workspace.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "Full path of the backup copy (from list_backups)"},
                    "confirm": {"type": "boolean", "description": "Replace the workspace even if documents have unsaved changes (default false)"}
                },
                "required": ["path"]
            }
        }),
    ]
}

impl WorkbenchApp {
    /// Handles a tool of this area; `None` when the name isn't one of ours.
    pub(super) fn call_backup(&mut self, tool: &str, a: &Value) -> Option<Result<Value, String>> {
        let r = match tool {
            "list_backups" => Ok(self.list_backups_tool()),
            "backup_now" => self.backup_now_tool(),
            "restore_backup" => self.restore_backup_tool(a),
            _ => return None,
        };
        Some(r)
    }

    fn list_backups_tool(&self) -> Value {
        let dir = self.backup_folder();
        let stem = self.backup_stem();
        let mut backups: Vec<Value> = backup::list_backups(&dir, &stem)
            .into_iter()
            .rev()
            .map(|p| {
                let meta = std::fs::metadata(&p).ok();
                let modified = meta.as_ref().and_then(|m| m.modified().ok()).map(|t| {
                    let secs = t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    chrono::DateTime::<chrono::Local>::from(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                        .format("%Y-%m-%d %H:%M:%S")
                        .to_string()
                });
                json!({
                    "path": p.display().to_string(),
                    "name": p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    "bytes": meta.map(|m| m.len()).unwrap_or(0),
                    "modified": modified,
                })
            })
            .collect();
        backups.truncate(200);
        json!({
            "folder": dir.display().to_string(),
            "project_group": self.ws_path.as_ref().map(|p| p.display().to_string()),
            "autosave": self.prefs.autosave,
            "autosave_minutes": self.prefs.autosave_minutes,
            "copies_kept": self.prefs.backup_copies,
            "count": backups.len(),
            "backups": backups,
        })
    }

    fn backup_now_tool(&mut self) -> Result<Value, String> {
        let path = self.write_backup()?;
        Ok(json!({"path": path.display().to_string(), "folder": self.backup_folder().display().to_string()}))
    }

    fn restore_backup_tool(&mut self, a: &Value) -> Result<Value, String> {
        let path = a
            .get("path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or("path is required (see list_backups)")?;
        let confirm = a.get("confirm").and_then(Value::as_bool).unwrap_or(false);
        self.restore_backup(PathBuf::from(path.trim()), confirm)?;
        Ok(json!({
            "restored": path.trim(),
            "project_group": self.ws_path.as_ref().map(|p| p.display().to_string()),
            "documents": self.ws.projects.iter().map(|p| p.docs.len()).sum::<usize>(),
        }))
    }
}

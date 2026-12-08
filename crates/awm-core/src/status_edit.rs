use crate::frontmatter::{is_status_key, unquote_yaml_scalar};
use crate::metadata_edit::{edit_readme, MetadataEditError};
use crate::{TaskStatus, TaskSummary, Workspace};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize)]
pub struct StatusEditResult {
    pub task_id: String,
    pub before: TaskStatus,
    pub after: TaskStatus,
    pub updated_at: String,
    pub written_paths: Vec<PathBuf>,
}

/// Atomically updates the status and modification timestamp in the current README.
pub fn update_task_status(
    workspace: &Workspace,
    task: &TaskSummary,
    status: TaskStatus,
) -> Result<StatusEditResult, MetadataEditError> {
    if matches!(status, TaskStatus::Unknown(_)) {
        return Err(MetadataEditError::new(
            "invalid_status",
            None,
            "expected pending, in_progress, blocked, completed, or archived",
        ));
    }
    let (before, updated_at, readme_path) =
        edit_readme(workspace, task, "status", |header, text, time, path| {
            let before = header
                .fields
                .iter()
                .find(|field| is_status_key(&field.key))
                .map_or_else(
                    || TaskStatus::Unknown(String::new()),
                    |field| TaskStatus::parse(&unquote_yaml_scalar(field.raw)),
                );
            let new_readme = header
                .write_status(text, &status, time)
                .map_err(|error| MetadataEditError::invalid(path, error))?;
            Ok((before, new_readme))
        })?;

    Ok(StatusEditResult {
        task_id: task.id.clone(),
        before,
        after: status,
        updated_at,
        written_paths: vec![readme_path],
    })
}

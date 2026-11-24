use crate::files::existing_directory;
use crate::scratch::{reclaimable_bytes, GLOBAL_SCRATCH};
use crate::{TaskSource, TaskStatus, TaskSummary, Workspace};
use serde::Serialize;

#[derive(Debug, Default, Serialize)]
pub struct WorkspaceStats {
    pub total_tasks: usize,
    pub by_source: TaskSourceCounts,
    pub by_status: TaskStatusCounts,
    pub task_bytes: TaskBytes,
    pub global_scratch: GlobalScratch,
}

#[derive(Debug, Default, Serialize)]
pub struct TaskSourceCounts {
    pub trace: usize,
    pub workflow: usize,
    pub linked: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct TaskStatusCounts {
    pub pending: usize,
    pub in_progress: usize,
    pub blocked: usize,
    pub completed: usize,
    pub archived: usize,
    pub unknown: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct TaskBytes {
    pub final_bytes: u64,
    pub raw_bytes: u64,
    pub tmp_bytes: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct GlobalScratch {
    pub cache_bytes: u64,
    pub tmp_bytes: u64,
}

#[derive(Debug, Default)]
pub struct StatsResult {
    pub stats: WorkspaceStats,
    pub warnings: Vec<String>,
}

/// Summarizes the selected Tasks and measures global scratch for the Workspace.
pub fn workspace_stats<'a>(
    workspace: &Workspace,
    tasks: impl IntoIterator<Item = &'a TaskSummary>,
) -> StatsResult {
    let mut result = StatsResult::default();
    let stats = &mut result.stats;
    for task in tasks {
        stats.total_tasks += 1;
        match task.source {
            TaskSource::Trace => stats.by_source.trace += 1,
            TaskSource::Workflow => stats.by_source.workflow += 1,
            TaskSource::Linked => stats.by_source.linked += 1,
        }
        match task.status {
            TaskStatus::Pending => stats.by_status.pending += 1,
            TaskStatus::InProgress => stats.by_status.in_progress += 1,
            TaskStatus::Blocked => stats.by_status.blocked += 1,
            TaskStatus::Completed => stats.by_status.completed += 1,
            TaskStatus::Archived => stats.by_status.archived += 1,
            TaskStatus::Unknown(_) => stats.by_status.unknown += 1,
        }
        stats.task_bytes.final_bytes = stats
            .task_bytes
            .final_bytes
            .saturating_add(task.final_bytes);
        stats.task_bytes.raw_bytes = stats.task_bytes.raw_bytes.saturating_add(task.raw_bytes);
        stats.task_bytes.tmp_bytes = stats.task_bytes.tmp_bytes.saturating_add(task.tmp_bytes);
    }
    if let Some(root) = workspace
        .data_root
        .as_deref()
        .filter(|root| existing_directory(root, &mut result.warnings))
    {
        let [cache_bytes, tmp_bytes] =
            GLOBAL_SCRATCH.map(|name| reclaimable_bytes(&root.join(name), &mut result.warnings));
        stats.global_scratch = GlobalScratch {
            cache_bytes,
            tmp_bytes,
        };
    }
    result
}

#[cfg(test)]
mod tests;

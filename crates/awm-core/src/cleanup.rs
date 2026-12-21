use crate::files::{existing_directory, visit_files};
use crate::scratch::{
    is_global_scratch_path, is_reclaimable_task_path, reclaimable_name, task_scratch_roots,
    GLOBAL_SCRATCH,
};
use crate::{scan_workspace, Month, TaskStatus, TaskSummary, Workspace};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Default)]
pub struct CleanupOptions {
    pub month: Option<Month>,
    pub min_bytes: u64,
    pub include_risky: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupSafety {
    Safe,
    ReviewRequired,
}

impl CleanupSafety {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::ReviewRequired => "review_required",
        }
    }

    pub fn for_task(status: &TaskStatus) -> Self {
        match status {
            TaskStatus::Completed | TaskStatus::Archived => Self::Safe,
            _ => Self::ReviewRequired,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CleanupCandidate {
    pub path: PathBuf,
    pub bytes: u64,
    pub safety_level: CleanupSafety,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct CleanupPlan {
    pub candidates: Vec<CleanupCandidate>,
    pub total_reclaimable_bytes: u64,
    #[serde(skip)]
    pub warnings: Vec<String>,
}

pub fn cleanup_plan(workspace: &Workspace, options: &CleanupOptions) -> CleanupPlan {
    let mut plan = CleanupPlan::default();
    let scan = scan_workspace(workspace);
    plan.warnings.extend(scan.warnings);
    plan.add_global(workspace, options.min_bytes);
    plan.add_tasks(&scan.tasks, options);
    plan.sort_candidates();
    plan
}

/// Calculate cleanup candidates for already-scanned Tasks plus global Workspace
/// scratch (`cache/` and `tmp/`) without rescanning all Tasks in the Workspace.
pub fn workspace_cleanup_plan<'a>(
    workspace: &Workspace,
    tasks: impl IntoIterator<Item = &'a TaskSummary>,
    options: &CleanupOptions,
) -> CleanupPlan {
    let mut plan = CleanupPlan::default();
    plan.add_global(workspace, options.min_bytes);
    plan.add_tasks(tasks, options);
    plan.sort_candidates();
    plan
}

/// Calculate cleanup candidates for already-scanned Tasks without revisiting the Workspace roots.
pub fn task_cleanup_plan<'a>(
    tasks: impl IntoIterator<Item = &'a TaskSummary>,
    options: &CleanupOptions,
) -> CleanupPlan {
    let mut plan = CleanupPlan::default();
    plan.add_tasks(tasks, options);
    plan.sort_candidates();
    plan
}

impl CleanupPlan {
    fn add_global(&mut self, workspace: &Workspace, min_bytes: u64) {
        if let Some(root) = workspace
            .repo_root()
            .filter(|path| existing_directory(path, &mut self.warnings))
        {
            for name in GLOBAL_SCRATCH {
                self.add_directory(&root.join(name), None, min_bytes);
            }
        }
    }

    fn add_tasks<'a>(
        &mut self,
        tasks: impl IntoIterator<Item = &'a TaskSummary>,
        options: &CleanupOptions,
    ) {
        for task in tasks {
            let safety = CleanupSafety::for_task(&task.status);
            if (!options.include_risky && safety == CleanupSafety::ReviewRequired)
                || options
                    .month
                    .is_some_and(|month| !month.matches(&task.date))
            {
                continue;
            }
            if existing_directory(&task.trace_dir, &mut self.warnings) {
                let roots =
                    task_scratch_roots(&task.trace_dir, &mut self.warnings, reclaimable_name);
                for root in roots {
                    self.add_directory(&root, Some(task), options.min_bytes);
                }
            }
        }
    }

    fn sort_candidates(&mut self) {
        self.candidates.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    }

    fn add_directory(&mut self, root: &Path, task: Option<&TaskSummary>, min_bytes: u64) {
        let safety_level = task.map_or(CleanupSafety::Safe, |task| {
            CleanupSafety::for_task(&task.status)
        });
        let reason = task
            .filter(|_| safety_level == CleanupSafety::ReviewRequired)
            .map(|task| {
                format!(
                    "Task status is {}; its scratch files may still be needed",
                    task.status
                )
            });
        visit_files(
            root,
            &mut self.warnings,
            reclaimable_name,
            |path, metadata| {
                let safety_level = match task {
                    Some(task) => task.cleanup_safety(&path),
                    None => Some(CleanupSafety::Safe),
                };
                let Some(safety_level) = safety_level else {
                    return;
                };
                let bytes = metadata.len();
                if bytes < min_bytes {
                    return;
                }
                self.total_reclaimable_bytes = self.total_reclaimable_bytes.saturating_add(bytes);
                self.candidates.push(CleanupCandidate {
                    path,
                    bytes,
                    safety_level,
                    task_id: task.map(|task| task.id.clone()),
                    reason: reason.clone(),
                });
            },
        );
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupItemStatus {
    Removed,
    Skipped,
    Failed,
}

#[derive(Debug, Serialize)]
pub struct CleanupItemResult {
    pub path: PathBuf,
    pub bytes: u64,
    pub safety_level: CleanupSafety,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub status: CleanupItemStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct CleanupExecutionResult {
    pub items: Vec<CleanupItemResult>,
    pub removed_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub reclaimed_bytes: u64,
    #[serde(skip)]
    pub warnings: Vec<String>,
}

/// Move each validated Cleanup Candidate to the system recycle bin / trash.
///
/// Re-validates every candidate against the current Workspace whitelist,
/// symlink/reparse-point checks, and Task Status before moving it.
/// Never performs permanent deletion or falls back to `fs::remove_file`.
pub fn execute_cleanup(
    workspace: &Workspace,
    candidates: &[CleanupCandidate],
) -> CleanupExecutionResult {
    execute_cleanup_with(workspace, candidates, move_to_system_trash)
}

/// Execute cleanup using a caller-supplied recoverable trash handler.
///
/// Re-applies all Workspace whitelist, symlink/reparse-point, and Task Status
/// checks before invoking `move_to_trash`. Intended for tests (and callers
/// that supply a controlled sink) so automated tests do not pollute the host
/// system's real recycle bin.
pub fn execute_cleanup_with<F>(
    workspace: &Workspace,
    candidates: &[CleanupCandidate],
    mut move_to_trash: F,
) -> CleanupExecutionResult
where
    F: FnMut(&Path) -> Result<(), String>,
{
    let mut result = CleanupExecutionResult::default();
    if candidates.is_empty() {
        return result;
    }

    let repo_root = workspace.repo_root();
    let needs_tasks = candidates
        .iter()
        .any(|candidate| candidate.task_id.is_some());
    let tasks_by_id: HashMap<String, TaskSummary> = if needs_tasks {
        let scan = scan_workspace(workspace);
        result.warnings.extend(scan.warnings);
        scan.tasks
            .into_iter()
            .map(|task| (task.id.clone(), task))
            .collect()
    } else {
        HashMap::new()
    };

    for candidate in candidates {
        let Some(root) = repo_root else {
            result.push(item_result(
                candidate,
                candidate.bytes,
                candidate.safety_level,
                CleanupItemStatus::Failed,
                Some("Workspace repository root is unavailable".into()),
            ));
            continue;
        };

        let verified_safety = match candidate.task_id.as_deref() {
            None => {
                if !is_global_scratch_path(root, &candidate.path) {
                    result.push(item_result(
                        candidate,
                        candidate.bytes,
                        candidate.safety_level,
                        CleanupItemStatus::Failed,
                        Some(
                            "Path is outside the global cleanup whitelist or has a protected name"
                                .into(),
                        ),
                    ));
                    continue;
                }
                CleanupSafety::Safe
            }
            Some(task_id) => {
                let Some(task) = tasks_by_id.get(task_id) else {
                    result.push(item_result(
                        candidate,
                        candidate.bytes,
                        candidate.safety_level,
                        CleanupItemStatus::Failed,
                        Some("Task no longer exists in Workspace; cannot verify safety".into()),
                    ));
                    continue;
                };
                let Some(safety) = task.cleanup_safety(&candidate.path) else {
                    result.push(item_result(
                        candidate,
                        candidate.bytes,
                        candidate.safety_level,
                        CleanupItemStatus::Failed,
                        Some(
                            "Path is outside the Task cleanup whitelist or has a protected name"
                                .into(),
                        ),
                    ));
                    continue;
                };
                if safety == CleanupSafety::ReviewRequired
                    && candidate.safety_level == CleanupSafety::Safe
                {
                    result.push(item_result(
                        candidate,
                        candidate.bytes,
                        safety,
                        CleanupItemStatus::Failed,
                        Some("Task status changed to review_required after planning".into()),
                    ));
                    continue;
                }
                safety
            }
        };

        match validate_candidate_path(root, &candidate.path) {
            PathCheck::Ready(bytes) => match move_to_trash(&candidate.path) {
                Ok(()) => result.push(item_result(
                    candidate,
                    bytes,
                    verified_safety,
                    CleanupItemStatus::Removed,
                    None,
                )),
                Err(error) => result.push(item_result(
                    candidate,
                    bytes,
                    verified_safety,
                    CleanupItemStatus::Failed,
                    Some(error),
                )),
            },
            PathCheck::Skipped(reason) => result.push(item_result(
                candidate,
                candidate.bytes,
                verified_safety,
                CleanupItemStatus::Skipped,
                Some(reason),
            )),
            PathCheck::Failed(error) => result.push(item_result(
                candidate,
                candidate.bytes,
                verified_safety,
                CleanupItemStatus::Failed,
                Some(error),
            )),
        }
    }

    result
}

impl CleanupExecutionResult {
    fn push(&mut self, item: CleanupItemResult) {
        match item.status {
            CleanupItemStatus::Removed => {
                self.removed_count += 1;
                self.reclaimed_bytes = self.reclaimed_bytes.saturating_add(item.bytes);
            }
            CleanupItemStatus::Skipped => self.skipped_count += 1,
            CleanupItemStatus::Failed => self.failed_count += 1,
        }
        self.items.push(item);
    }
}

fn item_result(
    candidate: &CleanupCandidate,
    bytes: u64,
    safety_level: CleanupSafety,
    status: CleanupItemStatus,
    error: Option<String>,
) -> CleanupItemResult {
    CleanupItemResult {
        path: candidate.path.clone(),
        bytes,
        safety_level,
        task_id: candidate.task_id.clone(),
        reason: candidate.reason.clone(),
        status,
        error,
    }
}

enum PathCheck {
    Ready(u64),
    Skipped(String),
    Failed(String),
}

fn validate_candidate_path(repo_root: &Path, path: &Path) -> PathCheck {
    let Ok(relative) = path.strip_prefix(repo_root) else {
        return PathCheck::Failed("Path is outside the current Workspace".into());
    };
    if relative.as_os_str().is_empty() {
        return PathCheck::Failed("Candidate path cannot be the Workspace root".into());
    }

    let root_meta = match fs::symlink_metadata(repo_root) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return PathCheck::Skipped("Workspace root no longer exists".into());
        }
        Err(error) => {
            return PathCheck::Failed(format!("Cannot inspect workspace root: {error}"));
        }
    };
    if is_symlink_or_reparse(&root_meta) {
        return PathCheck::Failed(
            "Refusing to traverse symlink or junction at workspace root".into(),
        );
    }
    if !root_meta.is_dir() {
        return PathCheck::Failed("Workspace root is not a directory".into());
    }

    let mut current = repo_root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return PathCheck::Failed(
                "Candidate path contains disallowed traversal components".into(),
            );
        };
        current.push(name);
        let is_last = components.peek().is_none();
        let meta = match fs::symlink_metadata(&current) {
            Ok(meta) => meta,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return PathCheck::Skipped("File no longer exists".into());
            }
            Err(error) => {
                return PathCheck::Failed(format!("Cannot inspect {}: {error}", current.display()));
            }
        };
        if is_symlink_or_reparse(&meta) {
            return PathCheck::Failed(format!(
                "Refusing to clean symlink or junction: {}",
                current.display()
            ));
        }
        if is_last {
            if !meta.is_file() {
                return PathCheck::Failed(format!(
                    "Candidate is not a regular file: {}",
                    path.display()
                ));
            }
            return PathCheck::Ready(meta.len());
        }
        if !meta.is_dir() {
            return PathCheck::Failed(format!(
                "Parent path is not a directory: {}",
                current.display()
            ));
        }
    }

    PathCheck::Failed("Candidate path is empty".into())
}

fn is_symlink_or_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

fn move_to_system_trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|error| format!("Failed to move to system trash: {error}"))
}

impl TaskSummary {
    /// Classify a file from a Task inventory by its full path and the Task's status.
    /// Returns `None` for paths outside the cleanup whitelist or with a protected name.
    pub fn cleanup_safety(&self, path: &Path) -> Option<CleanupSafety> {
        is_reclaimable_task_path(self, path).then(|| CleanupSafety::for_task(&self.status))
    }
}

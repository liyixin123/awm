use crate::files::{existing_directory, visit_files};
use crate::scratch::{
    is_global_scratch_path, is_reclaimable_task_path, reclaimable_bytes, reclaimable_name,
    task_scratch_roots, GLOBAL_SCRATCH,
};
use crate::{scan_workspace, Month, TaskStatus, TaskSummary, Workspace};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

const TRASH_BATCH_SIZE: usize = 64;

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

/// Lightweight per-Task safe reclaimable byte totals without allocating
/// individual `CleanupCandidate` entries.
#[derive(Debug, Default)]
pub struct TaskReclaimableSummary {
    pub bytes_by_task: HashMap<String, u64>,
    pub warnings: Vec<String>,
}

/// Progress snapshot emitted during cleanup execution.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CleanupProgress {
    pub completed: usize,
    pub total: usize,
    pub reclaimed_bytes: u64,
}

/// Compute safe reclaimable byte totals per Task directly under whitelisted
/// scratch roots without constructing a `Vec<CleanupCandidate>`.
pub fn task_reclaimable_bytes<'a>(
    tasks: impl IntoIterator<Item = &'a TaskSummary>,
) -> TaskReclaimableSummary {
    let mut summary = TaskReclaimableSummary::default();
    for task in tasks {
        if CleanupSafety::for_task(&task.status) != CleanupSafety::Safe {
            continue;
        }
        if !existing_directory(&task.trace_dir, &mut summary.warnings) {
            continue;
        }
        let mut bytes = 0u64;
        let roots = task_scratch_roots(&task.trace_dir, &mut summary.warnings, reclaimable_name);
        for root in roots {
            bytes = bytes.saturating_add(reclaimable_bytes(&root, &mut summary.warnings));
        }
        if bytes > 0 {
            summary.bytes_by_task.insert(task.id.clone(), bytes);
        }
    }
    summary
}

/// Move each validated Cleanup Candidate to the system recycle bin / trash.
///
/// Re-validates every candidate against the current Workspace whitelist,
/// symlink/reparse-point checks, and Task Status before moving it. Coalesces
/// wholly selected clean subdirectories strictly beneath whitelisted scratch
/// roots and executes in bounded batches via `trash::delete_all`, falling back
/// to per-item moves on failure.
/// Never performs permanent deletion or falls back to `fs::remove_file`.
pub fn execute_cleanup(
    workspace: &Workspace,
    candidates: &[CleanupCandidate],
) -> CleanupExecutionResult {
    execute_cleanup_with_progress(workspace, candidates, |_| {})
}

/// Move validated Cleanup Candidates to the system recycle bin / trash while
/// emitting live progress snapshots via `on_progress`.
pub fn execute_cleanup_with_progress<P>(
    workspace: &Workspace,
    candidates: &[CleanupCandidate],
    on_progress: P,
) -> CleanupExecutionResult
where
    P: FnMut(CleanupProgress),
{
    execute_cleanup_batch_with(
        workspace,
        candidates,
        move_batch_to_system_trash,
        move_to_system_trash,
        on_progress,
    )
}

/// Execute cleanup using a caller-supplied single-path recoverable trash sink.
///
/// Re-applies all Workspace whitelist, symlink/reparse-point, and Task Status
/// checks before invoking `move_to_trash` per validated file (without directory
/// coalescing). Preserves exact per-file semantics for existing callers and
/// tests.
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

    let (repo_root, tasks_by_id) = load_validation_context(workspace, candidates, &mut result);
    for candidate in candidates {
        match validate_candidate(candidate, repo_root, &tasks_by_id) {
            CandidateValidation::Ready {
                bytes,
                safety,
                scratch_root: _,
            } => match move_to_trash(&candidate.path) {
                Ok(()) => result.push(item_result(
                    candidate,
                    bytes,
                    safety,
                    CleanupItemStatus::Removed,
                    None,
                )),
                Err(error) => result.push(item_result(
                    candidate,
                    bytes,
                    safety,
                    CleanupItemStatus::Failed,
                    Some(error),
                )),
            },
            CandidateValidation::Skipped { safety, reason } => result.push(item_result(
                candidate,
                candidate.bytes,
                safety,
                CleanupItemStatus::Skipped,
                Some(reason),
            )),
            CandidateValidation::Failed { safety, error } => result.push(item_result(
                candidate,
                candidate.bytes,
                safety,
                CleanupItemStatus::Failed,
                Some(error),
            )),
        }
    }

    result
}

/// Execute cleanup with directory coalescing, bounded batch recycle-bin moves,
/// per-item fallback, and live progress reporting using caller-supplied sinks.
///
/// Only subdirectories **strictly inside** whitelisted scratch roots (`cache/`,
/// `tmp/`, `<trace>/tmp/`, `<trace>/runs/<run>/scratch/`) are eligible for
/// coalescing; scratch roots themselves, `runs/<run>/`, Trace directories, and
/// the Workspace root are never moved.
pub fn execute_cleanup_batch_with<FB, FS, P>(
    workspace: &Workspace,
    candidates: &[CleanupCandidate],
    mut move_batch: FB,
    mut move_single: FS,
    mut on_progress: P,
) -> CleanupExecutionResult
where
    FB: FnMut(&[&Path]) -> Result<(), String>,
    FS: FnMut(&Path) -> Result<(), String>,
    P: FnMut(CleanupProgress),
{
    let mut result = CleanupExecutionResult::default();
    let total = candidates.len();
    if total == 0 {
        return result;
    }

    let (repo_root, tasks_by_id) = load_validation_context(workspace, candidates, &mut result);
    let mut slots: Vec<Option<CleanupItemResult>> =
        std::iter::repeat_with(|| None).take(total).collect();
    let mut validated: Vec<ValidatedCandidate> = Vec::new();
    let mut completed = 0usize;
    let mut reclaimed_bytes = 0u64;

    for (candidate_index, candidate) in candidates.iter().enumerate() {
        match validate_candidate(candidate, repo_root, &tasks_by_id) {
            CandidateValidation::Ready {
                bytes,
                safety,
                scratch_root,
            } => {
                let path_key = normalize_path_key(&candidate.path);
                let scratch_key = normalize_path_key(&scratch_root);
                validated.push(ValidatedCandidate {
                    candidate_index,
                    path: candidate.path.clone(),
                    path_key,
                    bytes,
                    safety,
                    scratch_root,
                    scratch_key,
                });
            }
            CandidateValidation::Skipped { safety, reason } => {
                slots[candidate_index] = Some(item_result(
                    candidate,
                    candidate.bytes,
                    safety,
                    CleanupItemStatus::Skipped,
                    Some(reason),
                ));
                completed += 1;
            }
            CandidateValidation::Failed { safety, error } => {
                slots[candidate_index] = Some(item_result(
                    candidate,
                    candidate.bytes,
                    safety,
                    CleanupItemStatus::Failed,
                    Some(error),
                ));
                completed += 1;
            }
        }
    }

    if completed > 0 {
        on_progress(CleanupProgress {
            completed,
            total,
            reclaimed_bytes,
        });
    }

    if let Some(root) = repo_root {
        let targets = build_execution_targets(root, &validated);
        for chunk in targets.chunks(TRASH_BATCH_SIZE) {
            let paths: Vec<&Path> = chunk.iter().map(ExecutionTarget::path).collect();
            if paths.len() == 1 {
                execute_single_target(
                    &chunk[0],
                    candidates,
                    &validated,
                    &mut move_single,
                    &mut slots,
                    &mut completed,
                    &mut reclaimed_bytes,
                );
                on_progress(CleanupProgress {
                    completed,
                    total,
                    reclaimed_bytes,
                });
                continue;
            }

            if move_batch(&paths).is_ok() {
                for target in chunk {
                    for &v_idx in target.member_indices() {
                        let entry = &validated[v_idx];
                        slots[entry.candidate_index] = Some(item_result(
                            &candidates[entry.candidate_index],
                            entry.bytes,
                            entry.safety,
                            CleanupItemStatus::Removed,
                            None,
                        ));
                        completed += 1;
                        reclaimed_bytes = reclaimed_bytes.saturating_add(entry.bytes);
                    }
                }
                on_progress(CleanupProgress {
                    completed,
                    total,
                    reclaimed_bytes,
                });
            } else {
                for target in chunk {
                    execute_single_target(
                        target,
                        candidates,
                        &validated,
                        &mut move_single,
                        &mut slots,
                        &mut completed,
                        &mut reclaimed_bytes,
                    );
                    on_progress(CleanupProgress {
                        completed,
                        total,
                        reclaimed_bytes,
                    });
                }
            }
        }
    }

    for slot in slots.into_iter().flatten() {
        result.push(slot);
    }

    result
}

fn load_validation_context<'a>(
    workspace: &'a Workspace,
    candidates: &[CleanupCandidate],
    result: &mut CleanupExecutionResult,
) -> (Option<&'a Path>, HashMap<String, TaskSummary>) {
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
    (repo_root, tasks_by_id)
}

enum CandidateValidation {
    Ready {
        bytes: u64,
        safety: CleanupSafety,
        scratch_root: PathBuf,
    },
    Skipped {
        safety: CleanupSafety,
        reason: String,
    },
    Failed {
        safety: CleanupSafety,
        error: String,
    },
}

fn validate_candidate(
    candidate: &CleanupCandidate,
    repo_root: Option<&Path>,
    tasks_by_id: &HashMap<String, TaskSummary>,
) -> CandidateValidation {
    let Some(root) = repo_root else {
        return CandidateValidation::Failed {
            safety: candidate.safety_level,
            error: "Workspace repository root is unavailable".into(),
        };
    };

    let (verified_safety, scratch_root) = match candidate.task_id.as_deref() {
        None => {
            if !is_global_scratch_path(root, &candidate.path) {
                return CandidateValidation::Failed {
                    safety: candidate.safety_level,
                    error: "Path is outside the global cleanup whitelist or has a protected name"
                        .into(),
                };
            }
            let Some(scratch_root) = global_scratch_root(root, &candidate.path) else {
                return CandidateValidation::Failed {
                    safety: candidate.safety_level,
                    error: "Path is outside the global cleanup whitelist or has a protected name"
                        .into(),
                };
            };
            (CleanupSafety::Safe, scratch_root)
        }
        Some(task_id) => {
            let Some(task) = tasks_by_id.get(task_id) else {
                return CandidateValidation::Failed {
                    safety: candidate.safety_level,
                    error: "Task no longer exists in Workspace; cannot verify safety".into(),
                };
            };
            let Some(safety) = task.cleanup_safety(&candidate.path) else {
                return CandidateValidation::Failed {
                    safety: candidate.safety_level,
                    error: "Path is outside the Task cleanup whitelist or has a protected name"
                        .into(),
                };
            };
            if safety == CleanupSafety::ReviewRequired
                && candidate.safety_level == CleanupSafety::Safe
            {
                return CandidateValidation::Failed {
                    safety,
                    error: "Task status changed to review_required after planning".into(),
                };
            }
            let Some(scratch_root) = task_scratch_root_for_path(task, &candidate.path) else {
                return CandidateValidation::Failed {
                    safety,
                    error: "Path is outside the Task cleanup whitelist or has a protected name"
                        .into(),
                };
            };
            (safety, scratch_root)
        }
    };

    match validate_candidate_path(root, &candidate.path) {
        PathCheck::Ready(bytes) => CandidateValidation::Ready {
            bytes,
            safety: verified_safety,
            scratch_root,
        },
        PathCheck::Skipped(reason) => CandidateValidation::Skipped {
            safety: verified_safety,
            reason,
        },
        PathCheck::Failed(error) => CandidateValidation::Failed {
            safety: verified_safety,
            error,
        },
    }
}

fn global_scratch_root(repo_root: &Path, path: &Path) -> Option<PathBuf> {
    GLOBAL_SCRATCH.into_iter().find_map(|name| {
        let root = repo_root.join(name);
        path.starts_with(&root).then_some(root)
    })
}

fn task_scratch_root_for_path(task: &TaskSummary, path: &Path) -> Option<PathBuf> {
    let trace_tmp = task.trace_dir.join("tmp");
    if path.starts_with(&trace_tmp) {
        return Some(trace_tmp);
    }
    let runs_dir = task.trace_dir.join("runs");
    let relative = path.strip_prefix(&runs_dir).ok()?;
    let mut parts = relative.components();
    let Some(Component::Normal(run)) = parts.next() else {
        return None;
    };
    if parts.next() != Some(Component::Normal(OsStr::new("scratch"))) {
        return None;
    }
    Some(runs_dir.join(run).join("scratch"))
}

struct ValidatedCandidate {
    candidate_index: usize,
    path: PathBuf,
    path_key: PathKey,
    bytes: u64,
    safety: CleanupSafety,
    scratch_root: PathBuf,
    scratch_key: PathKey,
}

enum ExecutionTarget {
    Dir {
        path: PathBuf,
        member_indices: Vec<usize>,
    },
    File {
        path: PathBuf,
        member_index: [usize; 1],
    },
}

impl ExecutionTarget {
    fn path(&self) -> &Path {
        match self {
            Self::Dir { path, .. } | Self::File { path, .. } => path,
        }
    }

    fn member_indices(&self) -> &[usize] {
        match self {
            Self::Dir { member_indices, .. } => member_indices,
            Self::File { member_index, .. } => member_index,
        }
    }
}

fn execute_single_target<FS>(
    target: &ExecutionTarget,
    candidates: &[CleanupCandidate],
    validated: &[ValidatedCandidate],
    move_single: &mut FS,
    slots: &mut [Option<CleanupItemResult>],
    completed: &mut usize,
    reclaimed_bytes: &mut u64,
) where
    FS: FnMut(&Path) -> Result<(), String>,
{
    match target {
        ExecutionTarget::File { path, member_index } => {
            let entry = &validated[member_index[0]];
            match move_single(path) {
                Ok(()) => {
                    slots[entry.candidate_index] = Some(item_result(
                        &candidates[entry.candidate_index],
                        entry.bytes,
                        entry.safety,
                        CleanupItemStatus::Removed,
                        None,
                    ));
                    *reclaimed_bytes = reclaimed_bytes.saturating_add(entry.bytes);
                }
                Err(error) => {
                    slots[entry.candidate_index] = Some(item_result(
                        &candidates[entry.candidate_index],
                        entry.bytes,
                        entry.safety,
                        CleanupItemStatus::Failed,
                        Some(error),
                    ));
                }
            }
            *completed += 1;
        }
        ExecutionTarget::Dir {
            path,
            member_indices,
        } => {
            if move_single(path).is_ok() {
                for &v_idx in member_indices {
                    let entry = &validated[v_idx];
                    slots[entry.candidate_index] = Some(item_result(
                        &candidates[entry.candidate_index],
                        entry.bytes,
                        entry.safety,
                        CleanupItemStatus::Removed,
                        None,
                    ));
                    *reclaimed_bytes = reclaimed_bytes.saturating_add(entry.bytes);
                    *completed += 1;
                }
            } else {
                // Directory move failed: unpack back into validated leaf files and
                // try each individually so unlocked siblings succeed and exact
                // per-file errors are captured.
                for &v_idx in member_indices {
                    let entry = &validated[v_idx];
                    match move_single(&entry.path) {
                        Ok(()) => {
                            slots[entry.candidate_index] = Some(item_result(
                                &candidates[entry.candidate_index],
                                entry.bytes,
                                entry.safety,
                                CleanupItemStatus::Removed,
                                None,
                            ));
                            *reclaimed_bytes = reclaimed_bytes.saturating_add(entry.bytes);
                        }
                        Err(error) => {
                            slots[entry.candidate_index] = Some(item_result(
                                &candidates[entry.candidate_index],
                                entry.bytes,
                                entry.safety,
                                CleanupItemStatus::Failed,
                                Some(error),
                            ));
                        }
                    }
                    *completed += 1;
                }
            }
        }
    }
}

fn build_execution_targets(
    repo_root: &Path,
    validated: &[ValidatedCandidate],
) -> Vec<ExecutionTarget> {
    if validated.is_empty() {
        return Vec::new();
    }

    let validated_keys: HashSet<&PathKey> = validated.iter().map(|v| &v.path_key).collect();

    // Collect every subdirectory strictly inside a whitelisted scratch root
    // that owns at least one validated file.
    let mut dir_members: HashMap<PathKey, (PathBuf, PathBuf, Vec<usize>)> = HashMap::new();
    for (v_idx, entry) in validated.iter().enumerate() {
        let mut cursor = entry.path.parent();
        while let Some(dir) = cursor {
            let dir_key = normalize_path_key(dir);
            if dir_key == entry.scratch_key || !dir.starts_with(&entry.scratch_root) {
                break;
            }
            dir_members
                .entry(dir_key)
                .or_insert_with(|| (dir.to_path_buf(), entry.scratch_root.clone(), Vec::new()))
                .2
                .push(v_idx);
            cursor = dir.parent();
        }
    }

    // Sort candidate directories top-down (shallowest depth first) so we
    // always attempt to coalesce the highest eligible ancestor directory.
    let mut candidate_dirs: Vec<(usize, PathKey, PathBuf, PathBuf, Vec<usize>)> = dir_members
        .into_iter()
        .map(|(key, (dir, scratch_root, members))| {
            let depth = dir.components().count();
            (depth, key, dir, scratch_root, members)
        })
        .collect();
    candidate_dirs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));

    let mut covered_validated = vec![false; validated.len()];
    let mut coalesced_dir_keys: HashSet<PathKey> = HashSet::new();
    let mut targets: Vec<ExecutionTarget> = Vec::new();

    for (_, dir_key, dir, scratch_root, members) in candidate_dirs {
        // Skip if an ancestor directory was already coalesced.
        if has_coalesced_ancestor(&dir, &scratch_root, &coalesced_dir_keys) {
            continue;
        }
        if members.is_empty() {
            continue;
        }
        if is_dir_coalesceable(repo_root, &dir, &scratch_root, &validated_keys) {
            for &v_idx in &members {
                covered_validated[v_idx] = true;
            }
            coalesced_dir_keys.insert(dir_key);
            targets.push(ExecutionTarget::Dir {
                path: dir,
                member_indices: members,
            });
        }
    }

    for (v_idx, entry) in validated.iter().enumerate() {
        if !covered_validated[v_idx] {
            targets.push(ExecutionTarget::File {
                path: entry.path.clone(),
                member_index: [v_idx],
            });
        }
    }

    targets.sort_by(|a, b| a.path().cmp(b.path()));
    targets
}

fn has_coalesced_ancestor(dir: &Path, scratch_root: &Path, coalesced: &HashSet<PathKey>) -> bool {
    let mut cursor = dir.parent();
    while let Some(ancestor) = cursor {
        if ancestor == scratch_root || !ancestor.starts_with(scratch_root) {
            break;
        }
        if coalesced.contains(&normalize_path_key(ancestor)) {
            return true;
        }
        cursor = ancestor.parent();
    }
    false
}

fn is_dir_coalesceable(
    repo_root: &Path,
    dir: &Path,
    scratch_root: &Path,
    validated_keys: &HashSet<&PathKey>,
) -> bool {
    // Must be strictly inside the scratch root (never the scratch root itself).
    let Ok(rel_from_scratch) = dir.strip_prefix(scratch_root) else {
        return false;
    };
    if rel_from_scratch.as_os_str().is_empty() {
        return false;
    }
    if !rel_from_scratch
        .components()
        .all(|component| match component {
            Component::Normal(name) => reclaimable_name(name),
            _ => false,
        })
    {
        return false;
    }

    // Re-validate repo root and every ancestor up to `dir` for symlink / reparse point.
    if !validate_directory_chain(repo_root, dir) {
        return false;
    }

    // Walk the real-time directory subtree on disk:
    // - reject any protected name (including empty protected directories)
    // - reject any symlink or Windows reparse point / junction
    // - reject any regular file not in `validated_keys`
    // - reject any non-file/non-dir entry or IO error
    let mut pending = vec![dir.to_path_buf()];
    let mut found_file = false;
    while let Some(current) = pending.pop() {
        let entries = match fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(_) => return false,
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => return false,
            };
            if !reclaimable_name(&entry.file_name()) {
                return false;
            }
            let entry_path = entry.path();
            let meta = match fs::symlink_metadata(&entry_path) {
                Ok(meta) => meta,
                Err(_) => return false,
            };
            if is_symlink_or_reparse(&meta) {
                return false;
            }
            if meta.is_dir() {
                pending.push(entry_path);
            } else if meta.is_file() {
                if !validated_keys.contains(&normalize_path_key(&entry_path)) {
                    return false;
                }
                found_file = true;
            } else {
                return false;
            }
        }
    }

    found_file
}

fn validate_directory_chain(repo_root: &Path, dir: &Path) -> bool {
    let Ok(relative) = dir.strip_prefix(repo_root) else {
        return false;
    };
    if relative.as_os_str().is_empty() {
        return false;
    }
    let Ok(root_meta) = fs::symlink_metadata(repo_root) else {
        return false;
    };
    if is_symlink_or_reparse(&root_meta) || !root_meta.is_dir() {
        return false;
    }
    let mut current = repo_root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return false;
        };
        current.push(name);
        let Ok(meta) = fs::symlink_metadata(&current) else {
            return false;
        };
        if is_symlink_or_reparse(&meta) || !meta.is_dir() {
            return false;
        }
    }
    true
}

#[cfg(windows)]
type PathKey = String;

#[cfg(not(windows))]
type PathKey = PathBuf;

#[cfg(windows)]
fn normalize_path_key(path: &Path) -> PathKey {
    let text = path.to_string_lossy();
    let stripped = if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(plain) = text.strip_prefix(r"\\?\") {
        plain.to_owned()
    } else {
        text.into_owned()
    };
    stripped.replace('\\', "/").to_ascii_lowercase()
}

#[cfg(not(windows))]
fn normalize_path_key(path: &Path) -> PathKey {
    path.components().collect()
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

fn move_batch_to_system_trash(paths: &[&Path]) -> Result<(), String> {
    trash::delete_all(paths)
        .map_err(|error| format!("Failed to move batch to system trash: {error}"))
}

impl TaskSummary {
    /// Classify a file from a Task inventory by its full path and the Task's status.
    /// Returns `None` for paths outside the cleanup whitelist or with a protected name.
    pub fn cleanup_safety(&self, path: &Path) -> Option<CleanupSafety> {
        is_reclaimable_task_path(self, path).then(|| CleanupSafety::for_task(&self.status))
    }
}

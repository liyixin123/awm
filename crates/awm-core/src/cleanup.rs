use crate::files::{existing_directory, visible_directories, visit_files};
use crate::{scan_workspace, Month, TaskStatus, TaskSummary, Workspace};
use serde::Serialize;
use std::ffi::OsStr;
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
    let workspace = Workspace {
        // Workspace discovery resolves a configured root. A directly supplied
        // Data Root must itself be a directory before we join paths beneath it.
        data_root: workspace
            .data_root
            .clone()
            .filter(|path| existing_directory(path, &mut plan.warnings)),
        trace_root: workspace.trace_root.clone(),
        ..Workspace::default()
    };
    let scan = scan_workspace(&workspace);
    plan.warnings.extend(scan.warnings);

    if let Some(data_root) = &workspace.data_root {
        for name in ["cache", "tmp"] {
            plan.add_directory(&data_root.join(name), None, options.min_bytes);
        }
    }
    plan.add_tasks(&scan.tasks, options);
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
            if let Some(path) = &task.trace_dir {
                self.add_directory(&path.join("tmp"), Some(task), options.min_bytes);
            }
            if let Some(path) = &task.workflow_dir {
                for run in visible_directories(&path.join("runs"), &mut self.warnings) {
                    if run.file_name().is_some_and(allowed_name) {
                        self.add_directory(&run.join("scratch"), Some(task), options.min_bytes);
                    }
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
        visit_files(root, &mut self.warnings, allowed_name, |path, metadata| {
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
        });
    }
}

fn allowed_name(name: &OsStr) -> bool {
    ![
        "README.md",
        "raw",
        "final",
        "task.json",
        "context.md",
        "references.json",
        "input",
        "evidence",
        "output",
    ]
    .into_iter()
    .any(|protected| {
        name.as_encoded_bytes()
            .eq_ignore_ascii_case(protected.as_bytes())
    })
}

impl TaskSummary {
    /// Classify a file from a Task inventory by its full path and the Task's status.
    /// Returns `None` for paths outside the cleanup whitelist or with a protected name.
    pub fn cleanup_safety(&self, path: &Path) -> Option<CleanupSafety> {
        let trace_scratch = self.trace_dir.as_ref().is_some_and(|root| {
            path.strip_prefix(root.join("tmp"))
                .is_ok_and(allowed_scratch_path)
        });
        let workflow_scratch = self.workflow_dir.as_ref().is_some_and(|root| {
            let Ok(relative) = path.strip_prefix(root.join("runs")) else {
                return false;
            };
            let mut parts = relative.components();
            let Some(Component::Normal(run)) = parts.next() else {
                return false;
            };
            allowed_name(run)
                && !run.as_encoded_bytes().starts_with(b".")
                && parts.next() == Some(Component::Normal(OsStr::new("scratch")))
                && allowed_scratch_path(parts.as_path())
        });

        (trace_scratch || workflow_scratch).then(|| CleanupSafety::for_task(&self.status))
    }
}

fn allowed_scratch_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| match part {
            Component::Normal(name) => allowed_name(name),
            _ => false,
        })
}

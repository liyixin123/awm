use crate::files::{visible_directories, visit_files};
use crate::TaskSummary;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

pub(crate) const GLOBAL_SCRATCH: [&str; 2] = ["cache", "tmp"];
const TRACE_SCRATCH: &str = "tmp";
const WORKFLOW_RUNS: &str = "runs";
const RUN_SCRATCH: &str = "scratch";

pub(crate) fn trace_scratch_root(trace: &Path) -> PathBuf {
    trace.join(TRACE_SCRATCH)
}

pub(crate) fn workflow_scratch_roots(
    workflow: &Path,
    warnings: &mut Vec<String>,
    include_run: impl Fn(&OsStr) -> bool,
) -> impl Iterator<Item = PathBuf> {
    visible_directories(&workflow.join(WORKFLOW_RUNS), warnings)
        .into_iter()
        .filter(move |run| run.file_name().is_some_and(&include_run))
        .map(|run| run.join(RUN_SCRATCH))
}

pub(crate) fn reclaimable_bytes(root: &Path, warnings: &mut Vec<String>) -> u64 {
    let mut bytes = 0u64;
    visit_files(root, warnings, reclaimable_name, |_, metadata| {
        bytes = bytes.saturating_add(metadata.len());
    });
    bytes
}

pub(crate) fn reclaimable_name(name: &OsStr) -> bool {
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

pub(crate) fn is_reclaimable_task_path(task: &TaskSummary, path: &Path) -> bool {
    let trace_scratch = task.trace_dir.as_deref().is_some_and(|trace| {
        path.strip_prefix(trace_scratch_root(trace))
            .is_ok_and(reclaimable_relative_path)
    });
    trace_scratch
        || task.workflow_dir.as_deref().is_some_and(|workflow| {
            let Ok(relative) = path.strip_prefix(workflow.join(WORKFLOW_RUNS)) else {
                return false;
            };
            let mut parts = relative.components();
            let Some(Component::Normal(run)) = parts.next() else {
                return false;
            };
            reclaimable_name(run)
                && !run.as_encoded_bytes().starts_with(b".")
                && parts.next() == Some(Component::Normal(OsStr::new(RUN_SCRATCH)))
                && reclaimable_relative_path(parts.as_path())
        })
}

fn reclaimable_relative_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| match part {
            Component::Normal(name) => reclaimable_name(name),
            _ => false,
        })
}

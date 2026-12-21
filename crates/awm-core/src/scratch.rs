use crate::files::{visible_directories, visit_files};
use crate::TaskSummary;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

pub(crate) const GLOBAL_SCRATCH: [&str; 2] = ["cache", "tmp"];
const TRACE_SCRATCH: &str = "tmp";
const RUNS: &str = "runs";
const RUN_SCRATCH: &str = "scratch";

fn trace_scratch_root(trace: &Path) -> PathBuf {
    trace.join(TRACE_SCRATCH)
}

pub(crate) fn task_scratch_roots(
    trace: &Path,
    warnings: &mut Vec<String>,
    include_run: impl Fn(&OsStr) -> bool,
) -> impl Iterator<Item = PathBuf> {
    let runs = visible_directories(&trace.join(RUNS), warnings);
    std::iter::once(trace_scratch_root(trace)).chain(
        runs.into_iter()
            .filter(move |run| run.file_name().is_some_and(&include_run))
            .map(|run| run.join(RUN_SCRATCH)),
    )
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
    if let Ok(relative) = path.strip_prefix(trace_scratch_root(&task.trace_dir)) {
        return reclaimable_relative_path(relative);
    }
    let Ok(relative) = path.strip_prefix(task.trace_dir.join(RUNS)) else {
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
}

pub(crate) fn is_global_scratch_path(repo_root: &Path, path: &Path) -> bool {
    GLOBAL_SCRATCH.into_iter().any(|name| {
        path.strip_prefix(repo_root.join(name))
            .is_ok_and(reclaimable_relative_path)
    })
}

pub(crate) fn reclaimable_relative_path(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| match part {
            Component::Normal(name) => reclaimable_name(name),
            _ => false,
        })
}

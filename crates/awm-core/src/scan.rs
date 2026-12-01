use crate::trace::scan_traces;
use crate::{ScanResult, Workspace};

pub fn scan_workspace(workspace: &Workspace) -> ScanResult {
    let mut warnings = Vec::new();
    let Some(root) = workspace
        .trace_root
        .as_deref()
        .filter(|_| workspace.repo_root().is_some())
    else {
        return ScanResult {
            tasks: Vec::new(),
            warnings,
        };
    };
    let mut tasks = scan_traces(root, &mut warnings);
    tasks.sort_by(|left, right| {
        right
            .date
            .cmp(&left.date)
            .then_with(|| left.id.cmp(&right.id))
    });
    ScanResult { tasks, warnings }
}

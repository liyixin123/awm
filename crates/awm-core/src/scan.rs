use crate::linking::link_tasks;
use crate::trace::scan_traces;
use crate::workflow::scan_workflow_records;
use crate::{ScanResult, Workspace};

pub fn scan_workspace(workspace: &Workspace) -> ScanResult {
    let mut warnings = Vec::new();
    let traces = workspace
        .trace_root
        .as_deref()
        .map(|root| scan_traces(root, &mut warnings))
        .unwrap_or_default();
    let workflows = workspace
        .data_root
        .as_deref()
        .map(|root| scan_workflow_records(root, &mut warnings))
        .unwrap_or_default();
    let mut tasks = link_tasks(traces, workflows, workspace);
    tasks.sort_by(|left, right| {
        right
            .date
            .cmp(&left.date)
            .then_with(|| left.id.cmp(&right.id))
    });
    ScanResult { tasks, warnings }
}

use crate::linking::{link_tasks, merge};
use crate::trace::scan_traces;
use crate::workflow::{scan_record, scan_workflow_records, RECORD_FILE};
use crate::{ScanResult, Workspace};
use std::collections::HashSet;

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
    let traces = scan_traces(root, &mut warnings);
    let mut workflows = scan_workflow_records(root, &mut warnings);
    let mut tasks = Vec::new();
    let mut remaining_traces = Vec::new();
    for mut trace in traces {
        let path = trace
            .task
            .trace_dir
            .as_deref()
            .expect("a scanned trace has a directory");
        if path.join(RECORD_FILE).symlink_metadata().is_ok() {
            match scan_record(path, &trace.task.date) {
                Ok(workflow) => {
                    tasks.push(merge(trace, workflow));
                    continue;
                }
                Err(error) => trace.task.warnings.push(error),
            }
        }
        remaining_traces.push(trace);
    }
    let colocated_ids: HashSet<_> = tasks.iter().map(|task| task.id.as_str()).collect();
    workflows.retain(|record| !colocated_ids.contains(record.task.id.as_str()));
    tasks.extend(link_tasks(remaining_traces, workflows, workspace));
    tasks.sort_by(|left, right| {
        right
            .date
            .cmp(&left.date)
            .then_with(|| left.id.cmp(&right.id))
    });
    ScanResult { tasks, warnings }
}

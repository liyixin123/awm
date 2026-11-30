use crate::timestamp::Timestamp;
use crate::trace::ScannedTrace;
use crate::workflow::ScannedWorkflow;
use crate::{TaskSource, TaskSummary, Workspace};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

pub(crate) fn link_tasks(
    mut traces: Vec<ScannedTrace>,
    mut workflows: Vec<ScannedWorkflow>,
    workspace: &Workspace,
) -> Vec<TaskSummary> {
    let mut workflows_by_id: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, workflow) in workflows.iter().enumerate() {
        workflows_by_id
            .entry(&workflow.task.id)
            .or_default()
            .push(index);
    }
    let workflow_dirs = index_paths(workflows.iter().map(|workflow| &workflow.task.workflow_dir));
    let trace_dirs = index_paths(traces.iter().map(|trace| &trace.task.trace_dir));
    let mut traces_to_workflows = vec![BTreeSet::new(); traces.len()];
    let mut dangling = vec![false; traces.len()];
    let workflow_root = workspace.trace_root.as_deref();
    for (index, trace) in traces.iter_mut().enumerate() {
        let Some(reference) = &trace.task.workflow_reference else {
            continue;
        };
        let record_indices = &mut traces_to_workflows[index];
        record_indices.extend(resolve_paths(
            Path::new(reference),
            [
                trace.task.trace_dir.as_deref(),
                workspace.repo_root(),
                workflow_root,
            ],
            &workflow_dirs,
        ));
        if record_indices.is_empty() {
            if let Some(records) = workflows_by_id
                .get(reference.as_str())
                .or_else(|| workflows_by_id.get(trace.task.workflow_record_id.as_deref()?))
            {
                record_indices.extend(records.iter().copied());
            }
        }
        if record_indices.is_empty() {
            dangling[index] = true;
            trace
                .task
                .warnings
                .push(format!("Dangling Workflow Record link: {reference:?}"));
        }
    }
    for (index, workflow) in workflows.iter_mut().enumerate() {
        let trace_root = workspace.trace_root.as_deref();
        for path in &workflow.trace_paths {
            let trace_indices = resolve_paths(
                path,
                [
                    workflow.task.workflow_dir.as_deref(),
                    trace_root,
                    trace_root.and_then(Path::parent),
                ],
                &trace_dirs,
            );
            if trace_indices.is_empty() {
                workflow
                    .task
                    .warnings
                    .push(format!("Dangling Trace link: {path:?}"));
            }
            for trace_index in trace_indices {
                traces_to_workflows[trace_index].insert(index);
            }
        }
    }
    let mut workflows_to_traces = vec![Vec::new(); workflows.len()];
    for (trace, records) in traces_to_workflows.iter().enumerate() {
        for &record in records {
            workflows_to_traces[record].push(trace);
        }
    }
    for (index, workflow) in workflows.iter_mut().enumerate() {
        let linked = &workflows_to_traces[index];
        if linked.len() > 1
            || linked
                .iter()
                .any(|&trace| traces_to_workflows[trace].len() > 1 || dangling[trace])
        {
            let ids: Vec<_> = linked
                .iter()
                .map(|&trace| traces[trace].task.id.as_str())
                .collect();
            workflow.task.warnings.push(format!(
                "Trace link conflict for {}: {}",
                workflow.task.id,
                ids.join(", ")
            ));
        }
    }
    let mut workflows: Vec<_> = workflows.into_iter().map(Some).collect();
    let mut tasks = Vec::new();
    for (index, (mut trace, records)) in traces.into_iter().zip(traces_to_workflows).enumerate() {
        let conflict = records.len() > 1
            || records
                .iter()
                .any(|&record| workflows_to_traces[record].len() > 1);
        if conflict {
            let ids: BTreeSet<_> = records
                .iter()
                .filter_map(|&record| {
                    workflows[record]
                        .as_ref()
                        .map(|workflow| workflow.task.id.as_str())
                })
                .collect();
            trace.task.warnings.push(format!(
                "Workflow Record link conflict: {}",
                ids.into_iter().collect::<Vec<_>>().join(", ")
            ));
        } else if !dangling[index] {
            if let Some(workflow) = records.first().and_then(|&record| workflows[record].take()) {
                tasks.push(merge(trace, workflow));
                continue;
            }
        }
        tasks.push(trace.task);
    }
    tasks.extend(workflows.into_iter().flatten().map(|record| record.task));
    tasks
}

fn index_paths<'a>(paths: impl Iterator<Item = &'a Option<PathBuf>>) -> HashMap<PathBuf, usize> {
    paths
        .enumerate()
        .filter_map(|(index, path)| {
            let path = path.as_deref()?.canonicalize().ok()?;
            Some((path, index))
        })
        .collect()
}

fn resolve_paths<const N: usize>(
    reference: &Path,
    bases: [Option<&Path>; N],
    index: &HashMap<PathBuf, usize>,
) -> BTreeSet<usize> {
    if index.is_empty() {
        return BTreeSet::new();
    }
    if reference.is_absolute() {
        return reference
            .canonicalize()
            .ok()
            .and_then(|path| index.get(&path).copied())
            .into_iter()
            .collect();
    }
    bases
        .into_iter()
        .flatten()
        .filter_map(|base| {
            let path = base.join(reference).canonicalize().ok()?;
            index.get(&path).copied()
        })
        .collect()
}

pub(crate) fn merge(trace: ScannedTrace, mut workflow: ScannedWorkflow) -> TaskSummary {
    let mut task = trace.task;
    let colocated = task.trace_dir == workflow.task.workflow_dir;
    let trace_is_newer = !colocated
        && task
            .updated_at
            .as_deref()
            .and_then(Timestamp::parse)
            .zip(
                workflow
                    .task
                    .updated_at
                    .as_deref()
                    .and_then(Timestamp::parse),
            )
            .is_some_and(|(trace, workflow)| trace.is_later_than(&workflow));
    if task.status != workflow.task.status {
        task.warnings.push(format!(
            "Task Status conflict: Trace status {:?}, Workflow Record status {:?}",
            trace.original_status, workflow.original_status,
        ));
        if !trace_is_newer {
            task.status = workflow.task.status;
        }
    }
    if colocated {
        task.title = workflow.task.title;
    }
    task.id = workflow.task.id;
    task.source = TaskSource::Linked;
    task.workflow_record_id = workflow.task.workflow_record_id.take();
    task.workflow_dir = workflow.task.workflow_dir.take();
    task.workflow_type = workflow.task.workflow_type.take();
    task.created_at = task.created_at.or_else(|| workflow.task.created_at.take());
    task.summary = task.summary.or_else(|| workflow.task.summary.take());
    if !trace_is_newer {
        task.updated_at = workflow.task.updated_at.take().or(task.updated_at);
    }
    task.final_count = task.final_count.saturating_add(workflow.task.final_count);
    task.raw_bytes = task.raw_bytes.saturating_add(workflow.task.raw_bytes);
    task.tmp_bytes = task.tmp_bytes.saturating_add(workflow.task.tmp_bytes);
    task.final_bytes = task.final_bytes.saturating_add(workflow.task.final_bytes);
    task.tags = crate::tags::tag_union(task.tags, workflow.task.tags);
    task.warnings.append(&mut workflow.task.warnings);
    task
}

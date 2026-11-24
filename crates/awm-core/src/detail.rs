use crate::files::existing_directory;
use crate::workflow::{parse_record, read_record, RECORD_FILE};
use crate::{ArtifactFile, FileOrigin, TaskSummary};
use serde_json::{Map, Value};
use std::fs;
use std::io::Read;
use std::path::Path;

#[derive(Debug)]
pub enum TaskResolveError {
    NotFound,
    Ambiguous(Vec<String>),
}

/// Finds a Task by exact ID, local directory, or a unique fragment of its ID.
pub fn resolve_task<'a>(
    tasks: &'a [TaskSummary],
    target: &str,
) -> Result<&'a TaskSummary, TaskResolveError> {
    if let Some(task) = tasks.iter().find(|task| task.id == target) {
        return Ok(task);
    }

    if let Ok(path) = fs::canonicalize(Path::new(target)) {
        if let Some(task) = tasks.iter().find(|task| {
            [task.trace_dir.as_deref(), task.workflow_dir.as_deref()]
                .into_iter()
                .flatten()
                .any(|directory| {
                    directory == path
                        || fs::canonicalize(directory).is_ok_and(|canonical| canonical == path)
                })
        }) {
            return Ok(task);
        }
    }

    let mut matches = tasks
        .iter()
        .filter(|task| !target.is_empty() && task.id.contains(target));
    let first = matches.next().ok_or(TaskResolveError::NotFound)?;
    let Some(second) = matches.next() else {
        return Ok(first);
    };
    let mut candidates: Vec<_> = [first, second]
        .into_iter()
        .chain(matches)
        .map(|task| task.id.clone())
        .collect();
    candidates.sort_unstable();
    candidates.dedup();
    Err(TaskResolveError::Ambiguous(candidates))
}

#[derive(Debug, Default)]
pub struct TaskContext {
    pub readme: Option<String>,
    pub workflow_fields: Option<Map<String, Value>>,
    pub warnings: Vec<String>,
}

/// Identifies the Markdown file used for the Task overview.
pub fn task_overview_file(task: &TaskSummary) -> ArtifactFile {
    match overview_origin(task) {
        FileOrigin::Trace => ArtifactFile::named(FileOrigin::Trace, "README.md"),
        FileOrigin::Workflow => ArtifactFile::named(FileOrigin::Workflow, "context.md"),
    }
}

fn overview_origin(task: &TaskSummary) -> FileOrigin {
    if task.trace_dir.is_some() {
        FileOrigin::Trace
    } else {
        FileOrigin::Workflow
    }
}

/// Reads the Task's full Markdown and the standalone Workflow Record overview.
pub fn task_context(task: &TaskSummary) -> TaskContext {
    let mut context = TaskContext::default();
    let overview = task_overview_file(task);
    let directory = match overview.origin {
        FileOrigin::Trace => &task.trace_dir,
        FileOrigin::Workflow => &task.workflow_dir,
    };
    if let Some(directory) = directory
        .as_deref()
        .filter(|path| existing_directory(path, &mut context.warnings))
    {
        context.readme = read_optional_markdown(directory, &overview.name, &mut context.warnings);
        if overview.origin == FileOrigin::Workflow {
            match read_record(directory) {
                Ok(record) => context.workflow_fields = workflow_context_fields(record),
                Err(error) => context.warnings.push(error),
            }
        }
    }
    context
}

/// Reads standalone Workflow Record fields for an overview if the record fits within the byte limit.
pub fn bounded_workflow_context(
    task: &TaskSummary,
    byte_limit: usize,
) -> Result<Option<Map<String, Value>>, &'static str> {
    if overview_origin(task) == FileOrigin::Trace {
        return Ok(None);
    }
    const UNAVAILABLE: &str = "Could not read Workflow Record fields from task.json";
    let file = ArtifactFile::named(FileOrigin::Workflow, RECORD_FILE)
        .open_current(task)
        .map_err(|_| UNAVAILABLE)?;
    let mut bytes = Vec::new();
    file.take((byte_limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    if bytes.len() > byte_limit {
        return Err("task.json exceeds the overview limit");
    }
    let contents = std::str::from_utf8(&bytes).map_err(|_| UNAVAILABLE)?;
    parse_record(contents)
        .ok()
        .and_then(workflow_context_fields)
        .map(Some)
        .ok_or(UNAVAILABLE)
}

fn workflow_context_fields(mut record: Value) -> Option<Map<String, Value>> {
    let fields = record.as_object_mut()?;
    Some(
        [
            "schema_version",
            "id",
            "title",
            "goal",
            "status",
            "workflow",
            "created_at",
            "updated_at",
            "scope",
            "acceptance",
            "outputs",
        ]
        .into_iter()
        .filter_map(|key| fields.remove(key).map(|value| (key.to_owned(), value)))
        .collect(),
    )
}

fn read_optional_markdown(
    directory: &Path,
    name: &str,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let file = directory.join(name);
    match fs::symlink_metadata(&file) {
        Ok(metadata) if metadata.is_file() => match fs::read_to_string(&file) {
            Ok(markdown) => return Some(markdown),
            Err(error) => warnings.push(format!("Cannot read {name}: {error}")),
        },
        Ok(_) => warnings.push(format!("{name} is not a regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => warnings.push(format!("Cannot read {name}: {error}")),
    }
    None
}

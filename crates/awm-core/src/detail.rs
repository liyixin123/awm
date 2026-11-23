use crate::files::existing_directory;
use crate::workflow::read_record;
use crate::TaskSummary;
use serde_json::{Map, Value};
use std::fs;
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

/// Reads the Task's full Markdown and the standalone Workflow Record overview.
pub fn task_context(task: &TaskSummary) -> TaskContext {
    let mut context = TaskContext::default();
    if let Some(trace) = &task.trace_dir {
        if existing_directory(trace, &mut context.warnings) {
            context.readme = read_optional_markdown(trace, "README.md", &mut context.warnings);
        }
    } else if let Some(workflow) = task
        .workflow_dir
        .as_deref()
        .filter(|path| existing_directory(path, &mut context.warnings))
    {
        context.readme = read_optional_markdown(workflow, "context.md", &mut context.warnings);
        match read_record(workflow) {
            Ok(mut record) => {
                if let Some(fields) = record.as_object_mut() {
                    context.workflow_fields = Some(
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
                    );
                }
            }
            Err(error) => context.warnings.push(error),
        }
    }
    context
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

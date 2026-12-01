use crate::files::existing_directory;
use crate::{ArtifactFile, TaskSummary};
use std::fs;
use std::path::Path;

pub(crate) const README: &str = "README.md";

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
            task.trace_dir == path
                || fs::canonicalize(&task.trace_dir).is_ok_and(|canonical| canonical == path)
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
    pub warnings: Vec<String>,
}

/// Identifies the Markdown file used for the Task overview.
pub fn task_overview_file() -> ArtifactFile {
    ArtifactFile::named(README)
}

/// Reads the Task's full README.
pub fn task_context(task: &TaskSummary) -> TaskContext {
    let mut context = TaskContext::default();
    if existing_directory(&task.trace_dir, &mut context.warnings) {
        context.readme = read_optional_markdown(&task.trace_dir, README, &mut context.warnings);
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

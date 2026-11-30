mod files;
mod json;

use crate::frontmatter::{self, Frontmatter};
use crate::tags::{tag_key, tag_union, validate_tag};
use crate::workflow::RECORD_FILE;
use crate::{TaskSummary, Workspace};
use chrono::{Local, SecondsFormat};
use files::{Directory, Failure, Snapshot};
use serde::Serialize;
use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

const README: &str = "README.md";

#[derive(Clone, Debug)]
pub enum TagEditOp {
    Add(Vec<String>),
    Remove(Vec<String>),
    Set(Vec<String>),
}

#[derive(Clone, Debug, Serialize)]
pub struct TagEditResult {
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub updated_at: String,
    pub written_paths: Vec<PathBuf>,
}

#[derive(Debug)]
pub struct TagEditError {
    code: &'static str,
    message: String,
    path: Option<PathBuf>,
    source: Option<io::Error>,
    written_paths: Vec<PathBuf>,
}

impl TagEditError {
    /// Stable, machine-readable identifier for CLI and GUI error handling.
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Files that may still carry this attempted edit after a partial commit.
    pub fn written_paths(&self) -> &[PathBuf] {
        &self.written_paths
    }

    fn new(code: &'static str, path: Option<&Path>, message: impl Into<String>) -> Self {
        Self {
            code,
            path: path.map(Path::to_owned),
            message: message.into(),
            source: None,
            written_paths: Vec::new(),
        }
    }

    fn storage(path: &Path, failure: Failure) -> Self {
        match failure {
            Failure::Unsafe(reason) => Self::new("unsafe_path", Some(path), reason),
            Failure::Io(error) => {
                let mut detail = Self::new("io_error", Some(path), error.to_string());
                detail.source = Some(error);
                detail
            }
        }
    }
}

impl fmt::Display for TagEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(path) = &self.path {
            write!(f, "{}: {}", path.display(), self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for TagEditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_ref().map(|error| error as _)
    }
}

/// Edits Trace labels and synchronizes an existing, co-located Workflow Record.
/// The input Task supplies the location, while the current files supply the tags.
/// Each target is replaced atomically. A two-file edit can report a partial commit.
pub fn update_task_tags(
    workspace: &Workspace,
    task: &TaskSummary,
    op: TagEditOp,
) -> Result<TagEditResult, TagEditError> {
    let root = workspace.trace_root.as_deref().ok_or_else(|| {
        TagEditError::new("missing_trace_root", None, "Workspace has no Trace Root")
    })?;
    let path = task
        .trace_dir
        .as_deref()
        .ok_or_else(|| TagEditError::new("missing_trace", None, "Task has no Trace to edit"))?;
    let dir = Directory::within(root, path).map_err(|error| TagEditError::storage(path, error))?;
    #[cfg(unix)]
    dir.lock()
        .map_err(|error| TagEditError::storage(&dir.path, error))?;
    #[cfg(windows)]
    let _lock = dir.lock().map_err(|error| match error {
        Failure::Io(ref io)
            if io.kind() == io::ErrorKind::AlreadyExists
                || matches!(io.raw_os_error(), Some(5 | 32 | 303)) =>
        {
            conflict(&dir.path)
        }
        error => TagEditError::storage(&dir.path, error),
    })?;

    let readme = read(&dir, README)?.ok_or_else(|| {
        TagEditError::new(
            "missing_readme",
            Some(&dir.path.join(README)),
            "Task has no README.md",
        )
    })?;
    let readme_path = dir.path.join(README);
    let text = utf8(&readme, &readme_path)?;
    let header = match frontmatter::parse(text) {
        Frontmatter::Present(header) => header,
        Frontmatter::Absent => {
            return Err(TagEditError::new(
                "missing_frontmatter",
                Some(&readme_path),
                "migrate README.md to YAML frontmatter before editing tags",
            ))
        }
        Frontmatter::Unclosed => return Err(invalid(&readme_path, "unclosed YAML frontmatter")),
    };
    let mut warnings = Vec::new();
    let readme_tags = header
        .fields
        .iter()
        .find(|field| field.key == "tags")
        .map(|field| field.tags(&mut warnings))
        .unwrap_or_default();
    if let Some(warning) = warnings.into_iter().next() {
        return Err(invalid(&readme_path, warning));
    }

    let record_path = dir.path.join(RECORD_FILE);
    let record = read(&dir, RECORD_FILE)?;
    let metadata = record
        .as_ref()
        .map(|record| parse_record(record, &record_path))
        .transpose()?;
    let local_tags = metadata
        .as_ref()
        .map(|record| record.tags().map_err(|error| invalid(&record_path, error)))
        .transpose()?
        .unwrap_or_default();

    let detached_dir = task
        .workflow_dir
        .as_deref()
        .filter(|workflow| *workflow != path)
        .map(|workflow| {
            Directory::within(root, workflow)
                .map_err(|error| TagEditError::storage(workflow, error))
        })
        .transpose()?;
    let detached_dir = detached_dir
        .as_ref()
        .filter(|workflow| workflow.path != dir.path);
    let detached = detached_dir
        .map(|workflow| {
            let path = workflow.path.join(RECORD_FILE);
            let record = read(workflow, RECORD_FILE)?.ok_or_else(|| conflict(&path))?;
            let tags = parse_record(&record, &path)?
                .tags()
                .map_err(|error| invalid(&path, error))?;
            Ok::<_, TagEditError>((record, tags))
        })
        .transpose()?;
    let detached_tags = detached
        .as_ref()
        .map_or(&[][..], |(_, tags)| tags.as_slice());

    let before = tag_union(
        tag_union(readme_tags, local_tags),
        detached_tags.iter().cloned(),
    );
    let after = apply(&before, op, &readme_path)?;
    if let Some(workflow) = detached_dir {
        let retained: HashSet<_> = after.iter().map(|tag| tag_key(tag)).collect();
        if let Some(tag) = detached_tags
            .iter()
            .find(|tag| !retained.contains(&tag_key(tag)))
        {
            return Err(TagEditError::new(
                "detached_workflow_tag_conflict",
                Some(&workflow.path.join(RECORD_FILE)),
                format!("the separately linked Workflow Record still contains {tag:?}"),
            ));
        }
    }
    let updated_at = Local::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    let new_readme = header
        .write(text, &after, &updated_at)
        .map_err(|error| invalid(&readme_path, error))?;
    let update = metadata
        .as_ref()
        .map(|record| {
            record
                .write(&after, &updated_at)
                .map_err(|error| invalid(&record_path, error.to_string()))
        })
        .transpose()?;

    let new_readme = stage(&dir, README, new_readme.as_bytes(), &readme)?;
    let new_record = record
        .as_ref()
        .zip(update.as_ref())
        .map(|(original, update)| {
            let new_record = stage(&dir, RECORD_FILE, update.as_bytes(), original)?;
            let backup = stage(&dir, README, &readme.bytes, &readme)?;
            Ok::<_, TagEditError>((new_record, backup))
        })
        .transpose()?;
    if let Some((workflow, (record, _))) = detached_dir.zip(detached.as_ref()) {
        unchanged(workflow, RECORD_FILE, Some(record))?;
    }
    unchanged(&dir, RECORD_FILE, record.as_ref())?;
    unchanged(&dir, README, Some(&readme))?;
    let written = new_readme
        .snapshot()
        .map_err(|error| TagEditError::storage(&readme_path, error))?;
    new_readme
        .replace(README)
        .map_err(|error| TagEditError::storage(&readme_path, error))?;

    let mut written_paths = vec![readme_path];
    if let Some((new_record, backup)) = new_record {
        let commit = unchanged(&dir, RECORD_FILE, record.as_ref()).and_then(|()| {
            new_record
                .replace(RECORD_FILE)
                .map_err(|error| TagEditError::storage(&record_path, error))
        });
        if let Err(error) = commit {
            return Err(restore_readme(&dir, backup, &written, error));
        }
        written_paths.push(record_path);
    }

    Ok(TagEditResult {
        before,
        after,
        updated_at,
        written_paths,
    })
}

fn restore_readme(
    dir: &Directory,
    backup: files::Staged<'_>,
    written: &Snapshot,
    commit_error: TagEditError,
) -> TagEditError {
    let path = dir.path.join(README);
    let restored = unchanged(dir, README, Some(written)).and_then(|()| {
        backup
            .replace(README)
            .map_err(|error| TagEditError::storage(&path, error))
    });
    match restored {
        Ok(()) => commit_error,
        Err(rollback) => {
            let mut error = TagEditError::new(
                "partial_commit", Some(&path),
                format!("failed to update task.json ({commit_error}); failed to restore README.md ({rollback})"),
            );
            error.written_paths.push(path);
            error
        }
    }
}

fn invalid(path: &Path, message: impl Into<String>) -> TagEditError {
    TagEditError::new("invalid_metadata", Some(path), message)
}

fn conflict(path: &Path) -> TagEditError {
    TagEditError::new(
        "concurrent_modification",
        Some(path),
        "metadata changed or a tag edit is already in progress",
    )
}

fn utf8<'a>(snapshot: &'a Snapshot, path: &Path) -> Result<&'a str, TagEditError> {
    std::str::from_utf8(&snapshot.bytes).map_err(|error| invalid(path, error.to_string()))
}

fn parse_record<'a>(snapshot: &'a Snapshot, path: &Path) -> Result<json::Record<'a>, TagEditError> {
    json::Record::parse(utf8(snapshot, path)?).map_err(|error| invalid(path, error))
}

fn read(dir: &Directory, name: &str) -> Result<Option<Snapshot>, TagEditError> {
    dir.read(name)
        .map_err(|error| TagEditError::storage(&dir.path.join(name), error))
}

fn stage<'a>(
    dir: &'a Directory,
    name: &str,
    bytes: &[u8],
    original: &Snapshot,
) -> Result<files::Staged<'a>, TagEditError> {
    dir.stage(bytes, original.permissions())
        .map_err(|error| TagEditError::storage(&dir.path.join(name), error))
}

fn unchanged(dir: &Directory, name: &str, expected: Option<&Snapshot>) -> Result<(), TagEditError> {
    let actual = read(dir, name)?;
    let unchanged = match (expected, actual.as_ref()) {
        (Some(expected), Some(actual)) => expected.matches(actual),
        (None, None) => true,
        _ => false,
    };
    unchanged
        .then_some(())
        .ok_or_else(|| conflict(&dir.path.join(name)))
}

fn apply(before: &[String], op: TagEditOp, path: &Path) -> Result<Vec<String>, TagEditError> {
    let input = match &op {
        TagEditOp::Add(tags) | TagEditOp::Remove(tags) | TagEditOp::Set(tags) => tags,
    };
    let tags = input
        .iter()
        .map(|tag| {
            validate_tag(tag).map(str::to_owned).map_err(|reason| {
                TagEditError::new(
                    "invalid_tag",
                    Some(path),
                    format!("invalid tag {tag:?}: {reason}"),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(match op {
        TagEditOp::Add(_) => tag_union(before.iter().cloned(), tags),
        TagEditOp::Set(_) => tag_union(tags, []),
        TagEditOp::Remove(_) => {
            let removed: HashSet<_> = tags.iter().map(|tag| tag_key(tag)).collect();
            before
                .iter()
                .filter(|tag| !removed.contains(&tag_key(tag)))
                .cloned()
                .collect()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn failed_commit_does_not_roll_back_over_another_writer() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let task_dir = root.join("trace");
        fs::create_dir(&task_dir).unwrap();
        let path = task_dir.join(README);
        fs::write(&path, b"original").unwrap();
        let directory = Directory::within(&root, &task_dir).unwrap();
        let original = directory.read(README).unwrap().unwrap();
        let backup = stage(&directory, README, &original.bytes, &original).unwrap();
        let new = stage(&directory, README, b"first write", &original).unwrap();
        let written = new.snapshot().unwrap();
        new.replace(README).unwrap();
        fs::write(&path, b"concurrent write").unwrap();

        let cause = TagEditError::new(
            "io_error",
            Some(&task_dir.join(RECORD_FILE)),
            "second rename failed",
        );
        let error = restore_readme(&directory, backup, &written, cause);
        assert_eq!(error.code(), "partial_commit");
        assert_eq!(error.written_paths(), std::slice::from_ref(&path));
        assert_eq!(fs::read(path).unwrap(), b"concurrent write");
    }
}

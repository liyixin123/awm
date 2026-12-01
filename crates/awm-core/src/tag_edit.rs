mod files;

use crate::detail::README;
use crate::frontmatter::{self, Frontmatter};
use crate::tags::{tag_key, tag_union, validate_tag};
use crate::{TaskSummary, Workspace};
use chrono::{Local, SecondsFormat};
use files::{Directory, Failure, Snapshot};
use serde::Serialize;
use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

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
}

impl TagEditError {
    /// Stable, machine-readable identifier for CLI and GUI error handling.
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn new(code: &'static str, path: Option<&Path>, message: impl Into<String>) -> Self {
        Self {
            code,
            path: path.map(Path::to_owned),
            message: message.into(),
            source: None,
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

/// Atomically updates tags and the modification timestamp in the current README.
pub fn update_task_tags(
    workspace: &Workspace,
    task: &TaskSummary,
    op: TagEditOp,
) -> Result<TagEditResult, TagEditError> {
    let root = workspace.trace_root.as_deref().ok_or_else(|| {
        TagEditError::new("missing_trace_root", None, "Workspace has no Trace Root")
    })?;
    let path = &task.trace_dir;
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
    let before = header
        .fields
        .iter()
        .find(|field| field.key == "tags")
        .map(|field| field.tags(&mut warnings))
        .unwrap_or_default();
    if let Some(warning) = warnings.into_iter().next() {
        return Err(invalid(&readme_path, warning));
    }

    let after = apply(&before, op, &readme_path)?;
    let updated_at = Local::now().to_rfc3339_opts(SecondsFormat::Micros, false);
    let new_readme = header
        .write(text, &after, &updated_at)
        .map_err(|error| invalid(&readme_path, error))?;
    let new_readme = stage(&dir, README, new_readme.as_bytes(), &readme)?;
    unchanged(&dir, &readme)?;
    new_readme
        .replace(README)
        .map_err(|error| TagEditError::storage(&readme_path, error))?;

    Ok(TagEditResult {
        before,
        after,
        updated_at,
        written_paths: vec![readme_path],
    })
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

fn unchanged(dir: &Directory, expected: &Snapshot) -> Result<(), TagEditError> {
    read(dir, README)?
        .is_some_and(|actual| expected.matches(&actual))
        .then_some(())
        .ok_or_else(|| conflict(&dir.path.join(README)))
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

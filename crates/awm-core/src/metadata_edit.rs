mod files;

use crate::detail::README;
use crate::frontmatter::{self, Frontmatter, Header};
use crate::{TaskSummary, Workspace};
use chrono::{Local, SecondsFormat};
use files::{Directory, Failure, Snapshot};
use std::{
    fmt, io,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct MetadataEditError {
    code: &'static str,
    message: String,
    path: Option<PathBuf>,
    source: Option<io::Error>,
}

impl MetadataEditError {
    /// Stable, machine-readable identifier for CLI and GUI error handling.
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(crate) fn new(code: &'static str, path: Option<&Path>, message: impl Into<String>) -> Self {
        Self {
            code,
            path: path.map(Path::to_owned),
            message: message.into(),
            source: None,
        }
    }

    pub(crate) fn invalid(path: &Path, message: impl Into<String>) -> Self {
        Self::new("invalid_metadata", Some(path), message)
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

impl fmt::Display for MetadataEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(path) = &self.path {
            write!(f, "{}: {}", path.display(), self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for MetadataEditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_ref().map(|error| error as _)
    }
}

pub(crate) fn edit_readme<T>(
    workspace: &Workspace,
    task: &TaskSummary,
    field: &str,
    edit: impl FnOnce(&Header<'_>, &str, &str, &Path) -> Result<(T, String), MetadataEditError>,
) -> Result<(T, String, PathBuf), MetadataEditError> {
    let ((result, updated_at), readme_path) =
        edit_readme_raw(workspace, task, |text, readme_path| {
            let header = match frontmatter::parse(text) {
                Frontmatter::Present(header) => header,
                Frontmatter::Absent => {
                    return Err(MetadataEditError::new(
                        "missing_frontmatter",
                        Some(readme_path),
                        format!("migrate README.md to YAML frontmatter before editing {field}"),
                    ))
                }
                Frontmatter::Unclosed => {
                    return Err(MetadataEditError::invalid(
                        readme_path,
                        "unclosed YAML frontmatter",
                    ))
                }
            };
            let updated_at = Local::now().to_rfc3339_opts(SecondsFormat::Micros, false);
            let (result, new_readme) = edit(&header, text, &updated_at, readme_path)?;
            Ok(((result, updated_at), new_readme))
        })?;
    Ok((result, updated_at, readme_path))
}

pub(crate) fn edit_readme_raw<T>(
    workspace: &Workspace,
    task: &TaskSummary,
    edit: impl FnOnce(&str, &Path) -> Result<(T, String), MetadataEditError>,
) -> Result<(T, PathBuf), MetadataEditError> {
    let root = workspace.trace_root.as_deref().ok_or_else(|| {
        MetadataEditError::new("missing_trace_root", None, "Workspace has no Trace Root")
    })?;
    let path = &task.trace_dir;
    let dir =
        Directory::within(root, path).map_err(|error| MetadataEditError::storage(path, error))?;
    #[cfg(unix)]
    dir.lock()
        .map_err(|error| MetadataEditError::storage(&dir.path, error))?;
    #[cfg(windows)]
    let _lock = dir.lock().map_err(|error| match error {
        Failure::Io(ref io)
            if io.kind() == io::ErrorKind::AlreadyExists
                || matches!(io.raw_os_error(), Some(5 | 32 | 303)) =>
        {
            conflict(&dir.path)
        }
        error => MetadataEditError::storage(&dir.path, error),
    })?;

    let readme = read(&dir, README)?.ok_or_else(|| {
        MetadataEditError::new(
            "missing_readme",
            Some(&dir.path.join(README)),
            "Task has no README.md",
        )
    })?;
    let readme_path = dir.path.join(README);
    let text = utf8(&readme, &readme_path)?;
    let (result, new_readme) = edit(text, &readme_path)?;
    let new_readme = stage(&dir, README, new_readme.as_bytes(), &readme)?;
    unchanged(&dir, &readme)?;
    new_readme
        .replace(README)
        .map_err(|error| MetadataEditError::storage(&readme_path, error))?;
    Ok((result, readme_path))
}

fn conflict(path: &Path) -> MetadataEditError {
    MetadataEditError::new(
        "concurrent_modification",
        Some(path),
        "metadata changed or another edit is already in progress; retry the edit",
    )
}

fn utf8<'a>(snapshot: &'a Snapshot, path: &Path) -> Result<&'a str, MetadataEditError> {
    std::str::from_utf8(&snapshot.bytes)
        .map_err(|error| MetadataEditError::invalid(path, error.to_string()))
}

fn read(dir: &Directory, name: &str) -> Result<Option<Snapshot>, MetadataEditError> {
    dir.read(name)
        .map_err(|error| MetadataEditError::storage(&dir.path.join(name), error))
}

fn stage<'a>(
    dir: &'a Directory,
    name: &str,
    bytes: &[u8],
    original: &Snapshot,
) -> Result<files::Staged<'a>, MetadataEditError> {
    dir.stage(bytes, original.permissions())
        .map_err(|error| MetadataEditError::storage(&dir.path.join(name), error))
}

fn unchanged(dir: &Directory, expected: &Snapshot) -> Result<(), MetadataEditError> {
    read(dir, README)?
        .is_some_and(|actual| expected.matches(&actual))
        .then_some(())
        .ok_or_else(|| conflict(&dir.path.join(README)))
}

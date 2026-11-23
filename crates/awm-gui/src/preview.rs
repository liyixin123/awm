use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

use awm_core::{ArtifactFile, FileOrigin, TaskSummary};
use gpui::SharedString;

pub const PREVIEW_LIMIT: usize = 1_000_000;

pub struct FilePreview {
    pub size_bytes: u64,
    pub truncated: bool,
    pub content: PreviewContent,
}

pub enum PreviewContent {
    Markdown(SharedString),
    Text(String),
    Metadata,
    Unavailable,
}

impl FilePreview {
    pub fn report(task: &TaskSummary, artifact: &ArtifactFile) -> Self {
        let mut preview = Self::read(task, artifact);
        if let PreviewContent::Text(text) = preview.content {
            preview.content = PreviewContent::Markdown(plain_text_document(&text).into());
        }
        preview
    }

    pub fn read(task: &TaskSummary, artifact: &ArtifactFile) -> Self {
        let Some(path) = current_file(task, artifact) else {
            return Self {
                size_bytes: artifact.size_bytes,
                truncated: false,
                content: PreviewContent::Unavailable,
            };
        };
        Self::from_path(&path).unwrap_or(Self {
            size_bytes: artifact.size_bytes,
            truncated: false,
            content: PreviewContent::Unavailable,
        })
    }

    fn from_path(path: &Path) -> io::Result<Self> {
        let file = open_file(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Expected a regular file",
            ));
        }

        let mut size_bytes = metadata.len();
        let mut truncated = false;
        let extension = path.extension().and_then(|value| value.to_str());
        let content = if extension.is_some_and(|ext| {
            ["md", "txt", "json"]
                .iter()
                .any(|name| ext.eq_ignore_ascii_case(name))
        }) {
            let mut bytes = Vec::new();
            file.take((PREVIEW_LIMIT + 1) as u64)
                .read_to_end(&mut bytes)?;
            size_bytes = size_bytes.max(bytes.len() as u64);
            truncated = bytes.len() > PREVIEW_LIMIT;
            bytes.truncate(PREVIEW_LIMIT);
            if let Err(error) = std::str::from_utf8(&bytes) {
                if truncated && error.error_len().is_none() {
                    bytes.truncate(error.valid_up_to());
                }
            }
            match String::from_utf8(bytes) {
                Ok(text) if !text.contains('\0') => {
                    if extension.is_some_and(|ext| ext.eq_ignore_ascii_case("md")) {
                        PreviewContent::Markdown(text.into())
                    } else {
                        PreviewContent::Text(text)
                    }
                }
                _ => PreviewContent::Metadata,
            }
        } else {
            PreviewContent::Metadata
        };

        Ok(Self {
            size_bytes,
            truncated,
            content,
        })
    }
}

pub fn current_file(task: &TaskSummary, artifact: &ArtifactFile) -> Option<PathBuf> {
    let path = artifact.absolute_path(task)?;
    exact_path(&path).then_some(path)
}

pub fn overview_file(origin: FileOrigin, name: &str) -> ArtifactFile {
    ArtifactFile {
        name: name.to_owned(),
        relative_path: PathBuf::from(name),
        size_bytes: 0,
        modified_at: None,
        origin,
    }
}

/// Workspace discovery canonicalizes the roots. Reject paths that now cross a symlink.
pub fn exact_path(path: &Path) -> bool {
    path.canonicalize().is_ok_and(|resolved| resolved == path)
}

#[cfg(unix)]
fn open_file(path: &Path) -> io::Result<File> {
    use rustix::fs::{open, openat, Mode, OFlags};
    use std::path::Component;

    let directory = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut components = path.components().peekable();
    if components.next() != Some(Component::RootDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected an absolute path",
        ));
    }

    // Open each component relative to the previous descriptor so replacing an
    // ancestor with a symlink after path validation cannot redirect the read.
    let mut parent = open("/", directory, Mode::empty())?;
    while let Some(Component::Normal(name)) = components.next() {
        if components.peek().is_none() {
            let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            return Ok(openat(&parent, name, flags, Mode::empty())?.into());
        }
        parent = openat(&parent, name, directory, Mode::empty())?;
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "Expected a file path",
    ))
}

#[cfg(not(unix))]
fn open_file(path: &Path) -> io::Result<File> {
    File::open(path)
}

fn plain_text_document(text: &str) -> String {
    let longest_run = text
        .as_bytes()
        .split(|byte| *byte != b'`')
        .map(<[u8]>::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(3.max(longest_run + 1));
    let line_break = if text.ends_with('\n') { "" } else { "\n" };
    format!("{fence}\n{text}{line_break}{fence}")
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path};

    use awm_core::{scan_workspace, task_inventory, Workspace};

    use super::{FilePreview, PreviewContent};

    #[test]
    fn final_report_preview_enforces_the_byte_limit_at_a_utf8_boundary() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let trace = root.join("2026-11-23/report");
        fs::create_dir_all(trace.join("final")).unwrap();
        fs::write(trace.join("README.md"), "# Daily Report").unwrap();
        let mut report = "x".repeat(999_999);
        report.push_str("💡\ntail");
        fs::write(trace.join("final/report.md"), &report).unwrap();

        let scan = scan_workspace(&Workspace {
            trace_root: Some(root),
            ..Workspace::default()
        });
        let task = &scan.tasks[0];
        let inventory = task_inventory(task);
        let artifact = &inventory.final_deliverables[0];
        assert_eq!(artifact.relative_path, Path::new("final/report.md"));

        let preview = FilePreview::report(task, artifact);
        assert_eq!(preview.size_bytes, 1_000_008);
        assert!(preview.truncated);
        let PreviewContent::Markdown(markdown) = preview.content else {
            panic!("expected an inline Markdown preview");
        };
        assert_eq!(markdown.len(), 999_999);
        assert!(markdown.bytes().all(|byte| byte == b'x'));
    }

    #[cfg(unix)]
    #[test]
    fn preview_and_open_reject_a_report_replaced_with_a_symlink() {
        use std::os::unix::fs::symlink;

        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let trace = root.join("2026-11-23/report");
        fs::create_dir_all(trace.join("final")).unwrap();
        fs::write(trace.join("README.md"), "# Daily Report").unwrap();
        let path = trace.join("final/report.txt");
        fs::write(&path, "report").unwrap();
        let private = root.join("private.txt");
        fs::write(&private, "private data").unwrap();
        let scan = scan_workspace(&Workspace {
            trace_root: Some(root),
            ..Workspace::default()
        });
        let task = &scan.tasks[0];
        let inventory = task_inventory(task);
        let artifact = &inventory.final_deliverables[0];
        fs::remove_file(&path).unwrap();
        symlink(private, path).unwrap();

        assert!(matches!(
            FilePreview::report(task, artifact).content,
            PreviewContent::Unavailable
        ));
        assert_eq!(super::current_file(task, artifact), None);
    }
}

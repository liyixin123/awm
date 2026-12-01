use crate::files::{existing_directory, open_file, visit_files};
use crate::scratch::task_scratch_roots;
use crate::TaskSummary;
use chrono::{DateTime, Utc};
use serde::{Serialize, Serializer};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

pub(crate) const FINAL_DIRS: [&str; 2] = ["final", "output"];
pub(crate) const RAW_DIRS: [&str; 2] = ["raw", "input"];

#[derive(Clone, Debug, Serialize)]
pub struct ArtifactFile {
    pub name: String,
    /// Relative to the Task directory.
    #[serde(serialize_with = "serialize_path")]
    pub relative_path: PathBuf,
    pub size_bytes: u64,
    pub modified_at: Option<String>,
}

impl ArtifactFile {
    pub(crate) fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            relative_path: PathBuf::from(name),
            size_bytes: 0,
            modified_at: None,
        }
    }

    /// Resolves a current regular file inside the Task directory without following symlinks.
    pub fn absolute_path(&self, task: &TaskSummary) -> Option<PathBuf> {
        let mut path = std::path::absolute(&task.trace_dir).ok()?;
        let mut components = self.relative_path.components().peekable();
        while let Some(Component::Normal(component)) = components.next() {
            if !fs::symlink_metadata(&path).ok()?.is_dir() {
                return None;
            }
            path.push(component);
            if components.peek().is_none() {
                return fs::symlink_metadata(&path).ok()?.is_file().then_some(path);
            }
        }
        None
    }

    /// Resolves a regular file and rejects symlinks through the Workspace root.
    pub fn current_path(&self, task: &TaskSummary) -> Option<PathBuf> {
        let path = self.absolute_path(task)?;
        (path.canonicalize().ok()? == path).then_some(path)
    }

    /// Opens a current regular file, resisting symlink replacement during the open on Unix.
    pub fn open_current(&self, task: &TaskSummary) -> io::Result<File> {
        let path = self
            .current_path(task)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "File is unavailable"))?;
        let file = open_file(&path)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Expected a regular file",
            ));
        }
        Ok(file)
    }
}

#[derive(Debug, Default, Serialize)]
pub struct TaskInventory {
    pub final_deliverables: Vec<ArtifactFile>,
    pub raw_inputs: Vec<ArtifactFile>,
    pub temporary_artifacts: Vec<ArtifactFile>,
    #[serde(skip)]
    pub warnings: Vec<String>,
}

pub fn task_inventory(task: &TaskSummary) -> TaskInventory {
    let mut inventory = TaskInventory::default();
    let trace = &task.trace_dir;
    if !existing_directory(trace, &mut inventory.warnings) {
        return inventory;
    }
    for (directories, files) in [
        (FINAL_DIRS, &mut inventory.final_deliverables),
        (RAW_DIRS, &mut inventory.raw_inputs),
    ] {
        for directory in directories {
            append_files(
                trace,
                &trace.join(directory),
                files,
                &mut inventory.warnings,
            );
        }
    }
    for root in task_scratch_roots(trace, &mut inventory.warnings, |_| true) {
        append_files(
            trace,
            &root,
            &mut inventory.temporary_artifacts,
            &mut inventory.warnings,
        );
    }
    inventory
}

fn append_files(
    trace_dir: &Path,
    artifact_dir: &Path,
    files: &mut Vec<ArtifactFile>,
    warnings: &mut Vec<String>,
) {
    let first = files.len();
    visit_files(
        artifact_dir,
        warnings,
        |_| true,
        |path, metadata| {
            let relative_path = path
                .strip_prefix(trace_dir)
                .expect("inventory traversal stays inside the Task directory");
            let name = path
                .file_name()
                .expect("inventory entries have file names")
                .to_string_lossy()
                .into_owned();
            let modified_at = match metadata.modified() {
                Ok(time) => Some(DateTime::<Utc>::from(time).to_rfc3339()),
                Err(_) => None,
            };
            files.push(ArtifactFile {
                name,
                relative_path: relative_path.to_owned(),
                size_bytes: metadata.len(),
                modified_at,
            });
        },
    );
    files[first..].sort_unstable_by(|left, right| left.relative_path.cmp(&right.relative_path));
}

fn serialize_path<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use crate::{scan_workspace, task_inventory, Workspace};
    use chrono::DateTime;
    use std::fs;
    use std::path::Path;

    #[test]
    fn inventories_current_and_historical_artifacts_and_excludes_symlinks() {
        let fixture = tempfile::tempdir().unwrap();
        let trace_root = fixture.path().join("tasks");
        let trace = trace_root.join("2026-10-04/report");
        for (directory, file, contents) in [
            (
                &trace,
                "README.md",
                "# Task\n- **Date**: 2026-10-04\n- **Status**: pending\n",
            ),
            (&trace, "final/final.md", "final"),
            (&trace, "raw/nested/data.txt", "raw"),
            (&trace, "tmp/notes.txt", "notes"),
            (&trace, "output/report.md", "report"),
            (&trace, "input/data.txt", "data"),
            (&trace, "runs/run-1/scratch/nested/work.txt", "work"),
            (&trace, "runs/run-1/log.txt", "excluded"),
        ] {
            let path = directory.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(trace.join("final/final.md"), trace.join("final/link.md")).unwrap();
            symlink(trace.join("input"), trace.join("tmp/link")).unwrap();
            symlink(trace.join("runs/run-1"), trace.join("runs/link")).unwrap();
        }

        let scan = scan_workspace(&Workspace {
            trace_root: Some(trace_root),
            ..Workspace::default()
        });
        assert_eq!(scan.tasks.len(), 1);
        let task = &scan.tasks[0];
        let inventory = task_inventory(task);
        assert!(inventory.warnings.is_empty());
        let known_file = inventory.final_deliverables[0].clone();
        for relative_path in [
            trace.join("final/final.md"),
            "../report/final/final.md".into(),
        ] {
            let mut invalid = known_file.clone();
            invalid.relative_path = relative_path;
            assert_eq!(invalid.absolute_path(task), None);
        }
        for (files, summary_bytes, expected) in [
            (
                inventory.final_deliverables,
                task.final_bytes,
                [("final/final.md", 5), ("output/report.md", 6)],
            ),
            (
                inventory.raw_inputs,
                task.raw_bytes,
                [("raw/nested/data.txt", 3), ("input/data.txt", 4)],
            ),
            (
                inventory.temporary_artifacts,
                task.tmp_bytes,
                [
                    ("tmp/notes.txt", 5),
                    ("runs/run-1/scratch/nested/work.txt", 4),
                ],
            ),
        ] {
            assert_eq!(files.len(), 2);
            assert_eq!(
                files.iter().map(|file| file.size_bytes).sum::<u64>(),
                summary_bytes
            );
            for (file, (path, bytes)) in files.iter().zip(expected) {
                assert_eq!(file.relative_path, Path::new(path));
                assert_eq!(
                    file.name,
                    Path::new(path).file_name().unwrap().to_str().unwrap()
                );
                assert_eq!(file.size_bytes, bytes);
                assert!(DateTime::parse_from_rfc3339(file.modified_at.as_deref().unwrap()).is_ok());
                assert_eq!(file.absolute_path(task), Some(trace.join(path)));
            }
        }

        #[cfg(unix)]
        {
            let original = trace.with_file_name("replaced");
            fs::rename(&trace, &original).unwrap();
            std::os::unix::fs::symlink(original, &trace).unwrap();
            assert_eq!(known_file.absolute_path(task), None);
            let inventory = task_inventory(task);
            assert!(inventory.final_deliverables.is_empty());
        }
    }
}

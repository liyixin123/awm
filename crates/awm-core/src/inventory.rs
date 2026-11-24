use crate::files::{existing_directory, open_file, visit_files};
use crate::scratch::{trace_scratch_root, workflow_scratch_roots};
use crate::TaskSummary;
use chrono::{DateTime, Utc};
use serde::{Serialize, Serializer};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOrigin {
    Trace,
    Workflow,
}

impl FileOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Workflow => "workflow",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ArtifactFile {
    pub name: String,
    /// Relative to the directory of the originating Trace or Workflow Record.
    #[serde(serialize_with = "serialize_path")]
    pub relative_path: PathBuf,
    pub size_bytes: u64,
    pub modified_at: Option<String>,
    pub origin: FileOrigin,
}

impl ArtifactFile {
    pub(crate) fn named(origin: FileOrigin, name: &str) -> Self {
        Self {
            name: name.to_owned(),
            relative_path: PathBuf::from(name),
            size_bytes: 0,
            modified_at: None,
            origin,
        }
    }

    /// Resolves a current regular file inside its origin without following symlinks.
    pub fn absolute_path(&self, task: &TaskSummary) -> Option<PathBuf> {
        let mut path = std::path::absolute(match self.origin {
            FileOrigin::Trace => task.trace_dir.as_deref()?,
            FileOrigin::Workflow => task.workflow_dir.as_deref()?,
        })
        .ok()?;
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
    if let Some(trace) = task
        .trace_dir
        .as_deref()
        .filter(|path| existing_directory(path, &mut inventory.warnings))
    {
        for (directory, files) in [
            ("final", &mut inventory.final_deliverables),
            ("raw", &mut inventory.raw_inputs),
        ] {
            append_files(
                trace,
                &trace.join(directory),
                FileOrigin::Trace,
                files,
                &mut inventory.warnings,
            );
        }
        append_files(
            trace,
            &trace_scratch_root(trace),
            FileOrigin::Trace,
            &mut inventory.temporary_artifacts,
            &mut inventory.warnings,
        );
    }
    if let Some(workflow) = task
        .workflow_dir
        .as_deref()
        .filter(|path| existing_directory(path, &mut inventory.warnings))
    {
        for (directory, files) in [
            ("output", &mut inventory.final_deliverables),
            ("input", &mut inventory.raw_inputs),
        ] {
            append_files(
                workflow,
                &workflow.join(directory),
                FileOrigin::Workflow,
                files,
                &mut inventory.warnings,
            );
        }
        for root in workflow_scratch_roots(workflow, &mut inventory.warnings, |_| true) {
            append_files(
                workflow,
                &root,
                FileOrigin::Workflow,
                &mut inventory.temporary_artifacts,
                &mut inventory.warnings,
            );
        }
    }
    inventory
}

fn append_files(
    origin_dir: &Path,
    artifact_dir: &Path,
    origin: FileOrigin,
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
                .strip_prefix(origin_dir)
                .expect("inventory traversal stays inside its origin");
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
                origin,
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
    use crate::{scan_workspace, task_inventory, FileOrigin, Workspace};
    use chrono::DateTime;
    use std::fs;
    use std::path::Path;

    #[test]
    fn inventories_both_sides_of_a_linked_task_and_excludes_symlinks() {
        let fixture = tempfile::tempdir().unwrap();
        let trace_root = fixture.path().join("traces");
        let trace = trace_root.join("2026-10-04/report");
        let data_root = fixture.path().join("data");
        let id = "TASK-20261004-120000-a12345fedcba";
        let workflow = data_root.join("tasks/2026").join(id);
        let trace_readme = format!(
            "# Linked Task\n- **Date**: 2026-10-04\n- **Status**: pending\n- **Workflow Record**: {id}\n"
        );
        let metadata = format!(r#"{{"id":"{id}","status":"pending"}}"#);

        for (directory, file, contents) in [
            (&trace, "README.md", trace_readme.as_str()),
            (&trace, "final/final.md", "final"),
            (&trace, "raw/nested/data.txt", "raw"),
            (&trace, "tmp/notes.txt", "notes"),
            (&workflow, "task.json", metadata.as_str()),
            (&workflow, "output/report.md", "report"),
            (&workflow, "input/data.txt", "data"),
            (&workflow, "runs/run-1/scratch/nested/work.txt", "work"),
            (&workflow, "runs/run-1/log.txt", "excluded"),
        ] {
            let path = directory.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(trace.join("final/final.md"), trace.join("final/link.md")).unwrap();
            symlink(workflow.join("input"), trace.join("tmp/link")).unwrap();
            symlink(workflow.join("runs/run-1"), workflow.join("runs/link")).unwrap();
        }

        let scan = scan_workspace(&Workspace {
            trace_root: Some(trace_root),
            data_root: Some(data_root),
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
                [
                    (FileOrigin::Trace, "final/final.md", 5),
                    (FileOrigin::Workflow, "output/report.md", 6),
                ],
            ),
            (
                inventory.raw_inputs,
                task.raw_bytes,
                [
                    (FileOrigin::Trace, "raw/nested/data.txt", 3),
                    (FileOrigin::Workflow, "input/data.txt", 4),
                ],
            ),
            (
                inventory.temporary_artifacts,
                task.tmp_bytes,
                [
                    (FileOrigin::Trace, "tmp/notes.txt", 5),
                    (
                        FileOrigin::Workflow,
                        "runs/run-1/scratch/nested/work.txt",
                        4,
                    ),
                ],
            ),
        ] {
            assert_eq!(files.len(), 2);
            assert_eq!(
                files.iter().map(|file| file.size_bytes).sum::<u64>(),
                summary_bytes
            );
            for (file, (origin, path, bytes)) in files.iter().zip(expected) {
                assert_eq!(file.origin, origin);
                assert_eq!(file.relative_path, Path::new(path));
                assert_eq!(
                    file.name,
                    Path::new(path).file_name().unwrap().to_str().unwrap()
                );
                assert_eq!(file.size_bytes, bytes);
                assert!(DateTime::parse_from_rfc3339(file.modified_at.as_deref().unwrap()).is_ok());
                let root = match origin {
                    FileOrigin::Trace => &trace,
                    FileOrigin::Workflow => &workflow,
                };
                assert_eq!(file.absolute_path(task), Some(root.join(path)));
            }
        }

        #[cfg(unix)]
        {
            let original = trace.with_file_name("replaced");
            fs::rename(&trace, &original).unwrap();
            std::os::unix::fs::symlink(original, &trace).unwrap();
            assert_eq!(known_file.absolute_path(task), None);
            let inventory = task_inventory(task);
            assert_eq!(inventory.final_deliverables.len(), 1);
            assert_eq!(inventory.final_deliverables[0].origin, FileOrigin::Workflow);
        }
    }
}

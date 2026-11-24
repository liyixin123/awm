use awm_core::{scan_workspace, TaskSource, TaskStatus, Workspace};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

const RECORD_ID: &str = "TASK-20261004-010000-a12345fedcba";

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn record(root: &Path, subdir: &str, extensions: serde_json::Value) -> PathBuf {
    let directory = root.join("tasks").join(subdir);
    let mut metadata = json!({
        "id": RECORD_ID,
        "title": "Record title",
        "goal": "Collect workspace notes",
        "status": "done",
        "workflow": "research",
        "created_at": "2026-10-04T09:00:00+08:00",
        "updated_at": "2026-10-04T10:00:00+08:00"
    });
    metadata
        .as_object_mut()
        .unwrap()
        .extend(extensions.as_object().unwrap().clone());
    write(&directory.join("task.json"), &metadata.to_string());
    directory
}

#[test]
fn scans_standalone_workflow_records_and_counts_their_artifacts() {
    let data = tempfile::tempdir().unwrap();
    let dir = record(data.path(), &format!("2026/{RECORD_ID}"), json!({}));
    for ignored in ["202/.bad", ".2026/ignored", "202x/ignored", "2026/.hidden"] {
        record(data.path(), ignored, json!({}));
    }
    write(&dir.join("input/nested/notes.txt"), "notes");
    write(&dir.join("output/answer.md"), "answer");
    write(&dir.join("output/details.txt"), "abc");
    write(&dir.join("runs/run-a/scratch/query.txt"), "working");
    write(&dir.join("runs/run-b/scratch/more.txt"), "xy");
    write(&dir.join("runs/run-b/log.txt"), "not scratch");
    write(&data.path().join("tmp/cache.txt"), "global scratch");

    let scan = scan_workspace(&Workspace {
        trace_root: Some(data.path().join("tasks")),
        ..Workspace::default()
    });
    assert!(scan.warnings.is_empty());
    assert_eq!(scan.tasks.len(), 1);
    let task = &scan.tasks[0];
    assert_eq!(task.source, TaskSource::Workflow);
    assert_eq!(task.id, RECORD_ID);
    assert_eq!(task.workflow_record_id.as_deref(), Some(RECORD_ID));
    assert_eq!(task.workflow_dir.as_deref(), Some(dir.as_path()));
    assert_eq!(task.title, "Record title");
    assert_eq!(task.summary.as_deref(), Some("Collect workspace notes"));
    assert_eq!(task.workflow_type.as_deref(), Some("research"));
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.date, "2026-10-04");
    assert_eq!(
        task.created_at.as_deref(),
        Some("2026-10-04T09:00:00+08:00")
    );
    assert_eq!(
        task.updated_at.as_deref(),
        Some("2026-10-04T10:00:00+08:00")
    );
    assert_eq!(
        (
            task.raw_bytes,
            task.final_count,
            task.final_bytes,
            task.tmp_bytes
        ),
        (5, 2, 9, 9)
    );
    assert!(task.warnings.is_empty());
}

#[test]
fn rejects_noncanonical_workflow_record_ids() {
    let data = tempfile::tempdir().unwrap();
    for (index, id) in [
        "TASK-",
        "TASK-invalid",
        "TASK-20261004-010000-a12345fedcb",
        "TASK-20261004-010000-z12345fedcba",
        "TASK-20261004-010000-a12345fedcba-extra",
        "prefix TASK-20261004-010000-a12345fedcba",
    ]
    .into_iter()
    .enumerate()
    {
        record(data.path(), &format!("2026/{index}"), json!({"id": id}));
    }
    record(data.path(), &format!("2026/{RECORD_ID}"), json!({}));

    let scan = scan_workspace(&Workspace {
        trace_root: Some(data.path().join("tasks")),
        ..Workspace::default()
    });
    assert_eq!(scan.tasks.len(), 1);
    assert_eq!(scan.tasks[0].id, RECORD_ID);
    assert_eq!(scan.warnings.len(), 6);
    assert!(scan
        .warnings
        .iter()
        .all(|warning| warning.contains("Missing or invalid Workflow Record ID in task.json")));
}

fn trace(root: &Path, name: &str, status: &str, updated_at: &str, link: &str) -> PathBuf {
    let path = root.join("2026-10-04").join(name);
    write(
        &path.join("README.md"),
        &format!("# Trace title\n- **Date**: 2026-10-04\n- **Status**: {status}\n- **Updated at**: {updated_at}\n- **Workflow Record**: {link}\n\n## Summary\n\nTrace summary\n"),
    );
    path
}

#[test]
fn links_trace_to_workflow_id_and_uses_the_newer_status_instant() {
    let data = tempfile::tempdir().unwrap();
    let workflow = record(data.path(), &format!("2026/{RECORD_ID}"), json!({}));
    let trace = trace(
        &data.path().join("tasks"),
        "demo",
        "受阻",
        "2026-10-04T03:00:00Z",
        RECORD_ID,
    );
    for (dir, file, contents) in [
        (&workflow, "output/record.txt", "out"),
        (&workflow, "input/input.txt", "in"),
        (&workflow, "runs/one/scratch/work.txt", "temp"),
        (&trace, "final/trace.txt", "out2"),
        (&trace, "raw/input.txt", "raw"),
        (&trace, "tmp/work.txt", "work2"),
    ] {
        write(&dir.join(file), contents);
    }
    let scan = scan_workspace(&Workspace {
        trace_root: Some(data.path().join("tasks")),
        ..Workspace::default()
    });
    assert!(scan.warnings.is_empty());
    assert_eq!(scan.tasks.len(), 1);
    let task = &scan.tasks[0];
    assert_eq!(task.id, RECORD_ID);
    assert_eq!(task.source, TaskSource::Linked);
    assert_eq!(task.trace_dir.as_deref(), Some(trace.as_path()));
    assert_eq!(task.workflow_dir.as_deref(), Some(workflow.as_path()));
    assert_eq!(task.workflow_type.as_deref(), Some("research"));
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.updated_at.as_deref(), Some("2026-10-04T03:00:00Z"));
    assert_eq!(
        (
            task.raw_bytes,
            task.final_count,
            task.final_bytes,
            task.tmp_bytes
        ),
        (5, 2, 7, 9)
    );
    assert_eq!(task.warnings.len(), 1);
    assert!(task.warnings[0].contains("受阻"));
    assert!(task.warnings[0].contains("done"));
}

#[test]
fn uses_the_newer_local_timestamp_for_conflicting_linked_statuses() {
    let data = tempfile::tempdir().unwrap();
    record(
        data.path(),
        &format!("2026/{RECORD_ID}"),
        json!({"updated_at": "2026-10-04 10:00:00.100"}),
    );
    trace(
        &data.path().join("tasks"),
        "local",
        "blocked",
        "2026-10-04 10:00:00.200",
        RECORD_ID,
    );
    let scan = scan_workspace(&Workspace {
        trace_root: Some(data.path().join("tasks")),
        ..Workspace::default()
    });
    assert_eq!(scan.tasks.len(), 1);
    assert_eq!(scan.tasks[0].source, TaskSource::Linked);
    assert_eq!(scan.tasks[0].status, TaskStatus::Blocked);
    assert_eq!(
        scan.tasks[0].updated_at.as_deref(),
        Some("2026-10-04T10:00:00.200")
    );
}

#[test]
fn links_path_references_in_either_direction_and_falls_back_to_workflow_status() {
    let data = tempfile::tempdir().unwrap();
    let by_path_id = "TASK-20261004-020000-0123456789ab";
    let by_path = record(
        data.path(),
        "2026/record-by-path",
        json!({"id": by_path_id}),
    );
    trace(
        &data.path().join("tasks"),
        "forward",
        "blocked",
        "2026-10-04T03:00:00Z",
        &format!("[record]({})", by_path.display()),
    );
    let reverse = trace(
        &data.path().join("tasks"),
        "reverse",
        "blocked",
        "2026-10-04T03:00:00",
        "none",
    );
    record(
        data.path(),
        &format!("2026/{RECORD_ID}"),
        json!({"trace_path": "2026-10-04/./reverse"}),
    );
    let scan = scan_workspace(&Workspace {
        trace_root: Some(data.path().join("tasks")),
        ..Workspace::default()
    });
    assert_eq!(scan.tasks.len(), 2);
    assert!(scan
        .tasks
        .iter()
        .all(|task| task.source == TaskSource::Linked));
    let task = scan.tasks.iter().find(|task| task.id == RECORD_ID).unwrap();
    assert_eq!(task.trace_dir.as_deref(), Some(reverse.as_path()));
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.updated_at.as_deref(),
        Some("2026-10-04T10:00:00+08:00")
    );
    assert_eq!(task.warnings.len(), 1);
    let task = scan
        .tasks
        .iter()
        .find(|task| task.id == by_path_id)
        .unwrap();
    assert_eq!(task.workflow_dir.as_deref(), Some(by_path.as_path()));
    assert_eq!(task.status, TaskStatus::Blocked);
}

#[test]
fn keeps_dangling_and_duplicate_links_separate_without_warning_for_unlinked_values() {
    let data = tempfile::tempdir().unwrap();
    record(
        data.path(),
        &format!("2026/{RECORD_ID}"),
        json!({"trace_dir": "2026-10-04/first"}),
    );
    let missing_id = "TASK-20261004-080000-a12345fedcba";
    for (name, link) in [
        ("first", RECORD_ID),
        ("second", RECORD_ID),
        ("dangling", missing_id),
        ("empty", ""),
        ("none", "none"),
        ("dash", "-"),
        ("chinese", "无"),
    ] {
        trace(
            &data.path().join("tasks"),
            name,
            "pending",
            "2026-10-04T03:00:00Z",
            link,
        );
    }
    let scan = scan_workspace(&Workspace {
        trace_root: Some(data.path().join("tasks")),
        ..Workspace::default()
    });
    assert!(scan.warnings.is_empty());
    assert_eq!(scan.tasks.len(), 8);
    for task in scan.tasks {
        if task.id == RECORD_ID {
            assert_eq!(task.source, TaskSource::Workflow);
            assert!(task
                .warnings
                .iter()
                .any(|warning| warning.contains("link conflict")));
            continue;
        }
        assert_eq!(task.source, TaskSource::Trace);
        if task.id.ends_with("/first") || task.id.ends_with("/second") {
            assert!(task
                .warnings
                .iter()
                .any(|warning| warning.contains("link conflict") && warning.contains(RECORD_ID)));
        } else if task.id.ends_with("/dangling") {
            assert!(task
                .warnings
                .iter()
                .any(|warning| warning.contains("Dangling") && warning.contains(missing_id)));
        } else {
            assert!(task.warnings.is_empty(), "{}: {:?}", task.id, task.warnings);
        }
    }
}

#[test]
fn scans_a_colocated_workflow_once_using_the_task_json_status_and_dated_paths() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().join("tasks");
    let folder = trace(
        &root,
        "colocated",
        "pending",
        "2026-10-04T23:00:00Z",
        "none",
    );
    let id = RECORD_ID;
    record(fixture.path(), "2026-10-04/colocated", json!({"id": id}));
    record(fixture.path(), &format!("2026/{RECORD_ID}"), json!({}));
    write(&folder.join("raw/attachment.txt"), "raw");
    write(&folder.join("tmp/draft.txt"), "draft");
    write(&folder.join("final/result.txt"), "result");

    let scan = scan_workspace(&Workspace {
        trace_root: Some(root),
        ..Workspace::default()
    });
    assert_eq!(scan.tasks.len(), 1);
    let task = &scan.tasks[0];
    assert_eq!(task.id, id);
    assert_eq!(task.title, "Record title");
    assert_eq!(task.source, TaskSource::Linked);
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.trace_dir.as_deref(), Some(folder.as_path()));
    assert_eq!(task.workflow_dir.as_deref(), Some(folder.as_path()));
    assert_eq!(
        (task.raw_bytes, task.tmp_bytes, task.final_bytes),
        (3, 5, 6)
    );
}

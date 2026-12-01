use awm_core::{scan_workspace, task_context, TaskStatus, Workspace};
use std::fs;
use std::path::Path;

fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn dated_trace_uses_readme_metadata_and_ignores_year_directories() {
    let fixture = tempfile::tempdir().unwrap();
    let tasks = fixture.path().join("tasks");
    let trace = tasks.join("2026-10-04/report");
    let readme = "---\ndate: 2026-10-04\nstatus: pending\ntags: [team-task-review]\nworkflow_record: TASK-obsolete\nworkflow_record_id: [ignored, values]\n---\n# Review\n\n## Summary\n\nREADME summary.\n";
    write(&trace.join("README.md"), readme);
    write(
        &trace.join("task.json"),
        r#"{"id":"TASK-obsolete","title":"Other title","status":"completed","tags":["old"],"updated_at":"2026-10-05T00:00:00Z"}"#,
    );
    write(&trace.join("context.md"), "# Historical context");
    write(
        &tasks.join("2026/TASK-obsolete/task.json"),
        r#"{"id":"TASK-obsolete","status":"archived"}"#,
    );
    write(
        &tasks.join("2026/TASK-obsolete/output/report.md"),
        "ignored",
    );

    let scan = scan_workspace(&Workspace {
        trace_root: Some(tasks),
        ..Workspace::default()
    });
    assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
    assert_eq!(scan.tasks.len(), 1);
    let task = &scan.tasks[0];
    assert_eq!(task.id, "trace:2026-10-04/report");
    assert_eq!(task.trace_dir, trace);
    assert_eq!(task.title, "Review");
    assert_eq!(task.status, TaskStatus::Pending);
    assert_eq!(task.tags, ["team-task-review"]);
    assert_eq!(task.summary.as_deref(), Some("README summary."));
    assert_eq!(task.final_count, 0);
    assert!(task.warnings.is_empty(), "{:?}", task.warnings);
    assert_eq!(task_context(task).readme.as_deref(), Some(readme));
}

#[test]
fn invalid_historical_task_json_does_not_affect_trace_scanning() {
    let fixture = tempfile::tempdir().unwrap();
    let tasks = fixture.path().join("tasks");
    let trace = tasks.join("2026-10-04/report");
    write(
        &trace.join("README.md"),
        "# Review\n- **Date**: 2026-10-04\n- **Status**: completed\n- **关联工作流记录**：[Old record](../missing)\n",
    );
    write(&trace.join("task.json"), "{malformed");
    write(&tasks.join("2026/TASK-obsolete/task.json"), "{malformed");

    let scan = scan_workspace(&Workspace {
        trace_root: Some(tasks),
        ..Workspace::default()
    });
    assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
    assert_eq!(scan.tasks.len(), 1);
    assert_eq!(scan.tasks[0].status, TaskStatus::Completed);
    assert!(
        scan.tasks[0].warnings.is_empty(),
        "{:?}",
        scan.tasks[0].warnings
    );
}

use crate::{workspace_stats, TaskSource, TaskStatus, TaskSummary, Workspace};
use serde_json::json;

fn task(source: TaskSource, status: TaskStatus, bytes: (u64, u64, u64)) -> TaskSummary {
    TaskSummary {
        id: String::new(),
        title: String::new(),
        date: "2026-10-04".into(),
        created_at: None,
        updated_at: None,
        status,
        source,
        workflow_type: None,
        workflow_record_id: None,
        workflow_reference: None,
        summary: None,
        tags: Vec::new(),
        trace_dir: None,
        workflow_dir: None,
        final_count: 1,
        raw_bytes: bytes.1,
        tmp_bytes: bytes.2,
        final_bytes: bytes.0,
        warnings: Vec::new(),
    }
}

#[test]
fn aggregates_task_sources_statuses_and_artifact_bytes() {
    use TaskSource::{Linked, Trace, Workflow};
    use TaskStatus::{Archived, Blocked, Completed, InProgress, Pending, Unknown};

    let tasks = [
        task(Trace, Pending, (2, 3, 5)),
        task(Trace, InProgress, (7, 11, 13)),
        task(Trace, Blocked, (17, 19, 23)),
        task(Workflow, Completed, (1, 2, 3)),
        task(Workflow, Archived, (4, 5, 6)),
        task(Linked, Unknown("stalled".into()), (8, 9, 10)),
        task(Trace, Unknown("custom".into()), (0, 0, 0)),
    ];
    let result = workspace_stats(&Workspace::default(), &tasks);

    assert_eq!(
        serde_json::to_value(result.stats).unwrap(),
        json!({
            "total_tasks": 7,
            "untagged_tasks": 7,
            "by_tag": [],
            "by_source": {"trace": 4, "workflow": 2, "linked": 1},
            "by_status": {
                "pending": 1, "in_progress": 1, "blocked": 1,
                "completed": 1, "archived": 1, "unknown": 2
            },
            "task_bytes": {"final_bytes": 39, "raw_bytes": 49, "tmp_bytes": 60},
            "global_scratch": {"cache_bytes": 0, "tmp_bytes": 0}
        })
    );
    assert!(result.warnings.is_empty());
}

#[test]
fn measures_reclaimable_global_cache_and_tmp_separately_from_task_bytes() {
    let fixture = tempfile::tempdir().unwrap();
    for (path, contents) in [
        ("cache/first", b"abc".as_slice()),
        ("cache/nested/second", b"de".as_slice()),
        ("tmp/current", b"scratch".as_slice()),
        ("config/ignored", b"other".as_slice()),
        ("cache/README.MD", b"protected".as_slice()),
        ("tmp/Output/keep.txt", b"protected".as_slice()),
    ] {
        let path = fixture.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }
    let workspace = Workspace {
        trace_root: Some(fixture.path().join("tasks")),
        ..Workspace::default()
    };

    let result = workspace_stats(&workspace, []);
    assert_eq!(result.stats.total_tasks, 0);
    assert_eq!(result.stats.task_bytes.tmp_bytes, 0);
    assert_eq!(result.stats.global_scratch.cache_bytes, 5);
    assert_eq!(result.stats.global_scratch.tmp_bytes, 7);
    assert!(result.warnings.is_empty());
}

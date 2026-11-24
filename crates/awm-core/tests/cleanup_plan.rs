use awm_core::{cleanup_plan, CleanupOptions, CleanupSafety, Workspace};
use std::fs;
use std::path::{Path, PathBuf};

fn write(root: &Path, relative: &str, contents: &str) -> PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, contents).unwrap();
    path
}

#[test]
fn default_plan_lists_only_finished_task_and_global_scratch_files() {
    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("trace");
    let data_root = fixture.path().join("data");
    for (name, status) in [
        ("completed", "completed"),
        ("archived", "archived"),
        ("pending", "pending"),
        ("running", "in_progress"),
        ("blocked", "blocked"),
        ("unknown", "unrecognized"),
    ] {
        let task = trace_root.join("2026-10-04").join(name);
        write(
            &task,
            "README.md",
            &format!("# {name}\n- **Date**: 2026-10-04\n- **Status**: {status}\n"),
        );
        write(&task, "tmp/draft.txt", "draft");
    }
    let cache = write(&data_root, "cache/download", "zip");
    let tmp = write(&data_root, "tmp/staging", "a");
    let workspace = Workspace {
        trace_root: Some(trace_root.clone()),
        data_root: Some(data_root),
        ..Workspace::default()
    };

    let plan = cleanup_plan(&workspace, &CleanupOptions::default());
    let entries: Vec<_> = plan
        .candidates
        .iter()
        .map(|entry| (entry.path.clone(), entry.bytes, entry.safety_level))
        .collect();
    assert_eq!(
        entries,
        [
            (cache, 3, CleanupSafety::Safe),
            (tmp, 1, CleanupSafety::Safe),
            (
                trace_root.join("2026-10-04/archived/tmp/draft.txt"),
                5,
                CleanupSafety::Safe
            ),
            (
                trace_root.join("2026-10-04/completed/tmp/draft.txt"),
                5,
                CleanupSafety::Safe
            ),
        ]
    );
    assert_eq!(plan.total_reclaimable_bytes, 14);
}

#[test]
fn excludes_protected_names_and_paths_outside_the_whitelist() {
    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("trace");
    let trace = trace_root.join("2026-10-04/complete");
    let data_root = fixture.path().join("data");
    let id = "TASK-20261004-080000-123456abcdef";
    let workflow = data_root.join("tasks/2026").join(id);
    write(
        &trace,
        "README.md",
        "# Done\n- **Date**: 2026-10-04\n- **Status**: completed\n",
    );
    write(
        &workflow,
        "task.json",
        &format!(r#"{{"id":"{id}","status":"completed"}}"#),
    );
    for (root, parent) in [
        (&trace, "tmp"),
        (&workflow, "runs/latest/scratch"),
        (&data_root, "cache/nested"),
        (&data_root, "tmp"),
    ] {
        for protected in [
            "README.md",
            "raw/input.txt",
            "final/report.txt",
            "task.json",
            "context.md",
            "references.json",
            "input/input.txt",
            "evidence/evidence.txt",
            "output/output.txt",
            "Output/uppercase.txt",
        ] {
            write(root, &format!("{parent}/{protected}"), "keep");
        }
    }
    for (root, archive) in [
        (&trace, "raw/archive/tmp/file.txt"),
        (&trace, "runs/latest/scratch/other-side.txt"),
        (&workflow, "tmp/other-side.txt"),
        (&workflow, "runs/raw/scratch/file.txt"),
        (&workflow, "runs/latest/logs/scratch/file.txt"),
        (&data_root, "archives/tmp/file.txt"),
    ] {
        write(root, archive, "keep");
    }
    let expected = [
        write(&data_root, "cache/nested/retry", "zip"),
        write(&workflow, "runs/latest/scratch/nested/draft", "draft"),
        write(&trace, "tmp/nested/progress", "partial"),
    ];
    let workspace = Workspace {
        trace_root: Some(trace_root),
        data_root: Some(data_root),
        ..Workspace::default()
    };

    let plan = cleanup_plan(&workspace, &CleanupOptions::default());
    assert_eq!(
        plan.candidates
            .into_iter()
            .map(|entry| entry.path)
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(plan.total_reclaimable_bytes, 15);
}

#[test]
fn filters_by_task_month_and_file_size_while_retaining_undated_global_scratch() {
    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("trace");
    let data_root = fixture.path().join("data");
    let earlier = trace_root.join("2026-09-08/archived");
    let current = trace_root.join("2026-10-04/pending");
    for (task, date, status) in [
        (&earlier, "2026-09-08", "archived"),
        (&current, "2026-10-04", "pending"),
    ] {
        write(
            task,
            "README.md",
            &format!("# Test\n- **Date**: {date}\n- **Status**: {status}\n"),
        );
        write(task, "tmp/small", "tiny");
        write(task, "tmp/large", "larger");
    }
    let cache = write(&data_root, "cache/download", "12345");
    let workspace = Workspace {
        trace_root: Some(trace_root),
        data_root: Some(data_root),
        ..Workspace::default()
    };

    let plan = cleanup_plan(
        &workspace,
        &CleanupOptions {
            month: Some("2026-10".parse().unwrap()),
            min_bytes: 5,
            include_risky: true,
        },
    );
    assert_eq!(plan.total_reclaimable_bytes, 11);
    assert_eq!(plan.candidates.len(), 2);
    assert_eq!(plan.candidates[0].path, cache);
    assert_eq!(plan.candidates[0].safety_level, CleanupSafety::Safe);
    assert_eq!(plan.candidates[1].path, current.join("tmp/large"));
    assert_eq!(
        plan.candidates[1].safety_level,
        CleanupSafety::ReviewRequired
    );
    assert!(plan.candidates[1]
        .reason
        .as_deref()
        .unwrap()
        .contains("pending"));
}

#[test]
fn task_inventory_classification_uses_linked_status_and_excludes_protected_paths() {
    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("trace");
    let trace = trace_root.join("2026-10-04/example");
    let data_root = fixture.path().join("data");
    let id = "TASK-20261004-080000-123456abcdef";
    let workflow = data_root.join("tasks/2026").join(id);
    write(&trace, "README.md", &format!("# Linked\n- **Date**: 2026-10-04\n- **Status**: completed\n- **Workflow Record**: {id}\n"));
    write(
        &workflow,
        "task.json",
        &format!(r#"{{"id":"{id}","status":"blocked"}}"#),
    );
    let draft = write(&trace, "tmp/draft.txt", "draft");
    let stage = write(&workflow, "runs/latest/scratch/stage.txt", "stage");
    let protected = write(&workflow, "runs/latest/scratch/raw/input.txt", "keep");
    let protected_run = write(&workflow, "runs/RAW/scratch/work.txt", "keep");
    let protected_trace = write(&trace, "tmp/nested/README.MD", "keep");
    let outside = write(&workflow, "runs/latest/notes.txt", "keep");
    let workspace = Workspace {
        trace_root: Some(trace_root),
        data_root: Some(data_root),
        ..Workspace::default()
    };
    let scan = awm_core::scan_workspace(&workspace);
    assert_eq!(scan.tasks.len(), 1);
    let task = &scan.tasks[0];
    assert_eq!(
        task.cleanup_safety(&draft),
        Some(CleanupSafety::ReviewRequired)
    );
    assert_eq!(
        task.cleanup_safety(&stage),
        Some(CleanupSafety::ReviewRequired)
    );
    assert_eq!(task.tmp_bytes, 10);
    assert_eq!(awm_core::task_inventory(task).temporary_artifacts.len(), 5);
    assert_eq!(task.cleanup_safety(&protected), None);
    assert_eq!(task.cleanup_safety(&protected_run), None);
    assert_eq!(task.cleanup_safety(&protected_trace), None);
    assert_eq!(task.cleanup_safety(&outside), None);
    assert_eq!(
        task.cleanup_safety(&trace.join("tmp/../raw/input.txt")),
        None
    );

    assert!(cleanup_plan(&workspace, &CleanupOptions::default())
        .candidates
        .is_empty());
    let plan = cleanup_plan(
        &workspace,
        &CleanupOptions {
            include_risky: true,
            ..CleanupOptions::default()
        },
    );
    assert_eq!(
        plan.candidates
            .iter()
            .map(|entry| (&entry.path, entry.safety_level, entry.task_id.as_deref()))
            .collect::<Vec<_>>(),
        [
            (&stage, CleanupSafety::ReviewRequired, Some(id)),
            (&draft, CleanupSafety::ReviewRequired, Some(id))
        ]
    );
}

#[cfg(unix)]
#[test]
fn does_not_follow_symlinks_in_scratch_or_at_discovered_directory_boundaries() {
    use std::os::unix::fs::symlink;

    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("trace");
    let trace = trace_root.join("2026-10-04/completed");
    let outside = fixture.path().join("outside");
    let data_root = fixture.path().join("data");
    let id = "TASK-20261004-080000-123456abcdef";
    let workflow = data_root.join("tasks/2026").join(id);
    for root in [&trace, &outside] {
        write(
            root,
            "README.md",
            "# Done\n- **Date**: 2026-10-04\n- **Status**: completed\n",
        );
    }
    write(
        &workflow,
        "task.json",
        &format!(r#"{{"id":"{id}","status":"completed"}}"#),
    );
    let external = write(&outside, "tmp/file", "keep");
    write(&outside, "runs/run/scratch/file", "keep");
    let allowed = write(&trace, "tmp/local", "keep");
    symlink(&external, trace.join("tmp/linked-file")).unwrap();
    symlink(outside.join("tmp"), trace.join("tmp/linked-directory")).unwrap();
    symlink(&outside, trace_root.join("2026-10-04/linked-task")).unwrap();
    symlink(outside.join("tmp"), data_root.join("cache")).unwrap();
    let runs = workflow.join("runs");
    fs::create_dir_all(runs.join("real-run")).unwrap();
    symlink(outside.join("runs/run"), runs.join("linked-run")).unwrap();
    symlink(outside.join("tmp"), runs.join("real-run/scratch")).unwrap();

    let data_alias = fixture.path().join("data-alias");
    write(&data_root, "tmp/global", "keep");
    symlink(&data_root, &data_alias).unwrap();
    let workspace = Workspace {
        trace_root: Some(trace_root),
        data_root: Some(data_root.clone()),
        ..Workspace::default()
    };

    let plan = cleanup_plan(&workspace, &CleanupOptions::default());
    assert_eq!(
        plan.candidates
            .into_iter()
            .map(|entry| entry.path)
            .collect::<Vec<_>>(),
        [data_root.join("tmp/global"), allowed]
    );
    let alias_only = Workspace {
        data_root: Some(data_alias),
        ..Workspace::default()
    };
    assert!(cleanup_plan(&alias_only, &CleanupOptions::default())
        .candidates
        .is_empty());
    assert_eq!(fs::read(&external).unwrap(), b"keep");
}

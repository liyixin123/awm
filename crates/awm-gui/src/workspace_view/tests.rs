use std::{fs, path::Path};

use super::{load_workspace, Shell, WorkspaceOptions};

#[test]
fn loading_distinguishes_an_empty_workspace_from_an_empty_current_month() {
    let fixture = tempfile::tempdir().unwrap();
    let options = workspace_options(fixture.path());
    let mut shell = Shell::new("2026-11".parse().unwrap());

    reload(&mut shell, &options);
    assert!(!shell.has_tasks());
    assert!(!shell.offer_all_tasks());

    write_file(
        fixture.path(),
        "workspace/tasks/2026-10-31/older/README.md",
        "# Older Task\n- **Date**: 2026-10-31\n- **Status**: pending\n",
    );
    reload(&mut shell, &options);

    assert!(shell.has_tasks());
    assert_eq!(shell.task_count(), 0);
    assert!(shell.offer_all_tasks());
    shell.update_filter(|filter| filter.month = None);
    assert_eq!(shell.task_count(), 1);
    assert_eq!(shell.visible_task(0).unwrap().title, "Older Task");
}

#[test]
fn reloading_workspace_keeps_filters_and_updates_the_selected_task() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let options = workspace_options(root);
    let mut shell = Shell::new("2026-11".parse().unwrap());
    let readme = "workspace/tasks/2026-11-23/review/README.md";
    write_file(
        root,
        readme,
        "# Review draft\n- **Date**: 2026-11-23\n- **Status**: pending\n",
    );

    reload(&mut shell, &options);
    assert_eq!(shell.task_count(), 1);
    shell.update_filter(|filter| filter.query = Some("Review".into()));
    shell.select("trace:2026-11-23/review");
    assert_eq!(shell.selected().unwrap().title, "Review draft");

    write_file(
        root,
        readme,
        "# Review complete\n- **Date**: 2026-11-23\n- **Status**: completed\n",
    );
    let workflow_id = "TASK-20261124-090000-a12345fedcba";
    write_file(
        root,
        &format!("data/tasks/2026/{workflow_id}/task.json"),
        &format!(r#"{{"id":"{workflow_id}","title":"Release notes","status":"pending"}}"#),
    );
    reload(&mut shell, &options);

    assert_eq!(shell.task_count(), 1);
    assert_eq!(shell.selected().unwrap().title, "Review complete");
    shell.update_filter(|filter| filter.query = None);
    assert_eq!(shell.task_count(), 2);
    assert_eq!(shell.visible_task(0).unwrap().id, workflow_id);
    assert_eq!(shell.selected().unwrap().id, "trace:2026-11-23/review");
}

#[test]
fn reclaimable_total_counts_only_safe_files_from_visible_tasks() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let options = workspace_options(root);
    let mut shell = Shell::new("2026-11".parse().unwrap());
    for (date, name, status) in [
        ("2026-11-23", "finished", "completed"),
        ("2026-11-23", "pending", "pending"),
        ("2026-10-31", "older", "archived"),
    ] {
        let task = root.join("workspace/tasks").join(date).join(name);
        write_file(
            &task,
            "README.md",
            &format!("# {name}\n- **Date**: {date}\n- **Status**: {status}\n"),
        );
        write_file(&task, "tmp/draft.txt", "draft");
    }
    write_file(root, "data/cache/download", "global cache");

    reload(&mut shell, &options);
    assert_eq!(shell.task_count(), 2);
    assert_eq!(shell.reclaimable_bytes(), 5);
    shell.update_filter(|filter| filter.month = None);
    assert_eq!(shell.task_count(), 3);
    assert_eq!(shell.reclaimable_bytes(), 10);
    shell.update_filter(|filter| filter.query = Some("pending".into()));
    assert_eq!(shell.task_count(), 1);
    assert_eq!(shell.reclaimable_bytes(), 0);
    assert!(root
        .join("workspace/tasks/2026-11-23/finished/tmp/draft.txt")
        .is_file());
}

#[test]
fn invalid_trace_repository_is_reported_as_a_load_error() {
    let fixture = tempfile::tempdir().unwrap();
    let mut options = workspace_options(fixture.path());
    let missing = fixture.path().join("missing");
    options.workspace = Some(missing.clone());

    let error = load_workspace(&options).err().expect("expected load error");
    assert_eq!(error.code, "invalid_path");
    assert_eq!(error.path.as_deref(), Some(missing.as_path()));
}

fn workspace_options(root: &Path) -> WorkspaceOptions {
    let workspace = root.join("workspace");
    let data_root = root.join("data");
    fs::create_dir_all(workspace.join("tasks")).unwrap();
    fs::create_dir_all(data_root.join("tasks")).unwrap();
    WorkspaceOptions {
        workspace: Some(workspace),
        data_root: Some(data_root),
        config: None,
    }
}

fn reload(shell: &mut Shell, options: &WorkspaceOptions) {
    let snapshot = load_workspace(options).unwrap();
    shell.replace_scan(snapshot.scan, snapshot.reclaimable_by_task);
}

fn write_file(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

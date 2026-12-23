use awm_core::{
    cleanup_plan, execute_cleanup_batch_with, execute_cleanup_with, scan_workspace,
    task_cleanup_plan, task_reclaimable_bytes, workspace_cleanup_plan, CleanupCandidate,
    CleanupItemStatus, CleanupOptions, CleanupProgress, CleanupSafety, Workspace,
};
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
    let trace_root = fixture.path().join("tasks");
    let repo = fixture.path().to_owned();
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
    let cache = write(&repo, "cache/download", "zip");
    let tmp = write(&repo, "tmp/staging", "a");
    let workspace = Workspace {
        trace_root: Some(trace_root.clone()),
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
            (tmp, 1, CleanupSafety::Safe),
        ]
    );
    assert_eq!(plan.total_reclaimable_bytes, 14);
}

#[test]
fn excludes_protected_names_and_paths_outside_the_whitelist() {
    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("tasks");
    let trace = trace_root.join("2026-10-04/complete");
    let repo = fixture.path().to_owned();
    write(
        &trace,
        "README.md",
        "# Done\n- **Date**: 2026-10-04\n- **Status**: completed\n",
    );
    for (root, parent) in [
        (&trace, "tmp"),
        (&trace, "runs/latest/scratch"),
        (&repo, "cache/nested"),
        (&repo, "tmp"),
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
        (&trace, "runs/.hidden/scratch/file.txt"),
        (&trace, "runs/raw/scratch/file.txt"),
        (&trace, "runs/latest/logs/scratch/file.txt"),
        (&repo, "archives/tmp/file.txt"),
    ] {
        write(root, archive, "keep");
    }
    let expected = [
        write(&repo, "cache/nested/retry", "zip"),
        write(&trace, "runs/latest/scratch/nested/draft", "draft"),
        write(&trace, "tmp/nested/progress", "partial"),
    ];
    let workspace = Workspace {
        trace_root: Some(trace_root),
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
    let trace_root = fixture.path().join("tasks");
    let repo = fixture.path().to_owned();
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
    let cache = write(&repo, "cache/download", "12345");
    let workspace = Workspace {
        trace_root: Some(trace_root),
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
fn task_inventory_classification_uses_readme_status_and_excludes_protected_paths() {
    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("tasks");
    let trace = trace_root.join("2026-10-04/example");
    let id = "trace:2026-10-04/example";
    write(
        &trace,
        "README.md",
        "# Example\n- **Date**: 2026-10-04\n- **Status**: blocked\n",
    );
    let draft = write(&trace, "tmp/draft.txt", "draft");
    let stage = write(&trace, "runs/latest/scratch/stage.txt", "stage");
    let protected = write(&trace, "runs/latest/scratch/raw/input.txt", "keep");
    let protected_run = write(&trace, "runs/RAW/scratch/work.txt", "keep");
    let protected_trace = write(&trace, "tmp/nested/README.MD", "keep");
    let outside = write(&trace, "runs/latest/notes.txt", "keep");
    let workspace = Workspace {
        trace_root: Some(trace_root),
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
    let trace_root = fixture.path().join("tasks");
    let trace = trace_root.join("2026-10-04/completed");
    let outside = fixture.path().join("outside");
    let repo = fixture.path().to_owned();
    for root in [&trace, &outside] {
        write(
            root,
            "README.md",
            "# Done\n- **Date**: 2026-10-04\n- **Status**: completed\n",
        );
    }
    let external = write(&outside, "tmp/file", "keep");
    write(&outside, "runs/run/scratch/file", "keep");
    let allowed = write(&trace, "tmp/local", "keep");
    symlink(&external, trace.join("tmp/linked-file")).unwrap();
    symlink(outside.join("tmp"), trace.join("tmp/linked-directory")).unwrap();
    symlink(&outside, trace_root.join("2026-10-04/linked-task")).unwrap();
    symlink(outside.join("tmp"), repo.join("cache")).unwrap();
    let runs = trace.join("runs");
    fs::create_dir_all(runs.join("real-run")).unwrap();
    symlink(outside.join("runs/run"), runs.join("linked-run")).unwrap();
    symlink(outside.join("tmp"), runs.join("real-run/scratch")).unwrap();

    let data_alias = fixture.path().join("data-alias");
    write(&repo, "tmp/global", "keep");
    symlink(&repo, &data_alias).unwrap();
    let workspace = Workspace {
        trace_root: Some(trace_root),
        ..Workspace::default()
    };

    let plan = cleanup_plan(&workspace, &CleanupOptions::default());
    // `cleanup.rs` sorts candidates by `a.path.cmp(&b.path)`; `tasks/...` sorts
    // before `tmp/...`, so the scratch file inside the Task comes first.
    assert_eq!(
        plan.candidates
            .into_iter()
            .map(|entry| entry.path)
            .collect::<Vec<_>>(),
        [allowed, repo.join("tmp/global")]
    );
    let alias_only = Workspace {
        trace_root: Some(data_alias.join("tasks")),
        ..Workspace::default()
    };
    assert!(cleanup_plan(&alias_only, &CleanupOptions::default())
        .candidates
        .is_empty());
    assert_eq!(fs::read(&external).unwrap(), b"keep");
}

#[test]
fn execute_cleanup_handles_removed_skipped_failed_and_reclaimed_bytes() {
    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("tasks");
    let repo = fixture.path().to_owned();
    let done = trace_root.join("2026-10-04/done");
    let wip = trace_root.join("2026-10-04/wip");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-10-04\n- **Status**: completed\n",
    );
    write(
        &wip,
        "README.md",
        "# Wip\n- **Date**: 2026-10-04\n- **Status**: in_progress\n",
    );
    let done_file = write(&done, "tmp/done.tmp", "12345");
    let wip_file = write(&wip, "tmp/wip.tmp", "1234");
    let gone_file = write(&repo, "cache/gone.tmp", "123456");
    let fail_file = write(&repo, "tmp/fail.tmp", "123");
    let workspace = Workspace {
        trace_root: Some(trace_root),
        ..Workspace::default()
    };

    let plan = cleanup_plan(
        &workspace,
        &CleanupOptions {
            include_risky: true,
            ..CleanupOptions::default()
        },
    );
    assert_eq!(plan.candidates.len(), 4);
    // Simulate a file disappearing between planning and execution.
    fs::remove_file(&gone_file).unwrap();

    let trash_dir = fixture.path().join("trash");
    fs::create_dir_all(&trash_dir).unwrap();
    let result = execute_cleanup_with(&workspace, &plan.candidates, |path| {
        if path == fail_file {
            return Err("trash unavailable".into());
        }
        fs::rename(path, trash_dir.join(path.file_name().unwrap()))
            .map_err(|error| error.to_string())
    });

    assert_eq!(result.removed_count, 2);
    assert_eq!(result.skipped_count, 1);
    assert_eq!(result.failed_count, 1);
    assert_eq!(result.reclaimed_bytes, 9);
    assert!(!done_file.exists());
    assert!(!wip_file.exists());
    assert!(trash_dir.join("done.tmp").exists());
    assert!(trash_dir.join("wip.tmp").exists());
    assert!(fail_file.exists());

    let by_path = |target: &Path| {
        result
            .items
            .iter()
            .find(|item| item.path == target)
            .unwrap()
    };
    assert_eq!(by_path(&done_file).status, CleanupItemStatus::Removed);
    assert_eq!(by_path(&done_file).safety_level, CleanupSafety::Safe);
    assert_eq!(by_path(&wip_file).status, CleanupItemStatus::Removed);
    assert_eq!(
        by_path(&wip_file).safety_level,
        CleanupSafety::ReviewRequired
    );
    assert_eq!(by_path(&gone_file).status, CleanupItemStatus::Skipped);
    assert_eq!(by_path(&fail_file).status, CleanupItemStatus::Failed);
    assert_eq!(
        by_path(&fail_file).error.as_deref(),
        Some("trash unavailable")
    );

    let json = serde_json::to_value(&result).unwrap();
    assert_eq!(json["removed_count"], 2);
    assert_eq!(json["skipped_count"], 1);
    assert_eq!(json["failed_count"], 1);
    assert_eq!(json["reclaimed_bytes"], 9);
}

#[test]
fn execute_cleanup_rejects_outside_protected_traversal_and_downgraded_tasks() {
    let fixture = tempfile::tempdir().unwrap();
    let trace_root = fixture.path().join("tasks");
    let repo = fixture.path().join("repo");
    let task = repo.join("tasks/2026-10-04/task");
    write(
        &task,
        "README.md",
        "# Task\n- **Date**: 2026-10-04\n- **Status**: completed\n",
    );
    let outside = write(fixture.path(), "outside/secret.txt", "keep");
    let protected = write(&task, "tmp/README.md", "keep");
    let traversal = repo.join("tmp/../outside/secret.txt");
    let status_changed = write(&task, "tmp/changed.tmp", "keep");
    let _ = trace_root;

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    // Change status to in_progress after planning a Safe candidate.
    write(
        &task,
        "README.md",
        "# Task\n- **Date**: 2026-10-04\n- **Status**: in_progress\n",
    );

    let candidates = vec![
        CleanupCandidate {
            path: outside.clone(),
            bytes: 4,
            safety_level: CleanupSafety::Safe,
            task_id: None,
            reason: None,
        },
        CleanupCandidate {
            path: protected.clone(),
            bytes: 4,
            safety_level: CleanupSafety::Safe,
            task_id: Some("trace:2026-10-04/task".into()),
            reason: None,
        },
        CleanupCandidate {
            path: traversal,
            bytes: 4,
            safety_level: CleanupSafety::Safe,
            task_id: None,
            reason: None,
        },
        CleanupCandidate {
            path: status_changed.clone(),
            bytes: 4,
            safety_level: CleanupSafety::Safe,
            task_id: Some("trace:2026-10-04/task".into()),
            reason: None,
        },
        CleanupCandidate {
            path: repo.join("tasks/2026-10-04/missing/tmp/x.tmp"),
            bytes: 4,
            safety_level: CleanupSafety::Safe,
            task_id: Some("trace:2026-10-04/missing".into()),
            reason: None,
        },
    ];

    let mut trash_called = false;
    let result = execute_cleanup_with(&workspace, &candidates, |_| {
        trash_called = true;
        Ok(())
    });
    assert!(!trash_called);
    assert_eq!(result.removed_count, 0);
    assert_eq!(result.skipped_count, 0);
    assert_eq!(result.failed_count, 5);
    assert_eq!(result.reclaimed_bytes, 0);
    assert!(outside.exists());
    assert!(protected.exists());
    assert!(status_changed.exists());
}

#[cfg(unix)]
#[test]
fn execute_cleanup_refuses_symlinks() {
    use std::os::unix::fs::symlink;

    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    fs::create_dir_all(repo.join("tasks")).unwrap();
    fs::create_dir_all(repo.join("tmp")).unwrap();
    let external = write(fixture.path(), "outside/data.txt", "keep");
    let link = repo.join("tmp/link.txt");
    symlink(&external, &link).unwrap();
    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };

    let mut trash_called = false;
    let result = execute_cleanup_with(
        &workspace,
        &[CleanupCandidate {
            path: link.clone(),
            bytes: 4,
            safety_level: CleanupSafety::Safe,
            task_id: None,
            reason: None,
        }],
        |_| {
            trash_called = true;
            Ok(())
        },
    );
    assert!(!trash_called);
    assert_eq!(result.failed_count, 1);
    assert!(external.exists());
    assert!(link.symlink_metadata().is_ok());
}

#[cfg(windows)]
#[test]
fn execute_cleanup_refuses_junctions() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    fs::create_dir_all(repo.join("tasks")).unwrap();
    fs::create_dir_all(repo.join("tmp")).unwrap();
    let external_dir = fixture.path().join("outside");
    let external = write(&external_dir, "data.txt", "keep");
    let junction = repo.join("tmp/junc");
    let output = Command::new("cmd")
        .raw_arg(format!(
            "/C mklink /J \"{}\" \"{}\"",
            junction.display(),
            external_dir.display()
        ))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "mklink /J failed: {:?}",
        String::from_utf8_lossy(&output.stderr)
    );

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    let mut trash_called = false;
    let result = execute_cleanup_with(
        &workspace,
        &[CleanupCandidate {
            path: junction.join("data.txt"),
            bytes: 4,
            safety_level: CleanupSafety::Safe,
            task_id: None,
            reason: None,
        }],
        |_| {
            trash_called = true;
            Ok(())
        },
    );
    let _ = fs::remove_dir(&junction);
    assert!(!trash_called);
    assert_eq!(result.failed_count, 1);
    assert!(external.exists());
}

#[test]
fn workspace_cleanup_plan_combines_global_scratch_with_supplied_tasks() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let cache = write(&repo, "cache/item.bin", "123456");
    let global_tmp = write(&repo, "tmp/global.tmp", "12");
    write(&repo, "cache/README.md", "protected");

    let done = repo.join("tasks/2026-11-01/done");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-11-01\n- **Status**: completed\n",
    );
    let done_tmp = write(&done, "tmp/done.tmp", "123");

    let active = repo.join("tasks/2026-11-02/active");
    write(
        &active,
        "README.md",
        "# Active\n- **Date**: 2026-11-02\n- **Status**: in_progress\n",
    );
    let active_run = write(&active, "runs/01/scratch/wip.tmp", "1234");

    let omitted = repo.join("tasks/2026-10-01/omitted");
    write(
        &omitted,
        "README.md",
        "# Omitted\n- **Date**: 2026-10-01\n- **Status**: completed\n",
    );
    write(&omitted, "tmp/old.tmp", "123456789");

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    let scan = scan_workspace(&workspace);
    let visible: Vec<_> = scan
        .tasks
        .iter()
        .filter(|task| task.date.starts_with("2026-11"))
        .collect();

    let plan = workspace_cleanup_plan(
        &workspace,
        visible,
        &CleanupOptions {
            month: None,
            min_bytes: 0,
            include_risky: true,
        },
    );

    let summary: Vec<(&Path, u64, CleanupSafety, Option<&str>)> = plan
        .candidates
        .iter()
        .map(|candidate| {
            (
                candidate.path.as_path(),
                candidate.bytes,
                candidate.safety_level,
                candidate.task_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (cache.as_path(), 6, CleanupSafety::Safe, None),
            (
                done_tmp.as_path(),
                3,
                CleanupSafety::Safe,
                Some("trace:2026-11-01/done")
            ),
            (
                active_run.as_path(),
                4,
                CleanupSafety::ReviewRequired,
                Some("trace:2026-11-02/active")
            ),
            (global_tmp.as_path(), 2, CleanupSafety::Safe, None),
        ]
    );
    assert_eq!(plan.total_reclaimable_bytes, 15);
}

#[test]
fn batch_cleanup_coalesces_clean_subdirectories_and_keeps_scratch_roots() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let done = repo.join("tasks/2026-12-01/done");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-12-01\n- **Status**: completed\n",
    );
    write(&done, "tmp/bundle/nested/a.tmp", "12345");
    write(&done, "tmp/bundle/b.tmp", "123");
    write(&done, "tmp/root_leaf.tmp", "12");
    write(&done, "runs/r1/scratch/stage/step.bin", "123456");
    write(&repo, "cache/dl/part1.bin", "1234");
    write(&repo, "cache/dl/part2.bin", "12345");

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    let plan = cleanup_plan(&workspace, &CleanupOptions::default());
    assert_eq!(plan.candidates.len(), 6);

    let trash_dir = fixture.path().join("trash");
    fs::create_dir_all(&trash_dir).unwrap();
    let mut batch_calls: Vec<Vec<PathBuf>> = Vec::new();
    let mut single_calls: Vec<PathBuf> = Vec::new();
    let mut progress: Vec<CleanupProgress> = Vec::new();

    let result = execute_cleanup_batch_with(
        &workspace,
        &plan.candidates,
        |paths| {
            batch_calls.push(paths.iter().map(|p| p.to_path_buf()).collect());
            for (idx, path) in paths.iter().enumerate() {
                let name = format!(
                    "batch_{}_{}",
                    batch_calls.len(),
                    path.file_name().unwrap().to_string_lossy()
                );
                fs::rename(path, trash_dir.join(format!("{idx}_{name}")))
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        },
        |path| {
            single_calls.push(path.to_path_buf());
            Ok(())
        },
        |p| progress.push(p),
    );

    assert_eq!(result.removed_count, 6);
    assert_eq!(result.skipped_count, 0);
    assert_eq!(result.failed_count, 0);
    assert_eq!(result.reclaimed_bytes, 25);
    assert!(single_calls.is_empty());
    assert_eq!(batch_calls.len(), 1);
    let moved = &batch_calls[0];
    assert_eq!(moved.len(), 4);
    assert!(moved.contains(&repo.join("cache/dl")));
    assert!(moved.contains(&done.join("runs/r1/scratch/stage")));
    assert!(moved.contains(&done.join("tmp/bundle")));
    assert!(moved.contains(&done.join("tmp/root_leaf.tmp")));

    // Scratch roots stay intact, while nested coalesced directories leave no empty skeleton.
    assert!(repo.join("cache").is_dir());
    assert!(!repo.join("cache/dl").exists());
    assert!(done.join("tmp").is_dir());
    assert!(!done.join("tmp/bundle").exists());
    assert!(done.join("runs/r1/scratch").is_dir());
    assert!(!done.join("runs/r1/scratch/stage").exists());

    let last = progress.last().copied().unwrap();
    assert_eq!(
        last,
        CleanupProgress {
            completed: 6,
            total: 6,
            reclaimed_bytes: 25,
        }
    );
}

#[test]
fn batch_cleanup_declines_coalescing_for_unselected_and_protected_entries() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let done = repo.join("tasks/2026-12-02/done");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-12-02\n- **Status**: completed\n",
    );
    let keep = write(&done, "tmp/partial/keep.tmp", "keep");
    let sel_partial = write(&done, "tmp/partial/del.tmp", "123");
    let sel_clean_sub = write(&done, "tmp/partial/clean_sub/x.tmp", "1234");
    // Empty protected directory inside a wholly selected directory must refuse coalescing.
    let sel_with_empty_raw = write(&done, "tmp/protected_empty/a.tmp", "12");
    fs::create_dir_all(done.join("tmp/protected_empty/RAW")).unwrap();
    // Newly created unselected file after planning must also refuse coalescing.
    let sel_stale_dir = write(&done, "tmp/stale/a.tmp", "12345");

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    let mut plan = cleanup_plan(&workspace, &CleanupOptions::default());
    plan.candidates.retain(|c| c.path != keep);
    write(&done, "tmp/stale/new_unselected.tmp", "stay");

    let seen_targets = std::cell::RefCell::new(Vec::<PathBuf>::new());
    let result = execute_cleanup_batch_with(
        &workspace,
        &plan.candidates,
        |paths| {
            seen_targets
                .borrow_mut()
                .extend(paths.iter().map(|p| p.to_path_buf()));
            Ok(())
        },
        |path| {
            seen_targets.borrow_mut().push(path.to_path_buf());
            Ok(())
        },
        |_| {},
    );
    let seen_targets = seen_targets.into_inner();

    assert_eq!(result.removed_count, 4);
    assert_eq!(result.failed_count, 0);
    // Clean nested child coalesces; dirty/protected/stale parents fall back to leaf files.
    assert!(seen_targets.contains(&done.join("tmp/partial/clean_sub")));
    assert!(seen_targets.contains(&sel_partial));
    assert!(seen_targets.contains(&sel_with_empty_raw));
    assert!(seen_targets.contains(&sel_stale_dir));
    assert!(!seen_targets.contains(&done.join("tmp/partial")));
    assert!(!seen_targets.contains(&done.join("tmp/protected_empty")));
    assert!(!seen_targets.contains(&done.join("tmp/stale")));
    assert!(!seen_targets.contains(&sel_clean_sub));
    assert!(keep.exists());
    assert!(done.join("tmp/protected_empty/RAW").is_dir());
    assert!(done.join("tmp/stale/new_unselected.tmp").exists());
}

#[test]
fn batch_cleanup_falls_back_to_single_and_unpacks_failed_coalesced_directory() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let done = repo.join("tasks/2026-12-03/done");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-12-03\n- **Status**: completed\n",
    );
    let ok_in_dir = write(&done, "tmp/bundle/ok.tmp", "1234");
    let locked_in_dir = write(&done, "tmp/bundle/locked.tmp", "12345");
    let sibling = write(&done, "tmp/sibling.tmp", "12");

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    let plan = cleanup_plan(&workspace, &CleanupOptions::default());
    let trash_dir = fixture.path().join("trash");
    fs::create_dir_all(&trash_dir).unwrap();

    let mut batch_failed = false;
    let mut single_calls = Vec::new();
    let mut progress = Vec::new();
    let result = execute_cleanup_batch_with(
        &workspace,
        &plan.candidates,
        |_| {
            batch_failed = true;
            Err("batch failed".into())
        },
        |path| {
            single_calls.push(path.to_path_buf());
            if path == done.join("tmp/bundle") {
                return Err("directory locked".into());
            }
            if path == locked_in_dir {
                return Err("file locked".into());
            }
            fs::rename(path, trash_dir.join(path.file_name().unwrap())).map_err(|e| e.to_string())
        },
        |p| progress.push(p),
    );

    assert!(batch_failed);
    assert!(single_calls.contains(&done.join("tmp/bundle")));
    assert!(single_calls.contains(&ok_in_dir));
    assert!(single_calls.contains(&locked_in_dir));
    assert!(single_calls.contains(&sibling));

    assert_eq!(result.removed_count, 2);
    assert_eq!(result.failed_count, 1);
    assert_eq!(result.reclaimed_bytes, 6);
    assert!(!ok_in_dir.exists());
    assert!(!sibling.exists());
    assert!(locked_in_dir.exists());

    let locked_item = result
        .items
        .iter()
        .find(|item| item.path == locked_in_dir)
        .unwrap();
    assert_eq!(locked_item.status, CleanupItemStatus::Failed);
    assert_eq!(locked_item.error.as_deref(), Some("file locked"));
    assert_eq!(
        progress.last().copied().unwrap(),
        CleanupProgress {
            completed: 3,
            total: 3,
            reclaimed_bytes: 6,
        }
    );
}

#[cfg(unix)]
#[test]
fn batch_cleanup_refuses_coalescing_when_subtree_contains_symlink() {
    use std::os::unix::fs::symlink;

    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let done = repo.join("tasks/2026-12-04/done");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-12-04\n- **Status**: completed\n",
    );
    let real_file = write(&done, "tmp/mixed/a.tmp", "123");
    let outside = write(fixture.path(), "outside/secret.txt", "keep");
    symlink(&outside, done.join("tmp/mixed/link.txt")).unwrap();

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    let plan = cleanup_plan(&workspace, &CleanupOptions::default());
    let seen = std::cell::RefCell::new(Vec::<PathBuf>::new());
    let result = execute_cleanup_batch_with(
        &workspace,
        &plan.candidates,
        |paths| {
            seen.borrow_mut()
                .extend(paths.iter().map(|p| p.to_path_buf()));
            Ok(())
        },
        |path| {
            seen.borrow_mut().push(path.to_path_buf());
            Ok(())
        },
        |_| {},
    );
    let seen = seen.into_inner();
    assert_eq!(result.removed_count, 1);
    assert_eq!(seen, vec![real_file]);
    assert!(outside.exists());
}

#[cfg(windows)]
#[test]
fn batch_cleanup_refuses_coalescing_when_subtree_contains_junction() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let done = repo.join("tasks/2026-12-04/done");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-12-04\n- **Status**: completed\n",
    );
    let real_file = write(&done, "tmp/mixed/a.tmp", "123");
    let outside_dir = fixture.path().join("outside");
    let outside = write(&outside_dir, "secret.txt", "keep");
    let junction = done.join("tmp/mixed/junc");
    let output = Command::new("cmd")
        .raw_arg(format!(
            "/C mklink /J \"{}\" \"{}\"",
            junction.display(),
            outside_dir.display()
        ))
        .output()
        .unwrap();
    assert!(output.status.success());

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    let plan = cleanup_plan(&workspace, &CleanupOptions::default());
    let seen = std::cell::RefCell::new(Vec::<PathBuf>::new());
    let result = execute_cleanup_batch_with(
        &workspace,
        &plan.candidates,
        |paths| {
            seen.borrow_mut()
                .extend(paths.iter().map(|p| p.to_path_buf()));
            Ok(())
        },
        |path| {
            seen.borrow_mut().push(path.to_path_buf());
            Ok(())
        },
        |_| {},
    );
    let seen = seen.into_inner();
    let _ = fs::remove_dir(&junction);
    assert_eq!(result.removed_count, 1);
    assert_eq!(seen, vec![real_file]);
    assert!(outside.exists());
}

#[test]
fn task_reclaimable_bytes_matches_task_cleanup_plan() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("repo");
    let done = repo.join("tasks/2026-12-01/done");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-12-01\n- **Status**: completed\n",
    );
    write(&done, "tmp/a.tmp", "12345");
    write(&done, "tmp/README.md", "protected");
    write(&done, "runs/01/scratch/b.bin", "1234567");
    write(&done, "runs/01/scratch/final/keep.md", "protected");

    let archived = repo.join("tasks/2026-12-02/archived");
    write(
        &archived,
        "README.md",
        "# Archived\n- **Date**: 2026-12-02\n- **Status**: archived\n",
    );
    write(&archived, "tmp/c.tmp", "123");

    let active = repo.join("tasks/2026-12-03/active");
    write(
        &active,
        "README.md",
        "# Active\n- **Date**: 2026-12-03\n- **Status**: in_progress\n",
    );
    write(&active, "tmp/wip.tmp", "123456789");

    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    let scan = scan_workspace(&workspace);
    let lightweight = task_reclaimable_bytes(&scan.tasks);
    let full = task_cleanup_plan(&scan.tasks, &CleanupOptions::default());
    let mut expected = std::collections::HashMap::new();
    for candidate in full.candidates {
        if let Some(id) = candidate.task_id {
            *expected.entry(id).or_insert(0u64) += candidate.bytes;
        }
    }
    assert_eq!(lightweight.bytes_by_task, expected);
    assert_eq!(
        lightweight
            .bytes_by_task
            .get("trace:2026-12-01/done")
            .copied(),
        Some(12)
    );
    assert_eq!(
        lightweight
            .bytes_by_task
            .get("trace:2026-12-02/archived")
            .copied(),
        Some(3)
    );
    assert!(!lightweight
        .bytes_by_task
        .contains_key("trace:2026-12-03/active"));
}

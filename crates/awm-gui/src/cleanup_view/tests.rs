use super::*;
use awm_core::{
    execute_cleanup_batch_with, scan_workspace, CleanupCandidate, CleanupOptions, CleanupPlan,
    TaskStatus, TaskSummary,
};
use std::{fs, path::Path, time::Instant};

fn write_file(root: &Path, relative: &str, contents: &str) -> PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, contents).unwrap();
    path
}

fn setup_workspace(root: &Path) -> Workspace {
    let repo = root.join("workspace");
    fs::create_dir_all(repo.join("tasks")).unwrap();
    Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    }
}

fn group_ids(state: &CleanupViewState) -> Vec<&str> {
    let overview = state.overview.as_ref().unwrap();
    state
        .visible_group_indices
        .iter()
        .map(|&idx| overview.groups[idx].id.as_str())
        .collect()
}

fn file_index_by_path(state: &CleanupViewState, path: &Path) -> usize {
    state
        .overview
        .as_ref()
        .unwrap()
        .files
        .iter()
        .position(|f| f.path == path)
        .unwrap()
}

#[test]
fn groups_sort_filter_search_and_auto_select_first_visible() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let repo = workspace.repo_root().unwrap();

    // Global cache: 1 file, 10 B.
    write_file(repo, "cache/dl.bin", "0123456789");

    // Task A: newest, smallest, 3 files (Review Required).
    let task_a = repo.join("tasks/2026-11-20/small-many");
    write_file(
        &task_a,
        "README.md",
        "# Alpha Small\n- **Date**: 2026-11-20\n- **Status**: in_progress\n",
    );
    write_file(&task_a, "tmp/a.tmp", "1");
    write_file(&task_a, "tmp/b.tmp", "2");
    write_file(&task_a, "tmp/c.tmp", "3");

    // Task B: older, largest, 1 file (Safe).
    let task_b = repo.join("tasks/2026-11-05/big-one");
    write_file(
        &task_b,
        "README.md",
        "# Beta Giant\n- **Date**: 2026-11-05\n- **Status**: completed\n",
    );
    write_file(&task_b, "tmp/huge.bin", &"x".repeat(200));

    let scan = scan_workspace(&workspace);
    let overview = build_cleanup_overview(&workspace, &scan.tasks, scan.tasks.len());

    let mut state = CleanupViewState::new();
    state.open();
    state.finish_loading(overview);

    // Default sort: Largest first -> big-one, global:cache, small-many.
    assert_eq!(state.sort_mode(), CleanupSort::LargestFirst);
    assert_eq!(
        group_ids(&state),
        [
            "trace:2026-11-05/big-one",
            "global:cache",
            "trace:2026-11-20/small-many"
        ]
    );
    assert_eq!(
        state.selected_group_id.as_deref(),
        Some("trace:2026-11-05/big-one")
    );

    // Date newest puts global first, then 2026-11-20 before 2026-11-05.
    state.set_sort(CleanupSort::DateNewest);
    assert_eq!(
        group_ids(&state),
        [
            "global:cache",
            "trace:2026-11-20/small-many",
            "trace:2026-11-05/big-one"
        ]
    );

    // Most files puts small-many (3 files) first.
    state.set_sort(CleanupSort::MostFiles);
    assert_eq!(
        group_ids(&state),
        [
            "trace:2026-11-20/small-many",
            "trace:2026-11-05/big-one",
            "global:cache"
        ]
    );

    // Safety filter toggles ReviewRequired -> Safe -> All.
    state.toggle_safety_filter(CleanupSafetyFilter::ReviewRequired);
    assert_eq!(group_ids(&state), ["trace:2026-11-20/small-many"]);
    assert_eq!(
        state.selected_group_id.as_deref(),
        Some("trace:2026-11-20/small-many")
    );
    state.toggle_safety_filter(CleanupSafetyFilter::ReviewRequired);
    assert_eq!(state.safety_filter(), CleanupSafetyFilter::All);

    // Search narrows by title / Trace id / group name and auto-selects first visible.
    state.set_search_query("giant".into());
    assert_eq!(group_ids(&state), ["trace:2026-11-05/big-one"]);
    assert_eq!(
        state.selected_group_id.as_deref(),
        Some("trace:2026-11-05/big-one")
    );
    state.set_search_query("global:cache".into());
    assert_eq!(group_ids(&state), ["global:cache"]);
    state.set_search_query("no-match-xyz".into());
    assert!(group_ids(&state).is_empty());
    assert_eq!(state.selected_group_id, None);
}

#[test]
fn directory_tree_orders_largest_first_collapses_deep_dirs_and_propagates_tristate() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let repo = workspace.repo_root().unwrap();

    let done = repo.join("tasks/2026-11-10/tree-task");
    write_file(
        &done,
        "README.md",
        "# Tree Task\n- **Date**: 2026-11-10\n- **Status**: completed\n",
    );
    let big_a = write_file(&done, "tmp/big_dir/nested/a.bin", &"a".repeat(100));
    let big_b = write_file(&done, "tmp/big_dir/b.bin", &"b".repeat(50));
    let small_root = write_file(&done, "tmp/small.txt", "12345");
    let run_file = write_file(&done, "runs/r1/scratch/s.bin", &"s".repeat(20));

    let scan = scan_workspace(&workspace);
    let overview = build_cleanup_overview(&workspace, &scan.tasks, scan.tasks.len());

    let mut state = CleanupViewState::new();
    state.open();
    state.finish_loading(overview);

    let group_id = "trace:2026-11-10/tree-task";
    let group_idx = state
        .overview
        .as_ref()
        .unwrap()
        .group_index(group_id)
        .unwrap();
    let group = &state.overview.as_ref().unwrap().groups[group_idx];

    // Top-level entries expanded (tmp/, runs/); deeper subdirectories (big_dir/, r1/) collapsed.
    let visible_names: Vec<String> = state
        .visible_tree_rows
        .iter()
        .map(|&n_idx| match &group.nodes[n_idx].kind {
            TreeNodeKind::Dir { name, .. } => format!("{name}/"),
            TreeNodeKind::File { file_index } => state.overview.as_ref().unwrap().files
                [*file_index]
                .name
                .clone(),
        })
        .collect();
    assert_eq!(
        visible_names,
        ["tmp/", "big_dir/", "small.txt", "runs/", "r1/"]
    );

    // Find big_dir node index and expand it.
    let big_dir_idx = state.visible_tree_rows[1];
    state.toggle_dir_expanded(group_idx, big_dir_idx);
    let group = &state.overview.as_ref().unwrap().groups[group_idx];
    let expanded_names: Vec<String> = state
        .visible_tree_rows
        .iter()
        .map(|&n_idx| match &group.nodes[n_idx].kind {
            TreeNodeKind::Dir { name, .. } => format!("{name}/"),
            TreeNodeKind::File { file_index } => state.overview.as_ref().unwrap().files
                [*file_index]
                .name
                .clone(),
        })
        .collect();
    assert_eq!(
        expanded_names,
        [
            "tmp/",
            "big_dir/",
            "nested/",
            "b.bin",
            "small.txt",
            "runs/",
            "r1/"
        ]
    );

    // Tri-state propagation: select single file -> parent Partial -> toggle dir All -> group Partial -> Select All.
    let big_a_idx = file_index_by_path(&state, &big_a);
    let big_b_idx = file_index_by_path(&state, &big_b);
    let small_idx = file_index_by_path(&state, &small_root);
    let run_idx = file_index_by_path(&state, &run_file);

    state.set_file_selected(big_a_idx, true);
    let group = &state.overview.as_ref().unwrap().groups[group_idx];
    assert_eq!(
        group.nodes[big_dir_idx].check_state(),
        GroupCheckState::Partial
    );
    assert_eq!(group.check_state(), GroupCheckState::Partial);
    assert_eq!(state.totals().total_count, 1);
    assert_eq!(state.totals().total_bytes, 100);

    state.toggle_node_selection(group_idx, big_dir_idx);
    let group = &state.overview.as_ref().unwrap().groups[group_idx];
    assert_eq!(group.nodes[big_dir_idx].check_state(), GroupCheckState::All);
    assert!(state.selected[big_b_idx]);
    assert_eq!(state.totals().total_count, 2);
    assert_eq!(state.totals().total_bytes, 150);

    // Confirmation summary coalesces wholly selected clean subdirectory `tmp/big_dir/`.
    let confirm = state.confirmation_summary();
    assert_eq!(confirm.group_previews.len(), 1);
    assert_eq!(confirm.group_previews[0].entries.len(), 1);
    assert!(confirm.group_previews[0].entries[0].is_dir);
    assert_eq!(
        confirm.group_previews[0].entries[0].display_path,
        "tmp/big_dir/"
    );
    assert_eq!(confirm.group_previews[0].entries[0].file_count, 2);
    assert_eq!(confirm.group_previews[0].entries[0].bytes, 150);

    state.select_all();
    assert!(state.selected[small_idx]);
    assert!(state.selected[run_idx]);
    assert_eq!(state.totals().total_count, 4);
    assert_eq!(state.totals().total_bytes, 175);

    state.clear_selection();
    assert!(state.totals().is_empty());
    let group = &state.overview.as_ref().unwrap().groups[group_idx];
    assert_eq!(group.check_state(), GroupCheckState::None);
}

#[test]
fn confirmation_pins_review_required_groups_first_and_caps_preview() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let repo = workspace.repo_root().unwrap();

    let safe_task = repo.join("tasks/2026-11-10/safe");
    write_file(
        &safe_task,
        "README.md",
        "# Safe Huge\n- **Date**: 2026-11-10\n- **Status**: completed\n",
    );
    for i in 0..40 {
        write_file(&safe_task, &format!("tmp/file_{i:02}.tmp"), &"s".repeat(10));
    }
    let risky_task = repo.join("tasks/2026-11-11/risky");
    write_file(
        &risky_task,
        "README.md",
        "# Risky Tiny\n- **Date**: 2026-11-11\n- **Status**: in_progress\n",
    );
    write_file(&risky_task, "tmp/wip.tmp", "1");

    let scan = scan_workspace(&workspace);
    let overview = build_cleanup_overview(&workspace, &scan.tasks, scan.tasks.len());
    let mut state = CleanupViewState::new();
    state.open();
    state.finish_loading(overview);
    state.select_all();

    let summary = state.confirmation_summary();
    assert!(summary.has_review_required());
    assert_eq!(summary.group_previews[0].group_id, "trace:2026-11-11/risky");
    assert_eq!(
        summary.group_previews[0].safety_level,
        CleanupSafety::ReviewRequired
    );
    // Safe group holds 40 files at root of tmp/ -> capped by MAX_CONFIRMATION_PREVIEW.
    assert!(summary.group_previews[1].entries.len() <= model::MAX_CONFIRMATION_PREVIEW);
    assert!(summary.group_previews[1].overflow_entries > 0);
    assert_eq!(summary.candidates.len(), 41);
}

#[test]
fn close_releases_heavy_data_guards_stale_loads_and_preserves_preferences() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let repo = workspace.repo_root().unwrap();
    write_file(repo, "cache/a.bin", "1234");

    let mut state = CleanupViewState::new();
    state.open();
    let gen_open = state.load_generation();
    state.set_sort(CleanupSort::MostFiles);
    state.toggle_safety_filter(CleanupSafetyFilter::Safe);
    state.set_search_query("cache".into());

    let overview = build_cleanup_overview(&workspace, &[], 0);
    assert!(state.finish_loading_gen(gen_open, overview.clone()));
    state.select_all();
    assert_eq!(state.totals().total_count, 1);

    state.begin_execution(1);
    state.finish_execution(awm_core::CleanupExecutionResult::default());
    assert!(state.last_result.is_some());

    state.close();
    assert!(!state.is_open());
    assert!(state.overview.is_none());
    assert!(state.selected.is_empty());
    assert!(state.visible_group_indices.is_empty());
    assert!(state.visible_tree_rows.is_empty());
    assert!(state.totals().is_empty());
    assert!(state.search_query.is_empty());
    assert!(state.last_result.is_none());
    assert!(state.take_reset_search_input());
    // Session preferences survive close().
    assert_eq!(state.sort_mode(), CleanupSort::MostFiles);
    assert_eq!(state.safety_filter(), CleanupSafetyFilter::Safe);

    // Stale async response with old generation is discarded even after reopening.
    state.open();
    assert!(!state.finish_loading_gen(gen_open, overview));
    assert!(state.overview.is_none());
}

#[test]
fn execution_updates_selection_progress_and_retains_failed_items() {
    let fixture = tempfile::tempdir().unwrap();
    let trash_dir = fixture.path().join("trash");
    fs::create_dir_all(&trash_dir).unwrap();
    let workspace = setup_workspace(fixture.path());
    let repo = workspace.repo_root().unwrap();

    let cache = write_file(repo, "cache/dl.bin", "123456");
    let done = repo.join("tasks/2026-11-10/done");
    write_file(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-11-10\n- **Status**: completed\n",
    );
    let ok_tmp = write_file(&done, "tmp/ok.tmp", "12345");
    let fail_tmp = write_file(&done, "tmp/fail.tmp", "123");

    let scan = scan_workspace(&workspace);
    let overview = build_cleanup_overview(&workspace, &scan.tasks, scan.tasks.len());
    let mut state = CleanupViewState::new();
    state.open();
    state.finish_loading(overview);
    state.select_all();
    let confirm = state.confirmation_summary();

    state.begin_execution(confirm.total_count);
    assert!(state.is_executing());
    let mut saw_progress = false;
    let result = execute_cleanup_batch_with(
        &workspace,
        &confirm.candidates,
        |_| Err("force single".into()),
        |path| {
            if path == fail_tmp {
                return Err("locked".into());
            }
            fs::rename(path, trash_dir.join(path.file_name().unwrap())).map_err(|e| e.to_string())
        },
        |p| {
            if state.update_progress(p) {
                saw_progress = true;
            }
        },
    );
    assert!(saw_progress);
    assert!(!state.update_progress(awm_core::CleanupProgress {
        completed: 3,
        total: 3,
        reclaimed_bytes: 11,
    }));
    state.finish_execution(result);
    assert!(!state.is_executing());
    assert!(state.progress.is_none());
    assert_eq!(state.totals().total_count, 1);
    assert_eq!(state.totals().total_bytes, 3);
    assert!(!state.selected[file_index_by_path(&state, &cache)]);
    assert!(!state.selected[file_index_by_path(&state, &ok_tmp)]);
    assert!(state.selected[file_index_by_path(&state, &fail_tmp)]);

    // Open directory preference for Task group points to tmp/.
    let open_dir = state
        .selected_group_open_dir("trace:2026-11-10/done")
        .unwrap();
    assert_eq!(open_dir, done.join("tmp"));
    // Open directory preference for Global cache group points to <repo>/cache.
    let global_dir = state.selected_group_open_dir("global:cache").unwrap();
    assert_eq!(global_dir, repo.join("cache"));

    // Verify lightweight task_reclaimable_bytes matches full plan.
    let refreshed = scan_workspace(&workspace);
    let plan = awm_core::task_cleanup_plan(&refreshed.tasks, &CleanupOptions::default());
    assert_eq!(plan.total_reclaimable_bytes, 3);
}

#[test]
fn confirmation_preview_mirrors_runs_scratch_coalescing_boundary() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let repo = workspace.repo_root().unwrap();

    let task = repo.join("tasks/2026-11-12/runs-boundary");
    write_file(
        &task,
        "README.md",
        "# Runs Boundary\n- **Date**: 2026-11-12\n- **Status**: completed\n",
    );
    let root_scratch_file = write_file(&task, "runs/r1/scratch/s.bin", "12345");
    let nested_sub_file = write_file(&task, "runs/r1/scratch/sub/x.bin", "123456");

    let scan = scan_workspace(&workspace);
    let overview = build_cleanup_overview(&workspace, &scan.tasks, scan.tasks.len());
    let mut state = CleanupViewState::new();
    state.open();
    state.finish_loading(overview);

    // Selecting only runs/r1/scratch/s.bin must preview the leaf file, never runs/r1/ or runs/r1/scratch/.
    state.set_file_selected(file_index_by_path(&state, &root_scratch_file), true);
    let root_only = state.confirmation_summary();
    assert_eq!(root_only.group_previews.len(), 1);
    let root_entries = &root_only.group_previews[0].entries;
    assert_eq!(root_entries.len(), 1);
    assert!(!root_entries[0].is_dir);
    assert_eq!(root_entries[0].display_path, "runs/r1/scratch/s.bin");

    // Selecting both files still must not coalesce runs/r1/ or runs/r1/scratch/;
    // only runs/r1/scratch/sub/ coalesces as a directory preview.
    state.set_file_selected(file_index_by_path(&state, &nested_sub_file), true);
    let both = state.confirmation_summary();
    assert_eq!(both.group_previews.len(), 1);
    let entries = &both.group_previews[0].entries;
    assert_eq!(entries.len(), 2);
    assert!(entries[0].is_dir);
    assert_eq!(entries[0].display_path, "runs/r1/scratch/sub/");
    assert_eq!(entries[0].file_count, 1);
    assert_eq!(entries[0].bytes, 6);
    assert!(!entries[1].is_dir);
    assert_eq!(entries[1].display_path, "runs/r1/scratch/s.bin");
    assert_eq!(entries[1].bytes, 5);
}

#[test]
fn scale_regression_5000_candidates_across_80_tasks() {
    let repo = PathBuf::from("synthetic-repo");
    let tasks_root = repo.join("tasks");
    let workspace = Workspace {
        trace_root: Some(tasks_root.clone()),
        ..Workspace::default()
    };

    let mut tasks = Vec::with_capacity(80);
    let mut candidates = Vec::with_capacity(5_200);
    let mut total_bytes = 0u64;

    for t in 0..80 {
        let day = (t % 28) + 1;
        let date = format!("2026-11-{day:02}");
        let id = format!("trace:{date}/task-{t:03}");
        let trace_dir = tasks_root.join(&date).join(format!("task-{t:03}"));
        let status = if t % 5 == 0 {
            TaskStatus::InProgress
        } else {
            TaskStatus::Completed
        };
        let safety = CleanupSafety::for_task(&status);
        let file_count = if t == 0 { 1_600 } else { 46 }; // 1600 + 79*46 = 5,234 candidates
        tasks.push(TaskSummary {
            id: id.clone(),
            title: format!("Synthetic Task {t:03}"),
            date,
            created_at: None,
            updated_at: None,
            status,
            summary: None,
            tags: Vec::new(),
            readme_body: String::new(),
            trace_dir: trace_dir.clone(),
            final_count: 0,
            raw_bytes: 0,
            tmp_bytes: 0,
            final_bytes: 0,
            warnings: Vec::new(),
        });
        for f in 0..file_count {
            let bucket = f / 25;
            let bytes = ((t + 1) * 100 + f) as u64;
            total_bytes += bytes;
            candidates.push(CleanupCandidate {
                path: trace_dir.join(format!("tmp/dir-{bucket:02}/file-{f:04}.bin")),
                bytes,
                safety_level: safety,
                task_id: Some(id.clone()),
                reason: None,
            });
        }
    }

    assert!(candidates.len() > 5_000);
    let plan = CleanupPlan {
        total_reclaimable_bytes: total_bytes,
        candidates,
        warnings: Vec::new(),
    };

    let t0 = Instant::now();
    let overview = CleanupOverview::from_plan(&workspace, &tasks, tasks.len(), plan);
    let build_ms = t0.elapsed();

    let mut state = CleanupViewState::new();
    state.open();
    state.finish_loading(overview);

    let t1 = Instant::now();
    state.select_all();
    let select_all_ms = t1.elapsed();
    assert_eq!(state.totals().total_count, 5_234);
    assert_eq!(state.totals().total_bytes, total_bytes);

    // Toggle the largest task's top-level tmp/ node off and back on.
    let big_id = "trace:2026-11-01/task-000";
    state.select_group(big_id);
    let big_idx = state
        .overview
        .as_ref()
        .unwrap()
        .group_index(big_id)
        .unwrap();
    let t2 = Instant::now();
    state.toggle_node_selection(big_idx, 1);
    state.toggle_node_selection(big_idx, 1);
    let toggle_ms = t2.elapsed();
    assert_eq!(state.totals().total_count, 5_234);

    // O(N + S) sync_selection keeping only first 2,500 files.
    let keep: HashSet<PathBuf> = state
        .overview
        .as_ref()
        .unwrap()
        .files
        .iter()
        .take(2_500)
        .map(|f| f.path.clone())
        .collect();
    let t3 = Instant::now();
    state.sync_selection_with_paths(&keep);
    let sync_ms = t3.elapsed();
    assert_eq!(state.totals().total_count, 2_500);

    // Projection of top-level visible rows stays tiny even for 1,600-file task.
    assert!(
        state.visible_tree_rows.len() < 100,
        "expected collapsed tree rows < 100, got {}",
        state.visible_tree_rows.len()
    );

    // Guard generous bounds so CI debug builds never flake while catching O(N^2) regressions.
    assert!(build_ms.as_secs() < 5, "build took {build_ms:?}");
    assert!(
        select_all_ms.as_secs() < 5,
        "select_all took {select_all_ms:?}"
    );
    assert!(toggle_ms.as_secs() < 5, "toggle took {toggle_ms:?}");
    assert!(sync_ms.as_secs() < 5, "sync took {sync_ms:?}");
}

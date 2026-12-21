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
    write_file(
        root,
        "workspace/tasks/2026-11-24/release/README.md",
        "# Release notes\n- **Date**: 2026-11-24\n- **Status**: pending\n",
    );
    reload(&mut shell, &options);

    assert_eq!(shell.task_count(), 1);
    assert_eq!(shell.selected().unwrap().title, "Review complete");
    shell.update_filter(|filter| filter.query = None);
    assert_eq!(shell.task_count(), 2);
    assert_eq!(
        shell.visible_task(0).unwrap().id,
        "trace:2026-11-24/release"
    );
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

#[test]
fn date_range_filtering_end_to_end_checks_boundaries_composition_reclaimable_bytes_and_reload() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let options = workspace_options(root);
    let current_month: awm_core::Month = "2026-11".parse().unwrap();
    let mut shell = Shell::new(current_month);
    let mut menu = crate::date_filter::DateFilterMenu::new(current_month);

    for (date, name, status, tmp) in [
        ("2026-10-27", "before-range", "completed", Some("old")),
        ("2026-10-28", "range-start", "completed", Some("draft1")),
        ("2026-11-04", "range-end", "pending", Some("keep")),
        ("2026-11-05", "after-range", "completed", Some("draft2")),
        ("2026-12-01", "december-task", "completed", Some("dec")),
    ] {
        let task_dir = root.join("workspace/tasks").join(date).join(name);
        write_file(
            &task_dir,
            "README.md",
            &format!("# {name}\n- **Date**: {date}\n- **Status**: {status}\n"),
        );
        if let Some(contents) = tmp {
            write_file(&task_dir, "tmp/scratch.txt", contents);
        }
    }

    reload(&mut shell, &options);
    // Startup default shows only current month (2026-11).
    assert_eq!(shell.task_count(), 2);
    assert_eq!(shell.reclaimable_bytes(), 6);
    assert_eq!(
        crate::date_filter::date_trigger_label(shell.filter()),
        "2026-11"
    );

    // Open menu, switch to Range mode, flip to 2026-10, pick end then start (reverse order).
    menu.set_open(true, &shell);
    assert!(!menu.select_mode(crate::date_filter::DateMenuMode::Range, &mut shell));
    assert_eq!(shell.task_count(), 2);

    assert!(!menu.choose_date(
        chrono::NaiveDate::from_ymd_opt(2026, 11, 4).unwrap(),
        &mut shell
    ));
    assert!(menu.is_open());
    assert_eq!(shell.task_count(), 2);

    menu.prev_calendar_month();
    assert_eq!(menu.calendar_month(), "2026-10".parse().unwrap());
    assert!(menu.choose_date(
        chrono::NaiveDate::from_ymd_opt(2026, 10, 28).unwrap(),
        &mut shell
    ));
    assert!(!menu.is_open());
    assert_eq!(
        crate::date_filter::date_trigger_label(shell.filter()),
        "2026-10-28 \u{2013} 2026-11-04"
    );
    assert_eq!(
        shell
            .visible_tasks()
            .map(|task| task.title.as_str())
            .collect::<Vec<_>>(),
        ["range-end", "range-start"]
    );
    // Only completed task `range-start` ("draft1", 6 bytes) is safe to reclaim.
    assert_eq!(shell.reclaimable_bytes(), 6);

    // Compose with status, query, and has_tmp.
    shell.update_filter(|filter| {
        filter.statuses = vec![awm_core::TaskStatus::Completed];
        filter.query = Some("start".into());
        filter.has_tmp = true;
    });
    assert_eq!(
        shell
            .visible_tasks()
            .map(|task| task.title.as_str())
            .collect::<Vec<_>>(),
        ["range-start"]
    );
    assert_eq!(shell.reclaimable_bytes(), 6);

    // Reloading workspace preserves active date_range and composes with new files.
    let new_task = root.join("workspace/tasks/2026-10-31/range-start-extra");
    write_file(
        &new_task,
        "README.md",
        "# range-start-extra\n- **Date**: 2026-10-31\n- **Status**: completed\n",
    );
    write_file(&new_task, "tmp/scratch.txt", "four");
    reload(&mut shell, &options);
    assert_eq!(
        shell
            .visible_tasks()
            .map(|task| task.title.as_str())
            .collect::<Vec<_>>(),
        ["range-start-extra", "range-start"]
    );
    assert_eq!(shell.reclaimable_bytes(), 10);

    // Switching back to By month restores saved_month (2026-11).
    shell.update_filter(|filter| {
        filter.statuses.clear();
        filter.query = None;
        filter.has_tmp = false;
    });
    menu.set_open(true, &shell);
    assert!(menu.select_mode(crate::date_filter::DateMenuMode::Month, &mut shell));
    assert!(menu.is_open());
    assert_eq!(shell.filter().month, Some(current_month));
    assert_eq!(shell.filter().date_range, None);
    assert_eq!(
        shell
            .visible_tasks()
            .map(|task| task.title.as_str())
            .collect::<Vec<_>>(),
        ["after-range", "range-end"]
    );
}

fn workspace_options(root: &Path) -> WorkspaceOptions {
    let workspace = root.join("workspace");
    fs::create_dir_all(workspace.join("tasks")).unwrap();
    WorkspaceOptions {
        workspace: Some(workspace),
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

fn status_notice_fixture() -> super::StatusTransition {
    use awm_core::TaskStatus;

    super::StatusTransition {
        task_id: "trace:2026-11-02/rework".into(),
        from: TaskStatus::Pending,
        to: TaskStatus::Completed,
    }
}

#[test]
fn saved_status_notices_auto_dismiss_only_via_their_own_timer() {
    use super::{StatusEditNotice, StatusEditNoticeState};

    let mut state = StatusEditNoticeState::new();

    // Saving stays visible for the whole edit; no timer may clear it.
    let saving = state.show(StatusEditNotice::Saving(status_notice_fixture()));
    assert!(!state.saves_automatically());
    assert!(!state.auto_dismiss(saving));
    assert!(state.notice.is_some());

    // Saved auto-dismisses exactly once its own generation fires.
    let saved = state.show(StatusEditNotice::Saved(status_notice_fixture()));
    assert!(state.saves_automatically());
    assert!(state.auto_dismiss(saved));
    assert!(state.notice.is_none());
}

#[test]
fn a_stale_status_notice_timer_never_clears_a_newer_notice() {
    use super::{StatusEditNotice, StatusEditNoticeState, StatusTransition};
    use awm_core::TaskStatus;

    let mut state = StatusEditNoticeState::new();

    // A new edit replaces the Saved notice before its timer fires; the stale
    // timer must not clear the replacement.
    let saved = state.show(StatusEditNotice::Saved(status_notice_fixture()));
    let next = StatusTransition {
        task_id: "trace:2026-11-03/next".into(),
        from: TaskStatus::InProgress,
        to: TaskStatus::Blocked,
    };
    state.show(StatusEditNotice::Saving(next.clone()));
    assert!(!state.auto_dismiss(saved));
    assert!(
        matches!(&state.notice, Some(StatusEditNotice::Saving(current)) if current.task_id == next.task_id)
    );

    // The replacement Saved notice keeps its own full lifetime.
    let replacement = state.show(StatusEditNotice::Saved(next));
    assert!(state.auto_dismiss(replacement));
    assert!(state.notice.is_none());
}

#[test]
fn failed_status_notices_stay_until_explicitly_dismissed() {
    use super::{StatusEditNotice, StatusEditNoticeState};

    let mut state = StatusEditNoticeState::new();
    let failed = state.show(StatusEditNotice::Failed(
        status_notice_fixture(),
        "Could not update status".into(),
    ));

    // Timers never clear a Failed notice, not even its own generation.
    assert!(!state.saves_automatically());
    assert!(!state.auto_dismiss(failed));
    assert!(state.notice.is_some());

    // Dismissal clears the banner and invalidates any pending timer.
    state.dismiss();
    assert!(state.notice.is_none());
    assert!(!state.auto_dismiss(failed));
}

#[test]
fn status_transition_label_uses_display_names_for_every_variant() {
    use super::status_transition_label;
    use awm_core::TaskStatus;

    assert_eq!(
        status_transition_label(&TaskStatus::Pending, &TaskStatus::InProgress),
        "Pending → In progress"
    );
    assert_eq!(
        status_transition_label(&TaskStatus::Blocked, &TaskStatus::Archived),
        "Blocked → Archived"
    );
    // Unknown keeps its generic label; the raw value is not part of the label.
    assert_eq!(
        status_transition_label(
            &TaskStatus::Unknown("custom".into()),
            &TaskStatus::Completed
        ),
        "Unknown → Completed"
    );
}

#[test]
fn tag_filter_counts_use_the_non_tag_baseline_and_stats_use_visible_tasks() {
    use crate::tag_ui::FilterTagCounts;
    use awm_core::{workspace_stats, DateRange, TagMatchMode, TaskStatus};

    let fixture = tempfile::tempdir().unwrap();
    let options = workspace_options(fixture.path());
    let root = options.workspace.as_deref().unwrap();
    write_file(
        root,
        "config/tags.json",
        r#"{"schema_version":1,"groups":[{"id":"activity","label":"活动类型","description":"","exclusive_hint":false,"color":"blue","tags":[{"name":"Review","description":""},{"name":"Recommended","description":""}]}]}"#,
    );
    for (date, name, title, status, tags, tmp) in [
        (
            "2026-11-06",
            "both",
            "Work both",
            "completed",
            "[REVIEW, Focus]",
            true,
        ),
        (
            "2026-11-06",
            "review",
            "Work review",
            "completed",
            "[review]",
            true,
        ),
        (
            "2026-11-07",
            "neither",
            "Work untagged",
            "completed",
            "[]",
            true,
        ),
        (
            "2026-11-07",
            "no-tmp",
            "Work no tmp",
            "completed",
            "[review]",
            false,
        ),
        (
            "2026-11-07",
            "pending",
            "Work pending",
            "pending",
            "[review]",
            true,
        ),
        (
            "2026-11-07",
            "other-title",
            "Outside query",
            "completed",
            "[review]",
            true,
        ),
        (
            "2026-11-08",
            "outside-range",
            "Work outside",
            "completed",
            "[Offscreen]",
            true,
        ),
    ] {
        let path = root.join("tasks").join(date).join(name);
        write_file(
            &path,
            "README.md",
            &format!("---\ndate: {date}\nstatus: {status}\ntags: {tags}\n---\n# {title}\n"),
        );
        if tmp {
            write_file(&path, "tmp/scratch.txt", "draft");
        }
    }

    let snapshot = load_workspace(&options).unwrap();
    assert_eq!(snapshot.tag_catalog[0].label, "活动类型");
    assert_eq!(snapshot.tag_catalog[1].label, "其他");
    assert!(snapshot.tag_catalog[0]
        .tags
        .iter()
        .any(|tag| tag.tag == "Recommended"));
    assert!(snapshot.tag_catalog[1]
        .tags
        .iter()
        .any(|tag| tag.tag == "Offscreen"));
    let mut shell = Shell::new("2026-11".parse().unwrap());
    shell.replace_scan(snapshot.scan, snapshot.reclaimable_by_task);
    shell.set_date_range(DateRange::inclusive(
        "2026-11-06".parse().unwrap(),
        "2026-11-07".parse().unwrap(),
    ));
    shell.update_filter(|filter| {
        filter.statuses = vec![TaskStatus::Completed];
        filter.query = Some("Work".into());
        filter.has_tmp = true;
    });

    shell.add_tag("Review");
    shell.add_tag("focus");
    let baseline_counts = || {
        FilterTagCounts::from_stats(
            workspace_stats(&snapshot.workspace, shell.tag_baseline_tasks()).stats,
        )
    };
    let counts = baseline_counts();
    assert_eq!(counts.count("rEvIeW"), 2);
    assert_eq!(counts.count("focus"), 1);
    assert_eq!(counts.count("Recommended"), 0);
    assert_eq!(counts.count("Offscreen"), 0);
    assert_eq!(counts.untagged, 1);

    let stats = workspace_stats(&snapshot.workspace, shell.visible_tasks());
    assert_eq!(stats.stats.total_tasks, 1);
    assert_eq!(stats.stats.by_status.completed, 1);
    assert_eq!(stats.stats.untagged_tasks, 0);
    assert_eq!(stats.tag_groups()[0].tags[0].task_share(1), 1.0);

    shell.update_filter(|filter| filter.tag_mode = TagMatchMode::Any);
    assert_eq!(shell.task_count(), 2);
    shell.drill_down_to_tag("Focus");
    assert_eq!(shell.filter().tags, ["Focus"]);
    assert_eq!(shell.filter().tag_mode, TagMatchMode::Any);
    assert_eq!(shell.task_count(), 1);
    shell.set_untagged(true);
    assert_eq!(shell.visible_tasks().next().unwrap().title, "Work untagged");
    assert_eq!(shell.tag_baseline_tasks().count(), 3);
    shell.clear_tag_filter();
    assert_eq!(shell.task_count(), 3);
}

#[test]
fn editing_rescans_selection_catalog_and_filtered_stats_without_a_dictionary() {
    use super::{edit_task_and_rescan, TaskEdit};
    use awm_core::{workspace_stats, TagEditOp};

    let fixture = tempfile::tempdir().unwrap();
    let options = workspace_options(fixture.path());
    let root = options.workspace.as_deref().unwrap();
    let readme = "tasks/2026-11-23/modern/README.md";
    let legacy = "tasks/2026-11-23/legacy/README.md";
    write_file(
        root,
        readme,
        "---\ndate: 2026-11-23\nstatus: pending\ntags: [Review]\n---\n# Modern task\n",
    );
    write_file(root, legacy, "# Legacy task\n- **Date**: 2026-11-23\n");
    let snapshot = load_workspace(&options).unwrap();
    assert!(snapshot.scan.warnings.is_empty());
    assert_eq!(snapshot.tag_catalog[0].label, "其他");
    assert_eq!(snapshot.tag_catalog[0].color, None);

    let mut shell = Shell::new("2026-11".parse().unwrap());
    shell.replace_scan(snapshot.scan, snapshot.reclaimable_by_task);
    shell.add_tag("review");
    shell.select("trace:2026-11-23/modern");
    let (updated, error) = edit_task_and_rescan(
        snapshot.workspace,
        shell.selected().unwrap(),
        TaskEdit::Tags(TagEditOp::Add(vec!["新标签".into()])),
    );
    assert_eq!(error, None);
    let updated = updated.unwrap();
    shell.replace_scan(updated.scan, updated.reclaimable_by_task);
    let selected = shell.selected().unwrap();
    assert_eq!(selected.tags, ["Review", "新标签"]);
    assert!(selected.updated_at.is_some());
    assert_eq!(updated.tag_catalog[0].tags.len(), 2);
    assert_eq!(
        workspace_stats(&updated.workspace, shell.visible_tasks())
            .stats
            .by_tag
            .len(),
        2
    );
    assert!(fs::read_to_string(root.join(readme))
        .unwrap()
        .ends_with("# Modern task\n"));

    let (updated, error) = edit_task_and_rescan(
        updated.workspace,
        selected,
        TaskEdit::Tags(TagEditOp::Remove(vec!["review".into()])),
    );
    assert_eq!(error, None);
    let updated = updated.unwrap();
    shell.replace_scan(updated.scan, updated.reclaimable_by_task);
    assert_eq!(shell.task_count(), 0);
    assert!(shell.selected().is_none());
    assert_eq!(updated.tag_catalog[0].tags[0].tag, "新标签");
    shell.clear_tag_filter();
    assert_eq!(shell.selected().unwrap().tags, ["新标签"]);

    shell.select("trace:2026-11-23/legacy");
    let original = fs::read(root.join(legacy)).unwrap();
    let (updated, error) = edit_task_and_rescan(
        updated.workspace,
        shell.selected().unwrap(),
        TaskEdit::Tags(TagEditOp::Add(vec!["Review".into()])),
    );
    assert!(updated.is_none());
    assert!(error.unwrap().contains("YAML Frontmatter"));
    assert_eq!(fs::read(root.join(legacy)).unwrap(), original);
}

#[test]
fn saving_status_refreshes_selection_filtered_stats_and_reclaimable_bytes() {
    use super::{edit_task_and_rescan, TaskEdit};
    use awm_core::{workspace_stats, TaskStatus};

    let fixture = tempfile::tempdir().unwrap();
    let options = workspace_options(fixture.path());
    let root = options.workspace.as_deref().unwrap();
    let trace = root.join("tasks/2026-11-23/review");
    write_file(
        &trace,
        "README.md",
        "---\ndate: 2026-11-23\nstatus: pending\ntags: [Review]\n---\n# Review draft\n",
    );
    write_file(&trace, "tmp/draft.txt", "draft");
    let snapshot = load_workspace(&options).unwrap();
    let mut shell = Shell::new("2026-11".parse().unwrap());
    shell.replace_scan(snapshot.scan, snapshot.reclaimable_by_task);
    shell.add_tag("review");
    shell.update_filter(|filter| filter.query = Some("draft".into()));
    shell.select("trace:2026-11-23/review");
    assert_eq!(shell.reclaimable_bytes(), 0);

    let (updated, error) = edit_task_and_rescan(
        snapshot.workspace,
        shell.selected().unwrap(),
        TaskEdit::Status(TaskStatus::Completed),
    );
    assert_eq!(error, None);
    let updated = updated.unwrap();
    shell.replace_scan(updated.scan, updated.reclaimable_by_task);
    let selected = shell.selected().unwrap();
    assert_eq!(selected.status, TaskStatus::Completed);
    assert!(selected.updated_at.is_some());
    assert_eq!(shell.filter().query.as_deref(), Some("draft"));
    assert_eq!(shell.filter().tags, ["review"]);
    assert_eq!(shell.reclaimable_bytes(), 5);
    let stats = workspace_stats(&updated.workspace, shell.visible_tasks()).stats;
    assert_eq!(stats.by_tag[0].by_status.completed, 1);
    assert_eq!(stats.by_tag[0].by_status.pending, 0);

    shell.update_filter(|filter| filter.statuses = vec![TaskStatus::Completed]);
    let (updated, error) = edit_task_and_rescan(
        updated.workspace,
        shell.selected().unwrap(),
        TaskEdit::Status(TaskStatus::Blocked),
    );
    assert_eq!(error, None);
    let updated = updated.unwrap();
    shell.replace_scan(updated.scan, updated.reclaimable_by_task);
    assert_eq!(shell.filter().statuses, [TaskStatus::Completed]);
    assert_eq!(shell.task_count(), 0);
    assert!(shell.selected().is_none());
    assert_eq!(shell.reclaimable_bytes(), 0);
    assert!(trace.join("tmp/draft.txt").is_file());
}

#[test]
fn query_matches_readme_body_without_frontmatter_or_attachments() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let options = workspace_options(root);
    let trace = root.join("workspace/tasks/2026-11-23/body-search");
    write_file(
        &trace,
        "README.md",
        "---\ndate: 2026-11-23\nstatus: pending\nnotes: FrontmatterOnly\n---\n# Plain Title\n\nBody contains GuiBodyNeedle.\n",
    );
    write_file(&trace, "attachment.txt", "AttachmentOnly");

    let mut shell = Shell::new("2026-11".parse().unwrap());
    reload(&mut shell, &options);
    shell.update_filter(|filter| filter.query = Some("guibodyneedle".into()));
    assert_eq!(shell.task_count(), 1);

    shell.update_filter(|filter| filter.query = Some("frontmatteronly".into()));
    assert_eq!(shell.task_count(), 0);

    shell.update_filter(|filter| filter.query = Some("attachmentonly".into()));
    assert_eq!(shell.task_count(), 0);
}

#[test]
fn saving_body_refreshes_title_summary_and_search_while_preserving_frontmatter() {
    use super::{edit_task_and_rescan, TaskEdit};

    let fixture = tempfile::tempdir().unwrap();
    let options = workspace_options(fixture.path());
    let root = options.workspace.as_deref().unwrap();
    let frontmatter = "---\r\ndate: 2026-11-23\r\nstatus: in_progress\r\ntags: [Review]\r\nupdated_at: 2026-11-20T09:00:00+08:00\r\n---\r\n";
    let trace = root.join("tasks/2026-11-23/body-edit");
    write_file(
        &trace,
        "README.md",
        &format!("{frontmatter}\r\n# Original Title\r\n\r\nOld body text.\r\n"),
    );

    let broken = root.join("tasks/2026-11-23/broken");
    let broken_contents = "---\ndate: 2026-11-23\nstatus: pending\n\n# Unclosed\n";
    write_file(&broken, "README.md", broken_contents);

    let snapshot = load_workspace(&options).unwrap();
    let mut shell = Shell::new("2026-11".parse().unwrap());
    shell.replace_scan(snapshot.scan, snapshot.reclaimable_by_task);
    shell.select("trace:2026-11-23/body-edit");

    let (updated, error) = edit_task_and_rescan(
        snapshot.workspace,
        shell.selected().unwrap(),
        TaskEdit::Body(
            "\n# Revised Title\n\n- **Summary**: Fresh summary\n\nBodyNeedle20\n".into(),
        ),
    );
    assert_eq!(error, None);
    let updated = updated.unwrap();
    shell.replace_scan(updated.scan, updated.reclaimable_by_task);

    // Title, summary, and full-text search index all refresh while frontmatter bytes stay untouched.
    let selected = shell.selected().unwrap();
    assert_eq!(selected.title, "Revised Title");
    assert_eq!(selected.tags, ["Review"]);
    assert_eq!(
        fs::read_to_string(trace.join("README.md")).unwrap(),
        format!(
            "{frontmatter}\r\n# Revised Title\r\n\r\n- **Summary**: Fresh summary\r\n\r\nBodyNeedle20\r\n"
        )
    );
    shell.update_filter(|filter| filter.query = Some("bodyneedle20".into()));
    assert_eq!(shell.task_count(), 1);
    shell.update_filter(|filter| filter.query = None);

    // Failure on unclosed frontmatter returns an error without modifying the file.
    shell.select("trace:2026-11-23/broken");
    let (failed_snapshot, error) = edit_task_and_rescan(
        updated.workspace,
        shell.selected().unwrap(),
        TaskEdit::Body("# Attempted edit\n".into()),
    );
    assert!(failed_snapshot.is_none());
    assert!(error.unwrap().contains("unclosed YAML frontmatter"));
    assert_eq!(
        fs::read_to_string(broken.join("README.md")).unwrap(),
        broken_contents
    );
}

#[test]
fn switching_workspaces_refreshes_tasks_stats_detail_cleanup_and_workflows() {
    use crate::cleanup_view::build_cleanup_overview;
    use crate::workflows_view::load_workflow_templates;
    use awm_core::{workspace_stats, WorkspaceConfig};

    let fixture = tempfile::tempdir().unwrap();
    let ws_a = fixture.path().join("ws-a");
    let ws_b = fixture.path().join("ws-b");
    let config_path = fixture.path().join("config.toml");

    // Workspace A: 1 completed task with tag "alpha", 1 tmp file, 1 workflow template "wf-a".
    write_file(
        &ws_a,
        "tasks/2026-11-10/shared/README.md",
        "---\ndate: 2026-11-10\nstatus: completed\ntags: [alpha]\n---\n# Alpha Title\n",
    );
    write_file(&ws_a, "tasks/2026-11-10/shared/tmp/a.tmp", "12345");
    write_file(&ws_a, "workflows/wf-a/workflow.md", "# Workflow A\n");

    // Workspace B: 1 pending task with same ID but different title & tag "beta", 2 tmp files, 1 template "wf-b".
    write_file(
        &ws_b,
        "tasks/2026-11-10/shared/README.md",
        "---\ndate: 2026-11-10\nstatus: pending\ntags: [beta]\n---\n# Beta Title\n",
    );
    write_file(&ws_b, "tasks/2026-11-10/shared/tmp/b.tmp", "1234567");
    write_file(&ws_b, "workflows/wf-b/workflow.md", "# Workflow B\n");

    let mut config = WorkspaceConfig::default();
    config.add(Some("alpha-ws"), ws_a.clone(), true).unwrap();
    config.add(Some("beta-ws"), ws_b.clone(), false).unwrap();
    config.save(&config_path).unwrap();

    let mut shell = Shell::new("2026-11".parse().unwrap());
    let snap_a = load_workspace(&WorkspaceOptions {
        workspace: Some(ws_a),
    })
    .unwrap();
    shell.replace_scan(snap_a.scan, snap_a.reclaimable_by_task);
    shell.select("trace:2026-11-10/shared");
    assert_eq!(shell.selected().unwrap().title, "Alpha Title");
    let stats_a = workspace_stats(&snap_a.workspace, shell.visible_tasks()).stats;
    assert_eq!(stats_a.by_tag[0].tag, "alpha");
    let cleanup_a = build_cleanup_overview(
        &snap_a.workspace,
        &shell.visible_tasks().cloned().collect::<Vec<_>>(),
        shell.total_task_count(),
    );
    assert_eq!(cleanup_a.total_summary.safe_bytes, 5);
    assert_eq!(
        load_workflow_templates(&snap_a.workspace).templates[0].id,
        "wf-a"
    );

    // Persist switching to beta-ws and reload snapshot.
    let updated_cfg =
        crate::workspace_dialog::persist_active_workspace(Some(&config_path), "beta-ws").unwrap();
    assert_eq!(updated_cfg.active_workspace.as_deref(), Some("beta-ws"));
    let snap_b = load_workspace(&WorkspaceOptions {
        workspace: updated_cfg.active_path().map(Path::to_path_buf),
    })
    .unwrap();
    shell.replace_scan(snap_b.scan, snap_b.reclaimable_by_task);
    assert_eq!(shell.selected().unwrap().title, "Beta Title");
    assert_eq!(shell.selected().unwrap().tags, ["beta"]);
    let stats_b = workspace_stats(&snap_b.workspace, shell.visible_tasks()).stats;
    assert_eq!(stats_b.by_tag[0].tag, "beta");
    let cleanup_b = build_cleanup_overview(
        &snap_b.workspace,
        &shell.visible_tasks().cloned().collect::<Vec<_>>(),
        shell.total_task_count(),
    );
    assert_eq!(cleanup_b.total_summary.safe_bytes, 0);
    assert_eq!(cleanup_b.total_summary.review_required_bytes, 7);
    assert_eq!(
        load_workflow_templates(&snap_b.workspace).templates[0].id,
        "wf-b"
    );
}

#[test]
fn workflow_pane_actions_filter_and_reveal_tasks_tagged_with_the_workflow() {
    use crate::workflows_view::tasks_with_workflow_tag;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let options = workspace_options(root);
    write_file(
        root,
        "workspace/tasks/2026-11-05/fix-a/README.md",
        "---\ndate: 2026-11-05\nstatus: pending\ntags: [bug-fix]\n---\n# Fix A\n",
    );
    write_file(
        root,
        "workspace/tasks/2026-10-20/fix-b/README.md",
        "---\ndate: 2026-10-20\nstatus: completed\ntags: [Bug-Fix, api]\n---\n# Fix B\n",
    );
    write_file(
        root,
        "workspace/tasks/2026-11-06/other/README.md",
        "---\ndate: 2026-11-06\nstatus: pending\n---\n# Other\n",
    );
    write_file(
        root,
        "workspace/workflows/bug-fix/workflow.md",
        "# Bug Fix\n",
    );

    let mut shell = Shell::new("2026-11".parse().unwrap());
    reload(&mut shell, &options);

    // Related Tasks come from the whole loaded scan, matched case-insensitively.
    let related = tasks_with_workflow_tag(shell.all_tasks(), "bug-fix");
    assert_eq!(
        related
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        ["trace:2026-11-05/fix-a", "trace:2026-10-20/fix-b"]
    );

    // "Filter Tasks" drills down to the workflow tag while keeping the month filter.
    shell.drill_down_to_tag("bug-fix");
    assert_eq!(shell.task_count(), 1);
    assert_eq!(shell.visible_task(0).unwrap().id, "trace:2026-11-05/fix-a");

    // "Reveal Task" clears filters and selects the Task so it stays visible.
    shell.update_filter(|filter| {
        filter.month = None;
        filter.tags.clear();
        filter.untagged = false;
    });
    shell.select("trace:2026-10-20/fix-b");
    // Newest-first: `other` (11-06), `fix-a` (11-05), `fix-b` (10-20).
    assert_eq!(shell.selected_index(), Some(2));
    assert_eq!(shell.selected().unwrap().title, "Fix B");
}

use awm_core::{scan_workspace, update_task_body, TaskFilter, Workspace};
use std::fs;
use std::path::Path;

fn write_bytes(root: &Path, relative: &str, bytes: &[u8]) -> std::path::PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

fn setup_workspace(root: &Path) -> Workspace {
    let tasks = root.join("tasks");
    fs::create_dir_all(&tasks).unwrap();
    Workspace {
        trace_root: Some(tasks),
        ..Workspace::default()
    }
}

#[test]
fn preserves_yaml_frontmatter_byte_for_byte_including_bom_comments_and_order() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let frontmatter = "\u{feff}---\r\n  # keep comment\r\n  tags:\r\n    - Review # inline\r\n    - Focus\r\n  updated_at: 2026-10-01T08:00:00+08:00\r\n  status: in_progress\r\n  custom_field: 'keep me'\r\n...\r\n";
    let original = format!("{frontmatter}\r\n# Old Title\r\n\r\nOld body line.\r\n");
    let readme = write_bytes(
        fixture.path(),
        "tasks/2026-11-20/preserve/README.md",
        original.as_bytes(),
    );

    let scan = scan_workspace(&workspace);
    let task = &scan.tasks[0];
    assert_eq!(task.title, "Old Title");

    // Supply LF line endings; core must normalize to the file's CRLF style.
    let result = update_task_body(
        &workspace,
        task,
        "\n# New Title\n\n- **Summary**: Updated summary\n\nFresh body NeedleToken.\n",
    )
    .unwrap();
    assert_eq!(result.task_id, task.id);
    assert_eq!(result.written_paths, vec![readme.clone()]);

    let after = fs::read_to_string(&readme).unwrap();
    let expected = format!(
        "{frontmatter}\r\n# New Title\r\n\r\n- **Summary**: Updated summary\r\n\r\nFresh body NeedleToken.\r\n"
    );
    assert_eq!(after, expected);
    assert!(after.starts_with(frontmatter));
    assert!(after.starts_with('\u{feff}'));

    // Rescan confirms title, summary, and body search index updated while frontmatter stayed intact.
    let rescanned = scan_workspace(&workspace);
    let updated_task = &rescanned.tasks[0];
    assert_eq!(updated_task.title, "New Title");
    assert_eq!(updated_task.tags, ["Review", "Focus"]);
    let filter = TaskFilter {
        query: Some("needletoken".into()),
        ..TaskFilter::default()
    };
    assert!(filter.matches(updated_task));
}

#[test]
fn normalizes_crlf_input_to_lf_when_original_file_uses_lf() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let frontmatter = "---\nstatus: completed\ntags: [awm]\n---\n";
    let original = format!("{frontmatter}\n# LF Title\n\nLine 1\n");
    let readme = write_bytes(
        fixture.path(),
        "tasks/2026-11-20/lf-task/README.md",
        original.as_bytes(),
    );

    let scan = scan_workspace(&workspace);
    update_task_body(
        &workspace,
        &scan.tasks[0],
        "\r\n# LF Updated\r\n\r\nLine A\r\nLine B\r\n",
    )
    .unwrap();

    let after = fs::read_to_string(&readme).unwrap();
    assert!(
        !after.contains('\r'),
        "must not introduce CRLF into LF file"
    );
    assert_eq!(
        after,
        format!("{frontmatter}\n# LF Updated\n\nLine A\nLine B\n")
    );
}

#[test]
fn updates_plain_readme_without_frontmatter_and_preserves_bom_and_line_endings() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let original = "\u{feff}# Legacy Task\r\n\r\n- **Date**: 2026-11-20\r\n";
    let readme = write_bytes(
        fixture.path(),
        "tasks/2026-11-20/legacy/README.md",
        original.as_bytes(),
    );

    let scan = scan_workspace(&workspace);
    update_task_body(
        &workspace,
        &scan.tasks[0],
        "# Legacy Updated\n\nNew content\n",
    )
    .unwrap();

    let after = fs::read_to_string(&readme).unwrap();
    assert_eq!(after, "\u{feff}# Legacy Updated\r\n\r\nNew content\r\n");
}

#[test]
fn rejects_unclosed_frontmatter_without_modifying_file() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let original = "---\ndate: 2026-11-20\nstatus: pending\n\n# Broken\n";
    let readme = write_bytes(
        fixture.path(),
        "tasks/2026-11-20/broken/README.md",
        original.as_bytes(),
    );

    let scan = scan_workspace(&workspace);
    let error = update_task_body(&workspace, &scan.tasks[0], "# Fixed?\n").unwrap_err();
    assert_eq!(error.code(), "invalid_metadata");
    assert!(error.to_string().contains("unclosed YAML frontmatter"));
    assert_eq!(fs::read_to_string(&readme).unwrap(), original);
}

#[test]
fn rejects_missing_readme_and_symlinked_readme() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let missing_dir = fixture.path().join("tasks/2026-11-20/missing");
    fs::create_dir_all(&missing_dir).unwrap();
    let scan_task = awm_core::TaskSummary {
        id: "trace:2026-11-20/missing".into(),
        title: "missing".into(),
        date: "2026-11-20".into(),
        created_at: None,
        updated_at: None,
        status: awm_core::TaskStatus::Pending,
        summary: None,
        tags: Vec::new(),
        readme_body: String::new(),
        trace_dir: missing_dir,
        final_count: 0,
        raw_bytes: 0,
        tmp_bytes: 0,
        final_bytes: 0,
        warnings: Vec::new(),
    };
    let error = update_task_body(&workspace, &scan_task, "# New\n").unwrap_err();
    assert_eq!(error.code(), "missing_readme");

    #[cfg(unix)]
    use std::os::unix::fs::symlink as symlink_file;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file;

    let outside = write_bytes(fixture.path(), "outside.md", b"# Outside\n");
    let link_dir = fixture.path().join("tasks/2026-11-20/linked");
    fs::create_dir_all(&link_dir).unwrap();
    let link_readme = link_dir.join("README.md");
    symlink_file(&outside, &link_readme).unwrap();

    let mut linked_task = scan_task;
    linked_task.id = "trace:2026-11-20/linked".into();
    linked_task.trace_dir = link_dir;
    let error = update_task_body(&workspace, &linked_task, "# Overwrite?\n").unwrap_err();
    assert_eq!(error.code(), "unsafe_path");
    assert_eq!(fs::read_to_string(&outside).unwrap(), "# Outside\n");
}

#[test]
fn inserts_newline_when_frontmatter_closing_delimiter_lacks_trailing_newline() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = setup_workspace(fixture.path());
    let original = "---\nstatus: pending\n---";
    let readme = write_bytes(
        fixture.path(),
        "tasks/2026-11-20/tight/README.md",
        original.as_bytes(),
    );

    let scan = scan_workspace(&workspace);
    update_task_body(&workspace, &scan.tasks[0], "# Tight Title\n\nBody\n").unwrap();

    let after = fs::read_to_string(&readme).unwrap();
    assert_eq!(after, "---\nstatus: pending\n---\n# Tight Title\n\nBody\n");
}

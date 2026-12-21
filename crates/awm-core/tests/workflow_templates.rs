use awm_core::{
    instantiate_workflow_template, list_workflow_templates, scan_workflow_templates,
    validate_workflow_id, InstantiateWorkflowOptions, Workspace,
};
use chrono::Local;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

fn write_bytes(root: &Path, relative: &str, bytes: &[u8]) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn write_text(root: &Path, relative: &str, contents: &str) {
    write_bytes(root, relative, contents.as_bytes());
}

fn workspace_fixture() -> (tempfile::TempDir, Workspace) {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("workspace");
    fs::create_dir_all(repo.join("tasks")).unwrap();
    let workspace = Workspace {
        trace_root: Some(repo.join("tasks")),
        ..Workspace::default()
    };
    (temp, workspace)
}

#[cfg(unix)]
fn create_dir_symlink(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn create_dir_symlink(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_dir(target, link).is_ok()
}

#[cfg(unix)]
fn create_file_symlink(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn create_file_symlink(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

#[test]
fn missing_workflows_dir_returns_empty_list_with_warning() {
    let (_temp, workspace) = workspace_fixture();
    let scan = scan_workflow_templates(&workspace);
    assert!(scan.templates.is_empty());
    assert_eq!(scan.warnings.len(), 1);
    assert!(
        scan.warnings[0].contains("workflows"),
        "{:?}",
        scan.warnings
    );
    assert!(list_workflow_templates(&workspace).is_empty());
}

#[test]
fn scan_discovers_templates_metadata_placeholders_and_ignores_non_templates() {
    let (temp, workspace) = workspace_fixture();
    let repo = temp.path().join("workspace");

    // Ordinary file and hidden dir must be ignored.
    write_text(
        &repo,
        "workflows/README.md",
        "# Workflows Index\nNot a template.",
    );
    write_text(&repo, "workflows/.hidden/workflow.md", "# Hidden\nIgnored.");

    // Full template with frontmatter, title, summary, nested dirs, placeholders, and binary file.
    write_text(
        &repo,
        "workflows/bug-triage/workflow.md",
        "---\nversion: 1\n---\n\n# Bug Triage\n\nReproduce, isolate, and fix {{service}} defects.\nOwner: {{owner}}.\n",
    );
    write_text(
        &repo,
        "workflows/bug-triage/templates/{{workflow_id}}.md",
        "ID={{workflow_id}}\nName={{name}}\nTitle={{title}}\nDate={{date}}\nOwner={{ owner }}\nUnset={{extra}}\n",
    );
    write_text(
        &repo,
        "workflows/bug-triage/scripts/run.sh",
        "echo {{service}} {{not a placeholder}} {{}}\n",
    );
    write_bytes(
        &repo,
        "workflows/bug-triage/assets/icon.bin",
        &[0x00, 0xff, 0xfe, 0x80, 0x01, 0x02],
    );

    // Template without workflow.md falls back to id as title and has no summary.
    write_text(&repo, "workflows/alpha-empty/notes.txt", "plain {{topic}}");

    // Completely empty template dir is still discovered.
    fs::create_dir_all(repo.join("workflows/blank-dir")).unwrap();

    // Symlinked directory in workflows/ and symlinked file inside a template should be skipped.
    let outside = temp.path().join("outside-template");
    write_text(&outside, "workflow.md", "# Outside\nShould not appear.");
    let dir_link = repo.join("workflows/linked-template");
    let created_dir_link = create_dir_symlink(&outside, &dir_link);

    let secret_file = temp.path().join("secret.txt");
    fs::write(&secret_file, "secret {{leak}}").unwrap();
    let file_link = repo.join("workflows/alpha-empty/linked.txt");
    let created_file_link = create_file_symlink(&secret_file, &file_link);

    let scan = scan_workflow_templates(&workspace);
    let ids: Vec<&str> = scan.templates.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, vec!["alpha-empty", "blank-dir", "bug-triage"]);

    let alpha = &scan.templates[0];
    assert_eq!(alpha.title, "alpha-empty");
    assert_eq!(alpha.summary, None);
    assert!(!alpha.has_workflow_md);
    assert_eq!(alpha.file_count, 1);
    assert_eq!(alpha.placeholders, vec!["topic"]);

    let blank = &scan.templates[1];
    assert_eq!(blank.title, "blank-dir");
    assert_eq!(blank.summary, None);
    assert!(!blank.has_workflow_md);
    assert_eq!(blank.file_count, 0);
    assert!(blank.placeholders.is_empty());

    let bug = &scan.templates[2];
    assert_eq!(bug.title, "Bug Triage");
    assert_eq!(
        bug.summary.as_deref(),
        Some("Reproduce, isolate, and fix {{service}} defects. Owner: {{owner}}.")
    );
    assert!(bug.has_workflow_md);
    assert_eq!(bug.file_count, 4);
    assert_eq!(
        bug.placeholders,
        vec![
            "date",
            "extra",
            "name",
            "owner",
            "service",
            "title",
            "workflow_id"
        ]
    );

    if created_dir_link {
        assert!(scan.warnings.iter().any(|w| w.contains("linked-template")));
    }
    if created_file_link {
        assert!(!alpha.placeholders.iter().any(|p| p == "leak"));
        assert!(scan.warnings.iter().any(|w| w.contains("linked.txt")));
    }
}

#[test]
fn instantiate_copies_skeleton_substitutes_placeholders_and_preserves_binary() {
    let (temp, workspace) = workspace_fixture();
    let repo = temp.path().join("workspace");
    let binary_bytes: Vec<u8> = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0xff, 0x00];

    write_text(
        &repo,
        "workflows/demo/workflow.md",
        "# Demo Template\n\nTemplate for {{workflow_id}} ({{title}}) owned by {{owner}}.\n",
    );
    write_text(
        &repo,
        "workflows/demo/templates/{{workflow_id}}.md",
        "id={{workflow_id}}\nname={{name}}\ntitle={{title}}\ndate={{date}}\nowner={{ owner }}\nkeep={{missing}}\n",
    );
    write_bytes(&repo, "workflows/demo/assets/logo.png", &binary_bytes);

    let secret = temp.path().join("secret.txt");
    fs::write(&secret, "do not copy").unwrap();
    let link_created = create_file_symlink(&secret, &repo.join("workflows/demo/skip-me.txt"));

    let mut variables = HashMap::new();
    variables.insert("owner".into(), "alice".into());

    let result = instantiate_workflow_template(
        &workspace,
        &InstantiateWorkflowOptions {
            template_id: "demo".into(),
            name: "my-release".into(),
            title: Some("My Release".into()),
            destination: None,
            variables,
        },
    )
    .unwrap();

    let expected_dest = repo.join("workflows/my-release");
    assert_eq!(result.destination, expected_dest);
    assert_eq!(result.template_id, "demo");
    assert_eq!(result.name, "my-release");
    assert_eq!(result.title, "My Release");
    assert_eq!(result.created_files, 3);
    assert_eq!(result.substituted_files, 2);
    assert_eq!(result.copied_binary_files, 1);
    assert_eq!(result.unresolved_placeholders, vec!["missing"]);
    if link_created {
        assert_eq!(result.skipped_symlinks, 1);
        assert!(!expected_dest.join("skip-me.txt").exists());
    }

    let today = Local::now().format("%Y-%m-%d").to_string();
    let wf_md = fs::read_to_string(expected_dest.join("workflow.md")).unwrap();
    assert!(wf_md.contains("my-release (My Release) owned by alice."));

    let renamed = fs::read_to_string(expected_dest.join("templates/my-release.md")).unwrap();
    assert!(renamed.contains("id=my-release\n"));
    assert!(renamed.contains("name=my-release\n"));
    assert!(renamed.contains("title=My Release\n"));
    assert!(renamed.contains(&format!("date={today}\n")));
    assert!(renamed.contains("owner=alice\n"));
    assert!(renamed.contains("keep={{missing}}\n"));

    let copied_bin = fs::read(expected_dest.join("assets/logo.png")).unwrap();
    assert_eq!(copied_bin, binary_bytes);
}

#[test]
fn instantiate_supports_custom_destination_and_rejects_existing_destination() {
    let (temp, workspace) = workspace_fixture();
    let repo = temp.path().join("workspace");
    write_text(
        &repo,
        "workflows/base/workflow.md",
        "# Base\n\nID={{workflow_id}}\n",
    );

    let custom_dest = temp.path().join("custom-out/new-wf");
    let created = instantiate_workflow_template(
        &workspace,
        &InstantiateWorkflowOptions {
            template_id: "base".into(),
            name: "new-wf".into(),
            title: None,
            destination: Some(custom_dest.clone()),
            variables: HashMap::new(),
        },
    )
    .unwrap();
    assert_eq!(created.destination, custom_dest);
    assert!(custom_dest.join("workflow.md").is_file());

    // Pre-existing directory with marker file must remain untouched.
    let existing = repo.join("workflows/already-here");
    write_text(&existing, "keep.txt", "do not overwrite");
    let err = instantiate_workflow_template(
        &workspace,
        &InstantiateWorkflowOptions {
            template_id: "base".into(),
            name: "already-here".into(),
            title: None,
            destination: None,
            variables: HashMap::new(),
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "destination_exists");
    assert_eq!(
        fs::read_to_string(existing.join("keep.txt")).unwrap(),
        "do not overwrite"
    );
    assert!(!existing.join("workflow.md").exists());

    // Instantiating onto the custom_dest again is also refused.
    let err2 = instantiate_workflow_template(
        &workspace,
        &InstantiateWorkflowOptions {
            template_id: "base".into(),
            name: "new-wf".into(),
            title: None,
            destination: Some(custom_dest),
            variables: HashMap::new(),
        },
    )
    .unwrap_err();
    assert_eq!(err2.code(), "destination_exists");
}

#[test]
fn instantiate_rejects_invalid_names_traversal_missing_template_and_unsafe_var_paths() {
    let (temp, workspace) = workspace_fixture();
    let repo = temp.path().join("workspace");
    write_text(&repo, "workflows/base/workflow.md", "# Base\n");
    write_text(&repo, "workflows/dynamic/{{segment}}.md", "hello");

    for bad in [
        "",
        " ",
        ".",
        "..",
        ".hidden",
        "../escape",
        "a/b",
        "a\\b",
        "bad:name",
        "CON",
        "end.",
    ] {
        assert!(
            validate_workflow_id(bad).is_err(),
            "expected invalid: {bad:?}"
        );
        let err = instantiate_workflow_template(
            &workspace,
            &InstantiateWorkflowOptions {
                template_id: "base".into(),
                name: bad.into(),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), "invalid_workflow_name", "{bad:?}: {err}");
    }

    // Parent traversal in custom destination must be rejected.
    let err = instantiate_workflow_template(
        &workspace,
        &InstantiateWorkflowOptions {
            template_id: "base".into(),
            name: "good".into(),
            destination: Some(repo.join("workflows/../escape")),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "unsafe_path");
    assert!(!repo.join("escape").exists());

    // Destination inside source template must be rejected.
    let err = instantiate_workflow_template(
        &workspace,
        &InstantiateWorkflowOptions {
            template_id: "base".into(),
            name: "nested".into(),
            destination: Some(repo.join("workflows/base/nested")),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "unsafe_path");

    // Non-existent template returns template_not_found.
    let err = instantiate_workflow_template(
        &workspace,
        &InstantiateWorkflowOptions {
            template_id: "missing".into(),
            name: "good".into(),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "template_not_found");

    // Placeholder substitution producing a path separator rolls back cleanly.
    let mut vars = HashMap::new();
    vars.insert("segment".into(), "../bad".into());
    let dest = repo.join("workflows/rollback-check");
    let err = instantiate_workflow_template(
        &workspace,
        &InstantiateWorkflowOptions {
            template_id: "dynamic".into(),
            name: "rollback-check".into(),
            variables: vars,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(err.code(), "unsafe_path");
    assert!(!dest.exists(), "destination should have been rolled back");
}

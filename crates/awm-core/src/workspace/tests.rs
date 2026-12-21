use super::{
    validate_workspace_path, Workspace, WorkspaceConfig, WorkspaceEntry, WorkspaceOptions,
};
use std::fs;
use std::path::Path;

#[test]
fn saved_location_is_discovered_from_the_config_file() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("agent-workspace");
    fs::create_dir_all(repo.join("tasks")).unwrap();
    let config = fixture.path().join("awm/config.toml");

    let mut cfg = WorkspaceConfig::default();
    cfg.add(Some("main"), repo.clone(), true).unwrap();
    cfg.save(&config).unwrap();

    let workspace = Workspace::discover_with(&WorkspaceOptions::default(), Some(config)).unwrap();
    assert_eq!(
        workspace.trace_root,
        Some(fs::canonicalize(repo.join("tasks")).unwrap())
    );
    assert!(workspace.warnings.is_empty());
}

#[test]
fn legacy_single_keys_load_compatibly_and_upgrade_while_preserving_unrelated_keys() {
    let fixture = tempfile::tempdir().unwrap();
    let config = fixture.path().join("config.toml");
    let old_repo = fixture.path().join("old");
    let new_repo = fixture.path().join("new");
    fs::write(
        &config,
        format!(
            "trace_root = {}\ndata_root = '/old/data'\ntheme = 'dark'\n",
            toml_string(&old_repo.join("tasks"))
        ),
    )
    .unwrap();

    let loaded = WorkspaceConfig::load(&config).unwrap();
    assert_eq!(loaded.list().len(), 1);
    assert_eq!(loaded.active_path(), Some(old_repo.as_path()));
    assert_eq!(loaded.active_workspace.as_deref(), Some("old"));

    // Legacy `workspace` key also loads seamlessly.
    let single_cfg = fixture.path().join("single.toml");
    fs::write(
        &single_cfg,
        format!(
            "workspace = {}\ncustom_flag = true\n",
            toml_string(&old_repo)
        ),
    )
    .unwrap();
    let loaded_single = WorkspaceConfig::load(&single_cfg).unwrap();
    assert_eq!(loaded_single.active_path(), Some(old_repo.as_path()));
    assert_eq!(loaded_single.active_workspace.as_deref(), Some("old"));

    let mut upgraded = loaded;
    upgraded.add(Some("new"), new_repo.clone(), true).unwrap();
    upgraded.save(&config).unwrap();

    let saved = WorkspaceConfig::load(&config).unwrap();
    assert_eq!(saved.list().len(), 2);
    assert_eq!(saved.active_workspace.as_deref(), Some("new"));
    assert_eq!(saved.active_path(), Some(new_repo.as_path()));

    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("theme = \"dark\""), "{text}");
    assert!(text.contains("active_workspace = \"new\""), "{text}");
    assert!(text.contains("[[workspaces]]"), "{text}");
    assert!(!text.contains("trace_root"), "{text}");
    assert!(!text.contains("data_root"), "{text}");
    assert!(!text.contains("\nworkspace ="), "{text}");
}

#[test]
fn multi_workspace_add_switch_remove_and_duplicate_checks() {
    let fixture = tempfile::tempdir().unwrap();
    let first = fixture.path().join("alpha");
    let second = fixture.path().join("beta");
    let third = fixture.path().join("gamma");
    for repo in [&first, &second, &third] {
        fs::create_dir_all(repo.join("tasks")).unwrap();
    }

    let mut cfg = WorkspaceConfig::default();
    let added1 = cfg.add(None, first.clone(), false).unwrap();
    assert_eq!(added1.name, "alpha");
    // First entry automatically becomes active.
    assert_eq!(cfg.active_workspace.as_deref(), Some("alpha"));

    // Duplicate path and duplicate name are rejected.
    assert_eq!(
        cfg.add(Some("dup-path"), first.clone(), false)
            .unwrap_err()
            .code,
        "duplicate_workspace"
    );
    assert_eq!(
        cfg.add(Some("alpha"), second.clone(), false)
            .unwrap_err()
            .code,
        "duplicate_workspace"
    );

    let added2 = cfg.add(Some("work"), second.clone(), false).unwrap();
    assert_eq!(added2.name, "work");
    assert_eq!(cfg.active_workspace.as_deref(), Some("alpha"));

    // Activate by path, then add & activate third.
    let switched = cfg.set_active(&second.display().to_string()).unwrap();
    assert_eq!(switched.name, "work");
    assert_eq!(cfg.active_path(), Some(second.as_path()));

    cfg.add(Some("personal"), third.clone(), true).unwrap();
    assert_eq!(cfg.active_workspace.as_deref(), Some("personal"));
    assert_eq!(cfg.list().len(), 3);

    // Removing the active entry falls back to the first remaining entry.
    let removed = cfg.remove("personal").unwrap();
    assert_eq!(removed.name, "personal");
    assert_eq!(cfg.active_workspace.as_deref(), Some("alpha"));

    // Removing by path works.
    let removed2 = cfg.remove(&second.display().to_string()).unwrap();
    assert_eq!(removed2.name, "work");
    assert_eq!(cfg.list().len(), 1);

    // Removing the last entry leaves active_workspace empty.
    cfg.remove("alpha").unwrap();
    assert!(cfg.list().is_empty());
    assert_eq!(cfg.active_workspace, None);
    assert_eq!(cfg.active_path(), None);

    // Missing targets fail with workspace_not_found.
    assert_eq!(
        cfg.set_active("missing").unwrap_err().code,
        "workspace_not_found"
    );
    assert_eq!(
        cfg.remove("missing").unwrap_err().code,
        "workspace_not_found"
    );
}

#[test]
fn validate_workspace_path_checks_directory_and_tasks_subdir() {
    let fixture = tempfile::tempdir().unwrap();
    let missing = fixture.path().join("nope");
    assert_eq!(
        validate_workspace_path(&missing).unwrap_err().code,
        "invalid_path"
    );

    let no_tasks = fixture.path().join("empty");
    fs::create_dir_all(&no_tasks).unwrap();
    assert_eq!(
        validate_workspace_path(&no_tasks).unwrap_err().code,
        "invalid_path"
    );

    let valid = fixture.path().join("repo");
    fs::create_dir_all(valid.join("tasks")).unwrap();
    let resolved = validate_workspace_path(&valid).unwrap();
    assert!(resolved.is_absolute());
}

#[test]
fn explicit_workspace_option_overrides_configured_active_entry() {
    let fixture = tempfile::tempdir().unwrap();
    let active_repo = fixture.path().join("active-repo");
    let override_repo = fixture.path().join("override-repo");
    fs::create_dir_all(active_repo.join("tasks")).unwrap();
    fs::create_dir_all(override_repo.join("tasks")).unwrap();

    let config_path = fixture.path().join("config.toml");
    let cfg = WorkspaceConfig {
        workspaces: vec![WorkspaceEntry {
            name: "active".into(),
            path: active_repo,
        }],
        active_workspace: Some("active".into()),
    };
    cfg.save(&config_path).unwrap();

    let ws = Workspace::discover_with(
        &WorkspaceOptions {
            workspace: Some(override_repo.clone()),
        },
        Some(config_path),
    )
    .unwrap();
    assert_eq!(
        ws.trace_root,
        Some(fs::canonicalize(override_repo.join("tasks")).unwrap())
    );
}

#[test]
fn saving_creates_missing_parent_directories() {
    let fixture = tempfile::tempdir().unwrap();
    let config = fixture.path().join("awm/config.toml");

    assert_eq!(
        WorkspaceConfig::load(&config).unwrap(),
        WorkspaceConfig::default()
    );
    WorkspaceConfig::default().save(&config).unwrap();
    assert!(config.is_file());
    assert_eq!(fs::read_to_string(&config).unwrap(), "");
    assert_eq!(
        WorkspaceConfig::load(&config).unwrap(),
        WorkspaceConfig::default()
    );
}

#[test]
fn unparseable_and_duplicate_name_configs_are_reported_and_left_untouched() {
    let fixture = tempfile::tempdir().unwrap();
    let config = fixture.path().join("config.toml");
    fs::write(&config, "workspace = [broken").unwrap();

    let error = WorkspaceConfig::load(&config).expect_err("expected load error");
    assert_eq!(error.code, "invalid_config");
    assert_eq!(error.path.as_deref(), Some(config.as_path()));

    let error = WorkspaceConfig::default()
        .save(&config)
        .expect_err("expected save error");
    assert_eq!(error.code, "invalid_config");
    assert_eq!(fs::read_to_string(&config).unwrap(), "workspace = [broken");

    let dup = fixture.path().join("dup.toml");
    fs::write(
        &dup,
        "[[workspaces]]\nname = 'a'\npath = '/one'\n[[workspaces]]\nname = 'a'\npath = '/two'\n",
    )
    .unwrap();
    assert_eq!(
        WorkspaceConfig::load(&dup).unwrap_err().code,
        "invalid_config"
    );
}

fn toml_string(path: &Path) -> String {
    format!("'{}'", path.display())
}

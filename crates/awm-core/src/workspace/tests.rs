use super::{Workspace, WorkspaceConfig, WorkspaceOptions};
use std::fs;
use std::path::Path;

#[test]
fn saved_location_is_discovered_from_the_config_file() {
    let fixture = tempfile::tempdir().unwrap();
    let repo = fixture.path().join("agent-workspace");
    fs::create_dir_all(repo.join("tasks")).unwrap();
    let config = fixture.path().join("awm/config.toml");

    WorkspaceConfig {
        workspace: Some(repo.clone()),
    }
    .save(&config)
    .unwrap();

    let workspace = Workspace::discover_with(&WorkspaceOptions::default(), Some(config)).unwrap();
    assert_eq!(
        workspace.trace_root,
        Some(fs::canonicalize(repo.join("tasks")).unwrap())
    );
    assert!(workspace.warnings.is_empty());
}

#[test]
fn saving_replaces_the_location_and_preserves_unrelated_keys() {
    let fixture = tempfile::tempdir().unwrap();
    let config = fixture.path().join("config.toml");
    let old_repo = fixture.path().join("old");
    let new_repo = fixture.path().join("new");
    fs::write(
        &config,
        format!(
            "trace_root = {}\ndata_root = '/old/data'\ntheme = 'dark'\n",
            toml_string(&old_repo)
        ),
    )
    .unwrap();

    let loaded = WorkspaceConfig::load(&config).unwrap();
    assert_eq!(loaded.workspace, Some(old_repo));

    WorkspaceConfig {
        workspace: Some(new_repo.clone()),
    }
    .save(&config)
    .unwrap();

    let saved = WorkspaceConfig::load(&config).unwrap();
    assert_eq!(saved.workspace, Some(new_repo));
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("theme = \"dark\""), "{text}");
    assert!(!text.contains("trace_root"), "{text}");
    assert!(!text.contains("data_root"), "{text}");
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
fn unparseable_config_files_are_reported_and_left_untouched() {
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
}

fn toml_string(path: &Path) -> String {
    format!("'{}'", path.display())
}

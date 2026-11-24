use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn fixture() -> tempfile::TempDir {
    let fixture = tempfile::tempdir().unwrap();
    fs::create_dir(fixture.path().join("home")).unwrap();
    fs::create_dir(fixture.path().join("cwd")).unwrap();
    fixture
}

fn awm(fixture: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_awm"));
    command
        .current_dir(fixture.join("cwd"))
        .env_remove("AGENT_WORKSPACE_REPO")
        .env_remove("AGENT_WORKSPACE_DATA_ROOT")
        .env_remove("AGENT_WORKSPACE_CONFIG")
        .env("HOME", fixture.join("home"))
        .env("XDG_DATA_HOME", fixture.join("local-data"))
        .env("APPDATA", fixture.join("appdata"))
        .env("LOCALAPPDATA", fixture.join("local-appdata"));
    command
}

#[test]
fn list_returns_a_structured_error_when_both_roots_are_missing() {
    let fixture = fixture();
    let output = awm(fixture.path())
        .args(["list", "--json"])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["schema_version"], 1);
    assert_eq!(envelope["error"]["code"], "workspace_not_found");
    assert_eq!(envelope["workspace"]["trace_root"], Value::Null);
    assert_eq!(envelope["workspace"]["data_root"], Value::Null);
    assert_eq!(envelope["data"], Value::Null);
}

#[test]
fn list_reports_trace_tasks_in_json_and_the_human_readable_table() {
    let fixture = fixture();
    let cwd = fixture.path().join("cwd");
    let task = cwd.join("tasks/2026-10-04/demo");
    fs::create_dir_all(task.join("final")).unwrap();
    fs::create_dir(cwd.join("workflows")).unwrap();
    fs::write(
        task.join("README.md"),
        "# Fixture Task\n- **Date**: 2026-10-04\n- **Status**: Done\n",
    )
    .unwrap();
    fs::write(task.join("final/report.txt"), "example").unwrap();

    let output = awm(fixture.path())
        .args(["list", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["schema_version"], 1);
    assert_eq!(
        envelope["workspace"]["trace_root"],
        fs::canonicalize(cwd.join("tasks"))
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert_eq!(envelope["workspace"]["data_root"], Value::Null);
    assert_eq!(
        envelope["warnings"],
        serde_json::json!(["Data Root was not found"])
    );
    assert_eq!(envelope["data"][0]["id"], "trace:2026-10-04/demo");
    assert_eq!(envelope["data"][0]["title"], "Fixture Task");
    assert_eq!(envelope["data"][0]["source"], "trace");
    assert_eq!(envelope["data"][0]["status"], "completed");
    assert_eq!(envelope["data"][0]["final_count"], 1);
    assert_eq!(envelope["data"][0]["final_bytes"], 7);

    let table = awm(fixture.path()).arg("list").output().unwrap();
    assert!(table.status.success());
    let table = String::from_utf8(table.stdout).unwrap();
    assert!(table.contains("STATUS"));
    assert!(table.contains("trace:2026-10-04/demo"));
    assert!(table.contains("Fixture Task"));
}

#[test]
fn explicit_roots_and_configuration_override_environment_and_defaults() {
    let fixture = fixture();
    let fixture = fixture.path();
    let cli_repo = fixture.join("cli-repo");
    let env_repo = fixture.join("env-repo");
    let toml_trace = fixture.join("configured-tasks");
    let cli_data = fixture.join("cli-data");
    let env_data = fixture.join("env-data");
    let toml_data = fixture.join("toml-data");
    let cli_json_data = fixture.join("cli-json-data");
    let env_json_data = fixture.join("env-json-data");
    let default_json_data = fixture.join("default-json-data");
    let cli_json = fixture.join("cli-workspace.json");
    let env_json = fixture.join("env-workspace.json");
    let default_data = default_data_path(fixture);
    let default_json = default_data.join("config/workspace.json");

    for path in [
        cli_repo.join("tasks"),
        env_repo.join("tasks"),
        fixture.join("cwd/tasks"),
        fixture.join("cwd/workflows"),
        toml_trace.clone(),
        cli_data.clone(),
        env_data.clone(),
        toml_data.clone(),
        cli_json_data.clone(),
        env_json_data.clone(),
        default_json_data.clone(),
        default_data.join("config"),
    ] {
        fs::create_dir_all(path).unwrap();
    }
    for (config, data_root) in [
        (&cli_json, &cli_json_data),
        (&env_json, &env_json_data),
        (&default_json, &default_json_data),
    ] {
        fs::write(
            config,
            serde_json::json!({"data_root": data_root}).to_string(),
        )
        .unwrap();
    }

    #[cfg(windows)]
    let toml = fixture.join("appdata/awm/config.toml");
    #[cfg(not(windows))]
    let toml = fixture.join("home/.config/awm/config.toml");
    fs::create_dir_all(toml.parent().unwrap()).unwrap();
    fs::write(
        &toml,
        format!("trace_root = {toml_trace:?}\ndata_root = {toml_data:?}\n"),
    )
    .unwrap();

    assert_roots(
        awm(fixture)
            .env("AGENT_WORKSPACE_REPO", &env_repo)
            .env("AGENT_WORKSPACE_DATA_ROOT", &env_data)
            .args(["--workspace", cli_repo.to_str().unwrap()])
            .args(["--data-root", cli_data.to_str().unwrap()]),
        &cli_repo.join("tasks"),
        &cli_data,
    );
    assert_roots(
        awm(fixture)
            .env("AGENT_WORKSPACE_REPO", &env_repo)
            .env("AGENT_WORKSPACE_DATA_ROOT", &env_data),
        &env_repo.join("tasks"),
        &env_data,
    );
    assert_roots(&mut awm(fixture), &toml_trace, &toml_data);

    fs::remove_file(toml).unwrap();
    let cwd_trace = fixture.join("cwd/tasks");
    assert_roots(
        awm(fixture)
            .env("AGENT_WORKSPACE_CONFIG", &env_json)
            .args(["--config", cli_json.to_str().unwrap()]),
        &cwd_trace,
        &cli_json_data,
    );
    assert_roots(
        awm(fixture).env("AGENT_WORKSPACE_CONFIG", &env_json),
        &cwd_trace,
        &env_json_data,
    );
    assert_roots(&mut awm(fixture), &cwd_trace, &default_json_data);

    fs::remove_file(default_json).unwrap();
    assert_roots(&mut awm(fixture), &cwd_trace, &default_data);
}

fn default_data_path(fixture: &Path) -> std::path::PathBuf {
    #[cfg(windows)]
    let data = fixture.join("local-appdata");
    #[cfg(target_os = "macos")]
    let data = fixture.join("home/Library/Application Support");
    #[cfg(not(any(windows, target_os = "macos")))]
    let data = fixture.join("local-data");
    data.join("agent-workspace")
}

fn assert_roots(command: &mut Command, trace_root: &Path, data_root: &Path) {
    let output = command.args(["list", "--json"]).output().unwrap();
    assert!(output.status.success());
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        envelope["workspace"]["trace_root"],
        serde_json::json!(fs::canonicalize(trace_root).unwrap())
    );
    assert_eq!(
        envelope["workspace"]["data_root"],
        serde_json::json!(fs::canonicalize(data_root).unwrap())
    );
    assert_eq!(envelope["warnings"], serde_json::json!([]));
}

#[test]
fn list_accepts_a_data_root_without_a_trace_root() {
    let fixture = fixture();
    let data_root = fixture.path().join("data");
    fs::create_dir(&data_root).unwrap();
    fs::create_dir(fixture.path().join("cwd/tasks")).unwrap();

    let output = awm(fixture.path())
        .args(["list", "--json", "--data-root"])
        .arg(&data_root)
        .output()
        .unwrap();
    assert!(output.status.success());
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["workspace"]["trace_root"], Value::Null);
    assert_eq!(
        envelope["workspace"]["data_root"],
        serde_json::json!(fs::canonicalize(data_root).unwrap())
    );
    assert_eq!(
        envelope["warnings"],
        serde_json::json!(["Trace Root was not found"])
    );
    assert_eq!(envelope["data"], serde_json::json!([]));
}

#[test]
fn explicit_invalid_root_paths_fail_even_when_a_workspace_is_discoverable() {
    let fixture = fixture();
    fs::create_dir(fixture.path().join("cwd/tasks")).unwrap();
    fs::create_dir(fixture.path().join("cwd/workflows")).unwrap();
    let not_a_directory = fixture.path().join("file.txt");
    fs::write(&not_a_directory, "fixture").unwrap();
    for (flag, path) in [
        ("--workspace", fixture.path().join("home")), // exists without tasks/
        ("--data-root", not_a_directory),
    ] {
        let output = awm(fixture.path())
            .args(["list", "--json", flag])
            .arg(&path)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{flag}");
        let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(envelope["schema_version"], 1);
        assert_eq!(envelope["error"]["code"], "invalid_path");
        assert_eq!(envelope["error"]["path"], serde_json::json!(path));
        assert!(envelope["error"]["message"]
            .as_str()
            .unwrap()
            .contains(flag));
    }
}

#[test]
fn missing_explicit_runtime_config_respects_root_precedence_and_fallback() {
    let fixture = fixture();
    let path = fixture.path();
    let data = path.join("data");
    let config = path.join("missing.json");
    let repo = path.join("cwd");
    fs::create_dir_all(repo.join("tasks")).unwrap();
    fs::create_dir(repo.join("workflows")).unwrap();
    fs::create_dir(&data).unwrap();

    assert_roots(
        awm(path)
            .arg("--workspace")
            .arg(&repo)
            .arg("--data-root")
            .arg(&data)
            .arg("--config")
            .arg(&config),
        &repo.join("tasks"),
        &data,
    );

    let output = awm(path)
        .args(["list", "--json", "--config"])
        .arg(&config)
        .output()
        .unwrap();
    assert!(output.status.success());
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["workspace"]["data_root"], Value::Null);
    let warnings = envelope["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|warning| warning
        .as_str()
        .is_some_and(|warning| warning.contains("--config") && warning.contains("missing.json"))));
    assert!(warnings
        .iter()
        .any(|warning| warning == "Data Root was not found"));
}

#[test]
fn list_filters_all_sources_in_json_and_table_formats() {
    let fixture = fixture();
    let cwd = fixture.path().join("cwd");
    let data = fixture.path().join("data");
    fs::create_dir(cwd.join("workflows")).unwrap();
    let linked_id = "TASK-20261004-120000-a12345fedcba";
    let standalone_id = "TASK-20261004-130000-0123456789ab";
    for (id, title) in [
        (linked_id, "Record Behind Trace"),
        (standalone_id, "Workflow Only"),
    ] {
        let path = data.join("tasks/2026").join(id);
        fs::create_dir_all(&path).unwrap();
        fs::write(
            path.join("task.json"),
            serde_json::json!({
                "id": id, "title": title, "status": "pending", "created_at": "2026-10-04T06:00:00Z"
            })
            .to_string(),
        )
        .unwrap();
    }
    for (name, title, reference) in [
        ("trace", "Trace Only", "无"),
        ("linked", "Linked Title", linked_id),
    ] {
        let path = cwd.join("tasks/2026-10-04").join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("README.md"), format!(
            "# {title}\n- **Date**: 2026-10-04\n- **Status**: pending\n- **Workflow Record**: {reference}\n"
        )).unwrap();
    }
    for (source, id) in [
        ("trace", "trace:2026-10-04/trace"),
        ("workflow", standalone_id),
        ("linked", linked_id),
    ] {
        let mut cmd = awm(fixture.path());
        cmd.args(["list", "--source", source, "--data-root"])
            .arg(&data);
        let table = cmd.output().unwrap();
        assert!(
            table.status.success(),
            "{}",
            String::from_utf8_lossy(&table.stderr)
        );
        let table = String::from_utf8(table.stdout).unwrap();
        assert_eq!(table.lines().count(), 2, "{table}");
        assert!(table.lines().next().unwrap().contains("SOURCE"));
        assert!(table
            .lines()
            .nth(1)
            .unwrap()
            .split_ascii_whitespace()
            .any(|cell| cell == source));
        assert!(table.contains(id), "{table}");

        let output = cmd.arg("--json").output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(envelope["data"].as_array().unwrap().len(), 1);
        assert_eq!(envelope["data"][0]["id"], id);
        assert_eq!(envelope["data"][0]["source"], source);
    }
}

#[test]
fn list_rejects_invalid_months_with_a_clear_error() {
    let fixture = fixture();
    for value in ["2026-00", "2026-13", "2026-1", "2026-10-01", "202A-10"] {
        let output = awm(fixture.path())
            .args(["list", "--month", value])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{value}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("--month"), "{error}");
        assert!(error.contains("expected YYYY-MM"), "{error}");
    }
}

#[test]
fn list_composes_all_filters_in_json_and_the_human_readable_table() {
    let fixture = fixture();
    let cwd = fixture.path().join("cwd");
    let data = fixture.path().join("data");
    fs::create_dir(cwd.join("workflows")).unwrap();

    let matching = "TASK-20261008-120000-000000000001";
    let unfamiliar_status = "TASK-20261002-120000-000000000002";
    for (id, date, status, workflow, scratch_contents) in [
        (matching, "2026-10-08", "pending", "metric", "scratch"),
        (
            unfamiliar_status,
            "2026-10-02",
            "unrecognized",
            "metric",
            "scratch",
        ),
        (
            "TASK-20261004-120000-000000000003",
            "2026-10-04",
            "completed",
            "metric",
            "scratch",
        ),
        (
            "TASK-20260904-120000-000000000004",
            "2026-09-04",
            "pending",
            "metric",
            "scratch",
        ),
        (
            "TASK-20261004-120000-000000000005",
            "2026-10-04",
            "pending",
            "other",
            "scratch",
        ),
        (
            "TASK-20261004-120000-000000000006",
            "2026-10-04",
            "pending",
            "metric",
            "",
        ),
    ] {
        let path = data.join("tasks/2026").join(id);
        let scratch = path.join("runs/demo/scratch");
        fs::create_dir_all(&scratch).unwrap();
        fs::write(scratch.join("output.txt"), scratch_contents).unwrap();
        fs::write(scratch.join("README.MD"), "protected").unwrap();
        fs::write(
            path.join("task.json"),
            serde_json::json!({
                "id": id, "title": "Workflow Record", "status": status, "workflow": workflow,
                "created_at": format!("{date}T12:00:00Z")
            })
            .to_string(),
        )
        .unwrap();
    }

    let trace = cwd.join("tasks/2026-10-04/metric");
    fs::create_dir_all(trace.join("tmp")).unwrap();
    fs::write(trace.join("tmp/draft.txt"), "scratch").unwrap();
    fs::write(
        trace.join("README.md"),
        "# Trace with metric details\n- **Date**: 2026-10-04\n- **Status**: Pending\n",
    )
    .unwrap();

    let mut command = awm(fixture.path());
    command
        .args([
            "list",
            "--month",
            "2026-10",
            "--source",
            "workflow",
            "--status",
            "pending,unknown",
            "--query",
            "MeTrIc",
            "--has-tmp",
            "--data-root",
        ])
        .arg(&data);
    let table = command.output().unwrap();
    assert!(
        table.status.success(),
        "{}",
        String::from_utf8_lossy(&table.stderr)
    );
    let table = String::from_utf8(table.stdout).unwrap();
    let rows: Vec<_> = table.lines().skip(1).collect();
    assert_eq!(rows.len(), 2, "{table}");
    assert!(rows[0].contains(matching), "{table}");
    assert!(rows[1].contains(unfamiliar_status), "{table}");

    let output = command.arg("--json").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    let tasks = envelope["data"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0]["id"], matching);
    assert_eq!(tasks[1]["id"], unfamiliar_status);
}

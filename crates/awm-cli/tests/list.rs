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
fn list_returns_a_structured_error_when_the_workspace_is_missing() {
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
    assert_eq!(envelope["warnings"], serde_json::json!([]));
    assert_eq!(envelope["data"][0]["id"], "trace:2026-10-04/demo");
    assert_eq!(envelope["data"][0]["title"], "Fixture Task");
    assert!(envelope["data"][0].get("source").is_none());
    assert_eq!(envelope["data"][0]["status"], "completed");
    assert_eq!(envelope["data"][0]["final_count"], 1);
    assert_eq!(envelope["data"][0]["final_bytes"], 7);

    let table = awm(fixture.path()).arg("list").output().unwrap();
    assert!(table.status.success());
    let table = String::from_utf8(table.stdout).unwrap();
    assert!(table.contains("STATUS"));
    assert!(!table.lines().next().unwrap().contains("SOURCE"));
    assert!(table.contains("trace:2026-10-04/demo"));
    assert!(table.contains("Fixture Task"));
}

#[test]
fn workspace_option_and_config_take_precedence_over_fallback() {
    let fixture = fixture();
    let root = fixture.path();
    let cli = root.join("cli-repo");
    let env = root.join("env-repo");
    let saved = root.join("saved-repo");
    let cwd = root.join("cwd");
    let external = root.join("external");
    for repo in [&cli, &env, &saved, &cwd, &external] {
        fs::create_dir_all(repo.join("tasks")).unwrap();
    }
    fs::create_dir(cwd.join("workflows")).unwrap();
    let external_task = external.join("tasks/2026-10-04/external");
    fs::create_dir_all(&external_task).unwrap();
    fs::write(external_task.join("README.md"), "# External task").unwrap();

    #[cfg(windows)]
    let config = root.join("appdata/awm/config.toml");
    #[cfg(not(windows))]
    let config = root.join("home/.config/awm/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        format!("workspace = {saved:?}\ndata_root = {external:?}\n"),
    )
    .unwrap();

    assert_root(
        awm(root)
            .env("AGENT_WORKSPACE_REPO", &env)
            .arg("--workspace")
            .arg(&cli),
        &cli,
    );
    assert_root(awm(root).env("AGENT_WORKSPACE_REPO", &env), &env);
    assert_root(
        awm(root).env("AGENT_WORKSPACE_DATA_ROOT", &external),
        &saved,
    );
    fs::remove_file(config).unwrap();
    assert_root(&mut awm(root), &cwd);
}

fn assert_root(command: &mut Command, repo: &Path) {
    let output = command.args(["list", "--json"]).output().unwrap();
    assert!(output.status.success(), "{:?}", output);
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        envelope["workspace"]["trace_root"],
        serde_json::json!(fs::canonicalize(repo.join("tasks")).unwrap())
    );
    assert_eq!(envelope["data"], serde_json::json!([]));
    assert_eq!(envelope["warnings"], serde_json::json!([]));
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
        ("--workspace", not_a_directory),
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
fn list_rejects_removed_source_flag() {
    let fixture = fixture();
    let output = awm(fixture.path())
        .args(["list", "--source", "trace"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("--source"));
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
    fs::create_dir(cwd.join("workflows")).unwrap();

    let matching = "matching";
    let unfamiliar_status = "unknown";
    for (id, date, status, tag, scratch_contents) in [
        (matching, "2026-10-08", "pending", "metric", "scratch"),
        (
            unfamiliar_status,
            "2026-10-02",
            "unrecognized",
            "metric",
            "scratch",
        ),
        ("excluded-3", "2026-10-04", "completed", "metric", "scratch"),
        ("excluded-4", "2026-09-04", "pending", "metric", "scratch"),
        ("excluded-5", "2026-10-04", "pending", "other", "scratch"),
        ("excluded-6", "2026-10-04", "pending", "metric", ""),
    ] {
        let path = cwd.join("tasks").join(date).join(id);
        let scratch = path.join("runs/demo/scratch");
        fs::create_dir_all(&scratch).unwrap();
        fs::write(scratch.join("output.txt"), scratch_contents).unwrap();
        fs::write(scratch.join("README.MD"), "protected").unwrap();
        fs::write(
            path.join("README.md"),
            format!("---\ndate: {date}\nstatus: {status}\ntags: [{tag}]\n---\n# Task {id}\n"),
        )
        .unwrap();
    }

    let mut command = awm(fixture.path());
    command.args([
        "list",
        "--month",
        "2026-10",
        "--status",
        "pending,unknown",
        "--query",
        "MeTrIc",
        "--has-tmp",
    ]);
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
    assert_eq!(tasks[0]["id"], "trace:2026-10-08/matching");
    assert_eq!(tasks[1]["id"], "trace:2026-10-02/unknown");
}

#[test]
fn list_query_matches_readme_body_case_insensitively_without_leaking_body_or_frontmatter() {
    let fixture = fixture();
    let cwd = fixture.path().join("cwd");
    fs::create_dir(cwd.join("workflows")).unwrap();

    let body_match = cwd.join("tasks/2026-10-08/body-only");
    fs::create_dir_all(&body_match).unwrap();
    fs::write(
        body_match.join("README.md"),
        "---\ntitle: Neutral Task\ndate: 2026-10-08\nstatus: pending\ncustom_note: SecretFmValue\n---\n# Neutral Task\n\n## Details\nInvestigated DeepBodyMarker during triage.\n",
    )
    .unwrap();
    fs::write(body_match.join("notes.txt"), "AttachmentOnlyToken").unwrap();

    let other = cwd.join("tasks/2026-10-09/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(
        other.join("README.md"),
        "---\ntitle: Another Task\ndate: 2026-10-09\nstatus: pending\n---\n# Another Task\n\nNothing relevant here.\n",
    )
    .unwrap();

    // Case-insensitive match on body-only keyword.
    let output = awm(fixture.path())
        .args(["list", "--query", "deepBODYmarker", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    let tasks = envelope["data"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["id"], "trace:2026-10-08/body-only");
    assert!(tasks[0].get("readme_body").is_none());

    // Frontmatter-only custom field and attachment content must not match.
    for query in ["secretfmvalue", "attachmentonlytoken"] {
        let output = awm(fixture.path())
            .args(["list", "--query", query, "--json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{query}");
        let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(envelope["data"], serde_json::json!([]), "{query}");
    }
}

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

fn fixture() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("home")).unwrap();
    fs::create_dir(temp.path().join("cwd")).unwrap();
    temp
}

fn awm(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_awm"));
    cmd.current_dir(root.join("cwd"))
        .env_remove("AGENT_WORKSPACE_REPO")
        .env_remove("AWM_WORKSPACE")
        .env_remove("AWM_TRACE_ROOT")
        .env_remove("AGENT_WORKSPACE_DATA_ROOT")
        .env_remove("AGENT_WORKSPACE_CONFIG")
        .env("HOME", root.join("home"))
        .env("XDG_DATA_HOME", root.join("local-data"))
        .env("APPDATA", root.join("appdata"))
        .env("LOCALAPPDATA", root.join("local-appdata"));
    cmd
}

#[test]
fn workspace_subcommands_work_without_any_initial_workspace_and_manage_lifecycle() {
    let temp = fixture();
    let root = temp.path();

    // Even with zero configured workspaces and empty cwd, `workspace list` succeeds.
    let empty = awm(root)
        .args(["workspace", "list", "--json"])
        .output()
        .unwrap();
    assert!(
        empty.status.success(),
        "{}",
        String::from_utf8_lossy(&empty.stderr)
    );
    let empty_env: Value = serde_json::from_slice(&empty.stdout).unwrap();
    assert_eq!(empty_env["data"]["workspaces"], json!([]));
    assert!(empty_env["data"]["active_workspace"].is_null());

    let empty_text = awm(root).args(["workspaces", "list"]).output().unwrap();
    assert!(empty_text.status.success());
    assert!(String::from_utf8(empty_text.stdout)
        .unwrap()
        .contains("No configured workspaces"));

    // Adding a directory without tasks/ fails with invalid_path.
    let invalid = root.join("not-a-workspace");
    fs::create_dir_all(&invalid).unwrap();
    let bad = awm(root)
        .args(["workspace", "add"])
        .arg(&invalid)
        .arg("--json")
        .output()
        .unwrap();
    assert!(!bad.status.success());
    let bad_env: Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(bad_env["error"]["code"], "invalid_path");

    // Add two valid workspaces.
    let ws1 = root.join("ws-one");
    let ws2 = root.join("ws-two");
    for (ws, title) in [(&ws1, "Task One"), (&ws2, "Task Two")] {
        let task = ws.join("tasks/2026-10-04/demo");
        fs::create_dir_all(&task).unwrap();
        fs::write(
            task.join("README.md"),
            format!("---\ndate: 2026-10-04\nstatus: pending\n---\n# {title}\n"),
        )
        .unwrap();
    }

    let add1 = awm(root)
        .args(["workspace", "add"])
        .arg(&ws1)
        .args(["--name", "one", "--json"])
        .output()
        .unwrap();
    assert!(
        add1.status.success(),
        "{}",
        String::from_utf8_lossy(&add1.stderr)
    );
    let add1_env: Value = serde_json::from_slice(&add1.stdout).unwrap();
    assert_eq!(add1_env["data"]["active_workspace"], "one");
    assert_eq!(add1_env["data"]["entry"]["name"], "one");

    let add2 = awm(root)
        .args(["workspace", "add"])
        .arg(&ws2)
        .args(["--name", "two"])
        .output()
        .unwrap();
    assert!(add2.status.success());

    // List reflects both entries with `one` active.
    let list_out = awm(root).args(["workspace", "list"]).output().unwrap();
    assert!(list_out.status.success());
    let text = String::from_utf8(list_out.stdout).unwrap();
    assert!(text.contains("* one"), "{text}");
    assert!(text.contains("  two"), "{text}");

    // Switch via `switch` alias and verify `awm list` reads from `ws-two`.
    let use_two = awm(root)
        .args(["workspace", "switch", "two", "--json"])
        .output()
        .unwrap();
    assert!(use_two.status.success());
    let use_env: Value = serde_json::from_slice(&use_two.stdout).unwrap();
    assert_eq!(use_env["data"]["active_workspace"], "two");

    let tasks = awm(root).args(["list", "--json"]).output().unwrap();
    assert!(tasks.status.success());
    let tasks_env: Value = serde_json::from_slice(&tasks.stdout).unwrap();
    assert_eq!(tasks_env["data"][0]["title"], "Task Two");

    // Remove `two`; active falls back to `one`.
    let rm_two = awm(root)
        .args(["workspace", "remove", "two", "--json"])
        .output()
        .unwrap();
    assert!(rm_two.status.success());
    let rm_env: Value = serde_json::from_slice(&rm_two.stdout).unwrap();
    assert_eq!(rm_env["data"]["active_workspace"], "one");

    let tasks_after = awm(root).args(["list", "--json"]).output().unwrap();
    let tasks_after_env: Value = serde_json::from_slice(&tasks_after.stdout).unwrap();
    assert_eq!(tasks_after_env["data"][0]["title"], "Task One");
}

#[test]
fn env_overrides_take_precedence_over_configured_active_workspace() {
    let temp = fixture();
    let root = temp.path();
    let configured = root.join("configured");
    let env_ws = root.join("env-ws");
    let trace_override = root.join("trace-override");
    for repo in [&configured, &env_ws, &trace_override] {
        fs::create_dir_all(repo.join("tasks")).unwrap();
    }

    awm(root)
        .args(["workspace", "add"])
        .arg(&configured)
        .args(["--name", "cfg", "--activate"])
        .output()
        .unwrap();

    // AWM_WORKSPACE overrides configured active workspace.
    let list_override = awm(root)
        .env("AWM_WORKSPACE", &env_ws)
        .args(["workspace", "list", "--json"])
        .output()
        .unwrap();
    assert!(list_override.status.success());
    let env_json: Value = serde_json::from_slice(&list_override.stdout).unwrap();
    assert_eq!(env_json["data"]["active_workspace"], "cfg");
    assert_eq!(env_json["data"]["override_source"]["kind"], "env_var");
    assert_eq!(env_json["data"]["override_source"]["var"], "AWM_WORKSPACE");
    assert_eq!(
        env_json["workspace"]["trace_root"],
        json!(fs::canonicalize(env_ws.join("tasks")).unwrap())
    );

    // `awm list` honors AWM_WORKSPACE as well.
    let tasks = awm(root)
        .env("AWM_WORKSPACE", &env_ws)
        .args(["list", "--json"])
        .output()
        .unwrap();
    assert!(tasks.status.success());
    let tasks_json: Value = serde_json::from_slice(&tasks.stdout).unwrap();
    assert_eq!(
        tasks_json["workspace"]["trace_root"],
        json!(fs::canonicalize(env_ws.join("tasks")).unwrap())
    );

    // `awm workspace use` warns when an env var overrides the saved active item.
    let switched = awm(root)
        .env("AWM_TRACE_ROOT", trace_override.join("tasks"))
        .args(["workspace", "use", "cfg", "--json"])
        .output()
        .unwrap();
    assert!(switched.status.success());
    let switched_json: Value = serde_json::from_slice(&switched.stdout).unwrap();
    assert!(switched_json["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains("AWM_TRACE_ROOT")));

    // AWM_TRACE_ROOT pointing directly at tasks/ is resolved to its parent repo.
    let tasks_trace = awm(root)
        .env("AWM_TRACE_ROOT", trace_override.join("tasks"))
        .args(["list", "--json"])
        .output()
        .unwrap();
    assert!(tasks_trace.status.success());
    let trace_json: Value = serde_json::from_slice(&tasks_trace.stdout).unwrap();
    assert_eq!(
        trace_json["workspace"]["trace_root"],
        json!(fs::canonicalize(trace_override.join("tasks")).unwrap())
    );
}

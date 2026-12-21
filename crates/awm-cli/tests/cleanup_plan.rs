use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn write(root: &Path, relative: &str, contents: &str) -> std::path::PathBuf {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, contents).unwrap();
    path
}

#[test]
fn cleanup_plan_reports_candidates_and_reasons_without_changing_files() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let trace = root.join("repo/tasks/2026-10-04/current");
    let data = root.join("repo");
    write(
        &trace,
        "README.md",
        "# Current\n- **Date**: 2026-10-04\n- **Status**: in_progress\n",
    );
    write(&trace, "tmp/draft.txt", "draft");
    write(&trace, "tmp/output/report.txt", "keep this");
    write(&data, "cache/download.zip", "archive");
    write(&data, "tmp/tiny", "a");
    let mut command = Command::new(env!("CARGO_BIN_EXE_awm"));
    command
        .current_dir(root)
        .args([
            "cleanup-plan",
            "--month",
            "2026-10",
            "--min-bytes",
            "5",
            "--workspace",
        ])
        .arg(root.join("repo"))
        .env_remove("AGENT_WORKSPACE_CONFIG");

    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let table = String::from_utf8(output.stdout).unwrap();
    assert!(table.contains("safe") && table.contains("download.zip"));
    assert!(table.contains("Total reclaimable bytes: 7"));
    assert!(!table.contains("draft.txt"));

    let output = command.arg("--include-risky").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let table = String::from_utf8(output.stdout).unwrap();
    assert!(table.contains("review_required") && table.contains("in_progress"));
    assert!(table.contains("Total reclaimable bytes: 12"));

    let output = command.arg("--json").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["schema_version"], 1);
    assert_eq!(
        envelope["workspace"]["trace_root"],
        serde_json::json!(data.join("tasks").canonicalize().unwrap())
    );
    assert_eq!(envelope["warnings"], serde_json::json!([]));
    assert_eq!(envelope["data"]["total_reclaimable_bytes"], 12);
    let candidates = envelope["data"]["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    assert_eq!(candidates[0]["safety_level"], "safe");
    assert_eq!(
        candidates[0]["path"],
        serde_json::json!(data.join("cache/download.zip").canonicalize().unwrap())
    );
    assert_eq!(candidates[1]["safety_level"], "review_required");
    assert_eq!(candidates[1]["task_id"], "trace:2026-10-04/current");
    assert!(candidates[1]["reason"]
        .as_str()
        .unwrap()
        .contains("in_progress"));

    assert_eq!(fs::read(trace.join("tmp/draft.txt")).unwrap(), b"draft");
    assert_eq!(
        fs::read(trace.join("tmp/output/report.txt")).unwrap(),
        b"keep this"
    );
    assert_eq!(
        fs::read(data.join("cache/download.zip")).unwrap(),
        b"archive"
    );
    assert_eq!(fs::read(data.join("tmp/tiny")).unwrap(), b"a");
}

#[test]
fn cleanup_alias_subset_filters_cancel_and_forbid_force_flags() {
    use std::io::Write;
    use std::process::Stdio;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let repo = root.join("repo");
    let done = repo.join("tasks/2026-10-04/done");
    let active = repo.join("tasks/2026-10-04/active");
    write(
        &done,
        "README.md",
        "# Done\n- **Date**: 2026-10-04\n- **Status**: completed\n",
    );
    let done_file = write(&done, "tmp/done.tmp", "12345");
    write(
        &active,
        "README.md",
        "# Active\n- **Date**: 2026-10-04\n- **Status**: in_progress\n",
    );
    let active_file = write(&active, "tmp/active.tmp", "1234");
    let cache_file = write(&repo, "cache/item.bin", "123456");

    // `cleanup` alias matches read-only `cleanup-plan --json`.
    let output = Command::new(env!("CARGO_BIN_EXE_awm"))
        .current_dir(root)
        .args(["cleanup", "--global-only", "--json", "--workspace"])
        .arg(&repo)
        .env_remove("AGENT_WORKSPACE_CONFIG")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["data"]["total_reclaimable_bytes"], 6);
    assert_eq!(envelope["data"]["candidates"].as_array().unwrap().len(), 1);

    // `--task` and `--path` narrow read-only selection cleanly.
    let output = Command::new(env!("CARGO_BIN_EXE_awm"))
        .current_dir(root)
        .args([
            "cleanup",
            "--task",
            "trace:2026-10-04/done",
            "--json",
            "--workspace",
        ])
        .arg(&repo)
        .env_remove("AGENT_WORKSPACE_CONFIG")
        .output()
        .unwrap();
    assert!(output.status.success());
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["data"]["candidates"].as_array().unwrap().len(), 1);
    assert_eq!(
        envelope["data"]["candidates"][0]["task_id"],
        "trace:2026-10-04/done"
    );

    // No force/skip-confirmation flags are allowed.
    for forbidden in ["--force", "-y", "--yes"] {
        let output = Command::new(env!("CARGO_BIN_EXE_awm"))
            .current_dir(root)
            .args(["cleanup", "--execute", forbidden, "--workspace"])
            .arg(&repo)
            .env_remove("AGENT_WORKSPACE_CONFIG")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{forbidden}");
    }

    // `--execute` cancels cleanly on rejection and EOF without touching any file.
    for (input, json) in [("n\n", false), ("", true), ("nope\n", true)] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_awm"));
        command
            .current_dir(root)
            .args(["cleanup", "--execute", "--include-risky", "--workspace"])
            .arg(&repo)
            .env_remove("AGENT_WORKSPACE_CONFIG")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if json {
            command.arg("--json");
        }
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("Pending cleanup:"), "{stderr}");
        assert!(stderr.contains("review_required: 1"), "{stderr}");
        if json {
            let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(envelope["data"]["cancelled"], true);
            assert_eq!(envelope["data"]["removed_count"], 0);
        } else {
            let stdout = String::from_utf8(output.stdout).unwrap();
            assert!(stdout.contains("cancelled"), "{stdout}");
        }
        assert!(done_file.exists());
        assert!(active_file.exists());
        assert!(cache_file.exists());
    }
}

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

fn write(root: &Path, relative: &str, contents: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

#[test]
fn cleanup_plan_reports_candidates_and_reasons_without_changing_files() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let trace = root.join("repo/tasks/2026-10-04/current");
    let data = root.join("data");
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
        .arg("--data-root")
        .arg(&data)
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
        envelope["workspace"]["data_root"],
        serde_json::json!(data.canonicalize().unwrap())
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

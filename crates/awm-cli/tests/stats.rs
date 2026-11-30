use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::Command;

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn fixture() -> tempfile::TempDir {
    let fixture = tempfile::tempdir().unwrap();
    for (path, contents) in [
        (
            "repo/tasks/2026-10-01/demo/README.md",
            "# October\n- **Status**: done\n",
        ),
        ("repo/tasks/2026-10-01/demo/final/report.md", "report"),
        ("repo/tasks/2026-10-01/demo/raw/notes.txt", "abc"),
        ("repo/tasks/2026-10-01/demo/tmp/work.txt", "draft"),
        (
            "repo/tasks/2026-11-01/demo/README.md",
            "# November\n- **Status**: pending\n",
        ),
        ("repo/tasks/2026-11-01/demo/tmp/work.txt", "working"),
        ("repo/cache/workflow/value", "cache"),
        ("repo/tmp/workflow/value", "data"),
    ] {
        write(&fixture.path().join(path), contents);
    }
    fixture
}

fn stats(fixture: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_awm"));
    command
        .current_dir(fixture)
        .arg("stats")
        .arg("--workspace")
        .arg(fixture.join("repo"));
    command
}

#[test]
fn stats_returns_workspace_totals_in_the_json_envelope() {
    let fixture = fixture();
    let output = stats(fixture.path()).arg("--json").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(envelope["schema_version"], 1);
    assert_eq!(
        envelope["workspace"]["trace_root"],
        json!(fixture.path().join("repo/tasks").canonicalize().unwrap())
    );
    assert_eq!(envelope["warnings"], json!([]));
    assert_eq!(
        envelope["data"],
        json!({
            "total_tasks": 2,
            "untagged_tasks": 2,
            "by_tag": [],
            "by_source": {"trace": 2, "workflow": 0, "linked": 0},
            "by_status": {
                "pending": 1, "in_progress": 0, "blocked": 0,
                "completed": 1, "archived": 0, "unknown": 0
            },
            "task_bytes": {"final_bytes": 6, "raw_bytes": 3, "tmp_bytes": 12},
            "global_scratch": {"cache_bytes": 5, "tmp_bytes": 4}
        })
    );
}

#[test]
fn stats_scopes_tasks_to_a_month_and_keeps_global_scratch_totals() {
    let fixture = fixture();
    let output = stats(fixture.path())
        .args(["--month", "2026-10", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let envelope: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        envelope["data"],
        json!({
            "month": "2026-10",
            "total_tasks": 1,
            "untagged_tasks": 1,
            "by_tag": [],
            "by_source": {"trace": 1, "workflow": 0, "linked": 0},
            "by_status": {
                "pending": 0, "in_progress": 0, "blocked": 0,
                "completed": 1, "archived": 0, "unknown": 0
            },
            "task_bytes": {"final_bytes": 6, "raw_bytes": 3, "tmp_bytes": 5},
            "global_scratch": {"cache_bytes": 5, "tmp_bytes": 4}
        })
    );

    let output = stats(fixture.path())
        .args(["--month", "2026-10"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let summary = String::from_utf8(output.stdout).unwrap();
    for line in [
        "Total Tasks (2026-10): 1",
        "  completed: 1",
        "  temporary artifacts: 5",
        "Workspace scratch (bytes)",
        "  cache/: 5",
        "  tmp/: 4",
    ] {
        assert!(summary.lines().any(|actual| actual == line), "{summary}");
    }
}

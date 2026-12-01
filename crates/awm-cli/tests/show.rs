use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

struct WorkspaceFixture {
    root: tempfile::TempDir,
}

impl WorkspaceFixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("tasks")).unwrap();
        Self { root }
    }

    fn write(&self, path: &str, contents: &str) {
        let file = self.root.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }

    fn show(&self, target: impl AsRef<Path>, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_awm"))
            .current_dir(self.root.path())
            .args(["--workspace", ".", "show"])
            .args(args)
            .arg("--")
            .arg(target.as_ref())
            .output()
            .unwrap()
    }
}

fn envelope(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {}", String::from_utf8_lossy(&output.stderr)))
}

#[test]
fn finds_a_trace_by_exact_id_and_by_normalized_relative_directory() {
    let workspace = WorkspaceFixture::new();
    for name in ["demo", "demo-copy"] {
        workspace.write(
            &format!("tasks/2026-10-04/{name}/README.md"),
            "# Task Title\n- **Date**: 2026-10-04\n- **Status**: pending\n",
        );
    }

    for target in [
        "trace:2026-10-04/demo",
        "./tasks/2026-10-04/demo-copy/../demo/",
    ] {
        let output = workspace.show(target, &["--json"]);
        let envelope = envelope(&output);
        assert!(output.status.success());
        assert_eq!(envelope["schema_version"], 1);
        assert_eq!(envelope["data"]["task"]["id"], "trace:2026-10-04/demo");
        assert_eq!(envelope["data"]["task"]["title"], "Task Title");
    }
}

#[test]
fn reports_ambiguous_and_missing_targets_in_both_formats() {
    let workspace = WorkspaceFixture::new();
    for name in ["report", "report-copy"] {
        workspace.write(
            &format!("tasks/2026-10-04/{name}/README.md"),
            "# Task Title\n- **Date**: 2026-10-04\n- **Status**: pending\n",
        );
    }

    let unique = workspace.show("ort-co", &["--json"]);
    assert!(unique.status.success());
    assert_eq!(
        envelope(&unique)["data"]["task"]["id"],
        "trace:2026-10-04/report-copy"
    );

    for (target, code, message) in [
        ("report", "ambiguous_task", "matches multiple Tasks"),
        ("missing", "task_not_found", "was not found"),
    ] {
        let output = workspace.show(target, &["--json"]);
        let envelope = envelope(&output);
        assert!(!output.status.success());
        assert_eq!(envelope["error"]["code"], code);
        assert_eq!(envelope["data"], Value::Null);
        assert!(envelope["workspace"]["trace_root"].is_string());

        let human = workspace.show(target, &[]);
        let stderr = String::from_utf8(human.stderr).unwrap();
        assert!(!human.status.success());
        for diagnostic in [envelope["error"]["message"].as_str().unwrap(), &stderr] {
            assert!(diagnostic.contains(message));
            if target == "report" {
                assert!(diagnostic.contains("trace:2026-10-04/report"));
                assert!(diagnostic.contains("trace:2026-10-04/report-copy"));
            }
        }
    }
}

#[test]
fn shows_readme_metadata_and_current_and_historical_artifacts() {
    let workspace = WorkspaceFixture::new();
    let id = "trace:2026-10-04/demo";
    let readme = "---\ndate: 2026-10-04\nstatus: completed\nworkflow_record: TASK-obsolete\n---\n# Task Title\n\nBody text.\n";
    workspace.write("tasks/2026-10-04/demo/README.md", readme);
    workspace.write("tasks/2026-10-04/demo/task.json", "{malformed");
    workspace.write("tasks/2026-10-04/demo/context.md", "Historical context");
    for (path, contents) in [
        ("final/report.md", "final"),
        ("output/report.md", "historic"),
        ("input/data.txt", "data"),
        ("runs/demo/scratch/work.txt", "work"),
    ] {
        workspace.write(&format!("tasks/2026-10-04/demo/{path}"), contents);
    }

    let output = workspace.show(id, &["--json", "--include-readme"]);
    assert!(output.status.success());
    let envelope_with_readme = envelope(&output);
    assert_eq!(envelope_with_readme["warnings"], serde_json::json!([]));
    let data = &envelope_with_readme["data"];
    let task = &data["task"];
    assert_eq!(task["id"], id);
    assert_eq!(task["status"], "completed");
    assert_eq!(task["warnings"], serde_json::json!([]));
    assert_eq!(data["readme"], readme);
    for field in [
        "source",
        "workflow_type",
        "workflow_record_id",
        "workflow_reference",
        "workflow_dir",
    ] {
        assert!(task.get(field).is_none(), "{field}");
    }
    assert!(data.get("workflow_fields").is_none());

    for (category, paths) in [
        (
            "final_deliverables",
            &[("final/report.md", 5), ("output/report.md", 8)][..],
        ),
        ("raw_inputs", &[("input/data.txt", 4)][..]),
        (
            "temporary_artifacts",
            &[("runs/demo/scratch/work.txt", 4)][..],
        ),
    ] {
        let files = data["files"][category].as_array().unwrap();
        assert_eq!(files.len(), paths.len());
        for (file, (path, bytes)) in files.iter().zip(paths) {
            assert_eq!(
                Path::new(file["relative_path"].as_str().unwrap()),
                Path::new(path)
            );
            assert!(file.get("origin").is_none());
            assert_eq!(file["size_bytes"], *bytes);
            assert!(file["modified_at"].is_string());
        }
    }
    assert!(envelope(&workspace.show(id, &["--json"]))["data"]
        .get("readme")
        .is_none());

    let output = workspace.show(id, &["--include-readme"]);
    assert!(output.status.success());
    let human = String::from_utf8(output.stdout).unwrap();
    for text in [
        "Task Title",
        id,
        "Final deliverables",
        "README.md",
        "Body text.",
    ] {
        assert!(human.contains(text), "{human}");
    }
    for text in ["Source:", "Workflow", "task.json", "Historical context"] {
        assert!(!human.contains(text), "{human}");
    }
}

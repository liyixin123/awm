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
fn shows_linked_task_metadata_and_origin_annotated_files_with_optional_readme() {
    let workspace = WorkspaceFixture::new();
    let id = "TASK-20261004-120000-a12345fedcba";
    let workflow = format!("tasks/2026/{id}");
    let readme = format!(
        "# Task Title\n- **Date**: 2026-10-04\n- **Status**: completed\n- **Workflow Record**: {id}\n\n## Notes\n\nLinked Task body.\n"
    );
    workspace.write("tasks/2026-10-04/demo/README.md", &readme);
    workspace.write("tasks/2026-10-04/demo/final/report.md", "trace");
    workspace.write(&format!("{workflow}/output/report.md"), "workflow");
    workspace.write(
        &format!("{workflow}/task.json"),
        &format!(r#"{{"id":"{id}","status":"completed","workflow":"reporting"}}"#),
    );

    let output = workspace.show(format!("./{workflow}/"), &["--json", "--include-readme"]);
    let envelope_with_readme = envelope(&output);
    assert!(output.status.success());
    let data = &envelope_with_readme["data"];
    assert_eq!(data["task"]["id"], id);
    assert_eq!(data["task"]["source"], "linked");
    assert_eq!(data["task"]["workflow_type"], "reporting");
    assert_eq!(data["readme"], readme);
    let files = data["files"]["final_deliverables"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    for (file, origin, path, bytes) in [
        (&files[0], "trace", "final/report.md", 5),
        (&files[1], "workflow", "output/report.md", 8),
    ] {
        assert_eq!(file["name"], "report.md");
        assert_eq!(
            Path::new(file["relative_path"].as_str().unwrap()),
            Path::new(path)
        );
        assert_eq!(file["origin"], origin);
        assert_eq!(file["size_bytes"], bytes);
        assert!(file["modified_at"].is_string());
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
        "reporting",
        "Final deliverables",
        "[trace]",
        "[workflow]",
        "Linked Task body.",
    ] {
        assert!(human.contains(text), "{human}");
    }
    for path in ["final/report.md", "output/report.md"] {
        let native = path.replace('/', std::path::MAIN_SEPARATOR_STR);
        assert!(
            human.contains(&native.escape_debug().to_string()),
            "{human}"
        );
    }
}

#[test]
fn shows_workflow_context_and_key_task_json_fields_when_requested() {
    let workspace = WorkspaceFixture::new();
    let id = "TASK-20261004-120000-a12345fedcba";
    let workflow = format!("tasks/2026/{id}");
    workspace.write(
        &format!("{workflow}/task.json"),
        &serde_json::json!({
            "schema_version": 1,
            "id": id,
            "title": "Workflow Task",
            "status": "blocked",
            "goal": "Produce the report",
            "scope": ["This month"],
            "acceptance": ["Review the findings"],
            "outputs": {"report": "output/report.md"},
            "internal_extra": "not part of the overview"
        })
        .to_string(),
    );

    let output = workspace.show(id, &["--include-readme", "--json"]);
    assert!(output.status.success());
    let data = &envelope(&output)["data"];
    assert!(data.get("readme").is_none());
    assert_eq!(data["task"]["summary"], "Produce the report");
    assert_eq!(
        data["workflow_fields"]["scope"],
        serde_json::json!(["This month"])
    );
    assert_eq!(
        data["workflow_fields"]["acceptance"][0],
        "Review the findings"
    );
    assert_eq!(
        data["workflow_fields"]["outputs"]["report"],
        "output/report.md"
    );
    assert!(data["workflow_fields"].get("internal_extra").is_none());

    let markdown = "# Workflow Context\n\nReport context.\n";
    workspace.write(&format!("{workflow}/context.md"), markdown);
    let output = workspace.show(id, &["--include-readme", "--json"]);
    assert!(output.status.success());
    assert_eq!(envelope(&output)["data"]["readme"], markdown);

    let output = workspace.show(id, &["--include-readme"]);
    let human = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success());
    for text in [
        "context.md",
        "Report context.",
        "task.json",
        "Review the findings",
    ] {
        assert!(human.contains(text), "{human}");
    }

    let output = workspace.show(id, &["--json"]);
    let data = &envelope(&output)["data"];
    assert!(data.get("readme").is_none());
    assert!(data.get("workflow_fields").is_none());
}

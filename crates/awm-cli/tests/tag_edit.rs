use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

const TRACE: &str = "tasks/2026-10-04/feature";
const TASK_ID: &str = "TASK-20261004-120000-a12345fedcba";
const README: &str = "---\r\nstatus: pending\r\nupdated_at: 2026-10-04T10:00:00+08:00\r\ntags: [项目, First]\r\nextra: keep # comment\r\n---\r\n# Feature\r\n\r\nBody stays verbatim.\r\n";
const RECORD: &str = r#"{"id":"TASK-20261004-120000-a12345fedcba","status":"pending","tags":["first","record"],"extra":{"keep":true}}"#;

fn write(root: &Path, file: &str, contents: &str) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_awm"))
        .current_dir(root)
        .args(["--workspace", "."])
        .args(args)
        .output()
        .unwrap()
}

fn envelope(root: &Path, output: &Output) -> Value {
    let envelope: Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {output:?}"));
    assert_eq!(envelope["schema_version"], 1);
    assert_eq!(
        envelope["workspace"]["trace_root"],
        json!(root.join("tasks").canonicalize().unwrap())
    );
    assert_eq!(envelope["warnings"], json!([]));
    assert!(output.stderr.is_empty(), "{output:?}");
    envelope
}

#[test]
fn edits_and_clears_colocated_metadata_through_all_target_forms() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let readme_path = format!("{TRACE}/README.md");
    let record_path = format!("{TRACE}/task.json");
    write(root, &readme_path, README);
    write(root, &record_path, RECORD);
    let written_paths = json!([
        root.join(&readme_path).canonicalize().unwrap(),
        root.join(&record_path).canonicalize().unwrap()
    ]);

    for (action, target, args, before, after) in [
        (
            "add",
            TASK_ID,
            vec![" first ", "New", "new", "跟进"],
            json!(["项目", "First", "record"]),
            json!(["项目", "First", "record", "New", "跟进"]),
        ),
        (
            "remove",
            "./tasks/2026-10-04/feature/",
            vec!["FIRST", "跟进"],
            json!(["项目", "First", "record", "New", "跟进"]),
            json!(["项目", "record", "New"]),
        ),
        (
            "set",
            "a12345",
            vec!["替换", "Replacement"],
            json!(["项目", "record", "New"]),
            json!(["替换", "Replacement"]),
        ),
        (
            "set",
            TASK_ID,
            vec!["--clear"],
            json!(["替换", "Replacement"]),
            json!([]),
        ),
    ] {
        let args = [vec!["tag", action, target, "--json"], args].concat();
        let output = run(root, &args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        let result = envelope(root, &output);
        assert!(result.get("error").is_none());
        let data = &result["data"];
        let updated_at = data["updated_at"].as_str().unwrap();
        assert_ne!(updated_at, "2026-10-04T10:00:00+08:00");
        assert_eq!(
            data,
            &json!({"before": before, "after": after, "updated_at": updated_at, "written_paths": written_paths})
        );

        let readme = fs::read_to_string(root.join(&readme_path)).unwrap();
        assert!(
            readme.contains(&format!("updated_at: {updated_at}")),
            "{readme}"
        );
        assert!(readme.contains("\r\nextra: keep # comment\r\n"), "{readme}");
        assert!(
            readme.ends_with("---\r\n# Feature\r\n\r\nBody stays verbatim.\r\n"),
            "{readme}"
        );
        let record: Value =
            serde_json::from_slice(&fs::read(root.join(&record_path)).unwrap()).unwrap();
        assert_eq!(
            record,
            json!({"id": TASK_ID, "status": "pending", "extra": {"keep": true}, "tags": after, "updated_at": updated_at})
        );
        let show = run(root, &["show", TASK_ID, "--json"]);
        assert!(show.status.success(), "{show:?}");
        assert_eq!(envelope(root, &show)["data"]["task"]["tags"], after);
    }
}

#[test]
fn text_edit_reports_before_after_and_paths_for_a_trace_only_task() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    write(root, &format!("{TRACE}/README.md"), README);
    let output = run(root, &["tag", "set", "trace:2026-10-04/feature", "New"]);
    assert!(output.status.success(), "{output:?}");
    let human = String::from_utf8(output.stdout).unwrap();
    for expected in [
        "Updated tags for trace:2026-10-04/feature",
        r#"Before: ["项目", "First"]"#,
        r#"After: ["New"]"#,
        "Updated: ",
        "Wrote: ",
        "README.md",
    ] {
        assert!(human.contains(expected), "{human}");
    }
    assert_eq!(human.matches("Wrote: ").count(), 1);
    assert!(!root.join(TRACE).join("task.json").exists());
}

#[test]
fn clap_reports_parameter_conflicts_and_requires_an_explicit_clear() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let path = format!("{TRACE}/README.md");
    write(root, &path, README);
    for (args, fragments) in [
        (
            vec!["list", "--tag", "awm", "--untagged"],
            vec!["--tag", "--untagged", "cannot be used with"],
        ),
        (
            vec!["list", "--tag-mode", "either"],
            vec!["--tag-mode", "all", "any"],
        ),
        (vec!["tag", "set", "feature"], vec!["required", "<TAG>"]),
        (
            vec!["tag", "set", "feature", "awm", "--clear"],
            vec!["--clear", "<TAG>", "cannot be used with"],
        ),
        (vec!["tag", "add", "feature"], vec!["required", "<TAG>"]),
        (vec!["tag", "remove", "feature"], vec!["required", "<TAG>"]),
    ] {
        let output = run(root, &args);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{args:?}: {output:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        for fragment in fragments {
            assert!(error.contains(fragment), "{args:?}: {error}");
        }
    }
    assert_eq!(fs::read_to_string(root.join(path)).unwrap(), README);
}

#[test]
fn edit_failures_return_resolution_or_core_errors_without_writing() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let readme = format!("{TRACE}/README.md");
    let legacy = "tasks/2026-10-04/legacy/README.md";
    let missing = "tasks/2026-10-04/no-readme/README.md";
    let directory = "tasks/2026-10-04/directory/README.md";
    let broken = "tasks/2026-10-04/broken/task.json";
    let workflow = "TASK-20261004-130000-0123456789ab";
    let legacy_contents = "# Legacy\n- **Tags**: old\n";
    let record_contents = format!(r#"{{"id":"{workflow}","status":"pending"}}"#);
    let workflow_path = format!("tasks/2026/{workflow}/task.json");
    for (path, content) in [
        (readme.as_str(), README),
        ("tasks/2026-10-04/feature-copy/README.md", README),
        ("tasks/2026-10-04/broken/README.md", README),
        (legacy, legacy_contents),
        (broken, "{invalid"),
        (workflow_path.as_str(), record_contents.as_str()),
        ("tasks/2026-10-04/no-readme/tmp/draft.txt", "draft"),
    ] {
        write(root, path, content);
    }
    fs::create_dir_all(root.join(directory)).unwrap();

    for (target, tag, code, path, message) in [
        ("absent", "new", "task_not_found", None, "was not found"),
        (
            "feature",
            "new",
            "ambiguous_task",
            None,
            "matches multiple Tasks",
        ),
        (
            "trace:2026-10-04/feature",
            "a,b",
            "invalid_tag",
            Some(readme.as_str()),
            "invalid tag",
        ),
        (
            "legacy",
            "new",
            "missing_frontmatter",
            Some(legacy),
            "migrate README.md",
        ),
        (
            "no-readme",
            "new",
            "missing_readme",
            Some(missing),
            "has no README.md",
        ),
        (
            "broken",
            "new",
            "invalid_metadata",
            Some(broken),
            "task.json",
        ),
        (
            "directory",
            "new",
            "unsafe_path",
            Some(directory),
            "ordinary",
        ),
        (workflow, "new", "missing_trace", None, "Task has no Trace"),
    ] {
        let output = run(root, &["tag", "add", target, tag, "--json"]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let failure = envelope(root, &output);
        assert_eq!(failure["data"], Value::Null);
        let error = &failure["error"];
        assert_eq!(error["code"], code, "{error}");
        let description = error["message"].as_str().unwrap();
        assert!(description.contains(message), "{description}");
        if let Some(path) = path {
            let path = root.join(path);
            let expected = path
                .parent()
                .unwrap()
                .canonicalize()
                .unwrap()
                .join(path.file_name().unwrap());
            assert_eq!(error["path"], json!(expected), "{error}");
        } else {
            assert!(error.get("path").is_none(), "{error}");
        }
        if code == "ambiguous_task" {
            assert!(description.contains("\"trace:2026-10-04/feature\""));
            assert!(description.contains("\"trace:2026-10-04/feature-copy\""));
        }
        let human = run(root, &["tag", "add", target, tag]);
        assert_eq!(human.status.code(), Some(1), "{human:?}");
        assert!(human.stdout.is_empty());
        assert!(String::from_utf8(human.stderr).unwrap().contains(message));
    }

    assert_eq!(fs::read_to_string(root.join(readme)).unwrap(), README);
    assert_eq!(
        fs::read_to_string(root.join(legacy)).unwrap(),
        legacy_contents
    );
    assert_eq!(fs::read_to_string(root.join(broken)).unwrap(), "{invalid");
    assert_eq!(
        fs::read_to_string(root.join(workflow_path)).unwrap(),
        record_contents
    );
    assert!(!root.join(missing).exists());
    assert!(root.join(directory).is_dir());
}

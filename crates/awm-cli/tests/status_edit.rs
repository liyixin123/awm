use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const TRACE: &str = "tasks/2026-10-04/feature";
const TASK_ID: &str = "trace:2026-10-04/feature";
const README: &str = "\u{feff}---\r\ntask_status: '待处理' # keep status comment\r\nupdated: 2026-10-04T10:00:00+08:00\r\ntags: [项目]\r\n---\r\n# Feature\r\n\r\nBody stays verbatim.\r\n";

fn write_readme(root: &Path, trace: &str, contents: &str) {
    let path = root.join(trace);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("README.md"), contents).unwrap();
}

fn run(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_awm"))
        .current_dir(root)
        .args(["--workspace", "."])
        .args(args)
        .output()
        .unwrap()
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| panic!("{error}: {output:?}"))
}

#[test]
fn sets_task_status_and_reads_it_back_without_reformatting_the_trace() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    write_readme(root, TRACE, README);

    let output = run(root, &["status", "set", TASK_ID, "已完成", "--json"]);
    assert!(output.status.success(), "{output:?}");
    let envelope = json(&output);
    assert_eq!(envelope["schema_version"], 1);
    let data = &envelope["data"];
    assert_eq!(data["task_id"], TASK_ID);
    assert_eq!(data["before"], "pending");
    assert_eq!(data["after"], "completed");
    let updated_at = data["updated_at"].as_str().unwrap();
    let expected = README
        .replace("task_status: '待处理'", "status: completed")
        .replace(
            "\r\n---\r\n",
            &format!("\r\nupdated_at: {updated_at}\r\n---\r\n"),
        );
    let path = root.join(TRACE).join("README.md");
    assert_eq!(
        data["written_paths"][0],
        path.canonicalize().unwrap().to_str().unwrap()
    );
    assert_eq!(fs::read_to_string(path).unwrap(), expected);

    let show = run(root, &["show", TASK_ID, "--json"]);
    assert!(show.status.success(), "{show:?}");
    let show = json(&show);
    assert_eq!(show["data"]["task"]["status"], "completed");
    assert_eq!(show["data"]["task"]["updated_at"], updated_at);
}

#[test]
fn accepts_all_writable_statuses_and_updates_filters_statistics_and_cleanup() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    write_readme(root, TRACE, "---\ntags: [review]\n---\n# Review\n");
    fs::create_dir(root.join(TRACE).join("tmp")).unwrap();
    fs::write(root.join(TRACE).join("tmp/draft.txt"), "draft").unwrap();

    let mut before = "unknown";
    for (target, input, expected) in [
        (TASK_ID, "WiP", "in_progress"),
        ("./tasks/2026-10-04/feature/", "阻塞", "blocked"),
        ("/feature", "pending", "pending"),
        (TASK_ID, "in_progress", "in_progress"),
        (TASK_ID, "blocked", "blocked"),
        (TASK_ID, "completed", "completed"),
        (TASK_ID, "archived", "archived"),
    ] {
        let output = run(root, &["status", "set", target, input, "--json"]);
        assert!(output.status.success(), "{output:?}");
        let result = json(&output);
        assert_eq!(result["data"]["before"], before);
        assert_eq!(result["data"]["after"], expected);
        before = expected;
    }

    let output = run(root, &["status", "set", TASK_ID, "archived"]);
    assert!(output.status.success(), "{output:?}");
    let message = String::from_utf8(output.stdout).unwrap();
    for expected in [
        TASK_ID,
        "Before: archived",
        "After: archived",
        "Updated:",
        "README.md",
    ] {
        assert!(message.contains(expected), "{message}");
    }

    let list = json(&run(root, &["list", "--status", "archived", "--json"]));
    assert_eq!(list["data"][0]["id"], TASK_ID);
    let stats = json(&run(root, &["stats", "--json"]));
    assert_eq!(stats["data"]["by_tag"][0]["by_status"]["archived"], 1);
    let cleanup = json(&run(root, &["cleanup-plan", "--json"]));
    assert_eq!(cleanup["data"]["candidates"][0]["task_id"], TASK_ID);
    assert_eq!(cleanup["data"]["candidates"][0]["safety_level"], "safe");
    assert_eq!(cleanup["data"]["total_reclaimable_bytes"], 5);
}

#[test]
fn returns_structured_errors_without_writing() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let second = "tasks/2026-10-05/feature";
    write_readme(root, TRACE, README);
    write_readme(root, second, "# Legacy\n- **Status**: done\n");

    for (target, status, code) in [
        (TASK_ID, "unknown", "invalid_status"),
        (TASK_ID, "typo", "invalid_status"),
        ("missing", "completed", "task_not_found"),
        ("/feature", "completed", "ambiguous_task"),
        (
            "trace:2026-10-05/feature",
            "completed",
            "missing_frontmatter",
        ),
    ] {
        let output = run(root, &["status", "set", target, status, "--json"]);
        assert!(!output.status.success(), "{output:?}");
        let envelope = json(&output);
        assert!(envelope["data"].is_null());
        assert_eq!(envelope["error"]["code"], code);
        if code == "missing_frontmatter" {
            assert!(envelope["error"]["message"]
                .as_str()
                .unwrap()
                .contains("migrate"));
        }
    }
    assert_eq!(
        fs::read_to_string(root.join(TRACE).join("README.md")).unwrap(),
        README
    );
    assert_eq!(
        fs::read_to_string(root.join(second).join("README.md")).unwrap(),
        "# Legacy\n- **Status**: done\n",
    );
}

#[test]
fn missing_status_arguments_use_the_json_error_envelope() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    write_readme(root, TRACE, README);
    for (args, missing) in [
        (&["status", "set", "--json"][..], "<target>"),
        (&["status", "set", TASK_ID, "--json"][..], "<status>"),
    ] {
        let output = run(root, args);
        assert!(!output.status.success(), "{output:?}");
        let envelope = json(&output);
        assert!(envelope["data"].is_null());
        assert_eq!(envelope["error"]["code"], "missing_argument");
        assert!(envelope["error"]["message"]
            .as_str()
            .unwrap()
            .contains(missing));
    }
    assert_eq!(
        fs::read_to_string(root.join(TRACE).join("README.md")).unwrap(),
        README
    );
}

use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

struct WorkspaceFixture(tempfile::TempDir);

impl WorkspaceFixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("tasks")).unwrap();
        Self(root)
    }

    fn write(&self, path: &str, contents: &str) -> PathBuf {
        let path = self.0.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_awm"))
            .current_dir(self.0.path())
            .args(["--workspace", "."])
            .args(args)
            .output()
            .unwrap()
    }

    fn envelope(&self, output: &Output) -> Value {
        let envelope: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{error}: {output:?}"));
        assert_eq!(envelope["schema_version"], 1);
        assert_eq!(
            envelope["workspace"]["trace_root"],
            json!(self.0.path().join("tasks").canonicalize().unwrap())
        );
        assert!(envelope["warnings"].is_array());
        envelope
    }
}

#[test]
fn workflows_list_outputs_text_and_json_and_ignores_readme() {
    let ws = WorkspaceFixture::new();
    ws.write("workflows/README.md", "# Index\nNot a template.");
    ws.write(
        "workflows/bug-fix/workflow.md",
        "# Bug Fix\n\nFix regressions in {{service}}.\n",
    );
    ws.write(
        "workflows/bug-fix/templates/checklist.md",
        "Check {{workflow_id}} for {{owner}}\n",
    );

    let json_out = ws.run(&["workflows", "list", "--json"]);
    assert!(
        json_out.status.success(),
        "{}",
        String::from_utf8_lossy(&json_out.stderr)
    );
    let env = ws.envelope(&json_out);
    assert!(env.get("error").is_none());
    let templates = env["data"].as_array().unwrap();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0]["id"], "bug-fix");
    assert_eq!(templates[0]["title"], "Bug Fix");
    assert_eq!(templates[0]["summary"], "Fix regressions in {{service}}.");
    assert_eq!(templates[0]["file_count"], 2);
    assert_eq!(templates[0]["has_workflow_md"], true);
    assert_eq!(
        templates[0]["placeholders"],
        json!(["owner", "service", "workflow_id"])
    );

    let text_out = ws.run(&["workflows", "list"]);
    assert!(text_out.status.success());
    let text = String::from_utf8(text_out.stdout).unwrap();
    assert!(text.contains("bug-fix"), "{text}");
    assert!(text.contains("Bug Fix"), "{text}");
    assert!(text.contains("{{service}}"), "{text}");
    assert!(text.contains("Fix regressions"), "{text}");
}

#[test]
fn workflows_list_without_workflows_dir_succeeds_with_warning() {
    let ws = WorkspaceFixture::new();
    let out = ws.run(&["workflows", "list", "--json"]);
    assert!(out.status.success());
    let env = ws.envelope(&out);
    assert_eq!(env["data"], json!([]));
    assert!(!env["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn workflows_init_creates_workflow_substitutes_vars_and_rejects_existing() {
    let ws = WorkspaceFixture::new();
    ws.write(
        "workflows/release/workflow.md",
        "# Release Flow\n\nRelease {{title}} ({{workflow_id}}) for {{service}} by {{owner}}.\n",
    );
    ws.write(
        "workflows/release/templates/{{workflow_id}}.md",
        "owner={{owner}}\nservice={{service}}\n",
    );

    let out = ws.run(&[
        "workflows",
        "init",
        "release",
        "wsi-release",
        "--title",
        "WSI Release",
        "--var",
        "service=wsi-api",
        "--var",
        "owner=team-a",
        "--json",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let env = ws.envelope(&out);
    assert!(env.get("error").is_none());
    assert_eq!(env["data"]["template_id"], "release");
    assert_eq!(env["data"]["name"], "wsi-release");
    assert_eq!(env["data"]["title"], "WSI Release");
    assert_eq!(env["data"]["created_files"], 2);
    assert_eq!(env["data"]["substituted_files"], 2);
    assert_eq!(env["data"]["unresolved_placeholders"], json!([]));

    let created = ws.0.path().join("workflows/wsi-release");
    let wf_md = fs::read_to_string(created.join("workflow.md")).unwrap();
    assert!(wf_md.contains("WSI Release (wsi-release) for wsi-api by team-a."));
    let tmpl = fs::read_to_string(created.join("templates/wsi-release.md")).unwrap();
    assert_eq!(tmpl, "owner=team-a\nservice=wsi-api\n");

    // Existing destination must fail with non-zero exit code and standard JSON error envelope.
    let dup = ws.run(&["workflows", "init", "release", "wsi-release", "--json"]);
    assert!(!dup.status.success());
    let dup_env = ws.envelope(&dup);
    assert!(dup_env["data"].is_null());
    assert_eq!(dup_env["error"]["code"], "destination_exists");

    // Human-readable error output on duplicate.
    let dup_text = ws.run(&["workflows", "init", "release", "wsi-release"]);
    assert!(!dup_text.status.success());
    let stderr = String::from_utf8_lossy(&dup_text.stderr);
    assert!(stderr.contains("already exists"), "{stderr}");
}

#[test]
fn workflows_init_alias_and_custom_dest_work() {
    let ws = WorkspaceFixture::new();
    ws.write(
        "workflows/simple/workflow.md",
        "# Simple\n\nName={{name}}\n",
    );
    let dest = ws.0.path().join("custom/demo-wf");
    let dest_str = dest.to_str().unwrap();

    let out = ws.run(&[
        "workflows",
        "instantiate",
        "simple",
        "demo-wf",
        "--dest",
        dest_str,
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("Created workflow demo-wf"), "{stdout}");
    assert_eq!(
        fs::read_to_string(dest.join("workflow.md")).unwrap(),
        "# Simple\n\nName=demo-wf\n"
    );
}

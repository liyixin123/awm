use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const FEATURE: &str = "tasks/2026-10-04/feature";
const FEATURE_ID: &str = "trace:2026-10-04/feature";
const OTHER_ID: &str = "trace:2026-10-04/other";
const EMPTY_ID: &str = "trace:2026-10-04/untagged";
const NOVEMBER_ID: &str = "trace:2026-11-04/other";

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

    fn json(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let envelope = self.envelope(&output);
        assert!(envelope.get("error").is_none());
        envelope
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

    fn text(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
}

fn tagged_workspace(with_dictionary: bool) -> WorkspaceFixture {
    let workspace = WorkspaceFixture::new();
    if with_dictionary {
        workspace.write(
            "config/tags.json",
            &json!({
                "schema_version": 1,
                "groups": [
                    {
                        "id": "type", "label": "活动类型", "description": "",
                        "exclusive_hint": true, "color": "blue",
                        "tags": [{"name": "问题排查", "description": ""}]
                    },
                    {
                        "id": "project", "label": "所属项目", "description": "",
                        "exclusive_hint": false, "color": "emerald",
                        "tags": [
                            {"name": "awm", "description": ""},
                            {"name": "wsi-2.0", "description": ""},
                            {"name": "unused", "description": ""}
                        ]
                    }
                ]
            })
            .to_string(),
        );
    }
    for (path, title, status, tags) in [
        (
            FEATURE,
            "Feature",
            "pending",
            "[问题排查, AWM, 自由标签, wsi-2.0]",
        ),
        ("tasks/2026-10-04/other", "Other", "completed", "[awm]"),
        ("tasks/2026-10-04/untagged", "Empty", "pending", "[]"),
        (
            "tasks/2026-11-04/other",
            "November",
            "pending",
            "[问题排查]",
        ),
    ] {
        workspace.write(
            &format!("{path}/README.md"),
            &format!("---\nstatus: {status}\ntags: {tags}\n---\n# {title}\n"),
        );
    }
    workspace.write(&format!("{FEATURE}/tmp/draft.txt"), "draft");
    workspace
}

#[test]
fn list_matches_all_any_untagged_and_existing_filters() {
    let workspace = tagged_workspace(true);
    for (flags, expected) in [
        (vec!["--tag", "问题排查, awm"], vec![FEATURE_ID]),
        (
            vec!["--tag", "问题排查", "--tag", "awm", "--tag-mode", "all"],
            vec![FEATURE_ID],
        ),
        (
            vec![
                "--tag",
                "问题排查,missing",
                "--tag",
                "awm",
                "--tag-mode",
                "any",
            ],
            vec![NOVEMBER_ID, FEATURE_ID, OTHER_ID],
        ),
        (vec!["--untagged"], vec![EMPTY_ID]),
        (
            vec![
                "--month",
                "2026-10",
                "--tag",
                "AWM",
                "--status",
                "pending",
                "--query",
                "自由标签",
                "--source",
                "trace",
                "--has-tmp",
            ],
            vec![FEATURE_ID],
        ),
    ] {
        let args = [vec!["list", "--json"], flags].concat();
        let envelope = workspace.json(&args);
        assert_eq!(envelope["warnings"], json!([]));
        let tasks = envelope["data"].as_array().unwrap();
        let ids: Vec<_> = tasks
            .iter()
            .map(|task| task["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, expected);
        for task in tasks {
            if task["id"] == FEATURE_ID {
                assert_eq!(
                    task["tags"],
                    json!(["问题排查", "AWM", "自由标签", "wsi-2.0"])
                );
            } else if task["id"] == EMPTY_ID {
                assert_eq!(task["tags"], json!([]));
            }
        }
    }

    let human = workspace.text(&["list", "--month", "2026-10"]);
    let rows: Vec<_> = human.lines().skip(1).collect();
    assert_eq!(rows.len(), 3, "{human}");
    let id_column = rows[0].find("trace:").unwrap();
    assert!(rows.iter().all(|row| row.find("trace:") == Some(id_column)));
    assert!(
        rows[0].ends_with("[问题排查, AWM, 自由标签, +1]"),
        "{human}"
    );
    assert!(rows[2].ends_with("Empty"), "{human}");
}

#[test]
fn show_preserves_full_tags_and_adds_group_information() {
    let workspace = tagged_workspace(true);
    let envelope = workspace.json(&["show", FEATURE_ID, "--include-readme", "--json"]);
    let data = &envelope["data"];
    assert_eq!(
        data["task"]["tags"],
        json!(["问题排查", "AWM", "自由标签", "wsi-2.0"])
    );
    assert_eq!(
        data["tag_groups"],
        json!([
            {"tag": "问题排查", "group_id": "type", "label": "活动类型", "color": "blue"},
            {"tag": "AWM", "group_id": "project", "label": "所属项目", "color": "emerald"},
            {"tag": "wsi-2.0", "group_id": "project", "label": "所属项目", "color": "emerald"}
        ])
    );
    assert!(data["files"]["final_deliverables"].is_array());
    assert!(data["readme"].as_str().unwrap().contains("# Feature"));
    let human = workspace.text(&["show", FEATURE_ID]);
    for line in [
        "问题排查 (活动类型)",
        "AWM (所属项目)",
        "自由标签",
        "wsi-2.0 (所属项目)",
    ] {
        assert!(human.contains(line), "{human}");
    }
    assert!(workspace.text(&["show", EMPTY_ID]).contains("Tags: (none)"));
}

#[test]
fn stats_and_tags_share_monthly_counts_groups_and_percentages() {
    let workspace = tagged_workspace(true);
    let stats = workspace.json(&["stats", "--month", "2026-10", "--json"]);
    let tags = workspace.json(&["tags", "--month", "2026-10", "--json"]);
    for key in [
        "month",
        "total_tasks",
        "untagged_tasks",
        "by_tag",
        "tag_groups",
    ] {
        assert_eq!(stats["data"][key], tags["data"][key], "{key}");
    }
    let data = &stats["data"];
    assert_eq!(data["month"], "2026-10");
    assert_eq!(data["total_tasks"], 3);
    assert_eq!(data["untagged_tasks"], 1);
    let by_tag = data["by_tag"].as_array().unwrap();
    assert_eq!(by_tag.len(), 4);
    assert_eq!(by_tag[0]["tag"], "awm");
    assert_eq!(by_tag[0]["group_id"], "project");
    assert_eq!(by_tag[0]["count"], 2);
    assert_eq!(by_tag[0]["by_status"]["pending"], 1);
    assert_eq!(by_tag[0]["by_status"]["completed"], 1);
    let groups = data["tag_groups"].as_array().unwrap();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[1]["label"], "所属项目");
    assert_eq!(groups[1]["task_count"], 2);
    assert_eq!(groups[1]["task_share"], json!(2.0 / 3.0));
    assert_eq!(groups[1]["tags"][1]["task_share"], json!(1.0 / 3.0));
    assert_eq!(groups[2]["label"], "其他");
    assert_eq!(groups[2]["group_id"], Value::Null);

    for command in ["stats", "tags"] {
        let human = workspace.text(&[command, "--month", "2026-10"]);
        for line in [
            "(2026-10)",
            "活动类型: 1 (33.3%)",
            "所属项目: 2 (66.7%)",
            "其他: 1 (33.3%)",
            "awm: 2 (66.7%)",
            "Untagged Tasks: 1",
        ] {
            assert!(human.contains(line), "{human}");
        }
        assert!(!human.contains("unused"), "{human}");
        let all = workspace.json(&[command, "--json"]);
        assert_eq!(all["data"]["total_tasks"], 4);
        assert_eq!(all["data"]["tag_groups"][0]["task_count"], 2);
    }

    let empty = workspace.text(&["tags", "--month", "2026-12"]);
    assert!(empty.contains("Untagged Tasks: 0") && empty.contains("No tags in use"));
}

#[test]
fn tags_falls_back_to_flat_output_and_reports_invalid_dictionaries() {
    let workspace = tagged_workspace(false);
    let args = ["tags", "--month", "2026-11"];
    let human = workspace.text(&args);
    assert!(
        human.lines().any(|line| line == "  问题排查: 1 (100.0%)"),
        "{human}"
    );
    assert!(!human.contains("其他"), "{human}");
    let args = [args.as_slice(), &["--json"]].concat();
    let envelope = workspace.json(&args);
    assert_eq!(envelope["warnings"], json!([]));
    assert_eq!(envelope["data"]["by_tag"][0]["group_id"], Value::Null);
    assert!(envelope["data"].get("tag_groups").is_none());

    workspace.write("config/tags.json", "{broken");
    let invalid = workspace.json(&args);
    assert_eq!(invalid["data"], envelope["data"]);
    let warnings = invalid["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].as_str().unwrap().contains("tags.json"));
}

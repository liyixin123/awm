use awm_core::{
    load_tag_dictionary, scan_workspace, update_task_tags, workspace_stats, DateRange, Month,
    TagColor, TagEditOp, TagMatchMode, TaskFilter, TaskSource, TaskStatus, TaskSummary, Workspace,
    WorkspaceOptions,
};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

const DATE: &str = "2026-11-30";
const RECORD_ID: &str = "TASK-20261130-124500-abcdef123456";

struct Fixture {
    _temp: TempDir,
    repo: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().canonicalize().unwrap();
        fs::create_dir(repo.join("tasks")).unwrap();
        Self { _temp: temp, repo }
    }

    fn write(&self, path: &str, text: &str) -> PathBuf {
        write(&self.repo.join(path), text)
    }

    fn trace(&self, name: &str, text: &str) -> PathBuf {
        self.write(&format!("tasks/{DATE}/{name}/README.md"), text)
    }

    fn workspace(&self) -> Workspace {
        Workspace::discover(&WorkspaceOptions {
            workspace: Some(self.repo.clone()),
        })
        .unwrap()
    }
}

fn write(path: &Path, text: &str) -> PathBuf {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    path.to_owned()
}

fn readme(fields: &str) -> String {
    format!("---\ntitle: Tag fixture\ndate: {DATE}\nstatus: completed\n{fields}---\n\n# Content\n")
}

fn scan_one(workspace: &Workspace) -> TaskSummary {
    let tasks = scan_workspace(workspace).tasks;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    tasks.into_iter().next().unwrap()
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).into()).collect()
}

#[test]
fn scan_handles_all_label_forms_and_recovers_after_invalid_fields() {
    let fixture = Fixture::new();
    let cases: &[(&str, &str, &[&str], bool)] = &[
        (
            "flow",
            "tags: [检查, \"a:b\", 'Bob''s tag', \"#keep\", wsi-2.0, WSI-2.0] # note\n",
            &["检查", "a:b", "Bob's tag", "#keep", "wsi-2.0"],
            false,
        ),
        (
            "block",
            "tags:\n  - 检查\n  - 'a:b' # comment\n",
            &["检查", "a:b"],
            false,
        ),
        (
            "indentless",
            "tags:\n- 检查\n- a:b\n",
            &["检查", "a:b"],
            false,
        ),
        (
            "scalar",
            "tags: 检查, wsi-2.0 # trailing\n",
            &["检查", "wsi-2.0"],
            false,
        ),
        ("empty", "tags: []\n", &[], false),
        ("null", "tags: null\n", &[], false),
        ("tilde", "tags: ~\n", &[], false),
        ("absent", "other:\n  tags: [nested]\n", &[], false),
        ("broken", "tags: [missing\n", &[], true),
        ("invalid", "tags: [ok, \"a,b\", \"x\\n\"]\n", &["ok"], true),
    ];
    for (name, fields, _, _) in cases {
        fixture.trace(name, &readme(fields));
    }
    fixture.trace("legacy", "# Old\n- **日期**：2026-11-30\n- **状态**：完成\n- **标签**：检查, wsi-2.0\n- **tags**：WSI-2.0, awm\n## More\n- **tags**：ignore\n");
    let scan = scan_workspace(&fixture.workspace());
    assert!(scan.warnings.is_empty(), "{:?}", scan.warnings);
    let cases = cases
        .iter()
        .map(|(name, _, expected, warn)| (*name, *expected, *warn))
        .chain([("legacy", &["检查", "wsi-2.0", "awm"][..], false)]);
    for (name, expected, warned) in cases {
        let task = scan
            .tasks
            .iter()
            .find(|task| task.id.rsplit('/').next() == Some(name))
            .unwrap();
        assert_eq!(&task.tags, expected, "{name}");
        assert_eq!(
            !task.warnings.is_empty(),
            warned,
            "{name}: {:?}",
            task.warnings
        );
        assert_eq!(task.status, TaskStatus::Completed, "{name}");
    }
}

#[test]
fn workflow_tags_survive_colocated_and_detached_linking() {
    let fixture = Fixture::new();
    for (name, fields, record_path, tags) in [
        (
            "local",
            "tags: [Trace, AWM]\n",
            format!("tasks/{DATE}/local/task.json"),
            json!(["awm", "Local", 1]),
        ),
        (
            "remote",
            "tags: [Trace, AWM]\nworkflow_record: TASK-20261130-124500-abcdef123456\n",
            format!("tasks/2026/{RECORD_ID}/task.json"),
            json!(["awm", "Remote"]),
        ),
    ] {
        fixture.trace(name, &readme(fields));
        let id = if name == "local" { "local" } else { RECORD_ID };
        fixture.write(
            &record_path,
            &json!({"id": id, "status": "done", "tags": tags}).to_string(),
        );
    }
    let workflow_id = "TASK-20261130-130000-0123456789ab";
    fixture.write(
        &format!("tasks/2026/{workflow_id}/task.json"),
        &json!({"id": workflow_id, "status": "done", "tags": ["Standalone"]}).to_string(),
    );
    let scan = scan_workspace(&fixture.workspace());
    assert_eq!(scan.tasks.len(), 3);
    let local = scan.tasks.iter().find(|task| task.id == "local").unwrap();
    let remote = scan.tasks.iter().find(|task| task.id == RECORD_ID).unwrap();
    let workflow = scan
        .tasks
        .iter()
        .find(|task| task.id == workflow_id)
        .unwrap();
    assert_eq!(local.source, TaskSource::Linked);
    assert_eq!(local.tags, ["Trace", "AWM", "Local"]);
    assert_eq!(local.warnings.len(), 1);
    assert!(local.warnings[0].contains("tags"));
    assert_eq!(remote.source, TaskSource::Linked);
    assert_eq!(remote.tags, ["Trace", "AWM", "Remote"]);
    assert_eq!(workflow.source, TaskSource::Workflow);
    assert_eq!(workflow.tags, ["Standalone"]);
}

#[test]
fn dictionary_and_group_stats_share_snapshot_and_task_denominator() {
    let fixture = Fixture::new();
    let config = fixture.write("config/tags.json", r#"{
        "schema_version": 1,
        "groups": [
          {"id":"project","label":"所属项目","description":"Projects","exclusive_hint":false,
           "color":"emerald","tags":[{"name":"awm","description":""},{"name":"wsi-2.0","description":""},{"name":"Unused","description":""}]},
          {"id":"type","label":"活动类型","description":"","exclusive_hint":true,
           "color":"blue","tags":[{"name":"检查","description":""}]}
        ]
    }"#);
    fixture.trace("one", &readme("tags: [AWM, wsi-2.0, Free, random]\n"));
    fixture.trace("two", &readme("tags: [awm, free, 检查]\n"));
    fixture.trace("three", &readme(""));
    let workspace = fixture.workspace();
    let loaded = load_tag_dictionary(&workspace);
    assert!(loaded.warnings.is_empty());
    assert_eq!(
        loaded.dictionary.group_for(" AWM ").unwrap().color,
        TagColor::Emerald
    );
    assert!(loaded.dictionary.group_for("free").is_none());
    assert_eq!(
        loaded.dictionary.definition_for("WSI-2.0").unwrap().name,
        "wsi-2.0"
    );
    assert_eq!(
        serde_json::to_value(&loaded.dictionary).unwrap()["groups"][0]["color"],
        "emerald"
    );
    fs::write(&config, "{}").unwrap();
    assert_eq!(fixture.workspace().warnings.len(), 1);

    let scan = scan_workspace(&workspace);
    let stats = workspace_stats(&workspace, &scan.tasks);
    assert!(stats.warnings.is_empty());
    assert_eq!(stats.stats.untagged_tasks, 1);
    let rows: Vec<_> = stats
        .stats
        .by_tag
        .iter()
        .map(|tag| (tag.tag.as_str(), tag.count))
        .collect();
    assert_eq!(
        rows,
        [
            ("Free", 2),
            ("awm", 2),
            ("random", 1),
            ("wsi-2.0", 1),
            ("检查", 1)
        ]
    );
    assert_eq!(stats.stats.by_tag[1].by_status.completed, 2);
    let groups = stats.tag_groups();
    assert_eq!(
        groups
            .iter()
            .map(|group| group.task_count)
            .collect::<Vec<_>>(),
        [2, 1, 2]
    );
    assert_eq!(groups[0].task_share(stats.stats.total_tasks), 2.0 / 3.0);
    assert_eq!(groups[0].tags[0].task_share(0), 0.0);
    assert_eq!(groups[2].label, "其他");
    assert_eq!(stats.tag_catalog()[0].tags.last().unwrap().tag, "Unused");
    assert!(load_tag_dictionary(&workspace)
        .dictionary
        .groups()
        .is_empty());
    fs::remove_file(config).unwrap();
    assert!(fixture.workspace().warnings.is_empty());
}

#[test]
fn invalid_dictionary_does_not_partially_load() {
    let fixture = Fixture::new();
    for (version, color, tags) in [
        (2, "blue", json!([])),
        (1, "unknown", json!([])),
        (
            1,
            "blue",
            json!([{"name":"a","description":""},{"name":"A","description":""}]),
        ),
    ] {
        fixture.write("config/tags.json", &json!({
            "schema_version": version,
            "groups": [{"id":"id","label":"Group","description":"","exclusive_hint":false,"color":color,"tags":tags}]
        }).to_string());
        let workspace = fixture.workspace();
        assert_eq!(workspace.warnings.len(), 1);
        assert!(load_tag_dictionary(&workspace)
            .dictionary
            .groups()
            .is_empty());
    }
}

#[test]
fn tag_filter_combines_with_other_conditions_and_search() {
    let fixture = Fixture::new();
    fixture.trace("demo", &readme("tags: [AWM, 检查]\n"));
    let mut task = scan_one(&fixture.workspace());
    task.tmp_bytes = 1;
    let mut filter = TaskFilter {
        month: Some(DATE[..7].parse::<Month>().unwrap()),
        date_range: Some(DateRange::inclusive(
            DATE.parse().unwrap(),
            DATE.parse().unwrap(),
        )),
        source: Some(TaskSource::Trace),
        statuses: vec![TaskStatus::Completed],
        has_tmp: true,
        query: Some("awm".into()),
        tags: strings(&["aWm", "检查"]),
        ..TaskFilter::default()
    };
    assert!(filter.matches(&task));
    filter.tags.push("missing".into());
    assert!(!filter.matches(&task));
    filter.tag_mode = TagMatchMode::Any;
    assert!(filter.matches(&task));
    filter.untagged = true;
    assert!(!filter.matches(&task));
    filter.tags.clear();
    assert!(!filter.matches(&task));
    task.tags.clear();
    filter.query = None;
    assert!(filter.matches(&task));
}

#[test]
fn edit_replaces_complete_block_and_preserves_unrelated_bytes() {
    let fixture = Fixture::new();
    let original = "\u{feff}---\r\ntitle: Tag fixture\r\ndate: 2026-11-30\r\nstatus: completed\r\ntags: # keep tags comment\r\n  - 问题排查\r\n  - wsi-2.0 # keep item comment\r\n  # retain standalone\r\nother: |\r\n  ---\r\n  tags: nested\r\nupdated_at: 2026-11-29T00:00:00+00:00 # time comment\r\nupdated: 2026-11-01T00:00:00+00:00\r\n---\r\n\r\n# Body\r\ntags: untouched";
    let path = fixture.trace("编辑", original);
    let workspace = fixture.workspace();
    let task = scan_one(&workspace);
    let record_text = "\u{feff}{\r\n  \"id\": \"edit\", \"status\": \"done\",\r\n  \"unknown\": {\"value\": 123456789012345678901234567890, \"tags\": [1]},\r\n  \"tags\": [\"WSI-2.0\", \"extra\"], \"updated_at\": null\r\n}\r\n";
    let record_path = write(&path.with_file_name("task.json"), record_text);
    let result = update_task_tags(
        &workspace,
        &task,
        TagEditOp::Add(strings(&[" Extra ", "a:b", "foo\\bar\""])),
    )
    .unwrap();
    assert_eq!(result.before, ["问题排查", "wsi-2.0", "extra"]);
    assert_eq!(
        result.after,
        ["问题排查", "wsi-2.0", "extra", "a:b", "foo\\bar\""]
    );
    assert_eq!(result.written_paths, [path.clone(), record_path.clone()]);
    let timestamp = chrono::DateTime::parse_from_rfc3339(&result.updated_at).unwrap();
    assert_eq!(
        *timestamp.offset(),
        *chrono::Local::now().fixed_offset().offset()
    );
    let expected = original
        .replace(
            "tags: # keep tags comment\r\n  - 问题排查\r\n  - wsi-2.0 # keep item comment",
            r#"tags: ["问题排查", "wsi-2.0", "extra", "a:b", "foo\\bar\""] # keep tags comment"#,
        )
        .replace(
            "keep tags comment\r\n",
            "keep tags comment\r\n  # keep item comment\r\n",
        )
        .replace("2026-11-29T00:00:00+00:00", &result.updated_at);
    assert_eq!(fs::read(&path).unwrap(), expected.as_bytes());
    let expected = record_text
        .replace(
            "[\"WSI-2.0\", \"extra\"]",
            &serde_json::to_string(&result.after).unwrap(),
        )
        .replace(
            "\"updated_at\": null",
            &format!("\"updated_at\": \"{}\"", result.updated_at),
        );
    assert_eq!(fs::read(&record_path).unwrap(), expected.as_bytes());
    let fresh = scan_one(&workspace);
    assert_eq!(fresh.tags, result.after);
    assert_eq!(
        fresh.updated_at.as_deref(),
        Some(result.updated_at.as_str())
    );
    let encoded = serde_json::to_value(result).unwrap();
    assert_eq!(encoded["before"][2], "extra");
}

#[test]
fn edit_inserts_fields_removes_and_clears_using_current_snapshot() {
    let fixture = Fixture::new();
    let path = fixture.trace("edit", &readme(""));
    let workspace = fixture.workspace();
    let task = scan_one(&workspace);
    write(
        &path.with_file_name("task.json"),
        "{\n  \"id\": \"later\", \"status\": \"done\"\n}\n",
    );
    let long = "界".repeat(64);
    let result = update_task_tags(
        &workspace,
        &task,
        TagEditOp::Set(vec![long.clone(), "a".into(), "A".into()]),
    )
    .unwrap();
    assert_eq!(result.after, [long.as_str(), "a"]);
    let result = update_task_tags(&workspace, &task, TagEditOp::Remove(strings(&["A"]))).unwrap();
    assert_eq!(result.before, [long.as_str(), "a"]);
    assert_eq!(result.after, [long.as_str()]);
    let result = update_task_tags(&workspace, &task, TagEditOp::Set(Vec::new())).unwrap();
    assert!(result.after.is_empty());
    assert!(fs::read_to_string(&path).unwrap().contains("tags: []\n"));
    assert!(scan_one(&workspace).tags.is_empty());
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
}

#[test]
fn rejects_invalid_metadata_and_tags_before_changing_either_file() {
    let fixture = Fixture::new();
    let path = fixture.trace("demo", &readme("tags: [a]\n"));
    let record_path = path.with_file_name("task.json");
    let workspace = fixture.workspace();
    let task = scan_one(&workspace);
    for tag in [
        String::new(),
        "a,b".into(),
        "\ta".into(),
        "a\n".into(),
        "界".repeat(65),
    ] {
        let original = fs::read(&path).unwrap();
        let error = update_task_tags(&workspace, &task, TagEditOp::Add(vec![tag])).unwrap_err();
        assert_eq!(error.code(), "invalid_tag", "{error}");
        assert_eq!(error.path(), Some(path.as_path()));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(!record_path.exists());
    }
    for (contents, code) in [
        ("# Legacy\n- **tags**：a\n".into(), "missing_frontmatter"),
        ("---\ntags: [a]\n".into(), "invalid_metadata"),
        (readme("tags: [a\n"), "invalid_metadata"),
        (readme("tags: [a]\n\"tags\": [b]\n"), "invalid_metadata"),
        (
            readme("updated_at: |\n  legacy value\n"),
            "invalid_metadata",
        ),
    ] {
        fs::write(&path, &contents).unwrap();
        let error = update_task_tags(&workspace, &task, TagEditOp::Set(vec![])).unwrap_err();
        assert_eq!(error.code(), code, "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
    }
    let original = readme("tags: [a]\n");
    fs::write(&path, &original).unwrap();
    for invalid in ["[]", "{ bad", "{\"tags\":[],\"tags\":[]}", "{\"tags\": 1}"] {
        fs::write(&record_path, invalid).unwrap();
        let error = update_task_tags(&workspace, &task, TagEditOp::Set(vec![])).unwrap_err();
        assert_eq!(error.code(), "invalid_metadata", "{error}");
        assert_eq!(error.path(), Some(record_path.as_path()));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert_eq!(fs::read_to_string(&record_path).unwrap(), invalid);
    }
}

#[test]
fn detached_record_labels_cannot_be_removed_through_the_trace() {
    let fixture = Fixture::new();
    let now = chrono::Local::now();
    let old_trace_time = (now - chrono::Duration::days(2)).to_rfc3339();
    let old_workflow_time = (now - chrono::Duration::days(1)).to_rfc3339();
    let original = readme(&format!(
        "tags: [Trace, AWM]\nworkflow_record: {RECORD_ID}\nupdated_at: {old_trace_time}\n"
    ));
    let path = fixture.trace("remote", &original);
    let record = json!({
        "id": RECORD_ID,
        "status": "pending",
        "tags": ["awm", "Remote"],
        "updated_at": old_workflow_time,
    })
    .to_string();
    let remote = fixture.write(&format!("tasks/2026/{RECORD_ID}/task.json"), &record);
    let workspace = fixture.workspace();
    let task = scan_one(&workspace);
    assert_eq!(task.status, TaskStatus::Pending);
    for op in [
        TagEditOp::Remove(strings(&["rEMOTE"])),
        TagEditOp::Set(vec![]),
    ] {
        let error = update_task_tags(&workspace, &task, op).unwrap_err();
        assert_eq!(error.code(), "detached_workflow_tag_conflict");
        assert_eq!(error.path(), Some(remote.as_path()));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
    let result =
        update_task_tags(&workspace, &task, TagEditOp::Remove(strings(&["trace"]))).unwrap();
    assert_eq!(result.before, ["Trace", "AWM", "Remote"]);
    assert_eq!(result.after, ["AWM", "Remote"]);
    assert_eq!(result.written_paths, [path]);
    let refreshed = scan_one(&workspace);
    assert_eq!(refreshed.tags, result.after);
    assert_eq!(refreshed.status, TaskStatus::Completed);
    assert_eq!(fs::read_to_string(&remote).unwrap(), record);
}

#[test]
fn rejects_outside_paths_and_non_trace_tasks() {
    let fixture = Fixture::new();
    fixture.trace("demo", &readme(""));
    let workspace = fixture.workspace();
    let mut task = scan_one(&workspace);
    let outside = fixture.write("tasks-other/demo/README.md", &readme(""));
    task.trace_dir = Some(outside.parent().unwrap().into());
    let error = update_task_tags(&workspace, &task, TagEditOp::Set(vec![])).unwrap_err();
    assert_eq!(error.code(), "unsafe_path");
    task.trace_dir = Some(fixture.repo.join("tasks/../tasks-other/demo"));
    let error = update_task_tags(&workspace, &task, TagEditOp::Set(vec![])).unwrap_err();
    assert_eq!(error.code(), "unsafe_path");
    task.trace_dir = None;
    let error = update_task_tags(&workspace, &task, TagEditOp::Set(vec![])).unwrap_err();
    assert_eq!(error.code(), "missing_trace");
    assert_eq!(fs::read_to_string(outside).unwrap(), readme(""));
}

#[cfg(any(unix, windows))]
#[test]
fn refuses_file_symlinks_in_both_metadata_locations() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as symlink_file;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file;

    let fixture = Fixture::new();
    let original = readme("");
    let path = fixture.trace("demo", &original);
    let outside = fixture.write("outside/README.md", &original);
    let workspace = fixture.workspace();
    let task = scan_one(&workspace);
    let auxiliary = path.with_file_name("task.json");
    symlink_file(&outside, &auxiliary).unwrap();
    let error = update_task_tags(&workspace, &task, TagEditOp::Set(strings(&["new"]))).unwrap_err();
    assert_eq!(error.code(), "unsafe_path");
    assert_eq!(error.path(), Some(auxiliary.as_path()));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    fs::remove_file(auxiliary).unwrap();
    fs::remove_file(&path).unwrap();
    symlink_file(&outside, &path).unwrap();
    let error = update_task_tags(&workspace, &task, TagEditOp::Set(strings(&["new"]))).unwrap_err();
    assert_eq!(error.code(), "unsafe_path");
    assert_eq!(error.path(), Some(path.as_path()));
    assert_eq!(fs::read_to_string(outside).unwrap(), original);
}

#[cfg(windows)]
#[test]
fn refuses_directory_symlinks_and_junctions() {
    use std::os::windows::fs::symlink_dir;
    let fixture = Fixture::new();
    let original = readme("");
    let path = fixture.trace("demo", &original);
    let outside = fixture.write("outside/README.md", &original);
    let workspace = fixture.workspace();
    let mut task = scan_one(&workspace);
    let day_dir = path.parent().unwrap().parent().unwrap();
    let junction = day_dir.join("junction");
    let target = outside.parent().unwrap();
    // cmd.exe's mklink expects ordinary drive paths rather than verbatim prefixes.
    fn ordinary(path: &Path) -> String {
        path.to_str()
            .unwrap()
            .trim_start_matches(r"\\?\")
            .to_owned()
    }
    let output = std::process::Command::new("cmd.exe")
        .args([
            "/C",
            "mklink",
            "/J",
            &ordinary(&junction),
            &ordinary(target),
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let link = day_dir.join("symbolic");
    symlink_dir(target, &link).unwrap();
    for alias in [junction, link] {
        task.trace_dir = Some(alias.clone());
        let error =
            update_task_tags(&workspace, &task, TagEditOp::Set(strings(&["new"]))).unwrap_err();
        assert_eq!(error.code(), "unsafe_path", "{error}");
        fs::remove_dir(alias).unwrap();
    }
    assert_eq!(fs::read_to_string(outside).unwrap(), original);
}

#[cfg(windows)]
#[test]
fn windows_second_replacement_sharing_violation_restores_readme() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::new();
    let original = readme("tags: [before]\n");
    let path = fixture.trace("demo", &original);
    let record = r#"{"id":"demo","status":"done","tags":["before"]}"#;
    let record_path = write(&path.with_file_name("task.json"), record);
    let workspace = fixture.workspace();
    let task = scan_one(&workspace);
    let hold = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&record_path)
        .unwrap();
    let error =
        update_task_tags(&workspace, &task, TagEditOp::Set(strings(&["after"]))).unwrap_err();
    assert_eq!(error.code(), "io_error", "{error}");
    assert_eq!(error.path(), Some(record_path.as_path()));
    assert!(error.written_paths().is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(fs::read_to_string(&record_path).unwrap(), record);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    drop(hold);
    let result = update_task_tags(&workspace, &task, TagEditOp::Set(strings(&["after"]))).unwrap();
    assert_eq!(result.after, ["after"]);
}

#[test]
fn concurrent_awms_do_not_lose_updates() {
    let fixture = Fixture::new();
    fixture.trace(&"长路径".repeat(25), &readme("tags: [original]\n"));
    let workspace = fixture.workspace();
    let task = scan_one(&workspace);
    std::thread::scope(|scope| {
        for value in ["first", "second"] {
            let workspace = &workspace;
            let task = &task;
            scope.spawn(move || {
                for attempt in 0..20 {
                    match update_task_tags(workspace, task, TagEditOp::Add(strings(&[value]))) {
                        Ok(_) => return,
                        Err(error) if error.code() == "concurrent_modification" && attempt < 19 => {
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                        Err(error) => panic!("{error}"),
                    }
                }
            });
        }
    });
    let mut tags = scan_one(&workspace).tags;
    tags.sort();
    assert_eq!(tags, ["first", "original", "second"]);
}

#[cfg(windows)]
#[test]
fn windows_replaces_metadata_at_a_long_unicode_path() {
    let mut fixture = Fixture::new();
    fixture.repo = fixture.repo.join("workspace".repeat(12));
    fs::create_dir_all(fixture.repo.join("tasks")).unwrap();
    let path = fixture.trace(&"路径".repeat(95), &readme(""));
    use std::os::windows::ffi::OsStrExt;
    assert!(path.as_os_str().encode_wide().count() > 260);
    let workspace = fixture.workspace();
    let task = scan_one(&workspace);
    let result = update_task_tags(&workspace, &task, TagEditOp::Add(strings(&["检查"]))).unwrap();
    assert_eq!(result.written_paths, [path]);
    assert_eq!(scan_one(&workspace).tags, ["检查"]);
}

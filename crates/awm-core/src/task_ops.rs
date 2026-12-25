//! Create and validate dated Task traces under the Workspace Trace Root.

use crate::detail::README;
use crate::frontmatter::{self, is_status_key, unquote_yaml_scalar, Frontmatter};
use crate::tags::{load_tag_dictionary, tag_key, validate_tag, TagDictionary};
use crate::timestamp::normalize_timestamp;
use crate::trace::valid_date;
use crate::{scan_workspace, TaskStatus, TaskSummary, Workspace};
use chrono::{Local, SecondsFormat};
use serde::Serialize;
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const REQUIRED_TRACE_DIRS: [&str; 3] = ["raw", "tmp", "final"];

pub(crate) const DEFAULT_TRACE_README_TEMPLATE: &str = "\
---
title: {{title_yaml}}
date: {{date}}
created_at: {{created_at}}
updated_at: {{updated_at}}
status: {{status}}
tags: {{tags}}
sessions: {{sessions}}
---

# {{title}}

## 任务简要说明

{{summary}}

## 过程与关键节点

- 待记录。

## 结论与产物

- 原始输入：`raw/`
- 临时文件：`tmp/`
- 最终产物：`final/`
";

#[derive(Debug)]
pub struct TaskOpsError {
    code: &'static str,
    message: String,
    path: Option<PathBuf>,
}

impl TaskOpsError {
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn new(code: &'static str, path: Option<&Path>, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            path: path.map(Path::to_owned),
        }
    }
}

impl fmt::Display for TaskOpsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TaskOpsError {}

#[derive(Debug, Default, Clone)]
pub struct CreateTaskOptions {
    pub name: String,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub status: Option<TaskStatus>,
    pub date: Option<String>,
    pub sessions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CreateTaskResult {
    pub task_id: String,
    pub name: String,
    pub title: String,
    pub date: String,
    pub status: TaskStatus,
    pub tags: Vec<String>,
    pub sessions: Vec<String>,
    pub trace_dir: PathBuf,
    pub readme_path: PathBuf,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template_used: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TaskCheckIssue {
    pub code: &'static str,
    pub message: String,
}

impl TaskCheckIssue {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TaskCheckReport {
    pub task_id: String,
    pub trace_dir: PathBuf,
    pub passed: bool,
    pub errors: Vec<TaskCheckIssue>,
    pub warnings: Vec<TaskCheckIssue>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TaskCheckAllReport {
    pub total: usize,
    pub passed_count: usize,
    pub failed_count: usize,
    pub warning_count: usize,
    pub passed: bool,
    pub reports: Vec<TaskCheckReport>,
}

/// Validate a single path-segment Task directory name.
pub fn validate_task_name(raw: &str) -> Result<String, TaskOpsError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TaskOpsError::new(
            "invalid_task_name",
            None,
            "Task name cannot be empty",
        ));
    }
    if trimmed == "." || trimmed == ".." {
        return Err(TaskOpsError::new(
            "invalid_task_name",
            None,
            format!("Task name {trimmed:?} is not a safe directory name"),
        ));
    }
    if trimmed.chars().any(|ch| {
        ch.is_control() || matches!(ch, '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*')
    }) {
        return Err(TaskOpsError::new(
            "invalid_task_name",
            None,
            format!("Task name {trimmed:?} contains forbidden path or control characters"),
        ));
    }
    Ok(trimmed.to_owned())
}

/// Create a new dated Task trace directory and render its `README.md`.
///
/// Refuses to overwrite an existing directory. Prefers `templates/trace-readme.md`
/// from the Workspace repository root when present as a regular file.
pub fn create_task(
    workspace: &Workspace,
    options: &CreateTaskOptions,
) -> Result<CreateTaskResult, TaskOpsError> {
    let trace_root = workspace.trace_root.as_deref().ok_or_else(|| {
        TaskOpsError::new("missing_trace_root", None, "Workspace has no Trace Root")
    })?;
    let name = validate_task_name(&options.name)?;
    let date = match options.date.as_deref() {
        Some(raw) => {
            let trimmed = raw.trim();
            if !valid_date(trimmed) {
                return Err(TaskOpsError::new(
                    "invalid_date",
                    None,
                    format!("Expected YYYY-MM-DD date, got {trimmed:?}"),
                ));
            }
            trimmed.to_owned()
        }
        None => Local::now().format("%Y-%m-%d").to_string(),
    };
    let status = options.status.clone().unwrap_or(TaskStatus::InProgress);
    if matches!(status, TaskStatus::Unknown(_)) {
        return Err(TaskOpsError::new(
            "invalid_status",
            None,
            "Status must be one of pending, in_progress, blocked, completed, or archived",
        ));
    }
    let tags = normalize_tags(&options.tags)?;
    let sessions = normalize_sessions(&options.sessions);
    let title = options
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&name)
        .to_owned();
    let summary = options
        .summary
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("待补充。")
        .to_owned();

    let trace_dir = trace_root.join(&date).join(&name);
    if fs::symlink_metadata(&trace_dir).is_ok() {
        return Err(TaskOpsError::new(
            "task_already_exists",
            Some(&trace_dir),
            format!("Task directory already exists: {}", trace_dir.display()),
        ));
    }

    let now = Local::now().to_rfc3339_opts(SecondsFormat::Secs, false);
    let (template, template_used) = load_trace_template(workspace)?;
    let readme_content = render_trace_readme(
        &template, &name, &title, &date, &now, &now, &status, &tags, &sessions, &summary,
    )?;

    fs::create_dir_all(&trace_dir).map_err(|error| {
        TaskOpsError::new(
            "io_error",
            Some(&trace_dir),
            format!(
                "Cannot create task directory {}: {error}",
                trace_dir.display()
            ),
        )
    })?;
    for subdir in REQUIRED_TRACE_DIRS {
        let dir = trace_dir.join(subdir);
        fs::create_dir_all(&dir).map_err(|error| {
            TaskOpsError::new(
                "io_error",
                Some(&dir),
                format!("Cannot create directory {}: {error}", dir.display()),
            )
        })?;
    }
    let readme_path = trace_dir.join(README);
    fs::write(&readme_path, readme_content).map_err(|error| {
        TaskOpsError::new(
            "io_error",
            Some(&readme_path),
            format!("Cannot write {}: {error}", readme_path.display()),
        )
    })?;

    Ok(CreateTaskResult {
        task_id: format!("trace:{date}/{name}"),
        name,
        title,
        date,
        status,
        tags,
        sessions,
        trace_dir,
        readme_path,
        created_at: now.clone(),
        updated_at: now,
        template_used,
    })
}

/// Validate a single Task trace against AWM's frontmatter, metadata, tag, and directory rules.
pub fn check_task(workspace: &Workspace, task: &TaskSummary) -> TaskCheckReport {
    let loaded;
    let dictionary = match workspace.tag_dictionary.as_ref() {
        Some(dictionary) => dictionary,
        None => {
            loaded = load_tag_dictionary(workspace);
            &loaded.dictionary
        }
    };
    check_task_with_dictionary(task, dictionary)
}

/// Validate every Task trace in the Workspace.
pub fn check_all_tasks(workspace: &Workspace) -> TaskCheckAllReport {
    let loaded;
    let dictionary = match workspace.tag_dictionary.as_ref() {
        Some(dictionary) => dictionary,
        None => {
            loaded = load_tag_dictionary(workspace);
            &loaded.dictionary
        }
    };
    let scan = scan_workspace(workspace);
    let reports: Vec<TaskCheckReport> = scan
        .tasks
        .iter()
        .map(|task| check_task_with_dictionary(task, dictionary))
        .collect();
    let total = reports.len();
    let passed_count = reports.iter().filter(|report| report.passed).count();
    let failed_count = total - passed_count;
    let warning_count = reports.iter().map(|report| report.warnings.len()).sum();
    TaskCheckAllReport {
        total,
        passed_count,
        failed_count,
        warning_count,
        passed: failed_count == 0,
        reports,
    }
}

fn check_task_with_dictionary(task: &TaskSummary, dictionary: &TagDictionary) -> TaskCheckReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();

    for subdir in REQUIRED_TRACE_DIRS {
        let dir = task.trace_dir.join(subdir);
        if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
            errors.push(TaskCheckIssue::new(
                "missing_directory",
                format!("Missing required directory: {subdir}/"),
            ));
        }
    }

    let readme_path = task.trace_dir.join(README);
    let contents = match fs::symlink_metadata(&readme_path) {
        Ok(meta) if meta.is_file() => match fs::read_to_string(&readme_path) {
            Ok(contents) => Some(contents),
            Err(error) => {
                errors.push(TaskCheckIssue::new(
                    "unreadable_readme",
                    format!("Cannot read README.md: {error}"),
                ));
                None
            }
        },
        Ok(_) => {
            errors.push(TaskCheckIssue::new(
                "unreadable_readme",
                "README.md is not a regular file",
            ));
            None
        }
        Err(error) => {
            errors.push(TaskCheckIssue::new(
                "missing_readme",
                format!("Missing README.md: {error}"),
            ));
            None
        }
    };

    if let Some(contents) = contents {
        check_readme(&contents, task, dictionary, &mut errors, &mut warnings);
    }

    TaskCheckReport {
        task_id: task.id.clone(),
        trace_dir: task.trace_dir.clone(),
        passed: errors.is_empty(),
        errors,
        warnings,
    }
}

fn check_readme(
    contents: &str,
    task: &TaskSummary,
    dictionary: &TagDictionary,
    errors: &mut Vec<TaskCheckIssue>,
    warnings: &mut Vec<TaskCheckIssue>,
) {
    let header = match frontmatter::parse(contents) {
        Frontmatter::Present(header) => header,
        Frontmatter::Absent => {
            errors.push(TaskCheckIssue::new(
                "missing_frontmatter",
                "README.md is missing YAML frontmatter",
            ));
            return;
        }
        Frontmatter::Unclosed => {
            errors.push(TaskCheckIssue::new(
                "unclosed_frontmatter",
                "README.md has unclosed YAML frontmatter",
            ));
            return;
        }
    };

    for warning in &header.warnings {
        warnings.push(TaskCheckIssue::new("frontmatter_warning", warning.clone()));
    }

    let mut title_found = false;
    let mut date_value: Option<String> = None;
    let mut created_value: Option<String> = None;
    let mut updated_value: Option<String> = None;
    let mut status_value: Option<String> = None;
    let mut saw_tags = false;
    let mut tags: Vec<String> = Vec::new();

    for field in &header.fields {
        match field.key.as_str() {
            "title" | "标题" | "標題" => {
                if !unquote_yaml_scalar(field.raw).is_empty() {
                    title_found = true;
                }
            }
            "date" | "日期" => {
                if date_value.is_none() {
                    date_value = Some(unquote_yaml_scalar(field.raw));
                }
            }
            "created_at" | "created" | "created at" | "创建时间" | "建立時間" | "創建時間" => {
                if created_value.is_none() {
                    created_value = Some(unquote_yaml_scalar(field.raw));
                }
            }
            "updated_at" | "updated" | "updated at" | "更新时间" | "更新時間" => {
                if updated_value.is_none() {
                    updated_value = Some(unquote_yaml_scalar(field.raw));
                }
            }
            "tags" => {
                if saw_tags {
                    warnings.push(TaskCheckIssue::new(
                        "duplicate_tags",
                        "Duplicate tags in README.md frontmatter",
                    ));
                } else {
                    let mut tag_warnings = Vec::new();
                    tags = field.tags(&mut tag_warnings);
                    for warning in tag_warnings {
                        warnings.push(TaskCheckIssue::new("tag_warning", warning));
                    }
                    saw_tags = true;
                }
            }
            key if is_status_key(key) && status_value.is_none() => {
                status_value = Some(unquote_yaml_scalar(field.raw));
            }
            _ => {}
        }
    }

    if !title_found && !body_has_h1(header.body) {
        warnings.push(TaskCheckIssue::new(
            "missing_title",
            "Missing title in README.md frontmatter or H1 heading",
        ));
    }

    let parent_date = task
        .trace_dir
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str());
    match date_value.as_deref() {
        None | Some("") => errors.push(TaskCheckIssue::new(
            "missing_date",
            "Missing date in README.md frontmatter",
        )),
        Some(value) if !valid_date(value) => errors.push(TaskCheckIssue::new(
            "invalid_date",
            format!("Invalid date in README.md frontmatter: {value:?}"),
        )),
        Some(value) if parent_date.is_some_and(|expected| expected != value) => {
            errors.push(TaskCheckIssue::new(
                "date_mismatch",
                format!(
                    "Frontmatter date {value:?} does not match parent directory {:?}",
                    parent_date.unwrap_or_default()
                ),
            ));
        }
        Some(_) => {}
    }

    check_timestamp_field(
        created_value.as_deref(),
        "created_at",
        "missing_created_at",
        "invalid_created_at",
        errors,
    );
    check_timestamp_field(
        updated_value.as_deref(),
        "updated_at",
        "missing_updated_at",
        "invalid_updated_at",
        errors,
    );

    let parsed_status = match status_value.as_deref() {
        None | Some("") => {
            errors.push(TaskCheckIssue::new(
                "missing_status",
                "Missing status in README.md frontmatter",
            ));
            None
        }
        Some(value) => {
            let status = TaskStatus::parse(value);
            let is_canonical = matches!(
                status,
                TaskStatus::Pending
                    | TaskStatus::InProgress
                    | TaskStatus::Blocked
                    | TaskStatus::Completed
                    | TaskStatus::Archived
            ) && value == status.as_str();
            if !is_canonical {
                errors.push(TaskCheckIssue::new(
                    "invalid_status",
                    format!(
                        "Non-canonical status {value:?}; expected one of pending, in_progress, blocked, completed, archived"
                    ),
                ));
            }
            Some(status)
        }
    };

    if matches!(parsed_status, Some(TaskStatus::Completed)) && tags.is_empty() {
        errors.push(TaskCheckIssue::new(
            "completed_missing_tags",
            "Completed task must have at least one tag",
        ));
    }

    let dict_has_tags = dictionary
        .groups()
        .iter()
        .any(|group| !group.tags.is_empty());
    if dict_has_tags {
        for tag in &tags {
            if dictionary.group_for(tag).is_none() {
                warnings.push(TaskCheckIssue::new(
                    "unknown_tag",
                    format!("Tag {tag:?} is not defined in config/tags.json"),
                ));
            }
        }
    }
}

fn check_timestamp_field(
    value: Option<&str>,
    label: &str,
    missing_code: &'static str,
    invalid_code: &'static str,
    errors: &mut Vec<TaskCheckIssue>,
) {
    match value {
        None | Some("") => errors.push(TaskCheckIssue::new(
            missing_code,
            format!("Missing {label} in README.md frontmatter"),
        )),
        Some(raw) if normalize_timestamp(raw).is_none() => errors.push(TaskCheckIssue::new(
            invalid_code,
            format!("Invalid {label} timestamp in README.md frontmatter: {raw:?}"),
        )),
        Some(_) => {}
    }
}

fn body_has_h1(body: &str) -> bool {
    body.lines().map(str::trim).any(|line| {
        line.strip_prefix("# ")
            .is_some_and(|rest| !rest.trim().is_empty())
    })
}

fn normalize_tags(raw: &[String]) -> Result<Vec<String>, TaskOpsError> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let validated = validate_tag(trimmed).map_err(|reason| {
            TaskOpsError::new(
                "invalid_tag",
                None,
                format!("Invalid tag {trimmed:?}: {reason}"),
            )
        })?;
        if seen.insert(tag_key(validated)) {
            result.push(validated.to_owned());
        }
    }
    Ok(result)
}

fn normalize_sessions(raw: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for item in raw {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        if seen.insert(trimmed.to_owned()) {
            result.push(trimmed.to_owned());
        }
    }
    result
}

fn load_trace_template(workspace: &Workspace) -> Result<(String, Option<PathBuf>), TaskOpsError> {
    if let Some(root) = workspace.repo_root() {
        let candidate = root.join("templates/trace-readme.md");
        if fs::symlink_metadata(&candidate).is_ok_and(|meta| meta.is_file()) {
            let content = fs::read_to_string(&candidate).map_err(|error| {
                TaskOpsError::new(
                    "io_error",
                    Some(&candidate),
                    format!("Cannot read template {}: {error}", candidate.display()),
                )
            })?;
            return Ok((content, Some(candidate)));
        }
    }
    Ok((DEFAULT_TRACE_README_TEMPLATE.to_owned(), None))
}

#[allow(clippy::too_many_arguments)]
fn render_trace_readme(
    template: &str,
    name: &str,
    title: &str,
    date: &str,
    created_at: &str,
    updated_at: &str,
    status: &TaskStatus,
    tags: &[String],
    sessions: &[String],
    summary: &str,
) -> Result<String, TaskOpsError> {
    let title_yaml = yaml_string(title)?;
    let tags_yaml = yaml_flow_list(tags)?;
    let sessions_yaml = yaml_flow_list(sessions)?;
    Ok(template
        .replace("{{title_yaml}}", &title_yaml)
        .replace("{{title}}", title)
        .replace("{{name}}", name)
        .replace("{{date}}", date)
        .replace("{{created_at}}", created_at)
        .replace("{{updated_at}}", updated_at)
        .replace("{{status}}", status.as_str())
        .replace("{{tags}}", &tags_yaml)
        .replace("{{sessions}}", &sessions_yaml)
        .replace("{{summary}}", summary))
}

fn yaml_string(value: &str) -> Result<String, TaskOpsError> {
    serde_json::to_string(value)
        .map_err(|error| TaskOpsError::new("invalid_metadata", None, error.to_string()))
}

fn yaml_flow_list(items: &[String]) -> Result<String, TaskOpsError> {
    let encoded: Vec<String> = items
        .iter()
        .map(|item| yaml_string(item))
        .collect::<Result<_, _>>()?;
    Ok(format!("[{}]", encoded.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::load_tag_dictionary;

    fn temp_workspace() -> (tempfile::TempDir, Workspace) {
        let dir = tempfile::tempdir().unwrap();
        let tasks = dir.path().join("tasks");
        fs::create_dir_all(&tasks).unwrap();
        let workspace = Workspace {
            trace_root: Some(tasks),
            warnings: Vec::new(),
            tag_dictionary: None,
        };
        (dir, workspace)
    }

    #[test]
    fn validates_task_name_safety() {
        for valid in ["demo", "欢迎使用-agent-workspace", "v1.2-fix", "task_01"] {
            assert_eq!(validate_task_name(valid).unwrap(), valid);
        }
        assert_eq!(validate_task_name("  trimmed  ").unwrap(), "trimmed");

        for invalid in [
            "", "   ", ".", "..", "a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b",
            "a\0b", "a\nb",
        ] {
            let err =
                validate_task_name(invalid).expect_err(&format!("expected error for {invalid:?}"));
            assert_eq!(err.code(), "invalid_task_name");
        }
    }

    #[test]
    fn creates_task_and_passes_scan_and_check_with_zero_warnings() {
        let (dir, workspace) = temp_workspace();
        let result = create_task(
            &workspace,
            &CreateTaskOptions {
                name: "demo-task".into(),
                title: Some("Demo: \"Quoted\" #1".into()),
                summary: Some("Verify round-trip parsing.".into()),
                tags: vec![
                    "效率基建".into(),
                    "效率基建".into(),
                    "  调研 ".into(),
                    "".into(),
                ],
                status: None,
                date: Some("2026-12-25".into()),
                sessions: vec![
                    "sess-1".into(),
                    "sess-1".into(),
                    " sess-2 ".into(),
                    "".into(),
                ],
            },
        )
        .unwrap();

        assert_eq!(result.task_id, "trace:2026-12-25/demo-task");
        assert_eq!(result.status, TaskStatus::InProgress);
        assert_eq!(result.tags, vec!["效率基建", "调研"]);
        assert_eq!(result.sessions, vec!["sess-1", "sess-2"]);
        assert!(result.template_used.is_none());
        assert!(result.trace_dir.join("raw").is_dir());
        assert!(result.trace_dir.join("tmp").is_dir());
        assert!(result.trace_dir.join("final").is_dir());
        assert!(result.readme_path.is_file());

        let scan = scan_workspace(&workspace);
        assert_eq!(scan.tasks.len(), 1);
        let task = &scan.tasks[0];
        assert_eq!(task.title, "Demo: \"Quoted\" #1");
        assert_eq!(task.date, "2026-12-25");
        assert_eq!(task.status, TaskStatus::InProgress);
        assert_eq!(task.tags, vec!["效率基建", "调研"]);
        assert_eq!(task.summary.as_deref(), Some("Verify round-trip parsing."));
        assert!(task.warnings.is_empty(), "{:?}", task.warnings);

        let report = check_task(&workspace, task);
        assert!(report.passed, "{:?}", report.errors);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        // Creating again at the same path must fail with task_already_exists.
        let dup = create_task(
            &workspace,
            &CreateTaskOptions {
                name: "demo-task".into(),
                date: Some("2026-12-25".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(dup.code(), "task_already_exists");
        drop(dir);
    }

    #[test]
    fn create_task_prefers_workspace_template_and_rejects_unknown_status() {
        let (dir, workspace) = temp_workspace();
        let templates = dir.path().join("templates");
        fs::create_dir_all(&templates).unwrap();
        let tpl = templates.join("trace-readme.md");
        fs::write(
            &tpl,
            "---\ntitle: {{title_yaml}}\ndate: {{date}}\ncreated_at: {{created_at}}\nupdated_at: {{updated_at}}\nstatus: {{status}}\ntags: {{tags}}\nsessions: {{sessions}}\n---\n\n# {{title}}\n\nCUSTOM-MARKER\n\n## 任务简要说明\n\n{{summary}}\n",
        )
        .unwrap();

        let bad = create_task(
            &workspace,
            &CreateTaskOptions {
                name: "bad-status".into(),
                status: Some(TaskStatus::Unknown("weird".into())),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(bad.code(), "invalid_status");

        let ok = create_task(
            &workspace,
            &CreateTaskOptions {
                name: "from-template".into(),
                date: Some("2026-12-25".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(ok.template_used.as_deref(), Some(tpl.as_path()));
        let text = fs::read_to_string(&ok.readme_path).unwrap();
        assert!(text.contains("CUSTOM-MARKER"));
    }

    #[test]
    fn check_task_reports_errors_and_unknown_tag_warnings() {
        let (dir, mut workspace) = temp_workspace();
        fs::create_dir_all(dir.path().join("config")).unwrap();
        fs::write(
            dir.path().join("config/tags.json"),
            r#"{"schema_version":1,"groups":[{"id":"type","label":"活动类型","description":"d","exclusive_hint":true,"color":"blue","tags":[{"name":"效率基建","description":"d"}]}]}"#,
        )
        .unwrap();
        let loaded = load_tag_dictionary(&workspace);
        assert!(loaded.warnings.is_empty());
        workspace.tag_dictionary = Some(loaded.dictionary);

        // Task 1: legacy markdown only, missing dirs
        let legacy = dir.path().join("tasks/2026-12-25/legacy");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(
            legacy.join("README.md"),
            "# Legacy\n\n- **日期**: 2026-12-25\n",
        )
        .unwrap();

        // Task 2: completed without tags, wrong date, non-canonical status
        let bad_meta = dir.path().join("tasks/2026-12-25/bad-meta");
        fs::create_dir_all(bad_meta.join("raw")).unwrap();
        fs::create_dir_all(bad_meta.join("tmp")).unwrap();
        fs::create_dir_all(bad_meta.join("final")).unwrap();
        fs::write(
            bad_meta.join("README.md"),
            "---\ntitle: Bad\ndate: 2026-12-24\ncreated_at: nope\nupdated_at: 2026-12-25T10:00:00+08:00\nstatus: done\ntags: []\n---\n\n# Bad\n",
        )
        .unwrap();

        // Task 3: valid frontmatter with out-of-dictionary tag -> passes with warning
        let warn_task = dir.path().join("tasks/2026-12-25/warn-task");
        fs::create_dir_all(warn_task.join("raw")).unwrap();
        fs::create_dir_all(warn_task.join("tmp")).unwrap();
        fs::create_dir_all(warn_task.join("final")).unwrap();
        fs::write(
            warn_task.join("README.md"),
            "---\ntitle: Warn\ndate: 2026-12-25\ncreated_at: 2026-12-25T10:00:00+08:00\nupdated_at: 2026-12-25T10:00:00+08:00\nstatus: completed\ntags: [\"效率基建\", \"自定义未登记\"]\n---\n\n# Warn\n",
        )
        .unwrap();

        let all = check_all_tasks(&workspace);
        assert_eq!(all.total, 3);
        assert_eq!(all.passed_count, 1);
        assert_eq!(all.failed_count, 2);
        assert!(!all.passed);

        let r_legacy = all
            .reports
            .iter()
            .find(|r| r.task_id.ends_with("/legacy"))
            .unwrap();
        assert!(!r_legacy.passed);
        assert!(r_legacy
            .errors
            .iter()
            .any(|e| e.code == "missing_frontmatter"));
        assert_eq!(
            r_legacy
                .errors
                .iter()
                .filter(|e| e.code == "missing_directory")
                .count(),
            3
        );

        let r_bad = all
            .reports
            .iter()
            .find(|r| r.task_id.ends_with("/bad-meta"))
            .unwrap();
        assert!(!r_bad.passed);
        for expected in [
            "date_mismatch",
            "invalid_created_at",
            "invalid_status",
            "completed_missing_tags",
        ] {
            assert!(
                r_bad.errors.iter().any(|e| e.code == expected),
                "missing {expected} in {:?}",
                r_bad.errors
            );
        }

        let r_warn = all
            .reports
            .iter()
            .find(|r| r.task_id.ends_with("/warn-task"))
            .unwrap();
        assert!(r_warn.passed, "{:?}", r_warn.errors);
        assert!(r_warn.warnings.iter().any(|w| w.code == "unknown_tag"));
    }
}

use crate::files::{directory_usage, visible_directories};
use crate::scratch::{reclaimable_bytes, trace_scratch_root};
use crate::timestamp::Timestamp;
use crate::workflow::find_record_id;
use crate::{TaskSource, TaskStatus, TaskSummary};
use chrono::{DateTime, NaiveDate, Utc};
use std::fs;
use std::path::Path;

pub(crate) struct ScannedTrace {
    pub task: TaskSummary,
    pub original_status: String,
}

pub(crate) fn scan_traces(trace_root: &Path, warnings: &mut Vec<String>) -> Vec<ScannedTrace> {
    let mut tasks = Vec::new();
    for date_dir in visible_directories(trace_root, warnings) {
        let Some(date) = date_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !valid_date(date) {
            continue;
        }
        for trace_dir in visible_directories(&date_dir, warnings) {
            if let Some(name) = trace_dir.file_name().and_then(|name| name.to_str()) {
                tasks.push(scan_trace(&trace_dir, date, name));
            } else {
                warnings.push(format!(
                    "Skipping Trace with a non-UTF-8 directory name: {}",
                    trace_dir.display()
                ));
            }
        }
    }
    tasks
}

fn valid_date(date: &str) -> bool {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .is_ok_and(|parsed| parsed.format("%Y-%m-%d").to_string() == date)
        && date.len() == 10
}

fn scan_trace(path: &Path, date: &str, name: &str) -> ScannedTrace {
    let mut task = TaskSummary {
        id: format!("trace:{date}/{name}"),
        title: name.to_owned(),
        date: date.to_owned(),
        created_at: None,
        updated_at: fs::symlink_metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .map(|time| DateTime::<Utc>::from(time).to_rfc3339()),
        status: TaskStatus::Unknown(String::new()),
        source: TaskSource::Trace,
        workflow_type: None,
        workflow_record_id: None,
        workflow_reference: None,
        summary: None,
        trace_dir: Some(path.to_owned()),
        workflow_dir: None,
        final_count: 0,
        raw_bytes: 0,
        tmp_bytes: 0,
        final_bytes: 0,
        warnings: Vec::new(),
    };

    let mut original_status = String::new();
    let readme = path.join("README.md");
    match fs::symlink_metadata(&readme) {
        Ok(metadata) if metadata.is_file() => match fs::read_to_string(&readme) {
            Ok(contents) => parse_readme(&contents, &mut task, &mut original_status),
            Err(error) => task
                .warnings
                .push(format!("Cannot read README.md: {error}")),
        },
        Ok(_) => task.warnings.push("README.md is not a regular file".into()),
        Err(error) => task
            .warnings
            .push(format!("Cannot read README.md: {error}")),
    }
    task.raw_bytes = directory_usage(&path.join("raw"), &mut task.warnings).bytes;
    task.tmp_bytes = reclaimable_bytes(&trace_scratch_root(path), &mut task.warnings);
    let final_usage = directory_usage(&path.join("final"), &mut task.warnings);
    task.final_count = final_usage.file_count;
    task.final_bytes = final_usage.bytes;
    ScannedTrace {
        task,
        original_status,
    }
}

fn parse_readme(contents: &str, task: &mut TaskSummary, original_status: &mut String) {
    let mut title_found = false;
    let mut date_found = false;
    let mut status_found = false;
    let mut in_header = true;
    let mut in_summary = false;
    let mut summary_lines = Vec::new();

    let body = match extract_frontmatter(contents) {
        Frontmatter::Parsed {
            entries,
            body,
            warnings,
        } => {
            task.warnings.extend(warnings);
            for (key, value) in entries {
                apply_metadata_entry(
                    &key,
                    &value,
                    task,
                    original_status,
                    &mut title_found,
                    &mut date_found,
                    &mut status_found,
                );
            }
            in_header = false;
            body
        }
        Frontmatter::Unclosed => {
            task.warnings
                .push("Unclosed YAML frontmatter in README.md".into());
            in_header = false;
            ""
        }
        Frontmatter::None => contents,
    };

    for line in markdown_lines(body) {
        if let Some((level, title)) = heading(line) {
            if level == 1 && !title_found {
                task.title = title.to_owned();
                title_found = true;
            }
            if level > 1 {
                in_header = false;
            }
            in_summary = level == 2
                && summary_lines.is_empty()
                && matches!(
                    title.to_lowercase().as_str(),
                    "任务简要说明" | "任務簡要說明" | "task summary" | "summary"
                );
            continue;
        }
        if in_summary {
            if line.is_empty() {
                in_summary = summary_lines.is_empty();
            } else {
                summary_lines.push(line);
            }
        }
        if !in_header {
            continue;
        }

        let Some((key, value)) = metadata(line) else {
            continue;
        };
        apply_metadata_entry(
            &key,
            value,
            task,
            original_status,
            &mut title_found,
            &mut date_found,
            &mut status_found,
        );
    }

    if !title_found {
        task.warnings.push("Missing title in README.md".into());
    }
    if !date_found {
        task.warnings.push("Missing date in README.md".into());
    }
    if !status_found {
        task.warnings.push("Missing status in README.md".into());
    }
    if !summary_lines.is_empty() {
        task.summary = Some(summary_lines.join(" "));
    }
}

fn apply_metadata_entry(
    key: &str,
    value: &str,
    task: &mut TaskSummary,
    original_status: &mut String,
    title_found: &mut bool,
    date_found: &mut bool,
    status_found: &mut bool,
) {
    match key {
        "title" | "标题" | "標題" => {
            if !value.is_empty() {
                task.title = value.to_owned();
                *title_found = true;
            }
        }
        "日期" | "date" => {
            *date_found = true;
            if valid_date(value) {
                task.date = value.to_owned();
            } else {
                task.warnings
                    .push(format!("Invalid date in README.md: {value:?}"));
            }
        }
        "创建时间" | "建立時間" | "創建時間" | "created" | "created at" | "created_at" =>
        {
            task.created_at = timestamp(value, &mut task.warnings, "created timestamp");
        }
        "更新时间" | "更新時間" | "updated" | "updated at" | "updated_at" => {
            if let Some(updated_at) = timestamp(value, &mut task.warnings, "updated timestamp") {
                task.updated_at = Some(updated_at);
            }
        }
        "状态" | "狀態" | "status" | "task status" | "task_status" => {
            *status_found = true;
            *original_status = value.to_owned();
            task.status = TaskStatus::parse(value);
            if value.is_empty() {
                task.warnings.push("Missing status in README.md".into());
            } else if let TaskStatus::Unknown(original) = &task.status {
                if !original.is_empty() {
                    task.warnings
                        .push(format!("Unknown status in README.md: {original:?}"));
                }
            }
        }
        "关联工作流记录"
        | "關聯工作流記錄"
        | "linked workflow record"
        | "workflow record"
        | "workflow_record"
        | "workflow_record_id"
        | "linked_task" => {
            let reference = link_target(value).unwrap_or(value);
            if !matches!(
                reference.to_lowercase().as_str(),
                "" | "null" | "~" | "无" | "無" | "none" | "-"
            ) {
                task.workflow_record_id = find_record_id(reference).map(str::to_owned);
                task.workflow_reference = Some(reference.to_owned());
            }
        }
        _ => {}
    }
}

enum Frontmatter<'a> {
    None,
    Unclosed,
    Parsed {
        entries: Vec<(String, String)>,
        body: &'a str,
        warnings: Vec<String>,
    },
}

fn extract_frontmatter(contents: &str) -> Frontmatter<'_> {
    let text = contents.trim_start_matches('\u{feff}');
    let Some(first_end) = text.find('\n') else {
        return if text.trim() == "---" {
            Frontmatter::Unclosed
        } else {
            Frontmatter::None
        };
    };
    if text[..first_end].trim() != "---" {
        return Frontmatter::None;
    }

    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut offset = first_end + 1;
    let rest = &text[offset..];
    for raw_line in rest.split_inclusive('\n') {
        let line = raw_line.trim();
        offset += raw_line.len();
        if matches!(line, "---" | "...") {
            return Frontmatter::Parsed {
                entries,
                body: &text[offset..],
                warnings,
            };
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, raw_value)) = line.split_once(':') else {
            warnings.push(format!(
                "Invalid YAML frontmatter line in README.md: {line:?}"
            ));
            continue;
        };
        let key = key.trim().to_lowercase();
        if key.is_empty() {
            warnings.push(format!(
                "Invalid YAML frontmatter line in README.md: {line:?}"
            ));
            continue;
        }
        entries.push((key, unquote_yaml_scalar(raw_value)));
    }
    Frontmatter::Unclosed
}

fn unquote_yaml_scalar(raw: &str) -> String {
    let value = raw.trim();
    if let Some(rest) = value.strip_prefix('"') {
        let mut out = String::with_capacity(rest.len());
        let mut chars = rest.char_indices();
        while let Some((_, ch)) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some((_, '"')) => out.push('"'),
                    Some((_, '\\')) => out.push('\\'),
                    Some((_, 'n')) => out.push('\n'),
                    Some((_, 't')) => out.push('\t'),
                    Some((_, other)) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else if ch == '"' {
                let trailing = chars.as_str().trim();
                if trailing.is_empty() || trailing.starts_with('#') {
                    return out.trim().to_owned();
                }
                break;
            } else {
                out.push(ch);
            }
        }
    }
    if let Some(rest) = value.strip_prefix('\'') {
        let mut out = String::with_capacity(rest.len());
        let mut chars = rest.char_indices().peekable();
        while let Some((_, ch)) = chars.next() {
            if ch == '\'' {
                if matches!(chars.peek(), Some((_, '\''))) {
                    chars.next();
                    out.push('\'');
                } else {
                    let trailing = chars
                        .peek()
                        .map(|(idx, _)| rest[*idx..].trim())
                        .unwrap_or("");
                    if trailing.is_empty() || trailing.starts_with('#') {
                        return out.trim().to_owned();
                    }
                    break;
                }
            } else {
                out.push(ch);
            }
        }
    }
    let mut end = value.len();
    let mut prev_space = false;
    for (idx, ch) in value.char_indices() {
        if ch == '#' && prev_space {
            end = idx;
            break;
        }
        prev_space = ch.is_whitespace();
    }
    value[..end].trim().to_owned()
}

fn markdown_lines(contents: &str) -> impl Iterator<Item = &str> {
    let mut fence = None;
    contents
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter_map(move |line| {
            if let Some((marker, width)) = fence {
                let trailing = line.trim_start_matches(marker);
                if line.len() - trailing.len() >= width && trailing.is_empty() {
                    fence = None;
                }
                return None;
            }
            let marker = line.chars().next();
            if let Some(marker @ ('`' | '~')) = marker {
                let width = line.len() - line.trim_start_matches(marker).len();
                if width >= 3 {
                    fence = Some((marker, width));
                    return Some("");
                }
            }
            Some(line)
        })
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let title = line.trim_start_matches('#');
    let level = line.len() - title.len();
    if !(1..=6).contains(&level) || !title.starts_with(char::is_whitespace) {
        return None;
    }
    let title = title.trim();
    let without_closing_marker = title.trim_end_matches('#');
    let title = if without_closing_marker.ends_with(char::is_whitespace) {
        without_closing_marker.trim_end()
    } else {
        title
    };
    (!title.is_empty()).then_some((level, title))
}

fn metadata(line: &str) -> Option<(String, &str)> {
    let line = line.strip_prefix(['-', '*', '+'])?.trim_start();
    let (key, value) = line.strip_prefix("**")?.split_once("**")?;
    let key = key.trim();
    let value = if key.ends_with([':', '：']) {
        value
    } else {
        value.trim_start().strip_prefix([':', '：'])?
    };
    let key = key.trim_end_matches([':', '：']).trim_end().to_lowercase();
    let value = value.trim().trim_matches('`').trim();
    Some((key, value))
}

fn timestamp(value: &str, warnings: &mut Vec<String>, label: &str) -> Option<String> {
    match Timestamp::parse(value) {
        Some(Timestamp::Zoned(_)) => Some(value.to_owned()),
        Some(Timestamp::Local(_)) => Some(value.replace(' ', "T")),
        None => {
            warnings.push(format!("Invalid {label} in README.md: {value:?}"));
            None
        }
    }
}

fn link_target(value: &str) -> Option<&str> {
    let (_, target) = value.strip_prefix('[')?.split_once("](")?;
    let target = target.strip_suffix(')')?.trim();
    Some(target.trim_start_matches('<').trim_end_matches('>'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{scan_workspace, Workspace};

    #[test]
    fn scans_visible_trace_directories_and_keeps_tasks_with_missing_readme() {
        let trace_root = tempfile::tempdir().unwrap();
        for path in [
            "2025-04-01/earlier",
            "2026-10-04/later",
            "2026-10-04/.hidden",
            ".2026-10-04/task",
            "2026-9-04/bad-format",
            "2026-02-30/bad-date",
            "misc/task",
        ] {
            fs::create_dir_all(trace_root.path().join(path)).unwrap();
        }
        fs::write(trace_root.path().join("2026-10-04/not-a-task"), "").unwrap();
        let workspace = Workspace {
            trace_root: Some(trace_root.path().into()),
            ..Workspace::default()
        };

        let scan = scan_workspace(&workspace);
        let ids: Vec<_> = scan.tasks.iter().map(|task| task.id.as_str()).collect();
        assert_eq!(ids, ["trace:2026-10-04/later", "trace:2025-04-01/earlier"]);
        assert_eq!(scan.tasks[0].title, "later");
        assert_eq!(scan.tasks[0].date, "2026-10-04");
        assert_eq!(scan.tasks[0].source, TaskSource::Trace);
        assert_eq!(scan.tasks[0].status, TaskStatus::Unknown(String::new()));
        assert!(scan.tasks[0]
            .warnings
            .iter()
            .any(|warning| warning.contains("README.md")));
        assert!(scan.warnings.is_empty());
    }
    #[test]
    fn reads_trace_metadata_and_first_summary_paragraph() {
        let trace_root = tempfile::tempdir().unwrap();
        let trace = trace_root.path().join("2026-10-04/example");
        fs::create_dir_all(&trace).unwrap();
        fs::write(
            trace.join("README.md"),
            "# Example Trace\n\n- **日期** ： 2026-10-03\n- **创建时间**: `2026-10-04T10:07:03+08:00`\n- **状态** ：進行中\n- **关联工作流记录**：[Record](../TASK-20261004-100703-a12345fedcba)\n\n## 任务简要说明\n\nFirst summary line.\nContinued.\n\nSecond paragraph.\n",
        )
        .unwrap();

        let scan = scan_workspace(&Workspace {
            trace_root: Some(trace_root.path().into()),
            ..Workspace::default()
        });
        let task = &scan.tasks[0];
        assert_eq!(task.id, "trace:2026-10-04/example");
        assert_eq!(task.title, "Example Trace");
        assert_eq!(task.date, "2026-10-03");
        assert_eq!(
            task.created_at.as_deref(),
            Some("2026-10-04T10:07:03+08:00")
        );
        assert_eq!(task.status, TaskStatus::InProgress);
        assert_eq!(
            task.workflow_record_id.as_deref(),
            Some("TASK-20261004-100703-a12345fedcba")
        );
        assert_eq!(
            task.workflow_reference.as_deref(),
            Some("../TASK-20261004-100703-a12345fedcba")
        );
        assert_eq!(
            task.summary.as_deref(),
            Some("First summary line. Continued.")
        );
        assert_eq!(task.warnings.len(), 1);
        assert!(task.warnings[0].contains("Dangling Workflow Record link"));
    }

    #[test]
    fn counts_nested_trace_files_in_each_artifact_category() {
        let trace_root = tempfile::tempdir().unwrap();
        let trace = trace_root.path().join("2026-10-04/example");
        for (file, contents) in [
            ("raw/attachments/data.txt", "input"),
            ("tmp/scratch.txt", "working"),
            ("final/report.md", "summary"),
            ("final/nested/result.json", "{}"),
            ("unrelated.txt", "ignore me"),
        ] {
            let file = trace.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, contents).unwrap();
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(trace.join("raw"), trace.join("final/external-dir")).unwrap();
            symlink(trace.join("unrelated.txt"), trace.join("tmp/external-file")).unwrap();
        }

        let scan = scan_workspace(&Workspace {
            trace_root: Some(trace_root.path().into()),
            ..Workspace::default()
        });
        let task = &scan.tasks[0];
        assert_eq!(
            (
                task.raw_bytes,
                task.tmp_bytes,
                task.final_bytes,
                task.final_count
            ),
            (5, 7, 9, 2)
        );
    }

    #[test]
    fn malformed_readme_keeps_the_trace_and_explains_fallback_values() {
        let trace_root = tempfile::tempdir().unwrap();
        let trace = trace_root.path().join("2026-10-04/malformed");
        fs::create_dir_all(&trace).unwrap();
        fs::write(
            trace.join("README.md"),
            "```md\n# Example inside a code block\n```\n- **Date**: 2026-12-99\n- **Created at**: yesterday\n- **Status**: suspended\n- **Workflow Record**: none\n",
        )
        .unwrap();

        let scan = scan_workspace(&Workspace {
            trace_root: Some(trace_root.path().into()),
            ..Workspace::default()
        });
        let task = &scan.tasks[0];
        assert_eq!(task.title, "malformed");
        assert_eq!(task.date, "2026-10-04");
        assert_eq!(task.created_at, None);
        assert_eq!(task.status, TaskStatus::Unknown("suspended".into()));
        assert_eq!(task.workflow_record_id, None);
        assert_eq!(task.workflow_reference, None);
        assert_eq!(task.warnings.len(), 4);
        for detail in [
            "Missing title",
            "Invalid date",
            "Invalid created timestamp",
            "Unknown status",
        ] {
            assert!(task.warnings.iter().any(|warning| warning.contains(detail)));
        }
    }

    #[test]
    fn reads_yaml_frontmatter_and_body_summary() {
        let trace_root = tempfile::tempdir().unwrap();
        let trace = trace_root.path().join("2026-11-25/frontmatter-example");
        fs::create_dir_all(&trace).unwrap();
        fs::write(
            trace.join("README.md"),
            "\u{feff}---\r\ndate: 2026-11-25\r\ncreated_at: 2026-11-25T09:10:00+08:00\r\nupdated_at: \"2026-11-25T09:30:00+08:00\" # refreshed\r\nstatus: completed\r\nworkflow_record: null\r\n---\r\n\r\n# Frontmatter Task\r\n\r\n## 任务简要说明\r\n\r\nSummary line one.\r\nSummary line two.\r\n\r\nSecond paragraph.\r\n",
        )
        .unwrap();

        let scan = scan_workspace(&Workspace {
            trace_root: Some(trace_root.path().into()),
            ..Workspace::default()
        });
        let task = &scan.tasks[0];
        assert_eq!(task.id, "trace:2026-11-25/frontmatter-example");
        assert_eq!(task.title, "Frontmatter Task");
        assert_eq!(task.date, "2026-11-25");
        assert_eq!(
            task.created_at.as_deref(),
            Some("2026-11-25T09:10:00+08:00")
        );
        assert_eq!(
            task.updated_at.as_deref(),
            Some("2026-11-25T09:30:00+08:00")
        );
        assert_eq!(task.status, TaskStatus::Completed);
        assert_eq!(task.workflow_record_id, None);
        assert_eq!(task.workflow_reference, None);
        assert_eq!(
            task.summary.as_deref(),
            Some("Summary line one. Summary line two.")
        );
        assert!(task.warnings.is_empty(), "{:?}", task.warnings);
    }

    #[test]
    fn yaml_frontmatter_title_and_workflow_record_are_parsed() {
        let trace_root = tempfile::tempdir().unwrap();
        let trace = trace_root.path().join("2026-11-25/linked-frontmatter");
        fs::create_dir_all(&trace).unwrap();
        fs::write(
            trace.join("README.md"),
            "---\ntitle: 'Quoted ''Title'' #kept'\ndate: 2026-11-24\ncreated_at: 2026-11-24T10:00:00+08:00\nupdated_at: 2026-11-25T10:00:00+08:00\nstatus: in_progress # active\nworkflow_record: TASK-20261124-100000-abcdef123456\n---\n\n# Body Heading Should Not Override\n",
        )
        .unwrap();

        let scan = scan_workspace(&Workspace {
            trace_root: Some(trace_root.path().into()),
            ..Workspace::default()
        });
        let task = &scan.tasks[0];
        assert_eq!(task.title, "Quoted 'Title' #kept");
        assert_eq!(task.date, "2026-11-24");
        assert_eq!(task.status, TaskStatus::InProgress);
        assert_eq!(
            task.workflow_record_id.as_deref(),
            Some("TASK-20261124-100000-abcdef123456")
        );
        assert_eq!(task.warnings.len(), 1);
        assert!(task.warnings[0].contains("Dangling Workflow Record link"));
    }

    #[test]
    fn unclosed_and_malformed_yaml_frontmatter_emit_warnings_without_panicking() {
        let trace_root = tempfile::tempdir().unwrap();
        let unclosed = trace_root.path().join("2026-11-25/unclosed");
        fs::create_dir_all(&unclosed).unwrap();
        fs::write(
            unclosed.join("README.md"),
            "---\ndate: 2026-11-25\nstatus: completed\n",
        )
        .unwrap();

        let malformed = trace_root.path().join("2026-11-25/malformed-fm");
        fs::create_dir_all(&malformed).unwrap();
        fs::write(
            malformed.join("README.md"),
            "---\nnot a key value line\ndate: 2026-99-99\nstatus: bogus\n---\n",
        )
        .unwrap();

        let scan = scan_workspace(&Workspace {
            trace_root: Some(trace_root.path().into()),
            ..Workspace::default()
        });
        let unclosed_task = scan
            .tasks
            .iter()
            .find(|task| task.id.ends_with("/unclosed"))
            .unwrap();
        assert!(unclosed_task
            .warnings
            .iter()
            .any(|warning| warning.contains("Unclosed YAML frontmatter")));

        let malformed_task = scan
            .tasks
            .iter()
            .find(|task| task.id.ends_with("/malformed-fm"))
            .unwrap();
        for detail in [
            "Invalid YAML frontmatter line",
            "Invalid date",
            "Unknown status",
            "Missing title",
        ] {
            assert!(
                malformed_task
                    .warnings
                    .iter()
                    .any(|warning| warning.contains(detail)),
                "missing {detail:?} in {:?}",
                malformed_task.warnings
            );
        }
    }
}

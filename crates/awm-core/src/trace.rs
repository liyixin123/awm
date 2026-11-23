use crate::files::directory_usage;
use crate::{ScanResult, TaskSource, TaskStatus, TaskSummary, Workspace};
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use std::fs;
use std::path::{Path, PathBuf};

pub fn scan_workspace(workspace: &Workspace) -> ScanResult {
    let mut result = ScanResult::default();
    if let Some(trace_root) = &workspace.trace_root {
        for date_dir in visible_directories(trace_root, &mut result.warnings) {
            let Some(date) = date_dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !valid_date(date) {
                continue;
            }
            for trace_dir in visible_directories(&date_dir, &mut result.warnings) {
                if let Some(name) = trace_dir.file_name().and_then(|name| name.to_str()) {
                    result.tasks.push(scan_trace(&trace_dir, date, name));
                } else {
                    result.warnings.push(format!(
                        "Skipping Trace with a non-UTF-8 directory name: {}",
                        trace_dir.display()
                    ));
                }
            }
        }
    }
    result.tasks.sort_by(|left, right| {
        right
            .date
            .cmp(&left.date)
            .then_with(|| left.id.cmp(&right.id))
    });
    result
}

fn valid_date(date: &str) -> bool {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .is_ok_and(|parsed| parsed.format("%Y-%m-%d").to_string() == date)
        && date.len() == 10
}

pub(crate) fn visible_directories(path: &Path, warnings: &mut Vec<String>) -> Vec<PathBuf> {
    let mut directories = Vec::new();
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) => {
            warnings.push(format!("Cannot list {}: {error}", path.display()));
            return directories;
        }
    };

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                warnings.push(format!("Cannot read entry in {}: {error}", path.display()));
                continue;
            }
        };
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => directories.push(entry.path()),
            Ok(_) => {}
            Err(error) => warnings.push(format!(
                "Cannot inspect {}: {error}",
                entry.path().display()
            )),
        }
    }
    directories
}

fn scan_trace(path: &Path, date: &str, name: &str) -> TaskSummary {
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

    let readme = path.join("README.md");
    match fs::symlink_metadata(&readme) {
        Ok(metadata) if metadata.is_file() => match fs::read_to_string(&readme) {
            Ok(contents) => parse_readme(&contents, &mut task),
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
    task.tmp_bytes = directory_usage(&path.join("tmp"), &mut task.warnings).bytes;
    let final_usage = directory_usage(&path.join("final"), &mut task.warnings);
    task.final_count = final_usage.file_count;
    task.final_bytes = final_usage.bytes;
    task
}

fn parse_readme(contents: &str, task: &mut TaskSummary) {
    let mut title_found = false;
    let mut date_found = false;
    let mut status_found = false;
    let mut in_header = true;
    let mut in_summary = false;
    let mut summary_lines = Vec::new();

    for line in markdown_lines(contents) {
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
        match key.as_str() {
            "日期" | "date" => {
                date_found = true;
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
                if let Some(updated_at) = timestamp(value, &mut task.warnings, "updated timestamp")
                {
                    task.updated_at = Some(updated_at);
                }
            }
            "状态" | "狀態" | "status" | "task status" => {
                status_found = true;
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
            "关联工作流记录" | "關聯工作流記錄" | "linked workflow record" | "workflow record" =>
            {
                let reference = link_target(value).unwrap_or(value);
                if !matches!(
                    reference.to_lowercase().as_str(),
                    "" | "无" | "無" | "none" | "-"
                ) {
                    task.workflow_record_id = workflow_record_id(reference).map(str::to_owned);
                    task.workflow_reference = Some(reference.to_owned());
                }
            }
            _ => {}
        }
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
    if DateTime::parse_from_rfc3339(value).is_ok() {
        return Some(value.to_owned());
    }
    let iso = value.replace(' ', "T");
    if NaiveDateTime::parse_from_str(&iso, "%Y-%m-%dT%H:%M:%S%.f").is_ok() {
        return Some(iso);
    }
    warnings.push(format!("Invalid {label} in README.md: {value:?}"));
    None
}

fn link_target(value: &str) -> Option<&str> {
    let (_, target) = value.strip_prefix('[')?.split_once("](")?;
    let target = target.strip_suffix(')')?.trim();
    Some(target.trim_start_matches('<').trim_end_matches('>'))
}

pub(crate) fn workflow_record_id(reference: &str) -> Option<&str> {
    reference
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '-')
        .find(|word| {
            let Some(rest) = word.strip_prefix("TASK-") else {
                return false;
            };
            let mut parts = rest.split('-');
            match (parts.next(), parts.next(), parts.next(), parts.next()) {
                (Some(date), Some(time), Some(suffix), None) => {
                    date.len() == 8
                        && date.bytes().all(|byte| byte.is_ascii_digit())
                        && time.len() == 6
                        && time.bytes().all(|byte| byte.is_ascii_digit())
                        && suffix.len() == 12
                        && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
                }
                _ => false,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(task.warnings.is_empty());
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
}

use crate::files::{directory_usage, visible_directories};
use crate::scratch::{reclaimable_bytes, reclaimable_name, workflow_scratch_roots};
use crate::timestamp::Timestamp;
use crate::{TaskSource, TaskStatus, TaskSummary};
use chrono::NaiveDate;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const RECORD_FILE: &str = "task.json";

pub(crate) struct ScannedWorkflow {
    pub task: TaskSummary,
    pub original_status: String,
    pub trace_paths: Vec<PathBuf>,
}

pub(crate) fn scan_workflow_records(
    trace_root: &Path,
    warnings: &mut Vec<String>,
) -> Vec<ScannedWorkflow> {
    let mut tasks = Vec::new();
    for year_dir in visible_directories(trace_root, warnings) {
        let Some(year) = year_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if year.len() != 4 || !year.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        for path in visible_directories(&year_dir, warnings) {
            match scan_record(&path, year) {
                Ok(record) => tasks.push(record),
                Err(error) => warnings.push(format!(
                    "Cannot scan Workflow Record {}: {error}",
                    path.display()
                )),
            }
        }
    }
    tasks
}

pub(crate) fn scan_record(path: &Path, date_hint: &str) -> Result<ScannedWorkflow, String> {
    let record = read_record(path)?;
    let id = field(&record, "id")
        .filter(|id| is_record_id(id) || (date_hint.len() == 10 && !id.starts_with("TASK-")))
        .ok_or("Missing or invalid Workflow Record ID in task.json")?;
    let mut warnings = Vec::new();
    let created_at = parsed_timestamp(&record, "created_at", &mut warnings);
    let updated_at = parsed_timestamp(&record, "updated_at", &mut warnings);
    let date = if date_hint.len() == 10 {
        date_hint.to_owned()
    } else {
        created_at
            .as_deref()
            .or(updated_at.as_deref())
            .and_then(|value| value.get(..10))
            .map(str::to_owned)
            .or_else(|| {
                NaiveDate::parse_from_str(id.split('-').nth(1)?, "%Y%m%d")
                    .ok()
                    .map(|date| date.to_string())
            })
            .unwrap_or_else(|| format!("{date_hint}-01-01"))
    };
    let original_status = field(&record, "status").unwrap_or_default();
    let status = TaskStatus::parse(original_status);
    if original_status.is_empty() {
        warnings.push("Missing status in task.json".into());
    } else if let TaskStatus::Unknown(original) = &status {
        if !original.is_empty() {
            warnings.push(format!("Unknown status in task.json: {original:?}"));
        }
    }
    let raw_bytes = directory_usage(&path.join("input"), &mut warnings).bytes;
    let output = directory_usage(&path.join("output"), &mut warnings);
    let tmp_bytes = workflow_scratch_roots(path, &mut warnings, reclaimable_name)
        .fold(0u64, |bytes, root| {
            bytes.saturating_add(reclaimable_bytes(&root, &mut warnings))
        });
    let tags = crate::tags::json_tags(record.get("tags"), &mut warnings);
    let task = TaskSummary {
        id: id.to_owned(),
        title: field(&record, "title").unwrap_or(id).to_owned(),
        date,
        created_at,
        updated_at,
        status,
        source: TaskSource::Workflow,
        workflow_type: field(&record, "workflow").map(str::to_owned),
        workflow_record_id: Some(id.to_owned()),
        workflow_reference: None,
        summary: field(&record, "goal").map(str::to_owned),
        tags,
        trace_dir: None,
        workflow_dir: Some(path.to_owned()),
        final_count: output.file_count,
        raw_bytes,
        tmp_bytes,
        final_bytes: output.bytes,
        warnings,
    };
    Ok(ScannedWorkflow {
        task,
        original_status: original_status.to_owned(),
        trace_paths: ["trace_dir", "trace_path"]
            .into_iter()
            .filter_map(|key| field(&record, key).map(PathBuf::from))
            .collect(),
    })
}

pub(crate) fn read_record(path: &Path) -> Result<Value, String> {
    let metadata_path = path.join(RECORD_FILE);
    if !fs::symlink_metadata(&metadata_path).is_ok_and(|metadata| metadata.is_file()) {
        return Err("task.json is missing or is not a regular file".into());
    }
    let contents = fs::read_to_string(metadata_path)
        .map_err(|error| format!("Cannot read task.json: {error}"))?;
    parse_record(&contents)
}

pub(crate) fn parse_record(contents: &str) -> Result<Value, String> {
    serde_json::from_str(contents.strip_prefix('\u{feff}').unwrap_or(contents))
        .map_err(|error| format!("Invalid task.json: {error}"))
}

fn field<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
    record
        .get(key)?
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn parsed_timestamp(record: &Value, key: &str, warnings: &mut Vec<String>) -> Option<String> {
    let value = field(record, key)?;
    if Timestamp::parse(value).is_some() {
        return Some(value.replace(' ', "T"));
    }
    warnings.push(format!("Invalid {key} in task.json: {value:?}"));
    None
}

pub(crate) fn find_record_id(reference: &str) -> Option<&str> {
    reference
        .split(|character: char| !character.is_ascii_alphanumeric() && character != '-')
        .find(|word| is_record_id(word))
}

fn is_record_id(value: &str) -> bool {
    let mut parts = value.split('-');
    let (Some("TASK"), Some(date), Some(time), Some(suffix), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    date.len() == 8
        && date.bytes().all(|byte| byte.is_ascii_digit())
        && time.len() == 6
        && time.bytes().all(|byte| byte.is_ascii_digit())
        && suffix.len() == 12
        && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
}

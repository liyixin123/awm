use serde::{Serialize, Serializer};
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskSource {
    Trace,
    Workflow,
    Linked,
}

impl TaskSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trace => "trace",
            Self::Workflow => "workflow",
            Self::Linked => "linked",
        }
    }
}

impl FromStr for TaskSource {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "trace" => Ok(Self::Trace),
            "workflow" => Ok(Self::Workflow),
            "linked" => Ok(Self::Linked),
            _ => Err("expected trace, workflow, or linked"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TaskStatus {
    Pending,
    InProgress,
    Blocked,
    Completed,
    Archived,
    Unknown(String),
}

impl TaskStatus {
    pub fn parse(value: &str) -> Self {
        let normalized: String = value
            .trim()
            .to_lowercase()
            .chars()
            .filter(|character| !character.is_whitespace() && !matches!(character, '-' | '_'))
            .collect();
        match normalized.as_str() {
            "pending" | "todo" | "待处理" | "待處理" | "待办" | "待辦" | "未开始" | "未開始" => {
                Self::Pending
            }
            "inprogress" | "running" | "doing" | "wip" | "进行中" | "進行中" => {
                Self::InProgress
            }
            "blocked" | "阻塞" | "已阻塞" | "受阻" => Self::Blocked,
            "completed" | "complete" | "done" | "finished" | "完成" | "已完成" => {
                Self::Completed
            }
            "archived" | "archive" | "归档" | "歸檔" | "已归档" | "已歸檔" => {
                Self::Archived
            }
            "unknown" | "未知" | "不明" => Self::Unknown(String::new()),
            _ => Self::Unknown(value.trim().to_owned()),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Blocked => "blocked",
            Self::Completed => "completed",
            Self::Archived => "archived",
            Self::Unknown(_) => "unknown",
        }
    }
}

impl fmt::Display for TaskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for TaskStatus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskSummary {
    pub id: String,
    pub title: String,
    pub date: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub status: TaskStatus,
    pub source: TaskSource,
    pub workflow_type: Option<String>,
    pub workflow_record_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_reference: Option<String>,
    pub summary: Option<String>,
    pub tags: Vec<String>,
    pub trace_dir: Option<PathBuf>,
    pub workflow_dir: Option<PathBuf>,
    pub final_count: usize,
    pub raw_bytes: u64,
    pub tmp_bytes: u64,
    pub final_bytes: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub tasks: Vec<TaskSummary>,
    pub warnings: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_canonical_statuses_and_bilingual_aliases() {
        for (values, expected) in [
            (["pending", "To-do", "待处理"], TaskStatus::Pending),
            (
                ["in_progress", "In Progress", "進行中"],
                TaskStatus::InProgress,
            ),
            (["blocked", " BLOCKED ", "受阻"], TaskStatus::Blocked),
            (["completed", "Done", "已完成"], TaskStatus::Completed),
            (["archived", "Archive", "已歸檔"], TaskStatus::Archived),
            (
                ["unknown", "UNKNOWN", "未知"],
                TaskStatus::Unknown(String::new()),
            ),
        ] {
            for value in values {
                assert_eq!(TaskStatus::parse(value), expected, "{value}");
            }
        }
    }
}

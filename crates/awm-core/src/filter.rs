use crate::{DateRange, Month, TaskSource, TaskStatus, TaskSummary};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TagMatchMode {
    #[default]
    All,
    Any,
}

/// A set of filters for the unified Task list. Every enabled filter must match.
#[derive(Clone, Debug, Default)]
pub struct TaskFilter {
    pub month: Option<Month>,
    pub date_range: Option<DateRange>,
    pub source: Option<TaskSource>,
    /// Match any selected canonical status. An empty list accepts every status.
    pub statuses: Vec<TaskStatus>,
    pub query: Option<String>,
    /// Require non-zero temporary bytes across the Task's Trace and Workflow Record.
    pub has_tmp: bool,
    pub tags: Vec<String>,
    pub tag_mode: TagMatchMode,
    pub untagged: bool,
}

impl TaskFilter {
    pub fn matches(&self, task: &TaskSummary) -> bool {
        self.month.is_none_or(|month| month.matches(&task.date))
            && self
                .date_range
                .is_none_or(|range| range.matches(&task.date))
            && self.source.is_none_or(|source| task.source == source)
            && (self.statuses.is_empty()
                || self
                    .statuses
                    .iter()
                    .any(|status| status.as_str() == task.status.as_str()))
            && (!self.has_tmp || task.tmp_bytes > 0)
            && self.matches_tags(task)
            && self.query.as_deref().is_none_or(|query| {
                let query = query.to_lowercase();
                [
                    Some(task.title.as_str()),
                    task.summary.as_deref(),
                    task.workflow_type.as_deref(),
                    task.workflow_record_id.as_deref(),
                ]
                .into_iter()
                .flatten()
                .chain(task.tags.iter().map(String::as_str))
                .any(|field| field.to_lowercase().contains(&query))
            })
    }

    fn matches_tags(&self, task: &TaskSummary) -> bool {
        if self.untagged {
            return self.tags.is_empty() && task.tags.is_empty();
        }
        if self.tags.is_empty() {
            return true;
        }
        let matches = |wanted: &String| {
            task.tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(wanted.trim()))
        };
        match self.tag_mode {
            TagMatchMode::All => self.tags.iter().all(matches),
            TagMatchMode::Any => self.tags.iter().any(matches),
        }
    }
}

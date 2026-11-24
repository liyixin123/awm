use crate::{DateRange, Month, TaskSource, TaskStatus, TaskSummary};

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
                .any(|field| field.to_lowercase().contains(&query))
            })
    }
}

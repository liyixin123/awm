use crate::{DateRange, Month, TaskStatus, TaskSummary};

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
    /// Match any selected canonical status. An empty list accepts every status.
    pub statuses: Vec<TaskStatus>,
    pub query: Option<String>,
    /// Require non-zero temporary bytes in the Task directory.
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
            && (self.statuses.is_empty()
                || self
                    .statuses
                    .iter()
                    .any(|status| status.as_str() == task.status.as_str()))
            && (!self.has_tmp || task.tmp_bytes > 0)
            && self.matches_tags(task)
            && self.query.as_deref().is_none_or(|query| {
                let query = query.to_lowercase();
                [Some(task.title.as_str()), task.summary.as_deref()]
                    .into_iter()
                    .flatten()
                    .chain(task.tags.iter().map(String::as_str))
                    .chain((!task.readme_body.is_empty()).then_some(task.readme_body.as_str()))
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

use std::collections::{BTreeMap, HashMap};

use awm_core::{Month, ScanResult, TaskFilter, TaskSummary};

pub struct Shell {
    current_month: Month,
    filter: TaskFilter,
    scan: Option<ScanResult>,
    visible_indices: Vec<usize>,
    months: Vec<Month>,
    current_month_has_tasks: bool,
    reclaimable_by_task: HashMap<String, u64>,
    reclaimable_bytes: u64,
    selected_id: Option<String>,
    selected_index: Option<usize>,
}

impl Shell {
    pub fn new(current_month: Month) -> Self {
        Self {
            current_month,
            filter: TaskFilter {
                month: Some(current_month),
                ..TaskFilter::default()
            },
            scan: None,
            visible_indices: Vec::new(),
            months: vec![current_month],
            current_month_has_tasks: false,
            reclaimable_by_task: HashMap::new(),
            reclaimable_bytes: 0,
            selected_id: None,
            selected_index: None,
        }
    }

    pub fn replace_scan(&mut self, scan: ScanResult, reclaimable_by_task: HashMap<String, u64>) {
        let selection_survives = self
            .selected_id
            .as_deref()
            .is_some_and(|id| scan.tasks.iter().any(|task| task.id == id));
        if !selection_survives {
            self.selected_id = None;
        }
        self.current_month_has_tasks = scan
            .tasks
            .iter()
            .any(|task| self.current_month.matches(&task.date));
        let mut months = BTreeMap::new();
        for task in &scan.tasks {
            if let Some(value) = task.date.get(..7) {
                if let Ok(month) = value.parse::<Month>() {
                    months.insert(month.to_string(), month);
                }
            }
        }
        months.insert(self.current_month.to_string(), self.current_month);
        if let Some(selected) = self.filter.month {
            months.insert(selected.to_string(), selected);
        }
        self.months = months.into_values().rev().collect();
        self.reclaimable_by_task = reclaimable_by_task;
        self.scan = Some(scan);
        self.apply_filter();
    }

    pub fn select(&mut self, id: &str) {
        self.selected_id = Some(id.to_owned());
        self.update_selected_index();
    }

    pub fn selected(&self) -> Option<&TaskSummary> {
        let index = self.selected_index?;
        self.visible_task(index)
    }

    pub fn visible_task(&self, index: usize) -> Option<&TaskSummary> {
        let task_index = *self.visible_indices.get(index)?;
        self.scan.as_ref()?.tasks.get(task_index)
    }

    pub fn filter(&self) -> &TaskFilter {
        &self.filter
    }

    pub fn months(&self) -> &[Month] {
        &self.months
    }

    pub fn warnings(&self) -> &[String] {
        self.scan.as_ref().map_or(&[], |scan| &scan.warnings)
    }

    pub fn has_tasks(&self) -> bool {
        self.scan
            .as_ref()
            .is_some_and(|scan| !scan.tasks.is_empty())
    }

    pub fn task_count(&self) -> usize {
        self.visible_indices.len()
    }

    pub fn reclaimable_bytes(&self) -> u64 {
        self.reclaimable_bytes
    }

    pub fn update_filter(&mut self, update: impl FnOnce(&mut TaskFilter)) {
        update(&mut self.filter);
        self.apply_filter();
    }

    fn apply_filter(&mut self) {
        self.visible_indices.clear();
        self.visible_indices.extend(
            self.scan
                .iter()
                .flat_map(|scan| scan.tasks.iter())
                .enumerate()
                .filter(|(_, task)| self.filter.matches(task))
                .map(|(index, _)| index),
        );
        self.reclaimable_bytes = self
            .visible_tasks()
            .filter_map(|task| self.reclaimable_by_task.get(&task.id))
            .fold(0u64, |total, bytes| total.saturating_add(*bytes));
        self.update_selected_index();
    }

    fn update_selected_index(&mut self) {
        self.selected_index = self
            .selected_id
            .as_deref()
            .and_then(|id| self.visible_tasks().position(|task| task.id == id));
    }

    pub fn visible_tasks(&self) -> impl ExactSizeIterator<Item = &TaskSummary> {
        let tasks = self
            .scan
            .as_ref()
            .map_or(&[][..], |scan| scan.tasks.as_slice());
        self.visible_indices.iter().map(|&index| &tasks[index])
    }

    pub fn offer_all_tasks(&self) -> bool {
        self.filter.month == Some(self.current_month)
            && self.has_tasks()
            && !self.current_month_has_tasks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use awm_core::{TaskSource, TaskStatus};

    #[test]
    fn empty_workspace_does_not_offer_all_tasks() {
        let mut shell = Shell::new("2026-11".parse().unwrap());
        shell.replace_scan(
            ScanResult {
                tasks: Vec::new(),
                warnings: Vec::new(),
            },
            HashMap::new(),
        );

        assert_eq!(shell.task_count(), 0);
        assert!(!shell.offer_all_tasks());
    }

    #[test]
    fn empty_current_month_can_switch_to_older_tasks() {
        let current_month = "2026-11".parse().unwrap();
        let mut shell = Shell::new(current_month);
        assert!(!shell.offer_all_tasks());

        shell.replace_scan(
            ScanResult {
                tasks: vec![task("older", "2026-10-31")],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );

        assert!(shell.visible_tasks().next().is_none());
        assert!(shell.offer_all_tasks());
        shell.update_filter(|filter| filter.month = None);
        assert!(!shell.offer_all_tasks());
        assert_eq!(shell.visible_tasks().next().unwrap().id, "older");
    }

    #[test]
    fn narrowing_results_combines_status_source_search_and_tmp() {
        let mut shell = Shell::new("2026-11".parse().unwrap());
        let mut matching = task("review", "2026-11-23");
        matching.title = "Release review".into();
        matching.status = TaskStatus::Unknown("needs-audit".into());
        matching.source = TaskSource::Linked;
        matching.tmp_bytes = 2048;
        let mut no_tmp = matching.clone();
        no_tmp.id = "no-tmp".into();
        no_tmp.tmp_bytes = 0;
        let mut wrong_source = matching.clone();
        wrong_source.id = "trace".into();
        wrong_source.source = TaskSource::Trace;
        let mut wrong_status = matching.clone();
        wrong_status.id = "completed".into();
        wrong_status.status = TaskStatus::Completed;
        let mut wrong_title = matching.clone();
        wrong_title.id = "unrelated".into();
        wrong_title.title = "Incident investigation".into();
        shell.replace_scan(
            ScanResult {
                tasks: vec![matching, no_tmp, wrong_source, wrong_status, wrong_title],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );

        shell.update_filter(|filter| {
            filter.statuses = vec![TaskStatus::Pending, TaskStatus::Unknown(String::new())];
            filter.source = Some(TaskSource::Linked);
            filter.query = Some("release".into());
            filter.has_tmp = true;
        });

        assert_eq!(
            shell
                .visible_tasks()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["review"]
        );
        assert!(!shell.offer_all_tasks());
    }

    #[test]
    fn refresh_keeps_selection_on_the_same_task_id() {
        let mut shell = Shell::new("2026-11".parse().unwrap());
        let original = task("selected", "2026-11-23");
        shell.replace_scan(
            ScanResult {
                tasks: vec![original.clone()],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );
        shell.select("selected");

        let mut updated = original;
        updated.title = "Updated title".into();
        shell.replace_scan(
            ScanResult {
                tasks: vec![task("newer", "2026-11-24"), updated],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );
        assert_eq!(shell.selected().unwrap().title, "Updated title");

        shell.replace_scan(
            ScanResult {
                tasks: vec![task("newer", "2026-11-24")],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );
        assert!(shell.selected().is_none());
    }

    fn task(id: &str, date: &str) -> TaskSummary {
        TaskSummary {
            id: id.into(),
            title: format!("Task {id}"),
            date: date.into(),
            created_at: None,
            updated_at: None,
            status: TaskStatus::Pending,
            source: TaskSource::Trace,
            workflow_type: None,
            workflow_record_id: None,
            workflow_reference: None,
            summary: None,
            trace_dir: None,
            workflow_dir: None,
            final_count: 0,
            raw_bytes: 0,
            tmp_bytes: 0,
            final_bytes: 0,
            warnings: Vec::new(),
        }
    }
}

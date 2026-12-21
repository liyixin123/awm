use std::collections::{BTreeSet, HashMap};

use awm_core::{DateRange, Month, ScanResult, TaskFilter, TaskSummary};

pub struct Shell {
    current_month: Month,
    saved_month: Option<Month>,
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
            saved_month: Some(current_month),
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
        let mut months = BTreeSet::new();
        for task in &scan.tasks {
            if let Some(value) = task.date.get(..7) {
                if let Ok(month) = value.parse::<Month>() {
                    months.insert(month);
                }
            }
        }
        months.insert(self.current_month);
        if let Some(selected) = self.filter.month {
            months.insert(selected);
        }
        if let Some(saved_month) = self.saved_month {
            months.insert(saved_month);
        }
        self.months = months.into_iter().rev().collect();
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

    /// Every Task in the loaded scan, ignoring the active filters.
    pub fn all_tasks(&self) -> &[TaskSummary] {
        self.scan.as_ref().map_or(&[][..], |scan| &scan.tasks)
    }

    /// The selected Task's index within the visible list, if it is visible.
    pub fn selected_index(&self) -> Option<usize> {
        self.selected_index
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

    pub fn total_task_count(&self) -> usize {
        self.scan.as_ref().map_or(0, |scan| scan.tasks.len())
    }

    pub fn reclaimable_bytes(&self) -> u64 {
        self.reclaimable_bytes
    }

    pub fn update_filter(&mut self, update: impl FnOnce(&mut TaskFilter)) {
        update(&mut self.filter);
        self.apply_filter();
    }

    pub fn add_tag(&mut self, tag: &str) {
        self.update_filter(|filter| {
            filter.untagged = false;
            if !filter.tags.iter().any(|selected| tag_eq(selected, tag)) {
                filter.tags.push(tag.to_owned());
            }
        });
    }

    pub fn toggle_tag(&mut self, tag: &str) {
        if self
            .filter
            .tags
            .iter()
            .any(|selected| tag_eq(selected, tag))
        {
            self.update_filter(|filter| filter.tags.retain(|selected| !tag_eq(selected, tag)));
        } else {
            self.add_tag(tag);
        }
    }

    pub fn set_untagged(&mut self, enabled: bool) {
        self.update_filter(|filter| {
            filter.untagged = enabled;
            if enabled {
                filter.tags.clear();
            }
        });
    }

    pub fn clear_tag_filter(&mut self) {
        self.update_filter(clear_tag_selection);
    }

    pub fn drill_down_to_tag(&mut self, tag: &str) {
        self.update_filter(|filter| {
            filter.untagged = false;
            filter.tags = vec![tag.to_owned()];
        });
    }

    pub fn tag_baseline_tasks(&self) -> impl Iterator<Item = &TaskSummary> {
        let mut filter = self.filter.clone();
        clear_tag_selection(&mut filter);
        self.scan
            .iter()
            .flat_map(|scan| &scan.tasks)
            .filter(move |task| filter.matches(task))
    }

    /// Apply a month filter (or `None` for all months) and clear any active date range.
    pub fn set_month(&mut self, month: Option<Month>) {
        self.saved_month = month;
        self.filter.month = month;
        self.filter.date_range = None;
        self.apply_filter();
    }

    /// Apply an inclusive date range and clear the active month filter while preserving `saved_month`.
    pub fn set_date_range(&mut self, range: DateRange) {
        self.filter.month = None;
        self.filter.date_range = Some(range);
        self.apply_filter();
    }

    /// Restore the month filter saved in month mode.
    pub fn restore_saved_month(&mut self) {
        self.set_month(self.saved_month);
    }

    /// Return the month the range calendar should open on: active range start, saved month, or current month.
    pub fn calendar_anchor_month(&self) -> Month {
        self.filter
            .date_range
            .map(|range| Month::from_date(range.start()))
            .or(self.saved_month)
            .unwrap_or(self.current_month)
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
        self.filter.date_range.is_none()
            && self.filter.month == Some(self.current_month)
            && self.has_tasks()
            && !self.current_month_has_tasks
    }
}

fn clear_tag_selection(filter: &mut TaskFilter) {
    filter.tags.clear();
    filter.untagged = false;
}

pub(crate) fn tag_eq(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

#[cfg(test)]
mod tests {
    use super::*;
    use awm_core::TaskStatus;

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
    fn narrowing_results_combines_status_search_and_tmp() {
        let mut shell = Shell::new("2026-11".parse().unwrap());
        let mut matching = task("review", "2026-11-23");
        matching.title = "Release review".into();
        matching.status = TaskStatus::Unknown("needs-audit".into());
        matching.tmp_bytes = 2048;
        let mut no_tmp = matching.clone();
        no_tmp.id = "no-tmp".into();
        no_tmp.tmp_bytes = 0;
        let mut wrong_status = matching.clone();
        wrong_status.id = "completed".into();
        wrong_status.status = TaskStatus::Completed;
        let mut wrong_title = matching.clone();
        wrong_title.id = "unrelated".into();
        wrong_title.title = "Incident investigation".into();
        shell.replace_scan(
            ScanResult {
                tasks: vec![matching, no_tmp, wrong_status, wrong_title],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );

        shell.update_filter(|filter| {
            filter.statuses = vec![TaskStatus::Pending, TaskStatus::Unknown(String::new())];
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

    #[test]
    fn set_date_range_preserves_saved_month_and_suppresses_offer_all_tasks() {
        let current_month = "2026-11".parse().unwrap();
        let mut shell = Shell::new(current_month);
        shell.replace_scan(
            ScanResult {
                tasks: vec![task("oct", "2026-10-28"), task("dec", "2026-12-02")],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );
        assert!(shell.offer_all_tasks());
        assert_eq!(shell.calendar_anchor_month(), current_month);

        let range = awm_core::DateRange::inclusive(
            chrono::NaiveDate::from_ymd_opt(2026, 10, 28).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 11, 10).unwrap(),
        );
        shell.set_date_range(range);

        assert_eq!(shell.filter().month, None);
        assert_eq!(shell.filter().date_range, Some(range));
        assert_eq!(shell.saved_month, Some(current_month));
        assert_eq!(
            shell.calendar_anchor_month(),
            Month::from_date(range.start())
        );
        assert!(!shell.offer_all_tasks());
        assert_eq!(
            shell
                .visible_tasks()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["oct"]
        );
    }

    #[test]
    fn restore_saved_month_reapplies_both_specific_month_and_all_months() {
        let oct: Month = "2026-10".parse().unwrap();
        let nov: Month = "2026-11".parse().unwrap();
        let mut shell = Shell::new(nov);
        shell.replace_scan(
            ScanResult {
                tasks: vec![task("oct", "2026-10-15"), task("nov", "2026-11-15")],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );

        let range = awm_core::DateRange::inclusive(
            chrono::NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
        );

        shell.set_month(Some(oct));
        assert_eq!(shell.calendar_anchor_month(), oct);
        assert_eq!(shell.task_count(), 1);
        shell.set_date_range(range);
        assert_eq!(shell.task_count(), 2);
        shell.restore_saved_month();
        assert_eq!(shell.filter().month, Some(oct));
        assert_eq!(shell.filter().date_range, None);
        assert_eq!(
            shell
                .visible_tasks()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["oct"]
        );

        shell.set_month(None);
        assert_eq!(shell.calendar_anchor_month(), nov);
        assert_eq!(shell.task_count(), 2);
        shell.set_date_range(awm_core::DateRange::inclusive(
            chrono::NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 10, 31).unwrap(),
        ));
        assert_eq!(shell.task_count(), 1);
        shell.restore_saved_month();
        assert_eq!(shell.filter().month, None);
        assert_eq!(shell.filter().date_range, None);
        assert_eq!(shell.task_count(), 2);
    }

    #[test]
    fn replace_scan_collects_ordered_months_and_preserves_active_date_range() {
        let oct: Month = "2026-10".parse().unwrap();
        let nov: Month = "2026-11".parse().unwrap();
        let dec: Month = "2026-12".parse().unwrap();
        let mut shell = Shell::new(nov);
        shell.set_month(Some(oct));
        let range = awm_core::DateRange::inclusive(
            chrono::NaiveDate::from_ymd_opt(2026, 10, 20).unwrap(),
            chrono::NaiveDate::from_ymd_opt(2026, 11, 5).unwrap(),
        );
        shell.set_date_range(range);

        shell.replace_scan(
            ScanResult {
                tasks: vec![task("nov", "2026-11-05"), task("dec", "2026-12-01")],
                warnings: Vec::new(),
            },
            HashMap::new(),
        );

        assert_eq!(shell.filter().date_range, Some(range));
        assert_eq!(shell.months(), &[dec, nov, oct]);
        assert_eq!(
            shell
                .visible_tasks()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["nov"]
        );
    }

    fn task(id: &str, date: &str) -> TaskSummary {
        TaskSummary {
            id: id.into(),
            title: format!("Task {id}"),
            date: date.into(),
            created_at: None,
            updated_at: None,
            status: TaskStatus::Pending,
            summary: None,
            tags: Vec::new(),
            readme_body: String::new(),
            trace_dir: Default::default(),
            final_count: 0,
            raw_bytes: 0,
            tmp_bytes: 0,
            final_bytes: 0,
            warnings: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tag_tests {
    use super::Shell;
    use awm_core::TagMatchMode;

    #[test]
    fn tag_actions_keep_untagged_and_selected_tags_mutually_exclusive() {
        let mut shell = Shell::new("2026-11".parse().unwrap());
        shell.update_filter(|filter| filter.tag_mode = TagMatchMode::Any);
        shell.set_untagged(true);
        shell.add_tag("Review");
        shell.add_tag("REVIEW");
        assert_eq!(shell.filter().tags, ["Review"]);
        assert!(!shell.filter().untagged);
        shell.toggle_tag("review");
        assert!(shell.filter().tags.is_empty());

        shell.toggle_tag("Bug");
        shell.toggle_tag("Review");
        assert_eq!(shell.filter().tags, ["Bug", "Review"]);
        shell.set_untagged(true);
        assert!(shell.filter().tags.is_empty());
        assert!(shell.filter().untagged);
        shell.set_untagged(false);
        assert!(!shell.filter().untagged);

        shell.set_untagged(true);
        shell.drill_down_to_tag("Bug");
        assert_eq!(shell.filter().tags, ["Bug"]);
        assert!(!shell.filter().untagged);
        shell.clear_tag_filter();
        assert!(shell.filter().tags.is_empty());
        assert!(!shell.filter().untagged);
        assert_eq!(shell.filter().tag_mode, TagMatchMode::Any);
    }
}

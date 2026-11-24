use awm_core::{DateRange, Month, TaskFilter};
use chrono::{Datelike, NaiveDate};
use gpui::{
    div, prelude::FluentBuilder as _, px, AnyElement, App, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    radio::{Radio, RadioGroup},
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Icon, IconName, Sizable as _,
};

use crate::{shell::Shell, workspace_view::WorkspaceView};

const WEEKDAY_LABELS: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];

/// Active tab mode inside the unified toolbar date popover.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateMenuMode {
    Month,
    Range,
}

/// Visual highlight state for a day cell in the range picker calendar.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DayHighlight {
    None,
    InRange,
    Endpoint,
}

/// State machine for the unified month / date-range toolbar menu.
#[derive(Clone, Copy)]
pub struct DateFilterMenu {
    open: bool,
    mode: DateMenuMode,
    calendar_month: Month,
    draft_start: Option<NaiveDate>,
}

impl DateFilterMenu {
    pub fn new(current_month: Month) -> Self {
        Self {
            open: false,
            mode: DateMenuMode::Month,
            calendar_month: current_month,
            draft_start: None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn mode(&self) -> DateMenuMode {
        self.mode
    }

    pub fn calendar_month(&self) -> Month {
        self.calendar_month
    }

    /// Format the toolbar trigger label from the currently applied date filter.
    pub fn trigger_label(filter: &TaskFilter) -> String {
        if let Some(range) = filter.date_range {
            range.to_string()
        } else if let Some(month) = filter.month {
            month.to_string()
        } else {
            "All months".to_owned()
        }
    }

    /// Sync menu open state from the popover without mutating the active filter.
    pub fn set_open(&mut self, open: bool, shell: &Shell) {
        self.open = open;
        self.draft_start = None;
        if let Some(range) = shell.filter().date_range {
            self.mode = DateMenuMode::Range;
            self.calendar_month = Month::from_date(range.start());
        } else {
            self.mode = DateMenuMode::Month;
            self.calendar_month = shell.last_month().unwrap_or_else(|| shell.current_month());
        }
    }

    /// Switch between month and date-range modes; returns `true` if `shell`'s active filter changed.
    pub fn select_mode(&mut self, mode: DateMenuMode, shell: &mut Shell) -> bool {
        if mode == self.mode {
            return false;
        }
        self.mode = mode;
        self.draft_start = None;
        match mode {
            DateMenuMode::Month => {
                shell.restore_last_month();
                true
            }
            DateMenuMode::Range => {
                self.calendar_month = shell
                    .filter()
                    .date_range
                    .map(|range| Month::from_date(range.start()))
                    .or_else(|| shell.last_month())
                    .unwrap_or_else(|| shell.current_month());
                false
            }
        }
    }

    /// Apply a month selection (or `None` for all months) and close the menu.
    pub fn choose_month(&mut self, month: Option<Month>, shell: &mut Shell) {
        shell.set_month(month);
        self.draft_start = None;
        self.mode = DateMenuMode::Month;
        self.open = false;
    }

    /// Step the range picker calendar backward by one month while keeping any pending start date.
    pub fn prev_calendar_month(&mut self) {
        self.calendar_month = self.calendar_month.prev();
    }

    /// Step the range picker calendar forward by one month while keeping any pending start date.
    pub fn next_calendar_month(&mut self) {
        self.calendar_month = self.calendar_month.next();
    }

    /// Record a calendar day click; returns `true` once the second click applies the range.
    pub fn choose_date(&mut self, date: NaiveDate, shell: &mut Shell) -> bool {
        let Some(first) = self.draft_start.take() else {
            self.draft_start = Some(date);
            return false;
        };
        let range = DateRange::inclusive(first, date);
        self.open = false;
        self.mode = DateMenuMode::Range;
        self.calendar_month = Month::from_date(range.start());
        shell.set_date_range(range);
        true
    }

    /// Determine how `date` should be highlighted given any in-progress draft or active range.
    pub fn day_highlight(&self, date: NaiveDate, active_range: Option<DateRange>) -> DayHighlight {
        if let Some(start) = self.draft_start {
            if date == start {
                DayHighlight::Endpoint
            } else {
                DayHighlight::None
            }
        } else if let Some(range) = active_range {
            if date == range.start() || date == range.end() {
                DayHighlight::Endpoint
            } else if range.contains(date) {
                DayHighlight::InRange
            } else {
                DayHighlight::None
            }
        } else {
            DayHighlight::None
        }
    }

    /// Return user-facing guidance below the range calendar.
    pub fn range_hint(&self, active_range: Option<DateRange>) -> String {
        if let Some(start) = self.draft_start {
            format!("Selected {start}; pick an end date.")
        } else if active_range.is_some() {
            "Click any date to start a new range.".to_owned()
        } else {
            "Pick a start and end date.".to_owned()
        }
    }

    /// Build a Monday-first 7-column calendar grid for `month`, padded to whole weeks.
    pub fn calendar_cells(month: Month) -> Vec<Option<NaiveDate>> {
        let leading_blanks = month.first_day().weekday().num_days_from_monday() as usize;
        let days_in_month = month.days_in_month() as usize;
        let mut cells = Vec::with_capacity(leading_blanks + days_in_month + 6);
        cells.resize(leading_blanks, None);
        for day in 1..=month.days_in_month() {
            cells.push(Some(month.day(day).expect("valid day in month")));
        }
        while cells.len() % 7 != 0 {
            cells.push(None);
        }
        cells
    }

    /// Render the unified popover body switching between month list and range calendar.
    pub(crate) fn render_content(
        self,
        selected_month: Option<Month>,
        active_range: Option<DateRange>,
        months: &[Month],
        today: NaiveDate,
        view: WeakEntity<WorkspaceView>,
        cx: &App,
    ) -> AnyElement {
        let mode_ix = match self.mode() {
            DateMenuMode::Month => 0,
            DateMenuMode::Range => 1,
        };
        let mode_view = view.clone();
        let switcher = RadioGroup::horizontal("date-filter-mode")
            .flex_none()
            .selected_index(Some(mode_ix))
            .child(Radio::new("mode-month").small().label("By month"))
            .child(Radio::new("mode-range").small().label("Date range"))
            .on_change(move |index, _, cx| {
                let mode = if *index == 0 {
                    DateMenuMode::Month
                } else {
                    DateMenuMode::Range
                };
                let _ = mode_view.update(cx, |view, cx| view.select_date_mode(mode, cx));
            });

        let body = match self.mode() {
            DateMenuMode::Month => render_month_list(selected_month, months, view, cx),
            DateMenuMode::Range => self.render_range_calendar(active_range, today, view, cx),
        };

        v_flex()
            .w(px(272.))
            .gap_3()
            .child(switcher)
            .child(body)
            .into_any_element()
    }

    fn render_range_calendar(
        self,
        active_range: Option<DateRange>,
        today: NaiveDate,
        view: WeakEntity<WorkspaceView>,
        cx: &App,
    ) -> AnyElement {
        let theme = cx.theme();
        let month = self.calendar_month();
        let prev_view = view.clone();
        let next_view = view.clone();
        let header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                Button::new("date-prev-month")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronLeft)
                    .accessibility_label("Previous month")
                    .tooltip("Previous month")
                    .on_click(move |_, _, cx| {
                        let _ = prev_view.update(cx, |view, cx| view.step_calendar_month(-1, cx));
                    }),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(month.to_string()),
            )
            .child(
                Button::new("date-next-month")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .accessibility_label("Next month")
                    .tooltip("Next month")
                    .on_click(move |_, _, cx| {
                        let _ = next_view.update(cx, |view, cx| view.step_calendar_month(1, cx));
                    }),
            );

        let weekdays = h_flex()
            .w_full()
            .gap_1()
            .children(WEEKDAY_LABELS.map(|day| {
                div()
                    .flex_1()
                    .text_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(day)
            }));

        let cells = Self::calendar_cells(month);
        let rows = cells.chunks(7).map(|week| {
            h_flex().w_full().gap_1().children(week.iter().map(|cell| {
                let Some(date) = *cell else {
                    return div().flex_1().h(px(30.)).into_any_element();
                };
                let highlight = self.day_highlight(date, active_range);
                let is_today = date == today;
                let day_view = view.clone();
                let day_id = SharedString::from(format!("calendar-day:{date}"));
                let button = div()
                    .id(day_id)
                    .role(Role::Button)
                    .aria_label(date.to_string())
                    .flex_1()
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(theme.radius)
                    .border_1()
                    .text_xs()
                    .cursor_pointer()
                    .child(date.day().to_string())
                    .on_click(move |_, _, cx| {
                        let _ = day_view.update(cx, |view, cx| view.choose_calendar_date(date, cx));
                    });
                let button = match highlight {
                    DayHighlight::Endpoint => button
                        .bg(theme.primary)
                        .border_color(theme.primary)
                        .text_color(theme.primary_foreground)
                        .font_weight(FontWeight::SEMIBOLD),
                    DayHighlight::InRange | DayHighlight::None => button
                        .when(highlight == DayHighlight::InRange, |day| {
                            day.bg(theme.list_active)
                        })
                        .border_color(if is_today {
                            theme.primary.opacity(0.6)
                        } else {
                            theme.transparent
                        })
                        .text_color(theme.foreground)
                        .when(is_today, |day| day.font_weight(FontWeight::SEMIBOLD))
                        .hover(|style| style.bg(theme.list_hover)),
                };
                button.into_any_element()
            }))
        });

        v_flex()
            .w_full()
            .gap_2()
            .child(header)
            .child(weekdays)
            .child(v_flex().w_full().gap(px(2.)).children(rows))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(self.range_hint(active_range)),
            )
            .into_any_element()
    }
}

fn render_month_list(
    selected_month: Option<Month>,
    months: &[Month],
    view: WeakEntity<WorkspaceView>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let options = std::iter::once((None, "All months".to_owned()))
        .chain(months.iter().map(|month| (Some(*month), month.to_string())));

    v_flex()
        .w_full()
        .max_h(px(240.))
        .overflow_y_scrollbar()
        .id("date-filter-months")
        .gap(px(2.))
        .children(options.map(|(month, label)| {
            let active = selected_month == month;
            let option_view = view.clone();
            let id = SharedString::from(format!(
                "month-option:{}",
                month.map_or_else(|| "all".to_owned(), |value| value.to_string())
            ));
            h_flex()
                .id(id)
                .role(Role::Button)
                .aria_label(label.clone())
                .w_full()
                .items_center()
                .justify_between()
                .px_2()
                .py_1p5()
                .rounded(theme.radius)
                .cursor_pointer()
                .text_sm()
                .when(active, |row| {
                    row.bg(theme.list_active).font_weight(FontWeight::MEDIUM)
                })
                .when(!active, |row| row.hover(|style| style.bg(theme.list_hover)))
                .child(label)
                .when(active, |row| {
                    row.child(Icon::new(IconName::Check).small().text_color(theme.primary))
                })
                .on_click(move |_, _, cx| {
                    let _ = option_view.update(cx, |view, cx| view.apply_month(month, cx));
                })
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use awm_core::{ScanResult, TaskSource, TaskStatus, TaskSummary};

    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    fn task(id: &str, task_date: &str, tmp_bytes: u64) -> TaskSummary {
        TaskSummary {
            id: id.into(),
            title: format!("Task {id}"),
            date: task_date.into(),
            created_at: None,
            updated_at: None,
            status: TaskStatus::Completed,
            source: TaskSource::Trace,
            workflow_type: None,
            workflow_record_id: None,
            workflow_reference: None,
            summary: None,
            trace_dir: None,
            workflow_dir: None,
            final_count: 0,
            raw_bytes: 0,
            tmp_bytes,
            final_bytes: 0,
            warnings: Vec::new(),
        }
    }

    fn populated_shell() -> Shell {
        let current_month: Month = "2026-11".parse().unwrap();
        let mut shell = Shell::new(current_month);
        let tasks = vec![
            task("dec", "2026-12-02", 40),
            task("nov-20", "2026-11-20", 30),
            task("nov-02", "2026-11-02", 20),
            task("oct-28", "2026-10-28", 10),
            task("oct-15", "2026-10-15", 5),
        ];
        let reclaimable = tasks
            .iter()
            .map(|item| (item.id.clone(), item.tmp_bytes))
            .collect();
        shell.replace_scan(
            ScanResult {
                tasks,
                warnings: Vec::new(),
            },
            reclaimable,
        );
        shell
    }

    #[test]
    fn startup_defaults_to_month_mode_with_current_month_label() {
        let current_month: Month = "2026-11".parse().unwrap();
        let shell = populated_shell();
        let menu = DateFilterMenu::new(current_month);

        assert!(!menu.is_open());
        assert_eq!(menu.mode(), DateMenuMode::Month);
        assert_eq!(menu.calendar_month(), current_month);
        assert_eq!(DateFilterMenu::trigger_label(shell.filter()), "2026-11");
        assert_eq!(shell.task_count(), 2);
        assert_eq!(shell.reclaimable_bytes(), 50);
    }

    #[test]
    fn choosing_all_months_and_specific_month_updates_shell_and_closes_menu() {
        let oct: Month = "2026-10".parse().unwrap();
        let mut shell = populated_shell();
        let mut menu = DateFilterMenu::new("2026-11".parse().unwrap());

        menu.set_open(true, &shell);
        menu.choose_month(None, &mut shell);
        assert!(!menu.is_open());
        assert_eq!(DateFilterMenu::trigger_label(shell.filter()), "All months");
        assert_eq!(shell.task_count(), 5);
        assert_eq!(shell.reclaimable_bytes(), 105);

        menu.set_open(true, &shell);
        menu.choose_month(Some(oct), &mut shell);
        assert!(!menu.is_open());
        assert_eq!(DateFilterMenu::trigger_label(shell.filter()), "2026-10");
        assert_eq!(shell.task_count(), 2);
        assert_eq!(shell.reclaimable_bytes(), 15);
    }

    #[test]
    fn mode_switch_and_first_click_preserve_results_until_second_click_across_months() {
        let mut shell = populated_shell();
        let mut menu = DateFilterMenu::new("2026-11".parse().unwrap());

        menu.set_open(true, &shell);
        assert!(!menu.select_mode(DateMenuMode::Range, &mut shell));
        assert!(menu.is_open());
        assert_eq!(shell.task_count(), 2);
        assert_eq!(shell.reclaimable_bytes(), 50);

        menu.prev_calendar_month();
        assert_eq!(menu.calendar_month(), "2026-10".parse().unwrap());
        assert!(!menu.choose_date(date(2026, 10, 28), &mut shell));
        assert!(menu.is_open());
        assert_eq!(menu.draft_start, Some(date(2026, 10, 28)));
        assert_eq!(shell.task_count(), 2);
        assert_eq!(shell.reclaimable_bytes(), 50);

        menu.next_calendar_month();
        assert_eq!(menu.calendar_month(), "2026-11".parse().unwrap());
        assert_eq!(menu.draft_start, Some(date(2026, 10, 28)));

        assert!(menu.choose_date(date(2026, 11, 2), &mut shell));
        assert!(!menu.is_open());
        assert_eq!(menu.draft_start, None);
        assert_eq!(
            DateFilterMenu::trigger_label(shell.filter()),
            "2026-10-28 \u{2013} 2026-11-02"
        );
        assert_eq!(
            shell
                .visible_tasks()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["nov-02", "oct-28"]
        );
        assert_eq!(shell.task_count(), 2);
        assert_eq!(shell.reclaimable_bytes(), 30);
    }

    #[test]
    fn reverse_order_and_same_day_double_click_normalize_inclusive_range() {
        let mut shell = populated_shell();
        let mut menu = DateFilterMenu::new("2026-11".parse().unwrap());

        menu.set_open(true, &shell);
        menu.select_mode(DateMenuMode::Range, &mut shell);
        assert!(!menu.choose_date(date(2026, 11, 20), &mut shell));
        menu.prev_calendar_month();
        assert!(menu.choose_date(date(2026, 10, 28), &mut shell));
        assert_eq!(
            shell.filter().date_range,
            Some(DateRange::inclusive(date(2026, 10, 28), date(2026, 11, 20)))
        );
        assert_eq!(
            DateFilterMenu::trigger_label(shell.filter()),
            "2026-10-28 \u{2013} 2026-11-20"
        );
        assert_eq!(shell.task_count(), 3);

        menu.set_open(true, &shell);
        assert!(!menu.choose_date(date(2026, 11, 2), &mut shell));
        assert!(menu.choose_date(date(2026, 11, 2), &mut shell));
        assert_eq!(
            DateFilterMenu::trigger_label(shell.filter()),
            "2026-11-02 \u{2013} 2026-11-02"
        );
        assert_eq!(
            shell
                .visible_tasks()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["nov-02"]
        );
    }

    #[test]
    fn closing_before_second_click_preserves_prior_month_or_prior_range() {
        let nov: Month = "2026-11".parse().unwrap();
        let mut shell = populated_shell();
        let mut menu = DateFilterMenu::new(nov);

        // Prior month filter stays active if closed after 1st click.
        menu.set_open(true, &shell);
        menu.select_mode(DateMenuMode::Range, &mut shell);
        assert!(!menu.choose_date(date(2026, 11, 2), &mut shell));
        menu.set_open(false, &shell);
        assert!(!menu.is_open());
        assert_eq!(menu.draft_start, None);
        assert_eq!(menu.mode(), DateMenuMode::Month);
        assert_eq!(shell.filter().month, Some(nov));
        assert_eq!(shell.filter().date_range, None);

        // Complete a range, then start a second draft and close before 2nd click.
        let active_range = DateRange::inclusive(date(2026, 10, 28), date(2026, 11, 2));
        menu.set_open(true, &shell);
        menu.select_mode(DateMenuMode::Range, &mut shell);
        menu.prev_calendar_month();
        menu.choose_date(date(2026, 10, 28), &mut shell);
        menu.next_calendar_month();
        menu.choose_date(date(2026, 11, 2), &mut shell);
        assert_eq!(shell.filter().date_range, Some(active_range));

        menu.set_open(true, &shell);
        assert_eq!(menu.mode(), DateMenuMode::Range);
        assert!(!menu.choose_date(date(2026, 12, 2), &mut shell));
        menu.set_open(false, &shell);
        assert_eq!(menu.draft_start, None);
        assert_eq!(shell.filter().date_range, Some(active_range));
        assert_eq!(menu.calendar_month(), "2026-10".parse().unwrap());
    }

    #[test]
    fn switching_back_to_month_mode_restores_specific_month_or_all_months() {
        let oct: Month = "2026-10".parse().unwrap();
        let mut shell = populated_shell();
        let mut menu = DateFilterMenu::new("2026-11".parse().unwrap());

        // Last month = Some(2026-10)
        menu.set_open(true, &shell);
        menu.choose_month(Some(oct), &mut shell);
        menu.set_open(true, &shell);
        menu.select_mode(DateMenuMode::Range, &mut shell);
        assert_eq!(menu.calendar_month(), oct);
        menu.choose_date(date(2026, 11, 2), &mut shell);
        menu.choose_date(date(2026, 11, 20), &mut shell);
        assert_eq!(shell.task_count(), 2);

        menu.set_open(true, &shell);
        assert!(menu.select_mode(DateMenuMode::Month, &mut shell));
        assert!(menu.is_open());
        assert_eq!(shell.filter().month, Some(oct));
        assert_eq!(shell.filter().date_range, None);
        assert_eq!(DateFilterMenu::trigger_label(shell.filter()), "2026-10");

        // Last month = None (All months)
        menu.choose_month(None, &mut shell);
        assert_eq!(shell.task_count(), 5);
        menu.set_open(true, &shell);
        assert!(!menu.select_mode(DateMenuMode::Range, &mut shell));
        assert_eq!(menu.calendar_month(), shell.current_month());
        menu.choose_date(date(2026, 11, 2), &mut shell);
        menu.choose_date(date(2026, 11, 2), &mut shell);
        assert_eq!(shell.task_count(), 1);

        menu.set_open(true, &shell);
        assert!(menu.select_mode(DateMenuMode::Month, &mut shell));
        assert_eq!(shell.filter().month, None);
        assert_eq!(shell.filter().date_range, None);
        assert_eq!(DateFilterMenu::trigger_label(shell.filter()), "All months");
        assert_eq!(shell.task_count(), 5);
    }

    #[test]
    fn calendar_cells_builds_monday_first_seven_column_grid() {
        // 2026-11-01 is Sunday -> 6 leading blanks + 30 days + 6 trailing blanks = 42 cells.
        let nov_cells = DateFilterMenu::calendar_cells("2026-11".parse().unwrap());
        assert_eq!(nov_cells.len(), 42);
        assert_eq!(nov_cells[..6], [None; 6]);
        assert_eq!(nov_cells[6], Some(date(2026, 11, 1)));
        assert_eq!(nov_cells[35], Some(date(2026, 11, 30)));
        assert_eq!(nov_cells[36..], [None; 6]);

        // 2021-02-01 is Monday and non-leap -> exact 28 cells.
        let feb_cells = DateFilterMenu::calendar_cells("2021-02".parse().unwrap());
        assert_eq!(feb_cells.len(), 28);
        assert_eq!(feb_cells[0], Some(date(2021, 2, 1)));
        assert_eq!(feb_cells[27], Some(date(2021, 2, 28)));
    }

    #[test]
    fn day_highlight_and_range_hint_reflect_draft_and_active_range() {
        let mut shell = Shell::new("2026-11".parse().unwrap());
        shell.replace_scan(ScanResult::default(), HashMap::new());
        let mut menu = DateFilterMenu::new("2026-11".parse().unwrap());
        let range = DateRange::inclusive(date(2026, 11, 10), date(2026, 11, 14));

        assert_eq!(menu.range_hint(None), "Pick a start and end date.");
        assert_eq!(
            menu.range_hint(Some(range)),
            "Click any date to start a new range."
        );
        assert_eq!(
            menu.day_highlight(date(2026, 11, 9), Some(range)),
            DayHighlight::None
        );
        assert_eq!(
            menu.day_highlight(date(2026, 11, 10), Some(range)),
            DayHighlight::Endpoint
        );
        assert_eq!(
            menu.day_highlight(date(2026, 11, 12), Some(range)),
            DayHighlight::InRange
        );
        assert_eq!(
            menu.day_highlight(date(2026, 11, 14), Some(range)),
            DayHighlight::Endpoint
        );

        menu.choose_date(date(2026, 11, 3), &mut shell);
        assert_eq!(
            menu.range_hint(Some(range)),
            "Selected 2026-11-03; pick an end date."
        );
        assert_eq!(
            menu.day_highlight(date(2026, 11, 3), Some(range)),
            DayHighlight::Endpoint
        );
        assert_eq!(
            menu.day_highlight(date(2026, 11, 10), Some(range)),
            DayHighlight::None
        );
    }
}

//! Workspace-level Cleanup Plan overview with selection and recoverable execution.
//!
//! Groups global Workspace root (`cache/`, `tmp/`) Cleanup Candidates separately
//! from visible Trace (`tmp/`, `runs/*/scratch/`) candidates, showing both
//! `Safe` and `Review Required` items with sizes and reasons.
//!
//! Selected items are confirmed in a modal dialog and moved to the system
//! recycle bin via `awm_core::execute_cleanup` (never permanently deleted).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Component, Path, PathBuf},
};

use awm_core::{
    execute_cleanup, workspace_cleanup_plan, CleanupCandidate, CleanupExecutionResult,
    CleanupItemStatus, CleanupOptions, CleanupPlan, CleanupSafety, TaskStatus, TaskSummary,
    Workspace,
};
use gpui::{
    div, prelude::FluentBuilder as _, px, AnyElement, App, Context, FontWeight,
    InteractiveElement as _, IntoElement as _, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};

use crate::workspace_view::{chip, format_bytes, status_color, status_label, WorkspaceView};

const MAX_CONFIRMATION_PREVIEW: usize = 20;

/// High-level grouping for Cleanup Candidates in the overview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CleanupGroupKind {
    /// Workspace root `cache/` or `tmp/` artifacts.
    Global,
    /// Task-level `tmp/` or `runs/*/scratch/` artifacts grouped by Trace.
    Task,
}

/// Count and byte totals split by safety level.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CleanupSummary {
    pub(crate) total_count: usize,
    pub(crate) total_bytes: u64,
    pub(crate) safe_count: usize,
    pub(crate) safe_bytes: u64,
    pub(crate) review_required_count: usize,
    pub(crate) review_required_bytes: u64,
}

impl CleanupSummary {
    fn add_item(&mut self, bytes: u64, safety_level: CleanupSafety) {
        self.total_count = self.total_count.saturating_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        match safety_level {
            CleanupSafety::Safe => {
                self.safe_count = self.safe_count.saturating_add(1);
                self.safe_bytes = self.safe_bytes.saturating_add(bytes);
            }
            CleanupSafety::ReviewRequired => {
                self.review_required_count = self.review_required_count.saturating_add(1);
                self.review_required_bytes = self.review_required_bytes.saturating_add(bytes);
            }
        }
    }

    fn merge(&mut self, other: Self) {
        self.total_count = self.total_count.saturating_add(other.total_count);
        self.total_bytes = self.total_bytes.saturating_add(other.total_bytes);
        self.safe_count = self.safe_count.saturating_add(other.safe_count);
        self.safe_bytes = self.safe_bytes.saturating_add(other.safe_bytes);
        self.review_required_count = self
            .review_required_count
            .saturating_add(other.review_required_count);
        self.review_required_bytes = self
            .review_required_bytes
            .saturating_add(other.review_required_bytes);
    }
}

/// Tri-state check status for a group header checkbox.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GroupCheckState {
    None,
    Partial,
    All,
}

/// Preview entry shown in the cleanup confirmation dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ConfirmationItemPreview {
    pub(crate) display_path: String,
    pub(crate) owner_label: String,
    pub(crate) bytes: u64,
    pub(crate) safety_level: CleanupSafety,
}

/// Summary and validated candidate payload for the cleanup confirmation dialog.
#[derive(Debug, Default)]
pub(crate) struct CleanupConfirmationSummary {
    pub(crate) total_count: usize,
    pub(crate) total_bytes: u64,
    pub(crate) safe_count: usize,
    pub(crate) safe_bytes: u64,
    pub(crate) review_required_count: usize,
    pub(crate) review_required_bytes: u64,
    pub(crate) global_count: usize,
    pub(crate) task_count: usize,
    pub(crate) preview_items: Vec<ConfirmationItemPreview>,
    pub(crate) candidates: Vec<CleanupCandidate>,
}

impl CleanupConfirmationSummary {
    pub(crate) fn is_empty(&self) -> bool {
        self.total_count == 0
    }

    pub(crate) fn has_review_required(&self) -> bool {
        self.review_required_count > 0
    }
}

/// Display-ready representation of a single `awm_core::CleanupCandidate`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CleanupItem {
    /// Original filesystem path from `awm-core`.
    pub(crate) path: PathBuf,
    /// Relative path inside the Workspace root (global) or Trace directory (task).
    pub(crate) display_path: String,
    pub(crate) bytes: u64,
    pub(crate) safety_level: CleanupSafety,
    /// Owning Trace ID, or `None` for Workspace root global candidates.
    pub(crate) task_id: Option<String>,
    /// Original reason reported by `awm-core`, preserved when rebuilding `CleanupCandidate`.
    core_reason: Option<String>,
    /// Human-readable explanation of the safety classification.
    pub(crate) reason: String,
}

impl CleanupItem {
    pub(crate) fn to_candidate(&self) -> CleanupCandidate {
        CleanupCandidate {
            path: self.path.clone(),
            bytes: self.bytes,
            safety_level: self.safety_level,
            task_id: self.task_id.clone(),
            reason: self.core_reason.clone(),
        }
    }
}

/// Group of related Cleanup Candidates rendered as one section card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CleanupGroup {
    pub(crate) kind: CleanupGroupKind,
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) task_status: Option<TaskStatus>,
    pub(crate) summary: CleanupSummary,
    pub(crate) items: Vec<CleanupItem>,
}

/// Assembled, read-only Cleanup Plan overview across global roots and visible Tasks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct CleanupOverview {
    pub(crate) global_groups: Vec<CleanupGroup>,
    pub(crate) task_groups: Vec<CleanupGroup>,
    pub(crate) total_summary: CleanupSummary,
    pub(crate) global_summary: CleanupSummary,
    pub(crate) task_summary: CleanupSummary,
    pub(crate) warnings: Vec<String>,
    pub(crate) filtered_task_count: usize,
    pub(crate) total_task_count: usize,
}

impl CleanupOverview {
    pub(crate) fn from_plan(
        workspace: &Workspace,
        visible_tasks: &[TaskSummary],
        total_task_count: usize,
        plan: CleanupPlan,
    ) -> Self {
        let repo_root = workspace.repo_root();
        let tasks_by_id: HashMap<&str, &TaskSummary> = visible_tasks
            .iter()
            .map(|task| (task.id.as_str(), task))
            .collect();

        let mut global_buckets: BTreeMap<(&'static str, &'static str), CleanupGroup> =
            BTreeMap::new();
        let mut task_buckets: HashMap<String, (String, CleanupGroup)> = HashMap::new();

        for candidate in plan.candidates {
            match candidate.task_id {
                None => {
                    let (bucket_key, title, subtitle, display_path, default_reason) =
                        classify_global_candidate(repo_root, &candidate.path);
                    let group = global_buckets
                        .entry(bucket_key)
                        .or_insert_with(|| CleanupGroup {
                            kind: CleanupGroupKind::Global,
                            id: format!("global:{}", bucket_key.1),
                            title: title.into(),
                            subtitle: subtitle.into(),
                            task_status: None,
                            summary: CleanupSummary::default(),
                            items: Vec::new(),
                        });
                    let core_reason = candidate.reason;
                    let item = CleanupItem {
                        path: candidate.path,
                        display_path,
                        bytes: candidate.bytes,
                        safety_level: candidate.safety_level,
                        task_id: None,
                        reason: core_reason
                            .clone()
                            .unwrap_or_else(|| default_reason.to_string()),
                        core_reason,
                    };
                    group.summary.add_item(item.bytes, item.safety_level);
                    group.items.push(item);
                }
                Some(task_id) => {
                    let task = tasks_by_id.get(task_id.as_str()).copied();
                    let display_path = task
                        .and_then(|task| relative_display_path(&task.trace_dir, &candidate.path))
                        .or_else(|| {
                            repo_root.and_then(|root| relative_display_path(root, &candidate.path))
                        })
                        .unwrap_or_else(|| candidate.path.display().to_string());
                    let default_reason = match (candidate.safety_level, task) {
                        (CleanupSafety::Safe, Some(task)) => {
                            format!(
                                "Task status is {}; eligible for cleanup review",
                                status_label(&task.status)
                            )
                        }
                        (CleanupSafety::Safe, None) => {
                            "Task is completed or archived; eligible for cleanup review".into()
                        }
                        (CleanupSafety::ReviewRequired, _) => {
                            "Task is still active or unfinished; review before cleanup".into()
                        }
                    };
                    let sort_date = task.map_or("", |task| task.date.as_str()).to_owned();
                    let (_, group) =
                        task_buckets
                            .entry(task_id.clone())
                            .or_insert_with(|| match task {
                                Some(task) => (
                                    sort_date,
                                    CleanupGroup {
                                        kind: CleanupGroupKind::Task,
                                        id: task.id.clone(),
                                        title: task.title.clone(),
                                        subtitle: format!(
                                            "{} · {} · {}",
                                            task.date,
                                            task.id,
                                            status_label(&task.status)
                                        ),
                                        task_status: Some(task.status.clone()),
                                        summary: CleanupSummary::default(),
                                        items: Vec::new(),
                                    },
                                ),
                                None => (
                                    sort_date,
                                    CleanupGroup {
                                        kind: CleanupGroupKind::Task,
                                        id: task_id.clone(),
                                        title: task_id.clone(),
                                        subtitle: task_id.clone(),
                                        task_status: None,
                                        summary: CleanupSummary::default(),
                                        items: Vec::new(),
                                    },
                                ),
                            });
                    let core_reason = candidate.reason;
                    let item = CleanupItem {
                        path: candidate.path,
                        display_path,
                        bytes: candidate.bytes,
                        safety_level: candidate.safety_level,
                        task_id: Some(task_id),
                        reason: core_reason.clone().unwrap_or(default_reason),
                        core_reason,
                    };
                    group.summary.add_item(item.bytes, item.safety_level);
                    group.items.push(item);
                }
            }
        }

        let global_groups: Vec<CleanupGroup> = global_buckets.into_values().collect();
        let mut task_entries: Vec<(String, CleanupGroup)> = task_buckets.into_values().collect();
        task_entries.sort_by(|(date_a, group_a), (date_b, group_b)| {
            date_b.cmp(date_a).then_with(|| group_a.id.cmp(&group_b.id))
        });
        let task_groups: Vec<CleanupGroup> =
            task_entries.into_iter().map(|(_, group)| group).collect();

        let mut global_summary = CleanupSummary::default();
        for group in &global_groups {
            global_summary.merge(group.summary);
        }
        let mut task_summary = CleanupSummary::default();
        for group in &task_groups {
            task_summary.merge(group.summary);
        }
        let mut total_summary = global_summary;
        total_summary.merge(task_summary);

        let mut warnings = workspace.warnings.clone();
        warnings.extend(plan.warnings);
        warnings.sort();
        warnings.dedup();

        Self {
            global_groups,
            task_groups,
            total_summary,
            global_summary,
            task_summary,
            warnings,
            filtered_task_count: visible_tasks.len(),
            total_task_count,
        }
    }

    pub(crate) fn all_items(&self) -> impl Iterator<Item = (&CleanupGroup, &CleanupItem)> {
        self.global_groups
            .iter()
            .chain(self.task_groups.iter())
            .flat_map(|group| group.items.iter().map(move |item| (group, item)))
    }

    pub(crate) fn find_group(&self, group_id: &str) -> Option<&CleanupGroup> {
        self.global_groups
            .iter()
            .chain(self.task_groups.iter())
            .find(|group| group.id == group_id)
    }

    pub(crate) fn contains_path(&self, path: &Path) -> bool {
        self.all_items().any(|(_, item)| item.path == path)
    }

    pub(crate) fn confirmation_summary(
        &self,
        selected: &BTreeSet<PathBuf>,
    ) -> CleanupConfirmationSummary {
        let mut summary = CleanupConfirmationSummary::default();
        for (group, item) in self.all_items() {
            if !selected.contains(&item.path) {
                continue;
            }
            summary.total_count = summary.total_count.saturating_add(1);
            summary.total_bytes = summary.total_bytes.saturating_add(item.bytes);
            match item.safety_level {
                CleanupSafety::Safe => {
                    summary.safe_count = summary.safe_count.saturating_add(1);
                    summary.safe_bytes = summary.safe_bytes.saturating_add(item.bytes);
                }
                CleanupSafety::ReviewRequired => {
                    summary.review_required_count = summary.review_required_count.saturating_add(1);
                    summary.review_required_bytes =
                        summary.review_required_bytes.saturating_add(item.bytes);
                }
            }
            match group.kind {
                CleanupGroupKind::Global => {
                    summary.global_count = summary.global_count.saturating_add(1);
                }
                CleanupGroupKind::Task => {
                    summary.task_count = summary.task_count.saturating_add(1);
                }
            }
            summary.preview_items.push(ConfirmationItemPreview {
                display_path: item.display_path.clone(),
                owner_label: match group.kind {
                    CleanupGroupKind::Global => group.title.clone(),
                    CleanupGroupKind::Task => group.id.clone(),
                },
                bytes: item.bytes,
                safety_level: item.safety_level,
            });
            summary.candidates.push(item.to_candidate());
        }
        summary
    }
}

/// Move validated Cleanup Candidates to the system recycle bin.
pub(crate) fn execute_cleanup_candidates(
    workspace: &Workspace,
    candidates: &[CleanupCandidate],
) -> CleanupExecutionResult {
    execute_cleanup(workspace, candidates)
}

/// Move validated Cleanup Candidates using a caller-supplied trash handler (for tests).
#[cfg(test)]
pub(crate) fn execute_cleanup_candidates_with<F>(
    workspace: &Workspace,
    candidates: &[CleanupCandidate],
    move_to_trash: F,
) -> CleanupExecutionResult
where
    F: FnMut(&Path) -> Result<(), String>,
{
    awm_core::execute_cleanup_with(workspace, candidates, move_to_trash)
}

/// Compute a read-only Cleanup Plan overview including both `Safe` and
/// `Review Required` candidates for the Workspace global roots and visible Tasks.
pub(crate) fn build_cleanup_overview(
    workspace: &Workspace,
    visible_tasks: &[TaskSummary],
    total_task_count: usize,
) -> CleanupOverview {
    let plan = workspace_cleanup_plan(
        workspace,
        visible_tasks,
        &CleanupOptions {
            month: None,
            min_bytes: 0,
            include_risky: true,
        },
    );
    CleanupOverview::from_plan(workspace, visible_tasks, total_task_count, plan)
}

pub(crate) fn safety_label(level: CleanupSafety) -> &'static str {
    match level {
        CleanupSafety::Safe => "Safe",
        CleanupSafety::ReviewRequired => "Review Required",
    }
}

fn classify_global_candidate(
    repo_root: Option<&Path>,
    path: &Path,
) -> (
    (&'static str, &'static str),
    &'static str,
    &'static str,
    String,
    &'static str,
) {
    if let Some(root) = repo_root {
        if let Some(relative) = relative_display_path(root, path) {
            if relative.starts_with("cache/") {
                return (
                    ("0", "cache"),
                    "Workspace / cache",
                    "Global scratch directory (cache/)",
                    relative,
                    "Workspace root cache/ scratch file",
                );
            }
            if relative.starts_with("tmp/") {
                return (
                    ("1", "tmp"),
                    "Workspace / tmp",
                    "Global scratch directory (tmp/)",
                    relative,
                    "Workspace root tmp/ scratch file",
                );
            }
            return (
                ("2", "other"),
                "Workspace / global",
                "Global scratch directory",
                relative,
                "Workspace root scratch file",
            );
        }
    }
    (
        ("2", "other"),
        "Workspace / global",
        "Global scratch directory",
        path.display().to_string(),
        "Workspace root scratch file",
    )
}

fn relative_display_path(base: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(base).ok()?;
    let parts: Vec<String> = relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// UI state for the Cleanup Plan overview owned by `WorkspaceView`.
pub(crate) struct CleanupViewState {
    open: bool,
    loading: bool,
    executing: bool,
    overview: Option<CleanupOverview>,
    selected: BTreeSet<PathBuf>,
    last_result: Option<CleanupExecutionResult>,
    load_task: Option<Task<()>>,
}

impl CleanupViewState {
    pub(crate) fn new() -> Self {
        Self {
            open: false,
            loading: false,
            executing: false,
            overview: None,
            selected: BTreeSet::new(),
            last_result: None,
            load_task: None,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn is_executing(&self) -> bool {
        self.executing
    }

    pub(crate) fn open(&mut self) {
        self.open = true;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.loading = false;
        self.load_task = None;
    }

    pub(crate) fn clear_data(&mut self) {
        self.loading = false;
        self.overview = None;
        self.selected.clear();
        self.load_task = None;
    }

    pub(crate) fn set_loading(&mut self, task: Task<()>) {
        self.loading = true;
        self.load_task = Some(task);
    }

    pub(crate) fn finish_loading(&mut self, overview: CleanupOverview) {
        if self.open {
            self.loading = false;
            self.overview = Some(overview);
            self.sync_selection();
        }
    }

    pub(crate) fn begin_execution(&mut self) {
        self.executing = true;
        self.last_result = None;
    }

    pub(crate) fn finish_execution(&mut self, result: CleanupExecutionResult) {
        self.executing = false;
        for item in &result.items {
            if matches!(
                item.status,
                CleanupItemStatus::Removed | CleanupItemStatus::Skipped
            ) {
                self.selected.remove(&item.path);
            }
        }
        self.last_result = Some(result);
    }

    pub(crate) fn dismiss_result(&mut self) {
        self.last_result = None;
    }

    pub(crate) fn set_item_selected(&mut self, path: PathBuf, selected: bool) {
        if selected {
            if self
                .overview
                .as_ref()
                .is_some_and(|overview| overview.contains_path(&path))
            {
                self.selected.insert(path);
            }
        } else {
            self.selected.remove(&path);
        }
    }

    pub(crate) fn toggle_group(&mut self, group_id: &str) {
        let Some(overview) = self.overview.as_ref() else {
            return;
        };
        let Some(group) = overview.find_group(group_id) else {
            return;
        };
        if self.group_check_state(group) == GroupCheckState::All {
            for item in &group.items {
                self.selected.remove(&item.path);
            }
        } else {
            for item in &group.items {
                self.selected.insert(item.path.clone());
            }
        }
    }

    pub(crate) fn select_safe(&mut self) {
        self.selected.clear();
        if let Some(overview) = self.overview.as_ref() {
            for (_, item) in overview.all_items() {
                if item.safety_level == CleanupSafety::Safe {
                    self.selected.insert(item.path.clone());
                }
            }
        }
    }

    pub(crate) fn select_all(&mut self) {
        self.selected.clear();
        if let Some(overview) = self.overview.as_ref() {
            for (_, item) in overview.all_items() {
                self.selected.insert(item.path.clone());
            }
        }
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selected.clear();
    }

    pub(crate) fn sync_selection(&mut self) {
        if let Some(overview) = self.overview.as_ref() {
            self.selected.retain(|path| overview.contains_path(path));
        } else {
            self.selected.clear();
        }
    }

    pub(crate) fn group_check_state(&self, group: &CleanupGroup) -> GroupCheckState {
        if group.items.is_empty() {
            return GroupCheckState::None;
        }
        let selected_count = group
            .items
            .iter()
            .filter(|item| self.selected.contains(&item.path))
            .count();
        if selected_count == 0 {
            GroupCheckState::None
        } else if selected_count == group.items.len() {
            GroupCheckState::All
        } else {
            GroupCheckState::Partial
        }
    }

    pub(crate) fn confirmation_summary(&self) -> CleanupConfirmationSummary {
        self.overview
            .as_ref()
            .map_or_else(CleanupConfirmationSummary::default, |overview| {
                overview.confirmation_summary(&self.selected)
            })
    }

    pub(crate) fn render_button(&self, cx: &mut Context<WorkspaceView>) -> impl gpui::IntoElement {
        let open = self.open;
        Button::new("cleanup-plan-trigger")
            .small()
            .toggled(open)
            .when(open, |button| button.primary())
            .label("Cleanup Plan")
            .tooltip(if open {
                "Return to the Task list"
            } else {
                "Inspect and clean temporary artifacts across the Workspace"
            })
            .on_click(cx.listener(|view, _, _, cx| view.toggle_cleanup_plan(cx)))
    }

    pub(crate) fn render_pane(
        &self,
        workspace: Option<&Workspace>,
        can_execute: bool,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let has_workspace = workspace.is_some();
        let repo_root = workspace.and_then(Workspace::repo_root);
        let header = self.render_header(has_workspace, can_execute, cx);
        let body = if !has_workspace {
            centered_message(
                "Workspace unavailable",
                "Configure the agent-workspace repository to inspect its Cleanup Plan.",
                cx,
            )
        } else if self.loading && self.overview.is_none() {
            centered_message(
                "Scanning Cleanup Candidates…",
                "Checking Workspace root cache/ & tmp/ and visible Task scratch directories.",
                cx,
            )
        } else if let Some(overview) = self.overview.as_ref() {
            self.render_overview_body(overview, repo_root, cx)
        } else {
            centered_message(
                "No Cleanup Plan loaded",
                "Click Refresh to compute Cleanup Candidates.",
                cx,
            )
        };
        let background = cx.theme().background;

        v_flex()
            .id("cleanup-plan-view")
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(background)
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_header(
        &self,
        has_workspace: bool,
        can_execute: bool,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let overview = self.overview.as_ref();
        let selection = self.confirmation_summary();
        let scope_text = overview.map(|data| {
            if data.filtered_task_count == data.total_task_count {
                format!("All {} Tasks + Workspace root", data.total_task_count)
            } else {
                format!(
                    "{} of {} Tasks (filtered) + Workspace root",
                    data.filtered_task_count, data.total_task_count
                )
            }
        });
        let has_safe = overview.is_some_and(|data| data.total_summary.safe_count > 0);
        let has_any = overview.is_some_and(|data| data.total_summary.total_count > 0);
        let controls_disabled = !has_workspace || self.executing;
        let can_clean = has_workspace && can_execute && !self.executing && !selection.is_empty();
        let selection_label = if selection.is_empty() {
            "0 selected".to_string()
        } else if selection.has_review_required() {
            format!(
                "{} selected · {} ({} Review Required)",
                selection.total_count,
                format_bytes(selection.total_bytes),
                selection.review_required_count
            )
        } else {
            format!(
                "{} selected · {}",
                selection.total_count,
                format_bytes(selection.total_bytes)
            )
        };
        let execute_label = if self.executing {
            "Moving to Recycle Bin…"
        } else {
            "Move to Recycle Bin"
        };
        v_flex()
            .flex_none()
            .gap_3()
            .px_5()
            .py_4()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_start()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .id("cleanup-plan-heading")
                                            .role(Role::Heading)
                                            .aria_level(1)
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Cleanup Plan"),
                                    )
                                    .child(
                                        chip(
                                            "Recycle Bin",
                                            theme.secondary,
                                            theme.secondary_foreground,
                                        )
                                        .text_xs(),
                                    )
                                    .when(self.loading && overview.is_some(), |row| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Updating…"),
                                        )
                                    }),
                            )
                            .child(
                                div().text_xs().text_color(theme.muted_foreground).child(
                                    "Select candidate files across the Workspace root (cache/, tmp/) and visible Tasks (tmp/, runs/*/scratch/) to move them to the system recycle bin after confirmation.",
                                ),
                            )
                            .when_some(scope_text, |col, text| {
                                col.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(text),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .child(
                                Button::new("cleanup-plan-close")
                                    .small()
                                    .ghost()
                                    .icon(IconName::Close)
                                    .label("Close")
                                    .accessibility_label("Close Cleanup Plan")
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.close_cleanup_plan(cx)
                                    })),
                            ),
                    ),
            )
            .when_some(overview, |header, data| {
                header.child(render_summary_strip(data, cx))
            })
            .when(has_workspace && overview.is_some(), |header| {
                header.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_3()
                        .pt_1()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("cleanup-select-safe")
                                        .small()
                                        .outline()
                                        .disabled(controls_disabled || !has_safe)
                                        .label("Select Safe")
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.select_safe_cleanup(cx)
                                        })),
                                )
                                .child(
                                    Button::new("cleanup-select-all")
                                        .small()
                                        .outline()
                                        .disabled(controls_disabled || !has_any)
                                        .label("Select All")
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.select_all_cleanup(cx)
                                        })),
                                )
                                .child(
                                    Button::new("cleanup-clear-selection")
                                        .small()
                                        .ghost()
                                        .disabled(controls_disabled || selection.is_empty())
                                        .label("Clear")
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.clear_cleanup_selection(cx)
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_3()
                                .items_center()
                                .child(
                                    div()
                                        .id("cleanup-selection-summary")
                                        .role(Role::Status)
                                        .text_xs()
                                        .text_color(if selection.has_review_required() {
                                            theme.warning
                                        } else {
                                            theme.muted_foreground
                                        })
                                        .child(selection_label),
                                )
                                .child(
                                    Button::new("cleanup-execute-button")
                                        .small()
                                        .disabled(!can_clean)
                                        .when(selection.has_review_required(), |button| {
                                            button.danger()
                                        })
                                        .when(!selection.has_review_required(), |button| {
                                            button.primary()
                                        })
                                        .label(execute_label)
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.confirm_cleanup_execution(window, cx)
                                        })),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_overview_body(
        &self,
        overview: &CleanupOverview,
        repo_root: Option<&Path>,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let warning_color = cx.theme().warning;
        let muted_color = cx.theme().muted_foreground;
        let result_banner = self
            .last_result
            .as_ref()
            .map(|result| render_execution_result(result, repo_root, cx));
        let global_section = self.render_section(
            "cleanup-section-global",
            "Workspace Global Candidates",
            "Root cache/ and tmp/ directories",
            overview.global_summary,
            &overview.global_groups,
            "No global cache/ or tmp/ Cleanup Candidates found.",
            cx,
        );
        let task_section = self.render_section(
            "cleanup-section-tasks",
            "Task Candidates",
            "tmp/ and runs/*/scratch/ inside visible Tasks",
            overview.task_summary,
            &overview.task_groups,
            "No Task Cleanup Candidates found in the visible Tasks.",
            cx,
        );
        v_flex()
            .id("cleanup-plan-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .px_5()
            .py_4()
            .gap_5()
            .children(result_banner)
            .when(!overview.warnings.is_empty(), |content| {
                content.child(
                    v_flex()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(warning_color.opacity(0.15))
                        .text_xs()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .font_weight(FontWeight::MEDIUM)
                                .child(
                                    Icon::new(IconName::TriangleAlert)
                                        .small()
                                        .text_color(warning_color),
                                )
                                .child(format!(
                                    "{} warning{} while computing Cleanup Plan",
                                    overview.warnings.len(),
                                    if overview.warnings.len() == 1 {
                                        ""
                                    } else {
                                        "s"
                                    }
                                )),
                        )
                        .children(
                            overview.warnings.iter().map(|warning| {
                                div().text_color(muted_color).child(warning.clone())
                            }),
                        ),
                )
            })
            .child(global_section)
            .child(task_section)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_section(
        &self,
        id: &'static str,
        title: &'static str,
        subtitle: &'static str,
        summary: CleanupSummary,
        groups: &[CleanupGroup],
        empty_message: &'static str,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let muted = theme.muted_foreground;
        let cards: Vec<AnyElement> = groups
            .iter()
            .map(|group| self.render_group_card(group, cx))
            .collect();
        v_flex()
            .id(id)
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_baseline()
                    .gap_3()
                    .border_b_1()
                    .border_color(border)
                    .pb_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_baseline()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(div().text_xs().text_color(muted).child(subtitle)),
                    )
                    .child(div().text_xs().text_color(muted).child(format!(
                        "{} · {}",
                        count_label(summary.total_count),
                        format_bytes(summary.total_bytes)
                    ))),
            )
            .when(groups.is_empty(), |section| {
                section.child(
                    div()
                        .px_3()
                        .py_3()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .text_sm()
                        .text_color(muted)
                        .child(empty_message),
                )
            })
            .children(cards)
            .into_any_element()
    }

    fn render_group_card(
        &self,
        group: &CleanupGroup,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let check_state = self.group_check_state(group);
        let group_key = group.id.clone();
        let executing = self.executing;
        let rows: Vec<AnyElement> = group
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let checked = self.selected.contains(&item.path);
                self.render_item_row(
                    &group.id,
                    index,
                    item,
                    checked,
                    executing,
                    index + 1 < group.items.len(),
                    cx,
                )
            })
            .collect();
        let theme = cx.theme();
        let group_id = SharedString::from(format!("cleanup-group:{}", group.id));
        let group_checkbox_id = SharedString::from(format!("cleanup-group-check:{}", group.id));
        let group_a11y_label = SharedString::from(format!("Select all in {}", group.title));
        v_flex()
            .id(group_id)
            .w_full()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_hidden()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .bg(theme.sidebar)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                Checkbox::new(group_checkbox_id)
                                    .checked(check_state == GroupCheckState::All)
                                    .indeterminate(check_state == GroupCheckState::Partial)
                                    .disabled(executing)
                                    .accessibility_label(group_a11y_label)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.toggle_cleanup_group(&group_key, cx);
                                    })),
                            )
                            .when_some(group.task_status.as_ref(), |row, status| {
                                row.child(
                                    div()
                                        .size(px(8.))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(status_color(status, cx)),
                                )
                            })
                            .when(group.kind == CleanupGroupKind::Global, |row| {
                                row.child(
                                    Icon::new(IconName::FolderOpen)
                                        .small()
                                        .text_color(theme.muted_foreground),
                                )
                            })
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_ellipsis()
                                            .child(group.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .text_ellipsis()
                                            .child(group.subtitle.clone()),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .items_center()
                            .when(group.summary.safe_count > 0, |row| {
                                row.child(safety_chip(
                                    CleanupSafety::Safe,
                                    format!("{} Safe", group.summary.safe_count),
                                    cx,
                                ))
                            })
                            .when(group.summary.review_required_count > 0, |row| {
                                row.child(safety_chip(
                                    CleanupSafety::ReviewRequired,
                                    format!("{} Review", group.summary.review_required_count),
                                    cx,
                                ))
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground)
                                    .child(format_bytes(group.summary.total_bytes)),
                            ),
                    ),
            )
            .children(rows)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_item_row(
        &self,
        group_id: &str,
        index: usize,
        item: &CleanupItem,
        checked: bool,
        executing: bool,
        has_border_bottom: bool,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let row_id = SharedString::from(format!("cleanup-item:{group_id}:{index}"));
        let check_id = SharedString::from(format!("cleanup-item-check:{group_id}:{index}"));
        let a11y_label = SharedString::from(format!("Select {}", item.display_path));
        let path = item.path.clone();
        v_flex()
            .id(row_id)
            .w_full()
            .gap_1()
            .px_3()
            .py_2()
            .when(has_border_bottom, |row| {
                row.border_b_1().border_color(theme.border)
            })
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                Checkbox::new(check_id)
                                    .checked(checked)
                                    .disabled(executing)
                                    .accessibility_label(a11y_label)
                                    .on_click(cx.listener(
                                        move |view, next_checked: &bool, _, cx| {
                                            view.set_cleanup_item_selected(
                                                path.clone(),
                                                *next_checked,
                                                cx,
                                            );
                                        },
                                    )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .text_ellipsis()
                                    .child(item.display_path.clone()),
                            ),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_3()
                            .items_center()
                            .child(safety_chip(
                                item.safety_level,
                                safety_label(item.safety_level),
                                cx,
                            ))
                            .child(
                                div()
                                    .min_w(px(72.))
                                    .text_right()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format_bytes(item.bytes)),
                            ),
                    ),
            )
            .child(
                div()
                    .pl(px(24.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(item.reason.clone()),
            )
            .into_any_element()
    }
}

/// Render the body of the cleanup confirmation modal dialog.
pub(crate) fn render_confirmation_dialog(
    summary: &CleanupConfirmationSummary,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let overflow = summary
        .preview_items
        .len()
        .saturating_sub(MAX_CONFIRMATION_PREVIEW);
    v_flex()
        .w_full()
        .gap_3()
        .child(
            div().text_sm().child(format!(
                "Move {} ({}) to the system recycle bin?",
                count_label(summary.total_count),
                format_bytes(summary.total_bytes),
            )),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("Global: {}", summary.global_count))
                .child(format!("Task: {}", summary.task_count))
                .child(format!("Safe: {}", summary.safe_count))
                .child(format!("Review Required: {}", summary.review_required_count)),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Files are moved to the system recycle bin and are not permanently deleted."),
        )
        .when(summary.has_review_required(), |body| {
            body.child(
                h_flex()
                    .id("cleanup-confirm-risk-warning")
                    .gap_2()
                    .items_start()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme.warning.opacity(0.18))
                    .text_xs()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .text_color(theme.warning),
                    )
                    .child(div().flex_1().child(format!(
                        "Warning: selection includes {} Review Required item{} ({}) from active or unfinished Tasks. Their scratch files may still be needed.",
                        summary.review_required_count,
                        if summary.review_required_count == 1 {
                            ""
                        } else {
                            "s"
                        },
                        format_bytes(summary.review_required_bytes),
                    ))),
            )
        })
        .child(
            v_flex()
                .id("cleanup-confirm-preview-list")
                .max_h(px(240.))
                .overflow_y_scrollbar()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .children(
                    summary
                        .preview_items
                        .iter()
                        .take(MAX_CONFIRMATION_PREVIEW)
                        .enumerate()
                        .map(|(index, item)| {
                            h_flex()
                                .id(("cleanup-confirm-item", index))
                                .w_full()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_1()
                                .when(
                                    index + 1
                                        < summary.preview_items.len().min(MAX_CONFIRMATION_PREVIEW),
                                    |row| row.border_b_1().border_color(theme.border),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_ellipsis()
                                                .child(item.display_path.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .text_ellipsis()
                                                .child(item.owner_label.clone()),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .flex_none()
                                        .gap_2()
                                        .items_center()
                                        .child(safety_chip(
                                            item.safety_level,
                                            safety_label(item.safety_level),
                                            cx,
                                        ))
                                        .child(
                                            div()
                                                .min_w(px(64.))
                                                .text_right()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(format_bytes(item.bytes)),
                                        ),
                                )
                        }),
                )
                .when(overflow > 0, |list| {
                    list.child(
                        div()
                            .px_3()
                            .py_1()
                            .border_t_1()
                            .border_color(theme.border)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("…and {} more", count_label(overflow))),
                    )
                }),
        )
        .into_any_element()
}

fn render_execution_result(
    result: &CleanupExecutionResult,
    repo_root: Option<&Path>,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let theme = cx.theme();
    let has_failures = result.failed_count > 0;
    let accent = if has_failures {
        theme.danger
    } else {
        theme.success
    };
    let headline = if has_failures {
        format!(
            "Cleanup finished with errors: {} removed, {} skipped, {} failed · {} reclaimed",
            result.removed_count,
            result.skipped_count,
            result.failed_count,
            format_bytes(result.reclaimed_bytes)
        )
    } else {
        format!(
            "Cleanup complete: {} moved to Recycle Bin, {} skipped, 0 failed · {} reclaimed",
            result.removed_count,
            result.skipped_count,
            format_bytes(result.reclaimed_bytes)
        )
    };
    let notable_items: Vec<_> = result
        .items
        .iter()
        .filter(|item| item.status != CleanupItemStatus::Removed)
        .collect();
    v_flex()
        .id("cleanup-execution-result")
        .role(Role::Status)
        .aria_label(headline.clone())
        .w_full()
        .gap_2()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(accent.opacity(0.14))
        .border_1()
        .border_color(accent.opacity(0.4))
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(if has_failures {
                                IconName::TriangleAlert
                            } else {
                                IconName::CircleCheck
                            })
                            .small()
                            .text_color(accent),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(headline),
                        ),
                )
                .child(
                    Button::new("dismiss-cleanup-result")
                        .xsmall()
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label("Dismiss cleanup result")
                        .on_click(cx.listener(|view, _, _, cx| view.dismiss_cleanup_result(cx))),
                ),
        )
        .when(!result.warnings.is_empty(), |banner| {
            banner.child(
                v_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .children(
                        result
                            .warnings
                            .iter()
                            .map(|warning| div().child(warning.clone())),
                    ),
            )
        })
        .when(!notable_items.is_empty(), |banner| {
            banner.child(
                v_flex()
                    .gap_1()
                    .children(notable_items.into_iter().map(|item| {
                        let (status_text, status_color) = match item.status {
                            CleanupItemStatus::Failed => ("Failed", theme.danger),
                            CleanupItemStatus::Skipped => ("Skipped", theme.warning),
                            CleanupItemStatus::Removed => ("Removed", theme.success),
                        };
                        let display_path = repo_root
                            .and_then(|root| relative_display_path(root, &item.path))
                            .unwrap_or_else(|| item.path.display().to_string());
                        let detail = item.error.as_deref().unwrap_or("No additional details");
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .text_xs()
                            .child(chip(status_text, status_color.opacity(0.18), status_color))
                            .child(div().font_weight(FontWeight::MEDIUM).child(display_path))
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(detail.to_owned()),
                            )
                    })),
            )
        })
        .into_any_element()
}

fn render_summary_strip(overview: &CleanupOverview, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .w_full()
        .flex_wrap()
        .gap_3()
        .child(summary_card(
            "Total candidates",
            format_bytes(overview.total_summary.total_bytes),
            count_label(overview.total_summary.total_count),
            theme.foreground,
            cx,
        ))
        .child(summary_card(
            "Safe",
            format_bytes(overview.total_summary.safe_bytes),
            count_label(overview.total_summary.safe_count),
            theme.success,
            cx,
        ))
        .child(summary_card(
            "Review Required",
            format_bytes(overview.total_summary.review_required_bytes),
            count_label(overview.total_summary.review_required_count),
            theme.warning,
            cx,
        ))
        .child(summary_card(
            "Workspace global",
            format_bytes(overview.global_summary.total_bytes),
            count_label(overview.global_summary.total_count),
            theme.muted_foreground,
            cx,
        ))
        .child(summary_card(
            "Visible Tasks",
            format_bytes(overview.task_summary.total_bytes),
            count_label(overview.task_summary.total_count),
            theme.muted_foreground,
            cx,
        ))
        .into_any_element()
}

fn summary_card(
    label: &'static str,
    primary: String,
    secondary: String,
    accent: gpui::Hsla,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .min_w(px(140.))
        .gap_1()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(label),
        )
        .child(
            h_flex()
                .gap_2()
                .items_baseline()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent)
                        .child(primary),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(secondary),
                ),
        )
        .into_any_element()
}

fn safety_chip(level: CleanupSafety, label: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let color = match level {
        CleanupSafety::Safe => theme.success,
        CleanupSafety::ReviewRequired => theme.warning,
    };
    chip(label, color.opacity(0.18), color)
        .text_xs()
        .whitespace_nowrap()
        .into_any_element()
}

fn count_label(count: usize) -> String {
    if count == 1 {
        "1 item".into()
    } else {
        format!("{count} items")
    }
}

fn centered_message(title: &'static str, detail: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .w_full()
        .justify_center()
        .items_center()
        .gap_2()
        .px_6()
        .text_center()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                .child(title),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(detail),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use awm_core::scan_workspace;
    use std::fs;

    fn write_file(root: &Path, relative: &str, contents: &str) -> PathBuf {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    fn setup_workspace(root: &Path) -> Workspace {
        let repo = root.join("workspace");
        fs::create_dir_all(repo.join("tasks")).unwrap();
        Workspace {
            trace_root: Some(repo.join("tasks")),
            ..Workspace::default()
        }
    }

    #[test]
    fn groups_global_and_visible_task_candidates_with_sizes_and_safety_levels() {
        let fixture = tempfile::tempdir().unwrap();
        let workspace = setup_workspace(fixture.path());
        let repo = workspace.repo_root().unwrap();

        // Global candidates in cache/ and tmp/, plus a protected filename that must be ignored.
        let global_cache = write_file(repo, "cache/dl.bin", "123456");
        let global_tmp = write_file(repo, "tmp/scratch.log", "1234");
        write_file(repo, "cache/README.md", "must stay protected");

        // Completed task (Safe) with both tmp/ and runs/*/scratch/.
        let done = repo.join("tasks/2026-11-10/done-task");
        write_file(
            &done,
            "README.md",
            "# Finished Work\n- **Date**: 2026-11-10\n- **Status**: completed\n",
        );
        let done_tmp = write_file(&done, "tmp/draft.txt", "12345");
        let done_run = write_file(&done, "runs/run-01/scratch/step.tmp", "1234567");
        write_file(&done, "tmp/final/keep.md", "protected");

        // Active task (Review Required).
        let active = repo.join("tasks/2026-11-12/active-task");
        write_file(
            &active,
            "README.md",
            "# Ongoing Feature\n- **Date**: 2026-11-12\n- **Status**: in_progress\n",
        );
        let active_tmp = write_file(&active, "tmp/wip.txt", "123");

        // Archived task excluded from visible filter — must not appear in task groups.
        let hidden = repo.join("tasks/2026-10-01/hidden-task");
        write_file(
            &hidden,
            "README.md",
            "# Old Archive\n- **Date**: 2026-10-01\n- **Status**: archived\n",
        );
        let hidden_tmp = write_file(&hidden, "tmp/old.txt", "123456789");

        let scan = scan_workspace(&workspace);
        assert_eq!(scan.tasks.len(), 3);
        let visible: Vec<TaskSummary> = scan
            .tasks
            .iter()
            .filter(|task| task.date.starts_with("2026-11"))
            .cloned()
            .collect();
        assert_eq!(visible.len(), 2);

        let overview = build_cleanup_overview(&workspace, &visible, scan.tasks.len());

        assert_eq!(overview.filtered_task_count, 2);
        assert_eq!(overview.total_task_count, 3);

        // Global groups: cache/ first, tmp/ second, both Safe.
        assert_eq!(overview.global_groups.len(), 2);
        assert_eq!(overview.global_groups[0].kind, CleanupGroupKind::Global);
        assert_eq!(overview.global_groups[0].id, "global:cache");
        assert_eq!(overview.global_groups[0].title, "Workspace / cache");
        assert_eq!(overview.global_groups[0].items.len(), 1);
        assert_eq!(
            overview.global_groups[0].items[0].display_path,
            "cache/dl.bin"
        );
        assert_eq!(
            overview.global_groups[0].items[0].safety_level,
            CleanupSafety::Safe
        );
        assert_eq!(overview.global_groups[0].items[0].bytes, 6);
        assert_eq!(overview.global_groups[0].items[0].task_id, None);
        assert!(!overview.global_groups[0].items[0].reason.is_empty());

        assert_eq!(overview.global_groups[1].id, "global:tmp");
        assert_eq!(overview.global_groups[1].title, "Workspace / tmp");
        assert_eq!(overview.global_groups[1].items.len(), 1);
        assert_eq!(
            overview.global_groups[1].items[0].display_path,
            "tmp/scratch.log"
        );
        assert_eq!(overview.global_groups[1].items[0].bytes, 4);

        // Task groups ordered by date desc (2026-11-12 before 2026-11-10), hidden task excluded.
        assert_eq!(overview.task_groups.len(), 2);
        let active_group = &overview.task_groups[0];
        assert_eq!(active_group.kind, CleanupGroupKind::Task);
        assert_eq!(active_group.id, "trace:2026-11-12/active-task");
        assert_eq!(active_group.title, "Ongoing Feature");
        assert!(active_group.subtitle.contains("2026-11-12"));
        assert!(active_group
            .subtitle
            .contains("trace:2026-11-12/active-task"));
        assert!(active_group.subtitle.contains("In progress"));
        assert_eq!(active_group.summary.total_count, 1);
        assert_eq!(active_group.summary.review_required_count, 1);
        assert_eq!(active_group.summary.review_required_bytes, 3);
        assert_eq!(active_group.items[0].display_path, "tmp/wip.txt");
        assert_eq!(
            active_group.items[0].safety_level,
            CleanupSafety::ReviewRequired
        );
        assert!(active_group.items[0].reason.contains("in_progress"));

        let done_group = &overview.task_groups[1];
        assert_eq!(done_group.id, "trace:2026-11-10/done-task");
        assert_eq!(done_group.title, "Finished Work");
        assert_eq!(done_group.summary.total_count, 2);
        assert_eq!(done_group.summary.safe_count, 2);
        assert_eq!(done_group.summary.safe_bytes, 12);
        let done_paths: Vec<&str> = done_group
            .items
            .iter()
            .map(|item| item.display_path.as_str())
            .collect();
        assert_eq!(
            done_paths,
            ["runs/run-01/scratch/step.tmp", "tmp/draft.txt"]
        );

        // Roll-up summaries match exact byte and count sums.
        assert_eq!(
            overview.global_summary,
            CleanupSummary {
                total_count: 2,
                total_bytes: 10,
                safe_count: 2,
                safe_bytes: 10,
                review_required_count: 0,
                review_required_bytes: 0,
            }
        );
        assert_eq!(
            overview.task_summary,
            CleanupSummary {
                total_count: 3,
                total_bytes: 15,
                safe_count: 2,
                safe_bytes: 12,
                review_required_count: 1,
                review_required_bytes: 3,
            }
        );
        assert_eq!(
            overview.total_summary,
            CleanupSummary {
                total_count: 5,
                total_bytes: 25,
                safe_count: 4,
                safe_bytes: 22,
                review_required_count: 1,
                review_required_bytes: 3,
            }
        );

        // Read-only guarantee: every file remains on disk untouched.
        for file in [
            global_cache,
            global_tmp,
            done_tmp,
            done_run,
            active_tmp,
            hidden_tmp,
        ] {
            assert!(file.is_file(), "expected untouched file {}", file.display());
        }
    }

    #[test]
    fn empty_workspace_produces_empty_overview_and_labels_safety_levels() {
        let fixture = tempfile::tempdir().unwrap();
        let workspace = setup_workspace(fixture.path());
        let overview = build_cleanup_overview(&workspace, &[], 0);

        assert!(overview.global_groups.is_empty());
        assert!(overview.task_groups.is_empty());
        assert_eq!(overview.total_summary, CleanupSummary::default());
        assert_eq!(overview.global_summary, CleanupSummary::default());
        assert_eq!(overview.task_summary, CleanupSummary::default());
        assert_eq!(safety_label(CleanupSafety::Safe), "Safe");
        assert_eq!(
            safety_label(CleanupSafety::ReviewRequired),
            "Review Required"
        );
    }

    #[test]
    fn global_candidates_remain_visible_when_no_tasks_match_filter() {
        let fixture = tempfile::tempdir().unwrap();
        let workspace = setup_workspace(fixture.path());
        let repo = workspace.repo_root().unwrap();
        write_file(repo, "cache/asset.bin", "abcd");

        let task = repo.join("tasks/2026-10-05/old");
        write_file(
            &task,
            "README.md",
            "# Old\n- **Date**: 2026-10-05\n- **Status**: completed\n",
        );
        write_file(&task, "tmp/scratch.txt", "1234567890");

        let overview = build_cleanup_overview(&workspace, &[], 1);
        assert_eq!(overview.filtered_task_count, 0);
        assert_eq!(overview.total_task_count, 1);
        assert_eq!(overview.global_groups.len(), 1);
        assert!(overview.task_groups.is_empty());
        assert_eq!(overview.global_summary.total_bytes, 4);
        assert_eq!(overview.task_summary.total_bytes, 0);
        assert_eq!(overview.total_summary.total_bytes, 4);
    }

    #[test]
    fn task_groups_sort_by_date_descending_then_id_ascending() {
        let fixture = tempfile::tempdir().unwrap();
        let workspace = setup_workspace(fixture.path());
        let repo = workspace.repo_root().unwrap();

        for (date, name) in [
            ("2026-11-01", "zebra"),
            ("2026-11-01", "alpha"),
            ("2026-11-05", "middle"),
        ] {
            let dir = repo.join("tasks").join(date).join(name);
            write_file(
                &dir,
                "README.md",
                &format!("# {name}\n- **Date**: {date}\n- **Status**: completed\n"),
            );
            write_file(&dir, "tmp/a.tmp", "x");
        }

        let scan = scan_workspace(&workspace);
        let overview = build_cleanup_overview(&workspace, &scan.tasks, scan.tasks.len());
        let ids: Vec<&str> = overview
            .task_groups
            .iter()
            .map(|group| group.id.as_str())
            .collect();
        assert_eq!(
            ids,
            [
                "trace:2026-11-05/middle",
                "trace:2026-11-01/alpha",
                "trace:2026-11-01/zebra",
            ]
        );
    }

    #[test]
    fn selection_supports_single_group_safe_all_clear_and_overview_sync() {
        let fixture = tempfile::tempdir().unwrap();
        let workspace = setup_workspace(fixture.path());
        let repo = workspace.repo_root().unwrap();

        let global_cache = write_file(repo, "cache/dl.bin", "123456"); // 6 B, Safe
        let done = repo.join("tasks/2026-11-10/done");
        write_file(
            &done,
            "README.md",
            "# Done\n- **Date**: 2026-11-10\n- **Status**: completed\n",
        );
        let done_tmp = write_file(&done, "tmp/a.tmp", "1234"); // 4 B, Safe
        let done_run = write_file(&done, "runs/01/scratch/b.tmp", "12"); // 2 B, Safe
        let active = repo.join("tasks/2026-11-11/active");
        write_file(
            &active,
            "README.md",
            "# Active\n- **Date**: 2026-11-11\n- **Status**: in_progress\n",
        );
        let active_tmp = write_file(&active, "tmp/wip.tmp", "12345"); // 5 B, ReviewRequired

        let scan = scan_workspace(&workspace);
        let overview = build_cleanup_overview(&workspace, &scan.tasks, scan.tasks.len());

        let mut state = CleanupViewState::new();
        state.open();
        state.finish_loading(overview);
        assert!(state.confirmation_summary().is_empty());

        // Single select and ignore unknown paths.
        state.set_item_selected(global_cache.clone(), true);
        state.set_item_selected(repo.join("cache/nonexistent.bin"), true);
        let summary = state.confirmation_summary();
        assert_eq!(summary.total_count, 1);
        assert_eq!(summary.total_bytes, 6);
        assert_eq!(summary.global_count, 1);
        assert_eq!(summary.task_count, 0);
        assert!(!summary.has_review_required());

        // Group toggle transitions None -> Partial -> All -> None.
        let done_id = "trace:2026-11-10/done";
        state.set_item_selected(done_tmp.clone(), true);
        let done_group = state
            .overview
            .as_ref()
            .unwrap()
            .find_group(done_id)
            .unwrap()
            .clone();
        assert_eq!(
            state.group_check_state(&done_group),
            GroupCheckState::Partial
        );
        state.toggle_group(done_id);
        assert_eq!(state.group_check_state(&done_group), GroupCheckState::All);
        assert!(state.selected.contains(&done_run));
        state.toggle_group(done_id);
        assert_eq!(state.group_check_state(&done_group), GroupCheckState::None);

        // Select Safe picks global + completed task items only.
        state.select_safe();
        let safe_summary = state.confirmation_summary();
        assert_eq!(safe_summary.total_count, 3);
        assert_eq!(safe_summary.total_bytes, 12);
        assert_eq!(safe_summary.safe_count, 3);
        assert_eq!(safe_summary.review_required_count, 0);
        assert!(!safe_summary.has_review_required());

        // Select All includes Review Required items.
        state.select_all();
        let all_summary = state.confirmation_summary();
        assert_eq!(all_summary.total_count, 4);
        assert_eq!(all_summary.total_bytes, 17);
        assert_eq!(all_summary.safe_count, 3);
        assert_eq!(all_summary.safe_bytes, 12);
        assert_eq!(all_summary.review_required_count, 1);
        assert_eq!(all_summary.review_required_bytes, 5);
        assert_eq!(all_summary.global_count, 1);
        assert_eq!(all_summary.task_count, 3);
        assert!(all_summary.has_review_required());
        assert_eq!(all_summary.preview_items.len(), 4);
        assert_eq!(all_summary.candidates.len(), 4);

        // Sync after filter narrows visible tasks drops hidden task selections while keeping global + active.
        let filtered: Vec<TaskSummary> = scan
            .tasks
            .iter()
            .filter(|task| task.id == "trace:2026-11-11/active")
            .cloned()
            .collect();
        let filtered_overview = build_cleanup_overview(&workspace, &filtered, scan.tasks.len());
        state.finish_loading(filtered_overview);
        let synced = state.confirmation_summary();
        assert_eq!(synced.total_count, 2);
        assert_eq!(synced.total_bytes, 11);
        assert!(state.selected.contains(&global_cache));
        assert!(state.selected.contains(&active_tmp));
        assert!(!state.selected.contains(&done_tmp));

        // Clear selection leaves files untouched.
        state.clear_selection();
        assert!(state.confirmation_summary().is_empty());
        for file in [global_cache, done_tmp, done_run, active_tmp] {
            assert!(
                file.is_file(),
                "file should remain untouched on clear/cancel"
            );
        }
    }

    #[test]
    fn cancelling_confirmation_preserves_selection_and_files() {
        let fixture = tempfile::tempdir().unwrap();
        let workspace = setup_workspace(fixture.path());
        let repo = workspace.repo_root().unwrap();
        let cache = write_file(repo, "cache/item.bin", "abcdef");

        let mut state = CleanupViewState::new();
        state.open();
        state.finish_loading(build_cleanup_overview(&workspace, &[], 0));
        state.select_all();
        let summary = state.confirmation_summary();
        assert_eq!(summary.total_count, 1);
        assert_eq!(summary.total_bytes, 6);

        // Simulating dialog cancel: do not invoke execution.
        assert!(!state.is_executing());
        assert_eq!(state.selected.len(), 1);
        assert!(state.last_result.is_none());
        assert!(cache.is_file());
    }

    #[test]
    fn execute_cleanup_updates_results_selection_overview_shell_and_stats() {
        use crate::shell::Shell;
        use awm_core::{task_cleanup_plan, workspace_stats};

        let fixture = tempfile::tempdir().unwrap();
        let trash_dir = fixture.path().join("trash");
        fs::create_dir_all(&trash_dir).unwrap();
        let workspace = setup_workspace(fixture.path());
        let repo = workspace.repo_root().unwrap();

        let cache = write_file(repo, "cache/dl.bin", "123456"); // 6 B, Safe
        let done = repo.join("tasks/2026-11-10/done");
        write_file(
            &done,
            "README.md",
            "# Done\n- **Date**: 2026-11-10\n- **Status**: completed\n",
        );
        let done_tmp = write_file(&done, "tmp/ok.tmp", "12345"); // 5 B, Safe
        let fail_tmp = write_file(&done, "tmp/fail.tmp", "123"); // 3 B, Safe (simulated failure)

        let scan = scan_workspace(&workspace);
        let initial_overview = build_cleanup_overview(&workspace, &scan.tasks, scan.tasks.len());
        let mut shell = Shell::new("2026-11".parse().unwrap());
        let reclaimable = task_cleanup_plan(&scan.tasks, &CleanupOptions::default())
            .candidates
            .into_iter()
            .fold(HashMap::new(), |mut map, candidate| {
                if let Some(id) = candidate.task_id {
                    *map.entry(id).or_insert(0u64) += candidate.bytes;
                }
                map
            });
        shell.replace_scan(scan, reclaimable);
        assert_eq!(shell.reclaimable_bytes(), 8);
        assert_eq!(
            workspace_stats(&workspace, shell.visible_tasks())
                .stats
                .global_scratch
                .cache_bytes,
            6
        );

        let mut state = CleanupViewState::new();
        state.open();
        state.finish_loading(initial_overview);
        state.select_all();
        let summary = state.confirmation_summary();
        assert_eq!(summary.total_count, 3);
        assert_eq!(summary.total_bytes, 14);

        state.begin_execution();
        assert!(state.is_executing());
        let result = execute_cleanup_candidates_with(&workspace, &summary.candidates, |path| {
            if path == fail_tmp {
                return Err("simulated recycle bin failure".into());
            }
            let dest = trash_dir.join(path.file_name().unwrap());
            fs::rename(path, dest).map_err(|error| error.to_string())
        });
        assert_eq!(result.removed_count, 2);
        assert_eq!(result.skipped_count, 0);
        assert_eq!(result.failed_count, 1);
        assert_eq!(result.reclaimed_bytes, 11);

        state.finish_execution(result);
        assert!(!state.is_executing());
        assert!(state.last_result.is_some());
        // Removed items are unselected; the failed item remains selected for retry.
        assert!(!state.selected.contains(&cache));
        assert!(!state.selected.contains(&done_tmp));
        assert!(state.selected.contains(&fail_tmp));

        // Verify disk state: removed items moved to temp trash, failed item kept.
        assert!(!cache.exists());
        assert!(!done_tmp.exists());
        assert!(trash_dir.join("dl.bin").is_file());
        assert!(trash_dir.join("ok.tmp").is_file());
        assert!(fail_tmp.is_file());

        // Rescan workspace & refresh overview, shell, reclaimable bytes, and stats.
        let refreshed_scan = scan_workspace(&workspace);
        let refreshed_overview_data = build_cleanup_overview(
            &workspace,
            &refreshed_scan.tasks,
            refreshed_scan.tasks.len(),
        );
        let refreshed_reclaimable =
            task_cleanup_plan(&refreshed_scan.tasks, &CleanupOptions::default())
                .candidates
                .into_iter()
                .fold(HashMap::new(), |mut map, candidate| {
                    if let Some(id) = candidate.task_id {
                        *map.entry(id).or_insert(0u64) += candidate.bytes;
                    }
                    map
                });
        shell.replace_scan(refreshed_scan, refreshed_reclaimable);
        state.finish_loading(refreshed_overview_data);

        assert_eq!(shell.reclaimable_bytes(), 3);
        let refreshed_stats = workspace_stats(&workspace, shell.visible_tasks()).stats;
        assert_eq!(refreshed_stats.global_scratch.cache_bytes, 0);
        assert_eq!(refreshed_stats.task_bytes.tmp_bytes, 3);
        let refreshed_overview = state.overview.as_ref().unwrap();
        assert_eq!(refreshed_overview.total_summary.total_count, 1);
        assert_eq!(refreshed_overview.total_summary.total_bytes, 3);
        assert_eq!(refreshed_overview.global_summary.total_count, 0);
        assert_eq!(state.confirmation_summary().total_count, 1);
        assert!(state.selected.contains(&fail_tmp));
    }
}

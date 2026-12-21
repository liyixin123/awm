//! Read-only Workspace-level Cleanup Plan overview.
//!
//! Groups global Workspace root (`cache/`, `tmp/`) Cleanup Candidates separately
//! from visible Trace (`tmp/`, `runs/*/scratch/`) candidates, showing both
//! `Safe` and `Review Required` items with sizes and reasons.
//!
//! Deliberately read-only: selection and execution belong to a follow-up issue.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Component, Path, PathBuf},
};

use awm_core::{
    workspace_cleanup_plan, CleanupOptions, CleanupPlan, CleanupSafety, TaskStatus, TaskSummary,
    Workspace,
};
use gpui::{
    div, prelude::FluentBuilder as _, px, AnyElement, App, Context, FontWeight,
    InteractiveElement as _, IntoElement as _, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Icon, IconName, Sizable as _,
};

use crate::workspace_view::{chip, format_bytes, status_color, status_label, WorkspaceView};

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

/// Display-ready representation of a single `awm_core::CleanupCandidate`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CleanupItem {
    /// Original filesystem path from `awm-core` (preserved for future execution).
    #[allow(dead_code)]
    pub(crate) path: PathBuf,
    /// Relative path inside the Workspace root (global) or Trace directory (task).
    pub(crate) display_path: String,
    pub(crate) bytes: u64,
    pub(crate) safety_level: CleanupSafety,
    /// Owning Trace ID, or `None` for Workspace root global candidates.
    #[allow(dead_code)]
    pub(crate) task_id: Option<String>,
    /// Human-readable explanation of the safety classification.
    pub(crate) reason: String,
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
                    let item = CleanupItem {
                        path: candidate.path,
                        display_path,
                        bytes: candidate.bytes,
                        safety_level: candidate.safety_level,
                        task_id: None,
                        reason: candidate
                            .reason
                            .unwrap_or_else(|| default_reason.to_string()),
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
                    let item = CleanupItem {
                        path: candidate.path,
                        display_path,
                        bytes: candidate.bytes,
                        safety_level: candidate.safety_level,
                        task_id: Some(task_id),
                        reason: candidate.reason.unwrap_or(default_reason),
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
    overview: Option<CleanupOverview>,
    load_task: Option<Task<()>>,
}

impl CleanupViewState {
    pub(crate) fn new() -> Self {
        Self {
            open: false,
            loading: false,
            overview: None,
            load_task: None,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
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
        }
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
                "Inspect read-only Cleanup Candidates across the Workspace"
            })
            .on_click(cx.listener(|view, _, _, cx| view.toggle_cleanup_plan(cx)))
    }

    pub(crate) fn render_pane(
        &self,
        has_workspace: bool,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let header = self.render_header(cx);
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
            render_overview_body(overview, cx)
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

    fn render_header(&self, cx: &mut Context<WorkspaceView>) -> AnyElement {
        let theme = cx.theme();
        let overview = self.overview.as_ref();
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
                                            "Read-only",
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
                                    "Inspect candidate files across the Workspace root (cache/, tmp/) and visible Tasks (tmp/, runs/*/scratch/). No files are modified.",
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
            .into_any_element()
    }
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

fn render_overview_body(overview: &CleanupOverview, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id("cleanup-plan-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .px_5()
        .py_4()
        .gap_5()
        .when(!overview.warnings.is_empty(), |content| {
            content.child(
                v_flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme.warning.opacity(0.15))
                    .text_xs()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                Icon::new(IconName::TriangleAlert)
                                    .small()
                                    .text_color(theme.warning),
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
                    .children(overview.warnings.iter().map(|warning| {
                        div()
                            .text_color(theme.muted_foreground)
                            .child(warning.clone())
                    })),
            )
        })
        .child(render_section(
            "cleanup-section-global",
            "Workspace Global Candidates",
            "Root cache/ and tmp/ directories",
            overview.global_summary,
            &overview.global_groups,
            "No global cache/ or tmp/ Cleanup Candidates found.",
            cx,
        ))
        .child(render_section(
            "cleanup-section-tasks",
            "Task Candidates",
            "tmp/ and runs/*/scratch/ inside visible Tasks",
            overview.task_summary,
            &overview.task_groups,
            "No Task Cleanup Candidates found in the visible Tasks.",
            cx,
        ))
        .into_any_element()
}

fn render_section(
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    summary: CleanupSummary,
    groups: &[CleanupGroup],
    empty_message: &'static str,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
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
                .border_color(theme.border)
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
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "{} · {}",
                            count_label(summary.total_count),
                            format_bytes(summary.total_bytes)
                        )),
                ),
        )
        .when(groups.is_empty(), |section| {
            section.child(
                div()
                    .px_3()
                    .py_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(empty_message),
            )
        })
        .children(groups.iter().map(|group| render_group_card(group, cx)))
        .into_any_element()
}

fn render_group_card(group: &CleanupGroup, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let group_id = SharedString::from(format!("cleanup-group:{}", group.id));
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
        .children(group.items.iter().enumerate().map(|(index, item)| {
            render_item_row(&group.id, index, item, index + 1 < group.items.len(), cx)
        }))
        .into_any_element()
}

fn render_item_row(
    group_id: &str,
    index: usize,
    item: &CleanupItem,
    has_border_bottom: bool,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let row_id = SharedString::from(format!("cleanup-item:{group_id}:{index}"));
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
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_ellipsis()
                        .child(item.display_path.clone()),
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
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(item.reason.clone()),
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
}

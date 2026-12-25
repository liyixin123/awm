use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
    time::Duration,
};

use awm_core::{
    scan_workspace, task_reclaimable_bytes, update_task_body, update_task_status, update_task_tags,
    workspace_stats, CleanupCandidate, CleanupProgress, MetadataEditError, Month, ScanResult,
    TagEditOp, TagGroupStats, TaskFilter, TaskStatus, TaskSummary, Workspace, WorkspaceConfig,
    WorkspaceError, WorkspaceOptions,
};
use chrono::{Local, NaiveDate};
use gpui::{
    actions, div, prelude::FluentBuilder as _, px, uniform_list, Anchor, AnyElement, App,
    AppContext as _, Context, Entity, FocusHandle, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Render, Role, ScrollStrategy, StatefulInteractiveElement as _,
    Styled as _, Subscription, UniformListScrollHandle, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    popover::Popover,
    resizable::{h_resizable, resizable_panel},
    tooltip::Tooltip,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
};

use crate::{
    cleanup_view::{
        build_cleanup_overview, execute_cleanup_candidates, render_confirmation_dialog,
        CleanupSafetyFilter, CleanupSort, CleanupViewState,
    },
    date_filter::{date_trigger_label, DateFilterMenu, DateMenuMode, MonthStep},
    detail_view::{open_task_directory, DetailView},
    preview::exact_path,
    shell::Shell,
    tag_ui::task_row_tags,
    workflows_view::{
        load_workflow_document, load_workflow_templates, tasks_with_workflow_tag,
        WorkflowsViewState,
    },
    workspace_dialog::{persist_active_workspace, WorkspaceDialog},
};

mod tags;
#[cfg(test)]
mod tests;

actions!(awm, [RefreshWorkspace]);

struct WorkspaceSnapshot {
    workspace: Arc<Workspace>,
    scan: ScanResult,
    reclaimable_by_task: HashMap<String, u64>,
    tag_catalog: Vec<TagGroupStats>,
    config: WorkspaceConfig,
    env_override: Option<(&'static str, std::path::PathBuf)>,
}

enum TaskEdit {
    Tags(TagEditOp),
    Status(TaskStatus),
    Body(String),
}

/// The status transition a status-edit notice describes.
#[derive(Clone)]
struct StatusTransition {
    task_id: String,
    from: TaskStatus,
    to: TaskStatus,
}

enum StatusEditNotice {
    Saving(StatusTransition),
    Saved(StatusTransition),
    Failed(StatusTransition, String),
}

/// How long the banner for a successful status edit stays visible before it
/// auto-dismisses.
const STATUS_SAVED_NOTICE_TIMEOUT: Duration = Duration::from_secs(4);

/// Tracks the status-edit notice banner plus the generation guard for its
/// auto-dismiss timer.
///
/// Every notice change (or manual dismissal) bumps `generation`, so a pending
/// timer only ever clears the exact `Saved` notice it was scheduled for and
/// never a newer notice that has since replaced it.
struct StatusEditNoticeState {
    notice: Option<StatusEditNotice>,
    generation: u32,
}

impl StatusEditNoticeState {
    fn new() -> Self {
        Self {
            notice: None,
            generation: 0,
        }
    }

    /// Show `notice`, replacing any previous one and invalidating its timer.
    /// Returns the generation the new notice is scheduled under.
    fn show(&mut self, notice: StatusEditNotice) -> u32 {
        self.notice = Some(notice);
        self.generation = self.generation.saturating_add(1);
        self.generation
    }

    /// Whether the current notice is a `Saved` one that should auto-dismiss.
    fn saves_automatically(&self) -> bool {
        matches!(self.notice, Some(StatusEditNotice::Saved(_)))
    }

    /// Auto-dismiss the current notice, but only if it is the `Saved` notice
    /// scheduled at `generation`. Returns whether the banner was cleared.
    fn auto_dismiss(&mut self, generation: u32) -> bool {
        if self.generation == generation && self.saves_automatically() {
            self.notice = None;
            return true;
        }
        false
    }

    /// Manually dismiss the current notice, invalidating its pending timer.
    fn dismiss(&mut self) {
        self.notice = None;
        self.generation = self.generation.saturating_add(1);
    }
}

pub struct WorkspaceView {
    shell: Shell,
    date_menu: DateFilterMenu,
    detail: Entity<DetailView>,
    pub(crate) cleanup: CleanupViewState,
    workflows: WorkflowsViewState,
    tags: tags::TagPanels,
    editing_task: bool,
    status_edit_notice: StatusEditNoticeState,
    tag_catalog: Vec<TagGroupStats>,
    workspace_config: WorkspaceConfig,
    env_override: Option<(&'static str, std::path::PathBuf)>,
    workspace: Option<Arc<Workspace>>,
    load_error: Option<String>,
    loading: bool,
    refresh_queued: bool,
    manual_refresh: bool,
    refresh_on_activation: bool,
    focus: FocusHandle,
    search: Entity<InputState>,
    cleanup_search: Entity<InputState>,
    scroll: UniformListScrollHandle,
    _subscriptions: [Subscription; 3],
}

impl WorkspaceView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let current_month = Local::now()
            .format("%Y-%m")
            .to_string()
            .parse()
            .expect("local calendar month is valid");
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Tasks"));
        let search_change = cx.subscribe(&search, |view: &mut Self, search, event, cx| {
            if matches!(event, InputEvent::Change) {
                let value = search.read(cx).value();
                let query = value.trim();
                view.update_filter(
                    |filter| {
                        filter.query = (!query.is_empty()).then(|| query.to_string());
                    },
                    cx,
                );
            }
        });
        let cleanup_search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter groups…"));
        let cleanup_search_change =
            cx.subscribe(&cleanup_search, |view: &mut Self, input, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = input.read(cx).value().to_string();
                    view.cleanup.set_search_query(query);
                    cx.notify();
                }
            });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.refresh_on_activation = true;
            } else if std::mem::take(&mut view.refresh_on_activation) {
                view.refresh(false, cx);
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let workspace_view = cx.weak_entity();
        let mut view = Self {
            shell: Shell::new(current_month),
            date_menu: DateFilterMenu::new(current_month),
            detail: cx.new(|cx| DetailView::new(workspace_view, window, cx)),
            cleanup: CleanupViewState::new(),
            workflows: WorkflowsViewState::new(),
            tags: tags::TagPanels::new(window, cx),
            editing_task: false,
            status_edit_notice: StatusEditNoticeState::new(),
            tag_catalog: Vec::new(),
            workspace_config: Workspace::config_path()
                .as_deref()
                .and_then(|path| WorkspaceConfig::load(path).ok())
                .unwrap_or_default(),
            env_override: Workspace::env_override(),
            workspace: None,
            load_error: None,
            loading: false,
            refresh_queued: false,
            manual_refresh: false,
            refresh_on_activation: false,
            focus,
            search,
            cleanup_search,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: [search_change, cleanup_search_change, activation],
        };
        view.refresh(false, cx);
        view
    }

    fn refresh(&mut self, manual: bool, cx: &mut Context<Self>) {
        self.manual_refresh |= manual;
        cx.notify();
        if self.loading
            || self.editing_task
            || self.cleanup.is_executing()
            || self.detail.read(cx).is_editing_body()
        {
            self.refresh_queued = true;
            return;
        }

        self.loading = true;
        self.detail.update(cx, |_, cx| cx.notify());
        let scan = cx
            .background_executor()
            .spawn(async { load_workspace(&WorkspaceOptions::default()) });
        cx.spawn(async move |view, cx| {
            let result = scan.await;
            let _ = view.update(cx, |view, cx| {
                view.loading = false;
                if std::mem::take(&mut view.refresh_queued) {
                    view.refresh(false, cx);
                    return;
                }
                match result {
                    Ok(snapshot) => view.publish_snapshot(snapshot, cx),
                    Err(error) => view.load_error = Some(error.to_string()),
                }
                view.manual_refresh = false;
                view.detail.update(cx, |_, cx| cx.notify());
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn flush_queued_refresh(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.refresh_queued) {
            self.refresh(false, cx);
        }
    }

    pub(crate) fn can_edit_task(&self) -> bool {
        self.workspace.is_some()
            && !self.loading
            && !self.editing_task
            && !self.cleanup.is_executing()
    }

    pub(crate) fn edit_task_status(
        &mut self,
        task_id: &str,
        status: TaskStatus,
        cx: &mut Context<Self>,
    ) -> bool {
        self.edit_task(task_id, TaskEdit::Status(status), cx)
    }

    pub(crate) fn edit_task_body(
        &mut self,
        task_id: &str,
        body: String,
        cx: &mut Context<Self>,
    ) -> bool {
        self.edit_task(task_id, TaskEdit::Body(body), cx)
    }

    fn edit_task(&mut self, task_id: &str, edit: TaskEdit, cx: &mut Context<Self>) -> bool {
        if !self.can_edit_task() {
            return false;
        }
        let Some(task) = self
            .shell
            .selected()
            .filter(|task| task.id == task_id)
            .cloned()
        else {
            return false;
        };
        let Some(workspace) = self.workspace.clone() else {
            return false;
        };
        let status_transition = match &edit {
            TaskEdit::Status(to) => Some(StatusTransition {
                task_id: task.id.clone(),
                from: task.status.clone(),
                to: to.clone(),
            }),
            TaskEdit::Tags(_) | TaskEdit::Body(_) => None,
        };
        let is_body_edit = matches!(&edit, TaskEdit::Body(_));
        if let Some(transition) = &status_transition {
            self.show_status_notice(StatusEditNotice::Saving(transition.clone()), cx);
        }
        self.editing_task = true;
        cx.notify();

        let operation = cx.background_executor().spawn(async move {
            let (snapshot, error) = edit_task_and_rescan(workspace, &task, edit);
            (task.id, snapshot, error)
        });
        cx.spawn(async move |view, cx| {
            let (task_id, snapshot, error) = operation.await;
            let _ = view.update(cx, |view, cx| {
                view.editing_task = false;
                if let Some(snapshot) = snapshot {
                    view.publish_snapshot(snapshot, cx);
                }
                if let Some(transition) = status_transition {
                    let saved = error.is_none();
                    view.show_status_notice(
                        match error {
                            Some(error) => StatusEditNotice::Failed(transition, error),
                            None => StatusEditNotice::Saved(transition),
                        },
                        cx,
                    );
                    view.detail.update(cx, |detail, cx| {
                        detail.finish_status_edit(&task_id, saved, cx);
                    });
                } else if is_body_edit {
                    view.detail.update(cx, |detail, cx| {
                        detail.finish_body_edit(&task_id, error, cx)
                    });
                } else {
                    view.detail
                        .update(cx, |detail, cx| detail.finish_tag_edit(&task_id, error, cx));
                }
                if std::mem::take(&mut view.refresh_queued) {
                    view.refresh(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    /// Show a new status-edit notice, replacing any previous one.
    ///
    /// A `Saved` notice schedules its own auto-dismiss; the generation bump
    /// inside [`StatusEditNoticeState::show`] ensures a timer left over from an
    /// older notice can never clear this one.
    fn show_status_notice(&mut self, notice: StatusEditNotice, cx: &mut Context<Self>) {
        let generation = self.status_edit_notice.show(notice);
        if self.status_edit_notice.saves_automatically() {
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(STATUS_SAVED_NOTICE_TIMEOUT)
                    .await;
                let _ = view.update(cx, |view, cx| {
                    if view.status_edit_notice.auto_dismiss(generation) {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Close the status-edit notice banner (dismiss button).
    fn dismiss_status_notice(&mut self, cx: &mut Context<Self>) {
        self.status_edit_notice.dismiss();
        cx.notify();
    }

    fn publish_snapshot(&mut self, snapshot: WorkspaceSnapshot, cx: &mut Context<Self>) {
        self.workspace = Some(snapshot.workspace);
        self.tag_catalog = snapshot.tag_catalog;
        self.workspace_config = snapshot.config;
        self.env_override = snapshot.env_override;
        self.shell
            .replace_scan(snapshot.scan, snapshot.reclaimable_by_task);
        self.update_detail(true, cx);
        self.refresh_tag_stats(cx);
        self.refresh_cleanup_plan(cx);
        self.reload_workflows_if_open(cx);
        self.load_error = None;
    }

    pub(crate) fn switch_workspace(&mut self, name: String, cx: &mut Context<Self>) {
        match persist_active_workspace(Workspace::config_path().as_deref(), &name) {
            Ok(config) => {
                self.workspace_config = config;
                self.cleanup.dismiss_result();
                self.refresh(true, cx);
            }
            Err(error) => {
                self.load_error = Some(error);
                cx.notify();
            }
        }
    }

    fn switcher_label(&self) -> String {
        if let Some((_, path)) = &self.env_override {
            let name = path
                .file_name()
                .and_then(|part| part.to_str())
                .filter(|part| !part.is_empty())
                .unwrap_or("env");
            return format!("{name} (env)");
        }
        if let Some(entry) = self.workspace_config.active_entry() {
            return entry.name.clone();
        }
        if let Some(root) = self.workspace.as_ref().and_then(|ws| ws.repo_root()) {
            if let Some(name) = root.file_name().and_then(|part| part.to_str()) {
                return name.to_owned();
            }
        }
        "Workspace".into()
    }

    fn update_filter(&mut self, update: impl FnOnce(&mut TaskFilter), cx: &mut Context<Self>) {
        self.shell.update_filter(update);
        self.after_filter_change(cx);
    }

    fn after_filter_change(&mut self, cx: &mut Context<Self>) {
        self.refresh_tag_stats(cx);
        self.sync_filtered_tasks(cx);
    }

    fn sync_filtered_tasks(&mut self, cx: &mut Context<Self>) {
        self.update_detail(false, cx);
        self.refresh_cleanup_plan(cx);
        if self.shell.task_count() > 0 {
            self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    pub(crate) fn apply_month(&mut self, month: Option<Month>, cx: &mut Context<Self>) {
        self.date_menu.choose_month(month, &mut self.shell);
        self.after_filter_change(cx);
    }

    pub(crate) fn select_date_mode(&mut self, mode: DateMenuMode, cx: &mut Context<Self>) {
        if self.date_menu.select_mode(mode, &mut self.shell) {
            self.after_filter_change(cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn step_calendar_month(&mut self, step: MonthStep, cx: &mut Context<Self>) {
        match step {
            MonthStep::Prev => self.date_menu.prev_calendar_month(),
            MonthStep::Next => self.date_menu.next_calendar_month(),
        }
        cx.notify();
    }

    pub(crate) fn choose_calendar_date(&mut self, date: NaiveDate, cx: &mut Context<Self>) {
        if self.date_menu.choose_date(date, &mut self.shell) {
            self.after_filter_change(cx);
        } else {
            cx.notify();
        }
    }

    /// Open the dialog that persists the Workspace repository and reloads on save.
    fn open_workspace_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.present_workspace_dialog(false, window, cx);
    }

    /// Open the Workspace dialog directly on the Create New tab.
    fn open_create_workspace_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.present_workspace_dialog(true, window, cx);
    }

    fn present_workspace_dialog(
        &mut self,
        create_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = cx.new(|cx| {
            if create_mode {
                WorkspaceDialog::new_create_mode(window, cx)
            } else {
                WorkspaceDialog::new(window, cx)
            }
        });
        let initial_focus = std::cell::Cell::new(true);
        let view = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial_focus.replace(false) {
                settings.update(cx, |settings, cx| settings.focus_workspace(window, cx));
            }
            let view = view.clone();
            let save_target = settings.clone();
            dialog
                .title("Workspace Settings")
                .w(px(600.))
                .child(settings.clone())
                .on_ok(move |_, _, cx| {
                    let saved = save_target
                        .update(cx, |settings, cx| settings.save(cx))
                        .is_ok();
                    if saved {
                        let _ = view.update(cx, |view, cx| view.refresh(true, cx));
                    }
                    saved
                })
        });
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let theme = cx.theme();
        let has_tmp = Button::new("has-tmp")
            .small()
            .label("Has tmp")
            .tooltip(if self.shell.filter().has_tmp {
                "Show Tasks with and without temporary artifacts"
            } else {
                "Show only Tasks with temporary artifacts"
            })
            .when(self.shell.filter().has_tmp, |badge| badge.primary())
            .on_click(cx.listener(|view, _, _, cx| {
                view.update_filter(|filter| filter.has_tmp = !filter.has_tmp, cx);
            }));
        h_flex()
            .w_full()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(self.date_menu(cx))
            .child(self.status_menu(cx))
            .child(self.tag_filter(cx))
            .child(
                div().flex_1().min_w(px(100.)).pr_2().child(
                    Input::new(&self.search)
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search)),
                ),
            )
            .child(has_tmp)
            .child(self.stats_popover(cx))
            .child(self.workflows_button(cx))
            .child(self.cleanup_button(cx))
            .child(
                Button::new("refresh")
                    .small()
                    .ghost()
                    .disabled(self.manual_refresh)
                    .icon(IconName::RefreshCw)
                    .label(if self.manual_refresh {
                        "Refreshing…"
                    } else {
                        "Refresh"
                    })
                    .tooltip(if cfg!(target_os = "macos") {
                        "Refresh (⌘R)"
                    } else {
                        "Refresh (Ctrl+R)"
                    })
                    .on_click(cx.listener(|view, _, _, cx| view.refresh(true, cx))),
            )
            .child(self.workspace_switcher(cx))
            .child(self.workspace_button(cx))
    }

    pub(crate) fn toggle_cleanup_plan(&mut self, cx: &mut Context<Self>) {
        if self.cleanup.is_open() {
            self.cleanup.close();
            cx.notify();
        } else {
            self.workflows.close();
            self.cleanup.open();
            self.refresh_cleanup_plan(cx);
        }
    }

    pub(crate) fn toggle_workflows_panel(&mut self, cx: &mut Context<Self>) {
        if self.workflows.is_open() {
            self.workflows.close();
            cx.notify();
        } else {
            self.cleanup.close();
            self.workflows.open();
            self.refresh_workflows_panel(cx);
        }
    }

    pub(crate) fn close_workflows_panel(&mut self, cx: &mut Context<Self>) {
        if self.workflows.is_open() {
            self.workflows.close();
            cx.notify();
        }
    }

    fn reload_workflows_if_open(&mut self, cx: &mut Context<Self>) {
        if !self.workflows.is_open() {
            return;
        }
        let Some(workspace) = self.workspace.clone() else {
            self.workflows.clear_data();
            cx.notify();
            return;
        };
        let job = cx
            .background_executor()
            .spawn(async move { load_workflow_templates(&workspace) });
        let task = cx.spawn(async move |view, cx| {
            let scan = job.await;
            let _ = view.update(cx, |view, cx| {
                view.workflows.finish_loading(scan);
                view.reload_workflow_document(cx);
                cx.notify();
            });
        });
        self.workflows.set_loading(task);
        cx.notify();
    }

    pub(crate) fn refresh_workflows_panel(&mut self, cx: &mut Context<Self>) {
        if !self.workflows.is_open() {
            return;
        }
        let Some(workspace) = self.workspace.clone() else {
            self.workflows.clear_data();
            cx.notify();
            return;
        };
        let job = cx
            .background_executor()
            .spawn(async move { load_workflow_templates(&workspace) });
        let task = cx.spawn(async move |view, cx| {
            let scan = job.await;
            let _ = view.update(cx, |view, cx| {
                view.workflows.finish_loading(scan);
                view.reload_workflow_document(cx);
                cx.notify();
            });
        });
        self.workflows.set_loading(task);
        cx.notify();
    }

    /// Re-read the selected workflow's `workflow.md` for the preview pane.
    fn reload_workflow_document(&mut self, cx: &mut Context<Self>) {
        let Some(template) = self.workflows.selected_template().cloned() else {
            return;
        };
        self.workflows.begin_document_load();
        let template_id = template.id.clone();
        let job = cx
            .background_executor()
            .spawn(async move { load_workflow_document(&template) });
        cx.spawn(async move |view, cx| {
            let document = job.await;
            let _ = view.update(cx, |view, cx| {
                view.workflows.finish_document_load(&template_id, document);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn select_workflow_template(&mut self, id: String, cx: &mut Context<Self>) {
        if self.workflows.select_template(id) {
            self.reload_workflow_document(cx);
        }
        cx.notify();
    }

    pub(crate) fn dismiss_workflow_notice(&mut self, cx: &mut Context<Self>) {
        self.workflows.dismiss_notice();
        cx.notify();
    }

    /// Open the selected workflow's directory in the system file manager.
    pub(crate) fn open_workflow_folder(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let message = if exact_path(&path) && path.is_dir() {
            open_task_directory(&path, cx)
        } else {
            Some("Workflow directory is unavailable")
        };
        match message {
            Some(message) => self.workflows.set_notice(message.to_owned()),
            None => self.workflows.dismiss_notice(),
        }
        cx.notify();
    }

    /// Close the Workflows pane, filter the Task list to `tag`, and switch back to it.
    pub(crate) fn filter_tasks_by_workflow_tag(&mut self, tag: String, cx: &mut Context<Self>) {
        self.workflows.close();
        self.cleanup.close();
        self.shell.drill_down_to_tag(&tag);
        self.after_filter_change(cx);
        cx.notify();
    }

    /// Close Cleanup Plan / Workflows, clear filters so `task_id` is visible,
    /// select it, and scroll the Task list to it.
    pub(crate) fn reveal_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.workflows.close();
        self.cleanup.close();
        self.shell.update_filter(|filter| {
            filter.month = None;
            filter.date_range = None;
            filter.statuses.clear();
            filter.query = None;
            filter.tags.clear();
            filter.untagged = false;
            filter.has_tmp = false;
        });
        self.shell.select(&task_id);
        self.after_filter_change(cx);
        if let Some(index) = self.shell.selected_index() {
            self.scroll
                .scroll_to_item_strict(index, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    pub(crate) fn reveal_workflow_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.reveal_task(task_id, cx);
    }

    pub(crate) fn close_cleanup_plan(&mut self, cx: &mut Context<Self>) {
        if self.cleanup.is_open() {
            self.cleanup.close();
            cx.notify();
        }
    }

    fn refresh_cleanup_plan(&mut self, cx: &mut Context<Self>) {
        if !self.cleanup.is_open() {
            return;
        }
        let Some(workspace) = self.workspace.clone() else {
            self.cleanup.clear_data();
            cx.notify();
            return;
        };
        let generation = self.cleanup.next_load_generation();
        let visible_tasks: Vec<TaskSummary> = self.shell.visible_tasks().cloned().collect();
        let total_task_count = self.shell.total_task_count();
        let job = cx.background_executor().spawn(async move {
            build_cleanup_overview(&workspace, &visible_tasks, total_task_count)
        });
        let task = cx.spawn(async move |view, cx| {
            let overview = job.await;
            let _ = view.update(cx, |view, cx| {
                if view.cleanup.finish_loading_gen(generation, overview) {
                    cx.notify();
                }
            });
        });
        self.cleanup.set_loading(task);
        cx.notify();
    }

    pub(crate) fn set_cleanup_sort(&mut self, sort: CleanupSort, cx: &mut Context<Self>) {
        self.cleanup.set_sort(sort);
        cx.notify();
    }

    pub(crate) fn toggle_cleanup_safety_filter(
        &mut self,
        filter: CleanupSafetyFilter,
        cx: &mut Context<Self>,
    ) {
        self.cleanup.toggle_safety_filter(filter);
        cx.notify();
    }

    pub(crate) fn select_cleanup_group(&mut self, group_id: &str, cx: &mut Context<Self>) {
        self.cleanup.select_group(group_id);
        cx.notify();
    }

    pub(crate) fn toggle_cleanup_dir_expanded(
        &mut self,
        group_index: usize,
        node_index: usize,
        cx: &mut Context<Self>,
    ) {
        self.cleanup.toggle_dir_expanded(group_index, node_index);
        cx.notify();
    }

    pub(crate) fn set_cleanup_file_selected(
        &mut self,
        file_index: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) {
        if self.cleanup.is_executing() {
            return;
        }
        self.cleanup.set_file_selected(file_index, selected);
        cx.notify();
    }

    pub(crate) fn toggle_cleanup_tree_node(
        &mut self,
        group_index: usize,
        node_index: usize,
        cx: &mut Context<Self>,
    ) {
        if self.cleanup.is_executing() {
            return;
        }
        self.cleanup.toggle_node_selection(group_index, node_index);
        cx.notify();
    }

    pub(crate) fn toggle_cleanup_group(&mut self, group_id: &str, cx: &mut Context<Self>) {
        if self.cleanup.is_executing() {
            return;
        }
        self.cleanup.toggle_group(group_id);
        cx.notify();
    }

    pub(crate) fn toggle_cleanup_warnings(&mut self, cx: &mut Context<Self>) {
        self.cleanup.toggle_warnings();
        cx.notify();
    }

    pub(crate) fn dismiss_cleanup_notice(&mut self, cx: &mut Context<Self>) {
        self.cleanup.dismiss_notice();
        cx.notify();
    }

    pub(crate) fn open_cleanup_group_directory(&mut self, group_id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.cleanup.selected_group_open_dir(group_id) else {
            self.cleanup
                .set_notice("Cleanup directory is unavailable".into());
            cx.notify();
            return;
        };
        let message = if exact_path(&path) && path.is_dir() {
            open_task_directory(&path, cx)
        } else {
            Some("Cleanup directory is unavailable")
        };
        match message {
            Some(message) => self.cleanup.set_notice(message.to_owned()),
            None => self.cleanup.dismiss_notice(),
        }
        cx.notify();
    }

    pub(crate) fn select_safe_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.cleanup.is_executing() {
            return;
        }
        self.cleanup.select_safe();
        cx.notify();
    }

    pub(crate) fn select_all_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.cleanup.is_executing() {
            return;
        }
        self.cleanup.select_all();
        cx.notify();
    }

    pub(crate) fn clear_cleanup_selection(&mut self, cx: &mut Context<Self>) {
        if self.cleanup.is_executing() {
            return;
        }
        self.cleanup.clear_selection();
        cx.notify();
    }

    pub(crate) fn dismiss_cleanup_result(&mut self, cx: &mut Context<Self>) {
        self.cleanup.dismiss_result();
        cx.notify();
    }

    pub(crate) fn confirm_cleanup_execution(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_task() {
            return;
        }
        let mut summary = self.cleanup.confirmation_summary();
        if summary.is_empty() {
            return;
        }
        let view = cx.weak_entity();
        let confirmed = std::rc::Rc::new(std::cell::Cell::new(false));
        let candidates = Arc::new(std::mem::take(&mut summary.candidates));
        let has_risky = summary.has_review_required();
        let action_label = if summary.total_count == 1 {
            "Move 1 item to Recycle Bin".to_string()
        } else {
            format!("Move {} items to Recycle Bin", summary.total_count)
        };
        window.open_dialog(cx, move |dialog, _, cx| {
            let ok_view = view.clone();
            let ok_confirmed = confirmed.clone();
            let ok_candidates = candidates.clone();
            let btn_view = view.clone();
            let btn_confirmed = confirmed.clone();
            let btn_candidates = candidates.clone();
            let trigger_execute = |view: &gpui::WeakEntity<WorkspaceView>,
                                   confirmed: &std::cell::Cell<bool>,
                                   candidates: &Arc<Vec<CleanupCandidate>>,
                                   cx: &mut App| {
                if !confirmed.replace(true) {
                    let _ = view.update(cx, |view, cx| {
                        view.start_cleanup_execution(candidates.clone(), cx);
                    });
                }
            };
            dialog
                .title("Confirm Cleanup")
                .w(px(560.))
                .child(render_confirmation_dialog(&summary, cx))
                .footer(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(
                            Button::new("cleanup-confirm-cancel")
                                .label("Cancel")
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        )
                        .child(
                            Button::new("cleanup-confirm-execute")
                                .when(has_risky, |button| button.danger())
                                .when(!has_risky, |button| button.primary())
                                .label(action_label.clone())
                                .on_click(move |_, window, cx| {
                                    trigger_execute(&btn_view, &btn_confirmed, &btn_candidates, cx);
                                    window.close_dialog(cx);
                                }),
                        ),
                )
                .on_ok(move |_, _, cx| {
                    trigger_execute(&ok_view, &ok_confirmed, &ok_candidates, cx);
                    true
                })
        });
    }

    pub(crate) fn start_cleanup_execution(
        &mut self,
        candidates: Arc<Vec<CleanupCandidate>>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_edit_task() || candidates.is_empty() {
            return false;
        }
        let Some(workspace) = self.workspace.clone() else {
            return false;
        };
        let total_candidates = candidates.len();
        let progress_state = Arc::new(Mutex::new(CleanupProgress {
            completed: 0,
            total: total_candidates,
            reclaimed_bytes: 0,
        }));
        self.cleanup.begin_execution(total_candidates);
        cx.notify();

        let worker_progress = progress_state.clone();
        let job = cx.background_executor().spawn(async move {
            let result = execute_cleanup_candidates(&workspace, &candidates, |progress| {
                if let Ok(mut slot) = worker_progress.lock() {
                    *slot = progress;
                }
            });
            let snapshot = scan_snapshot(workspace);
            (result, snapshot)
        });
        let poll_progress = progress_state;
        cx.spawn(async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let snapshot = poll_progress.lock().ok().map(|guard| *guard);
            let keep_polling = view
                .update(cx, |view, cx| {
                    if !view.cleanup.is_executing() {
                        return false;
                    }
                    if let Some(progress) = snapshot {
                        if view.cleanup.update_progress(progress) {
                            cx.notify();
                        }
                    }
                    true
                })
                .unwrap_or(false);
            if !keep_polling {
                break;
            }
        })
        .detach();
        cx.spawn(async move |view, cx| {
            let (result, snapshot) = job.await;
            let _ = view.update(cx, |view, cx| {
                view.cleanup.finish_execution(result);
                view.publish_snapshot(snapshot, cx);
                if std::mem::take(&mut view.refresh_queued) {
                    view.refresh(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    fn cleanup_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        self.cleanup.render_button(cx)
    }

    fn workflows_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        self.workflows.render_button(cx)
    }

    fn cleanup_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        self.cleanup.render_pane(
            self.workspace.as_deref(),
            self.can_edit_task(),
            &self.cleanup_search,
            cx,
        )
    }

    fn workflows_pane(&self, cx: &mut Context<Self>) -> AnyElement {
        let related_tasks: Vec<TaskSummary> = self
            .workflows
            .selected_workflow_id()
            .map(|workflow_id| {
                tasks_with_workflow_tag(self.shell.all_tasks(), workflow_id)
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.workflows
            .render_pane(self.workspace.as_deref(), &related_tasks, cx)
    }

    fn workspace_switcher(&self, cx: &Context<Self>) -> impl gpui::IntoElement {
        let label = self.switcher_label();
        let entries = self.workspace_config.list().to_vec();
        let active_name = self.workspace_config.active_workspace.clone();
        let env_override = self.env_override.clone();
        let view = cx.weak_entity();
        dropdown("workspace-switcher", label).dropdown_menu(move |mut menu, _, _| {
            if let Some((var, path)) = &env_override {
                menu = menu.item(
                    PopupMenuItem::new(format!("Override: {var} ({})", path.display()))
                        .disabled(true),
                );
                menu = menu.separator();
            }
            if entries.is_empty() {
                menu = menu.item(PopupMenuItem::new("No configured workspaces").disabled(true));
            } else {
                for entry in &entries {
                    let is_active = active_name.as_deref() == Some(entry.name.as_str());
                    let target = entry.name.clone();
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(entry.name.clone())
                            .checked(is_active)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.switch_workspace(target.clone(), cx);
                                });
                            }),
                    );
                }
            }
            menu = menu.separator();
            let create_view = view.clone();
            menu = menu.item(PopupMenuItem::new("Create New Workspace…").on_click(
                move |_, window, cx| {
                    let _ = create_view.update(cx, |view, cx| {
                        view.open_create_workspace_dialog(window, cx);
                    });
                },
            ));
            let manage_view = view.clone();
            menu.item(
                PopupMenuItem::new("Manage Workspaces…").on_click(move |_, window, cx| {
                    let _ = manage_view.update(cx, |view, cx| {
                        view.open_workspace_dialog(window, cx);
                    });
                }),
            )
        })
    }

    fn workspace_button(&self, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let tooltip = self
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.trace_root.as_ref())
            .map_or_else(
                || "Set the Workspace repository".into(),
                |trace_root| format!("Workspace settings · Trace Root {}", trace_root.display()),
            );
        Button::new("workspace-settings")
            .small()
            .ghost()
            .icon(IconName::Settings)
            .accessibility_label("Workspace settings")
            .tooltip(tooltip)
            .on_click(cx.listener(|view, _, window, cx| view.open_workspace_dialog(window, cx)))
    }

    fn date_menu(&self, cx: &Context<Self>) -> impl gpui::IntoElement {
        let menu = self.date_menu;
        let selected_month = self.shell.filter().month;
        let active_range = self.shell.filter().date_range;
        let months = self.shell.months().to_vec();
        let today = Local::now().date_naive();
        let view = cx.weak_entity();
        let open_view = view.clone();
        Popover::new("date-filter")
            .anchor(Anchor::TopLeft)
            .open(menu.is_open())
            .on_open_change(move |open, _, cx| {
                let open = *open;
                let _ = open_view.update(cx, |view, cx| {
                    view.date_menu.set_open(open, &view.shell);
                    cx.notify();
                });
            })
            .trigger(dropdown(
                "date-filter-trigger",
                date_trigger_label(self.shell.filter()),
            ))
            .content(move |_, _, cx| {
                menu.render_content(
                    selected_month,
                    active_range,
                    &months,
                    today,
                    view.clone(),
                    cx,
                )
            })
    }

    fn status_menu(&self, cx: &Context<Self>) -> impl gpui::IntoElement {
        use TaskStatus::*;
        let statuses = [
            Pending,
            InProgress,
            Blocked,
            Completed,
            Archived,
            Unknown(String::new()),
        ];
        let selected = self.shell.filter().statuses.clone();
        let label = match selected.as_slice() {
            [] => "All statuses".into(),
            [status] => status_label(status).into(),
            _ => format!("{} statuses", selected.len()),
        };
        let view = cx.weak_entity();
        dropdown("status-filter", label).dropdown_menu(move |mut menu, _, _| {
            for status in std::iter::once(None).chain(statuses.iter().cloned().map(Some)) {
                let label = status.as_ref().map_or("All statuses", status_label);
                let checked = status
                    .as_ref()
                    .map_or_else(|| selected.is_empty(), |status| selected.contains(status));
                let view = view.clone();
                menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(
                    move |_, _, cx| {
                        let _ = view.update(cx, |view, cx| {
                            view.update_filter(
                                |filter| {
                                    if let Some(status) = &status {
                                        if filter.statuses.contains(status) {
                                            filter.statuses.retain(|selected| selected != status);
                                        } else {
                                            filter.statuses.push(status.clone());
                                        }
                                    } else {
                                        filter.statuses.clear();
                                    }
                                },
                                cx,
                            )
                        });
                    },
                ));
            }
            menu
        })
    }

    fn task_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let content = if self.shell.task_count() > 0 {
            let row_height = if self.shell.visible_tasks().any(|task| !task.tags.is_empty()) {
                px(87.)
            } else {
                px(65.)
            };
            uniform_list(
                "task-list",
                self.shell.task_count(),
                cx.processor(move |view, range: Range<usize>, _, cx| {
                    range
                        .filter_map(|index| view.shell.visible_task(index))
                        .map(|task| view.task_row(task, row_height, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .into_any_element()
        } else {
            self.empty_list(cx)
        };
        v_flex()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(cx.theme().sidebar)
            .child(content)
            .into_any_element()
    }

    fn empty_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let unavailable = self.workspace.is_none() && self.load_error.is_some();
        let title = if unavailable {
            "Workspace unavailable"
        } else if self.workspace.is_none() && self.loading {
            "Loading Tasks…"
        } else if self.shell.offer_all_tasks() {
            "No Tasks this month"
        } else if self.shell.has_tasks() {
            "No Tasks match your filters"
        } else {
            "No Tasks in the Workspace"
        };
        let configure =
            self.load_error.is_some() || (self.workspace.is_some() && !self.shell.has_tasks());
        v_flex()
            .size_full()
            .justify_center()
            .items_center()
            .px_4()
            .gap_3()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(title)
            .when(unavailable, |content| {
                content.child(div().text_center().child(
                    "Set the agent-workspace repository that contains tasks/ to load its Tasks.",
                ))
            })
            .when(
                self.workspace.is_some() && !self.shell.has_tasks(),
                |content| {
                    content.child(
                        div().text_center().child(
                            "Tasks appear here when the Workspace contains dated task folders.",
                        ),
                    )
                },
            )
            .when(configure, |content| {
                content.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("configure-workspace")
                                .when(unavailable, |button| button.primary())
                                .label("Configure Workspace…")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.open_workspace_dialog(window, cx)
                                })),
                        )
                        .child(
                            Button::new("create-workspace")
                                .outline()
                                .label("Create New Workspace…")
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.open_create_workspace_dialog(window, cx)
                                })),
                        ),
                )
            })
            .when(self.shell.offer_all_tasks(), |content| {
                content.child(
                    Button::new("switch-to-all-tasks")
                        .small()
                        .primary()
                        .label("Switch to All Tasks")
                        .on_click(cx.listener(|view, _, _, cx| view.apply_month(None, cx))),
                )
            })
            .into_any_element()
    }

    fn task_row(&self, task: &TaskSummary, height: Pixels, cx: &Context<Self>) -> AnyElement {
        let id = task.id.clone();
        let theme = cx.theme();
        let active = self
            .shell
            .selected()
            .is_some_and(|selected| selected.id == task.id);
        let warning = task.warnings.join("\n");
        let (tags, extra_tags) = task_row_tags(&task.tags);
        let row_id = gpui::SharedString::from(format!("task:{}", task.id));
        v_flex()
            .id(row_id.clone())
            .role(Role::Button)
            .accessibility_id(row_id)
            .aria_label(task.title.clone())
            .h(height)
            .w_full()
            .justify_center()
            .gap_1()
            .px_4()
            .border_b_1()
            .border_l_2()
            .border_color(if active {
                theme.list_active_border
            } else {
                theme.border
            })
            .cursor_pointer()
            .when(active, |row| row.bg(theme.list_active))
            .when(!active, |row| row.hover(|style| style.bg(theme.list_hover)))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.shell.select(&id);
                view.update_detail(false, cx);
                cx.notify();
            }))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .id("task-status")
                            .size(px(8.))
                            .flex_none()
                            .rounded_full()
                            .bg(status_color(&task.status, cx))
                            .tooltip({
                                let label = status_label(&task.status);
                                move |window, cx| Tooltip::new(label).build(window, cx)
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .text_sm()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(task.title.clone()),
                    )
                    .when(!task.warnings.is_empty(), |row| {
                        row.child(
                            div()
                                .id("task-warning")
                                .flex_none()
                                .text_color(theme.warning)
                                .child(Icon::new(IconName::TriangleAlert).small())
                                .tooltip(move |window, cx| {
                                    Tooltip::new(warning.clone()).build(window, cx)
                                }),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .pl(px(16.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .whitespace_nowrap()
                    .child(task.date.clone())
                    .child(format!("{} final", task.final_count))
                    .when(task.tmp_bytes > 0, |row| {
                        row.child(chip(
                            format!("{} tmp", format_bytes(task.tmp_bytes)),
                            theme.secondary,
                            theme.secondary_foreground,
                        ))
                    }),
            )
            .when(!tags.is_empty(), |row| {
                row.child(self.task_row_tag_chips(tags, extra_tags, cx))
            })
            .into_any_element()
    }

    fn update_detail(&self, refresh: bool, cx: &mut Context<Self>) {
        if let Some(task) = self.shell.selected() {
            self.detail
                .update(cx, |view, cx| view.set_task(task, refresh, cx));
        } else {
            self.detail.update(cx, |view, cx| view.hide(refresh, cx));
        }
    }

    fn detail_pane(&self, cx: &Context<Self>) -> AnyElement {
        if self.shell.selected().is_some() {
            self.detail.clone().into_any_element()
        } else {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("Select a Task to view its details")
                .into_any_element()
        }
    }

    fn status_edit_notice(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let (message, color, dismissible) = match self.status_edit_notice.notice.as_ref()? {
            StatusEditNotice::Saving(edit) => (
                format!(
                    "Saving status for {}: {}…",
                    edit.task_id,
                    status_transition_label(&edit.from, &edit.to)
                ),
                theme.info,
                false,
            ),
            StatusEditNotice::Saved(edit) => (
                format!(
                    "Updated status for {}: {}",
                    edit.task_id,
                    status_transition_label(&edit.from, &edit.to)
                ),
                theme.success,
                false,
            ),
            StatusEditNotice::Failed(edit, error) => (
                format!(
                    "Could not update status for {}: {}. {error}",
                    edit.task_id,
                    status_transition_label(&edit.from, &edit.to)
                ),
                theme.danger,
                true,
            ),
        };
        Some(
            h_flex()
                .id("task-status-save-notice")
                .accessibility_id("task-status-save-notice")
                .role(Role::Status)
                .aria_label(message.clone())
                .flex_none()
                .gap_2()
                .px_4()
                .py_2()
                .bg(color.opacity(0.15))
                .text_sm()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .child(message.clone()),
                )
                .tooltip(move |window, cx| Tooltip::new(message.clone()).build(window, cx))
                .when(dismissible, |banner| {
                    banner.child(
                        Button::new("dismiss-task-status-notice")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .accessibility_label("Close notice")
                            .on_click(cx.listener(|view, _, _, cx| view.dismiss_status_notice(cx))),
                    )
                })
                .into_any_element(),
        )
    }

    fn status_notice(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let warnings = self.shell.warnings();
        let (message, tooltip) = if let Some(error) = &self.load_error {
            (error.clone(), error.clone())
        } else if !warnings.is_empty() {
            (
                format!(
                    "{} Workspace {}",
                    warnings.len(),
                    if warnings.len() == 1 {
                        "warning"
                    } else {
                        "warnings"
                    }
                ),
                warnings.join("\n"),
            )
        } else {
            return None;
        };
        let theme = cx.theme();
        Some(
            h_flex()
                .id("workspace-notice")
                .flex_none()
                .gap_2()
                .px_4()
                .py_2()
                .bg(theme.warning.opacity(0.15))
                .text_sm()
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .text_color(theme.warning),
                )
                .child(div().text_ellipsis().child(message))
                .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                .into_any_element(),
        )
    }
}

impl Render for WorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        if self.cleanup.take_reset_search_input() {
            self.cleanup_search
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .on_action(cx.listener(|view, _: &RefreshWorkspace, _, cx| view.refresh(true, cx)))
            .child(self.toolbar(cx))
            .children(self.status_notice(cx))
            .children(self.status_edit_notice(cx))
            .child(div().flex_1().min_h_0().w_full().overflow_hidden().child(
                if self.cleanup.is_open() {
                    self.cleanup_pane(cx)
                } else if self.workflows.is_open() {
                    self.workflows_pane(cx)
                } else {
                    h_resizable("workspace-split")
                        .child(
                            resizable_panel()
                                .size(px(368.))
                                .size_range(px(320.)..Pixels::MAX)
                                .fixed()
                                .child(self.task_list(cx)),
                        )
                        .child(
                            resizable_panel()
                                .size_range(px(320.)..Pixels::MAX)
                                .child(self.detail_pane(cx)),
                        )
                        .into_any_element()
                },
            ))
    }
}

fn load_workspace(options: &WorkspaceOptions) -> Result<WorkspaceSnapshot, WorkspaceError> {
    let workspace = Workspace::discover(options)?;
    Ok(scan_snapshot(Arc::new(workspace)))
}

fn edit_task_and_rescan(
    workspace: Arc<Workspace>,
    task: &TaskSummary,
    edit: TaskEdit,
) -> (Option<WorkspaceSnapshot>, Option<String>) {
    let result = match edit {
        TaskEdit::Tags(op) => update_task_tags(&workspace, task, op).map(|_| ()),
        TaskEdit::Status(status) => update_task_status(&workspace, task, status).map(|_| ()),
        TaskEdit::Body(body) => update_task_body(&workspace, task, &body).map(|_| ()),
    };
    match result {
        Ok(()) => (Some(scan_snapshot(workspace)), None),
        Err(error) => (None, Some(metadata_edit_message(&error))),
    }
}

fn metadata_edit_message(error: &MetadataEditError) -> String {
    match error.code() {
        "missing_frontmatter" => "请先将 README.md 迁移为 YAML Frontmatter。".into(),
        _ => error.to_string(),
    }
}

fn scan_snapshot(workspace: Arc<Workspace>) -> WorkspaceSnapshot {
    let mut scan = scan_workspace(&workspace);
    let tag_catalog = workspace_stats(&workspace, &scan.tasks).tag_catalog();
    let reclaimable = task_reclaimable_bytes(scan.tasks.iter().filter(|task| task.tmp_bytes > 0));
    let reclaimable_by_task = reclaimable.bytes_by_task;
    let config = Workspace::config_path()
        .as_deref()
        .and_then(|path| WorkspaceConfig::load(path).ok())
        .unwrap_or_default();
    let env_override = Workspace::env_override();
    scan.warnings.extend(workspace.warnings.iter().cloned());
    scan.warnings.extend(reclaimable.warnings);
    scan.warnings.sort();
    scan.warnings.dedup();
    WorkspaceSnapshot {
        workspace,
        scan,
        reclaimable_by_task,
        tag_catalog,
        config,
        env_override,
    }
}

pub(crate) fn dropdown(id: &'static str, label: impl Into<gpui::SharedString>) -> Button {
    Button::new(id)
        .small()
        .label(label)
        .child(Icon::new(IconName::ChevronDown).small())
}

pub(crate) fn status_label(status: &TaskStatus) -> &'static str {
    match status {
        TaskStatus::Pending => "Pending",
        TaskStatus::InProgress => "In progress",
        TaskStatus::Blocked => "Blocked",
        TaskStatus::Completed => "Completed",
        TaskStatus::Archived => "Archived",
        TaskStatus::Unknown(_) => "Unknown",
    }
}

/// Label describing a status transition, e.g. "Pending → Completed".
fn status_transition_label(from: &TaskStatus, to: &TaskStatus) -> String {
    format!("{} → {}", status_label(from), status_label(to))
}

pub(crate) fn status_color(status: &TaskStatus, cx: &App) -> Hsla {
    let theme = cx.theme();
    match status {
        TaskStatus::Pending => theme.warning,
        TaskStatus::InProgress => theme.info,
        TaskStatus::Blocked => theme.danger,
        TaskStatus::Completed => theme.success,
        TaskStatus::Archived => theme.muted_foreground,
        TaskStatus::Unknown(_) => theme.border,
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    let mut size = bytes as f64;
    let mut units = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"].into_iter();
    let mut unit = "B";
    while size >= 1024. {
        unit = units.next().expect("u64 fits in EiB");
        size /= 1024.;
    }
    if unit == "B" {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {unit}")
    }
}

pub(crate) fn chip(
    label: impl Into<gpui::SharedString>,
    background: Hsla,
    foreground: Hsla,
) -> gpui::Div {
    div()
        .px_2()
        .rounded_full()
        .bg(background)
        .text_color(foreground)
        .child(label.into())
}

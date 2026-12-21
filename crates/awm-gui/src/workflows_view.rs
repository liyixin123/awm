//! Workflow templates browser with document preview and related Tasks.
//!
//! Lists reusable templates under `<workspace>/workflows/`, previews the
//! selected template's `workflow.md`, and links to Tasks tagged with the
//! workflow's id. Instantiation stays in `awm-cli` (`awm workflows init`).

use awm_core::{
    scan_workflow_templates, TaskSummary, WorkflowScanResult, WorkflowTemplate, Workspace,
};
use gpui::{
    div, prelude::FluentBuilder as _, px, AnyElement, App, Context, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};

use crate::{
    detail_view::document,
    workspace_view::{chip, status_color, status_label, WorkspaceView},
};

/// Run template discovery against the given Workspace.
pub(crate) fn load_workflow_templates(workspace: &Workspace) -> WorkflowScanResult {
    scan_workflow_templates(workspace)
}

/// Read a template's `workflow.md` body for preview; `None` when missing or unreadable.
pub(crate) fn load_workflow_document(template: &WorkflowTemplate) -> Option<String> {
    if !template.has_workflow_md {
        return None;
    }
    std::fs::read_to_string(template.path.join("workflow.md")).ok()
}

/// Select Tasks tagged with the given workflow id (ASCII case-insensitive).
pub(crate) fn tasks_with_workflow_tag<'a>(
    tasks: impl IntoIterator<Item = &'a TaskSummary>,
    workflow_id: &str,
) -> Vec<&'a TaskSummary> {
    tasks
        .into_iter()
        .filter(|task| {
            task.tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(workflow_id))
        })
        .collect()
}

/// Relative display path of a template's main document.
fn workflow_md_relative_path(template: &WorkflowTemplate) -> String {
    format!("workflows/{}/workflow.md", template.id)
}

/// Preview state of the selected template's `workflow.md`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum WorkflowDocument {
    /// Still reading `workflow.md` for the current selection.
    #[default]
    Loading,
    /// The selected template has no readable `workflow.md`.
    Missing,
    /// Loaded body of `workflow.md`.
    Ready(String),
}

/// UI state for the Workflows panel owned by `WorkspaceView`.
pub(crate) struct WorkflowsViewState {
    open: bool,
    loading: bool,
    templates: Vec<WorkflowTemplate>,
    warnings: Vec<String>,
    selected_id: Option<String>,
    document: WorkflowDocument,
    notice: Option<String>,
    load_task: Option<Task<()>>,
}

impl WorkflowsViewState {
    pub(crate) fn new() -> Self {
        Self {
            open: false,
            loading: false,
            templates: Vec::new(),
            warnings: Vec::new(),
            selected_id: None,
            document: WorkflowDocument::Loading,
            notice: None,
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
        self.templates.clear();
        self.warnings.clear();
        self.selected_id = None;
        self.document = WorkflowDocument::Loading;
        self.notice = None;
        self.load_task = None;
    }

    pub(crate) fn set_loading(&mut self, task: Task<()>) {
        self.loading = true;
        self.load_task = Some(task);
    }

    pub(crate) fn finish_loading(&mut self, scan: WorkflowScanResult) {
        if !self.open {
            return;
        }
        self.loading = false;
        self.templates = scan.templates;
        self.warnings = scan.warnings;
        let still_present = self
            .selected_id
            .as_deref()
            .is_some_and(|id| self.templates.iter().any(|tpl| tpl.id == id));
        if !still_present {
            self.selected_id = self.templates.first().map(|tpl| tpl.id.clone());
            self.document = WorkflowDocument::Loading;
        }
    }

    /// Select a template and reset its document preview. Returns whether the
    /// selection changed and the document needs reloading.
    pub(crate) fn select_template(&mut self, id: String) -> bool {
        if self.selected_id.as_deref() == Some(id.as_str()) {
            return false;
        }
        self.selected_id = Some(id);
        self.document = WorkflowDocument::Loading;
        self.notice = None;
        true
    }

    /// Mark the document preview as loading again (called before an async read).
    pub(crate) fn begin_document_load(&mut self) {
        self.document = WorkflowDocument::Loading;
    }

    /// Store the document read for `template_id`; reads for a different
    /// selection (or after the panel closed) are ignored.
    pub(crate) fn finish_document_load(&mut self, template_id: &str, contents: Option<String>) {
        if !self.open || self.selected_id.as_deref() != Some(template_id) {
            return;
        }
        self.document = match contents {
            Some(body) => WorkflowDocument::Ready(body),
            None => WorkflowDocument::Missing,
        };
    }

    pub(crate) fn set_notice(&mut self, message: String) {
        self.notice = Some(message);
    }

    pub(crate) fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    pub(crate) fn selected_template(&self) -> Option<&WorkflowTemplate> {
        let id = self.selected_id.as_deref()?;
        self.templates.iter().find(|tpl| tpl.id == id)
    }

    /// The selected workflow's id, used to match related Tasks by tag.
    pub(crate) fn selected_workflow_id(&self) -> Option<&str> {
        self.selected_id
            .as_deref()
            .filter(|id| self.templates.iter().any(|tpl| tpl.id == *id))
    }

    pub(crate) fn render_button(&self, cx: &mut Context<WorkspaceView>) -> impl IntoElement {
        let open = self.open;
        Button::new("workflows-trigger")
            .small()
            .toggled(open)
            .when(open, |button| button.primary())
            .label("Workflows")
            .tooltip(if open {
                "Return to the Task list"
            } else {
                "Browse workflow docs under workflows/ and their related Tasks"
            })
            .on_click(cx.listener(|view, _, _, cx| view.toggle_workflows_panel(cx)))
    }

    pub(crate) fn render_pane(
        &self,
        workspace: Option<&Workspace>,
        related_tasks: &[TaskSummary],
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let has_workspace = workspace.is_some();
        let theme = cx.theme();
        let background = theme.background;
        let border = theme.border;
        let sidebar = theme.sidebar;
        let muted = theme.muted_foreground;

        let header = v_flex()
            .flex_none()
            .gap_2()
            .px_5()
            .py_4()
            .border_b_1()
            .border_color(border)
            .bg(sidebar)
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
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
                                            .id("workflows-heading")
                                            .role(Role::Heading)
                                            .aria_level(1)
                                            .text_lg()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Workflows"),
                                    )
                                    .child(
                                        chip(
                                            format!("{} found", self.templates.len()),
                                            theme.secondary,
                                            theme.secondary_foreground,
                                        )
                                        .text_xs(),
                                    )
                                    .when(self.loading, |row| {
                                        row.child(
                                            div()
                                                .text_xs()
                                                .text_color(muted)
                                                .child("Scanning…"),
                                        )
                                    }),
                            )
                            .child(div().text_xs().text_color(muted).child(
                                "Browse the workflow docs under workflows/ and jump to their related Tasks.",
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("workflows-refresh")
                                    .small()
                                    .ghost()
                                    .disabled(!has_workspace || self.loading)
                                    .icon(IconName::RefreshCw)
                                    .label("Refresh")
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.refresh_workflows_panel(cx)
                                    })),
                            )
                            .child(
                                Button::new("workflows-close")
                                    .small()
                                    .ghost()
                                    .icon(IconName::Close)
                                    .label("Close")
                                    .accessibility_label("Close Workflows")
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.close_workflows_panel(cx)
                                    })),
                            ),
                    ),
            );

        let body = if !has_workspace {
            centered_message(
                "Workspace unavailable",
                "Configure the agent-workspace repository to browse workflow docs.",
                cx,
            )
        } else if self.loading && self.templates.is_empty() {
            centered_message(
                "Scanning workflow templates…",
                "Reading direct subdirectories under workflows/.",
                cx,
            )
        } else {
            self.render_body(cx, related_tasks)
        };

        v_flex()
            .id("workflows-view")
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(background)
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_body(
        &self,
        cx: &mut Context<WorkspaceView>,
        related_tasks: &[TaskSummary],
    ) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let warning_color = theme.warning;
        let muted = theme.muted_foreground;
        let danger = theme.danger;

        let list_panel = v_flex()
            .id("workflows-list-panel")
            .w(px(380.))
            .flex_none()
            .h_full()
            .min_h_0()
            .border_r_1()
            .border_color(border)
            .overflow_y_scrollbar()
            .p_4()
            .gap_3()
            .when(!self.warnings.is_empty(), |col| {
                col.child(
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
                                    "{} warning{}",
                                    self.warnings.len(),
                                    if self.warnings.len() == 1 { "" } else { "s" }
                                )),
                        )
                        .children(
                            self.warnings
                                .iter()
                                .map(|w| div().text_color(muted).child(w.clone())),
                        ),
                )
            })
            .when(self.templates.is_empty(), |col| {
                col.child(
                    v_flex()
                        .p_4()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child("No workflow templates found"),
                        )
                        .child(
                            div().text_xs().text_color(muted).child(
                                "Add a subdirectory with workflow.md under workflows/ to document a workflow.",
                            ),
                        ),
                )
            })
            .children(
                self.templates
                    .iter()
                    .map(|tpl| self.render_template_card(tpl, cx)),
            );

        let detail_panel = v_flex()
            .id("workflows-detail-panel")
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .when_some(self.notice.clone(), |panel, message| {
                panel.child(
                    h_flex()
                        .id("workflow-notice")
                        .role(Role::Alert)
                        .w_full()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(danger.opacity(0.15))
                        .text_sm()
                        .child(Icon::new(IconName::CircleX).small().text_color(danger))
                        .child(div().flex_1().min_w_0().child(message))
                        .child(
                            Button::new("workflow-dismiss-notice")
                                .xsmall()
                                .ghost()
                                .icon(IconName::Close)
                                .on_click(
                                    cx.listener(|view, _, _, cx| view.dismiss_workflow_notice(cx)),
                                ),
                        ),
                )
            })
            .map(|panel| match self.selected_template() {
                Some(template) => panel
                    .child(self.render_template_header(template, cx))
                    .child(self.render_document(template, cx))
                    .child(self.render_related_tasks(template, related_tasks, cx)),
                None => panel.child(centered_message(
                    "Select a workflow template",
                    "Choose a template from the list on the left to preview its workflow.md.",
                    cx,
                )),
            });

        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(list_panel)
            .child(detail_panel)
            .into_any_element()
    }

    fn render_template_card(
        &self,
        template: &WorkflowTemplate,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let active = self.selected_id.as_deref() == Some(template.id.as_str());
        let id = template.id.clone();
        let card_id = SharedString::from(format!("workflow-template:{}", template.id));
        let file_label = if template.file_count == 1 {
            "1 file".to_string()
        } else {
            format!("{} files", template.file_count)
        };

        v_flex()
            .id(card_id.clone())
            .role(Role::Button)
            .accessibility_id(card_id)
            .aria_label(template.title.clone())
            .w_full()
            .p_3()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(if active {
                theme.list_active_border
            } else {
                theme.border
            })
            .bg(if active {
                theme.list_active
            } else {
                theme.background
            })
            .cursor_pointer()
            .when(!active, |card| card.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.select_workflow_template(id.clone(), cx);
            }))
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(template.title.clone()),
                    )
                    .child(chip(file_label, theme.secondary, theme.secondary_foreground).text_xs()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(template.id.clone())
                    .when(!template.has_workflow_md, |row| {
                        row.child(
                            chip("no workflow.md", theme.warning.opacity(0.2), theme.warning)
                                .text_xs(),
                        )
                    }),
            )
            .when_some(template.summary.as_ref(), |card, summary| {
                card.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(summary.clone()),
                )
            })
            .into_any_element()
    }

    fn render_template_header(
        &self,
        template: &WorkflowTemplate,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let file_label = if template.file_count == 1 {
            "1 file".to_string()
        } else {
            format!("{} files", template.file_count)
        };
        let filter_id = template.id.clone();

        v_flex()
            .id("workflow-detail-header")
            .w_full()
            .gap_2()
            .child(
                div()
                    .text_base()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(template.title.clone()),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(chip(
                        template.id.clone(),
                        theme.secondary,
                        theme.secondary_foreground,
                    ))
                    .child(chip(
                        file_label,
                        theme.secondary,
                        theme.secondary_foreground,
                    ))
                    .child(
                        div()
                            .text_ellipsis()
                            .child(workflow_md_relative_path(template)),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("workflow-filter-tasks")
                            .small()
                            .primary()
                            .icon(IconName::Search)
                            .label("Filter Tasks")
                            .tooltip(format!(
                                "Show Tasks tagged {} in the Task list",
                                template.id
                            ))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.filter_tasks_by_workflow_tag(filter_id.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new("workflow-open-folder")
                            .small()
                            .ghost()
                            .icon(IconName::FolderOpen)
                            .label("Open folder")
                            .tooltip(format!(
                                "Open {} in the file manager",
                                workflow_md_relative_path(template)
                            ))
                            .on_click(cx.listener({
                                let path = template.path.clone();
                                move |view, _, _, cx| view.open_workflow_folder(path.clone(), cx)
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_document(
        &self,
        template: &WorkflowTemplate,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        match &self.document {
            WorkflowDocument::Loading => v_flex()
                .id("workflow-doc-loading")
                .w_full()
                .p_4()
                .rounded_md()
                .border_1()
                .border_color(border)
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child("Loading workflow.md…"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Reading the workflow document for the selected template."),
                )
                .into_any_element(),
            WorkflowDocument::Missing => v_flex()
                .id("workflow-doc-missing")
                .w_full()
                .p_4()
                .rounded_md()
                .border_1()
                .border_dashed()
                .border_color(border)
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child("No workflow.md"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "Add a workflow.md under workflows/{}/ to describe this workflow.",
                            template.id
                        )),
                )
                .into_any_element(),
            WorkflowDocument::Ready(body) => document(
                SharedString::from(format!("workflow-doc:{}", template.id)),
                SharedString::from(body.clone()),
            )
            .into_any_element(),
        }
    }

    fn render_related_tasks(
        &self,
        template: &WorkflowTemplate,
        related_tasks: &[TaskSummary],
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let count_label = if related_tasks.len() == 1 {
            "1 task".to_string()
        } else {
            format!("{} tasks", related_tasks.len())
        };

        v_flex()
            .id("workflow-related-tasks")
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Related Tasks"),
                            ),
                    )
                    .child(chip(
                        count_label,
                        theme.secondary,
                        theme.secondary_foreground,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("tagged {}", template.id)),
                    ),
            )
            .when(related_tasks.is_empty(), |section| {
                section.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!(
                            "No Tasks are tagged {} yet. Tasks pick up this tag when they run this workflow.",
                            template.id
                        )),
                )
            })
            .children(related_tasks.iter().map(|task| {
                let id = task.id.clone();
                let status = status_color(&task.status, cx);
                let status_text = status_label(&task.status);
                v_flex()
                    .id(SharedString::from(format!("workflow-task:{}", task.id)))
                    .role(Role::Button)
                    .accessibility_id(SharedString::from(format!(
                        "workflow-task:{}",
                        task.id
                    )))
                    .aria_label(task.title.clone())
                    .w_full()
                    .p_3()
                    .gap_1()
                    .rounded_md()
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .hover(|card| card.bg(theme.list_hover))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.reveal_workflow_task(id.clone(), cx);
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_ellipsis()
                                    .child(task.title.clone()),
                            )
                            .child(chip(status_text, status.opacity(0.18), status).text_xs()),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(task.date.clone())
                            .child(div().text_ellipsis().child(task.id.clone())),
                    )
                    .into_any_element()
            }))
            .into_any_element()
    }
}

fn centered_message(title: &'static str, body: &'static str, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .px_6()
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
        .child(div().text_xs().text_color(muted).child(body))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        load_workflow_document, load_workflow_templates, tasks_with_workflow_tag,
        workflow_md_relative_path, WorkflowDocument, WorkflowsViewState,
    };
    use awm_core::{TaskStatus, TaskSummary, WorkflowScanResult, Workspace};
    use std::fs;

    fn workspace_fixture() -> (tempfile::TempDir, Workspace) {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("workspace");
        fs::create_dir_all(repo.join("tasks")).unwrap();
        let workspace = Workspace {
            trace_root: Some(repo.join("tasks")),
            ..Workspace::default()
        };
        (temp, workspace)
    }

    fn write_text(root: &std::path::Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn task(id: &str, date: &str, tags: &[&str]) -> TaskSummary {
        TaskSummary {
            id: id.into(),
            title: format!("Task {id}"),
            date: date.into(),
            created_at: None,
            updated_at: None,
            status: TaskStatus::Pending,
            summary: None,
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            readme_body: String::new(),
            trace_dir: Default::default(),
            final_count: 0,
            raw_bytes: 0,
            tmp_bytes: 0,
            final_bytes: 0,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn tasks_with_workflow_tag_matches_case_insensitively() {
        let tasks = vec![
            task("one", "2026-11-01", &["bug-fix", "api"]),
            task("two", "2026-11-02", &["BUG-FIX"]),
            task("three", "2026-11-03", &["release"]),
            task("four", "2026-11-04", &[]),
        ];
        let matched = tasks_with_workflow_tag(&tasks, "bug-fix");
        assert_eq!(
            matched
                .iter()
                .map(|task| task.id.as_str())
                .collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert!(tasks_with_workflow_tag(&tasks, "missing").is_empty());
    }

    #[test]
    fn load_workflow_document_reads_missing_and_present_markdown() {
        let (temp, workspace) = workspace_fixture();
        let repo = temp.path().join("workspace");
        write_text(
            &repo,
            "workflows/with-doc/workflow.md",
            "# With Doc\n\nRun the checklist.\n",
        );
        fs::create_dir_all(repo.join("workflows/no-doc")).unwrap();

        let scan = load_workflow_templates(&workspace);
        let with_doc = scan
            .templates
            .iter()
            .find(|tpl| tpl.id == "with-doc")
            .unwrap();
        let no_doc = scan
            .templates
            .iter()
            .find(|tpl| tpl.id == "no-doc")
            .unwrap();

        assert_eq!(
            load_workflow_document(with_doc).as_deref(),
            Some("# With Doc\n\nRun the checklist.\n")
        );
        assert_eq!(load_workflow_document(no_doc), None);
        assert_eq!(
            workflow_md_relative_path(with_doc),
            "workflows/with-doc/workflow.md"
        );
    }

    #[test]
    fn state_tracks_selection_and_document_lifecycle() {
        let (temp, workspace) = workspace_fixture();
        let repo = temp.path().join("workspace");
        write_text(
            &repo,
            "workflows/triage/workflow.md",
            "# Triage\n\nTriage incoming issues.\n",
        );
        write_text(
            &repo,
            "workflows/release/workflow.md",
            "# Release\n\nShip it.\n",
        );

        let mut state = WorkflowsViewState::new();
        assert!(!state.is_open());
        state.open();
        assert!(state.is_open());

        // Closed panels ignore stale async load results.
        state.close();
        state.finish_loading(WorkflowScanResult::default());
        assert_eq!(state.selected_id, None);

        state.open();
        state.finish_loading(load_workflow_templates(&workspace));
        assert_eq!(state.selected_template().unwrap().id, "release");
        assert_eq!(state.document, WorkflowDocument::Loading);

        // A stale document read for a different template is ignored.
        state.finish_document_load("triage", Some("# Triage\n".into()));
        assert_eq!(state.document, WorkflowDocument::Loading);

        // The in-order read populates the preview.
        state.finish_document_load("release", Some("# Release\n\nShip it.\n".into()));
        assert_eq!(
            state.document,
            WorkflowDocument::Ready("# Release\n\nShip it.\n".into())
        );

        // Selecting another template resets the preview.
        assert!(!state.select_template("release".into()));
        assert!(state.select_template("triage".into()));
        assert_eq!(state.selected_template().unwrap().id, "triage");
        assert_eq!(state.document, WorkflowDocument::Loading);
        state.begin_document_load();
        state.finish_document_load("triage", Some("# Triage\n".into()));
        assert_eq!(state.document, WorkflowDocument::Ready("# Triage\n".into()));

        // A template without workflow.md reports the missing state.
        state.finish_document_load("triage", None);
        assert_eq!(state.document, WorkflowDocument::Missing);

        // Notices can be set and dismissed.
        state.set_notice("Could not launch File Explorer".into());
        assert!(state.notice.is_some());
        state.dismiss_notice();
        assert!(state.notice.is_none());

        // Clearing data resets everything.
        state.clear_data();
        assert!(state.templates.is_empty());
        assert_eq!(state.selected_id, None);
        assert_eq!(state.document, WorkflowDocument::Loading);
    }
}

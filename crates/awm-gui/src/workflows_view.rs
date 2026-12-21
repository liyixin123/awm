//! Workflow templates browser and instantiation panel.
//!
//! Lists reusable templates under `<workspace>/workflows/` and provides a form
//! to instantiate a new workflow directory via `awm_core::instantiate_workflow_template`.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use awm_core::{
    instantiate_workflow_template, scan_workflow_templates, validate_workflow_id,
    InstantiateWorkflowOptions, InstantiateWorkflowResult, WorkflowScanResult, WorkflowTemplate,
    Workspace,
};
use gpui::{
    div, prelude::FluentBuilder as _, px, AnyElement, App, AppContext as _, Context, Entity,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};

use crate::workspace_view::{chip, WorkspaceView};

const BUILTIN_PLACEHOLDERS: &[&str] = &["workflow_id", "name", "title", "date"];

/// Parsed, validated form input ready to pass into `awm_core::instantiate_workflow_template`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct InstantiateFormInput {
    pub(crate) template_id: String,
    pub(crate) name: String,
    pub(crate) title: String,
    pub(crate) destination: String,
    pub(crate) placeholder_values: Vec<(String, String)>,
    pub(crate) extra_vars: String,
}

/// Pure validation + conversion from GUI form inputs to `InstantiateWorkflowOptions`.
pub(crate) fn build_instantiate_options(
    input: &InstantiateFormInput,
) -> Result<InstantiateWorkflowOptions, String> {
    let template_id = input.template_id.trim();
    if template_id.is_empty() {
        return Err("Select a workflow template first.".into());
    }
    validate_workflow_id(template_id).map_err(|error| error.to_string())?;

    let name = input.name.trim();
    validate_workflow_id(name).map_err(|error| error.to_string())?;

    let title = input.title.trim();
    let title = (!title.is_empty()).then(|| title.to_owned());

    let destination = input.destination.trim();
    let destination = (!destination.is_empty()).then(|| PathBuf::from(destination));

    let mut variables = HashMap::new();
    for (key, value) in &input.placeholder_values {
        let trimmed_value = value.trim();
        if !trimmed_value.is_empty() {
            variables.insert(key.clone(), trimmed_value.to_owned());
        }
    }
    for (key, value) in parse_extra_vars(&input.extra_vars)? {
        variables.insert(key, value);
    }

    Ok(InstantiateWorkflowOptions {
        template_id: template_id.to_owned(),
        name: name.to_owned(),
        title,
        destination,
        variables,
    })
}

/// Parse extra variable overrides formatted as `KEY=VALUE` separated by `;` or newlines.
pub(crate) fn parse_extra_vars(raw: &str) -> Result<Vec<(String, String)>, String> {
    let mut parsed = Vec::new();
    for segment in raw.split([';', '\n', '\r']) {
        let entry = segment.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((key, value)) = entry.split_once('=') else {
            return Err(format!(
                "Invalid variable entry {entry:?}: expected KEY=VALUE (separate entries with ';')"
            ));
        };
        let key = key.trim();
        if key.is_empty() {
            return Err(format!("Variable key cannot be empty in {entry:?}"));
        }
        parsed.push((key.to_owned(), value.to_owned()));
    }
    Ok(parsed)
}

/// Filter a template's placeholders down to those that are not filled automatically.
pub(crate) fn custom_placeholders(template: &WorkflowTemplate) -> Vec<String> {
    template
        .placeholders
        .iter()
        .filter(|name| !BUILTIN_PLACEHOLDERS.contains(&name.as_str()))
        .cloned()
        .collect()
}

/// Run template discovery against the given Workspace.
pub(crate) fn load_workflow_templates(workspace: &Workspace) -> WorkflowScanResult {
    scan_workflow_templates(workspace)
}

/// Validate form input and instantiate a template in the given Workspace.
pub(crate) fn instantiate_from_form(
    workspace: &Workspace,
    input: &InstantiateFormInput,
) -> Result<InstantiateWorkflowResult, String> {
    let options = build_instantiate_options(input)?;
    instantiate_workflow_template(workspace, &options).map_err(|error| error.to_string())
}

struct FormInputs {
    name: Entity<InputState>,
    title: Entity<InputState>,
    destination: Entity<InputState>,
    extra_vars: Entity<InputState>,
    custom_vars: Vec<(String, Entity<InputState>)>,
}

/// UI state for the Workflows panel owned by `WorkspaceView`.
pub(crate) struct WorkflowsViewState {
    open: bool,
    loading: bool,
    instantiating: bool,
    templates: Vec<WorkflowTemplate>,
    warnings: Vec<String>,
    selected_id: Option<String>,
    form: Option<FormInputs>,
    error: Option<String>,
    last_result: Option<InstantiateWorkflowResult>,
    load_task: Option<Task<()>>,
}

impl WorkflowsViewState {
    pub(crate) fn new() -> Self {
        Self {
            open: false,
            loading: false,
            instantiating: false,
            templates: Vec::new(),
            warnings: Vec::new(),
            selected_id: None,
            form: None,
            error: None,
            last_result: None,
            load_task: None,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn is_instantiating(&self) -> bool {
        self.instantiating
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
        self.form = None;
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
            self.form = None;
        }
    }

    pub(crate) fn select_template(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<WorkspaceView>,
    ) {
        if self.instantiating {
            return;
        }
        if self.selected_id.as_deref() != Some(id.as_str()) || self.form.is_none() {
            self.selected_id = Some(id);
            self.error = None;
            self.rebuild_form(window, cx);
        }
    }

    pub(crate) fn ensure_form(&mut self, window: &mut Window, cx: &mut Context<WorkspaceView>) {
        if self.selected_template().is_some() && self.form.is_none() {
            self.rebuild_form(window, cx);
        }
    }

    fn rebuild_form(&mut self, window: &mut Window, cx: &mut Context<WorkspaceView>) {
        let Some(template) = self.selected_template().cloned() else {
            self.form = None;
            return;
        };
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. my-new-workflow"));
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Optional display title"));
        let destination = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Default: <workspace>/workflows/<name>")
        });
        let extra_vars =
            cx.new(|cx| InputState::new(window, cx).placeholder("KEY=VALUE; KEY2=VALUE2"));
        let custom_vars = custom_placeholders(&template)
            .into_iter()
            .map(|key| {
                let placeholder = format!("Value for {{{{{key}}}}}");
                let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                (key, input)
            })
            .collect();
        self.form = Some(FormInputs {
            name,
            title,
            destination,
            extra_vars,
            custom_vars,
        });
    }

    pub(crate) fn read_form_input(&self, cx: &App) -> Option<InstantiateFormInput> {
        let template_id = self.selected_id.clone()?;
        let form = self.form.as_ref()?;
        Some(InstantiateFormInput {
            template_id,
            name: form.name.read(cx).value().to_string(),
            title: form.title.read(cx).value().to_string(),
            destination: form.destination.read(cx).value().to_string(),
            placeholder_values: form
                .custom_vars
                .iter()
                .map(|(key, input)| (key.clone(), input.read(cx).value().to_string()))
                .collect(),
            extra_vars: form.extra_vars.read(cx).value().to_string(),
        })
    }

    pub(crate) fn begin_instantiate(&mut self) {
        self.instantiating = true;
        self.error = None;
        self.last_result = None;
    }

    pub(crate) fn finish_instantiate(
        &mut self,
        result: Result<InstantiateWorkflowResult, String>,
    ) -> bool {
        self.instantiating = false;
        match result {
            Ok(created) => {
                self.error = None;
                self.last_result = Some(created);
                true
            }
            Err(message) => {
                self.error = Some(message);
                false
            }
        }
    }

    pub(crate) fn set_error(&mut self, message: String) {
        self.error = Some(message);
    }

    pub(crate) fn dismiss_feedback(&mut self) {
        self.error = None;
        self.last_result = None;
    }

    pub(crate) fn selected_template(&self) -> Option<&WorkflowTemplate> {
        let id = self.selected_id.as_deref()?;
        self.templates.iter().find(|tpl| tpl.id == id)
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
                "Browse and instantiate workflow templates under workflows/"
            })
            .on_click(cx.listener(|view, _, window, cx| view.toggle_workflows_panel(window, cx)))
    }

    pub(crate) fn render_pane(
        &self,
        workspace: Option<&Workspace>,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let has_workspace = workspace.is_some();
        let repo_root = workspace.and_then(Workspace::repo_root);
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
                                            .child("Workflow Templates"),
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
                                "Browse reusable workflow skeletons in workflows/ and instantiate a new workflow directory.",
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("workflows-refresh")
                                    .small()
                                    .ghost()
                                    .disabled(!has_workspace || self.loading || self.instantiating)
                                    .icon(IconName::RefreshCw)
                                    .label("Refresh")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.refresh_workflows_panel(window, cx)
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
                "Configure the agent-workspace repository to browse workflow templates.",
                cx,
            )
        } else if self.loading && self.templates.is_empty() {
            centered_message(
                "Scanning workflow templates…",
                "Reading direct subdirectories under workflows/.",
                cx,
            )
        } else {
            self.render_body(repo_root, cx)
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

    fn render_body(&self, repo_root: Option<&Path>, cx: &mut Context<WorkspaceView>) -> AnyElement {
        let theme = cx.theme();
        let border = theme.border;
        let warning_color = theme.warning;
        let muted = theme.muted_foreground;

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
                                "Add a subdirectory with workflow.md under workflows/ to create a reusable template.",
                            ),
                        ),
                )
            })
            .children(
                self.templates
                    .iter()
                    .map(|tpl| self.render_template_card(tpl, cx)),
            );

        let form_panel = v_flex()
            .id("workflows-form-panel")
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            .overflow_y_scrollbar()
            .p_5()
            .gap_4()
            .children(self.render_feedback_banner(repo_root, cx))
            .child(self.render_instantiate_form(cx));

        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .child(list_panel)
            .child(form_panel)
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
            .on_click(cx.listener(move |view, _, window, cx| {
                view.select_workflow_template(id.clone(), window, cx);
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
            .when(!template.placeholders.is_empty(), |card| {
                card.child(
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .children(template.placeholders.iter().map(|name| {
                            chip(
                                format!("{{{{{name}}}}}"),
                                theme.secondary,
                                theme.secondary_foreground,
                            )
                            .text_xs()
                        })),
                )
            })
            .into_any_element()
    }

    fn render_feedback_banner(
        &self,
        repo_root: Option<&Path>,
        cx: &mut Context<WorkspaceView>,
    ) -> Option<AnyElement> {
        let theme = cx.theme();
        if let Some(error) = &self.error {
            return Some(
                h_flex()
                    .id("workflow-instantiate-error")
                    .role(Role::Alert)
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme.danger.opacity(0.15))
                    .text_sm()
                    .child(
                        Icon::new(IconName::CircleX)
                            .small()
                            .text_color(theme.danger),
                    )
                    .child(div().flex_1().min_w_0().child(error.clone()))
                    .child(
                        Button::new("workflow-dismiss-error")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .on_click(
                                cx.listener(|view, _, _, cx| view.dismiss_workflow_feedback(cx)),
                            ),
                    )
                    .into_any_element(),
            );
        }

        let result = self.last_result.as_ref()?;
        let display_dest = repo_root
            .and_then(|root| result.destination.strip_prefix(root).ok())
            .map(|rel| rel.display().to_string())
            .unwrap_or_else(|| result.destination.display().to_string());
        let unresolved = if result.unresolved_placeholders.is_empty() {
            None
        } else {
            Some(format!(
                "Unresolved placeholders: {}",
                result
                    .unresolved_placeholders
                    .iter()
                    .map(|p| format!("{{{{{p}}}}}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        };

        Some(
            v_flex()
                .id("workflow-instantiate-success")
                .role(Role::Status)
                .w_full()
                .gap_1()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(theme.success.opacity(0.15))
                .text_sm()
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(IconName::CircleCheck)
                                .small()
                                .text_color(theme.success),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_weight(FontWeight::MEDIUM)
                                .child(format!(
                                    "Created {} from {} ({} files)",
                                    result.name, result.template_id, result.created_files
                                )),
                        )
                        .child(
                            Button::new("workflow-dismiss-success")
                                .xsmall()
                                .ghost()
                                .icon(IconName::Close)
                                .on_click(
                                    cx.listener(|view, _, _, cx| {
                                        view.dismiss_workflow_feedback(cx)
                                    }),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("Destination: {display_dest}")),
                )
                .when_some(unresolved, |banner, text| {
                    banner.child(div().text_xs().text_color(theme.warning).child(text))
                })
                .into_any_element(),
        )
    }

    fn render_instantiate_form(&self, cx: &mut Context<WorkspaceView>) -> AnyElement {
        let theme = cx.theme();
        let Some(template) = self.selected_template() else {
            return centered_message(
                "Select a workflow template",
                "Choose a template from the list on the left to instantiate a new workflow.",
                cx,
            );
        };
        let Some(form) = self.form.as_ref() else {
            return centered_message(
                "Preparing form…",
                "Click the template to open its instantiation form.",
                cx,
            );
        };

        let mut custom_fields = Vec::new();
        for (key, input) in &form.custom_vars {
            custom_fields.push(form_field(
                format!("Placeholder {{{{{key}}}}}"),
                None,
                Input::new(input).small().cleanable(true),
                cx,
            ));
        }

        v_flex()
            .id("workflow-instantiate-form")
            .w_full()
            .max_w(px(640.))
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Instantiate from \"{}\"", template.title)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "Template ID: {} · Built-in placeholders: {{{{workflow_id}}}}, {{{{name}}}}, {{{{title}}}}, {{{{date}}}}",
                                template.id
                            )),
                    ),
            )
            .child(form_field(
                "New Workflow ID *",
                Some("Directory name created under workflows/ (unless custom destination is set)."),
                Input::new(&form.name).small().cleanable(true),
                cx,
            ))
            .child(form_field(
                "Display Title (optional)",
                Some("Used for {{title}}; defaults to the new workflow ID."),
                Input::new(&form.title).small().cleanable(true),
                cx,
            ))
            .when(!custom_fields.is_empty(), |col| {
                col.child(
                    v_flex()
                        .gap_3()
                        .p_3()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground)
                                .child("Template Placeholders"),
                        )
                        .children(custom_fields),
                )
            })
            .child(form_field(
                "Extra Variables (optional)",
                Some("Override or add placeholders as KEY=VALUE; KEY2=VALUE2."),
                Input::new(&form.extra_vars).small().cleanable(true),
                cx,
            ))
            .child(form_field(
                "Custom Destination (optional)",
                Some("Leave empty to create under <workspace>/workflows/<name>."),
                Input::new(&form.destination).small().cleanable(true),
                cx,
            ))
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("workflow-instantiate-submit")
                            .primary()
                            .disabled(self.instantiating || self.loading)
                            .label(if self.instantiating {
                                "Creating…"
                            } else {
                                "Instantiate Workflow"
                            })
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.submit_workflow_instantiate(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}

fn form_field(
    label: impl Into<SharedString>,
    hint: Option<&'static str>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .w_full()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(label.into()),
        )
        .child(control)
        .when_some(hint, |col, text| {
            col.child(div().text_xs().text_color(muted).child(text))
        })
        .into_any_element()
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

/// Spawn helper keeping background invocation signature neat.
pub(crate) fn run_instantiate_job(
    workspace: Arc<Workspace>,
    input: InstantiateFormInput,
) -> (
    Result<InstantiateWorkflowResult, String>,
    WorkflowScanResult,
) {
    let result = instantiate_from_form(&workspace, &input);
    let scan = if result.is_ok() {
        load_workflow_templates(&workspace)
    } else {
        WorkflowScanResult::default()
    };
    (result, scan)
}

#[cfg(test)]
mod tests {
    use super::{
        build_instantiate_options, custom_placeholders, instantiate_from_form,
        load_workflow_templates, parse_extra_vars, run_instantiate_job, InstantiateFormInput,
        WorkflowsViewState,
    };
    use awm_core::{WorkflowScanResult, WorkflowTemplate, Workspace};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;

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

    #[test]
    fn parse_extra_vars_handles_valid_and_invalid_entries() {
        let parsed = parse_extra_vars("owner=alice; env=prod\nnote=a=b; ;").unwrap();
        assert_eq!(
            parsed,
            vec![
                ("owner".into(), "alice".into()),
                ("env".into(), "prod".into()),
                ("note".into(), "a=b".into()),
            ]
        );
        assert!(parse_extra_vars("missing_equals").is_err());
        assert!(parse_extra_vars("=no_key").is_err());
        assert_eq!(parse_extra_vars("   ").unwrap(), Vec::new());
    }

    #[test]
    fn custom_placeholders_excludes_builtins() {
        let template = WorkflowTemplate {
            id: "demo".into(),
            title: "Demo".into(),
            summary: None,
            path: PathBuf::from("workflows/demo"),
            file_count: 1,
            has_workflow_md: true,
            placeholders: vec![
                "date".into(),
                "name".into(),
                "owner".into(),
                "service".into(),
                "title".into(),
                "workflow_id".into(),
            ],
        };
        assert_eq!(custom_placeholders(&template), vec!["owner", "service"]);
    }

    #[test]
    fn build_instantiate_options_validates_names_and_merges_variables() {
        let invalid = InstantiateFormInput {
            template_id: "demo".into(),
            name: "../escape".into(),
            title: String::new(),
            destination: String::new(),
            placeholder_values: Vec::new(),
            extra_vars: String::new(),
        };
        assert!(build_instantiate_options(&invalid).is_err());

        let missing_tpl = InstantiateFormInput {
            template_id: "  ".into(),
            name: "valid".into(),
            title: String::new(),
            destination: String::new(),
            placeholder_values: Vec::new(),
            extra_vars: String::new(),
        };
        assert!(build_instantiate_options(&missing_tpl).is_err());

        let valid = InstantiateFormInput {
            template_id: "demo".into(),
            name: " new-wf ".into(),
            title: " New WF ".into(),
            destination: String::new(),
            placeholder_values: vec![
                ("owner".into(), "alice".into()),
                ("empty".into(), "  ".into()),
            ],
            extra_vars: "owner=bob; team=core".into(),
        };
        let opts = build_instantiate_options(&valid).unwrap();
        assert_eq!(opts.name, "new-wf");
        assert_eq!(opts.title.as_deref(), Some("New WF"));
        assert_eq!(opts.destination, None);
        assert_eq!(opts.variables.get("owner").map(String::as_str), Some("bob"));
        assert_eq!(opts.variables.get("team").map(String::as_str), Some("core"));
        assert!(!opts.variables.contains_key("empty"));
    }

    #[test]
    fn state_and_instantiation_flow_update_templates_and_surface_errors() {
        let (temp, workspace) = workspace_fixture();
        let repo = temp.path().join("workspace");
        write_text(
            &repo,
            "workflows/triage/workflow.md",
            "# Triage\n\nTriage {{service}} issues as {{owner}}.\n",
        );

        let mut state = WorkflowsViewState::new();
        assert!(!state.is_open());
        state.open();
        assert!(state.is_open());

        let scan = load_workflow_templates(&workspace);
        state.finish_loading(scan);
        assert_eq!(state.selected_template().unwrap().id, "triage");

        let form = InstantiateFormInput {
            template_id: "triage".into(),
            name: "api-triage".into(),
            title: "API Triage".into(),
            destination: String::new(),
            placeholder_values: vec![("service".into(), "api".into())],
            extra_vars: "owner=alice".into(),
        };
        state.begin_instantiate();
        assert!(state.is_instantiating());

        let (result, refreshed_scan) = run_instantiate_job(Arc::new(workspace), form.clone());
        assert!(state.finish_instantiate(result));
        assert!(!state.is_instantiating());
        assert!(state.error.is_none());
        assert_eq!(state.last_result.as_ref().unwrap().name, "api-triage");

        state.finish_loading(refreshed_scan);
        let ids: Vec<&str> = state.templates.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["api-triage", "triage"]);

        let created_md = fs::read_to_string(repo.join("workflows/api-triage/workflow.md")).unwrap();
        assert!(created_md.contains("Triage api issues as alice."));

        // Re-running with the same destination reports a clear error.
        let ws_again = Workspace {
            trace_root: Some(repo.join("tasks")),
            ..Workspace::default()
        };
        let dup = instantiate_from_form(&ws_again, &form);
        assert!(!state.finish_instantiate(dup));
        assert!(state.error.as_deref().unwrap().contains("already exists"));

        // Closed panels ignore stale async load results.
        state.close();
        state.finish_loading(WorkflowScanResult::default());
        assert_eq!(state.templates.len(), 2);
    }
}

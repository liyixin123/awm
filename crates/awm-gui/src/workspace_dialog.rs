//! Dialog for managing configured Workspace repositories and active selection.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use awm_core::{init_workspace, InitWorkspaceOptions, Workspace, WorkspaceConfig, WorkspaceEntry};
use gpui::{
    div, prelude::FluentBuilder as _, App, AppContext as _, Context, Entity, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    Render, SharedString, Styled as _, Subscription, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    dialog::Confirm,
    h_flex,
    input::{Enter, Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    tab::{Tab, TabBar},
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogMode {
    AddExisting,
    CreateNew,
}

impl DialogMode {
    const ALL: [Self; 2] = [Self::AddExisting, Self::CreateNew];

    fn index(self) -> usize {
        match self {
            Self::AddExisting => 0,
            Self::CreateNew => 1,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::AddExisting => "Add Existing",
            Self::CreateNew => "Create New",
        }
    }
}

/// Result of checking a target directory for creating/initializing a Workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CreateCheck {
    Unset,
    ReadyNew,
    ReadyExisting,
    Invalid(String),
}

impl CreateCheck {
    fn from_path(path: &str) -> Self {
        let path = path.trim();
        if path.is_empty() {
            return Self::Unset;
        }
        let target = Path::new(path);
        match fs::symlink_metadata(target) {
            Ok(meta) if !meta.is_dir() => {
                Self::Invalid(format!("Path exists and is not a directory: {path}"))
            }
            Ok(_) => Self::ReadyExisting,
            Err(error) if error.kind() == ErrorKind::NotFound => Self::ReadyNew,
            Err(error) => Self::Invalid(format!("Cannot inspect {path}: {error}")),
        }
    }

    fn is_ok(&self) -> bool {
        matches!(self, Self::ReadyNew | Self::ReadyExisting)
    }
}

/// Result of checking a typed path against the filesystem.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Check {
    /// Nothing typed; saves list changes or leaves existing active selection untouched.
    Unset,
    Found,
    Missing(String),
}

impl Check {
    fn from_path(path: &str) -> Self {
        let path = path.trim();
        if path.is_empty() {
            return Self::Unset;
        }
        let directory = Path::new(path);
        if !directory.is_dir() {
            return Self::Missing(format!("Directory not found: {path}"));
        }
        if !directory.join("tasks").is_dir() {
            return Self::Missing(format!(
                "No tasks/ directory in {path}; choose the agent-workspace repository itself"
            ));
        }
        Self::Found
    }

    fn is_ok(&self) -> bool {
        !matches!(self, Self::Missing(_))
    }
}

/// Apply an optional typed workspace path (and alias) to a `WorkspaceConfig`.
///
/// - When `workspace` is empty, returns the unchanged config.
/// - When `workspace` matches an already configured path, activates it.
/// - Otherwise validates that it contains `tasks/`, adds it, and activates it.
fn apply_workspace_input(
    mut config: WorkspaceConfig,
    name: Option<&str>,
    workspace: &str,
) -> Result<WorkspaceConfig, String> {
    if let Check::Missing(message) = Check::from_path(workspace) {
        return Err(message);
    }
    if let Some(path) = absolute(workspace) {
        let existing_name = config
            .find(&path.to_string_lossy())
            .map(|entry| entry.name.clone());
        if let Some(existing_name) = existing_name {
            config
                .set_active(&existing_name)
                .map_err(|error| error.to_string())?;
        } else {
            let trimmed_name = name.map(str::trim).filter(|value| !value.is_empty());
            config
                .add(trimmed_name, path, true)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(config)
}

/// Build a single-workspace config from a typed path (blank yields default).
#[cfg(test)]
fn config_from(workspace: &str) -> Result<WorkspaceConfig, String> {
    apply_workspace_input(WorkspaceConfig::default(), None, workspace)
}

/// Action triggered by an event from the workspace path input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputAction {
    None,
    ClearError,
    Submit,
}

fn input_action(event: &InputEvent) -> InputAction {
    match event {
        InputEvent::Change => InputAction::ClearError,
        InputEvent::PressEnter { shift: false, .. } => InputAction::Submit,
        _ => InputAction::None,
    }
}

fn should_handle_enter(action: &Enter) -> bool {
    !action.shift
}

/// Validate the typed workspace input (if any), merge into `config`, and persist to `config_path`.
fn save_workspace_config(
    config: &WorkspaceConfig,
    name: Option<&str>,
    workspace: &str,
    config_path: Option<&Path>,
) -> Result<WorkspaceConfig, String> {
    let updated = apply_workspace_input(config.clone(), name, workspace)?;
    let path = config_path
        .ok_or_else(|| "The configuration directory is unavailable on this platform".to_string())?;
    updated.save(path).map_err(|error| error.to_string())?;
    Ok(updated)
}

/// Initialize a new Agent Workspace skeleton at `target_path`, register it in
/// `config` as the active Workspace, and persist to `config_path`.
fn create_and_save_workspace(
    config: &WorkspaceConfig,
    name: Option<&str>,
    target_path: &str,
    with_sample: bool,
    config_path: Option<&Path>,
) -> Result<WorkspaceConfig, String> {
    match CreateCheck::from_path(target_path) {
        CreateCheck::Unset => {
            return Err("Enter a target directory path for the new Workspace.".into());
        }
        CreateCheck::Invalid(message) => return Err(message),
        CreateCheck::ReadyNew | CreateCheck::ReadyExisting => {}
    }
    let cfg_path = config_path
        .ok_or_else(|| "The configuration directory is unavailable on this platform".to_string())?;
    let init = init_workspace(&InitWorkspaceOptions {
        path: PathBuf::from(target_path.trim()),
        with_sample,
        dry_run: false,
    })
    .map_err(|error| error.to_string())?;

    let mut updated = config.clone();
    let existing_name = updated
        .find(&init.path.to_string_lossy())
        .map(|entry| entry.name.clone());
    if let Some(existing_name) = existing_name {
        updated
            .set_active(&existing_name)
            .map_err(|error| error.to_string())?;
    } else {
        let trimmed_name = name.map(str::trim).filter(|value| !value.is_empty());
        updated
            .add(trimmed_name, init.path, true)
            .map_err(|error| error.to_string())?;
    }
    updated.save(cfg_path).map_err(|error| error.to_string())?;
    Ok(updated)
}

/// Persist switching the active workspace in `config_path`.
pub(crate) fn persist_active_workspace(
    config_path: Option<&Path>,
    target: &str,
) -> Result<WorkspaceConfig, String> {
    let path = config_path
        .ok_or_else(|| "The configuration directory is unavailable on this platform".to_string())?;
    let mut config = WorkspaceConfig::load(path).map_err(|error| error.to_string())?;
    config
        .set_active(target)
        .map_err(|error| error.to_string())?;
    config.save(path).map_err(|error| error.to_string())?;
    Ok(config)
}

fn absolute(value: &str) -> Option<PathBuf> {
    let value = value.trim();
    (!value.is_empty()).then(|| std::path::absolute(value).unwrap_or_else(|_| PathBuf::from(value)))
}

pub struct WorkspaceDialog {
    mode: DialogMode,
    config: WorkspaceConfig,
    name: Entity<InputState>,
    workspace: Entity<InputState>,
    create_path: Entity<InputState>,
    with_sample: bool,
    config_path: Option<PathBuf>,
    error: Option<String>,
    _subscriptions: [Subscription; 3],
}

impl WorkspaceDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_mode(DialogMode::AddExisting, window, cx)
    }

    pub fn new_create_mode(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_mode(DialogMode::CreateNew, window, cx)
    }

    fn with_mode(mode: DialogMode, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let config_path = Workspace::config_path();
        let (config, error) = match config_path.as_deref() {
            Some(path) => WorkspaceConfig::load(path)
                .map(|config| (config, None))
                .unwrap_or_else(|error| (WorkspaceConfig::default(), Some(error.to_string()))),
            None => (
                WorkspaceConfig::default(),
                Some("The configuration directory is unavailable on this platform".into()),
            ),
        };
        let initial_path = config.active_path().map(Path::to_owned);
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Alias (optional)"));
        let workspace = cx.new(|cx| {
            path_input(
                window,
                cx,
                initial_path
                    .as_deref()
                    .filter(|_| config.workspaces.is_empty()),
                "Repository containing tasks/",
            )
        });
        let create_path =
            cx.new(|cx| path_input(window, cx, None, "Target directory for the new Workspace"));
        let name_sub = cx.subscribe(&name, |view, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                view.error = None;
                cx.notify();
            }
        });
        let workspace_sub =
            cx.subscribe_in(
                &workspace,
                window,
                |view, _, event, window, cx| match input_action(event) {
                    InputAction::ClearError => {
                        view.error = None;
                        cx.notify();
                    }
                    InputAction::Submit => view.confirm(window, cx),
                    InputAction::None => {}
                },
            );
        let create_path_sub = cx.subscribe_in(
            &create_path,
            window,
            |view, _, event, window, cx| match input_action(event) {
                InputAction::ClearError => {
                    view.error = None;
                    cx.notify();
                }
                InputAction::Submit => view.confirm(window, cx),
                InputAction::None => {}
            },
        );
        Self {
            mode,
            config,
            name,
            workspace,
            create_path,
            with_sample: true,
            config_path,
            error,
            _subscriptions: [name_sub, workspace_sub, create_path_sub],
        }
    }

    /// Persist list edits and optional new/active workspace path; `Err` keeps the dialog open.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let name_val = self.name.read(cx).value().to_string();
        let result = match self.mode {
            DialogMode::AddExisting => {
                let path_val = self.value(cx);
                save_workspace_config(
                    &self.config,
                    Some(&name_val),
                    &path_val,
                    self.config_path.as_deref(),
                )
            }
            DialogMode::CreateNew => {
                let target_val = self.create_value(cx);
                create_and_save_workspace(
                    &self.config,
                    Some(&name_val),
                    &target_val,
                    self.with_sample,
                    self.config_path.as_deref(),
                )
            }
        };
        match result {
            Ok(updated) => {
                self.config = updated;
                self.error = None;
                cx.notify();
                Ok(())
            }
            Err(error) => {
                self.error = Some(error.clone());
                cx.notify();
                Err(error)
            }
        }
    }

    fn add_typed_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name_val = self.name.read(cx).value().to_string();
        let path_val = self.value(cx);
        if path_val.trim().is_empty() {
            self.error = Some("Enter a Workspace repository path first.".into());
            cx.notify();
            return;
        }
        match apply_workspace_input(self.config.clone(), Some(&name_val), &path_val) {
            Ok(updated) => {
                self.config = updated;
                self.name
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.workspace
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.error = None;
                cx.notify();
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn select_entry(&mut self, name: String, cx: &mut Context<Self>) {
        if let Err(error) = self.config.set_active(&name) {
            self.error = Some(error.to_string());
        } else {
            self.error = None;
        }
        cx.notify();
    }

    fn remove_entry(&mut self, name: String, cx: &mut Context<Self>) {
        if let Err(error) = self.config.remove(&name) {
            self.error = Some(error.to_string());
        } else {
            self.error = None;
        }
        cx.notify();
    }

    fn confirm(&self, window: &mut Window, cx: &mut App) {
        let handle = match self.mode {
            DialogMode::AddExisting => self.workspace.focus_handle(cx),
            DialogMode::CreateNew => self.create_path.focus_handle(cx),
        };
        let window_handle = window.window_handle();
        // Defer so `Dialog`'s `on_ok` runs after `subscribe_in` releases `self`.
        cx.defer(move |cx| {
            let _ = window_handle.update(cx, |_, window, cx| {
                handle.dispatch_action(&Confirm { secondary: false }, window, cx);
            });
        });
    }

    fn value(&self, cx: &App) -> String {
        self.workspace.read(cx).value().to_string()
    }

    fn create_value(&self, cx: &App) -> String {
        self.create_path.read(cx).value().to_string()
    }

    pub fn focus_workspace(&self, window: &mut Window, cx: &mut App) {
        match self.mode {
            DialogMode::AddExisting => self.workspace.focus_handle(cx).focus(window, cx),
            DialogMode::CreateNew => self.create_path.focus_handle(cx).focus(window, cx),
        }
    }

    fn set_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let value = SharedString::from(path.to_string_lossy().into_owned());
        match self.mode {
            DialogMode::AddExisting => self
                .workspace
                .update(cx, |input, cx| input.set_value(value, window, cx)),
            DialogMode::CreateNew => self
                .create_path
                .update(cx, |input, cx| input.set_value(value, window, cx)),
        }
        self.error = None;
        cx.notify();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = match self.mode {
            DialogMode::AddExisting => "Choose the agent-workspace repository",
            DialogMode::CreateNew => "Choose a directory for the new Agent Workspace",
        };
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn_in(window, async move |dialog, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let [path] = paths.as_slice() else {
                return;
            };
            let _ = cx.update(|window, cx| {
                dialog.update(cx, |dialog, cx| dialog.set_path(path, window, cx))
            });
        })
        .detach();
    }

    fn workspace_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let active_name = self.config.active_workspace.as_deref();
        let entries: Vec<WorkspaceEntry> = self.config.list().to_vec();
        v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Configured Workspaces"),
            )
            .when(entries.is_empty(), |col| {
                col.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(theme.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("No workspaces configured yet. Add one below."),
                )
            })
            .when(!entries.is_empty(), |col| {
                col.child(
                    v_flex()
                        .max_h(gpui::px(200.))
                        .overflow_y_scrollbar()
                        .gap_1()
                        .children(entries.into_iter().map(|entry| {
                            let is_active = active_name == Some(entry.name.as_str());
                            let use_name = entry.name.clone();
                            let remove_name = entry.name.clone();
                            let row_id = SharedString::from(format!("ws-entry:{}", entry.name));
                            let use_id = SharedString::from(format!("ws-use:{}", entry.name));
                            let rm_id = SharedString::from(format!("ws-remove:{}", entry.name));
                            h_flex()
                                .id(row_id)
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .border_1()
                                .border_color(if is_active {
                                    theme.list_active_border
                                } else {
                                    theme.border
                                })
                                .bg(if is_active {
                                    theme.list_active
                                } else {
                                    theme.background
                                })
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(entry.name.clone()),
                                                )
                                                .when(is_active, |row| {
                                                    row.child(
                                                        div()
                                                            .px_2()
                                                            .rounded_full()
                                                            .bg(theme.primary.opacity(0.15))
                                                            .text_color(theme.primary)
                                                            .text_xs()
                                                            .child("Active"),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .text_ellipsis()
                                                .child(entry.path.display().to_string()),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .flex_none()
                                        .gap_1()
                                        .when(!is_active, |row| {
                                            row.child(
                                                Button::new(use_id)
                                                    .xsmall()
                                                    .outline()
                                                    .label("Use")
                                                    .on_click(cx.listener(
                                                        move |view, _, _, cx| {
                                                            view.select_entry(use_name.clone(), cx);
                                                        },
                                                    )),
                                            )
                                        })
                                        .child(
                                            Button::new(rm_id)
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Close)
                                                .accessibility_label(format!(
                                                    "Remove workspace {}",
                                                    entry.name
                                                ))
                                                .on_click(cx.listener(move |view, _, _, cx| {
                                                    view.remove_entry(remove_name.clone(), cx);
                                                })),
                                        ),
                                )
                        })),
                )
            })
    }

    fn field(&self, check: Check, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (icon, hint, color) = match check {
            Check::Found => (IconName::CircleCheck, "tasks/ found".into(), theme.success),
            Check::Missing(message) => (IconName::CircleX, message, theme.danger),
            Check::Unset => (
                IconName::Info,
                "Add a repository containing tasks/, or press Save & Reload to apply list changes."
                    .into(),
                theme.muted_foreground,
            ),
        };
        let can_add = matches!(Check::from_path(&self.value(cx)), Check::Found);
        v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Add Workspace"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(gpui::px(150.))
                            .child(Input::new(&self.name).cleanable(true)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .on_action(|action: &Enter, _, cx| {
                                // Submit once via `InputEvent::PressEnter` instead of also
                                // letting `Dialog`'s `enter -> Confirm` binding fire.
                                if should_handle_enter(action) {
                                    cx.stop_propagation();
                                } else {
                                    cx.propagate();
                                }
                            })
                            .child(Input::new(&self.workspace).cleanable(true)),
                    )
                    .child(
                        Button::new("browse")
                            .label("Browse…")
                            .on_click(cx.listener(|view, _, window, cx| view.browse(window, cx))),
                    )
                    .child(
                        Button::new("add-workspace")
                            .outline()
                            .disabled(!can_add)
                            .label("Add")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.add_typed_workspace(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(color)
                    .child(Icon::new(icon).xsmall())
                    .child(hint),
            )
    }

    fn create_field(&self, check: CreateCheck, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (icon, hint, color) = match check {
            CreateCheck::ReadyNew => (
                IconName::CircleCheck,
                "Directory will be created with the minimal Chinese Workspace skeleton.".into(),
                theme.success,
            ),
            CreateCheck::ReadyExisting => (
                IconName::Info,
                "Existing directory: missing skeleton files will be added without overwriting existing ones.".into(),
                theme.info,
            ),
            CreateCheck::Invalid(message) => (IconName::CircleX, message, theme.danger),
            CreateCheck::Unset => (
                IconName::Info,
                "Choose a target folder to initialize a new Agent Workspace and activate it."
                    .into(),
                theme.muted_foreground,
            ),
        };
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Create New Workspace"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(gpui::px(150.))
                            .child(Input::new(&self.name).cleanable(true)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .on_action(|action: &Enter, _, cx| {
                                // Submit once via `InputEvent::PressEnter` instead of also
                                // letting `Dialog`'s `enter -> Confirm` binding fire.
                                if should_handle_enter(action) {
                                    cx.stop_propagation();
                                } else {
                                    cx.propagate();
                                }
                            })
                            .child(Input::new(&self.create_path).cleanable(true)),
                    )
                    .child(
                        Button::new("create-browse")
                            .label("Browse…")
                            .on_click(cx.listener(|view, _, window, cx| view.browse(window, cx))),
                    ),
            )
            .child(
                Checkbox::new("create-with-sample")
                    .checked(self.with_sample)
                    .label("Create sample welcome task")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.with_sample = !view.with_sample;
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .gap_1()
                    .text_xs()
                    .text_color(color)
                    .child(Icon::new(icon).xsmall())
                    .child(hint),
            )
    }
}

impl Render for WorkspaceDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (valid, save_label) = match self.mode {
            DialogMode::AddExisting => (Check::from_path(&self.value(cx)).is_ok(), "Save & Reload"),
            DialogMode::CreateNew => (
                CreateCheck::from_path(&self.create_value(cx)).is_ok(),
                "Create & Open",
            ),
        };
        let env_override = Workspace::env_override();
        let mode_tabs = TabBar::new("workspace-dialog-mode")
            .underline()
            .small()
            .selected_index(self.mode.index())
            .children(DialogMode::ALL.map(|mode| Tab::new().label(mode.label())))
            .on_click(cx.listener(|view, index: &usize, window, cx| {
                let next = DialogMode::ALL[*index];
                if view.mode != next {
                    view.mode = next;
                    view.error = None;
                    view.focus_workspace(window, cx);
                    cx.notify();
                }
            }));
        v_flex()
            .gap_4()
            .when_some(env_override, |dialog, (var, path)| {
                dialog.child(
                    h_flex()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(theme.warning.opacity(0.15))
                        .text_xs()
                        .child(
                            Icon::new(IconName::TriangleAlert)
                                .small()
                                .text_color(theme.warning),
                        )
                        .child(format!(
                            "{var}={} is currently overriding the configured active workspace.",
                            path.display()
                        )),
                )
            })
            .child(mode_tabs)
            .when(self.mode == DialogMode::AddExisting, |dialog| {
                let check = Check::from_path(&self.value(cx));
                dialog
                    .child(self.workspace_list(cx))
                    .child(self.field(check, cx))
            })
            .when(self.mode == DialogMode::CreateNew, |dialog| {
                let check = CreateCheck::from_path(&self.create_value(cx));
                dialog.child(self.create_field(check, cx))
            })
            .when_some(self.error.clone(), |dialog, error| {
                dialog.child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .text_color(theme.danger)
                        .child(Icon::new(IconName::TriangleAlert).small())
                        .child(error),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "Saved to {}",
                                self.config_path.as_deref().map_or_else(
                                    || "?".to_string(),
                                    |path| path.display().to_string()
                                )
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("cancel")
                                    .label("Cancel")
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("save")
                                    .primary()
                                    .disabled(!valid)
                                    .label(save_label)
                                    .on_click(|_, window, cx| {
                                        window.dispatch_action(
                                            Box::new(Confirm { secondary: false }),
                                            cx,
                                        )
                                    }),
                            ),
                    ),
            )
    }
}

fn path_input(
    window: &mut Window,
    cx: &mut Context<InputState>,
    value: Option<&Path>,
    placeholder: &str,
) -> InputState {
    let state = InputState::new(window, cx).placeholder(placeholder.to_string());
    match value {
        Some(value) => state.default_value(value.to_string_lossy().into_owned()),
        None => state,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        absolute, apply_workspace_input, config_from, input_action, persist_active_workspace,
        save_workspace_config, should_handle_enter, Check, InputAction,
    };
    use awm_core::WorkspaceConfig;
    use gpui_component::input::{Enter, InputEvent};
    use std::fs;

    #[test]
    fn workspace_requires_a_repository_with_a_tasks_directory() {
        let fixture = tempfile::tempdir().unwrap();
        let repo = fixture.path().join("agent-workspace");
        fs::create_dir_all(repo.join("tasks")).unwrap();

        assert_eq!(Check::from_path(&repo.display().to_string()), Check::Found);
        assert_eq!(
            Check::from_path(&repo.join("tasks").display().to_string()),
            Check::Missing(format!(
                "No tasks/ directory in {}; choose the agent-workspace repository itself",
                repo.join("tasks").display()
            ))
        );
        assert_eq!(
            Check::from_path(&fixture.path().join("missing").display().to_string()),
            Check::Missing(format!(
                "Directory not found: {}",
                fixture.path().join("missing").display()
            ))
        );
        assert_eq!(Check::from_path("  "), Check::Unset);
    }

    #[test]
    fn valid_paths_become_an_absolute_config_and_missing_paths_an_error() {
        let fixture = tempfile::tempdir().unwrap();
        let repo = fixture.path().join("agent-workspace");
        fs::create_dir_all(repo.join("tasks")).unwrap();

        let config = config_from(&repo.display().to_string()).unwrap();
        assert_eq!(
            config.active_path(),
            absolute(&repo.display().to_string()).as_deref()
        );
        assert_eq!(config.active_workspace.as_deref(), Some("agent-workspace"));
        assert!(config.active_path().is_some_and(|path| path.is_absolute()));

        let error =
            config_from(&repo.join("tasks").display().to_string()).expect_err("expected an error");
        assert!(error.starts_with("No tasks/ directory"), "{error}");
    }

    #[test]
    fn enter_events_map_to_submit_unless_shift_is_held() {
        assert_eq!(input_action(&InputEvent::Change), InputAction::ClearError);
        assert_eq!(
            input_action(&InputEvent::PressEnter {
                secondary: false,
                shift: false,
            }),
            InputAction::Submit
        );
        assert_eq!(
            input_action(&InputEvent::PressEnter {
                secondary: true,
                shift: false,
            }),
            InputAction::Submit
        );
        assert_eq!(
            input_action(&InputEvent::PressEnter {
                secondary: false,
                shift: true,
            }),
            InputAction::None
        );
        assert_eq!(
            input_action(&InputEvent::PressEnter {
                secondary: true,
                shift: true,
            }),
            InputAction::None
        );
        assert_eq!(input_action(&InputEvent::Focus), InputAction::None);
        assert_eq!(input_action(&InputEvent::Blur), InputAction::None);

        assert!(should_handle_enter(&Enter {
            secondary: false,
            shift: false,
        }));
        assert!(should_handle_enter(&Enter {
            secondary: true,
            shift: false,
        }));
        assert!(!should_handle_enter(&Enter {
            secondary: false,
            shift: true,
        }));
    }

    #[test]
    fn submit_with_valid_path_saves_config_and_closes_dialog() {
        let fixture = tempfile::tempdir().unwrap();
        let repo = fixture.path().join("agent-workspace");
        let second = fixture.path().join("second-workspace");
        fs::create_dir_all(repo.join("tasks")).unwrap();
        fs::create_dir_all(second.join("tasks")).unwrap();
        let config_path = fixture.path().join("config.toml");

        assert_eq!(
            input_action(&InputEvent::PressEnter {
                secondary: false,
                shift: false,
            }),
            InputAction::Submit
        );
        let saved = save_workspace_config(
            &WorkspaceConfig::default(),
            Some("primary"),
            &repo.display().to_string(),
            Some(&config_path),
        )
        .expect("expected save to succeed");

        let loaded = WorkspaceConfig::load(&config_path).unwrap();
        assert_eq!(loaded.active_workspace.as_deref(), Some("primary"));
        assert_eq!(
            loaded.active_path(),
            absolute(&repo.display().to_string()).as_deref()
        );

        // Adding a second workspace via submit activates it while preserving the first.
        let updated = save_workspace_config(
            &saved,
            Some("secondary"),
            &second.display().to_string(),
            Some(&config_path),
        )
        .unwrap();
        assert_eq!(updated.list().len(), 2);
        assert_eq!(updated.active_workspace.as_deref(), Some("secondary"));

        // Switching back via persist_active_workspace persists cleanly.
        let switched = persist_active_workspace(Some(&config_path), "primary").unwrap();
        assert_eq!(switched.active_workspace.as_deref(), Some("primary"));
        assert_eq!(
            WorkspaceConfig::load(&config_path)
                .unwrap()
                .active_workspace
                .as_deref(),
            Some("primary")
        );

        // Blank path keeps the existing list and active selection intact.
        let kept = save_workspace_config(&switched, None, "   ", Some(&config_path)).unwrap();
        assert_eq!(kept.list().len(), 2);
        assert_eq!(kept.active_workspace.as_deref(), Some("primary"));
    }

    #[test]
    fn submit_with_invalid_path_returns_error_without_writing_config() {
        let fixture = tempfile::tempdir().unwrap();
        let valid_repo = fixture.path().join("agent-workspace");
        fs::create_dir_all(valid_repo.join("tasks")).unwrap();
        let config_path = fixture.path().join("config.toml");

        // Missing directory when no config file exists yet.
        let missing = fixture.path().join("does-not-exist");
        let err = save_workspace_config(
            &WorkspaceConfig::default(),
            None,
            &missing.display().to_string(),
            Some(&config_path),
        )
        .expect_err("expected missing directory error");
        assert_eq!(err, format!("Directory not found: {}", missing.display()));
        assert!(!config_path.exists());

        // Seed a valid config, then attempt to submit a directory without tasks/.
        let seeded = save_workspace_config(
            &WorkspaceConfig::default(),
            None,
            &valid_repo.display().to_string(),
            Some(&config_path),
        )
        .unwrap();
        let before = fs::read_to_string(&config_path).unwrap();

        let no_tasks = fixture.path().join("empty-dir");
        fs::create_dir_all(&no_tasks).unwrap();
        let err = save_workspace_config(
            &seeded,
            None,
            &no_tasks.display().to_string(),
            Some(&config_path),
        )
        .expect_err("expected missing tasks/ error");
        assert!(err.starts_with("No tasks/ directory"), "{err}");
        assert_eq!(fs::read_to_string(&config_path).unwrap(), before);

        // Unavailable config directory also keeps the dialog open with an error.
        let err = save_workspace_config(
            &WorkspaceConfig::default(),
            None,
            &valid_repo.display().to_string(),
            None,
        )
        .expect_err("expected unavailable config dir error");
        assert_eq!(
            err,
            "The configuration directory is unavailable on this platform"
        );
    }

    #[test]
    fn submitting_an_existing_workspace_path_activates_it_instead_of_duplicating() {
        let fixture = tempfile::tempdir().unwrap();
        let first = fixture.path().join("first");
        let second = fixture.path().join("second");
        fs::create_dir_all(first.join("tasks")).unwrap();
        fs::create_dir_all(second.join("tasks")).unwrap();

        let config = apply_workspace_input(
            WorkspaceConfig::default(),
            Some("one"),
            &first.display().to_string(),
        )
        .unwrap();
        let config =
            apply_workspace_input(config, Some("two"), &second.display().to_string()).unwrap();
        assert_eq!(config.active_workspace.as_deref(), Some("two"));

        let reactivated =
            apply_workspace_input(config, None, &first.display().to_string()).unwrap();
        assert_eq!(reactivated.list().len(), 2);
        assert_eq!(reactivated.active_workspace.as_deref(), Some("one"));
    }

    #[test]
    fn create_check_distinguishes_unset_new_existing_and_file() {
        let fixture = tempfile::tempdir().unwrap();
        let new_dir = fixture.path().join("new-ws");
        let existing_dir = fixture.path().join("existing-ws");
        let file = fixture.path().join("plain-file");
        fs::create_dir_all(&existing_dir).unwrap();
        fs::write(&file, "x").unwrap();

        assert_eq!(
            super::CreateCheck::from_path("   "),
            super::CreateCheck::Unset
        );
        assert!(!super::CreateCheck::Unset.is_ok());

        assert_eq!(
            super::CreateCheck::from_path(&new_dir.display().to_string()),
            super::CreateCheck::ReadyNew
        );
        assert!(super::CreateCheck::ReadyNew.is_ok());

        assert_eq!(
            super::CreateCheck::from_path(&existing_dir.display().to_string()),
            super::CreateCheck::ReadyExisting
        );
        assert!(super::CreateCheck::ReadyExisting.is_ok());

        let invalid = super::CreateCheck::from_path(&file.display().to_string());
        assert!(matches!(invalid, super::CreateCheck::Invalid(_)));
        assert!(!invalid.is_ok());
    }

    #[test]
    fn create_and_save_workspace_rejects_file_and_initializes_with_sample_toggle() {
        let fixture = tempfile::tempdir().unwrap();
        let config_path = fixture.path().join("config.toml");

        // Regular file is rejected without touching config.
        let file = fixture.path().join("not-a-dir");
        fs::write(&file, "hello").unwrap();
        let err = super::create_and_save_workspace(
            &WorkspaceConfig::default(),
            Some("bad"),
            &file.display().to_string(),
            true,
            Some(&config_path),
        )
        .unwrap_err();
        assert!(err.contains("not a directory"), "{err}");
        assert!(!config_path.exists());

        // Creating a new workspace with_sample=true initializes skeleton, sample task, and activates it.
        let ws_with_sample = fixture.path().join("ws-sample");
        let cfg = super::create_and_save_workspace(
            &WorkspaceConfig::default(),
            Some("sample"),
            &ws_with_sample.display().to_string(),
            true,
            Some(&config_path),
        )
        .unwrap();
        assert_eq!(cfg.active_workspace.as_deref(), Some("sample"));
        assert!(ws_with_sample.join("AGENTS.md").is_file());
        let sample_tasks = awm_core::scan_workspace(&awm_core::Workspace {
            trace_root: Some(ws_with_sample.join("tasks")),
            warnings: Vec::new(),
            tag_dictionary: None,
        });
        assert_eq!(sample_tasks.tasks.len(), 1);

        // Creating on an existing directory preserves custom files and honors with_sample=false.
        let ws_existing = fixture.path().join("ws-existing");
        fs::create_dir_all(&ws_existing).unwrap();
        fs::write(ws_existing.join("AGENTS.md"), "# Keep me\n").unwrap();
        let cfg2 = super::create_and_save_workspace(
            &cfg,
            Some("existing"),
            &ws_existing.display().to_string(),
            false,
            Some(&config_path),
        )
        .unwrap();
        assert_eq!(cfg2.list().len(), 2);
        assert_eq!(cfg2.active_workspace.as_deref(), Some("existing"));
        assert_eq!(
            fs::read_to_string(ws_existing.join("AGENTS.md")).unwrap(),
            "# Keep me\n"
        );
        let existing_tasks = awm_core::scan_workspace(&awm_core::Workspace {
            trace_root: Some(ws_existing.join("tasks")),
            warnings: Vec::new(),
            tag_dictionary: None,
        });
        assert!(existing_tasks.tasks.is_empty());

        // Re-running on an already registered path activates it without duplicating.
        let cfg3 = super::create_and_save_workspace(
            &cfg2,
            Some("ignored-alias"),
            &ws_with_sample.display().to_string(),
            false,
            Some(&config_path),
        )
        .unwrap();
        assert_eq!(cfg3.list().len(), 2);
        assert_eq!(cfg3.active_workspace.as_deref(), Some("sample"));
    }
}

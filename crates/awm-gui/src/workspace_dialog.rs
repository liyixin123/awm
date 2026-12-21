//! Dialog for choosing the Workspace repository that AWM loads on startup.

use std::path::{Path, PathBuf};

use awm_core::{Workspace, WorkspaceConfig};
use gpui::{
    div, prelude::FluentBuilder as _, App, AppContext as _, Context, Entity, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    Render, SharedString, Styled as _, Subscription, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    dialog::Confirm,
    h_flex,
    input::{Enter, Input, InputEvent, InputState},
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, WindowExt as _,
};

/// Result of checking a typed path against the filesystem.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Check {
    /// Nothing typed; discovery falls back to its own defaults.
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

/// Validate the workspace before saving its absolute path.
fn config_from(workspace: &str) -> Result<WorkspaceConfig, String> {
    if let Check::Missing(message) = Check::from_path(workspace) {
        return Err(message);
    }
    Ok(WorkspaceConfig {
        workspace: absolute(workspace),
    })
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

/// Validate the workspace path and persist it to `config_path`.
fn save_workspace_config(workspace: &str, config_path: Option<&Path>) -> Result<(), String> {
    let config = config_from(workspace)?;
    let path = config_path
        .ok_or_else(|| "The configuration directory is unavailable on this platform".to_string())?;
    config.save(path).map_err(|error| error.to_string())
}

fn absolute(value: &str) -> Option<PathBuf> {
    let value = value.trim();
    (!value.is_empty()).then(|| std::path::absolute(value).unwrap_or_else(|_| PathBuf::from(value)))
}

pub struct WorkspaceDialog {
    workspace: Entity<InputState>,
    config_path: Option<PathBuf>,
    error: Option<String>,
    _subscription: Subscription,
}

impl WorkspaceDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let workspace = cx.new(|cx| {
            path_input(
                window,
                cx,
                config.workspace.as_deref(),
                "Repository containing tasks/",
            )
        });
        let subscription =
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
        Self {
            workspace,
            config_path,
            error,
            _subscription: subscription,
        }
    }

    /// Write the typed path to AWM's configuration file; `Err` explains why nothing was saved.
    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let result = save_workspace_config(&self.value(cx), self.config_path.as_deref());
        self.error = result.as_ref().err().cloned();
        cx.notify();
        result
    }

    fn confirm(&self, window: &mut Window, cx: &mut App) {
        let handle = self.workspace.focus_handle(cx);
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

    pub fn focus_workspace(&self, window: &mut Window, cx: &mut App) {
        self.workspace.focus_handle(cx).focus(window, cx);
    }

    fn set_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let value = SharedString::from(path.to_string_lossy().into_owned());
        self.workspace
            .update(cx, |input, cx| input.set_value(value, window, cx));
        self.error = None;
        cx.notify();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the agent-workspace repository".into()),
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

    fn field(&self, check: Check, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (icon, hint, color) = match check {
            Check::Found => (IconName::CircleCheck, "tasks/ found".into(), theme.success),
            Check::Missing(message) => (IconName::CircleX, message, theme.danger),
            Check::Unset => (
                IconName::Info,
                "Choose the repository containing tasks/.".into(),
                theme.muted_foreground,
            ),
        };
        v_flex()
            .gap_1()
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Workspace repository"),
            )
            .child(
                h_flex()
                    .gap_2()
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
}

impl Render for WorkspaceDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let check = Check::from_path(&self.value(cx));
        let valid = check.is_ok();
        v_flex()
            .gap_4()
            .child(self.field(check, cx))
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
                                    .label("Save & Reload")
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
        absolute, config_from, input_action, save_workspace_config, should_handle_enter, Check,
        InputAction,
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
            config,
            WorkspaceConfig {
                workspace: absolute(&repo.display().to_string()),
            }
        );
        assert!(config
            .workspace
            .as_deref()
            .is_some_and(|path| path.is_absolute()));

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
        fs::create_dir_all(repo.join("tasks")).unwrap();
        let config_path = fixture.path().join("config.toml");

        assert_eq!(
            input_action(&InputEvent::PressEnter {
                secondary: false,
                shift: false,
            }),
            InputAction::Submit
        );
        let result = save_workspace_config(&repo.display().to_string(), Some(&config_path));
        assert!(result.is_ok(), "expected save to succeed: {result:?}");

        let saved = WorkspaceConfig::load(&config_path).unwrap();
        assert_eq!(saved.workspace, absolute(&repo.display().to_string()));

        // Blank path clears the configured workspace so discovery uses defaults.
        assert!(save_workspace_config("   ", Some(&config_path)).is_ok());
        assert_eq!(WorkspaceConfig::load(&config_path).unwrap().workspace, None);
    }

    #[test]
    fn submit_with_invalid_path_returns_error_without_writing_config() {
        let fixture = tempfile::tempdir().unwrap();
        let valid_repo = fixture.path().join("agent-workspace");
        fs::create_dir_all(valid_repo.join("tasks")).unwrap();
        let config_path = fixture.path().join("config.toml");

        // Missing directory when no config file exists yet.
        let missing = fixture.path().join("does-not-exist");
        let err = save_workspace_config(&missing.display().to_string(), Some(&config_path))
            .expect_err("expected missing directory error");
        assert_eq!(err, format!("Directory not found: {}", missing.display()));
        assert!(!config_path.exists());

        // Seed a valid config, then attempt to submit a directory without tasks/.
        save_workspace_config(&valid_repo.display().to_string(), Some(&config_path)).unwrap();
        let before = fs::read_to_string(&config_path).unwrap();

        let no_tasks = fixture.path().join("empty-dir");
        fs::create_dir_all(&no_tasks).unwrap();
        let err = save_workspace_config(&no_tasks.display().to_string(), Some(&config_path))
            .expect_err("expected missing tasks/ error");
        assert!(err.starts_with("No tasks/ directory"), "{err}");
        assert_eq!(fs::read_to_string(&config_path).unwrap(), before);

        // Unavailable config directory also keeps the dialog open with an error.
        let err = save_workspace_config(&valid_repo.display().to_string(), None)
            .expect_err("expected unavailable config dir error");
        assert_eq!(
            err,
            "The configuration directory is unavailable on this platform"
        );
    }
}

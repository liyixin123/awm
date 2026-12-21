use awm_core::TaskSummary;
use gpui::{
    div, px, AnyElement, AppContext as _, Context, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Textarea, TextareaState},
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};

use super::DetailView;
use crate::preview::PreviewContent;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum BodyEditMode {
    #[default]
    Idle,
    Editing,
    Saving,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct BodyEditState {
    pub(crate) mode: BodyEditMode,
    pub(crate) task_id: Option<String>,
    pub(crate) draft: String,
    pub(crate) error: Option<String>,
}

impl BodyEditState {
    pub(crate) fn is_editing(&self) -> bool {
        matches!(self.mode, BodyEditMode::Editing | BodyEditMode::Saving)
    }

    pub(crate) fn is_saving(&self) -> bool {
        self.mode == BodyEditMode::Saving
    }

    pub(crate) fn is_for_task(&self, task_id: &str) -> bool {
        self.task_id.as_deref() == Some(task_id)
    }

    pub(crate) fn begin(&mut self, task_id: &str, body: String) {
        self.mode = BodyEditMode::Editing;
        self.task_id = Some(task_id.to_owned());
        self.draft = body;
        self.error = None;
    }

    pub(crate) fn cancel(&mut self) {
        self.mode = BodyEditMode::Idle;
        self.task_id = None;
        self.draft.clear();
        self.error = None;
    }

    pub(crate) fn set_error(&mut self, error: String) {
        self.error = Some(error);
    }

    pub(crate) fn begin_save(&mut self, draft: String) -> bool {
        if self.mode != BodyEditMode::Editing {
            return false;
        }
        self.mode = BodyEditMode::Saving;
        self.draft = draft;
        self.error = None;
        true
    }

    pub(crate) fn revert_save_failed(&mut self, error: String) {
        if self.mode == BodyEditMode::Saving {
            self.mode = BodyEditMode::Editing;
            self.error = Some(error);
        }
    }

    pub(crate) fn finish_save(&mut self, task_id: &str, error: Option<String>) {
        if !self.is_for_task(task_id) {
            return;
        }
        match error {
            None => self.cancel(),
            Some(message) => {
                self.mode = BodyEditMode::Editing;
                self.error = Some(message);
            }
        }
    }
}

pub(super) struct BodyEditor {
    input: Entity<TextareaState>,
    state: BodyEditState,
}

impl BodyEditor {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DetailView>) -> Self {
        let input = cx.new(|cx| TextareaState::new(window, cx));
        Self {
            input,
            state: BodyEditState::default(),
        }
    }

    pub(super) fn is_editing(&self) -> bool {
        self.state.is_editing()
    }

    pub(super) fn cancel(&mut self) {
        self.state.cancel();
    }
}

/// Extract the editable body text from raw `README.md` contents.
///
/// - Closed YAML frontmatter is stripped while keeping everything after the
///   closing delimiter line intact (normalized to LF for editing).
/// - Absent frontmatter returns the BOM-stripped contents normalized to LF.
/// - Unclosed frontmatter returns an error so the user cannot accidentally
///   overwrite a broken header.
pub(crate) fn extract_editable_body(raw_readme: &str) -> Result<String, &'static str> {
    let text = raw_readme.trim_start_matches('\u{feff}');
    if let Some(first_end) = text.find('\n') {
        if text[..first_end].trim() == "---" {
            let mut offset = first_end + 1;
            let mut has_key_value = false;
            for raw_line in text[offset..].split_inclusive('\n') {
                let trimmed = raw_line.trim();
                offset += raw_line.len();
                if matches!(trimmed, "---" | "...") {
                    if has_key_value {
                        return Ok(text[offset..].replace("\r\n", "\n"));
                    }
                    // Leading horizontal rule without YAML key/value pairs: treat as plain body.
                    return Ok(text.replace("\r\n", "\n"));
                }
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let is_indented = raw_line.starts_with([' ', '\t']);
                if is_indented || trimmed.starts_with("- ") || trimmed == "-" {
                    continue;
                }
                let Some((key, _)) = trimmed.split_once(':') else {
                    return Ok(text.replace("\r\n", "\n"));
                };
                if key.trim().is_empty() {
                    return Ok(text.replace("\r\n", "\n"));
                }
                has_key_value = true;
            }
            if has_key_value {
                return Err("README.md has unclosed YAML frontmatter and cannot be edited safely.");
            }
        }
    }
    Ok(text.replace("\r\n", "\n"))
}

impl DetailView {
    pub(crate) fn is_editing_body(&self) -> bool {
        self.body_editor.is_editing()
    }

    pub(crate) fn finish_body_edit(
        &mut self,
        task_id: &str,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.body_editor.state.finish_save(task_id, error);
        cx.notify();
    }

    pub(super) fn begin_body_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.task.as_ref() else {
            return;
        };
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        if snapshot.overview.truncated {
            self.body_editor
                .state
                .set_error("README.md is too large to edit inline.".into());
            cx.notify();
            return;
        }
        let PreviewContent::Markdown(raw) = &snapshot.overview.content else {
            return;
        };
        let body = match extract_editable_body(raw) {
            Ok(body) => body,
            Err(message) => {
                self.body_editor.state.set_error(message.into());
                cx.notify();
                return;
            }
        };
        let task_id = task.id.clone();
        self.body_editor
            .input
            .update(cx, |input, cx| input.set_value(body.clone(), window, cx));
        self.body_editor.state.begin(&task_id, body);
        self.body_editor.input.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn save_body_edit(&mut self, cx: &mut Context<Self>) {
        let Some(task_id) = self.task.as_ref().map(|task| task.id.clone()) else {
            return;
        };
        if !self.body_editor.state.is_for_task(&task_id) {
            return;
        }
        let draft = self.body_editor.input.read(cx).value().to_string();
        if !self.body_editor.state.begin_save(draft.clone()) {
            return;
        }
        let started = self
            .workspace
            .update(cx, |workspace, cx| {
                workspace.edit_task_body(&task_id, draft, cx)
            })
            .unwrap_or(false);
        if !started {
            self.body_editor
                .state
                .revert_save_failed("Another edit or reload is in progress; try again.".into());
        }
        cx.notify();
    }

    pub(super) fn body_edit_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let snapshot = self.snapshot.as_ref()?;
        if !matches!(snapshot.overview.content, PreviewContent::Markdown(_)) {
            return None;
        }
        let can_edit = self
            .workspace
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).can_edit_task());
        let disabled = !can_edit || snapshot.overview.truncated;
        Some(
            Button::new("edit-task-body")
                .small()
                .outline()
                .label("Edit")
                .disabled(disabled)
                .tooltip(if snapshot.overview.truncated {
                    "README.md exceeds 1 MB and cannot be edited inline"
                } else {
                    "Edit README body (YAML frontmatter is preserved)"
                })
                .on_click(cx.listener(|detail, _, window, cx| detail.begin_body_edit(window, cx)))
                .into_any_element(),
        )
    }

    pub(super) fn body_error_banner(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let error = self.body_editor.state.error.clone()?;
        let theme = cx.theme();
        Some(
            div()
                .id("body-edit-error")
                .role(Role::Status)
                .aria_label(error.clone())
                .px_3()
                .py_2()
                .rounded_md()
                .bg(theme.danger.opacity(0.14))
                .text_xs()
                .text_color(theme.danger)
                .child(error)
                .into_any_element(),
        )
    }

    pub(super) fn body_editor_panel(&self, _task: &TaskSummary, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let is_saving = self.body_editor.state.is_saving();
        let can_edit = self
            .workspace
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).can_edit_task());
        v_flex()
            .id("task-body-editor")
            .w_full()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Editing README.md"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("cancel-task-body")
                                    .small()
                                    .ghost()
                                    .label("Cancel")
                                    .disabled(is_saving)
                                    .on_click(cx.listener(|detail, _, _, cx| {
                                        detail.body_editor.cancel();
                                        let _ = detail.workspace.update(cx, |workspace, cx| {
                                            workspace.flush_queued_refresh(cx);
                                        });
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("save-task-body")
                                    .small()
                                    .primary()
                                    .label(if is_saving { "Saving…" } else { "Save" })
                                    .disabled(is_saving || !can_edit)
                                    .on_click(cx.listener(|detail, _, _, cx| {
                                        detail.save_body_edit(cx);
                                    })),
                            ),
                    ),
            )
            .children(self.body_error_banner(cx))
            .child(
                Textarea::new(&self.body_editor.input)
                    .h(px(360.))
                    .w_full()
                    .disabled(is_saving)
                    .accessibility_id("task-body-textarea")
                    .aria_label("README body"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        "YAML frontmatter (status, tags, updated_at) and original line endings are preserved automatically.",
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_editable_body_strips_closed_frontmatter_and_bom_and_rejects_unclosed() {
        let with_fm =
            "\u{feff}---\r\nstatus: pending\r\ntags: [awm]\r\n---\r\n\r\n# Title\r\n\r\nBody\r\n";
        assert_eq!(
            extract_editable_body(with_fm),
            Ok("\n# Title\n\nBody\n".to_string())
        );

        let with_dots = "---\nstatus: completed\n...\n# Title\n";
        assert_eq!(
            extract_editable_body(with_dots),
            Ok("# Title\n".to_string())
        );

        let plain = "\u{feff}# Plain\r\nLine\r\n";
        assert_eq!(
            extract_editable_body(plain),
            Ok("# Plain\nLine\n".to_string())
        );

        let rule_only = "---\nJust a paragraph\n---\nMore\n";
        assert_eq!(extract_editable_body(rule_only), Ok(rule_only.to_string()));

        let unclosed = "---\ndate: 2026-11-20\nstatus: pending\n\n# Broken\n";
        assert!(extract_editable_body(unclosed).is_err());
    }

    #[test]
    fn body_edit_state_transitions_preserve_draft_on_failure_and_prevent_double_save() {
        let mut state = BodyEditState::default();
        assert!(!state.is_editing());
        assert!(!state.begin_save("ignored".into()));

        state.begin("trace:2026-11-20/demo", "# Old\n".into());
        assert!(state.is_editing());
        assert!(!state.is_saving());
        assert!(state.is_for_task("trace:2026-11-20/demo"));

        // Enter saving; duplicate begin_save must be rejected.
        assert!(state.begin_save("# Updated Draft\n".into()));
        assert!(state.is_saving());
        assert!(!state.begin_save("# Duplicate\n".into()));

        // Failure reverts to Editing while preserving the user's draft and recording error.
        state.finish_save("trace:2026-11-20/demo", Some("disk full".into()));
        assert_eq!(state.mode, BodyEditMode::Editing);
        assert_eq!(state.draft, "# Updated Draft\n");
        assert_eq!(state.error.as_deref(), Some("disk full"));

        // Stale finish_save for another task is ignored.
        state.finish_save("trace:2026-11-20/other", None);
        assert!(state.is_editing());
        assert_eq!(state.draft, "# Updated Draft\n");

        // Retry and succeed -> resets to Idle.
        assert!(state.begin_save("# Updated Draft v2\n".into()));
        state.finish_save("trace:2026-11-20/demo", None);
        assert_eq!(state.mode, BodyEditMode::Idle);
        assert!(state.task_id.is_none());
        assert!(state.draft.is_empty());
        assert!(state.error.is_none());
    }
}

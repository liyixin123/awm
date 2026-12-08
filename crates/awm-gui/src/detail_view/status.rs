use awm_core::{TaskStatus, TaskSummary};
use gpui::{prelude::FluentBuilder as _, Context, IntoElement, ParentElement as _, Styled as _};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    Disableable as _, Sizable as _,
};

use super::DetailView;
use crate::workspace_view::{dropdown, status_label};

impl DetailView {
    pub(super) fn status_editor(&self, task: &TaskSummary, cx: &Context<Self>) -> impl IntoElement {
        let can_edit = self
            .workspace
            .upgrade()
            .is_some_and(|workspace| workspace.read(cx).can_edit_task());
        let task_id = task.id.clone();
        let menu_task_id = task_id.clone();
        let selection = self.status_draft.as_ref().unwrap_or(&task.status).clone();
        let label = self
            .status_draft
            .as_ref()
            .map_or("Change status", status_label);
        let view = cx.weak_entity();
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(
                dropdown("task-status-choice", label)
                    .accessibility_label(label)
                    .disabled(!can_edit)
                    .dropdown_menu(move |mut menu, _, _| {
                        for status in [
                            TaskStatus::Pending,
                            TaskStatus::InProgress,
                            TaskStatus::Blocked,
                            TaskStatus::Completed,
                            TaskStatus::Archived,
                        ] {
                            let view = view.clone();
                            let task_id = menu_task_id.clone();
                            menu = menu.item(
                                PopupMenuItem::new(status_label(&status))
                                    .checked(status == selection)
                                    .on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |view, cx| {
                                            if view.is_showing_task(&task_id) {
                                                view.status_draft = Some(status.clone());
                                                cx.notify();
                                            }
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .when_some(self.status_draft.as_ref(), |row, draft| {
                let draft = draft.clone();
                row.child(
                    Button::new("save-task-status")
                        .small()
                        .primary()
                        .label("Save status")
                        .disabled(!can_edit)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if view.is_showing_task(&task_id) {
                                let started = view.workspace.update(cx, |workspace, cx| {
                                    workspace.edit_task_status(&task_id, draft.clone(), cx)
                                });
                                if started.is_ok_and(|started| started) {
                                    cx.notify();
                                }
                            }
                        })),
                )
                .child(
                    Button::new("cancel-task-status")
                        .small()
                        .ghost()
                        .label("Cancel")
                        .disabled(!can_edit)
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.status_draft = None;
                            cx.notify();
                        })),
                )
            })
    }

    fn is_showing_task(&self, task_id: &str) -> bool {
        self.task.as_ref().is_some_and(|task| task.id == task_id)
    }

    pub(crate) fn finish_status_edit(
        &mut self,
        task_id: &str,
        saved: bool,
        cx: &mut Context<Self>,
    ) {
        if saved && self.is_showing_task(task_id) {
            self.status_draft = None;
        }
        cx.notify();
    }
}

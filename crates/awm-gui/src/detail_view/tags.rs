use awm_core::{TagEditOp, TagGroupStats, TaskSummary};
use gpui::{
    div, prelude::FluentBuilder as _, px, AnyElement, App, AppContext as _, Context, Entity,
    Focusable as _, InteractiveElement as _, IntoElement as _, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    popover::Popover,
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};

use super::DetailView;
use crate::{
    shell::tag_eq,
    tag_ui::{grouped_tag_list, tag_color, tag_dot, tag_matches_query, tag_palette},
    workspace_view::WorkspaceView,
};

pub(super) struct TagEditor {
    workspace: WeakEntity<WorkspaceView>,
    input: Entity<InputState>,
    open: bool,
    error: Option<String>,
    _input_events: Subscription,
}

impl TagEditor {
    pub(super) fn new(
        workspace: WeakEntity<WorkspaceView>,
        window: &mut Window,
        cx: &mut Context<DetailView>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索或输入标签"));
        let input_events = cx.subscribe(&input, |detail, input, event, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } if detail.tag_editor.open => {
                let value = input.read(cx).value();
                detail.add_entered_tag(&value, cx);
            }
            _ => {}
        });
        Self {
            workspace,
            input,
            open: false,
            error: None,
            _input_events: input_events,
        }
    }

    pub(super) fn close(&mut self) {
        self.open = false;
    }

    pub(super) fn reset(&mut self) {
        self.close();
        self.error = None;
    }
}

impl DetailView {
    fn add_entered_tag(&mut self, value: &str, cx: &mut Context<Self>) {
        let Some(task) = self.task.as_ref() else {
            return;
        };
        let Some(workspace) = self.tag_editor.workspace.upgrade() else {
            return;
        };
        if let Some(candidate) = entered_tag(value, &task.tags, workspace.read(cx).tag_catalog()) {
            self.submit_tag_edit(TagEditOp::Add(vec![candidate.name.into()]), cx);
        }
    }

    fn submit_tag_edit(&mut self, op: TagEditOp, cx: &mut Context<Self>) {
        let Some(task) = &self.task else {
            return;
        };
        let started = self.tag_editor.workspace.update(cx, |workspace, cx| {
            workspace.edit_task_tags(&task.id, op, cx)
        });
        if started.is_ok_and(|started| started) {
            self.tag_editor.reset();
            cx.notify();
        }
    }

    pub(crate) fn finish_tag_edit(
        &mut self,
        task_id: &str,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.task.as_ref().is_some_and(|task| task.id == task_id) {
            self.tag_editor.error = error;
        }
        cx.notify();
    }

    pub(super) fn editable_tags(
        &self,
        task: &TaskSummary,
        cx: &Context<Self>,
    ) -> impl gpui::IntoElement {
        let workspace = self.tag_editor.workspace.upgrade();
        let view = workspace.as_ref().map(|workspace| workspace.read(cx));
        let dictionary = view
            .and_then(WorkspaceView::tag_workspace)
            .and_then(|workspace| workspace.tag_dictionary.as_ref());
        let can_edit = view.is_some_and(WorkspaceView::can_edit_task);
        v_flex()
            .gap_1()
            .child(
                v_flex()
                    .id("detail-tag-list")
                    .max_h(px(96.))
                    .overflow_y_scrollbar()
                    .pr_2()
                    .child(
                        h_flex()
                            .flex_none()
                            .flex_wrap()
                            .gap_1()
                            .children(task.tags.iter().map(|tag| {
                                let (background, foreground) =
                                    tag_palette(tag_color(dictionary, tag), cx);
                                let name = tag.clone();
                                h_flex()
                                    .gap_1()
                                    .max_w_full()
                                    .pl_2()
                                    .rounded_full()
                                    .bg(background)
                                    .text_color(foreground)
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_xs()
                                            .text_ellipsis()
                                            .child(name.clone()),
                                    )
                                    .child(
                                        Button::new(format!("remove-tag:{name}"))
                                            .ghost()
                                            .xsmall()
                                            .rounded(px(10.))
                                            .disabled(!can_edit)
                                            .text_color(foreground)
                                            .label("×")
                                            .accessibility_label(format!("移除标签 {name}"))
                                            .tooltip(format!("移除标签 {name}"))
                                            .on_click(cx.listener(move |detail, _, _, cx| {
                                                detail.submit_tag_edit(
                                                    TagEditOp::Remove(vec![name.clone()]),
                                                    cx,
                                                );
                                            })),
                                    )
                            }))
                            .child(self.add_tag_popover(can_edit, cx)),
                    ),
            )
            .when_some(self.tag_editor.error.clone(), |header, error| {
                let message = format!("标签保存失败。{error}");
                header.child(
                    div()
                        .id("tag-edit-error")
                        .role(Role::Status)
                        .aria_label(message.clone())
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .bg(cx.theme().warning.opacity(0.13))
                        .child(message),
                )
            })
    }

    fn add_tag_popover(&self, can_edit: bool, cx: &Context<Self>) -> Popover {
        let detail = cx.weak_entity();
        let open_detail = detail.clone();
        let input = self.tag_editor.input.clone();
        Popover::new("add-tag")
            .open(self.tag_editor.open && can_edit)
            .track_focus(&input.read(cx).focus_handle(cx))
            .trigger(
                Button::new("add-tag-trigger")
                    .xsmall()
                    .outline()
                    .label("+ 添加标签")
                    .disabled(!can_edit),
            )
            .on_open_change(move |open, window, cx| {
                let _ = open_detail.update(cx, |detail, cx| {
                    let can_edit = detail
                        .tag_editor
                        .workspace
                        .upgrade()
                        .is_some_and(|workspace| workspace.read(cx).can_edit_task());
                    detail.tag_editor.open = *open && can_edit;
                    if detail.tag_editor.open {
                        input.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                detail.upgrade().map_or_else(
                    || div().into_any_element(),
                    |entity| entity.read(cx).tag_editor_content(detail.clone(), cx),
                )
            })
    }

    fn tag_editor_content(&self, detail: WeakEntity<Self>, cx: &App) -> AnyElement {
        let Some(task) = &self.task else {
            return div().into_any_element();
        };
        let workspace = self.tag_editor.workspace.upgrade();
        let catalog = workspace
            .as_ref()
            .map_or(&[][..], |workspace| workspace.read(cx).tag_catalog());
        let value = self.tag_editor.input.read(cx).value();
        let query = value.trim().to_lowercase();
        let candidate = entered_tag(&value, &task.tags, catalog);
        let groups = catalog.iter().map(|group| {
            let rows = group
                .tags
                .iter()
                .filter(|tag| tag_matches_query(&tag.tag, &query) && !has_tag(&task.tags, &tag.tag))
                .map(|tag| add_tag_option(&tag.tag, group.color, detail.clone(), cx))
                .collect();
            (group.label.clone(), rows)
        });
        v_flex()
            .w(px(300.))
            .gap_2()
            .child(
                Input::new(&self.tag_editor.input)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search)),
            )
            .when_some(
                candidate.filter(|candidate| !candidate.known),
                |panel, candidate| {
                    let name = candidate.name.to_owned();
                    let detail = detail.clone();
                    panel.child(
                        Button::new("create-tag")
                            .small()
                            .primary()
                            .w_full()
                            .label(format!("创建并添加 {}", name.trim()))
                            .on_click(move |_, _, cx| {
                                let _ = detail.update(cx, |detail, cx| {
                                    detail.submit_tag_edit(TagEditOp::Add(vec![name.clone()]), cx);
                                });
                            }),
                    )
                },
            )
            .child(grouped_tag_list(
                "add-tag-list",
                200.,
                groups,
                "没有可添加的匹配标签",
                cx,
            ))
            .into_any_element()
    }
}

fn add_tag_option(
    name: &str,
    color: Option<awm_core::TagColor>,
    detail: WeakEntity<DetailView>,
    cx: &App,
) -> AnyElement {
    let name = name.to_owned();
    Button::new(format!("add-tag-option:{name}"))
        .small()
        .ghost()
        .w_full()
        .accessibility_label(name.clone())
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .child(tag_dot(color, cx))
                .child(div().min_w_0().text_ellipsis().child(name.clone())),
        )
        .on_click(move |_, _, cx| {
            let _ = detail.update(cx, |detail, cx| {
                detail.submit_tag_edit(TagEditOp::Add(vec![name.clone()]), cx);
            });
        })
        .into_any_element()
}

struct EnteredTag<'a> {
    name: &'a str,
    known: bool,
}

fn entered_tag<'a>(
    value: &'a str,
    task_tags: &[String],
    catalog: &'a [TagGroupStats],
) -> Option<EnteredTag<'a>> {
    let query = value.trim();
    if query.is_empty() || has_tag(task_tags, query) {
        return None;
    }
    let known = catalog
        .iter()
        .flat_map(|group| &group.tags)
        .find(|tag| tag_eq(&tag.tag, query));
    Some(match known {
        Some(tag) => EnteredTag {
            name: &tag.tag,
            known: true,
        },
        None => EnteredTag {
            name: value,
            known: false,
        },
    })
}

fn has_tag(tags: &[String], name: &str) -> bool {
    tags.iter().any(|tag| tag_eq(tag, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use awm_core::{TagColor, TagStat, TaskStatusCounts};

    #[test]
    fn editor_resolves_exact_suggestions_and_accepts_free_tags_without_duplicates() {
        let catalog = [TagGroupStats {
            group_id: Some("project".into()),
            label: "所属项目".into(),
            color: Some(TagColor::Emerald),
            task_count: 0,
            tags: vec![TagStat {
                tag: "AWM".into(),
                group_id: Some("project".into()),
                count: 0,
                by_status: TaskStatusCounts::default(),
            }],
        }];
        let task_tags = ["Review".into()];
        assert!(entered_tag("  REVIEW ", &task_tags, &catalog).is_none());
        assert!(entered_tag("  ", &task_tags, &catalog).is_none());

        let candidate = entered_tag(" awm ", &task_tags, &catalog).unwrap();
        assert!(candidate.known);
        assert_eq!(candidate.name, "AWM");
        assert!(tag_matches_query(candidate.name, "aw"));
        let free = entered_tag(" 新标签 ", &task_tags, &catalog).unwrap();
        assert!(!free.known);
        assert_eq!(free.name, " 新标签 ");
        assert_eq!(entered_tag("其他", &task_tags, &[]).unwrap().name, "其他");
    }
}

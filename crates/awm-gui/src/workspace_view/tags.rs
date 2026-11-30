use awm_core::{
    workspace_stats, StatsResult, TagColor, TagEditOp, TagGroupStats, TagMatchMode, TaskStatus,
    TaskStatusCounts, Workspace,
};
use gpui::{
    div, prelude::FluentBuilder as _, px, relative, Anchor, AnyElement, App, AppContext as _,
    Context, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    popover::Popover,
    radio::{Radio, RadioGroup},
    scroll::ScrollableElement as _,
    v_flex, ActiveTheme as _, Icon, IconName, Sizable as _,
};

use super::{dropdown, edit_tags_and_rescan, format_bytes, status_label, WorkspaceView};
use crate::{
    shell::tag_eq,
    tag_ui::{
        group_heading, grouped_tag_list, tag_color, tag_dot, tag_matches_query, tag_palette,
        tag_trigger_label, FilterTagCounts,
    },
};

pub(super) struct TagPanels {
    search: Entity<InputState>,
    filter_open: bool,
    stats_open: bool,
    filter_counts: Option<FilterTagCounts>,
    stats: Option<StatsResult>,
    load_task: Option<Task<()>>,
    _search_change: Subscription,
}

impl TagPanels {
    pub(super) fn new(window: &mut Window, cx: &mut Context<WorkspaceView>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索标签"));
        let search_change = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            search,
            filter_open: false,
            stats_open: false,
            filter_counts: None,
            stats: None,
            load_task: None,
            _search_change: search_change,
        }
    }
}

impl WorkspaceView {
    pub(crate) fn tag_workspace(&self) -> Option<&Workspace> {
        self.workspace.as_deref()
    }

    pub(crate) fn tag_catalog(&self) -> &[TagGroupStats] {
        &self.tag_catalog
    }

    pub(crate) fn can_edit_tags(&self) -> bool {
        self.workspace.is_some() && !self.loading && !self.editing_tags
    }

    pub(crate) fn edit_task_tags(
        &mut self,
        task_id: &str,
        op: TagEditOp,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_edit_tags() {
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
        self.editing_tags = true;
        let edit = cx.background_executor().spawn(async move {
            let (snapshot, error) = edit_tags_and_rescan(workspace, &task, op);
            (task.id, snapshot, error)
        });
        cx.spawn(async move |view, cx| {
            let (task_id, snapshot, error) = edit.await;
            let _ = view.update(cx, |view, cx| {
                view.editing_tags = false;
                if let Some(snapshot) = snapshot {
                    view.publish_snapshot(snapshot, cx);
                }
                view.detail
                    .update(cx, |detail, cx| detail.finish_tag_edit(&task_id, error, cx));
                if std::mem::take(&mut view.refresh_queued) {
                    view.refresh(false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        true
    }

    pub(super) fn refresh_tag_stats(&mut self, cx: &mut Context<Self>) {
        self.tags.load_task = None;
        self.tags.filter_counts = None;
        self.tags.stats = None;
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        let baseline = self
            .tags
            .filter_open
            .then(|| self.shell.tag_baseline_tasks().cloned().collect::<Vec<_>>());
        let visible = self
            .tags
            .stats_open
            .then(|| self.shell.visible_tasks().cloned().collect::<Vec<_>>());
        if baseline.is_none() && visible.is_none() {
            return;
        }
        let stats = cx.background_executor().spawn(async move {
            (
                baseline.map(|tasks| {
                    FilterTagCounts::from_stats(workspace_stats(&workspace, &tasks).stats)
                }),
                visible.map(|tasks| workspace_stats(&workspace, &tasks)),
            )
        });
        self.tags.load_task = Some(cx.spawn(async move |view, cx| {
            let (counts, stats) = stats.await;
            let _ = view.update(cx, |view, cx| {
                view.tags.filter_counts = counts;
                view.tags.stats = stats;
                cx.notify();
            });
        }));
    }

    fn after_tag_filter_change(&mut self, cx: &mut Context<Self>) {
        if self.tags.stats_open {
            self.refresh_tag_stats(cx);
        }
        self.sync_filtered_tasks(cx);
    }

    pub(super) fn tag_filter(&self, cx: &Context<Self>) -> Popover {
        let view = cx.weak_entity();
        let open_view = view.clone();
        let search = self.tags.search.clone();
        Popover::new("tag-filter")
            .open(self.tags.filter_open)
            .track_focus(&search.read(cx).focus_handle(cx))
            .trigger(
                dropdown("tag-filter-trigger", tag_trigger_label(self.shell.filter()))
                    .max_w(px(160.)),
            )
            .on_open_change(move |open, window, cx| {
                if *open {
                    search.update(cx, |input, cx| input.set_value("", window, cx));
                }
                let _ = open_view.update(cx, |view, cx| {
                    view.tags.filter_open = *open;
                    view.refresh_tag_stats(cx);
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                view.upgrade().map_or_else(
                    || div().into_any_element(),
                    |entity| entity.read(cx).tag_filter_content(view.clone(), cx),
                )
            })
    }

    fn tag_filter_content(&self, view: WeakEntity<Self>, cx: &App) -> AnyElement {
        let filter = self.shell.filter();
        let query = self.tags.search.read(cx).value().trim().to_lowercase();
        let mode_view = view.clone();
        let untagged_view = view.clone();
        let clear_view = view.clone();
        let counts = self.tags.filter_counts.as_ref();
        let groups = self.tag_catalog.iter().map(|group| {
            let rows = group
                .tags
                .iter()
                .filter(|tag| tag_matches_query(&tag.tag, &query))
                .map(|tag| {
                    let name = tag.tag.clone();
                    let checked = filter.tags.iter().any(|selected| tag_eq(selected, &name));
                    let count =
                        counts.map_or_else(|| "…".into(), |counts| counts.count(&name).to_string());
                    let label = format!("{name} · {count}");
                    let view = view.clone();
                    Button::new(format!("filter-tag:{name}"))
                        .small()
                        .ghost()
                        .toggled(checked)
                        .w_full()
                        .accessibility_label(label)
                        .child(
                            h_flex()
                                .w_full()
                                .gap_2()
                                .child(tag_dot(group.color, cx))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_left()
                                        .text_ellipsis()
                                        .child(name.clone()),
                                )
                                .child(div().text_color(cx.theme().muted_foreground).child(count))
                                .child(div().w(px(16.)).when(checked, |check| {
                                    check.child(Icon::new(IconName::Check).small())
                                })),
                        )
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |view, cx| {
                                view.shell.toggle_tag(&name);
                                view.after_tag_filter_change(cx);
                            });
                        })
                        .into_any_element()
                })
                .collect();
            (group.label.clone(), rows)
        });
        v_flex()
            .w(px(320.))
            .gap_2()
            .child(
                Input::new(&self.tags.search)
                    .small()
                    .cleanable(true)
                    .prefix(Icon::new(IconName::Search)),
            )
            .child(
                RadioGroup::horizontal("tag-match-mode")
                    .selected_index(Some(usize::from(filter.tag_mode == TagMatchMode::Any)))
                    .child(Radio::new("all").small().label("匹配全部 (AND)"))
                    .child(Radio::new("any").small().label("匹配任一 (OR)"))
                    .on_change(move |index, _, cx| {
                        let _ = mode_view.update(cx, |view, cx| {
                            view.shell.update_filter(|filter| {
                                filter.tag_mode = if *index == 0 {
                                    TagMatchMode::All
                                } else {
                                    TagMatchMode::Any
                                };
                            });
                            view.after_tag_filter_change(cx);
                        });
                    }),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        Button::new("filter-untagged")
                            .small()
                            .toggled(filter.untagged)
                            .when(filter.untagged, |button| button.primary())
                            .label(counts.map_or_else(
                                || "仅看未打标".into(),
                                |counts| format!("仅看未打标 · {}", counts.untagged),
                            ))
                            .on_click(move |_, _, cx| {
                                let _ = untagged_view.update(cx, |view, cx| {
                                    view.shell.set_untagged(!view.shell.filter().untagged);
                                    view.after_tag_filter_change(cx);
                                });
                            }),
                    )
                    .child(
                        Button::new("clear-tags")
                            .small()
                            .ghost()
                            .label("清空")
                            .on_click(move |_, _, cx| {
                                let _ = clear_view.update(cx, |view, cx| {
                                    view.shell.clear_tag_filter();
                                    view.after_tag_filter_change(cx);
                                });
                            }),
                    ),
            )
            .child(grouped_tag_list(
                "filter-tag-list",
                250.,
                groups,
                "没有匹配的标签",
                cx,
            ))
            .into_any_element()
    }

    pub(super) fn task_row_tag_chips(
        &self,
        tags: &[String],
        extra: usize,
        cx: &Context<Self>,
    ) -> impl gpui::IntoElement {
        let dictionary = self
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.tag_dictionary.as_ref());
        h_flex()
            .pl(px(16.))
            .gap_1()
            .text_xs()
            .overflow_hidden()
            .children(tags.iter().map(|tag| {
                let (background, foreground) = tag_palette(tag_color(dictionary, tag), cx);
                let tag = tag.clone();
                Button::new(format!("row-tag:{tag}"))
                    .xsmall()
                    .ghost()
                    .rounded(px(10.))
                    .px_2()
                    .min_w_0()
                    .flex_shrink(1.)
                    .bg(background)
                    .text_color(foreground)
                    .label(tag.clone())
                    .tooltip(format!("按 {tag} 筛选"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        cx.stop_propagation();
                        view.shell.add_tag(&tag);
                        view.after_tag_filter_change(cx);
                    }))
            }))
            .when(extra > 0, |row| {
                let label = format!("+{extra}");
                row.child(
                    div()
                        .id("tag-overflow")
                        .role(Role::Label)
                        .aria_label(label.clone())
                        .flex_none()
                        .px_1()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
            })
    }

    pub(super) fn stats_popover(&self, cx: &Context<Self>) -> Popover {
        let view = cx.weak_entity();
        let open_view = view.clone();
        let total = self.shell.task_count();
        let noun = if total == 1 { "Task" } else { "Tasks" };
        let trigger = dropdown(
            "task-stats-trigger",
            format!(
                "{total} {noun} · {} reclaimable",
                format_bytes(self.shell.reclaimable_bytes())
            ),
        );
        Popover::new("task-stats")
            .anchor(Anchor::TopRight)
            .open(self.tags.stats_open)
            .trigger(trigger)
            .on_open_change(move |open, _, cx| {
                let _ = open_view.update(cx, |view, cx| {
                    view.tags.stats_open = *open;
                    view.refresh_tag_stats(cx);
                    cx.notify();
                });
            })
            .content(move |_, _, cx| {
                view.upgrade().map_or_else(
                    || div().into_any_element(),
                    |entity| entity.read(cx).stats_content(view.clone(), cx),
                )
            })
    }

    fn stats_content(&self, view: WeakEntity<Self>, cx: &App) -> AnyElement {
        let Some(result) = self.tags.stats.as_ref() else {
            let message = if self.workspace.is_some() {
                "正在计算统计…"
            } else {
                "暂无工作区统计"
            };
            return div()
                .w(px(340.))
                .text_sm()
                .child(message)
                .into_any_element();
        };
        let stats = &result.stats;
        let total = stats.total_tasks;
        let title = format!("标签统计 · {total} 个任务");
        let status_summary = status_distribution(&stats.by_status);
        let untagged_view = view.clone();
        v_flex()
            .w(px(340.))
            .gap_2()
            .child(
                div()
                    .id("tag-stat-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(title.clone())
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .id("tag-stat-status-summary")
                    .role(Role::Label)
                    .aria_label(status_summary.clone())
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(status_summary),
            )
            .child(
                Button::new("stats-untagged")
                    .small()
                    .w_full()
                    .label(format!("未打标 · {}", stats.untagged_tasks))
                    .on_click(move |_, _, cx| {
                        let _ = untagged_view.update(cx, |view, cx| {
                            view.shell.set_untagged(true);
                            view.finish_stats_drill_down(cx);
                        });
                    }),
            )
            .child(
                v_flex()
                    .id("tag-stat-groups")
                    .max_h(px(240.))
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_3()
                    .children(
                        result
                            .tag_groups()
                            .iter()
                            .enumerate()
                            .map(|(index, group)| {
                                let share = group.task_share(total);
                                v_flex()
                                    .id(("tag-stat-group", index))
                                    .flex_none()
                                    .gap_1()
                                    .child(group_heading(
                                        format!(
                                            "{} · {} 个任务 · {:.0}%",
                                            group.label,
                                            group.task_count,
                                            share * 100.
                                        ),
                                        cx,
                                    ))
                                    .child(tag_bar(share, group.color, cx))
                                    .children(group.tags.iter().map(|tag| {
                                        let share = tag.task_share(total);
                                        let name = tag.tag.clone();
                                        let view = view.clone();
                                        let label = format!(
                                            "{name} · {} · {:.0}%",
                                            tag.count,
                                            share * 100.
                                        );
                                        Button::new(format!("tag-stat:{name}"))
                                            .ghost()
                                            .w_full()
                                            .h(px(34.))
                                            .accessibility_label(label)
                                            .tooltip(status_distribution(&tag.by_status))
                                            .child(
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap_1()
                                                    .text_xs()
                                                    .child(
                                                        h_flex()
                                                            .w_full()
                                                            .justify_between()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .text_ellipsis()
                                                                    .child(name.clone()),
                                                            )
                                                            .child(div().flex_none().child(
                                                                format!(
                                                                    "{} · {:.0}%",
                                                                    tag.count,
                                                                    share * 100.
                                                                ),
                                                            )),
                                                    )
                                                    .child(tag_bar(share, group.color, cx)),
                                            )
                                            .on_click(move |_, _, cx| {
                                                let _ = view.update(cx, |view, cx| {
                                                    view.shell.drill_down_to_tag(&name);
                                                    view.finish_stats_drill_down(cx);
                                                });
                                            })
                                    }))
                            }),
                    ),
            )
            .into_any_element()
    }

    fn finish_stats_drill_down(&mut self, cx: &mut Context<Self>) {
        self.tags.stats_open = false;
        self.refresh_tag_stats(cx);
        self.sync_filtered_tasks(cx);
    }
}

fn tag_bar(share: f64, color: Option<TagColor>, cx: &App) -> impl gpui::IntoElement {
    let (track, fill) = tag_palette(color, cx);
    div().w_full().h(px(5.)).rounded_full().bg(track).child(
        div()
            .h_full()
            .w(relative(share as f32))
            .rounded_full()
            .bg(fill),
    )
}

fn status_distribution(counts: &TaskStatusCounts) -> String {
    let statuses = [
        (TaskStatus::Pending, counts.pending),
        (TaskStatus::InProgress, counts.in_progress),
        (TaskStatus::Blocked, counts.blocked),
        (TaskStatus::Completed, counts.completed),
        (TaskStatus::Archived, counts.archived),
        (TaskStatus::Unknown(String::new()), counts.unknown),
    ];
    let summary = statuses
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(status, count)| format!("{} {count}", status_label(status)))
        .collect::<Vec<_>>()
        .join(" · ");
    if summary.is_empty() {
        "暂无任务状态".into()
    } else {
        summary
    }
}

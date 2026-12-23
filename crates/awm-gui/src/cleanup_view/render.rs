//! Dual-pane Master-Detail rendering for Cleanup Plan using two virtualized
//! `uniform_list`s, clickable safety filter summary cards, and grouped confirmation preview.

use std::{ops::Range, path::Path};

use awm_core::{CleanupExecutionResult, CleanupItemStatus, CleanupProgress, CleanupSafety};
use gpui::{
    div, prelude::FluentBuilder as _, px, relative, uniform_list, AnyElement, App, Context, Entity,
    FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _, Pixels, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    scroll::{ScrollableElement as _, Scrollbar},
    v_flex, ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
};

use crate::workspace_view::{chip, dropdown, format_bytes, status_color, WorkspaceView};

use super::{
    model::{
        relative_display_path, safety_label, CleanupConfirmationSummary, CleanupGroup,
        CleanupGroupKind, CleanupOverview, CleanupSafetyFilter, CleanupSort, GroupCheckState,
        TreeNodeKind,
    },
    CleanupViewState,
};

const GROUP_ROW_HEIGHT: Pixels = px(72.);
const TREE_ROW_HEIGHT: Pixels = px(32.);

impl CleanupViewState {
    pub(super) fn render_header(
        &self,
        has_workspace: bool,
        can_execute: bool,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let overview = self.overview.as_ref();
        let border = cx.theme().border;
        let sidebar = cx.theme().sidebar;
        let secondary = cx.theme().secondary;
        let secondary_fg = cx.theme().secondary_foreground;
        let muted = cx.theme().muted_foreground;
        let warning = cx.theme().warning;
        let summary_strip = overview.map(|data| render_summary_strip(data, self.safety_filter, cx));
        let totals = self.totals;
        let scope_text = overview.map(|data| {
            if data.filtered_task_count == data.total_task_count {
                format!(
                    "All {} Tasks + Workspace root · {} groups",
                    data.total_task_count,
                    data.groups.len()
                )
            } else {
                format!(
                    "{} of {} Tasks (filtered) + Workspace root · {} groups",
                    data.filtered_task_count,
                    data.total_task_count,
                    data.groups.len()
                )
            }
        });
        let has_safe = overview.is_some_and(|data| data.total_summary.safe_count > 0);
        let has_any = overview.is_some_and(|data| data.total_summary.total_count > 0);
        let controls_disabled = !has_workspace || self.executing;
        let can_clean = has_workspace && can_execute && !self.executing && !totals.is_empty();
        let selection_label = if totals.is_empty() {
            "0 selected".to_string()
        } else if totals.has_review_required() {
            format!(
                "{} selected · {} ({} Review Required)",
                totals.total_count,
                format_bytes(totals.total_bytes),
                totals.review_required_count
            )
        } else {
            format!(
                "{} selected · {}",
                totals.total_count,
                format_bytes(totals.total_bytes)
            )
        };
        let execute_label = if self.executing {
            "Moving to Recycle Bin…"
        } else {
            "Move to Recycle Bin"
        };

        v_flex()
            .flex_none()
            .gap_3()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(border)
            .bg(sidebar)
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
                                    .child(chip("Recycle Bin", secondary, secondary_fg).text_xs())
                                    .when(self.loading && overview.is_some(), |row| {
                                        row.child(
                                            div().text_xs().text_color(muted).child("Updating…"),
                                        )
                                    }),
                            )
                            .when_some(scope_text, |col, text| {
                                col.child(div().text_xs().text_color(muted).child(text))
                            }),
                    )
                    .child(
                        Button::new("cleanup-plan-close")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .label("Close")
                            .accessibility_label("Close Cleanup Plan")
                            .on_click(cx.listener(|view, _, _, cx| view.close_cleanup_plan(cx))),
                    ),
            )
            .children(summary_strip)
            .when(has_workspace && overview.is_some(), |header| {
                header.child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_3()
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("cleanup-select-safe")
                                        .small()
                                        .outline()
                                        .disabled(controls_disabled || !has_safe)
                                        .label("Select Safe")
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.select_safe_cleanup(cx)
                                        })),
                                )
                                .child(
                                    Button::new("cleanup-select-all")
                                        .small()
                                        .outline()
                                        .disabled(controls_disabled || !has_any)
                                        .label("Select All")
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.select_all_cleanup(cx)
                                        })),
                                )
                                .child(
                                    Button::new("cleanup-clear-selection")
                                        .small()
                                        .ghost()
                                        .disabled(controls_disabled || totals.is_empty())
                                        .label("Clear")
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.clear_cleanup_selection(cx)
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_3()
                                .items_center()
                                .child(
                                    div()
                                        .id("cleanup-selection-summary")
                                        .role(Role::Status)
                                        .text_xs()
                                        .text_color(if totals.has_review_required() {
                                            warning
                                        } else {
                                            muted
                                        })
                                        .child(selection_label),
                                )
                                .child(
                                    Button::new("cleanup-execute-button")
                                        .small()
                                        .disabled(!can_clean)
                                        .when(totals.has_review_required(), |button| {
                                            button.danger()
                                        })
                                        .when(!totals.has_review_required(), |button| {
                                            button.primary()
                                        })
                                        .label(execute_label)
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            view.confirm_cleanup_execution(window, cx)
                                        })),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_master_detail(
        &self,
        overview: &CleanupOverview,
        repo_root: Option<&Path>,
        search_input: &Entity<InputState>,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let banner_area = self.render_banners(overview, repo_root, cx);

        let body = if overview.groups.is_empty() {
            centered_message(
                "No Cleanup Candidates found",
                "Global cache/ & tmp/ and the visible Tasks have no reclaimable scratch files.",
                cx,
            )
        } else {
            h_resizable("cleanup-split")
                .child(
                    resizable_panel()
                        .size(px(380.))
                        .size_range(px(300.)..Pixels::MAX)
                        .fixed()
                        .child(self.render_left_pane(overview, search_input, cx)),
                )
                .child(
                    resizable_panel()
                        .size_range(px(360.)..Pixels::MAX)
                        .child(self.render_right_pane(overview, cx)),
                )
                .into_any_element()
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .children(banner_area)
            .child(body)
            .into_any_element()
    }

    fn render_banners(
        &self,
        overview: &CleanupOverview,
        repo_root: Option<&Path>,
        cx: &mut Context<WorkspaceView>,
    ) -> Vec<AnyElement> {
        let mut banners = Vec::new();
        if let Some(progress) = self.progress {
            banners.push(render_progress_banner(progress, cx));
        }
        if let Some(result) = self.last_result.as_ref() {
            banners.push(render_execution_result(result, repo_root, cx));
        }
        if let Some(notice) = self.notice.as_deref() {
            let danger = cx.theme().danger;
            banners.push(
                h_flex()
                    .id("cleanup-notice")
                    .role(Role::Alert)
                    .flex_none()
                    .w_full()
                    .gap_2()
                    .px_5()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(danger.opacity(0.14))
                    .text_xs()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .text_color(danger),
                    )
                    .child(div().flex_1().min_w_0().child(notice.to_owned()))
                    .child(
                        Button::new("cleanup-dismiss-notice")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .on_click(
                                cx.listener(|view, _, _, cx| view.dismiss_cleanup_notice(cx)),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if !overview.warnings.is_empty() {
            let warning_color = cx.theme().warning;
            let muted = cx.theme().muted_foreground;
            let count = overview.warnings.len();
            let expanded = self.warnings_expanded;
            banners.push(
                v_flex()
                    .id("cleanup-warnings-banner")
                    .flex_none()
                    .w_full()
                    .gap_1()
                    .px_5()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(warning_color.opacity(0.12))
                    .text_xs()
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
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
                                        "{count} warning{} while computing Cleanup Plan",
                                        if count == 1 { "" } else { "s" }
                                    )),
                            )
                            .child(
                                Button::new("cleanup-toggle-warnings")
                                    .xsmall()
                                    .ghost()
                                    .label(if expanded { "Hide" } else { "Details" })
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.toggle_cleanup_warnings(cx)
                                    })),
                            ),
                    )
                    .when(expanded, |box_| {
                        box_.children(
                            overview
                                .warnings
                                .iter()
                                .take(20)
                                .map(|w| div().text_color(muted).child(w.clone())),
                        )
                        .when(count > 20, |box_| {
                            box_.child(
                                div()
                                    .text_color(muted)
                                    .child(format!("…and {} more warnings", count - 20)),
                            )
                        })
                    })
                    .into_any_element(),
            );
        }
        banners
    }

    fn render_left_pane(
        &self,
        overview: &CleanupOverview,
        search_input: &Entity<InputState>,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let active_sort = self.sort_mode;
        let view = cx.weak_entity();
        let sort_menu =
            dropdown("cleanup-sort", active_sort.label()).dropdown_menu(move |mut menu, _, _| {
                for sort in CleanupSort::ALL {
                    let view = view.clone();
                    menu = menu.item(
                        PopupMenuItem::new(sort.label())
                            .checked(sort == active_sort)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.set_cleanup_sort(sort, cx);
                                });
                            }),
                    );
                }
                menu
            });

        let group_count = self.visible_group_indices.len();
        let max_bytes = overview.max_group_bytes.max(1);

        let list_area = if group_count == 0 {
            centered_message(
                "No matching Cleanup Groups",
                "Try clearing the search query or switching the safety filter back to All.",
                cx,
            )
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(
                    uniform_list(
                        "cleanup-group-list",
                        group_count,
                        cx.processor(move |view, range: Range<usize>, _, cx| {
                            let Some(overview) = view.cleanup.overview.as_ref() else {
                                return Vec::new();
                            };
                            range
                                .filter_map(|row_idx| {
                                    view.cleanup.visible_group_indices.get(row_idx).copied()
                                })
                                .map(|group_idx| {
                                    let group = &overview.groups[group_idx];
                                    view.cleanup.render_group_row(
                                        group,
                                        max_bytes,
                                        view.cleanup.executing,
                                        cx,
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.group_scroll)
                    .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(10.))
                        .child(Scrollbar::vertical(&self.group_scroll)),
                )
                .into_any_element()
        };

        v_flex()
            .id("cleanup-groups-pane")
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(theme.sidebar)
            .child(
                h_flex()
                    .flex_none()
                    .w_full()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(search_input)
                                .small()
                                .cleanable(true)
                                .prefix(Icon::new(IconName::Search)),
                        ),
                    )
                    .child(sort_menu),
            )
            .child(list_area)
            .into_any_element()
    }

    fn render_group_row(
        &self,
        group: &CleanupGroup,
        max_bytes: u64,
        executing: bool,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let theme = cx.theme();
        let active = self.selected_group_id.as_deref() == Some(group.id.as_str());
        let check_state = group.check_state();
        let ratio = (group.summary.total_bytes as f32 / max_bytes as f32).clamp(0.02, 1.0);
        let group_id_select = group.id.clone();
        let group_id_toggle = group.id.clone();
        let row_id = SharedString::from(format!("cleanup-group:{}", group.id));
        let check_id = SharedString::from(format!("cleanup-group-check:{}", group.id));
        let a11y_label = SharedString::from(format!("Select all in {}", group.title));
        let bar_color = match group.safety_level {
            CleanupSafety::Safe => theme.primary.opacity(0.28),
            CleanupSafety::ReviewRequired => theme.warning.opacity(0.32),
        };
        let meta_line = match group.kind {
            CleanupGroupKind::Global => {
                format!("Global · {}", count_files(group.summary.total_count))
            }
            CleanupGroupKind::Task => format!(
                "{} · {}",
                group.sort_date,
                count_files(group.summary.total_count)
            ),
        };

        v_flex()
            .id(row_id.clone())
            .role(Role::Button)
            .accessibility_id(row_id)
            .aria_label(group.title.clone())
            .relative()
            .h(GROUP_ROW_HEIGHT)
            .w_full()
            .justify_center()
            .gap_1()
            .px_3()
            .border_b_1()
            .border_l_2()
            .border_color(if active {
                theme.list_active_border
            } else {
                theme.border
            })
            .bg(if active {
                theme.list_active
            } else {
                theme.sidebar
            })
            .cursor_pointer()
            .when(!active, |row| row.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.select_cleanup_group(&group_id_select, cx);
            }))
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        Checkbox::new(check_id)
                            .checked(check_state == GroupCheckState::All)
                            .indeterminate(check_state == GroupCheckState::Partial)
                            .disabled(executing)
                            .accessibility_label(a11y_label)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.toggle_cleanup_group(&group_id_toggle, cx);
                            })),
                    )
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
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_ellipsis()
                            .child(group.title.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(format_bytes(group.summary.total_bytes)),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pl(px(24.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .text_ellipsis()
                            .child(meta_line),
                    )
                    .child(safety_chip(
                        group.safety_level,
                        safety_label(group.safety_level),
                        cx,
                    )),
            )
            .child(
                div().w_full().pl(px(24.)).child(
                    div()
                        .h(px(3.))
                        .w_full()
                        .rounded_full()
                        .bg(theme.border.opacity(0.6))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(ratio))
                                .rounded_full()
                                .bg(bar_color),
                        ),
                ),
            )
            .into_any_element()
    }

    fn render_right_pane(
        &self,
        overview: &CleanupOverview,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let Some(group_id) = self.selected_group_id.as_deref() else {
            return centered_message(
                "Select a Cleanup Group",
                "Choose a group from the left pane to inspect its directory tree.",
                cx,
            );
        };
        let Some(group_index) = overview.group_index(group_id) else {
            return centered_message(
                "Select a Cleanup Group",
                "Choose a group from the left pane to inspect its directory tree.",
                cx,
            );
        };
        let group = &overview.groups[group_index];
        let theme = cx.theme();
        let accent = match group.safety_level {
            CleanupSafety::Safe => theme.success,
            CleanupSafety::ReviewRequired => theme.warning,
        };
        let check_state = group.check_state();
        let toggle_group_id = group.id.clone();
        let open_dir_group_id = group.id.clone();
        let task_id_for_open = (group.kind == CleanupGroupKind::Task).then(|| group.id.clone());
        let has_open_dir = group.open_dir.is_some();

        let header =
            v_flex()
                .id("cleanup-detail-header")
                .flex_none()
                .w_full()
                .gap_2()
                .px_4()
                .py_3()
                .border_b_1()
                .border_color(theme.border)
                .bg(theme.background)
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .items_start()
                        .gap_3()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .child(
                                    Checkbox::new(SharedString::from(format!(
                                        "cleanup-detail-check:{}",
                                        group.id
                                    )))
                                    .checked(check_state == GroupCheckState::All)
                                    .indeterminate(check_state == GroupCheckState::Partial)
                                    .disabled(self.executing)
                                    .accessibility_label(format!("Select all in {}", group.title))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.toggle_cleanup_group(&toggle_group_id, cx);
                                    })),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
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
                                .child(safety_chip(
                                    group.safety_level,
                                    safety_label(group.safety_level),
                                    cx,
                                ))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format_bytes(group.summary.total_bytes)),
                                ),
                        ),
                )
                .child(
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(accent.opacity(0.12))
                                .text_xs()
                                .child(
                                    Icon::new(if group.safety_level == CleanupSafety::Safe {
                                        IconName::CircleCheck
                                    } else {
                                        IconName::TriangleAlert
                                    })
                                    .small()
                                    .text_color(accent),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_ellipsis()
                                        .child(group.safety_reason.clone()),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_none()
                                .gap_2()
                                .when_some(task_id_for_open, |row, task_id| {
                                    row.child(
                                        Button::new("cleanup-open-task")
                                            .small()
                                            .outline()
                                            .icon(IconName::ExternalLink)
                                            .label("Open Task")
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.reveal_task(task_id.clone(), cx);
                                            })),
                                    )
                                })
                                .when(has_open_dir, |row| {
                                    row.child(
                                        Button::new("cleanup-open-directory")
                                            .small()
                                            .ghost()
                                            .icon(IconName::FolderOpen)
                                            .label("Open Directory")
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.open_cleanup_group_directory(
                                                    &open_dir_group_id,
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        ),
                );

        let row_count = self.visible_tree_rows.len();
        let tree_area = if row_count == 0 {
            centered_message(
                "No files in this group",
                "This Cleanup Group has no remaining candidate entries.",
                cx,
            )
        } else {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(
                    uniform_list(
                        "cleanup-tree-list",
                        row_count,
                        cx.processor(move |view, range: Range<usize>, _, cx| {
                            let Some(overview) = view.cleanup.overview.as_ref() else {
                                return Vec::new();
                            };
                            let Some(group) = overview.groups.get(group_index) else {
                                return Vec::new();
                            };
                            range
                                .filter_map(|row_idx| {
                                    view.cleanup.visible_tree_rows.get(row_idx).copied()
                                })
                                .map(|node_idx| {
                                    render_tree_row(
                                        overview,
                                        group_index,
                                        group,
                                        node_idx,
                                        &view.cleanup.selected,
                                        view.cleanup.executing,
                                        cx,
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.tree_scroll)
                    .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(12.))
                        .child(Scrollbar::vertical(&self.tree_scroll)),
                )
                .into_any_element()
        };

        v_flex()
            .id("cleanup-detail-pane")
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(theme.background)
            .child(header)
            .child(tree_area)
            .into_any_element()
    }
}

fn render_tree_row(
    overview: &CleanupOverview,
    group_index: usize,
    group: &CleanupGroup,
    node_index: usize,
    selected: &[bool],
    executing: bool,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let theme = cx.theme();
    let node = &group.nodes[node_index];
    let indent = px((node.depth as f32) * 18.0);
    let check_state = node.check_state();
    let row_id = SharedString::from(format!("cleanup-tree:{group_index}:{node_index}"));
    let check_id = SharedString::from(format!("cleanup-tree-check:{group_index}:{node_index}"));

    match &node.kind {
        TreeNodeKind::Dir { name, expanded, .. } => {
            let expanded = *expanded;
            let count_text = count_files(node.total_files);
            h_flex()
                .id(row_id)
                .h(TREE_ROW_HEIGHT)
                .w_full()
                .items_center()
                .gap_2()
                .pl(px(12.) + indent)
                .pr_4()
                .border_b_1()
                .border_color(theme.border.opacity(0.6))
                .hover(|row| row.bg(theme.list_hover))
                .child(
                    Checkbox::new(check_id)
                        .checked(check_state == GroupCheckState::All)
                        .indeterminate(check_state == GroupCheckState::Partial)
                        .disabled(executing)
                        .accessibility_label(format!("Select directory {name}"))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.toggle_cleanup_tree_node(group_index, node_index, cx);
                        })),
                )
                .child(
                    h_flex()
                        .id(SharedString::from(format!(
                            "cleanup-dir-toggle:{group_index}:{node_index}"
                        )))
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .items_center()
                        .gap_1()
                        .cursor_pointer()
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.toggle_cleanup_dir_expanded(group_index, node_index, cx);
                        }))
                        .child(
                            Icon::new(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .small()
                            .text_color(theme.muted_foreground),
                        )
                        .child(
                            Icon::new(if expanded {
                                IconName::FolderOpen
                            } else {
                                IconName::Folder
                            })
                            .small()
                            .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_ellipsis()
                                .child(format!("{name}/")),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(count_text),
                )
                .child(
                    div()
                        .flex_none()
                        .min_w(px(72.))
                        .text_right()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .child(format_bytes(node.total_bytes)),
                )
                .into_any_element()
        }
        TreeNodeKind::File { file_index } => {
            let file_index = *file_index;
            let file = &overview.files[file_index];
            let checked = selected.get(file_index).copied().unwrap_or(false);
            h_flex()
                .id(row_id)
                .h(TREE_ROW_HEIGHT)
                .w_full()
                .items_center()
                .gap_2()
                .pl(px(12.) + indent)
                .pr_4()
                .border_b_1()
                .border_color(theme.border.opacity(0.4))
                .hover(|row| row.bg(theme.list_hover))
                .child(
                    Checkbox::new(check_id)
                        .checked(checked)
                        .disabled(executing)
                        .accessibility_label(format!("Select {}", file.display_path))
                        .on_click(cx.listener(move |view, next_checked: &bool, _, cx| {
                            view.set_cleanup_file_selected(file_index, *next_checked, cx);
                        })),
                )
                .child(div().w(px(14.)).flex_none())
                .child(
                    Icon::new(IconName::File)
                        .small()
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_ellipsis()
                        .child(file.name.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .min_w(px(72.))
                        .text_right()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format_bytes(file.bytes)),
                )
                .into_any_element()
        }
    }
}

/// Render the body of the cleanup confirmation modal dialog grouped by Cleanup
/// Group and coalesced directories, with `Review Required` groups pinned first.
pub(crate) fn render_confirmation_dialog(
    summary: &CleanupConfirmationSummary,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .gap_3()
        .child(
            div().text_sm().child(format!(
                "Move {} ({}) across {} group{} to the system recycle bin?",
                count_label(summary.total_count),
                format_bytes(summary.total_bytes),
                summary.group_previews.len() + summary.overflow_groups,
                if summary.group_previews.len() + summary.overflow_groups == 1 {
                    ""
                } else {
                    "s"
                }
            )),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_3()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("Global: {}", summary.global_count))
                .child(format!("Task: {}", summary.task_count))
                .child(format!("Safe: {}", summary.safe_count))
                .child(format!("Review Required: {}", summary.review_required_count)),
        )
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child("Wholly selected clean subdirectories move intact to the system recycle bin; files are never permanently deleted."),
        )
        .when(summary.has_review_required(), |body| {
            body.child(
                h_flex()
                    .id("cleanup-confirm-risk-warning")
                    .gap_2()
                    .items_start()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(theme.warning.opacity(0.18))
                    .text_xs()
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .small()
                            .text_color(theme.warning),
                    )
                    .child(div().flex_1().child(format!(
                        "Warning: selection includes {} Review Required item{} ({}) from active or unfinished Tasks. Their scratch files may still be needed.",
                        summary.review_required_count,
                        if summary.review_required_count == 1 { "" } else { "s" },
                        format_bytes(summary.review_required_bytes),
                    ))),
            )
        })
        .child(
            v_flex()
                .id("cleanup-confirm-preview-list")
                .max_h(px(280.))
                .overflow_y_scrollbar()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.background)
                .children(summary.group_previews.iter().enumerate().map(|(g_idx, group)| {
                    v_flex()
                        .id(("cleanup-confirm-group", g_idx))
                        .w_full()
                        .when(g_idx > 0, |box_| {
                            box_.border_t_1().border_color(theme.border)
                        })
                        .child(
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_1()
                                .bg(theme.sidebar)
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_ellipsis()
                                                .child(group.title.clone()),
                                        )
                                        .child(safety_chip(
                                            group.safety_level,
                                            safety_label(group.safety_level),
                                            cx,
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!(
                                            "{} · {}",
                                            count_files(group.file_count),
                                            format_bytes(group.bytes)
                                        )),
                                ),
                        )
                        .children(group.entries.iter().map(|entry| {
                            h_flex()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .pl(px(20.))
                                .pr_3()
                                .py_1()
                                .child(
                                    h_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            Icon::new(if entry.is_dir {
                                                IconName::Folder
                                            } else {
                                                IconName::File
                                            })
                                            .small()
                                            .text_color(theme.muted_foreground),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_xs()
                                                .text_ellipsis()
                                                .child(entry.display_path.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(if entry.is_dir {
                                            format!(
                                                "{} · {}",
                                                count_files(entry.file_count),
                                                format_bytes(entry.bytes)
                                            )
                                        } else {
                                            format_bytes(entry.bytes)
                                        }),
                                )
                        }))
                        .when(group.overflow_entries > 0, |box_| {
                            box_.child(
                                div()
                                    .pl(px(20.))
                                    .pr_3()
                                    .py_1()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "…and {} more entr{}",
                                        group.overflow_entries,
                                        if group.overflow_entries == 1 { "y" } else { "ies" }
                                    )),
                            )
                        })
                }))
                .when(summary.overflow_groups > 0, |list| {
                    list.child(
                        div()
                            .px_3()
                            .py_1()
                            .border_t_1()
                            .border_color(theme.border)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "…and {} more group{}",
                                summary.overflow_groups,
                                if summary.overflow_groups == 1 { "" } else { "s" }
                            )),
                    )
                }),
        )
        .into_any_element()
}

fn render_progress_banner(progress: CleanupProgress, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let ratio = if progress.total == 0 {
        0.0
    } else {
        (progress.completed as f32 / progress.total as f32).clamp(0.0, 1.0)
    };
    v_flex()
        .id("cleanup-progress-banner")
        .role(Role::Status)
        .flex_none()
        .w_full()
        .gap_1()
        .px_5()
        .py_2()
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.primary.opacity(0.08))
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .text_xs()
                .child(div().font_weight(FontWeight::MEDIUM).child(format!(
                    "Moving to Recycle Bin… {}/{} items",
                    progress.completed, progress.total
                )))
                .child(div().text_color(theme.muted_foreground).child(format!(
                    "{} reclaimed",
                    format_bytes(progress.reclaimed_bytes)
                ))),
        )
        .child(
            div()
                .h(px(4.))
                .w_full()
                .rounded_full()
                .bg(theme.border)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio))
                        .rounded_full()
                        .bg(theme.primary),
                ),
        )
        .into_any_element()
}

fn render_execution_result(
    result: &CleanupExecutionResult,
    repo_root: Option<&Path>,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let theme = cx.theme();
    let has_failures = result.failed_count > 0;
    let accent = if has_failures {
        theme.danger
    } else {
        theme.success
    };
    let headline = if has_failures {
        format!(
            "Cleanup finished with errors: {} removed, {} skipped, {} failed · {} reclaimed",
            result.removed_count,
            result.skipped_count,
            result.failed_count,
            format_bytes(result.reclaimed_bytes)
        )
    } else {
        format!(
            "Cleanup complete: {} moved to Recycle Bin, {} skipped, 0 failed · {} reclaimed",
            result.removed_count,
            result.skipped_count,
            format_bytes(result.reclaimed_bytes)
        )
    };
    let notable_items: Vec<_> = result
        .items
        .iter()
        .filter(|item| item.status != CleanupItemStatus::Removed)
        .collect();
    v_flex()
        .id("cleanup-execution-result")
        .role(Role::Status)
        .aria_label(headline.clone())
        .flex_none()
        .w_full()
        .gap_2()
        .px_5()
        .py_2()
        .border_b_1()
        .border_color(accent.opacity(0.4))
        .bg(accent.opacity(0.14))
        .child(
            h_flex()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(if has_failures {
                                IconName::TriangleAlert
                            } else {
                                IconName::CircleCheck
                            })
                            .small()
                            .text_color(accent),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .child(headline),
                        ),
                )
                .child(
                    Button::new("dismiss-cleanup-result")
                        .xsmall()
                        .ghost()
                        .icon(IconName::Close)
                        .accessibility_label("Dismiss cleanup result")
                        .on_click(cx.listener(|view, _, _, cx| view.dismiss_cleanup_result(cx))),
                ),
        )
        .when(!notable_items.is_empty(), |banner| {
            let shown = notable_items.len().min(10);
            banner.child(
                v_flex()
                    .gap_1()
                    .children(notable_items.iter().take(shown).map(|item| {
                        let (status_text, status_color) = match item.status {
                            CleanupItemStatus::Failed => ("Failed", theme.danger),
                            CleanupItemStatus::Skipped => ("Skipped", theme.warning),
                            CleanupItemStatus::Removed => ("Removed", theme.success),
                        };
                        let display_path = repo_root
                            .and_then(|root| relative_display_path(root, &item.path))
                            .unwrap_or_else(|| item.path.display().to_string());
                        let detail = item.error.as_deref().unwrap_or("No additional details");
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .text_xs()
                            .child(chip(status_text, status_color.opacity(0.18), status_color))
                            .child(div().font_weight(FontWeight::MEDIUM).child(display_path))
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(detail.to_owned()),
                            )
                    }))
                    .when(notable_items.len() > shown, |box_| {
                        box_.child(div().text_xs().text_color(theme.muted_foreground).child(
                            format!("…and {} more notable items", notable_items.len() - shown),
                        ))
                    }),
            )
        })
        .into_any_element()
}

fn render_summary_strip(
    overview: &CleanupOverview,
    active_filter: CleanupSafetyFilter,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let fg = cx.theme().foreground;
    let success = cx.theme().success;
    let warning = cx.theme().warning;
    let muted = cx.theme().muted_foreground;
    h_flex()
        .w_full()
        .flex_wrap()
        .gap_3()
        .child(filter_summary_card(
            "cleanup-filter-all",
            "Total candidates",
            format_bytes(overview.total_summary.total_bytes),
            count_label(overview.total_summary.total_count),
            fg,
            active_filter == CleanupSafetyFilter::All,
            CleanupSafetyFilter::All,
            cx,
        ))
        .child(filter_summary_card(
            "cleanup-filter-safe",
            "Safe",
            format_bytes(overview.total_summary.safe_bytes),
            count_label(overview.total_summary.safe_count),
            success,
            active_filter == CleanupSafetyFilter::Safe,
            CleanupSafetyFilter::Safe,
            cx,
        ))
        .child(filter_summary_card(
            "cleanup-filter-review",
            "Review Required",
            format_bytes(overview.total_summary.review_required_bytes),
            count_label(overview.total_summary.review_required_count),
            warning,
            active_filter == CleanupSafetyFilter::ReviewRequired,
            CleanupSafetyFilter::ReviewRequired,
            cx,
        ))
        .child(static_summary_card(
            "Workspace global",
            format_bytes(overview.global_summary.total_bytes),
            count_label(overview.global_summary.total_count),
            muted,
            cx,
        ))
        .child(static_summary_card(
            "Visible Tasks",
            format_bytes(overview.task_summary.total_bytes),
            count_label(overview.task_summary.total_count),
            muted,
            cx,
        ))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn filter_summary_card(
    id: &'static str,
    label: &'static str,
    primary: String,
    secondary: String,
    accent: gpui::Hsla,
    active: bool,
    filter: CleanupSafetyFilter,
    cx: &mut Context<WorkspaceView>,
) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(id)
        .role(Role::Button)
        .min_w(px(140.))
        .gap_1()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(if active { accent } else { theme.border })
        .bg(if active {
            accent.opacity(0.10)
        } else {
            theme.background
        })
        .cursor_pointer()
        .hover(|s| s.border_color(accent))
        .on_click(cx.listener(move |view, _, _, cx| {
            view.toggle_cleanup_safety_filter(filter, cx);
        }))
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

fn static_summary_card(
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

fn count_files(count: usize) -> String {
    if count == 1 {
        "1 file".into()
    } else {
        format!("{count} files")
    }
}

pub(super) fn centered_message(title: &'static str, detail: &'static str, cx: &App) -> AnyElement {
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

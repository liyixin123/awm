//! Workspace-level Cleanup Plan dual-pane Master-Detail workbench.
//!
//! Uses a compact Arena tree model with O(1) incremental selection counters,
//! virtualized left (Cleanup Groups) and right (directory tree) `uniform_list`s,
//! on-demand grouped confirmation previews, and directory-coalesced batch
//! recycle-bin execution via `awm_core::execute_cleanup_with_progress`.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use awm_core::{
    execute_cleanup_with_progress, CleanupCandidate, CleanupExecutionResult, CleanupItemStatus,
    CleanupProgress, CleanupSafety, Workspace,
};
use gpui::{
    prelude::FluentBuilder as _, AnyElement, Context, Entity, InteractiveElement as _,
    IntoElement as _, ParentElement as _, ScrollStrategy, Styled as _, Task,
    UniformListScrollHandle,
};
use gpui_component::{
    button::{Button, ButtonVariants as _},
    input::InputState,
    v_flex, ActiveTheme as _, Sizable as _,
};

use crate::workspace_view::WorkspaceView;

mod model;
mod render;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use model::{
    build_cleanup_overview, safety_label, CleanupConfirmationSummary, CleanupGroup,
    CleanupGroupKind, CleanupOverview, CleanupSafetyFilter, CleanupSort, CleanupSummary,
    GroupCheckState, SelectionTotals, TreeNodeKind,
};
use model::{selected_path_set, set_file_selected_in_arena, toggle_node_in_arena};
pub(crate) use render::render_confirmation_dialog;

/// Move validated Cleanup Candidates to the system recycle bin with live progress.
pub(crate) fn execute_cleanup_candidates<P: FnMut(CleanupProgress)>(
    workspace: &Workspace,
    candidates: &[CleanupCandidate],
    on_progress: P,
) -> CleanupExecutionResult {
    execute_cleanup_with_progress(workspace, candidates, on_progress)
}

/// UI state for the Cleanup Plan workbench owned by `WorkspaceView`.
pub(crate) struct CleanupViewState {
    open: bool,
    loading: bool,
    executing: bool,
    load_generation: u64,
    overview: Option<CleanupOverview>,
    selected: Vec<bool>,
    totals: SelectionTotals,
    /// Persisted session preferences across `close()` / reopen.
    sort_mode: CleanupSort,
    safety_filter: CleanupSafetyFilter,
    /// Active left-pane search query (reset on `close()`).
    search_query: String,
    reset_search_input: bool,
    /// Flattened view projections.
    visible_group_indices: Vec<usize>,
    selected_group_id: Option<String>,
    visible_tree_rows: Vec<usize>,
    /// Live execution progress while running in background.
    progress: Option<CleanupProgress>,
    last_result: Option<CleanupExecutionResult>,
    notice: Option<String>,
    warnings_expanded: bool,
    load_task: Option<Task<()>>,
    group_scroll: UniformListScrollHandle,
    tree_scroll: UniformListScrollHandle,
}

impl CleanupViewState {
    pub(crate) fn new() -> Self {
        Self {
            open: false,
            loading: false,
            executing: false,
            load_generation: 0,
            overview: None,
            selected: Vec::new(),
            totals: SelectionTotals::default(),
            sort_mode: CleanupSort::default(),
            safety_filter: CleanupSafetyFilter::default(),
            search_query: String::new(),
            reset_search_input: false,
            visible_group_indices: Vec::new(),
            selected_group_id: None,
            visible_tree_rows: Vec::new(),
            progress: None,
            last_result: None,
            notice: None,
            warnings_expanded: false,
            load_task: None,
            group_scroll: UniformListScrollHandle::new(),
            tree_scroll: UniformListScrollHandle::new(),
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn is_executing(&self) -> bool {
        self.executing
    }

    #[cfg(test)]
    pub(crate) fn load_generation(&self) -> u64 {
        self.load_generation
    }

    #[cfg(test)]
    pub(crate) fn sort_mode(&self) -> CleanupSort {
        self.sort_mode
    }

    #[cfg(test)]
    pub(crate) fn safety_filter(&self) -> CleanupSafetyFilter {
        self.safety_filter
    }

    #[cfg(test)]
    pub(crate) fn totals(&self) -> SelectionTotals {
        self.totals
    }

    pub(crate) fn take_reset_search_input(&mut self) -> bool {
        std::mem::take(&mut self.reset_search_input)
    }

    pub(crate) fn open(&mut self) {
        self.open = true;
        self.notice = None;
        self.load_generation = self.load_generation.saturating_add(1);
    }

    /// Close Cleanup Plan, immediately release heavy Arena/overview/selection
    /// buffers, invalidate pending async scans, and retain lightweight session
    /// preferences (`sort_mode`, `safety_filter`).
    pub(crate) fn close(&mut self) {
        self.open = false;
        self.loading = false;
        self.load_generation = self.load_generation.saturating_add(1);
        self.load_task = None;
        self.overview = None;
        self.selected.clear();
        self.selected.shrink_to_fit();
        self.totals = SelectionTotals::default();
        self.visible_group_indices.clear();
        self.visible_group_indices.shrink_to_fit();
        self.visible_tree_rows.clear();
        self.visible_tree_rows.shrink_to_fit();
        self.selected_group_id = None;
        self.search_query.clear();
        self.reset_search_input = true;
        self.progress = None;
        self.last_result = None;
        self.notice = None;
        self.warnings_expanded = false;
    }

    pub(crate) fn clear_data(&mut self) {
        self.loading = false;
        self.load_generation = self.load_generation.saturating_add(1);
        self.overview = None;
        self.selected.clear();
        self.totals = SelectionTotals::default();
        self.visible_group_indices.clear();
        self.visible_tree_rows.clear();
        self.selected_group_id = None;
        self.progress = None;
        self.load_task = None;
    }

    pub(crate) fn set_loading(&mut self, task: Task<()>) {
        self.loading = true;
        self.load_task = Some(task);
    }

    pub(crate) fn next_load_generation(&mut self) -> u64 {
        self.load_generation = self.load_generation.saturating_add(1);
        self.load_generation
    }

    /// Publish a freshly loaded overview if the panel is still open and the
    /// generation matches, restoring surviving selections in O(N + S).
    pub(crate) fn finish_loading_gen(
        &mut self,
        generation: u64,
        overview: CleanupOverview,
    ) -> bool {
        if !self.open || generation != self.load_generation {
            return false;
        }
        self.apply_overview(overview);
        true
    }

    #[cfg(test)]
    pub(crate) fn finish_loading(&mut self, overview: CleanupOverview) {
        if self.open {
            self.apply_overview(overview);
        }
    }

    fn apply_overview(&mut self, mut overview: CleanupOverview) {
        let surviving_paths = selected_path_set(self.overview.as_ref(), &self.selected);
        let mut next_selected = vec![false; overview.files.len()];
        let mut next_totals = SelectionTotals::default();

        if !surviving_paths.is_empty() {
            for idx in 0..overview.files.len() {
                if surviving_paths.contains(&overview.files[idx].path) {
                    set_file_selected_in_arena(
                        &mut overview,
                        &mut next_selected,
                        &mut next_totals,
                        idx,
                        true,
                    );
                }
            }
        }

        self.loading = false;
        self.overview = Some(overview);
        self.selected = next_selected;
        self.totals = next_totals;
        self.rebuild_visible_groups(true);
    }

    /// Synchronize selection against the current overview in O(N + S) using a `HashSet`.
    #[cfg(test)]
    pub(crate) fn sync_selection_with_paths(&mut self, allowed_paths: &HashSet<PathBuf>) {
        let Some(mut overview) = self.overview.take() else {
            self.selected.clear();
            self.totals = SelectionTotals::default();
            return;
        };
        let to_unselect: Vec<usize> = overview
            .files
            .iter()
            .enumerate()
            .filter_map(|(idx, file)| {
                (self.selected.get(idx).copied().unwrap_or(false)
                    && !allowed_paths.contains(&file.path))
                .then_some(idx)
            })
            .collect();
        for idx in to_unselect {
            set_file_selected_in_arena(
                &mut overview,
                &mut self.selected,
                &mut self.totals,
                idx,
                false,
            );
        }
        self.overview = Some(overview);
    }

    pub(crate) fn begin_execution(&mut self, total: usize) {
        self.executing = true;
        self.last_result = None;
        self.notice = None;
        self.progress = Some(CleanupProgress {
            completed: 0,
            total,
            reclaimed_bytes: 0,
        });
    }

    pub(crate) fn update_progress(&mut self, progress: CleanupProgress) -> bool {
        if self.executing && self.progress != Some(progress) {
            self.progress = Some(progress);
            true
        } else {
            false
        }
    }

    pub(crate) fn finish_execution(&mut self, result: CleanupExecutionResult) {
        self.executing = false;
        self.progress = None;
        let remove_paths: HashSet<&Path> = result
            .items
            .iter()
            .filter(|item| {
                matches!(
                    item.status,
                    CleanupItemStatus::Removed | CleanupItemStatus::Skipped
                )
            })
            .map(|item| item.path.as_path())
            .collect();
        if !remove_paths.is_empty() {
            if let Some(mut overview) = self.overview.take() {
                let indices: Vec<usize> = overview
                    .files
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, file)| {
                        (self.selected.get(idx).copied().unwrap_or(false)
                            && remove_paths.contains(file.path.as_path()))
                        .then_some(idx)
                    })
                    .collect();
                for idx in indices {
                    set_file_selected_in_arena(
                        &mut overview,
                        &mut self.selected,
                        &mut self.totals,
                        idx,
                        false,
                    );
                }
                self.overview = Some(overview);
            }
        }
        self.last_result = Some(result);
    }

    pub(crate) fn dismiss_result(&mut self) {
        self.last_result = None;
    }

    pub(crate) fn toggle_warnings(&mut self) {
        self.warnings_expanded = !self.warnings_expanded;
    }

    pub(crate) fn set_notice(&mut self, message: String) {
        self.notice = Some(message);
    }

    pub(crate) fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    pub(crate) fn set_sort(&mut self, sort: CleanupSort) {
        if self.sort_mode == sort {
            return;
        }
        self.sort_mode = sort;
        self.rebuild_visible_groups(true);
        self.scroll_groups_to_top();
    }

    pub(crate) fn toggle_safety_filter(&mut self, filter: CleanupSafetyFilter) {
        let next = if filter != CleanupSafetyFilter::All && self.safety_filter == filter {
            CleanupSafetyFilter::All
        } else {
            filter
        };
        if self.safety_filter == next {
            return;
        }
        self.safety_filter = next;
        self.rebuild_visible_groups(true);
        self.scroll_groups_to_top();
    }

    pub(crate) fn set_search_query(&mut self, query: String) {
        if self.search_query == query {
            return;
        }
        self.search_query = query;
        self.rebuild_visible_groups(true);
        self.scroll_groups_to_top();
    }

    pub(crate) fn select_group(&mut self, group_id: &str) {
        if self.selected_group_id.as_deref() == Some(group_id) {
            return;
        }
        if self
            .overview
            .as_ref()
            .is_some_and(|overview| overview.group_index(group_id).is_some())
        {
            self.selected_group_id = Some(group_id.to_owned());
            self.rebuild_visible_tree();
            self.scroll_tree_to_top();
        }
    }

    pub(crate) fn toggle_dir_expanded(&mut self, group_index: usize, node_index: usize) {
        let Some(overview) = self.overview.as_mut() else {
            return;
        };
        let Some(group) = overview.groups.get_mut(group_index) else {
            return;
        };
        let Some(node) = group.nodes.get_mut(node_index) else {
            return;
        };
        if let TreeNodeKind::Dir { expanded, .. } = &mut node.kind {
            *expanded = !*expanded;
            self.rebuild_visible_tree();
        }
    }

    pub(crate) fn set_file_selected(&mut self, file_index: usize, next: bool) {
        let Some(overview) = self.overview.as_mut() else {
            return;
        };
        set_file_selected_in_arena(
            overview,
            &mut self.selected,
            &mut self.totals,
            file_index,
            next,
        );
    }

    pub(crate) fn toggle_node_selection(&mut self, group_index: usize, node_index: usize) {
        let Some(overview) = self.overview.as_mut() else {
            return;
        };
        toggle_node_in_arena(
            overview,
            &mut self.selected,
            &mut self.totals,
            group_index,
            node_index,
        );
    }

    pub(crate) fn toggle_group(&mut self, group_id: &str) {
        let Some(group_index) = self
            .overview
            .as_ref()
            .and_then(|overview| overview.group_index(group_id))
        else {
            return;
        };
        self.toggle_node_selection(group_index, 0);
    }

    pub(crate) fn select_safe(&mut self) {
        let Some(mut overview) = self.overview.take() else {
            return;
        };
        for idx in 0..overview.files.len() {
            let is_safe = overview.files[idx].safety_level == CleanupSafety::Safe;
            set_file_selected_in_arena(
                &mut overview,
                &mut self.selected,
                &mut self.totals,
                idx,
                is_safe,
            );
        }
        self.overview = Some(overview);
    }

    pub(crate) fn select_all(&mut self) {
        let Some(mut overview) = self.overview.take() else {
            return;
        };
        for idx in 0..overview.files.len() {
            set_file_selected_in_arena(
                &mut overview,
                &mut self.selected,
                &mut self.totals,
                idx,
                true,
            );
        }
        self.overview = Some(overview);
    }

    pub(crate) fn clear_selection(&mut self) {
        let Some(mut overview) = self.overview.take() else {
            return;
        };
        for idx in 0..overview.files.len() {
            set_file_selected_in_arena(
                &mut overview,
                &mut self.selected,
                &mut self.totals,
                idx,
                false,
            );
        }
        self.overview = Some(overview);
    }

    pub(crate) fn confirmation_summary(&self) -> CleanupConfirmationSummary {
        self.overview
            .as_ref()
            .map_or_else(CleanupConfirmationSummary::default, |overview| {
                overview.confirmation_summary(&self.selected)
            })
    }

    pub(crate) fn selected_group_open_dir(&self, group_id: &str) -> Option<PathBuf> {
        self.overview
            .as_ref()
            .and_then(|overview| overview.find_group(group_id))
            .and_then(|group| group.open_dir.clone())
    }

    fn rebuild_visible_groups(&mut self, auto_select_first: bool) {
        let Some(overview) = self.overview.as_ref() else {
            self.visible_group_indices.clear();
            self.visible_tree_rows.clear();
            self.selected_group_id = None;
            return;
        };
        overview.filtered_group_indices(
            self.sort_mode,
            self.safety_filter,
            &self.search_query,
            &mut self.visible_group_indices,
        );
        let still_visible = self.selected_group_id.as_deref().is_some_and(|id| {
            self.visible_group_indices
                .iter()
                .any(|&idx| overview.groups[idx].id == id)
        });
        let previous_id = self.selected_group_id.clone();
        if !still_visible {
            self.selected_group_id = if auto_select_first {
                self.visible_group_indices
                    .first()
                    .map(|&idx| overview.groups[idx].id.clone())
            } else {
                None
            };
        }
        self.rebuild_visible_tree();
        if previous_id != self.selected_group_id {
            self.scroll_tree_to_top();
        }
    }

    fn rebuild_visible_tree(&mut self) {
        self.visible_tree_rows.clear();
        let Some(overview) = self.overview.as_ref() else {
            return;
        };
        let Some(group_id) = self.selected_group_id.as_deref() else {
            return;
        };
        let Some(group) = overview.find_group(group_id) else {
            return;
        };
        group.flatten_visible(&mut self.visible_tree_rows);
    }

    fn scroll_groups_to_top(&self) {
        if !self.visible_group_indices.is_empty() {
            self.group_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
        }
    }

    fn scroll_tree_to_top(&self) {
        if !self.visible_tree_rows.is_empty() {
            self.tree_scroll
                .scroll_to_item_strict(0, ScrollStrategy::Top);
        }
    }

    pub(crate) fn render_button(&self, cx: &mut Context<WorkspaceView>) -> impl gpui::IntoElement {
        let open = self.open;
        Button::new("cleanup-plan-trigger")
            .small()
            .toggled(open)
            .when(open, |button| button.primary())
            .label("Cleanup Plan")
            .tooltip(if open {
                "Return to the Task list"
            } else {
                "Inspect and clean temporary artifacts across the Workspace"
            })
            .on_click(cx.listener(|view, _, _, cx| view.toggle_cleanup_plan(cx)))
    }

    pub(crate) fn render_pane(
        &self,
        workspace: Option<&Workspace>,
        can_execute: bool,
        search_input: &Entity<InputState>,
        cx: &mut Context<WorkspaceView>,
    ) -> AnyElement {
        let has_workspace = workspace.is_some();
        let repo_root = workspace.and_then(Workspace::repo_root);
        let header = self.render_header(has_workspace, can_execute, cx);
        let body = if !has_workspace {
            render::centered_message(
                "Workspace unavailable",
                "Configure the agent-workspace repository to inspect its Cleanup Plan.",
                cx,
            )
        } else if self.loading && self.overview.is_none() {
            render::centered_message(
                "Scanning Cleanup Candidates…",
                "Checking Workspace root cache/ & tmp/ and visible Task scratch directories.",
                cx,
            )
        } else if let Some(overview) = self.overview.as_ref() {
            self.render_master_detail(overview, repo_root, search_input, cx)
        } else {
            render::centered_message(
                "No Cleanup Plan loaded",
                "Click Refresh to compute Cleanup Candidates.",
                cx,
            )
        };
        let background = cx.theme().background;

        v_flex()
            .id("cleanup-plan-view")
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .bg(background)
            .child(header)
            .child(body)
            .into_any_element()
    }
}

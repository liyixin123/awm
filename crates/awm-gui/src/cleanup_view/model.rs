//! Compact Arena-backed data model, directory tree projection, incremental
//! selection accounting, and on-demand grouped confirmation summary for Cleanup Plan.

use std::{
    collections::{HashMap, HashSet},
    path::{Component, Path, PathBuf},
};

use awm_core::{
    workspace_cleanup_plan, CleanupCandidate, CleanupOptions, CleanupPlan, CleanupSafety,
    TaskStatus, TaskSummary, Workspace,
};

use crate::workspace_view::status_label;

pub(crate) const MAX_CONFIRMATION_PREVIEW: usize = 30;

/// Sort mode for the left-pane Cleanup Groups list.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum CleanupSort {
    #[default]
    LargestFirst,
    DateNewest,
    MostFiles,
}

impl CleanupSort {
    pub(crate) const ALL: [Self; 3] = [Self::LargestFirst, Self::DateNewest, Self::MostFiles];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::LargestFirst => "Largest first",
            Self::DateNewest => "Date newest",
            Self::MostFiles => "Most files",
        }
    }
}

/// Active safety filter controlled by the top summary cards.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum CleanupSafetyFilter {
    #[default]
    All,
    Safe,
    ReviewRequired,
}

impl CleanupSafetyFilter {
    pub(crate) fn matches_group(self, group: &CleanupGroup) -> bool {
        match self {
            Self::All => true,
            Self::Safe => group.summary.safe_count > 0,
            Self::ReviewRequired => group.summary.review_required_count > 0,
        }
    }
}

/// High-level grouping for Cleanup Candidates in the overview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CleanupGroupKind {
    /// Workspace root `cache/` or `tmp/` artifacts.
    Global,
    /// Task-level `tmp/` or `runs/*/scratch/` artifacts grouped by Trace.
    Task,
}

/// Count and byte totals split by safety level.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CleanupSummary {
    pub(crate) total_count: usize,
    pub(crate) total_bytes: u64,
    pub(crate) safe_count: usize,
    pub(crate) safe_bytes: u64,
    pub(crate) review_required_count: usize,
    pub(crate) review_required_bytes: u64,
}

impl CleanupSummary {
    pub(crate) fn add_item(&mut self, bytes: u64, safety_level: CleanupSafety) {
        self.total_count = self.total_count.saturating_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        match safety_level {
            CleanupSafety::Safe => {
                self.safe_count = self.safe_count.saturating_add(1);
                self.safe_bytes = self.safe_bytes.saturating_add(bytes);
            }
            CleanupSafety::ReviewRequired => {
                self.review_required_count = self.review_required_count.saturating_add(1);
                self.review_required_bytes = self.review_required_bytes.saturating_add(bytes);
            }
        }
    }

    pub(crate) fn merge(&mut self, other: Self) {
        self.total_count = self.total_count.saturating_add(other.total_count);
        self.total_bytes = self.total_bytes.saturating_add(other.total_bytes);
        self.safe_count = self.safe_count.saturating_add(other.safe_count);
        self.safe_bytes = self.safe_bytes.saturating_add(other.safe_bytes);
        self.review_required_count = self
            .review_required_count
            .saturating_add(other.review_required_count);
        self.review_required_bytes = self
            .review_required_bytes
            .saturating_add(other.review_required_bytes);
    }
}

/// Incrementally maintained global selection counters for O(1) header rendering.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct SelectionTotals {
    pub(crate) total_count: usize,
    pub(crate) total_bytes: u64,
    pub(crate) safe_count: usize,
    pub(crate) safe_bytes: u64,
    pub(crate) review_required_count: usize,
    pub(crate) review_required_bytes: u64,
    pub(crate) global_count: usize,
    pub(crate) task_count: usize,
}

impl SelectionTotals {
    pub(crate) fn is_empty(&self) -> bool {
        self.total_count == 0
    }

    pub(crate) fn has_review_required(&self) -> bool {
        self.review_required_count > 0
    }

    pub(crate) fn add_file(&mut self, bytes: u64, safety: CleanupSafety, kind: CleanupGroupKind) {
        self.total_count = self.total_count.saturating_add(1);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        match safety {
            CleanupSafety::Safe => {
                self.safe_count = self.safe_count.saturating_add(1);
                self.safe_bytes = self.safe_bytes.saturating_add(bytes);
            }
            CleanupSafety::ReviewRequired => {
                self.review_required_count = self.review_required_count.saturating_add(1);
                self.review_required_bytes = self.review_required_bytes.saturating_add(bytes);
            }
        }
        match kind {
            CleanupGroupKind::Global => {
                self.global_count = self.global_count.saturating_add(1);
            }
            CleanupGroupKind::Task => {
                self.task_count = self.task_count.saturating_add(1);
            }
        }
    }

    pub(crate) fn remove_file(
        &mut self,
        bytes: u64,
        safety: CleanupSafety,
        kind: CleanupGroupKind,
    ) {
        self.total_count = self.total_count.saturating_sub(1);
        self.total_bytes = self.total_bytes.saturating_sub(bytes);
        match safety {
            CleanupSafety::Safe => {
                self.safe_count = self.safe_count.saturating_sub(1);
                self.safe_bytes = self.safe_bytes.saturating_sub(bytes);
            }
            CleanupSafety::ReviewRequired => {
                self.review_required_count = self.review_required_count.saturating_sub(1);
                self.review_required_bytes = self.review_required_bytes.saturating_sub(bytes);
            }
        }
        match kind {
            CleanupGroupKind::Global => {
                self.global_count = self.global_count.saturating_sub(1);
            }
            CleanupGroupKind::Task => {
                self.task_count = self.task_count.saturating_sub(1);
            }
        }
    }
}

/// Tri-state check status for a group header or directory checkbox.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum GroupCheckState {
    None,
    Partial,
    All,
}

impl GroupCheckState {
    pub(crate) fn from_counts(selected: usize, total: usize) -> Self {
        if total == 0 || selected == 0 {
            Self::None
        } else if selected >= total {
            Self::All
        } else {
            Self::Partial
        }
    }
}

/// Single entry inside a confirmation group preview (either a coalesced directory
/// or an individual file).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ConfirmationEntryPreview {
    pub(crate) display_path: String,
    pub(crate) file_count: usize,
    pub(crate) bytes: u64,
    pub(crate) is_dir: bool,
}

/// Grouped confirmation preview entry built on demand for the confirm modal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ConfirmationGroupPreview {
    pub(crate) group_id: String,
    pub(crate) title: String,
    pub(crate) kind: CleanupGroupKind,
    pub(crate) safety_level: CleanupSafety,
    pub(crate) file_count: usize,
    pub(crate) bytes: u64,
    pub(crate) entries: Vec<ConfirmationEntryPreview>,
    pub(crate) overflow_entries: usize,
}

/// Summary and validated candidate payload for the cleanup confirmation dialog.
#[derive(Debug, Default)]
pub(crate) struct CleanupConfirmationSummary {
    pub(crate) total_count: usize,
    pub(crate) total_bytes: u64,
    pub(crate) safe_count: usize,
    pub(crate) safe_bytes: u64,
    pub(crate) review_required_count: usize,
    pub(crate) review_required_bytes: u64,
    pub(crate) global_count: usize,
    pub(crate) task_count: usize,
    pub(crate) group_previews: Vec<ConfirmationGroupPreview>,
    pub(crate) overflow_groups: usize,
    pub(crate) candidates: Vec<CleanupCandidate>,
}

impl CleanupConfirmationSummary {
    pub(crate) fn is_empty(&self) -> bool {
        self.total_count == 0
    }

    pub(crate) fn has_review_required(&self) -> bool {
        self.review_required_count > 0
    }
}

/// Compact leaf record stored once in `CleanupOverview::files`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CleanupFile {
    pub(crate) path: PathBuf,
    pub(crate) display_path: String,
    pub(crate) name: String,
    pub(crate) bytes: u64,
    pub(crate) safety_level: CleanupSafety,
    pub(crate) task_id: Option<String>,
    pub(crate) group_index: usize,
    pub(crate) parent_node: usize,
    core_reason: Option<String>,
}

impl CleanupFile {
    pub(crate) fn to_candidate(&self) -> CleanupCandidate {
        CleanupCandidate {
            path: self.path.clone(),
            bytes: self.bytes,
            safety_level: self.safety_level,
            task_id: self.task_id.clone(),
            reason: self.core_reason.clone(),
        }
    }
}

/// Payload specific to a directory or file node in a group's tree Arena.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum TreeNodeKind {
    Dir {
        name: String,
        rel_path: String,
        children: Vec<usize>,
        expanded: bool,
    },
    File {
        file_index: usize,
    },
}

/// Node in a `CleanupGroup`'s Arena tree with incrementally maintained counters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TreeNode {
    pub(crate) parent: Option<usize>,
    pub(crate) depth: usize,
    pub(crate) kind: TreeNodeKind,
    pub(crate) total_files: usize,
    pub(crate) total_bytes: u64,
    pub(crate) selected_files: usize,
    pub(crate) selected_bytes: u64,
}

impl TreeNode {
    pub(crate) fn check_state(&self) -> GroupCheckState {
        GroupCheckState::from_counts(self.selected_files, self.total_files)
    }
}

/// Group of related Cleanup Candidates owning a hierarchical directory tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CleanupGroup {
    pub(crate) kind: CleanupGroupKind,
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) subtitle: String,
    pub(crate) sort_date: String,
    pub(crate) safety_level: CleanupSafety,
    pub(crate) safety_reason: String,
    pub(crate) task_status: Option<TaskStatus>,
    pub(crate) open_dir: Option<PathBuf>,
    pub(crate) summary: CleanupSummary,
    pub(crate) selected_files: usize,
    pub(crate) selected_bytes: u64,
    /// Virtual root is always `nodes[0]`; its direct children sit at `depth == 0`.
    pub(crate) nodes: Vec<TreeNode>,
    search_key: String,
}

impl CleanupGroup {
    pub(crate) fn check_state(&self) -> GroupCheckState {
        GroupCheckState::from_counts(self.selected_files, self.summary.total_count)
    }

    pub(crate) fn matches_query(&self, query_lower: &str) -> bool {
        query_lower.is_empty() || self.search_key.contains(query_lower)
    }

    /// Flatten currently expanded nodes into a compact vector of node indices.
    pub(crate) fn flatten_visible(&self, out: &mut Vec<usize>) {
        out.clear();
        let Some(root) = self.nodes.first() else {
            return;
        };
        let TreeNodeKind::Dir { children, .. } = &root.kind else {
            return;
        };
        let mut stack: Vec<usize> = children.iter().rev().copied().collect();
        while let Some(node_idx) = stack.pop() {
            out.push(node_idx);
            if let TreeNodeKind::Dir {
                children,
                expanded: true,
                ..
            } = &self.nodes[node_idx].kind
            {
                for &child in children.iter().rev() {
                    stack.push(child);
                }
            }
        }
    }

    /// Build a coalesced preview of selected entries for the confirmation modal.
    fn collect_confirmation_entries(
        &self,
        files: &[CleanupFile],
        selected: &[bool],
        budget: usize,
    ) -> (Vec<ConfirmationEntryPreview>, usize) {
        let mut entries = Vec::new();
        let mut overflow = 0usize;
        let Some(root) = self.nodes.first() else {
            return (entries, overflow);
        };
        let TreeNodeKind::Dir { children, .. } = &root.kind else {
            return (entries, overflow);
        };

        let mut stack: Vec<usize> = children.iter().rev().copied().collect();
        while let Some(node_idx) = stack.pop() {
            let node = &self.nodes[node_idx];
            match &node.kind {
                TreeNodeKind::Dir {
                    rel_path,
                    children: dir_children,
                    ..
                } => {
                    if node.selected_files == 0 {
                        continue;
                    }
                    // Only subdirectories strictly inside a whitelisted scratch root
                    // may coalesce in execution; mirror that exact boundary here.
                    let can_preview_coalesce = node.selected_files == node.total_files
                        && node.total_files > 0
                        && is_coalesceable_preview_dir(self.kind, rel_path, node.depth);
                    if can_preview_coalesce {
                        if entries.len() < budget {
                            entries.push(ConfirmationEntryPreview {
                                display_path: format!("{rel_path}/"),
                                file_count: node.selected_files,
                                bytes: node.selected_bytes,
                                is_dir: true,
                            });
                        } else {
                            overflow = overflow.saturating_add(1);
                        }
                    } else {
                        for &child in dir_children.iter().rev() {
                            stack.push(child);
                        }
                    }
                }
                TreeNodeKind::File { file_index } => {
                    if !selected.get(*file_index).copied().unwrap_or(false) {
                        continue;
                    }
                    let file = &files[*file_index];
                    if entries.len() < budget {
                        entries.push(ConfirmationEntryPreview {
                            display_path: file.display_path.clone(),
                            file_count: 1,
                            bytes: file.bytes,
                            is_dir: false,
                        });
                    } else {
                        overflow = overflow.saturating_add(1);
                    }
                }
            }
        }
        (entries, overflow)
    }
}

/// Assembled, read-only Cleanup Plan overview using a flat file Arena and
/// per-group directory trees.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct CleanupOverview {
    pub(crate) groups: Vec<CleanupGroup>,
    pub(crate) files: Vec<CleanupFile>,
    pub(crate) group_index_by_id: HashMap<String, usize>,
    pub(crate) total_summary: CleanupSummary,
    pub(crate) global_summary: CleanupSummary,
    pub(crate) task_summary: CleanupSummary,
    pub(crate) max_group_bytes: u64,
    pub(crate) warnings: Vec<String>,
    pub(crate) filtered_task_count: usize,
    pub(crate) total_task_count: usize,
}

impl CleanupOverview {
    pub(crate) fn from_plan(
        workspace: &Workspace,
        visible_tasks: &[TaskSummary],
        total_task_count: usize,
        plan: CleanupPlan,
    ) -> Self {
        let repo_root = workspace.repo_root();
        let tasks_by_id: HashMap<&str, &TaskSummary> = visible_tasks
            .iter()
            .map(|task| (task.id.as_str(), task))
            .collect();

        struct GroupBuilder {
            group: CleanupGroup,
            dir_lookup: HashMap<String, usize>,
            file_indices: Vec<usize>,
        }

        impl GroupBuilder {
            fn new(mut group: CleanupGroup) -> Self {
                group.nodes.push(TreeNode {
                    parent: None,
                    depth: 0,
                    kind: TreeNodeKind::Dir {
                        name: String::new(),
                        rel_path: String::new(),
                        children: Vec::new(),
                        expanded: true,
                    },
                    total_files: 0,
                    total_bytes: 0,
                    selected_files: 0,
                    selected_bytes: 0,
                });
                Self {
                    group,
                    dir_lookup: HashMap::new(),
                    file_indices: Vec::new(),
                }
            }

            fn ensure_dir(
                &mut self,
                parent_idx: usize,
                name: &str,
                rel_path: &str,
                depth: usize,
            ) -> usize {
                if let Some(&existing) = self.dir_lookup.get(rel_path) {
                    return existing;
                }
                let node_idx = self.group.nodes.len();
                // Top-level scratch roots (depth 0: cache/, tmp/, runs/) stay expanded;
                // deeper subdirectories start collapsed by default.
                let expanded = depth == 0;
                self.group.nodes.push(TreeNode {
                    parent: Some(parent_idx),
                    depth,
                    kind: TreeNodeKind::Dir {
                        name: name.to_owned(),
                        rel_path: rel_path.to_owned(),
                        children: Vec::new(),
                        expanded,
                    },
                    total_files: 0,
                    total_bytes: 0,
                    selected_files: 0,
                    selected_bytes: 0,
                });
                if let TreeNodeKind::Dir { children, .. } = &mut self.group.nodes[parent_idx].kind {
                    children.push(node_idx);
                }
                self.dir_lookup.insert(rel_path.to_owned(), node_idx);
                node_idx
            }

            fn insert_file(&mut self, file_index: usize, parts: &[String], bytes: u64) -> usize {
                let mut parent_idx = 0usize;
                let mut rel = String::new();
                if parts.len() > 1 {
                    for (depth, segment) in parts[..parts.len() - 1].iter().enumerate() {
                        if !rel.is_empty() {
                            rel.push('/');
                        }
                        rel.push_str(segment);
                        parent_idx = self.ensure_dir(parent_idx, segment, &rel, depth);
                    }
                }
                let depth = parts.len().saturating_sub(1);
                let node_idx = self.group.nodes.len();
                self.group.nodes.push(TreeNode {
                    parent: Some(parent_idx),
                    depth,
                    kind: TreeNodeKind::File { file_index },
                    total_files: 1,
                    total_bytes: bytes,
                    selected_files: 0,
                    selected_bytes: 0,
                });
                if let TreeNodeKind::Dir { children, .. } = &mut self.group.nodes[parent_idx].kind {
                    children.push(node_idx);
                }
                let mut cursor = Some(parent_idx);
                while let Some(idx) = cursor {
                    let node = &mut self.group.nodes[idx];
                    node.total_files = node.total_files.saturating_add(1);
                    node.total_bytes = node.total_bytes.saturating_add(bytes);
                    cursor = node.parent;
                }
                self.file_indices.push(file_index);
                parent_idx
            }

            fn sort_tree(&mut self, files: &[CleanupFile]) {
                let node_count = self.group.nodes.len();
                for node_idx in 0..node_count {
                    let mut children = match &mut self.group.nodes[node_idx].kind {
                        TreeNodeKind::Dir { children, .. } => std::mem::take(children),
                        TreeNodeKind::File { .. } => continue,
                    };
                    children.sort_by(|&a, &b| {
                        let na = &self.group.nodes[a];
                        let nb = &self.group.nodes[b];
                        nb.total_bytes
                            .cmp(&na.total_bytes)
                            .then_with(|| {
                                let a_is_dir = matches!(na.kind, TreeNodeKind::Dir { .. });
                                let b_is_dir = matches!(nb.kind, TreeNodeKind::Dir { .. });
                                b_is_dir.cmp(&a_is_dir)
                            })
                            .then_with(|| node_name(na, files).cmp(node_name(nb, files)))
                    });
                    if let TreeNodeKind::Dir { children: slot, .. } =
                        &mut self.group.nodes[node_idx].kind
                    {
                        *slot = children;
                    }
                }
            }
        }

        let mut builders: Vec<GroupBuilder> = Vec::new();
        let mut group_index_by_id: HashMap<String, usize> = HashMap::new();
        let mut files: Vec<CleanupFile> = Vec::with_capacity(plan.candidates.len());

        for candidate in plan.candidates {
            let (group_index, parts, display_path, name) = match candidate.task_id.as_deref() {
                None => {
                    let (dir_name, title, subtitle, parts, display_path, reason) =
                        classify_global_candidate(repo_root, &candidate.path);
                    let id = format!("global:{dir_name}");
                    let idx = match group_index_by_id.get(&id).copied() {
                        Some(idx) => idx,
                        None => {
                            let idx = builders.len();
                            let open_dir = repo_root.map(|root| root.join(dir_name));
                            let search_key =
                                format!("{} {} {}", title, subtitle, id).to_lowercase();
                            builders.push(GroupBuilder::new(CleanupGroup {
                                kind: CleanupGroupKind::Global,
                                id: id.clone(),
                                title: title.into(),
                                subtitle: subtitle.into(),
                                sort_date: String::new(),
                                safety_level: CleanupSafety::Safe,
                                safety_reason: reason.into(),
                                task_status: None,
                                open_dir,
                                summary: CleanupSummary::default(),
                                selected_files: 0,
                                selected_bytes: 0,
                                nodes: Vec::new(),
                                search_key,
                            }));
                            group_index_by_id.insert(id, idx);
                            idx
                        }
                    };
                    let name = parts
                        .last()
                        .cloned()
                        .unwrap_or_else(|| display_path.clone());
                    (idx, parts, display_path, name)
                }
                Some(task_id) => {
                    let task = tasks_by_id.get(task_id).copied();
                    let parts = task
                        .and_then(|task| relative_parts(&task.trace_dir, &candidate.path))
                        .or_else(|| {
                            repo_root.and_then(|root| relative_parts(root, &candidate.path))
                        })
                        .unwrap_or_else(|| vec![candidate.path.display().to_string()]);
                    let display_path = parts.join("/");
                    let name = parts
                        .last()
                        .cloned()
                        .unwrap_or_else(|| display_path.clone());
                    let idx = match group_index_by_id.get(task_id).copied() {
                        Some(idx) => idx,
                        None => {
                            let idx = builders.len();
                            let safety_level = task.map_or(candidate.safety_level, |task| {
                                CleanupSafety::for_task(&task.status)
                            });
                            let safety_reason = task_safety_reason(
                                safety_level,
                                task.map(|t| &t.status),
                                candidate.reason.as_deref(),
                            );
                            let (title, subtitle, sort_date, task_status, open_dir) = match task {
                                Some(task) => (
                                    task.title.clone(),
                                    format!(
                                        "{} · {} · {}",
                                        task.date,
                                        task.id,
                                        status_label(&task.status)
                                    ),
                                    task.date.clone(),
                                    Some(task.status.clone()),
                                    Some(task_open_directory(task)),
                                ),
                                None => (
                                    task_id.to_owned(),
                                    task_id.to_owned(),
                                    String::new(),
                                    None,
                                    None,
                                ),
                            };
                            let search_key =
                                format!("{} {} {}", title, task_id, sort_date).to_lowercase();
                            builders.push(GroupBuilder::new(CleanupGroup {
                                kind: CleanupGroupKind::Task,
                                id: task_id.to_owned(),
                                title,
                                subtitle,
                                sort_date,
                                safety_level,
                                safety_reason,
                                task_status,
                                open_dir,
                                summary: CleanupSummary::default(),
                                selected_files: 0,
                                selected_bytes: 0,
                                nodes: Vec::new(),
                                search_key,
                            }));
                            group_index_by_id.insert(task_id.to_owned(), idx);
                            idx
                        }
                    };
                    (idx, parts, display_path, name)
                }
            };

            let file_index = files.len();
            let builder = &mut builders[group_index];
            builder
                .group
                .summary
                .add_item(candidate.bytes, candidate.safety_level);
            if candidate.safety_level == CleanupSafety::ReviewRequired
                && builder.group.safety_level == CleanupSafety::Safe
            {
                builder.group.safety_level = CleanupSafety::ReviewRequired;
                if let Some(reason) = candidate.reason.as_deref() {
                    builder.group.safety_reason = reason.to_owned();
                }
            }
            let parent_node = builder.insert_file(file_index, &parts, candidate.bytes);
            files.push(CleanupFile {
                path: candidate.path,
                display_path,
                name,
                bytes: candidate.bytes,
                safety_level: candidate.safety_level,
                task_id: candidate.task_id,
                group_index,
                parent_node,
                core_reason: candidate.reason,
            });
        }

        let mut global_summary = CleanupSummary::default();
        let mut task_summary = CleanupSummary::default();
        let mut max_group_bytes = 0u64;
        let mut groups = Vec::with_capacity(builders.len());

        for mut builder in builders {
            builder.sort_tree(&files);
            let group = builder.group;
            max_group_bytes = max_group_bytes.max(group.summary.total_bytes);
            match group.kind {
                CleanupGroupKind::Global => global_summary.merge(group.summary),
                CleanupGroupKind::Task => task_summary.merge(group.summary),
            }
            groups.push(group);
        }

        let mut total_summary = global_summary;
        total_summary.merge(task_summary);

        let mut warnings = workspace.warnings.clone();
        warnings.extend(plan.warnings);
        warnings.sort();
        warnings.dedup();

        Self {
            groups,
            files,
            group_index_by_id,
            total_summary,
            global_summary,
            task_summary,
            max_group_bytes,
            warnings,
            filtered_task_count: visible_tasks.len(),
            total_task_count,
        }
    }

    pub(crate) fn group_index(&self, group_id: &str) -> Option<usize> {
        self.group_index_by_id.get(group_id).copied()
    }

    pub(crate) fn find_group(&self, group_id: &str) -> Option<&CleanupGroup> {
        self.group_index(group_id).map(|idx| &self.groups[idx])
    }

    /// Sort and filter group indices according to active preferences.
    pub(crate) fn filtered_group_indices(
        &self,
        sort: CleanupSort,
        safety_filter: CleanupSafetyFilter,
        query: &str,
        out: &mut Vec<usize>,
    ) {
        out.clear();
        let query_lower = query.trim().to_lowercase();
        for (idx, group) in self.groups.iter().enumerate() {
            if safety_filter.matches_group(group) && group.matches_query(&query_lower) {
                out.push(idx);
            }
        }
        out.sort_by(|&a, &b| {
            let ga = &self.groups[a];
            let gb = &self.groups[b];
            match sort {
                CleanupSort::LargestFirst => gb
                    .summary
                    .total_bytes
                    .cmp(&ga.summary.total_bytes)
                    .then_with(|| ga.id.cmp(&gb.id)),
                CleanupSort::DateNewest => {
                    let a_global = ga.kind == CleanupGroupKind::Global;
                    let b_global = gb.kind == CleanupGroupKind::Global;
                    b_global
                        .cmp(&a_global)
                        .then_with(|| gb.sort_date.cmp(&ga.sort_date))
                        .then_with(|| gb.summary.total_bytes.cmp(&ga.summary.total_bytes))
                        .then_with(|| ga.id.cmp(&gb.id))
                }
                CleanupSort::MostFiles => gb
                    .summary
                    .total_count
                    .cmp(&ga.summary.total_count)
                    .then_with(|| gb.summary.total_bytes.cmp(&ga.summary.total_bytes))
                    .then_with(|| ga.id.cmp(&gb.id)),
            }
        });
    }

    /// Build the grouped confirmation summary on demand from the compact selection vector.
    pub(crate) fn confirmation_summary(&self, selected: &[bool]) -> CleanupConfirmationSummary {
        let mut summary = CleanupConfirmationSummary::default();
        let mut ordered_groups: Vec<usize> = self
            .groups
            .iter()
            .enumerate()
            .filter_map(|(idx, group)| (group.selected_files > 0).then_some(idx))
            .collect();

        // Surface Review Required groups first, then largest byte total first.
        ordered_groups.sort_by(|&a, &b| {
            let ga = &self.groups[a];
            let gb = &self.groups[b];
            let a_risky = ga.safety_level == CleanupSafety::ReviewRequired;
            let b_risky = gb.safety_level == CleanupSafety::ReviewRequired;
            b_risky
                .cmp(&a_risky)
                .then_with(|| gb.selected_bytes.cmp(&ga.selected_bytes))
                .then_with(|| ga.id.cmp(&gb.id))
        });

        let mut remaining_budget = MAX_CONFIRMATION_PREVIEW;
        for group_idx in ordered_groups {
            let group = &self.groups[group_idx];
            if remaining_budget == 0 {
                summary.overflow_groups = summary.overflow_groups.saturating_add(1);
                continue;
            }
            let (entries, overflow_entries) =
                group.collect_confirmation_entries(&self.files, selected, remaining_budget);
            remaining_budget = remaining_budget.saturating_sub(entries.len());
            summary.group_previews.push(ConfirmationGroupPreview {
                group_id: group.id.clone(),
                title: group.title.clone(),
                kind: group.kind,
                safety_level: group.safety_level,
                file_count: group.selected_files,
                bytes: group.selected_bytes,
                entries,
                overflow_entries,
            });
        }

        for (file_idx, file) in self.files.iter().enumerate() {
            if !selected.get(file_idx).copied().unwrap_or(false) {
                continue;
            }
            let kind = self.groups[file.group_index].kind;
            summary.total_count = summary.total_count.saturating_add(1);
            summary.total_bytes = summary.total_bytes.saturating_add(file.bytes);
            match file.safety_level {
                CleanupSafety::Safe => {
                    summary.safe_count = summary.safe_count.saturating_add(1);
                    summary.safe_bytes = summary.safe_bytes.saturating_add(file.bytes);
                }
                CleanupSafety::ReviewRequired => {
                    summary.review_required_count = summary.review_required_count.saturating_add(1);
                    summary.review_required_bytes =
                        summary.review_required_bytes.saturating_add(file.bytes);
                }
            }
            match kind {
                CleanupGroupKind::Global => {
                    summary.global_count = summary.global_count.saturating_add(1);
                }
                CleanupGroupKind::Task => {
                    summary.task_count = summary.task_count.saturating_add(1);
                }
            }
            summary.candidates.push(file.to_candidate());
        }

        summary
    }
}

/// Apply a single file's selection change to the Arena, updating all ancestor
/// directory counters, the owning group counter, and global `SelectionTotals`.
pub(crate) fn set_file_selected_in_arena(
    overview: &mut CleanupOverview,
    selected: &mut [bool],
    totals: &mut SelectionTotals,
    file_index: usize,
    next: bool,
) {
    let Some(slot) = selected.get_mut(file_index) else {
        return;
    };
    if *slot == next {
        return;
    }
    *slot = next;
    let file = &overview.files[file_index];
    let bytes = file.bytes;
    let safety = file.safety_level;
    let group_index = file.group_index;
    let parent_node = file.parent_node;

    let group = &mut overview.groups[group_index];
    let kind = group.kind;
    if next {
        group.selected_files = group.selected_files.saturating_add(1);
        group.selected_bytes = group.selected_bytes.saturating_add(bytes);
        totals.add_file(bytes, safety, kind);
    } else {
        group.selected_files = group.selected_files.saturating_sub(1);
        group.selected_bytes = group.selected_bytes.saturating_sub(bytes);
        totals.remove_file(bytes, safety, kind);
    }

    let mut cursor = Some(parent_node);
    while let Some(node_idx) = cursor {
        let node = &mut group.nodes[node_idx];
        if next {
            node.selected_files = node.selected_files.saturating_add(1);
            node.selected_bytes = node.selected_bytes.saturating_add(bytes);
        } else {
            node.selected_files = node.selected_files.saturating_sub(1);
            node.selected_bytes = node.selected_bytes.saturating_sub(bytes);
        }
        cursor = node.parent;
    }
}

/// Toggle all files under `node_idx` within `group_index`, propagating exact
/// deltas up to ancestors, the group, and global totals in O(subtree).
pub(crate) fn toggle_node_in_arena(
    overview: &mut CleanupOverview,
    selected: &mut [bool],
    totals: &mut SelectionTotals,
    group_index: usize,
    node_idx: usize,
) {
    let Some(group) = overview.groups.get(group_index) else {
        return;
    };
    let Some(node) = group.nodes.get(node_idx) else {
        return;
    };
    let next = node.check_state() != GroupCheckState::All;
    let mut stack = vec![node_idx];
    let mut leaves = Vec::new();
    while let Some(idx) = stack.pop() {
        match &group.nodes[idx].kind {
            TreeNodeKind::Dir { children, .. } => {
                stack.extend(children.iter().copied());
            }
            TreeNodeKind::File { file_index } => {
                leaves.push(*file_index);
            }
        }
    }
    for file_index in leaves {
        set_file_selected_in_arena(overview, selected, totals, file_index, next);
    }
}

/// Compute a read-only Cleanup Plan overview including both `Safe` and
/// `Review Required` candidates for the Workspace global roots and visible Tasks.
pub(crate) fn build_cleanup_overview(
    workspace: &Workspace,
    visible_tasks: &[TaskSummary],
    total_task_count: usize,
) -> CleanupOverview {
    let plan = workspace_cleanup_plan(
        workspace,
        visible_tasks,
        &CleanupOptions {
            month: None,
            min_bytes: 0,
            include_risky: true,
        },
    );
    CleanupOverview::from_plan(workspace, visible_tasks, total_task_count, plan)
}

pub(crate) fn safety_label(level: CleanupSafety) -> &'static str {
    match level {
        CleanupSafety::Safe => "Safe",
        CleanupSafety::ReviewRequired => "Review Required",
    }
}

fn is_coalesceable_preview_dir(kind: CleanupGroupKind, rel_path: &str, depth: usize) -> bool {
    match kind {
        CleanupGroupKind::Global => depth >= 1,
        CleanupGroupKind::Task => {
            (rel_path.starts_with("tmp/") && depth >= 1)
                || (rel_path.starts_with("runs/") && depth >= 3)
        }
    }
}

fn node_name<'a>(node: &'a TreeNode, files: &'a [CleanupFile]) -> &'a str {
    match &node.kind {
        TreeNodeKind::Dir { name, .. } => name.as_str(),
        TreeNodeKind::File { file_index } => files[*file_index].name.as_str(),
    }
}

fn task_safety_reason(
    safety_level: CleanupSafety,
    status: Option<&TaskStatus>,
    core_reason: Option<&str>,
) -> String {
    if let Some(reason) = core_reason {
        return reason.to_owned();
    }
    match (safety_level, status) {
        (CleanupSafety::Safe, Some(status)) => format!(
            "Task status is {}; eligible for cleanup review.",
            status_label(status)
        ),
        (CleanupSafety::Safe, None) => {
            "Task is completed or archived; eligible for cleanup review.".into()
        }
        (CleanupSafety::ReviewRequired, Some(status)) => format!(
            "Task status is {}; its scratch files may still be needed.",
            status_label(status)
        ),
        (CleanupSafety::ReviewRequired, None) => {
            "Task is active or unfinished; review carefully before cleanup.".into()
        }
    }
}

fn task_open_directory(task: &TaskSummary) -> PathBuf {
    let tmp = task.trace_dir.join("tmp");
    if tmp.is_dir() {
        return tmp;
    }
    let runs_dir = task.trace_dir.join("runs");
    if let Ok(entries) = std::fs::read_dir(&runs_dir) {
        let mut scratch_dirs: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|entry| {
                let scratch = entry.path().join("scratch");
                scratch.is_dir().then_some(scratch)
            })
            .collect();
        scratch_dirs.sort_unstable();
        if let Some(first) = scratch_dirs.into_iter().next() {
            return first;
        }
    }
    task.trace_dir.clone()
}

fn classify_global_candidate(
    repo_root: Option<&Path>,
    path: &Path,
) -> (
    &'static str,
    &'static str,
    &'static str,
    Vec<String>,
    String,
    &'static str,
) {
    if let Some(root) = repo_root {
        if let Some(parts) = relative_parts(root, path) {
            let display = parts.join("/");
            if parts.first().map(String::as_str) == Some("cache") {
                return (
                    "cache",
                    "Workspace / cache",
                    "Global scratch directory (cache/)",
                    parts,
                    display,
                    "Global cache/ scratch artifacts are safe to reclaim.",
                );
            }
            if parts.first().map(String::as_str) == Some("tmp") {
                return (
                    "tmp",
                    "Workspace / tmp",
                    "Global scratch directory (tmp/)",
                    parts,
                    display,
                    "Global tmp/ scratch artifacts are safe to reclaim.",
                );
            }
            return (
                "other",
                "Workspace / global",
                "Global scratch directory",
                parts,
                display,
                "Workspace root scratch artifacts are safe to reclaim.",
            );
        }
    }
    let display = path.display().to_string();
    (
        "other",
        "Workspace / global",
        "Global scratch directory",
        vec![display.clone()],
        display,
        "Workspace root scratch artifacts are safe to reclaim.",
    )
}

fn relative_parts(base: &Path, path: &Path) -> Option<Vec<String>> {
    let relative = path.strip_prefix(base).ok()?;
    let parts: Vec<String> = relative
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

pub(crate) fn relative_display_path(base: &Path, path: &Path) -> Option<String> {
    relative_parts(base, path).map(|parts| parts.join("/"))
}

pub(crate) fn selected_path_set(
    overview: Option<&CleanupOverview>,
    selected: &[bool],
) -> HashSet<PathBuf> {
    let mut paths = HashSet::new();
    if let Some(overview) = overview {
        for (idx, file) in overview.files.iter().enumerate() {
            if selected.get(idx).copied().unwrap_or(false) {
                paths.insert(file.path.clone());
            }
        }
    }
    paths
}

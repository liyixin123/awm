use crate::files::existing_directory;
use crate::scratch::{reclaimable_bytes, GLOBAL_SCRATCH};
use crate::tags::tag_key;
use crate::{
    load_tag_dictionary, TagColor, TagDictionary, TaskSource, TaskStatus, TaskSummary, Workspace,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default, Serialize)]
pub struct WorkspaceStats {
    pub total_tasks: usize,
    pub untagged_tasks: usize,
    pub by_tag: Vec<TagStat>,
    pub by_source: TaskSourceCounts,
    pub by_status: TaskStatusCounts,
    pub task_bytes: TaskBytes,
    pub global_scratch: GlobalScratch,
}

#[derive(Debug, Default, Serialize)]
pub struct TaskSourceCounts {
    pub trace: usize,
    pub workflow: usize,
    pub linked: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct TaskStatusCounts {
    pub pending: usize,
    pub in_progress: usize,
    pub blocked: usize,
    pub completed: usize,
    pub archived: usize,
    pub unknown: usize,
}

impl TaskStatusCounts {
    fn add(&mut self, status: &TaskStatus) {
        match status {
            TaskStatus::Pending => self.pending += 1,
            TaskStatus::InProgress => self.in_progress += 1,
            TaskStatus::Blocked => self.blocked += 1,
            TaskStatus::Completed => self.completed += 1,
            TaskStatus::Archived => self.archived += 1,
            TaskStatus::Unknown(_) => self.unknown += 1,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct TagStat {
    pub tag: String,
    pub group_id: Option<String>,
    pub count: usize,
    pub by_status: TaskStatusCounts,
}

#[derive(Clone, Debug, Serialize)]
pub struct TagGroupStats {
    pub group_id: Option<String>,
    pub label: String,
    pub color: Option<TagColor>,
    pub task_count: usize,
    pub tags: Vec<TagStat>,
}

impl TagStat {
    /// Fraction of the selected Tasks that have this tag, in the range 0..=1.
    pub fn task_share(&self, total_tasks: usize) -> f64 {
        task_share(self.count, total_tasks)
    }
}

impl TagGroupStats {
    /// Fraction of the selected Tasks that have at least one tag in this group.
    pub fn task_share(&self, total_tasks: usize) -> f64 {
        task_share(self.task_count, total_tasks)
    }
}

fn task_share(count: usize, total_tasks: usize) -> f64 {
    if total_tasks == 0 {
        0.0
    } else {
        count as f64 / total_tasks as f64
    }
}

#[derive(Debug, Default, Serialize)]
pub struct TaskBytes {
    pub final_bytes: u64,
    pub raw_bytes: u64,
    pub tmp_bytes: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct GlobalScratch {
    pub cache_bytes: u64,
    pub tmp_bytes: u64,
}

#[derive(Debug, Default)]
pub struct StatsResult {
    pub stats: WorkspaceStats,
    pub warnings: Vec<String>,
    dictionary: TagDictionary,
    groups: Vec<TagGroupStats>,
}

impl StatsResult {
    /// Usage only, in dictionary order with free tags last.
    pub fn tag_groups(&self) -> &[TagGroupStats] {
        &self.groups
    }

    /// Usage plus dictionary recommendations, including tags with zero usage.
    pub fn tag_catalog(&self) -> Vec<TagGroupStats> {
        let mut used: HashMap<_, _> = self
            .groups
            .iter()
            .map(|group| (group.group_id.as_deref(), group))
            .collect();
        let mut catalog = Vec::new();
        for group in self.dictionary.groups() {
            let mut entry = used
                .remove(&Some(group.id.as_str()))
                .cloned()
                .unwrap_or_else(|| TagGroupStats {
                    group_id: Some(group.id.clone()),
                    label: group.label.clone(),
                    color: Some(group.color),
                    task_count: 0,
                    tags: Vec::new(),
                });
            let seen: HashSet<_> = entry.tags.iter().map(|tag| tag_key(&tag.tag)).collect();
            entry.tags.extend(
                group
                    .tags
                    .iter()
                    .filter(|tag| !seen.contains(&tag_key(&tag.name)))
                    .map(|tag| TagStat {
                        tag: tag.name.clone(),
                        group_id: Some(group.id.clone()),
                        count: 0,
                        by_status: TaskStatusCounts::default(),
                    }),
            );
            catalog.push(entry);
        }
        catalog.extend(used.remove(&None).cloned());
        catalog
    }
}

/// Summarizes the selected Tasks and measures global scratch for the Workspace.
pub fn workspace_stats<'a>(
    workspace: &Workspace,
    tasks: impl IntoIterator<Item = &'a TaskSummary>,
) -> StatsResult {
    let mut result = StatsResult::default();
    result.dictionary = if let Some(dictionary) = &workspace.tag_dictionary {
        dictionary.clone()
    } else {
        let loaded = load_tag_dictionary(workspace);
        result.warnings = loaded.warnings;
        loaded.dictionary
    };
    let mut by_tag: HashMap<String, TagStat> = HashMap::new();
    let mut group_counts = HashMap::new();
    let stats = &mut result.stats;
    for task in tasks {
        stats.total_tasks += 1;
        match task.source {
            TaskSource::Trace => stats.by_source.trace += 1,
            TaskSource::Workflow => stats.by_source.workflow += 1,
            TaskSource::Linked => stats.by_source.linked += 1,
        }
        stats.by_status.add(&task.status);
        if task.tags.is_empty() {
            stats.untagged_tasks += 1;
        }
        let mut seen_tags = HashSet::new();
        let mut seen_groups = HashSet::new();
        for tag in &task.tags {
            let key = tag_key(tag);
            if !seen_tags.insert(key.clone()) {
                continue;
            }
            let registered = result.dictionary.lookup(tag);
            let group_id = registered.map(|(group, _)| group.id.as_str());
            let entry = by_tag.entry(key).or_insert_with(|| TagStat {
                tag: registered
                    .map_or(tag, |(_, definition)| &definition.name)
                    .clone(),
                group_id: group_id.map(str::to_owned),
                count: 0,
                by_status: TaskStatusCounts::default(),
            });
            if registered.is_none() && tag < &entry.tag {
                entry.tag.clone_from(tag);
            }
            entry.count += 1;
            entry.by_status.add(&task.status);
            if seen_groups.insert(group_id) {
                *group_counts.entry(group_id).or_insert(0) += 1;
            }
        }
        stats.task_bytes.final_bytes = stats
            .task_bytes
            .final_bytes
            .saturating_add(task.final_bytes);
        stats.task_bytes.raw_bytes = stats.task_bytes.raw_bytes.saturating_add(task.raw_bytes);
        stats.task_bytes.tmp_bytes = stats.task_bytes.tmp_bytes.saturating_add(task.tmp_bytes);
    }
    stats.by_tag = by_tag.into_values().collect();
    stats
        .by_tag
        .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
    let mut grouped: HashMap<_, Vec<_>> = HashMap::new();
    for tag in &stats.by_tag {
        grouped
            .entry(tag.group_id.as_deref())
            .or_default()
            .push(tag.clone());
    }
    for group in result.dictionary.groups() {
        if let Some(tags) = grouped.remove(&Some(group.id.as_str())) {
            result.groups.push(TagGroupStats {
                group_id: Some(group.id.clone()),
                label: group.label.clone(),
                color: Some(group.color),
                task_count: group_counts[&Some(group.id.as_str())],
                tags,
            });
        }
    }
    if let Some(tags) = grouped.remove(&None) {
        result.groups.push(TagGroupStats {
            group_id: None,
            label: "其他".into(),
            color: None,
            task_count: group_counts[&None],
            tags,
        });
    }
    if let Some(root) = workspace
        .repo_root()
        .filter(|root| existing_directory(root, &mut result.warnings))
    {
        let [cache_bytes, tmp_bytes] =
            GLOBAL_SCRATCH.map(|name| reclaimable_bytes(&root.join(name), &mut result.warnings));
        stats.global_scratch = GlobalScratch {
            cache_bytes,
            tmp_bytes,
        };
    }
    result
}

#[cfg(test)]
mod tests;

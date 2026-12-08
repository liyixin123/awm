use crate::metadata_edit::{edit_readme, MetadataEditError as TagEditError};
use crate::tags::{tag_key, tag_union, validate_tag};
use crate::{TaskSummary, Workspace};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub enum TagEditOp {
    Add(Vec<String>),
    Remove(Vec<String>),
    Set(Vec<String>),
}

#[derive(Clone, Debug, Serialize)]
pub struct TagEditResult {
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub updated_at: String,
    pub written_paths: Vec<PathBuf>,
}

/// Atomically updates tags and the modification timestamp in the current README.
pub fn update_task_tags(
    workspace: &Workspace,
    task: &TaskSummary,
    op: TagEditOp,
) -> Result<TagEditResult, TagEditError> {
    let ((before, after), updated_at, readme_path) =
        edit_readme(workspace, task, "tags", |header, text, time, path| {
            let mut warnings = Vec::new();
            let before = header
                .fields
                .iter()
                .find(|field| field.key == "tags")
                .map(|field| field.tags(&mut warnings))
                .unwrap_or_default();
            if let Some(warning) = warnings.into_iter().next() {
                return Err(TagEditError::invalid(path, warning));
            }

            let after = apply(&before, op, path)?;
            let new_readme = header
                .write_tags(text, &after, time)
                .map_err(|error| TagEditError::invalid(path, error))?;
            Ok(((before, after), new_readme))
        })?;

    Ok(TagEditResult {
        before,
        after,
        updated_at,
        written_paths: vec![readme_path],
    })
}

fn apply(before: &[String], op: TagEditOp, path: &Path) -> Result<Vec<String>, TagEditError> {
    let input = match &op {
        TagEditOp::Add(tags) | TagEditOp::Remove(tags) | TagEditOp::Set(tags) => tags,
    };
    let tags = input
        .iter()
        .map(|tag| {
            validate_tag(tag).map(str::to_owned).map_err(|reason| {
                TagEditError::new(
                    "invalid_tag",
                    Some(path),
                    format!("invalid tag {tag:?}: {reason}"),
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(match op {
        TagEditOp::Add(_) => tag_union(before.iter().cloned(), tags),
        TagEditOp::Set(_) => tag_union(tags, []),
        TagEditOp::Remove(_) => {
            let removed: HashSet<_> = tags.iter().map(|tag| tag_key(tag)).collect();
            before
                .iter()
                .filter(|tag| !removed.contains(&tag_key(tag)))
                .cloned()
                .collect()
        }
    })
}

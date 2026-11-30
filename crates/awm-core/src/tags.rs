use crate::Workspace;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TagColor {
    Blue,
    Emerald,
    Amber,
    Violet,
    Rose,
    Slate,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TagDefinition {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TagGroup {
    pub id: String,
    pub label: String,
    pub description: String,
    pub exclusive_hint: bool,
    pub color: TagColor,
    pub tags: Vec<TagDefinition>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TagDictionary {
    schema_version: u32,
    groups: Vec<TagGroup>,
    #[serde(skip)]
    index: HashMap<String, (usize, usize)>,
}

impl Default for TagDictionary {
    fn default() -> Self {
        Self {
            schema_version: 1,
            groups: Vec::new(),
            index: HashMap::new(),
        }
    }
}

impl TagDictionary {
    pub fn groups(&self) -> &[TagGroup] {
        &self.groups
    }

    pub fn group_for(&self, tag: &str) -> Option<&TagGroup> {
        self.lookup(tag).map(|(group, _)| group)
    }

    pub fn definition_for(&self, tag: &str) -> Option<&TagDefinition> {
        self.lookup(tag).map(|(_, definition)| definition)
    }

    pub(crate) fn lookup(&self, tag: &str) -> Option<(&TagGroup, &TagDefinition)> {
        let &(group, tag) = self.index.get(&tag_key(tag))?;
        Some((&self.groups[group], &self.groups[group].tags[tag]))
    }
}

#[derive(Debug, Default)]
pub struct TagDictionaryLoad {
    pub dictionary: TagDictionary,
    pub warnings: Vec<String>,
}

/// Loads the current on-disk dictionary. A missing dictionary is valid.
pub fn load_tag_dictionary(workspace: &Workspace) -> TagDictionaryLoad {
    let mut result = TagDictionaryLoad::default();
    let Some(root) = workspace.repo_root() else {
        return result;
    };
    let path = root.join("config/tags.json");
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => return result,
        Err(error) => {
            result
                .warnings
                .push(format!("Cannot read {}: {error}", path.display()));
            return result;
        }
    };
    match parse_dictionary(contents.trim_start_matches('\u{feff}')) {
        Ok(dictionary) => result.dictionary = dictionary,
        Err(error) => result
            .warnings
            .push(format!("Invalid {}: {error}", path.display())),
    }
    result
}

fn parse_dictionary(contents: &str) -> Result<TagDictionary, String> {
    #[derive(Deserialize)]
    struct Config {
        schema_version: u32,
        groups: Vec<TagGroup>,
    }
    let Config {
        schema_version,
        mut groups,
    } = serde_json::from_str(contents).map_err(|error| error.to_string())?;
    if schema_version != 1 {
        return Err(format!("unsupported schema_version {schema_version}"));
    }
    let mut ids = HashSet::new();
    let mut index = HashMap::new();
    for (group_index, group) in groups.iter_mut().enumerate() {
        if group.id.trim().is_empty() || group.label.trim().is_empty() || !ids.insert(&group.id) {
            return Err(format!("invalid or duplicate group {:?}", group.id));
        }
        for (tag_index, definition) in group.tags.iter_mut().enumerate() {
            let name = validate_tag(&definition.name)
                .map_err(|reason| format!("invalid tag {:?}: {reason}", definition.name))?;
            if index
                .insert(tag_key(name), (group_index, tag_index))
                .is_some()
            {
                return Err(format!("duplicate tag {name:?}"));
            }
            definition.name = name.to_owned();
        }
    }
    Ok(TagDictionary {
        schema_version,
        groups,
        index,
    })
}

pub(crate) fn tag_key(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

pub(crate) fn validate_tag(raw: &str) -> Result<&str, &'static str> {
    if raw
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, ',' | '\u{2028}' | '\u{2029}'))
    {
        return Err("commas, line breaks and control characters are forbidden");
    }
    let tag = raw.trim();
    if tag.is_empty() {
        return Err("a tag cannot be empty");
    }
    if tag.chars().count() > 64 {
        return Err("a tag cannot exceed 64 characters");
    }
    Ok(tag)
}

pub(crate) fn tag_union(
    left: impl IntoIterator<Item = String>,
    right: impl IntoIterator<Item = String>,
) -> Vec<String> {
    let mut seen = HashSet::new();
    left.into_iter()
        .chain(right)
        .filter(|tag| seen.insert(tag_key(tag)))
        .collect()
}

pub(crate) fn collect_tags<'a>(
    values: impl IntoIterator<Item = &'a str>,
    warnings: &mut Vec<String>,
    source: &str,
) -> Vec<String> {
    tag_union(
        values
            .into_iter()
            .filter_map(|raw| match validate_tag(raw) {
                Ok(tag) => Some(tag.to_owned()),
                Err(reason) => {
                    warnings.push(format!("Invalid tag {raw:?} in {source}: {reason}"));
                    None
                }
            }),
        [],
    )
}

pub(crate) fn json_tags(
    value: Option<&serde_json::Value>,
    warnings: &mut Vec<String>,
) -> Vec<String> {
    use serde_json::Value;
    let items = match value {
        None | Some(Value::Null) => return Vec::new(),
        Some(Value::Array(items)) => items,
        Some(_) => {
            warnings.push("Invalid tags in task.json: expected an array of strings".into());
            return Vec::new();
        }
    };
    if items.iter().any(|item| !item.is_string()) {
        warnings.push("Invalid tags in task.json: expected string entries".into());
    }
    collect_tags(
        items.iter().filter_map(Value::as_str),
        warnings,
        "task.json",
    )
}

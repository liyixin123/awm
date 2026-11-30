//! Patch the top-level record fields while preserving unrelated JSON bytes.
use crate::tags::json_tags;
use serde::de::IgnoredAny;
use serde::Deserialize;
use std::ops::Range;

pub(super) struct Record<'a> {
    text: &'a str,
    tags: Option<Range<usize>>,
    updated_at: Option<Range<usize>>,
    last_value: Option<usize>,
    open: usize,
}

impl<'a> Record<'a> {
    pub(super) fn parse(text: &'a str) -> Result<Self, String> {
        let mut cursor = if text.starts_with('\u{feff}') { 3 } else { 0 };
        skip_space(text, &mut cursor);
        if text.as_bytes().get(cursor) != Some(&b'{') {
            return Err("task.json must contain an object".into());
        }
        cursor += 1;
        let mut record = Self {
            text,
            tags: None,
            updated_at: None,
            last_value: None,
            open: cursor,
        };
        skip_space(text, &mut cursor);
        if text.as_bytes().get(cursor) != Some(&b'}') {
            loop {
                let key: String = read_value(text, &mut cursor)?;
                skip_space(text, &mut cursor);
                if text.as_bytes().get(cursor) != Some(&b':') {
                    return Err("expected a colon in task.json".into());
                }
                cursor += 1;
                skip_space(text, &mut cursor);
                let start = cursor;
                read_value::<IgnoredAny>(text, &mut cursor)?;
                let range = start..cursor;
                let replaced = match key.as_str() {
                    "tags" => record.tags.replace(range),
                    "updated_at" => record.updated_at.replace(range),
                    _ => None,
                };
                if replaced.is_some() {
                    return Err(format!("duplicate {key} in task.json"));
                }
                record.last_value = Some(cursor);
                skip_space(text, &mut cursor);
                match text.as_bytes().get(cursor) {
                    Some(b',') => cursor += 1,
                    Some(b'}') => break,
                    _ => return Err("expected a comma or closing brace in task.json".into()),
                }
                skip_space(text, &mut cursor);
            }
        }
        cursor += 1;
        skip_space(text, &mut cursor);
        if cursor != text.len() {
            return Err("unexpected data after task.json object".into());
        }
        Ok(record)
    }

    pub(super) fn tags(&self) -> Result<Vec<String>, String> {
        let Some(range) = &self.tags else {
            return Ok(Vec::new());
        };
        let value =
            serde_json::from_str(&self.text[range.clone()]).map_err(|error| error.to_string())?;
        let mut warnings = Vec::new();
        let tags = json_tags(Some(&value), &mut warnings);
        if warnings.is_empty() {
            Ok(tags)
        } else {
            Err(warnings.join("; "))
        }
    }

    pub(super) fn write(&self, tags: &[String], time: &str) -> Result<String, serde_json::Error> {
        let mut patches = Vec::new();
        let mut missing = Vec::new();
        for (key, range, value) in [
            ("tags", &self.tags, serde_json::to_string(tags)?),
            ("updated_at", &self.updated_at, serde_json::to_string(time)?),
        ] {
            if let Some(range) = range {
                patches.push((range.clone(), value));
            } else {
                missing.push(format!("\"{key}\": {value}"));
            }
        }
        if !missing.is_empty() {
            let offset = self.last_value.unwrap_or(self.open);
            let prefix = if self.last_value.is_some() { ", " } else { "" };
            patches.push((offset..offset, format!("{prefix}{}", missing.join(", "))));
        }
        patches.sort_by_key(|(range, _)| range.start);
        let mut output = self.text.to_owned();
        for (range, replacement) in patches.into_iter().rev() {
            output.replace_range(range, &replacement);
        }
        Ok(output)
    }
}

fn skip_space(text: &str, cursor: &mut usize) {
    while matches!(
        text.as_bytes().get(*cursor),
        Some(b' ' | b'\t' | b'\r' | b'\n')
    ) {
        *cursor += 1;
    }
}

fn read_value<'a, T: Deserialize<'a>>(text: &'a str, cursor: &mut usize) -> Result<T, String> {
    let mut stream = serde_json::Deserializer::from_str(&text[*cursor..]).into_iter::<T>();
    let value = stream
        .next()
        .ok_or("missing value in task.json")?
        .map_err(|error| error.to_string())?;
    *cursor += stream.byte_offset();
    Ok(value)
}

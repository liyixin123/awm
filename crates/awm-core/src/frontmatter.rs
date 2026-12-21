//! Locate the supported YAML frontmatter fields without reformatting the document.
use crate::tags::collect_tags;
use std::ops::Range;

pub(crate) enum Frontmatter<'a> {
    Absent,
    Unclosed,
    Present(Header<'a>),
}

pub(crate) struct Header<'a> {
    pub fields: Vec<Field<'a>>,
    pub body: &'a str,
    pub warnings: Vec<String>,
    close: usize,
    newline: &'a str,
    indent: usize,
}

pub(crate) struct Field<'a> {
    pub key: String,
    pub raw: &'a str,
    line: Range<usize>,
    continuation: Vec<Line<'a>>,
}

#[derive(Clone, Copy)]
struct Line<'a> {
    start: usize,
    text: &'a str,
    end: usize,
}

impl Line<'_> {
    fn indent(&self) -> usize {
        self.text.len() - self.text.trim_start_matches(' ').len()
    }
}

pub(crate) fn parse(contents: &str) -> Frontmatter<'_> {
    let bom = if contents.starts_with('\u{feff}') {
        3
    } else {
        0
    };
    let mut offset = bom;
    let mut lines = contents[bom..].split_inclusive('\n').map(|raw| {
        let start = offset;
        offset += raw.len();
        Line {
            start,
            end: offset,
            text: raw.trim_end_matches(['\r', '\n']),
        }
    });
    let Some(open) = lines.next().filter(|line| line.text.trim() == "---") else {
        return Frontmatter::Absent;
    };
    let newline = if contents[open.start..open.end].ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut between = Vec::new();
    let Some(close) = lines.find(|line| {
        if matches!(line.text.trim_end(), "---" | "...") {
            return true;
        }
        between.push(*line);
        false
    }) else {
        return Frontmatter::Unclosed;
    };
    let indent = between
        .iter()
        .filter(|line| informative(line.text))
        .map(Line::indent)
        .min()
        .unwrap_or_default();
    let mut header = Header {
        fields: Vec::new(),
        body: &contents[close.end..],
        warnings: Vec::new(),
        close: close.start,
        newline,
        indent,
    };
    for line in between {
        let text = line.text.trim_start_matches(' ');
        if !informative(text) {
            continue;
        }
        if line.indent() > indent || block_item(text).is_some() {
            if let Some(field) = header.fields.last_mut() {
                field.continuation.push(line);
                continue;
            }
        } else if let Some((key, raw)) = key_value(text) {
            header.fields.push(Field {
                key,
                raw,
                line: line.start..line.start + line.text.len(),
                continuation: Vec::new(),
            });
            continue;
        }
        header.warnings.push(format!(
            "Invalid YAML frontmatter line in README.md: {text:?}"
        ));
    }
    Frontmatter::Present(header)
}

fn informative(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && !line.starts_with('#')
}

fn key_value(text: &str) -> Option<(String, &str)> {
    let split = if text.starts_with(['\'', '"']) {
        let (_, end) = quoted(text).ok()?;
        end + text[end..].find(':')?
    } else {
        text.find(':')?
    };
    let key = text[..split].trim();
    if key.is_empty() || key.starts_with(['?', '!', '&', '*', '[', '{']) {
        return None;
    }
    let name = if key.starts_with(['\'', '"']) {
        let (name, end) = quoted(key).ok()?;
        (end == key.len()).then_some(name)?
    } else {
        key.to_owned()
    };
    Some((name.to_lowercase(), &text[split + 1..]))
}

fn block_item(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('-')?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then_some(rest.trim_start())
}

pub(crate) fn legacy_tags(value: &str, warnings: &mut Vec<String>) -> Vec<String> {
    if value.trim().is_empty() {
        return Vec::new();
    }
    collect_tags(value.split(','), warnings, "README.md")
}

impl Field<'_> {
    pub(crate) fn tags(&self, warnings: &mut Vec<String>) -> Vec<String> {
        match self.tag_values() {
            Ok(values) => collect_tags(values.iter().map(String::as_str), warnings, "README.md"),
            Err(error) => {
                warnings.push(format!("Invalid tags in README.md: {error}"));
                Vec::new()
            }
        }
    }

    fn tag_values(&self) -> Result<Vec<String>, &'static str> {
        let raw = self.raw.trim();
        if raw.is_empty() || raw.starts_with('#') {
            let indentation = self.continuation.first().map(Line::indent);
            return self
                .continuation
                .iter()
                .map(|line| {
                    let item = (Some(line.indent()) == indentation)
                        .then(|| block_item(line.text.trim_start()))
                        .flatten()
                        .ok_or("expected a block list of strings")?;
                    scalar(item)
                })
                .collect();
        }
        if !self.continuation.is_empty() {
            return Err("unsupported continuation of tags");
        }
        if let Some(items) = raw.strip_prefix('[') {
            return flow_list(items);
        }
        let value = scalar(raw)?;
        if !raw.starts_with(['\'', '"'])
            && matches!(value.as_str(), "" | "null" | "Null" | "NULL" | "~")
        {
            return Ok(Vec::new());
        }
        Ok(value.split(',').map(str::to_owned).collect())
    }
}

impl Header<'_> {
    pub(crate) fn prefix<'a>(&self, contents: &'a str) -> &'a str {
        &contents[..contents.len() - self.body.len()]
    }

    pub(crate) fn newline(&self) -> &str {
        self.newline
    }

    pub(crate) fn write_tags(
        &self,
        contents: &str,
        tags: &[String],
        time: &str,
    ) -> Result<String, String> {
        let entries = tags
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| error.to_string())?;
        let array = format!("[{}]", entries.join(", "));
        self.write_fields(contents, ("tags", &array), time)
    }

    pub(crate) fn write_status(
        &self,
        contents: &str,
        status: &crate::TaskStatus,
        time: &str,
    ) -> Result<String, String> {
        self.write_fields(contents, ("status", status.as_str()), time)
    }

    fn write_fields(
        &self,
        contents: &str,
        field: (&str, &str),
        time: &str,
    ) -> Result<String, String> {
        if let Some(warning) = self.warnings.first() {
            return Err(warning.clone());
        }
        let mut patches = Vec::new();
        let mut insert = String::new();
        for (key, value) in [field, ("updated_at", time)] {
            let mut fields = self.fields.iter().filter(|field| match key {
                "status" => is_status_key(&field.key),
                _ => field.key == key,
            });
            let Some(field) = fields.next() else {
                insert.push_str(&format!(
                    "{:width$}{key}: {value}{}",
                    "",
                    self.newline,
                    width = self.indent
                ));
                continue;
            };
            if fields.next().is_some() {
                return Err(format!("duplicate {key} in YAML frontmatter"));
            }
            if key == "tags" {
                field.tag_values().map_err(str::to_owned)?;
            } else if (!field.raw.is_empty() && !field.raw.starts_with([' ', '\t']))
                || !field.continuation.is_empty()
                || scalar(field.raw.trim()).is_err()
            {
                return Err(format!("unsupported {key} in YAML frontmatter"));
            }
            let comment = comment_suffix(field.raw);
            let replacement = format!("{:width$}{key}: {value}{comment}", "", width = self.indent);
            patches.push((field.line.clone(), replacement));
            for line in &field.continuation {
                let item = block_item(line.text.trim_start()).unwrap_or_default();
                let comment = comment_suffix(item).trim_start();
                if comment.is_empty() {
                    patches.push((line.start..line.end, String::new()));
                } else {
                    patches.push((
                        line.start + line.indent()..line.start + line.text.len(),
                        comment.to_owned(),
                    ));
                }
            }
        }
        patches.push((self.close..self.close, insert));
        patches.sort_by_key(|(range, _)| range.start);
        let mut output = contents.to_owned();
        for (range, replacement) in patches.into_iter().rev() {
            output.replace_range(range, &replacement);
        }
        Ok(output)
    }
}

pub(crate) fn is_status_key(key: &str) -> bool {
    matches!(
        key,
        "状态" | "狀態" | "status" | "task status" | "task_status"
    )
}

pub(crate) fn unquote_yaml_scalar(raw: &str) -> String {
    let value = raw.trim();
    if let Some(rest) = value.strip_prefix('"') {
        let mut out = String::with_capacity(rest.len());
        let mut chars = rest.char_indices();
        while let Some((_, ch)) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some((_, '"')) => out.push('"'),
                    Some((_, '\\')) => out.push('\\'),
                    Some((_, 'n')) => out.push('\n'),
                    Some((_, 't')) => out.push('\t'),
                    Some((_, other)) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else if ch == '"' {
                let trailing = chars.as_str().trim();
                if trailing.is_empty() || trailing.starts_with('#') {
                    return out.trim().to_owned();
                }
                break;
            } else {
                out.push(ch);
            }
        }
    }
    if let Some(rest) = value.strip_prefix('\'') {
        let mut out = String::with_capacity(rest.len());
        let mut chars = rest.char_indices().peekable();
        while let Some((_, ch)) = chars.next() {
            if ch == '\'' {
                if matches!(chars.peek(), Some((_, '\''))) {
                    chars.next();
                    out.push('\'');
                } else {
                    let trailing = chars
                        .peek()
                        .map(|(idx, _)| rest[*idx..].trim())
                        .unwrap_or("");
                    if trailing.is_empty() || trailing.starts_with('#') {
                        return out.trim().to_owned();
                    }
                    break;
                }
            } else {
                out.push(ch);
            }
        }
    }
    let mut end = value.len();
    let mut prev_space = false;
    for (idx, ch) in value.char_indices() {
        if ch == '#' && prev_space {
            end = idx;
            break;
        }
        prev_space = ch.is_whitespace();
    }
    value[..end].trim().to_owned()
}

fn comment_suffix(text: &str) -> &str {
    let mut token_start = true;
    let mut whitespace = true;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if ch == '#' && whitespace {
            return &text[text[..index].trim_end().len()..];
        }
        if token_start && matches!(ch, '"' | '\'') {
            if let Ok((_, end)) = quoted(&text[index..]) {
                while chars.peek().is_some_and(|(next, _)| *next < index + end) {
                    chars.next();
                }
            }
        }
        whitespace = ch.is_whitespace();
        token_start = whitespace || matches!(ch, '[' | ',');
    }
    ""
}

fn plain(text: &str) -> &str {
    let comment = comment_suffix(text);
    text[..text.len() - comment.len()].trim_end()
}

fn scalar(text: &str) -> Result<String, &'static str> {
    if text.starts_with(['\'', '"']) {
        let (value, end) = quoted(text)?;
        let tail = &text[end..];
        let comment = tail.starts_with(char::is_whitespace) && tail.trim_start().starts_with('#');
        if tail.trim_start().is_empty() || comment {
            return Ok(value);
        }
        return Err("unexpected characters after quoted tag");
    }
    let value = plain(text);
    if block_item(value).is_some()
        || value.starts_with(['[', '{', ']', '}', '&', '*', '!', '|', '>'])
        || value.contains(": ")
        || value.ends_with(':')
    {
        return Err("expected a string");
    }
    Ok(value.trim().to_owned())
}

fn flow_list(mut text: &str) -> Result<Vec<String>, &'static str> {
    let mut values = Vec::new();
    loop {
        text = text.trim_start();
        if let Some(tail) = text.strip_prefix(']') {
            let tail = tail.trim_start();
            if tail.is_empty() || tail.starts_with('#') {
                return Ok(values);
            }
            return Err("unexpected characters after tags list");
        }
        let (value, tail) = if text.starts_with(['\'', '"']) {
            let (value, end) = quoted(text)?;
            (value, &text[end..])
        } else {
            let end = text.find([',', ']']).ok_or("unclosed tags list")?;
            let token = &text[..end];
            if !comment_suffix(token).is_empty() || token.contains(['[', '{', '}']) {
                return Err("invalid tag in flow list");
            }
            (scalar(token)?, &text[end..])
        };
        values.push(value);
        text = tail.trim_start();
        if let Some(rest) = text.strip_prefix(',') {
            text = rest;
        } else if !text.starts_with(']') {
            return Err("expected a comma or closing bracket");
        }
    }
}

fn quoted(text: &str) -> Result<(String, usize), &'static str> {
    let delimiter = text.as_bytes()[0] as char;
    if delimiter == '"' {
        let mut stream = serde_json::Deserializer::from_str(text).into_iter::<String>();
        if let Some(Ok(value)) = stream.next() {
            return Ok((value, stream.byte_offset()));
        }
    }
    let mut chars = text[1..].char_indices().peekable();
    let mut value = String::new();
    while let Some((index, ch)) = chars.next() {
        if ch == delimiter {
            if delimiter == '\'' && chars.peek().is_some_and(|(_, next)| *next == '\'') {
                chars.next();
                value.push(ch);
            } else {
                return Ok((value, index + 2));
            }
        } else if ch == '\\' && delimiter == '"' {
            let (_, escape) = chars.next().ok_or("unfinished quoted escape")?;
            let decoded = match escape {
                '0' => '\0',
                'a' => '\u{7}',
                'b' => '\u{8}',
                't' | '\t' => '\t',
                'n' => '\n',
                'v' => '\u{b}',
                'f' => '\u{c}',
                'r' => '\r',
                'e' => '\u{1b}',
                'N' => '\u{85}',
                '_' => '\u{a0}',
                'L' => '\u{2028}',
                'P' => '\u{2029}',
                ' ' | '"' | '/' | '\\' => escape,
                'x' | 'u' | 'U' => {
                    let digits = match escape {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let mut code = 0;
                    for _ in 0..digits {
                        let digit = chars
                            .next()
                            .and_then(|(_, digit)| digit.to_digit(16))
                            .ok_or("invalid Unicode escape")?;
                        code = code * 16 + digit;
                    }
                    char::from_u32(code).ok_or("invalid Unicode code point")?
                }
                _ => return Err("invalid quoted escape"),
            };
            value.push(decoded);
        } else {
            value.push(ch);
        }
    }
    Err("unclosed quoted string")
}

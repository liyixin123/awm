use crate::frontmatter::{self, Frontmatter};
use crate::metadata_edit::{edit_readme_raw, MetadataEditError};
use crate::{TaskSummary, Workspace};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize)]
pub struct BodyEditResult {
    pub task_id: String,
    pub written_paths: Vec<PathBuf>,
}

/// Atomically replaces the body of a Task's `README.md`.
///
/// - When closed YAML frontmatter is present, the exact raw frontmatter prefix
///   (including UTF-8 BOM, indentation, comments, field order, `status`, `tags`,
///   `updated_at`, and closing delimiter) is preserved byte-for-byte.
/// - When no frontmatter is present, only the body is replaced while preserving
///   any leading UTF-8 BOM.
/// - Unclosed YAML frontmatter is rejected with `invalid_metadata` to prevent
///   corrupting the file.
/// - Line endings in `new_body` are normalized to match the existing file's
///   dominant newline style (`\r\n` vs `\n`).
pub fn update_task_body(
    workspace: &Workspace,
    task: &TaskSummary,
    new_body: &str,
) -> Result<BodyEditResult, MetadataEditError> {
    let ((), readme_path) = edit_readme_raw(workspace, task, |text, path| {
        let updated = replace_readme_body(text, new_body, path)?;
        Ok(((), updated))
    })?;

    Ok(BodyEditResult {
        task_id: task.id.clone(),
        written_paths: vec![readme_path],
    })
}

fn replace_readme_body(
    text: &str,
    new_body: &str,
    path: &Path,
) -> Result<String, MetadataEditError> {
    match frontmatter::parse(text) {
        Frontmatter::Present(header) => {
            let prefix = header.prefix(text);
            let newline = header.newline();
            let normalized = normalize_newlines(new_body, newline);
            let mut output = String::with_capacity(prefix.len() + newline.len() + normalized.len());
            output.push_str(prefix);
            // If the closing delimiter had no trailing newline, add one so the
            // new body never merges onto the delimiter line.
            if !normalized.is_empty() && !prefix.ends_with('\n') {
                output.push_str(newline);
            }
            output.push_str(&normalized);
            Ok(output)
        }
        Frontmatter::Absent => {
            let bom = if text.starts_with('\u{feff}') {
                "\u{feff}"
            } else {
                ""
            };
            let newline = detect_newline(text);
            let normalized = normalize_newlines(new_body, newline);
            let mut output = String::with_capacity(bom.len() + normalized.len());
            output.push_str(bom);
            output.push_str(&normalized);
            Ok(output)
        }
        Frontmatter::Unclosed => Err(MetadataEditError::invalid(
            path,
            "unclosed YAML frontmatter",
        )),
    }
}

fn detect_newline(text: &str) -> &'static str {
    let rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    for (idx, byte) in rest.bytes().enumerate() {
        if byte == b'\n' {
            return if idx > 0 && rest.as_bytes()[idx - 1] == b'\r' {
                "\r\n"
            } else {
                "\n"
            };
        }
    }
    "\n"
}

fn normalize_newlines(input: &str, newline: &str) -> String {
    let lf = input.replace("\r\n", "\n").replace('\r', "\n");
    if newline == "\r\n" {
        lf.replace('\n', "\r\n")
    } else {
        lf
    }
}

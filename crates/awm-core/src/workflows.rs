use crate::Workspace;
use chrono::Local;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

const WORKFLOWS_DIR: &str = "workflows";
const WORKFLOW_MD: &str = "workflow.md";

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct WorkflowTemplate {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub path: PathBuf,
    pub file_count: usize,
    pub has_workflow_md: bool,
    pub placeholders: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct WorkflowScanResult {
    pub templates: Vec<WorkflowTemplate>,
    #[serde(skip)]
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WorkflowTemplateError {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<PathBuf>,
}

impl WorkflowTemplateError {
    pub fn code(&self) -> &'static str {
        self.code
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn new(code: &'static str, path: Option<&Path>, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            path: path.map(Path::to_owned),
        }
    }
}

impl fmt::Display for WorkflowTemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for WorkflowTemplateError {}

#[derive(Clone, Debug, Default)]
pub struct InstantiateWorkflowOptions {
    pub template_id: String,
    pub name: String,
    pub title: Option<String>,
    pub destination: Option<PathBuf>,
    pub variables: HashMap<String, String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct InstantiateWorkflowResult {
    pub template_id: String,
    pub name: String,
    pub title: String,
    pub destination: PathBuf,
    pub created_files: usize,
    pub substituted_files: usize,
    pub copied_binary_files: usize,
    pub skipped_symlinks: usize,
    pub unresolved_placeholders: Vec<String>,
}

/// Convenience wrapper returning only the discovered workflow templates.
pub fn list_workflow_templates(workspace: &Workspace) -> Vec<WorkflowTemplate> {
    scan_workflow_templates(workspace).templates
}

/// Scan `<workspace>/workflows/` direct subdirectories for reusable workflow templates.
///
/// Ordinary files (such as `workflows/README.md`), hidden entries, and symlinks/junctions
/// are ignored. A missing `workflows/` directory returns an empty list with a warning.
pub fn scan_workflow_templates(workspace: &Workspace) -> WorkflowScanResult {
    let mut result = WorkflowScanResult::default();
    let Some(repo_root) = workspace.repo_root() else {
        result
            .warnings
            .push("Workspace repository root is unavailable".into());
        return result;
    };

    let workflows_dir = repo_root.join(WORKFLOWS_DIR);
    let dir_meta = match fs::symlink_metadata(&workflows_dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            result.warnings.push(format!(
                "Workflows directory not found: {}",
                workflows_dir.display()
            ));
            return result;
        }
        Err(error) => {
            result.warnings.push(format!(
                "Cannot inspect workflows directory {}: {error}",
                workflows_dir.display()
            ));
            return result;
        }
    };

    if is_symlink_or_reparse(&dir_meta) {
        result.warnings.push(format!(
            "Refusing to traverse symlink or junction: {}",
            workflows_dir.display()
        ));
        return result;
    }
    if !dir_meta.is_dir() {
        result.warnings.push(format!(
            "Workflows path is not a directory: {}",
            workflows_dir.display()
        ));
        return result;
    }

    let entries = match fs::read_dir(&workflows_dir) {
        Ok(entries) => entries,
        Err(error) => {
            result.warnings.push(format!(
                "Cannot list workflows directory {}: {error}",
                workflows_dir.display()
            ));
            return result;
        }
    };

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                result.warnings.push(format!(
                    "Cannot read entry in {}: {error}",
                    workflows_dir.display()
                ));
                continue;
            }
        };
        let file_name = entry.file_name();
        if file_name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) => {
                result
                    .warnings
                    .push(format!("Cannot inspect {}: {error}", path.display()));
                continue;
            }
        };
        if is_symlink_or_reparse(&meta) {
            result.warnings.push(format!(
                "Ignoring symlink or junction in workflows/: {}",
                path.display()
            ));
            continue;
        }
        if !meta.is_dir() {
            continue;
        }
        let Some(id) = file_name.to_str().map(str::to_owned) else {
            result.warnings.push(format!(
                "Ignoring non-UTF-8 workflow directory: {}",
                path.display()
            ));
            continue;
        };

        result
            .templates
            .push(inspect_template(id, path, &mut result.warnings));
    }

    result.templates.sort_by(|a, b| a.id.cmp(&b.id));
    result
}

/// Validate a workflow template ID or new workflow directory name.
pub fn validate_workflow_id(id: &str) -> Result<(), WorkflowTemplateError> {
    if id.is_empty() {
        return Err(WorkflowTemplateError::new(
            "invalid_workflow_name",
            None,
            "Workflow name cannot be empty",
        ));
    }
    if id != id.trim() {
        return Err(WorkflowTemplateError::new(
            "invalid_workflow_name",
            None,
            format!("Workflow name {id:?} cannot have leading or trailing whitespace"),
        ));
    }
    if id.starts_with('.') {
        return Err(WorkflowTemplateError::new(
            "invalid_workflow_name",
            None,
            format!("Workflow name {id:?} cannot start with '.'"),
        ));
    }
    if matches!(id, "." | "..") {
        return Err(WorkflowTemplateError::new(
            "invalid_workflow_name",
            None,
            format!("Workflow name {id:?} is not allowed"),
        ));
    }
    if id.ends_with(['.', ' ']) {
        return Err(WorkflowTemplateError::new(
            "invalid_workflow_name",
            None,
            format!("Workflow name {id:?} cannot end with '.' or space"),
        ));
    }
    if id.chars().any(|ch| {
        matches!(
            ch,
            '/' | '\\' | '\0' | ':' | '<' | '>' | '"' | '|' | '?' | '*'
        ) || ch.is_control()
    }) {
        return Err(WorkflowTemplateError::new(
            "invalid_workflow_name",
            None,
            format!("Workflow name {id:?} contains disallowed path characters"),
        ));
    }
    if is_windows_reserved_name(id) {
        return Err(WorkflowTemplateError::new(
            "invalid_workflow_name",
            None,
            format!("Workflow name {id:?} is a reserved device name on Windows"),
        ));
    }
    Ok(())
}

/// Instantiate a new workflow directory from an existing template in `<workspace>/workflows/`.
///
/// Copies the skeleton recursively (skipping symlinks/junctions), substitutes built-in
/// placeholders (`workflow_id`, `name`, `title`, `date`) plus caller-supplied variables in
/// UTF-8 text files and relative entry names, and copies non-UTF-8 binary files verbatim.
/// Refuses to overwrite or touch an already existing destination path.
pub fn instantiate_workflow_template(
    workspace: &Workspace,
    options: &InstantiateWorkflowOptions,
) -> Result<InstantiateWorkflowResult, WorkflowTemplateError> {
    let repo_root = workspace.repo_root().ok_or_else(|| {
        WorkflowTemplateError::new(
            "workspace_not_found",
            None,
            "Workspace repository root is unavailable",
        )
    })?;

    validate_workflow_id(&options.template_id).map_err(|err| {
        WorkflowTemplateError::new("invalid_template_id", None, err.message().to_owned())
    })?;
    validate_workflow_id(&options.name)?;

    check_no_symlink_or_reparse(repo_root, "Workspace root")?;
    let workflows_dir = repo_root.join(WORKFLOWS_DIR);
    let workflows_meta = match fs::symlink_metadata(&workflows_dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(WorkflowTemplateError::new(
                "template_not_found",
                Some(&workflows_dir),
                format!(
                    "Workflows directory does not exist: {}",
                    workflows_dir.display()
                ),
            ));
        }
        Err(error) => {
            return Err(WorkflowTemplateError::new(
                "io_error",
                Some(&workflows_dir),
                format!("Cannot inspect {}: {error}", workflows_dir.display()),
            ));
        }
    };
    if is_symlink_or_reparse(&workflows_meta) || !workflows_meta.is_dir() {
        return Err(WorkflowTemplateError::new(
            "unsafe_path",
            Some(&workflows_dir),
            format!(
                "Workflows path must be a regular directory (not a symlink or junction): {}",
                workflows_dir.display()
            ),
        ));
    }

    let template_dir = workflows_dir.join(&options.template_id);
    let template_meta = match fs::symlink_metadata(&template_dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(WorkflowTemplateError::new(
                "template_not_found",
                Some(&template_dir),
                format!("Workflow template {:?} was not found", options.template_id),
            ));
        }
        Err(error) => {
            return Err(WorkflowTemplateError::new(
                "io_error",
                Some(&template_dir),
                format!("Cannot inspect {}: {error}", template_dir.display()),
            ));
        }
    };
    if is_symlink_or_reparse(&template_meta) {
        return Err(WorkflowTemplateError::new(
            "unsafe_path",
            Some(&template_dir),
            format!(
                "Refusing to instantiate from symlink or junction: {}",
                template_dir.display()
            ),
        ));
    }
    if !template_meta.is_dir() {
        return Err(WorkflowTemplateError::new(
            "template_not_found",
            Some(&template_dir),
            format!(
                "Workflow template {:?} is not a directory",
                options.template_id
            ),
        ));
    }

    let destination = resolve_destination(
        &workflows_dir,
        &options.name,
        options.destination.as_deref(),
    )?;
    check_existing_ancestors(&destination)?;

    let canonical_template =
        fs::canonicalize(&template_dir).unwrap_or_else(|_| template_dir.clone());
    if is_inside_or_same(&destination, &canonical_template) {
        return Err(WorkflowTemplateError::new(
            "unsafe_path",
            Some(&destination),
            format!(
                "Destination cannot be inside the source template directory: {}",
                destination.display()
            ),
        ));
    }

    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            return Err(WorkflowTemplateError::new(
                "destination_exists",
                Some(&destination),
                format!(
                    "Destination already exists and will not be overwritten: {}",
                    destination.display()
                ),
            ));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(WorkflowTemplateError::new(
                "io_error",
                Some(&destination),
                format!(
                    "Cannot inspect destination {}: {error}",
                    destination.display()
                ),
            ));
        }
    }

    let title = options
        .title
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&options.name)
        .to_owned();
    let date = Local::now().format("%Y-%m-%d").to_string();

    let mut vars = HashMap::new();
    vars.insert("workflow_id".to_owned(), options.name.clone());
    vars.insert("name".to_owned(), options.name.clone());
    vars.insert("title".to_owned(), title.clone());
    vars.insert("date".to_owned(), date);
    for (key, value) in &options.variables {
        vars.insert(key.clone(), value.clone());
    }

    if let Some(parent) = destination.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| {
                WorkflowTemplateError::new(
                    "io_error",
                    Some(parent),
                    format!(
                        "Cannot create parent directory {}: {error}",
                        parent.display()
                    ),
                )
            })?;
        }
    }

    if let Err(error) = fs::create_dir(&destination) {
        if error.kind() == ErrorKind::AlreadyExists {
            return Err(WorkflowTemplateError::new(
                "destination_exists",
                Some(&destination),
                format!(
                    "Destination already exists and will not be overwritten: {}",
                    destination.display()
                ),
            ));
        }
        return Err(WorkflowTemplateError::new(
            "io_error",
            Some(&destination),
            format!(
                "Cannot create destination directory {}: {error}",
                destination.display()
            ),
        ));
    }

    let mut stats = CopyStats::default();
    if let Err(error) = copy_skeleton(&template_dir, &destination, &vars, &mut stats) {
        // Roll back only the brand-new directory we just created.
        let _ = fs::remove_dir_all(&destination);
        return Err(error);
    }

    Ok(InstantiateWorkflowResult {
        template_id: options.template_id.clone(),
        name: options.name.clone(),
        title,
        destination,
        created_files: stats.created_files,
        substituted_files: stats.substituted_files,
        copied_binary_files: stats.copied_binary_files,
        skipped_symlinks: stats.skipped_symlinks,
        unresolved_placeholders: stats.unresolved.into_iter().collect(),
    })
}

#[derive(Default)]
struct CopyStats {
    created_files: usize,
    substituted_files: usize,
    copied_binary_files: usize,
    skipped_symlinks: usize,
    unresolved: BTreeSet<String>,
}

fn copy_skeleton(
    src_dir: &Path,
    dst_dir: &Path,
    vars: &HashMap<String, String>,
    stats: &mut CopyStats,
) -> Result<(), WorkflowTemplateError> {
    let entries = fs::read_dir(src_dir).map_err(|error| {
        WorkflowTemplateError::new(
            "io_error",
            Some(src_dir),
            format!(
                "Cannot read template directory {}: {error}",
                src_dir.display()
            ),
        )
    })?;

    for entry in entries {
        let entry = entry.map_err(|error| {
            WorkflowTemplateError::new(
                "io_error",
                Some(src_dir),
                format!("Cannot read entry in {}: {error}", src_dir.display()),
            )
        })?;
        let src_path = entry.path();
        let meta = fs::symlink_metadata(&src_path).map_err(|error| {
            WorkflowTemplateError::new(
                "io_error",
                Some(&src_path),
                format!("Cannot inspect {}: {error}", src_path.display()),
            )
        })?;
        if is_symlink_or_reparse(&meta) {
            stats.skipped_symlinks += 1;
            continue;
        }

        let raw_name = entry.file_name();
        let dst_name = if let Some(name_str) = raw_name.to_str() {
            let (replaced, _) = replace_placeholders(name_str, vars, &mut stats.unresolved);
            validate_copied_entry_name(&replaced, &src_path)?;
            PathBuf::from(replaced)
        } else {
            PathBuf::from(raw_name)
        };
        let dst_path = dst_dir.join(dst_name);

        if meta.is_dir() {
            if !dst_path.exists() {
                fs::create_dir(&dst_path).map_err(|error| {
                    WorkflowTemplateError::new(
                        "io_error",
                        Some(&dst_path),
                        format!("Cannot create directory {}: {error}", dst_path.display()),
                    )
                })?;
            }
            copy_skeleton(&src_path, &dst_path, vars, stats)?;
        } else if meta.is_file() {
            let bytes = fs::read(&src_path).map_err(|error| {
                WorkflowTemplateError::new(
                    "io_error",
                    Some(&src_path),
                    format!("Cannot read template file {}: {error}", src_path.display()),
                )
            })?;
            match std::str::from_utf8(&bytes) {
                Ok(text) => {
                    let (replaced, changed) =
                        replace_placeholders(text, vars, &mut stats.unresolved);
                    fs::write(&dst_path, replaced.as_bytes()).map_err(|error| {
                        WorkflowTemplateError::new(
                            "io_error",
                            Some(&dst_path),
                            format!("Cannot write {}: {error}", dst_path.display()),
                        )
                    })?;
                    if changed {
                        stats.substituted_files += 1;
                    }
                }
                Err(_) => {
                    fs::write(&dst_path, &bytes).map_err(|error| {
                        WorkflowTemplateError::new(
                            "io_error",
                            Some(&dst_path),
                            format!("Cannot write binary file {}: {error}", dst_path.display()),
                        )
                    })?;
                    stats.copied_binary_files += 1;
                }
            }
            let _ = fs::set_permissions(&dst_path, meta.permissions());
            stats.created_files += 1;
        }
    }
    Ok(())
}

fn inspect_template(id: String, path: PathBuf, warnings: &mut Vec<String>) -> WorkflowTemplate {
    let mut file_count = 0usize;
    let mut placeholders = BTreeSet::new();
    let workflow_md_path = path.join(WORKFLOW_MD);
    let mut has_workflow_md = false;
    let mut title = None;
    let mut summary = None;

    if let Ok(meta) = fs::symlink_metadata(&workflow_md_path) {
        if !is_symlink_or_reparse(&meta) && meta.is_file() {
            has_workflow_md = true;
            match fs::read_to_string(&workflow_md_path) {
                Ok(contents) => {
                    let (parsed_title, parsed_summary) = parse_workflow_markdown(&contents);
                    title = parsed_title;
                    summary = parsed_summary;
                }
                Err(error) => warnings.push(format!(
                    "Cannot read {}: {error}",
                    workflow_md_path.display()
                )),
            }
        }
    }

    let mut stack = vec![path.clone()];
    while let Some(dir) = stack.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) => {
                warnings.push(format!("Cannot list {}: {error}", dir.display()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    warnings.push(format!("Cannot read entry in {}: {error}", dir.display()));
                    continue;
                }
            };
            let entry_path = entry.path();
            let meta = match fs::symlink_metadata(&entry_path) {
                Ok(meta) => meta,
                Err(error) => {
                    warnings.push(format!("Cannot inspect {}: {error}", entry_path.display()));
                    continue;
                }
            };
            if is_symlink_or_reparse(&meta) {
                warnings.push(format!(
                    "Ignoring symlink or junction in template {:?}: {}",
                    id,
                    entry_path.display()
                ));
                continue;
            }
            if let Some(name) = entry.file_name().to_str() {
                collect_placeholders(name, &mut placeholders);
            }
            if meta.is_dir() {
                stack.push(entry_path);
            } else if meta.is_file() {
                file_count += 1;
                if let Ok(bytes) = fs::read(&entry_path) {
                    if let Ok(text) = std::str::from_utf8(&bytes) {
                        collect_placeholders(text, &mut placeholders);
                    }
                }
            }
        }
    }

    WorkflowTemplate {
        title: title.unwrap_or_else(|| id.clone()),
        summary,
        id,
        path,
        file_count,
        has_workflow_md,
        placeholders: placeholders.into_iter().collect(),
    }
}

fn parse_workflow_markdown(contents: &str) -> (Option<String>, Option<String>) {
    let text = contents.strip_prefix('\u{feff}').unwrap_or(contents);
    let body = strip_frontmatter(text);

    let mut title = None;
    let mut summary_lines: Vec<String> = Vec::new();
    let mut in_code_fence = false;
    let mut in_summary = false;

    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            if in_summary {
                break;
            }
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            continue;
        }

        if title.is_none() {
            if let Some(heading) = line.strip_prefix("# ") {
                let heading = heading.trim();
                if !heading.is_empty() {
                    title = Some(heading.to_owned());
                    continue;
                }
            }
        }

        if line.is_empty() {
            if in_summary {
                break;
            }
            continue;
        }
        if line.starts_with('#') {
            if in_summary {
                break;
            }
            continue;
        }
        if is_horizontal_rule(line) || line.starts_with("<!--") {
            if in_summary {
                break;
            }
            continue;
        }

        in_summary = true;
        summary_lines.push(line.to_owned());
    }

    let summary = if summary_lines.is_empty() {
        None
    } else {
        Some(summary_lines.join(" "))
    };
    (title, summary)
}

fn strip_frontmatter(text: &str) -> &str {
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return text;
    };
    if first.trim_end_matches(['\r', '\n']).trim() != "---" {
        return text;
    }
    let mut offset = first.len();
    for line in lines {
        offset += line.len();
        let trimmed = line.trim_end_matches(['\r', '\n']).trim_end();
        if matches!(trimmed, "---" | "...") {
            return &text[offset..];
        }
    }
    text
}

fn is_horizontal_rule(line: &str) -> bool {
    line.len() >= 3
        && (line.chars().all(|ch| ch == '-')
            || line.chars().all(|ch| ch == '*')
            || line.chars().all(|ch| ch == '_'))
}

fn collect_placeholders(text: &str, out: &mut BTreeSet<String>) {
    let mut cursor = 0;
    while let Some(rel_start) = text[cursor..].find("{{") {
        let start = cursor + rel_start;
        let inner_start = start + 2;
        let Some(rel_end) = text[inner_start..].find("}}") else {
            break;
        };
        let end = inner_start + rel_end;
        let raw = &text[inner_start..end];
        if let Some(key) = parse_placeholder_key(raw) {
            out.insert(key.to_owned());
            cursor = end + 2;
        } else {
            // Advance past the opening braces so nested `{{{foo}}}` still matches `{{foo}}`.
            cursor = start + 1;
        }
    }
}

fn replace_placeholders(
    text: &str,
    vars: &HashMap<String, String>,
    unresolved: &mut BTreeSet<String>,
) -> (String, bool) {
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut changed = false;

    while let Some(rel_start) = text[cursor..].find("{{") {
        let start = cursor + rel_start;
        let inner_start = start + 2;
        let Some(rel_end) = text[inner_start..].find("}}") else {
            break;
        };
        let end = inner_start + rel_end;
        let raw = &text[inner_start..end];
        if let Some(key) = parse_placeholder_key(raw) {
            output.push_str(&text[cursor..start]);
            if let Some(value) = vars.get(key) {
                output.push_str(value);
                changed = true;
            } else {
                output.push_str(&text[start..end + 2]);
                unresolved.insert(key.to_owned());
            }
            cursor = end + 2;
        } else {
            output.push_str(&text[cursor..start + 1]);
            cursor = start + 1;
        }
    }
    output.push_str(&text[cursor..]);
    (output, changed)
}

fn parse_placeholder_key(raw: &str) -> Option<&str> {
    let key = raw.trim();
    if key.is_empty() {
        return None;
    }
    if key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
    {
        Some(key)
    } else {
        None
    }
}

fn resolve_destination(
    workflows_dir: &Path,
    name: &str,
    custom_dest: Option<&Path>,
) -> Result<PathBuf, WorkflowTemplateError> {
    let Some(custom) = custom_dest else {
        return Ok(workflows_dir.join(name));
    };
    if custom.as_os_str().is_empty() {
        return Err(WorkflowTemplateError::new(
            "unsafe_path",
            None,
            "Destination path cannot be empty",
        ));
    }
    if custom
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(WorkflowTemplateError::new(
            "unsafe_path",
            Some(custom),
            format!(
                "Destination path cannot contain parent traversal ('..'): {}",
                custom.display()
            ),
        ));
    }
    #[cfg(windows)]
    if custom.components().any(|component| match component {
        Component::Normal(part) => {
            let text = part.to_string_lossy();
            text.contains(':') || text.ends_with(['.', ' '])
        }
        _ => false,
    }) {
        return Err(WorkflowTemplateError::new(
            "unsafe_path",
            Some(custom),
            format!(
                "Destination path contains an unsafe Windows component: {}",
                custom.display()
            ),
        ));
    }
    let resolved = std::path::absolute(custom).map_err(|error| {
        WorkflowTemplateError::new(
            "unsafe_path",
            Some(custom),
            format!(
                "Cannot resolve destination path {}: {error}",
                custom.display()
            ),
        )
    })?;
    Ok(resolved)
}

fn validate_copied_entry_name(name: &str, src_path: &Path) -> Result<(), WorkflowTemplateError> {
    if name.is_empty()
        || matches!(name, "." | "..")
        || name.chars().any(|ch| {
            matches!(
                ch,
                '/' | '\\' | '\0' | ':' | '<' | '>' | '"' | '|' | '?' | '*'
            ) || ch.is_control()
        })
        || name.ends_with(['.', ' '])
    {
        return Err(WorkflowTemplateError::new(
            "unsafe_path",
            Some(src_path),
            format!(
                "Placeholder substitution produced an unsafe entry name {name:?} from {}",
                src_path.display()
            ),
        ));
    }
    Ok(())
}

fn check_no_symlink_or_reparse(path: &Path, label: &str) -> Result<(), WorkflowTemplateError> {
    let meta = fs::symlink_metadata(path).map_err(|error| {
        WorkflowTemplateError::new(
            "io_error",
            Some(path),
            format!("Cannot inspect {label} {}: {error}", path.display()),
        )
    })?;
    if is_symlink_or_reparse(&meta) {
        return Err(WorkflowTemplateError::new(
            "unsafe_path",
            Some(path),
            format!(
                "Refusing to traverse symlink or junction at {label}: {}",
                path.display()
            ),
        ));
    }
    Ok(())
}

fn check_existing_ancestors(path: &Path) -> Result<(), WorkflowTemplateError> {
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(meta) => {
                if is_symlink_or_reparse(&meta) {
                    if is_system_root_symlink(ancestor) {
                        continue;
                    }
                    return Err(WorkflowTemplateError::new(
                        "unsafe_path",
                        Some(ancestor),
                        format!(
                            "Refusing to create workflow under symlink or junction: {}",
                            ancestor.display()
                        ),
                    ));
                }
                if !meta.is_dir() {
                    return Err(WorkflowTemplateError::new(
                        "unsafe_path",
                        Some(ancestor),
                        format!("Ancestor path is not a directory: {}", ancestor.display()),
                    ));
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(WorkflowTemplateError::new(
                    "io_error",
                    Some(ancestor),
                    format!("Cannot inspect {}: {error}", ancestor.display()),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn is_system_root_symlink(path: &Path) -> bool {
    let expected_target = match path.to_str() {
        Some("/var") => "private/var",
        Some("/tmp") => "private/tmp",
        Some("/etc") => "private/etc",
        _ => return false,
    };
    fs::read_link(path).is_ok_and(|target| {
        target == Path::new(expected_target) || target == Path::new("/").join(expected_target)
    })
}

#[cfg(not(target_os = "macos"))]
fn is_system_root_symlink(_path: &Path) -> bool {
    false
}

fn is_inside_or_same(candidate: &Path, base: &Path) -> bool {
    let mut resolved = candidate;
    let mut suffix = Vec::new();
    loop {
        if let Ok(canonical) = fs::canonicalize(resolved) {
            let mut full = canonical;
            for part in suffix.into_iter().rev() {
                full.push(part);
            }
            return full.starts_with(base);
        }
        let Some(name) = resolved.file_name() else {
            return candidate.starts_with(base);
        };
        suffix.push(name);
        let Some(parent) = resolved.parent() else {
            return candidate.starts_with(base);
        };
        resolved = parent;
    }
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn is_symlink_or_reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

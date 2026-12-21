use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct WorkspaceOptions {
    /// Repository containing the date-organized tasks directory.
    pub workspace: Option<PathBuf>,
}

#[derive(Debug, Default, Serialize)]
pub struct Workspace {
    pub trace_root: Option<PathBuf>,
    #[serde(skip)]
    pub warnings: Vec<String>,
    /// Loaded at Workspace discovery; None allows on-demand loading for manually built Workspaces.
    #[serde(skip)]
    pub tag_dictionary: Option<crate::TagDictionary>,
}

#[derive(Debug, Serialize)]
pub struct WorkspaceError {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
}

impl std::fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for WorkspaceError {}

/// Named Workspace entry stored in AWM's configuration file.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceEntry {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Default, Deserialize)]
struct AwmConfig {
    #[serde(default)]
    workspaces: Vec<WorkspaceEntry>,
    active_workspace: Option<String>,
    trace_root: Option<PathBuf>,
    workspace: Option<PathBuf>,
}

/// Configured Workspace list and active selection stored in `config.toml`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct WorkspaceConfig {
    pub workspaces: Vec<WorkspaceEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_workspace: Option<String>,
}

impl WorkspaceConfig {
    /// Read the configured Workspaces from the file at `path`.
    ///
    /// A missing file means nothing is configured yet. Legacy single-value
    /// `workspace` or `trace_root` keys are transparently upgraded in memory to
    /// a one-element `workspaces` list marked active.
    pub fn load(path: &Path) -> Result<Self, WorkspaceError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(config_error("config_unreadable", "read", path, error)),
        };
        let config: AwmConfig = toml::from_str(&text)
            .map_err(|error| config_error("invalid_config", "parse", path, error))?;

        if !config.workspaces.is_empty() {
            let mut seen = HashSet::new();
            for entry in &config.workspaces {
                let name = entry.name.trim();
                if name.is_empty() {
                    return Err(WorkspaceError {
                        code: "invalid_config",
                        message: format!(
                            "Workspace entry name cannot be empty in {}",
                            path.display()
                        ),
                        path: Some(path.to_path_buf()),
                    });
                }
                if entry.path.as_os_str().is_empty() {
                    return Err(WorkspaceError {
                        code: "invalid_config",
                        message: format!(
                            "Workspace entry {name:?} has an empty path in {}",
                            path.display()
                        ),
                        path: Some(path.to_path_buf()),
                    });
                }
                if !seen.insert(name.to_owned()) {
                    return Err(WorkspaceError {
                        code: "invalid_config",
                        message: format!("Duplicate workspace name {name:?} in {}", path.display()),
                        path: Some(path.to_path_buf()),
                    });
                }
            }
            let active_workspace = config
                .active_workspace
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty());
            return Ok(Self {
                workspaces: config
                    .workspaces
                    .into_iter()
                    .map(|entry| WorkspaceEntry {
                        name: entry.name.trim().to_owned(),
                        path: entry.path,
                    })
                    .collect(),
                active_workspace,
            });
        }

        let legacy_path = config.workspace.or_else(|| {
            config
                .trace_root
                .map(|legacy| normalize_trace_root_to_repo(&legacy))
        });
        if let Some(legacy_path) = legacy_path {
            if !legacy_path.as_os_str().is_empty() {
                let name = derive_workspace_name(&legacy_path);
                return Ok(Self {
                    workspaces: vec![WorkspaceEntry {
                        name: name.clone(),
                        path: legacy_path,
                    }],
                    active_workspace: Some(name),
                });
            }
        }

        Ok(Self {
            workspaces: Vec::new(),
            active_workspace: config
                .active_workspace
                .map(|name| name.trim().to_owned())
                .filter(|name| !name.is_empty()),
        })
    }

    /// Persist the Workspace list and active selection to `path`, creating
    /// missing parent directories and preserving unrelated keys.
    ///
    /// Legacy single-key settings (`workspace`, `trace_root`, `data_root`) are
    /// removed so the file upgrades cleanly to the multi-workspace format.
    pub fn save(&self, path: &Path) -> Result<(), WorkspaceError> {
        let mut table = match fs::read_to_string(path) {
            Ok(text) => text
                .parse::<toml::Table>()
                .map_err(|error| config_error("invalid_config", "parse", path, error))?,
            Err(error) if error.kind() == ErrorKind::NotFound => toml::Table::new(),
            Err(error) => return Err(config_error("config_unreadable", "read", path, error)),
        };
        table.remove("trace_root");
        table.remove("workspace");
        table.remove("data_root");

        match self
            .active_workspace
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            Some(name) => {
                table.insert("active_workspace".into(), toml::Value::String(name.into()));
            }
            None => {
                table.remove("active_workspace");
            }
        }

        if self.workspaces.is_empty() {
            table.remove("workspaces");
        } else {
            let items: Vec<toml::Value> = self
                .workspaces
                .iter()
                .map(|entry| {
                    let mut item = toml::Table::new();
                    item.insert("name".into(), toml::Value::String(entry.name.clone()));
                    item.insert(
                        "path".into(),
                        toml::Value::String(entry.path.to_string_lossy().into_owned()),
                    );
                    toml::Value::Table(item)
                })
                .collect();
            table.insert("workspaces".into(), toml::Value::Array(items));
        }

        let text = toml::to_string_pretty(&table)
            .map_err(|error| config_error("config_write_failed", "write", path, error))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| config_error("config_write_failed", "write", path, error))?;
        }
        fs::write(path, text)
            .map_err(|error| config_error("config_write_failed", "write", path, error))
    }

    pub fn list(&self) -> &[WorkspaceEntry] {
        &self.workspaces
    }

    pub fn active_entry(&self) -> Option<&WorkspaceEntry> {
        let name = self.active_workspace.as_deref()?;
        self.workspaces.iter().find(|entry| entry.name == name)
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active_entry().map(|entry| entry.path.as_path())
    }

    /// Find an entry by exact name first, then by normalized path comparison.
    pub fn find(&self, target: &str) -> Option<&WorkspaceEntry> {
        self.find_index(target).map(|idx| &self.workspaces[idx])
    }

    /// Add a Workspace entry to the configuration.
    ///
    /// When `name` is omitted, a unique name is derived from the directory name.
    /// When `activate` is true or no active Workspace is currently set, the new
    /// entry becomes active.
    pub fn add(
        &mut self,
        name: Option<&str>,
        path: PathBuf,
        activate: bool,
    ) -> Result<WorkspaceEntry, WorkspaceError> {
        if path.as_os_str().is_empty() {
            return Err(WorkspaceError {
                code: "invalid_path",
                message: "Workspace path cannot be empty".into(),
                path: None,
            });
        }
        let target_cmp = comparable_path(&path);
        if let Some(existing) = self
            .workspaces
            .iter()
            .find(|entry| comparable_path(&entry.path) == target_cmp)
        {
            return Err(WorkspaceError {
                code: "duplicate_workspace",
                message: format!(
                    "Workspace path is already configured as {:?}: {}",
                    existing.name,
                    existing.path.display()
                ),
                path: Some(existing.path.clone()),
            });
        }

        let resolved_name = match name {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(WorkspaceError {
                        code: "invalid_workspace_name",
                        message: "Workspace name cannot be empty".into(),
                        path: Some(path),
                    });
                }
                if self.workspaces.iter().any(|entry| entry.name == trimmed) {
                    return Err(WorkspaceError {
                        code: "duplicate_workspace",
                        message: format!("Workspace name {trimmed:?} is already configured"),
                        path: Some(path),
                    });
                }
                trimmed.to_owned()
            }
            None => self.unique_derived_name(&path),
        };

        let entry = WorkspaceEntry {
            name: resolved_name,
            path,
        };
        if activate || self.active_workspace.is_none() || self.active_entry().is_none() {
            self.active_workspace = Some(entry.name.clone());
        }
        self.workspaces.push(entry.clone());
        Ok(entry)
    }

    /// Switch the active Workspace by name or path.
    pub fn set_active(&mut self, target: &str) -> Result<WorkspaceEntry, WorkspaceError> {
        let Some(index) = self.find_index(target) else {
            return Err(WorkspaceError {
                code: "workspace_not_found",
                message: format!("Configured workspace {target:?} was not found"),
                path: None,
            });
        };
        let entry = self.workspaces[index].clone();
        self.active_workspace = Some(entry.name.clone());
        Ok(entry)
    }

    /// Remove a configured Workspace by name or path.
    ///
    /// If the removed entry was active, the first remaining entry becomes active
    /// (or `None` when the list becomes empty).
    pub fn remove(&mut self, target: &str) -> Result<WorkspaceEntry, WorkspaceError> {
        let Some(index) = self.find_index(target) else {
            return Err(WorkspaceError {
                code: "workspace_not_found",
                message: format!("Configured workspace {target:?} was not found"),
                path: None,
            });
        };
        let removed = self.workspaces.remove(index);
        if self.active_workspace.as_deref() == Some(removed.name.as_str()) {
            self.active_workspace = self.workspaces.first().map(|entry| entry.name.clone());
        }
        Ok(removed)
    }

    fn find_index(&self, target: &str) -> Option<usize> {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(index) = self
            .workspaces
            .iter()
            .position(|entry| entry.name == trimmed)
        {
            return Some(index);
        }
        let target_cmp = comparable_path(Path::new(trimmed));
        self.workspaces
            .iter()
            .position(|entry| comparable_path(&entry.path) == target_cmp)
    }

    fn unique_derived_name(&self, path: &Path) -> String {
        let base = derive_workspace_name(path);
        if !self.workspaces.iter().any(|entry| entry.name == base) {
            return base;
        }
        let mut suffix = 2usize;
        loop {
            let candidate = format!("{base}-{suffix}");
            if !self.workspaces.iter().any(|entry| entry.name == candidate) {
                return candidate;
            }
            suffix += 1;
        }
    }
}

/// Validate that `path` is an existing directory containing `tasks/` and return
/// its absolute path.
pub fn validate_workspace_path(path: &Path) -> Result<PathBuf, WorkspaceError> {
    if path.as_os_str().is_empty() {
        return Err(WorkspaceError {
            code: "invalid_path",
            message: "Workspace path cannot be empty".into(),
            path: None,
        });
    }
    if !path.is_dir() {
        return Err(WorkspaceError {
            code: "invalid_path",
            message: format!("Directory not found: {}", path.display()),
            path: Some(path.to_path_buf()),
        });
    }
    if !path.join("tasks").is_dir() {
        return Err(WorkspaceError {
            code: "invalid_path",
            message: format!(
                "No tasks/ directory in {}; choose the agent-workspace repository itself",
                path.display()
            ),
            path: Some(path.to_path_buf()),
        });
    }
    Ok(std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

impl Workspace {
    pub fn discover(options: &WorkspaceOptions) -> Result<Self, WorkspaceError> {
        Self::discover_with(options, awm_config_path())
    }

    /// Path of AWM's own configuration file, or `None` when the platform's
    /// configuration directory is unavailable.
    pub fn config_path() -> Option<PathBuf> {
        awm_config_path()
    }

    /// Returns the highest-priority environment variable overriding the active
    /// Workspace, if any (`AGENT_WORKSPACE_REPO`, `AWM_WORKSPACE`, or `AWM_TRACE_ROOT`).
    pub fn env_override() -> Option<(&'static str, PathBuf)> {
        if let Some(path) = env_path("AGENT_WORKSPACE_REPO") {
            return Some(("AGENT_WORKSPACE_REPO", path));
        }
        if let Some(path) = env_path("AWM_WORKSPACE") {
            return Some(("AWM_WORKSPACE", path));
        }
        if let Some(path) = env_path("AWM_TRACE_ROOT") {
            return Some(("AWM_TRACE_ROOT", normalize_trace_root_to_repo(&path)));
        }
        None
    }

    pub fn repo_root(&self) -> Option<&Path> {
        let tasks = self.trace_root.as_deref()?;
        let repo = tasks.parent()?;
        fs::symlink_metadata(repo)
            .is_ok_and(|metadata| metadata.is_dir())
            .then_some(repo)
    }

    fn discover_with(
        options: &WorkspaceOptions,
        awm_config_path: Option<PathBuf>,
    ) -> Result<Self, WorkspaceError> {
        let repo = options
            .workspace
            .clone()
            .or_else(|| Self::env_override().map(|(_, path)| path));
        let mut warnings = Vec::new();
        let awm_config = if repo.is_none() {
            match awm_config_path.as_deref().map(WorkspaceConfig::load) {
                Some(Ok(config)) => config,
                Some(Err(error)) => {
                    warnings.push(error.to_string());
                    WorkspaceConfig::default()
                }
                None => WorkspaceConfig::default(),
            }
        } else {
            WorkspaceConfig::default()
        };

        let configured_repo = if repo.is_none() {
            let active = awm_config.active_path().map(Path::to_path_buf);
            if active.is_none() {
                if let Some(name) = &awm_config.active_workspace {
                    warnings.push(format!(
                        "Configured active_workspace {name:?} was not found in workspaces list"
                    ));
                }
            }
            active
        } else {
            None
        };

        let trace_root = repo
            .map(|repo| repo.join("tasks"))
            .or_else(|| configured_repo.map(|repo| repo.join("tasks")))
            .or_else(|| {
                let cwd = env::current_dir().ok()?;
                let tasks = cwd.join("tasks");
                (tasks.is_dir() && cwd.join("workflows").is_dir()).then_some(tasks)
            })
            .and_then(|path| canonical_dir(&path));
        if let Some(path) = &options.workspace {
            if trace_root.is_none() {
                return Err(invalid_path(
                    "--workspace",
                    path,
                    "a repository containing tasks/",
                ));
            }
        }

        if trace_root.is_none() {
            return Err(WorkspaceError {
                code: "workspace_not_found",
                message: "No workspace tasks/ directory was found".into(),
                path: None,
            });
        }

        let mut workspace = Self {
            trace_root,
            warnings,
            tag_dictionary: None,
        };
        let loaded = crate::load_tag_dictionary(&workspace);
        workspace.tag_dictionary = Some(loaded.dictionary);
        workspace.warnings.extend(loaded.warnings);
        Ok(workspace)
    }
}

fn normalize_trace_root_to_repo(path: &Path) -> PathBuf {
    if path.file_name().is_some_and(|name| name == "tasks") {
        path.parent().unwrap_or_else(|| Path::new(".")).to_owned()
    } else {
        path.to_owned()
    }
}

fn derive_workspace_name(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("default")
        .to_owned()
}

fn comparable_path(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    strip_verbatim_prefix(&resolved)
}

#[cfg(windows)]
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{stripped}"));
    }
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(stripped);
    }
    path.to_path_buf()
}

#[cfg(not(windows))]
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    path.to_path_buf()
}

fn canonical_dir(path: &Path) -> Option<PathBuf> {
    fs::symlink_metadata(path).ok()?.is_dir().then_some(())?;
    fs::canonicalize(path).ok()
}

fn invalid_path(flag: &str, path: &Path, expected: &str) -> WorkspaceError {
    WorkspaceError {
        code: "invalid_path",
        message: format!("{flag} requires {expected}: {}", path.display()),
        path: Some(path.to_path_buf()),
    }
}

fn config_error(
    code: &'static str,
    action: &str,
    path: &Path,
    error: impl std::fmt::Display,
) -> WorkspaceError {
    WorkspaceError {
        code,
        message: format!(
            "Cannot {action} configuration file {}: {error}",
            path.display()
        ),
        path: Some(path.to_path_buf()),
    }
}

fn env_path(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn awm_config_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let config = env_path("APPDATA");
    #[cfg(not(windows))]
    let config = env_path("HOME").map(|path| path.join(".config"));
    config.map(|path| path.join("awm/config.toml"))
}

#[cfg(test)]
mod tests;

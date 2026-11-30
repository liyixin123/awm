use serde::{Deserialize, Serialize};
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

#[derive(Default, Deserialize)]
struct AwmConfig {
    trace_root: Option<PathBuf>,
    workspace: Option<PathBuf>,
}

/// Location of the repository containing the task directories.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct WorkspaceConfig {
    pub workspace: Option<PathBuf>,
}

impl WorkspaceConfig {
    /// Read the configured location from the file at `path`.
    ///
    /// A missing file means nothing is configured yet. A `trace_root` key is
    /// reported as `workspace`, because both keys locate the same Trace Root and
    /// [`Self::save`] stores the choice as `workspace`.
    pub fn load(path: &Path) -> Result<Self, WorkspaceError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(config_error("config_unreadable", "read", path, error)),
        };
        let config: AwmConfig = toml::from_str(&text)
            .map_err(|error| config_error("invalid_config", "parse", path, error))?;
        Ok(Self {
            workspace: config.workspace.or_else(|| {
                config.trace_root.map(|path| {
                    if path.file_name().is_some_and(|name| name == "tasks") {
                        path.parent().unwrap_or_else(|| Path::new(".")).to_owned()
                    } else {
                        path
                    }
                })
            }),
        })
    }

    /// Replace the location stored in the file at `path`, creating missing parent
    /// directories and preserving unrelated keys.
    ///
    /// Saving consolidates legacy settings into the workspace location.
    pub fn save(&self, path: &Path) -> Result<(), WorkspaceError> {
        let mut table = match fs::read_to_string(path) {
            Ok(text) => text
                .parse::<toml::Table>()
                .map_err(|error| config_error("invalid_config", "parse", path, error))?,
            Err(error) if error.kind() == ErrorKind::NotFound => toml::Table::new(),
            Err(error) => return Err(config_error("config_unreadable", "read", path, error)),
        };
        table.remove("trace_root");
        set_path(&mut table, "workspace", self.workspace.as_deref());
        table.remove("data_root");
        let text = toml::to_string_pretty(&table)
            .map_err(|error| config_error("config_write_failed", "write", path, error))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| config_error("config_write_failed", "write", path, error))?;
        }
        fs::write(path, text)
            .map_err(|error| config_error("config_write_failed", "write", path, error))
    }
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

    pub(crate) fn repo_root(&self) -> Option<&Path> {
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
            .or_else(|| env_path("AGENT_WORKSPACE_REPO"));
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

        let trace_root = repo
            .map(|repo| repo.join("tasks"))
            .or_else(|| awm_config.workspace.map(|repo| repo.join("tasks")))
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

fn set_path(table: &mut toml::Table, key: &str, path: Option<&Path>) {
    match path {
        Some(path) => {
            table.insert(
                key.into(),
                toml::Value::String(path.to_string_lossy().into_owned()),
            );
        }
        None => {
            table.remove(key);
        }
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

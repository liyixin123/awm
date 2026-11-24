use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct WorkspaceOptions {
    /// Repository containing the date-organized tasks directory.
    pub workspace: Option<PathBuf>,
    pub data_root: Option<PathBuf>,
    pub config: Option<PathBuf>,
}

#[derive(Debug, Default, Serialize)]
pub struct Workspace {
    pub trace_root: Option<PathBuf>,
    pub data_root: Option<PathBuf>,
    #[serde(skip)]
    pub warnings: Vec<String>,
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
    data_root: Option<PathBuf>,
}

#[derive(Default, Deserialize)]
struct RuntimeConfig {
    data_root: Option<PathBuf>,
}

impl Workspace {
    pub fn discover(options: &WorkspaceOptions) -> Result<Self, WorkspaceError> {
        let repo = options
            .workspace
            .clone()
            .or_else(|| env_path("AGENT_WORKSPACE_REPO"));
        let data = options
            .data_root
            .clone()
            .or_else(|| env_path("AGENT_WORKSPACE_DATA_ROOT"));

        let mut warnings = Vec::new();
        let awm_config: AwmConfig = if repo.is_none() || data.is_none() {
            read_config(awm_config_path(), &mut warnings, false, toml::from_str)
        } else {
            AwmConfig::default()
        };

        let trace_root = repo
            .map(|repo| repo.join("tasks"))
            .or_else(|| {
                awm_config.trace_root.map(|path| {
                    let tasks = path.join("tasks");
                    if tasks.is_dir() {
                        tasks
                    } else {
                        path
                    }
                })
            })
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

        let data_root = data
            .or(awm_config.data_root)
            .or_else(|| {
                let runtime_config_path = options
                    .config
                    .clone()
                    .or_else(|| env_path("AGENT_WORKSPACE_CONFIG"))
                    .or_else(|| default_data_root().map(|path| path.join("config/workspace.json")));
                let runtime_config: RuntimeConfig = read_config(
                    runtime_config_path,
                    &mut warnings,
                    options.config.is_some(),
                    |text| serde_json::from_str(text),
                );
                runtime_config.data_root
            })
            .or_else(default_data_root)
            .and_then(|path| canonical_dir(&path));
        if let Some(path) = &options.data_root {
            if data_root.is_none() {
                return Err(invalid_path("--data-root", path, "an existing directory"));
            }
        }

        if trace_root.is_none() && data_root.is_none() {
            return Err(WorkspaceError {
                code: "workspace_not_found",
                message: "Neither Trace Root nor Data Root was found".into(),
                path: None,
            });
        }
        if trace_root.is_none() {
            warnings.push("Trace Root was not found".into());
        }
        if data_root.is_none() {
            warnings.push("Data Root was not found".into());
        }

        Ok(Self {
            trace_root,
            data_root,
            warnings,
        })
    }
}

fn canonical_dir(path: &Path) -> Option<PathBuf> {
    let path = fs::canonicalize(path).ok()?;
    path.is_dir().then_some(path)
}

fn invalid_path(flag: &str, path: &Path, expected: &str) -> WorkspaceError {
    WorkspaceError {
        code: "invalid_path",
        message: format!("{flag} requires {expected}: {}", path.display()),
        path: Some(path.to_path_buf()),
    }
}

fn read_config<T: Default, E: std::fmt::Display>(
    path: Option<PathBuf>,
    warnings: &mut Vec<String>,
    explicit: bool,
    parse: impl FnOnce(&str) -> Result<T, E>,
) -> T {
    let Some(path) = path else {
        return T::default();
    };
    if explicit && !path.is_file() {
        warnings.push(format!(
            "--config requires a workspace.json file: {}",
            path.display()
        ));
        return T::default();
    }
    match fs::read_to_string(&path) {
        Ok(contents) => match parse(&contents) {
            Ok(config) => config,
            Err(error) => {
                warnings.push(format!("Cannot parse {}: {error}", path.display()));
                T::default()
            }
        },
        Err(error) => {
            if explicit || error.kind() != ErrorKind::NotFound {
                warnings.push(format!("Cannot read {}: {error}", path.display()));
            }
            T::default()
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

fn default_data_root() -> Option<PathBuf> {
    #[cfg(windows)]
    let data = env_path("LOCALAPPDATA");
    #[cfg(target_os = "macos")]
    let data = env_path("HOME").map(|path| path.join("Library/Application Support"));
    #[cfg(not(any(windows, target_os = "macos")))]
    let data = env_path("XDG_DATA_HOME")
        .or_else(|| env_path("HOME").map(|path| path.join(".local/share")));
    data.map(|path| path.join("agent-workspace"))
}

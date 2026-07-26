use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MIN_REFRESH_MS: u64 = 500;
pub const MAX_REFRESH_MS: u64 = 60_000;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("could not determine the platform configuration directory")]
    DirectoryUnavailable,
    #[error("failed to read configuration at {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid TOML in {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("invalid configuration: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub version: u16,
    pub refresh: RefreshConfig,
    pub display: DisplayConfig,
    pub actions: ActionsConfig,
    pub docker: DockerConfig,
    pub project_detection: ProjectDetectionConfig,
    pub projects: Vec<RegisteredProject>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            refresh: RefreshConfig::default(),
            display: DisplayConfig::default(),
            actions: ActionsConfig::default(),
            docker: DockerConfig::default(),
            project_detection: ProjectDetectionConfig::default(),
            projects: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RefreshConfig {
    pub interval_ms: u64,
    pub pause_when_unfocused: bool,
}

impl Default for RefreshConfig {
    fn default() -> Self {
        Self {
            interval_ms: 2_000,
            pause_when_unfocused: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DisplayConfig {
    pub show_udp: bool,
    pub show_loopback: bool,
    pub show_ipv6: bool,
    pub resolve_project_names: bool,
    pub compact_addresses: bool,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            show_udp: false,
            show_loopback: true,
            show_ipv6: true,
            resolve_project_names: true,
            compact_addresses: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActionsConfig {
    pub default_process_signal: String,
    pub confirmation_required: bool,
    pub allow_force_kill: bool,
    pub allow_container_stop: bool,
    pub container_stop_timeout_seconds: u64,
}

impl Default for ActionsConfig {
    fn default() -> Self {
        Self {
            default_process_signal: "term".into(),
            confirmation_required: true,
            allow_force_kill: true,
            allow_container_stop: true,
            container_stop_timeout_seconds: 10,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DockerConfig {
    pub enabled: bool,
    pub socket: String,
}

impl Default for DockerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            socket: "auto".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectDetectionConfig {
    pub max_parent_depth: usize,
}

impl Default for ProjectDetectionConfig {
    fn default() -> Self {
        Self {
            max_parent_depth: 8,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredProject {
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub scheme: Option<String>,
}

#[must_use]
pub fn config_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "portui").map(|dirs| dirs.config_dir().join("config.toml"))
}

pub fn load() -> Result<Config, ConfigError> {
    let path = config_path().ok_or(ConfigError::DirectoryUnavailable)?;
    if !path.exists() {
        return Ok(Config::default());
    }
    load_from(&path)
}

pub fn load_from(path: &Path) -> Result<Config, ConfigError> {
    let source = fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let config = toml::from_str::<Config>(&source).map_err(|source| ConfigError::Parse {
        path: path.to_path_buf(),
        source,
    })?;
    validate(&config)?;
    Ok(config)
}

pub fn validate(config: &Config) -> Result<(), ConfigError> {
    if config.version != 1 {
        return Err(ConfigError::Validation(format!(
            "unsupported version {}; expected 1",
            config.version
        )));
    }
    if !(MIN_REFRESH_MS..=MAX_REFRESH_MS).contains(&config.refresh.interval_ms) {
        return Err(ConfigError::Validation(format!(
            "refresh.interval_ms must be between {MIN_REFRESH_MS} and {MAX_REFRESH_MS}"
        )));
    }
    if !(1..=300).contains(&config.actions.container_stop_timeout_seconds) {
        return Err(ConfigError::Validation(
            "actions.container_stop_timeout_seconds must be between 1 and 300".into(),
        ));
    }
    if !matches!(
        config
            .actions
            .default_process_signal
            .to_ascii_lowercase()
            .as_str(),
        "term" | "int"
    ) {
        return Err(ConfigError::Validation(
            "actions.default_process_signal must be term or int".into(),
        ));
    }
    if !(1..=64).contains(&config.project_detection.max_parent_depth) {
        return Err(ConfigError::Validation(
            "project_detection.max_parent_depth must be between 1 and 64".into(),
        ));
    }
    validate_docker_socket(&config.docker.socket)?;

    let mut names = HashSet::new();
    let mut roots = HashSet::new();
    for project in &config.projects {
        if project.name.trim().is_empty() || !names.insert(project.name.to_ascii_lowercase()) {
            return Err(ConfigError::Validation(format!(
                "project names must be non-empty and unique: {}",
                project.name
            )));
        }
        if !project.path.is_absolute() || !project.path.is_dir() {
            return Err(ConfigError::Validation(format!(
                "project path must be an existing absolute directory: {}",
                project.path.display()
            )));
        }
        let root = project
            .path
            .canonicalize()
            .map_err(|error| ConfigError::Validation(error.to_string()))?;
        if !roots.insert(root) {
            return Err(ConfigError::Validation(format!(
                "duplicate project root: {}",
                project.path.display()
            )));
        }
        if let Some(scheme) = &project.scheme
            && !matches!(scheme.as_str(), "http" | "https")
        {
            return Err(ConfigError::Validation(format!(
                "project scheme must be http or https: {scheme}"
            )));
        }
    }
    Ok(())
}

fn validate_docker_socket(value: &str) -> Result<(), ConfigError> {
    let local = value == "auto"
        || value.starts_with("unix://")
        || value.starts_with("npipe://")
        || value.starts_with("tcp://127.0.0.1:")
        || value.starts_with("tcp://[::1]:")
        || value.starts_with("tcp://localhost:");
    if local {
        Ok(())
    } else {
        Err(ConfigError::Validation(
            "docker.socket must be auto or a local unix, npipe, or loopback endpoint".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_fast_refresh() {
        let mut config = Config::default();
        config.refresh.interval_ms = 10;
        assert!(validate(&config).is_err());
    }

    #[test]
    fn rejects_remote_docker() {
        let mut config = Config::default();
        config.docker.socket = "tcp://example.com:2375".into();
        assert!(validate(&config).is_err());
    }
}

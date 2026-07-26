use std::{
    collections::HashMap,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::Mutex,
};

use portui_config::{Config, RegisteredProject};
use portui_core::{
    AddressSuggestion, ContainerIdentity, PortBinding, ProcessIdentity, ProjectIdentity,
    ProjectSource, SuggestionConfidence, TransportProtocol,
};
use thiserror::Error;
use url::Url;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("project resolution failed for {0}")]
    InvalidPath(PathBuf),
}

#[derive(Debug)]
pub struct ProjectResolver {
    projects: Vec<RegisteredProject>,
    max_parent_depth: usize,
    cache: Mutex<HashMap<PathBuf, Option<ProjectIdentity>>>,
}

impl ProjectResolver {
    #[must_use]
    pub fn new(config: &Config) -> Self {
        let mut projects = config.projects.clone();
        projects.sort_by_key(|project| std::cmp::Reverse(project.path.components().count()));
        Self {
            projects,
            max_parent_depth: config.project_detection.max_parent_depth,
            cache: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn resolve(
        &self,
        process: Option<&ProcessIdentity>,
        container: Option<&ContainerIdentity>,
    ) -> Option<ProjectIdentity> {
        if let Some(container) = container {
            if let Some(name) = &container.compose_project {
                let root = container
                    .compose_working_directory
                    .clone()
                    .unwrap_or_default();
                return Some(ProjectIdentity {
                    name: name.clone(),
                    root,
                    workspace: None,
                    source: ProjectSource::DockerComposeLabel,
                    url_scheme: container.url_scheme.clone(),
                });
            }
            if let Some(root) = &container.compose_working_directory {
                return Some(ProjectIdentity {
                    name: file_name(root),
                    root: root.clone(),
                    workspace: None,
                    source: ProjectSource::DockerComposeLabel,
                    url_scheme: container.url_scheme.clone(),
                });
            }
        }
        let process = process?;
        if let Some(cwd) = &process.current_directory {
            if let Ok(cache) = self.cache.lock()
                && let Some(project) = cache.get(cwd)
            {
                return project.clone();
            }
            let project = self.resolve_path(cwd);
            if let Ok(mut cache) = self.cache.lock() {
                cache.insert(cwd.clone(), project.clone());
            }
            if project.is_some() {
                return project;
            }
        }
        process
            .executable
            .as_deref()
            .and_then(|path| self.registered_match(path, ProjectSource::ExecutablePath))
    }

    fn resolve_path(&self, cwd: &Path) -> Option<ProjectIdentity> {
        if let Some(project) = self.registered_match(cwd, ProjectSource::RegisteredProject) {
            return Some(project);
        }
        self.git_root(cwd).map(|root| ProjectIdentity {
            name: file_name(&root),
            workspace: cwd.strip_prefix(&root).ok().map(ToOwned::to_owned),
            root,
            source: ProjectSource::GitRepository,
            url_scheme: None,
        })
    }

    fn registered_match(&self, path: &Path, source: ProjectSource) -> Option<ProjectIdentity> {
        self.projects
            .iter()
            .find(|project| path.starts_with(&project.path))
            .map(|project| ProjectIdentity {
                name: project.name.clone(),
                root: project.path.clone(),
                workspace: path
                    .parent()
                    .unwrap_or(path)
                    .strip_prefix(&project.path)
                    .ok()
                    .filter(|value| !value.as_os_str().is_empty())
                    .map(ToOwned::to_owned),
                source,
                url_scheme: project.scheme.clone(),
            })
    }

    fn git_root(&self, start: &Path) -> Option<PathBuf> {
        let boundary = self
            .projects
            .iter()
            .find(|project| start.starts_with(&project.path))
            .map(|project| project.path.as_path());
        let mut current = Some(start);
        for _ in 0..=self.max_parent_depth {
            let directory = current?;
            if directory.join(".git").exists() {
                return Some(directory.to_path_buf());
            }
            if boundary == Some(directory) {
                break;
            }
            current = directory.parent();
        }
        None
    }
}

#[must_use]
pub fn suggest_address(binding: &PortBinding) -> AddressSuggestion {
    let host = match binding.local_address {
        address if address.is_unspecified() || address.is_loopback() => "localhost".to_string(),
        IpAddr::V4(address) => address.to_string(),
        IpAddr::V6(address) => format!("[{address}]"),
    };
    let address = format!("{host}:{}", binding.local_port);
    if binding.protocol != TransportProtocol::Tcp {
        return AddressSuggestion {
            url: None,
            address,
            confidence: None,
            reason: None,
        };
    }
    let configured = binding
        .container
        .as_ref()
        .and_then(|container| container.url_scheme.as_deref())
        .or_else(|| {
            binding
                .project
                .as_ref()
                .and_then(|project| project.url_scheme.as_deref())
        });
    let (scheme, confidence, reason) = if let Some(scheme) = configured {
        (
            scheme,
            SuggestionConfidence::Configured,
            "configured project or Docker scheme",
        )
    } else if matches!(binding.local_port, 443 | 8443 | 9443) {
        (
            "https",
            SuggestionConfidence::StrongInference,
            "common HTTPS port",
        )
    } else if is_likely_http(binding) {
        (
            "http",
            SuggestionConfidence::StrongInference,
            "known development web service",
        )
    } else {
        return AddressSuggestion {
            url: None,
            address,
            confidence: None,
            reason: None,
        };
    };
    AddressSuggestion {
        url: Url::parse(&format!("{scheme}://{address}")).ok(),
        address,
        confidence: Some(confidence),
        reason: Some(reason.into()),
    }
}

fn is_likely_http(binding: &PortBinding) -> bool {
    if matches!(
        binding.local_port,
        3000 | 3001 | 4000 | 5000 | 5173 | 8000 | 8001 | 8080 | 8081 | 8888
    ) {
        return true;
    }
    let Some(process) = &binding.process else {
        return false;
    };
    let haystack = format!(
        "{} {}",
        process.name.to_ascii_lowercase(),
        process.display_command().to_ascii_lowercase()
    );
    [
        "next", "vite", "astro", "nuxt", "rails", "django", "fastapi", "uvicorn", "axum",
    ]
    .iter()
    .any(|needle| haystack.contains(needle))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use portui_config::ProjectDetectionConfig;
    use tempfile::tempdir;

    #[test]
    fn selects_deepest_registered_project() {
        let root = tempdir().unwrap();
        let nested = root.path().join("apps/web");
        std::fs::create_dir_all(&nested).unwrap();
        let config = Config {
            projects: vec![
                RegisteredProject {
                    name: "root".into(),
                    path: root.path().to_path_buf(),
                    scheme: None,
                },
                RegisteredProject {
                    name: "web".into(),
                    path: nested.clone(),
                    scheme: Some("http".into()),
                },
            ],
            project_detection: ProjectDetectionConfig {
                max_parent_depth: 8,
            },
            ..Config::default()
        };
        let resolver = ProjectResolver::new(&config);
        let process = ProcessIdentity {
            pid: 1,
            name: "dev".into(),
            executable: None,
            command: Vec::new(),
            current_directory: Some(nested),
            user: None,
            parent_pid: None,
            started_at: None,
            command_redacted: false,
        };
        assert_eq!(resolver.resolve(Some(&process), None).unwrap().name, "web");
    }

    #[test]
    fn constructs_configured_local_url() {
        let mut binding =
            PortBinding::new(TransportProtocol::Tcp, "0.0.0.0".parse().unwrap(), 8443);
        binding.project = Some(ProjectIdentity {
            name: "web".into(),
            root: PathBuf::new(),
            workspace: None,
            source: ProjectSource::RegisteredProject,
            url_scheme: Some("https".into()),
        });
        let suggestion = suggest_address(&binding);
        assert_eq!(suggestion.url.unwrap().as_str(), "https://localhost:8443/");
        assert_eq!(
            suggestion.confidence,
            Some(SuggestionConfidence::Configured)
        );
    }
}

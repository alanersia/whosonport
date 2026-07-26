use std::{collections::HashMap, net::IpAddr, path::PathBuf, time::Duration};

use async_trait::async_trait;
use bollard::{
    Docker,
    models::{ContainerInspectResponse, ContainerSummary},
    query_parameters::{ListContainersOptionsBuilder, StopContainerOptionsBuilder},
};
use portui_core::{
    AttributionConfidence, ContainerIdentity, ContainerPort, ContainerState, PortBinding,
    PortBindingId, PortSource, TransportProtocol, sanitize_untrusted,
};
use thiserror::Error;
use tokio::time::timeout;

const DOCKER_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Error)]
pub enum DockerError {
    #[error("Docker is unavailable: {0}")]
    Unavailable(String),
    #[error("Docker request timed out")]
    Timeout,
    #[error("container {0} was not found")]
    NotFound(String),
    #[error("container identity changed")]
    StaleContainer,
    #[error("remote Docker endpoints are not allowed")]
    RemoteEndpoint,
}

#[derive(Debug, Clone, Default)]
pub struct DockerSnapshot {
    pub containers: Vec<ContainerIdentity>,
    pub bindings: Vec<PortBinding>,
}

#[async_trait]
pub trait DockerApi: Send + Sync {
    async fn snapshot(&self, include_stopped: bool) -> Result<DockerSnapshot, DockerError>;
    async fn inspect(&self, name_or_id: &str) -> Result<ContainerIdentity, DockerError>;
    async fn stop(&self, id: &str, timeout_seconds: u64) -> Result<(), DockerError>;
}

#[derive(Debug, Clone)]
pub struct DockerProvider {
    docker: Docker,
}

impl DockerProvider {
    pub fn connect(endpoint: &str) -> Result<Self, DockerError> {
        if !is_local_endpoint(endpoint) {
            return Err(DockerError::RemoteEndpoint);
        }
        let docker = if endpoint == "auto" {
            Docker::connect_with_local_defaults()
        } else {
            Docker::connect_with_host(endpoint)
        }
        .map_err(|error| DockerError::Unavailable(error.to_string()))?
        .with_timeout(DOCKER_TIMEOUT);
        Ok(Self { docker })
    }

    async fn inspect_raw(&self, id: &str) -> Result<ContainerInspectResponse, DockerError> {
        timeout(DOCKER_TIMEOUT, self.docker.inspect_container(id, None))
            .await
            .map_err(|_| DockerError::Timeout)?
            .map_err(|error| DockerError::Unavailable(error.to_string()))
    }
}

#[async_trait]
impl DockerApi for DockerProvider {
    async fn snapshot(&self, include_stopped: bool) -> Result<DockerSnapshot, DockerError> {
        let options = ListContainersOptionsBuilder::default()
            .all(include_stopped)
            .build();
        let summaries = timeout(DOCKER_TIMEOUT, self.docker.list_containers(Some(options)))
            .await
            .map_err(|_| DockerError::Timeout)?
            .map_err(|error| DockerError::Unavailable(error.to_string()))?;
        let mut snapshot = DockerSnapshot::default();
        for summary in summaries {
            let Some(id) = summary.id.as_deref() else {
                continue;
            };
            let inspect = self.inspect_raw(id).await?;
            let identity = identity_from(&summary, &inspect);
            append_bindings(&mut snapshot.bindings, &identity, &inspect);
            snapshot.containers.push(identity);
        }
        tracing::debug!(
            container_count = snapshot.containers.len(),
            published_binding_count = snapshot.bindings.len(),
            "Docker snapshot complete"
        );
        Ok(snapshot)
    }

    async fn inspect(&self, name_or_id: &str) -> Result<ContainerIdentity, DockerError> {
        let inspect = self.inspect_raw(name_or_id).await?;
        Ok(identity_from_inspect(&inspect))
    }

    async fn stop(&self, id: &str, timeout_seconds: u64) -> Result<(), DockerError> {
        let options = StopContainerOptionsBuilder::default()
            .t(timeout_seconds as i32)
            .build();
        timeout(
            Duration::from_secs(timeout_seconds.saturating_add(3)),
            self.docker.stop_container(id, Some(options)),
        )
        .await
        .map_err(|_| DockerError::Timeout)?
        .map_err(|error| DockerError::Unavailable(error.to_string()))
    }
}

#[must_use]
pub fn reconcile(host_bindings: Vec<PortBinding>, docker: DockerSnapshot) -> Vec<PortBinding> {
    let docker_keys = docker
        .bindings
        .iter()
        .map(binding_key)
        .collect::<std::collections::HashSet<_>>();
    let container_pids = docker
        .containers
        .iter()
        .filter_map(|container| container.pid.map(|pid| (pid, container)))
        .collect::<HashMap<_, _>>();
    let mut result = host_bindings
        .into_iter()
        .filter_map(|mut binding| {
            if docker_keys.contains(&binding_key(&binding)) {
                return None;
            }
            if let Some(container) = binding
                .owner_pid
                .and_then(|pid| container_pids.get(&pid))
                .copied()
            {
                binding.container = Some(container.clone());
                binding.source = PortSource::Docker;
                binding.attribution = AttributionConfidence::StrongInference;
                binding.id = PortBindingId(format!("{}:{}", binding.id.0, container.short_id));
            }
            Some(binding)
        })
        .collect::<Vec<_>>();
    result.extend(docker.bindings);
    result.sort_by_key(|binding| {
        (
            binding.local_port,
            binding.protocol == TransportProtocol::Udp,
            binding.local_address,
        )
    });
    result
}

fn append_bindings(
    bindings: &mut Vec<PortBinding>,
    identity: &ContainerIdentity,
    inspect: &ContainerInspectResponse,
) {
    let Some(ports) = inspect
        .network_settings
        .as_ref()
        .and_then(|settings| settings.ports.as_ref())
    else {
        return;
    };
    for (container_endpoint, host_bindings) in ports {
        let Some((container_port, protocol)) = parse_container_endpoint(container_endpoint) else {
            continue;
        };
        for host in host_bindings.iter().flatten() {
            let Some(port) = host
                .host_port
                .as_deref()
                .and_then(|value| value.parse::<u16>().ok())
            else {
                continue;
            };
            let address = host
                .host_ip
                .as_deref()
                .filter(|value| !value.is_empty())
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| "0.0.0.0".parse().expect("valid address"));
            let mut binding = PortBinding::new(protocol, address, port);
            binding.id =
                PortBindingId(format!("{protocol}:{address}:{port}:{}", identity.short_id));
            binding.source = PortSource::Docker;
            binding.container = Some(identity.clone());
            binding.container_port = Some(ContainerPort {
                port: container_port,
                protocol,
            });
            binding.attribution = AttributionConfidence::Confirmed;
            bindings.push(binding);
        }
    }
}

fn identity_from(
    summary: &ContainerSummary,
    inspect: &ContainerInspectResponse,
) -> ContainerIdentity {
    let mut identity = identity_from_inspect(inspect);
    if identity.image.is_empty() {
        identity.image = summary.image.clone().unwrap_or_default();
    }
    if identity.name.is_empty() {
        identity.name = summary
            .names
            .as_ref()
            .and_then(|names| names.first())
            .map_or_else(String::new, |name| name.trim_start_matches('/').to_string());
    }
    identity
}

fn identity_from_inspect(inspect: &ContainerInspectResponse) -> ContainerIdentity {
    let id = inspect.id.clone().unwrap_or_default();
    let labels = inspect
        .config
        .as_ref()
        .and_then(|config| config.labels.as_ref());
    ContainerIdentity {
        short_id: id.chars().take(12).collect(),
        id,
        name: sanitize_untrusted(
            inspect
                .name
                .as_deref()
                .unwrap_or_default()
                .trim_start_matches('/'),
        ),
        image: sanitize_untrusted(
            inspect
                .config
                .as_ref()
                .and_then(|config| config.image.as_deref())
                .or(inspect.image.as_deref())
                .unwrap_or_default(),
        ),
        compose_project: label(labels, "com.docker.compose.project"),
        compose_service: label(labels, "com.docker.compose.service"),
        compose_working_directory: label(labels, "com.docker.compose.project.working_dir")
            .map(PathBuf::from),
        url_scheme: label(labels, "io.portui.url-scheme")
            .filter(|scheme| matches!(scheme.as_str(), "http" | "https")),
        state: inspect
            .state
            .as_ref()
            .map_or(ContainerState::Unknown, |state| {
                if state.paused == Some(true) {
                    ContainerState::Paused
                } else if state.restarting == Some(true) {
                    ContainerState::Restarting
                } else if state.running == Some(true) {
                    ContainerState::Running
                } else {
                    ContainerState::Exited
                }
            }),
        pid: inspect
            .state
            .as_ref()
            .and_then(|state| state.pid)
            .and_then(|pid| u32::try_from(pid).ok()),
    }
}

fn label(labels: Option<&HashMap<String, String>>, name: &str) -> Option<String> {
    labels
        .and_then(|labels| labels.get(name))
        .map(|value| sanitize_untrusted(value))
}

fn parse_container_endpoint(value: &str) -> Option<(u16, TransportProtocol)> {
    let (port, protocol) = value.split_once('/')?;
    let protocol = match protocol {
        "tcp" => TransportProtocol::Tcp,
        "udp" => TransportProtocol::Udp,
        _ => return None,
    };
    Some((port.parse().ok()?, protocol))
}

fn binding_key(binding: &PortBinding) -> (IpAddr, u16, TransportProtocol) {
    (binding.local_address, binding.local_port, binding.protocol)
}

fn is_local_endpoint(endpoint: &str) -> bool {
    endpoint == "auto"
        || endpoint.starts_with("unix://")
        || endpoint.starts_with("npipe://")
        || endpoint.starts_with("tcp://127.0.0.1:")
        || endpoint.starts_with("tcp://[::1]:")
        || endpoint.starts_with("tcp://localhost:")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container() -> ContainerIdentity {
        ContainerIdentity {
            id: "a".repeat(64),
            short_id: "a".repeat(12),
            name: "db".into(),
            image: "postgres:17".into(),
            compose_project: Some("app".into()),
            compose_service: Some("db".into()),
            compose_working_directory: None,
            url_scheme: None,
            state: ContainerState::Running,
            pid: None,
        }
    }

    #[test]
    fn docker_binding_replaces_proxy_row() {
        let host = PortBinding::new(TransportProtocol::Tcp, "127.0.0.1".parse().unwrap(), 5432);
        let mut published = host.clone();
        published.source = PortSource::Docker;
        published.container = Some(container());
        let rows = reconcile(
            vec![host],
            DockerSnapshot {
                containers: vec![container()],
                bindings: vec![published],
            },
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].source, PortSource::Docker);
    }

    #[test]
    fn rejects_remote_endpoint() {
        assert!(!is_local_endpoint("tcp://example.com:2375"));
    }

    #[test]
    fn parses_remapped_container_endpoint() {
        assert_eq!(
            parse_container_endpoint("5432/tcp"),
            Some((5432, TransportProtocol::Tcp))
        );
    }

    #[test]
    fn sanitizes_compose_labels() {
        let mut labels = HashMap::new();
        labels.insert(
            "com.docker.compose.project".into(),
            "bad\u{1b}[2Jproject".into(),
        );
        let inspect = ContainerInspectResponse {
            id: Some("a".repeat(64)),
            config: Some(bollard::models::ContainerConfig {
                labels: Some(labels),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            identity_from_inspect(&inspect).compose_project.as_deref(),
            Some("bad[2Jproject")
        );
    }
}

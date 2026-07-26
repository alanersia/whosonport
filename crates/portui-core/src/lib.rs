use std::{
    net::IpAddr,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use url::Url;

pub const JSON_SCHEMA_VERSION: u16 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PortBindingId(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransportProtocol {
    Tcp,
    Udp,
}

impl std::fmt::Display for TransportProtocol {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocketState {
    Listen,
    Established,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortSource {
    Host,
    Docker,
    DockerProxy,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionConfidence {
    Confirmed,
    StrongInference,
    WeakInference,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessFingerprint {
    pub pid: u32,
    #[serde(with = "time::serde::timestamp::option")]
    pub started_at: Option<OffsetDateTime>,
    pub executable: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessIdentity {
    pub pid: u32,
    pub name: String,
    pub executable: Option<PathBuf>,
    pub command: Vec<String>,
    pub current_directory: Option<PathBuf>,
    pub user: Option<String>,
    pub parent_pid: Option<u32>,
    #[serde(with = "time::serde::timestamp::option")]
    pub started_at: Option<OffsetDateTime>,
    pub command_redacted: bool,
}

impl ProcessIdentity {
    #[must_use]
    pub fn fingerprint(&self) -> ProcessFingerprint {
        ProcessFingerprint {
            pid: self.pid,
            started_at: self.started_at,
            executable: self.executable.clone(),
        }
    }

    #[must_use]
    pub fn display_command(&self) -> String {
        self.command.join(" ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerState {
    Running,
    Paused,
    Restarting,
    Exited,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerIdentity {
    pub id: String,
    pub short_id: String,
    pub name: String,
    pub image: String,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    pub compose_working_directory: Option<PathBuf>,
    pub url_scheme: Option<String>,
    pub state: ContainerState,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSource {
    ProcessWorkingDirectory,
    ExecutablePath,
    DockerComposeLabel,
    RegisteredProject,
    GitRepository,
    Inferred,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectIdentity {
    pub name: String,
    pub root: PathBuf,
    pub workspace: Option<PathBuf>,
    pub source: ProjectSource,
    pub url_scheme: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerPort {
    pub port: u16,
    pub protocol: TransportProtocol,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exposure {
    Loopback,
    AllIpv4Interfaces,
    AllIpv6Interfaces,
    NetworkInterface,
}

impl Exposure {
    #[must_use]
    pub fn from_address(address: IpAddr) -> Self {
        if address.is_loopback() {
            Self::Loopback
        } else if address.is_unspecified() {
            match address {
                IpAddr::V4(_) => Self::AllIpv4Interfaces,
                IpAddr::V6(_) => Self::AllIpv6Interfaces,
            }
        } else {
            Self::NetworkInterface
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortBinding {
    pub id: PortBindingId,
    pub protocol: TransportProtocol,
    pub local_address: IpAddr,
    pub local_port: u16,
    pub state: SocketState,
    pub socket_id: Option<u64>,
    pub owner_pid: Option<u32>,
    pub process: Option<ProcessIdentity>,
    pub source: PortSource,
    pub container: Option<ContainerIdentity>,
    pub container_port: Option<ContainerPort>,
    pub project: Option<ProjectIdentity>,
    pub attribution: AttributionConfidence,
    pub exposure: Exposure,
}

impl PortBinding {
    #[must_use]
    pub fn new(protocol: TransportProtocol, local_address: IpAddr, local_port: u16) -> Self {
        let id = PortBindingId(format!("{protocol}:{local_address}:{local_port}"));
        Self {
            id,
            protocol,
            local_address,
            local_port,
            state: SocketState::Listen,
            socket_id: None,
            owner_pid: None,
            process: None,
            source: PortSource::Unknown,
            container: None,
            container_port: None,
            project: None,
            attribution: AttributionConfidence::Unknown,
            exposure: Exposure::from_address(local_address),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkCapabilities {
    pub tcp: bool,
    pub udp: bool,
    pub pid_ownership: bool,
    pub process_executable: bool,
    pub process_working_directory: bool,
    pub user_ownership: bool,
    pub ipv6: bool,
    pub container_attribution: bool,
}

impl NetworkCapabilities {
    pub const FULL: Self = Self {
        tcp: true,
        udp: true,
        pid_ownership: true,
        process_executable: true,
        process_working_directory: true,
        user_ownership: true,
        ipv6: true,
        container_attribution: true,
    };
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotWarning {
    PermissionRestricted,
    DockerUnavailable(String),
    Partial(String),
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkSnapshot {
    pub generated_at: OffsetDateTime,
    pub duration: Duration,
    pub capabilities: NetworkCapabilities,
    pub bindings: Vec<PortBinding>,
    pub warnings: Vec<SnapshotWarning>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JsonDocument<T> {
    pub schema_version: u16,
    pub generated_at: OffsetDateTime,
    #[serde(flatten)]
    pub payload: T,
}

impl<T> JsonDocument<T> {
    #[must_use]
    pub fn new(payload: T) -> Self {
        Self {
            schema_version: JSON_SCHEMA_VERSION,
            generated_at: OffsetDateTime::now_utc(),
            payload,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictVerdict {
    Available,
    Occupied,
    Indeterminate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictResult {
    pub verdict: ConflictVerdict,
    pub target_address: Option<IpAddr>,
    pub port: u16,
    pub protocol: TransportProtocol,
    pub matches: Vec<PortBinding>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionConfidence {
    Configured,
    StrongInference,
    WeakInference,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressSuggestion {
    pub url: Option<Url>,
    pub address: String,
    pub confidence: Option<SuggestionConfidence>,
    pub reason: Option<String>,
}

#[must_use]
pub fn sanitize_untrusted(value: &str) -> String {
    value
        .chars()
        .filter_map(|character| match character {
            '\n' | '\r' | '\t' => Some(' '),
            character if character.is_control() => None,
            character => Some(character),
        })
        .collect()
}

#[must_use]
pub fn system_time_to_offset(value: SystemTime) -> Option<OffsetDateTime> {
    value
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_secs()).ok())
        .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn classifies_exposure() {
        assert_eq!(
            Exposure::from_address(Ipv4Addr::LOCALHOST.into()),
            Exposure::Loopback
        );
        assert_eq!(
            Exposure::from_address(Ipv4Addr::UNSPECIFIED.into()),
            Exposure::AllIpv4Interfaces
        );
        assert_eq!(
            Exposure::from_address(Ipv6Addr::UNSPECIFIED.into()),
            Exposure::AllIpv6Interfaces
        );
    }

    #[test]
    fn strips_terminal_controls() {
        assert_eq!(sanitize_untrusted("safe\u{1b}[31mred\n"), "safe[31mred ");
    }
}

use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

#[cfg(target_os = "linux")]
use std::{
    collections::{HashMap, HashSet},
    fs,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::Path,
    sync::Mutex,
};

#[cfg(target_os = "linux")]
use portui_core::SnapshotWarning;
use portui_core::{
    AttributionConfidence, NetworkCapabilities, NetworkSnapshot, PortBinding, PortSource,
    SocketState, TransportProtocol,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum NetworkError {
    #[error("network inspection is not supported on this platform")]
    Unsupported,
    #[error("network inspection failed: {0}")]
    Io(#[from] io::Error),
    #[error("native socket inspection failed: {0}")]
    Native(String),
    #[error("snapshot cancelled")]
    Cancelled,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapshotOptions {
    pub include_udp: bool,
    pub include_ipv6: bool,
}

impl Default for SnapshotOptions {
    fn default() -> Self {
        Self {
            include_udp: false,
            include_ipv6: true,
        }
    }
}

pub trait NetworkSnapshotProvider: Send + Sync {
    fn capabilities(&self) -> NetworkCapabilities;
    fn snapshot(
        &self,
        options: &SnapshotOptions,
        cancelled: &AtomicBool,
    ) -> Result<NetworkSnapshot, NetworkError>;
}

#[must_use]
pub fn system_provider() -> Box<dyn NetworkSnapshotProvider> {
    #[cfg(target_os = "linux")]
    {
        Box::new(LinuxProcProvider::default())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Box::new(NativeProvider)
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, Default)]
pub struct LinuxProcProvider {
    owners: Mutex<HashMap<u64, u32>>,
}

#[cfg(target_os = "linux")]
impl NetworkSnapshotProvider for LinuxProcProvider {
    fn capabilities(&self) -> NetworkCapabilities {
        NetworkCapabilities::FULL
    }

    fn snapshot(
        &self,
        options: &SnapshotOptions,
        cancelled: &AtomicBool,
    ) -> Result<NetworkSnapshot, NetworkError> {
        let started = Instant::now();
        let mut warnings = Vec::new();
        let mut bindings = Vec::new();
        for (path, protocol) in [
            ("/proc/net/tcp", TransportProtocol::Tcp),
            ("/proc/net/tcp6", TransportProtocol::Tcp),
            ("/proc/net/udp", TransportProtocol::Udp),
            ("/proc/net/udp6", TransportProtocol::Udp),
        ] {
            if protocol == TransportProtocol::Udp && !options.include_udp {
                continue;
            }
            if path.ends_with('6') && !options.include_ipv6 {
                continue;
            }
            if cancelled.load(Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            match fs::read_to_string(path) {
                Ok(table) => bindings.extend(parse_proc_table(&table, protocol)),
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                    warnings.push(SnapshotWarning::PermissionRestricted);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => warnings.push(SnapshotWarning::Partial(error.to_string())),
            }
        }
        let inodes = bindings
            .iter()
            .filter_map(|binding| binding.socket_id)
            .collect::<HashSet<_>>();
        let cached = self
            .owners
            .lock()
            .map_or_else(|_| HashMap::new(), |owners| owners.clone());
        let (owners, restricted) =
            map_socket_owners(Path::new("/proc"), &inodes, &cached, cancelled)?;
        if let Ok(mut cache) = self.owners.lock() {
            *cache = owners.clone();
        }
        if restricted {
            warnings.push(SnapshotWarning::PermissionRestricted);
        }
        for binding in &mut bindings {
            binding.owner_pid = binding
                .socket_id
                .and_then(|inode| owners.get(&inode).copied());
            if binding.owner_pid.is_some() {
                binding.source = PortSource::Host;
                binding.attribution = AttributionConfidence::Confirmed;
            }
        }
        bindings.sort_by_key(|binding| {
            (
                binding.local_port,
                binding.protocol == TransportProtocol::Udp,
                binding.local_address,
            )
        });
        warnings.dedup();
        let duration = started.elapsed();
        tracing::debug!(
            snapshot_duration_ms = duration.as_millis(),
            socket_count = bindings.len(),
            warning_count = warnings.len(),
            "network snapshot complete"
        );
        Ok(NetworkSnapshot {
            generated_at: time::OffsetDateTime::now_utc(),
            duration,
            capabilities: self.capabilities(),
            bindings,
            warnings,
        })
    }
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
struct NativeProvider;

#[cfg(not(target_os = "linux"))]
impl NetworkSnapshotProvider for NativeProvider {
    fn capabilities(&self) -> NetworkCapabilities {
        NetworkCapabilities::FULL
    }

    fn snapshot(
        &self,
        options: &SnapshotOptions,
        cancelled: &AtomicBool,
    ) -> Result<NetworkSnapshot, NetworkError> {
        use netstat2::{
            AddressFamilyFlags, ProtocolFlags, ProtocolSocketInfo, TcpState, get_sockets_info,
        };

        let started = Instant::now();
        let mut address_flags = AddressFamilyFlags::IPV4;
        if options.include_ipv6 {
            address_flags |= AddressFamilyFlags::IPV6;
        }
        let mut protocol_flags = ProtocolFlags::TCP;
        if options.include_udp {
            protocol_flags |= ProtocolFlags::UDP;
        }
        let sockets = get_sockets_info(address_flags, protocol_flags)
            .map_err(|error| NetworkError::Native(error.to_string()))?;
        let mut bindings = Vec::new();
        for socket in sockets {
            if cancelled.load(Ordering::Relaxed) {
                return Err(NetworkError::Cancelled);
            }
            let (protocol, address, port, state) = match socket.protocol_socket_info {
                ProtocolSocketInfo::Tcp(tcp) if tcp.state == TcpState::Listen => (
                    TransportProtocol::Tcp,
                    tcp.local_addr,
                    tcp.local_port,
                    SocketState::Listen,
                ),
                ProtocolSocketInfo::Udp(udp) => (
                    TransportProtocol::Udp,
                    udp.local_addr,
                    udp.local_port,
                    SocketState::Unknown,
                ),
                _ => continue,
            };
            let mut binding = PortBinding::new(protocol, address, port);
            binding.state = state;
            binding.owner_pid = socket.associated_pids.first().copied();
            if let Some(pid) = binding.owner_pid {
                binding.id.0.push_str(&format!(":{pid}"));
            }
            if binding.owner_pid.is_some() {
                binding.source = PortSource::Host;
                binding.attribution = AttributionConfidence::Confirmed;
            }
            bindings.push(binding);
        }
        let duration = started.elapsed();
        tracing::debug!(
            snapshot_duration_ms = duration.as_millis(),
            socket_count = bindings.len(),
            "network snapshot complete"
        );
        Ok(NetworkSnapshot {
            generated_at: time::OffsetDateTime::now_utc(),
            duration,
            capabilities: self.capabilities(),
            bindings,
            warnings: Vec::new(),
        })
    }
}

#[cfg(target_os = "linux")]
fn parse_proc_table(table: &str, protocol: TransportProtocol) -> Vec<PortBinding> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| parse_proc_line(line, protocol))
        .collect()
}

#[cfg(target_os = "linux")]
fn parse_proc_line(line: &str, protocol: TransportProtocol) -> Option<PortBinding> {
    let fields = line.split_ascii_whitespace().collect::<Vec<_>>();
    if fields.len() < 10 || (protocol == TransportProtocol::Tcp && fields[3] != "0A") {
        return None;
    }
    let (address, port) = parse_proc_endpoint(fields[1])?;
    let inode = fields[9].parse().ok();
    let mut binding = PortBinding::new(protocol, address, port);
    binding.socket_id = inode;
    if let Some(inode) = inode {
        binding.id.0.push_str(&format!(":{inode}"));
    }
    binding.state = if protocol == TransportProtocol::Tcp {
        SocketState::Listen
    } else {
        SocketState::Unknown
    };
    Some(binding)
}

#[cfg(target_os = "linux")]
fn parse_proc_endpoint(value: &str) -> Option<(IpAddr, u16)> {
    let (address, port) = value.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let address = match address.len() {
        8 => {
            let raw = u32::from_str_radix(address, 16).ok()?;
            IpAddr::V4(Ipv4Addr::from(raw.to_le_bytes()))
        }
        32 => {
            let mut octets = [0_u8; 16];
            for (index, chunk) in address.as_bytes().chunks_exact(8).enumerate() {
                let chunk = std::str::from_utf8(chunk).ok()?;
                let raw = u32::from_str_radix(chunk, 16).ok()?;
                octets[index * 4..index * 4 + 4].copy_from_slice(&raw.to_le_bytes());
            }
            IpAddr::V6(Ipv6Addr::from(octets))
        }
        _ => return None,
    };
    Some((address, port))
}

#[cfg(target_os = "linux")]
fn map_socket_owners(
    proc_root: &Path,
    wanted: &HashSet<u64>,
    cached: &HashMap<u64, u32>,
    cancelled: &AtomicBool,
) -> Result<(HashMap<u64, u32>, bool), NetworkError> {
    let mut owners = HashMap::new();
    let mut restricted = false;
    for (inode, pid) in cached {
        if wanted.contains(inode) && pid_owns_inode(proc_root, *pid, *inode) {
            owners.insert(*inode, *pid);
        }
    }
    for entry in fs::read_dir(proc_root)? {
        if owners.len() == wanted.len() {
            break;
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(NetworkError::Cancelled);
        }
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse().ok())
        else {
            continue;
        };
        match fs::read_dir(entry.path().join("fd")) {
            Ok(files) => {
                for file in files.flatten() {
                    let Ok(target) = fs::read_link(file.path()) else {
                        continue;
                    };
                    let Some(inode) = socket_inode(&target) else {
                        continue;
                    };
                    if wanted.contains(&inode) {
                        owners.entry(inode).or_insert(pid);
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => restricted = true,
            Err(_) => {}
        }
    }
    Ok((owners, restricted))
}

#[cfg(target_os = "linux")]
fn pid_owns_inode(proc_root: &Path, pid: u32, inode: u64) -> bool {
    fs::read_dir(proc_root.join(pid.to_string()).join("fd"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| fs::read_link(entry.path()).ok())
        .any(|target| socket_inode(&target) == Some(inode))
}

#[cfg(target_os = "linux")]
fn socket_inode(path: &Path) -> Option<u64> {
    let value = path.to_str()?;
    value
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_ipv4_and_ipv6() {
        assert_eq!(
            parse_proc_endpoint("0100007F:0BB8"),
            Some(("127.0.0.1".parse().unwrap(), 3000))
        );
        assert_eq!(
            parse_proc_endpoint("00000000000000000000000001000000:1F90"),
            Some(("::1".parse().unwrap(), 8080))
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parses_listeners_only() {
        let table = "sl local_address rem_address st tx_queue rx_queue tr tm->when retrnsmt uid timeout inode\n\
          0: 0100007F:0BB8 00000000:0000 0A 0:0 00:0 0 1000 0 42\n\
          1: 0100007F:0BB9 00000000:0000 01 0:0 00:0 0 1000 0 43";
        let rows = parse_proc_table(table, TransportProtocol::Tcp);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].local_port, 3000);
        assert_eq!(rows[0].socket_id, Some(42));
    }
}

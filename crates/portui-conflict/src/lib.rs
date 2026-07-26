use std::net::IpAddr;

use portui_core::{ConflictResult, ConflictVerdict, PortBinding, TransportProtocol};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConflictError {
    #[error("port must be greater than zero")]
    InvalidPort,
}

pub fn evaluate(
    bindings: &[PortBinding],
    address: Option<IpAddr>,
    port: u16,
    protocol: TransportProtocol,
) -> Result<ConflictResult, ConflictError> {
    if port == 0 {
        return Err(ConflictError::InvalidPort);
    }
    let candidates = bindings
        .iter()
        .filter(|binding| binding.local_port == port && binding.protocol == protocol)
        .collect::<Vec<_>>();
    if address.is_none() {
        return Ok(ConflictResult {
            verdict: if candidates.is_empty() {
                ConflictVerdict::Available
            } else {
                ConflictVerdict::Occupied
            },
            target_address: None,
            port,
            protocol,
            matches: candidates.into_iter().cloned().collect(),
            reason: None,
        });
    }
    let target = address.expect("checked above");
    let mut definite = Vec::new();
    let mut possible = Vec::new();
    for binding in candidates {
        match conflicts(target, binding.local_address) {
            ConflictVerdict::Occupied => definite.push(binding.clone()),
            ConflictVerdict::Indeterminate => possible.push(binding.clone()),
            ConflictVerdict::Available => {}
        }
    }
    let (verdict, matches, reason) = if definite.is_empty() {
        if possible.is_empty() {
            (ConflictVerdict::Available, possible, None)
        } else {
            (
                ConflictVerdict::Indeterminate,
                possible,
                Some(
                    "IPv6 wildcard dual-stack behavior cannot be proven from the socket table"
                        .into(),
                ),
            )
        }
    } else {
        (ConflictVerdict::Occupied, definite, None)
    };
    Ok(ConflictResult {
        verdict,
        target_address: Some(target),
        port,
        protocol,
        matches,
        reason,
    })
}

fn conflicts(target: IpAddr, existing: IpAddr) -> ConflictVerdict {
    match (target, existing) {
        (IpAddr::V4(target), IpAddr::V4(existing)) => {
            if target == existing || target.is_unspecified() || existing.is_unspecified() {
                ConflictVerdict::Occupied
            } else {
                ConflictVerdict::Available
            }
        }
        (IpAddr::V6(target), IpAddr::V6(existing)) => {
            if target == existing || target.is_unspecified() || existing.is_unspecified() {
                ConflictVerdict::Occupied
            } else {
                ConflictVerdict::Available
            }
        }
        (IpAddr::V4(_), IpAddr::V6(existing)) if existing.is_unspecified() => {
            ConflictVerdict::Indeterminate
        }
        (IpAddr::V6(target), IpAddr::V4(_)) if target.is_unspecified() => {
            ConflictVerdict::Indeterminate
        }
        _ => ConflictVerdict::Available,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(address: &str, protocol: TransportProtocol) -> PortBinding {
        PortBinding::new(protocol, address.parse().unwrap(), 3000)
    }

    #[test]
    fn protocol_is_separate() {
        let rows = [binding("0.0.0.0", TransportProtocol::Udp)];
        assert_eq!(
            evaluate(&rows, None, 3000, TransportProtocol::Tcp)
                .unwrap()
                .verdict,
            ConflictVerdict::Available
        );
    }

    #[test]
    fn wildcard_conflicts_with_loopback() {
        let rows = [binding("0.0.0.0", TransportProtocol::Tcp)];
        assert_eq!(
            evaluate(
                &rows,
                Some("127.0.0.1".parse().unwrap()),
                3000,
                TransportProtocol::Tcp
            )
            .unwrap()
            .verdict,
            ConflictVerdict::Occupied
        );
    }

    #[test]
    fn cross_family_wildcard_is_indeterminate() {
        let rows = [binding("::", TransportProtocol::Tcp)];
        assert_eq!(
            evaluate(
                &rows,
                Some("127.0.0.1".parse().unwrap()),
                3000,
                TransportProtocol::Tcp
            )
            .unwrap()
            .verdict,
            ConflictVerdict::Indeterminate
        );
    }

    #[test]
    fn distinct_specific_interfaces_do_not_conflict() {
        let rows = [binding("192.168.1.10", TransportProtocol::Tcp)];
        assert_eq!(
            evaluate(
                &rows,
                Some("192.168.1.11".parse().unwrap()),
                3000,
                TransportProtocol::Tcp
            )
            .unwrap()
            .verdict,
            ConflictVerdict::Available
        );
    }
}

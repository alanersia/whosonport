use std::{
    net::{TcpListener, UdpSocket},
    sync::atomic::AtomicBool,
};

use portui_network::{NetworkSnapshotProvider, SnapshotOptions};

#[cfg(target_os = "linux")]
use portui_network::LinuxProcProvider;

#[cfg(target_os = "linux")]
#[test]
fn finds_temporary_tcp_and_udp_listeners() {
    let tcp = match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind TCP listener: {error}"),
    };
    let udp = UdpSocket::bind("127.0.0.1:0").expect("bind UDP listener");
    let tcp_port = tcp.local_addr().unwrap().port();
    let udp_port = udp.local_addr().unwrap().port();
    let snapshot = LinuxProcProvider::default()
        .snapshot(
            &SnapshotOptions {
                include_udp: true,
                include_ipv6: true,
            },
            &AtomicBool::new(false),
        )
        .unwrap();
    assert!(
        snapshot
            .bindings
            .iter()
            .any(|row| row.local_port == tcp_port)
    );
    assert!(
        snapshot
            .bindings
            .iter()
            .any(|row| row.local_port == udp_port)
    );
}

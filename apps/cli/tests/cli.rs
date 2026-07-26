use std::{fs, process::Command};

fn config_home() -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("portui-test-{}", std::process::id()));
    fs::create_dir_all(path.join("portui")).unwrap();
    fs::write(
        path.join("portui/config.toml"),
        "version = 1\n[docker]\nenabled = false\nsocket = \"auto\"\n",
    )
    .unwrap();
    path
}

#[test]
fn list_json_has_versioned_schema() {
    let output = Command::new(env!("CARGO_BIN_EXE_portui"))
        .env("XDG_CONFIG_HOME", config_home())
        .args(["list", "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["schema_version"], 1);
    assert!(value["ports"].is_array());
}

#[test]
fn invalid_check_uses_argument_exit_code() {
    let status = Command::new(env!("CARGO_BIN_EXE_portui"))
        .env("XDG_CONFIG_HOME", config_home())
        .args(["check", "not-a-port"])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
}

#[test]
fn run_never_invokes_command_for_occupied_port() {
    let listener = match std::net::TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => listener,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => return,
        Err(error) => panic!("bind listener: {error}"),
    };
    let port = listener.local_addr().unwrap().port().to_string();
    let status = Command::new(env!("CARGO_BIN_EXE_portui"))
        .env("XDG_CONFIG_HOME", config_home())
        .args(["run", "--port", &port, "--", "definitely-not-an-executable"])
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(1));
}

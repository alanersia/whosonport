use std::{process, time::Duration};

use portui_core::{ContainerIdentity, ContainerState, ProcessFingerprint, ProcessIdentity};
use portui_docker::{DockerApi, DockerError};
use portui_process::{ProcessError, ProcessResolver};
use thiserror::Error;
use tokio::time::{Instant, sleep};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessAction {
    Terminate,
    Interrupt,
    ForceKill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOutcome {
    Exited,
    RequestedStillRunning,
    ContainerStopped,
}

#[derive(Debug, Error)]
pub enum ActionError {
    #[error(transparent)]
    Process(#[from] ProcessError),
    #[error(transparent)]
    Docker(#[from] DockerError),
    #[error("refusing to act on protected process {pid}: {reason}")]
    Protected { pid: u32, reason: String },
    #[error("graceful process signaling is unavailable on this platform")]
    GracefulUnavailable,
    #[error("permission denied while signaling PID {0}")]
    PermissionDenied(u32),
    #[error("failed to signal PID {pid}: {message}")]
    Signal { pid: u32, message: String },
    #[error("container {0} is not running")]
    ContainerNotRunning(String),
}

#[derive(Debug, Default)]
pub struct ProcessActionExecutor {
    resolver: ProcessResolver,
}

impl ProcessActionExecutor {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn execute(
        &self,
        expected: &ProcessFingerprint,
        action: ProcessAction,
        allow_protected: bool,
    ) -> Result<ActionOutcome, ActionError> {
        let process = self.resolver.revalidate(expected)?;
        self.check_safety(&process, allow_protected)?;
        tracing::info!(pid = process.pid, action = ?action, "requesting process action");
        signal_process(process.pid, action)?;

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            sleep(Duration::from_millis(100)).await;
            if !self.resolver.exists(process.pid) {
                return Ok(ActionOutcome::Exited);
            }
        }
        Ok(ActionOutcome::RequestedStillRunning)
    }

    fn check_safety(
        &self,
        target: &ProcessIdentity,
        allow_protected: bool,
    ) -> Result<(), ActionError> {
        if target.pid == 1 {
            return Err(protected(target.pid, "PID 1 is the system init process"));
        }
        if target.pid == process::id() {
            return Err(protected(target.pid, "this is the portui process"));
        }
        if self
            .resolver
            .ancestry(process::id(), 64)
            .iter()
            .any(|ancestor| ancestor.pid == target.pid)
        {
            return Err(protected(
                target.pid,
                "this process is a terminal or shell ancestor of portui",
            ));
        }
        if !allow_protected && protected_name(&target.name) {
            return Err(protected(
                target.pid,
                "the process belongs to a protected system/session category",
            ));
        }
        Ok(())
    }
}

pub async fn stop_container(
    docker: &dyn DockerApi,
    expected: &ContainerIdentity,
    timeout_seconds: u64,
) -> Result<ActionOutcome, ActionError> {
    let current = docker.inspect(&expected.id).await?;
    if current.id != expected.id {
        return Err(DockerError::StaleContainer.into());
    }
    if current.state != ContainerState::Running {
        return Err(ActionError::ContainerNotRunning(current.name));
    }
    tracing::info!(
        container_short_id = current.short_id,
        action = "stop",
        "requesting Docker action"
    );
    docker.stop(&current.id, timeout_seconds).await?;
    Ok(ActionOutcome::ContainerStopped)
}

#[cfg(unix)]
fn signal_process(pid: u32, action: ProcessAction) -> Result<(), ActionError> {
    use nix::{
        errno::Errno,
        sys::signal::{Signal, kill},
        unistd::Pid,
    };

    let signal = match action {
        ProcessAction::Terminate => Signal::SIGTERM,
        ProcessAction::Interrupt => Signal::SIGINT,
        ProcessAction::ForceKill => Signal::SIGKILL,
    };
    kill(Pid::from_raw(pid as i32), signal).map_err(|error| match error {
        Errno::EPERM => ActionError::PermissionDenied(pid),
        error => ActionError::Signal {
            pid,
            message: error.to_string(),
        },
    })
}

#[cfg(windows)]
fn signal_process(pid: u32, action: ProcessAction) -> Result<(), ActionError> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, Signal, System};

    if action != ProcessAction::ForceKill {
        return Err(ActionError::GracefulUnavailable);
    }
    let native_pid = Pid::from_u32(pid);
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[native_pid]),
        true,
        ProcessRefreshKind::nothing(),
    );
    let process = system
        .process(native_pid)
        .ok_or(ProcessError::NotFound(pid))?;
    if process.kill_with(Signal::Kill) == Some(true) {
        Ok(())
    } else {
        Err(ActionError::PermissionDenied(pid))
    }
}

fn protected(pid: u32, reason: &str) -> ActionError {
    ActionError::Protected {
        pid,
        reason: reason.into(),
    }
}

fn protected_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        "systemd",
        "init",
        "launchd",
        "sshd",
        "login",
        "getty",
        "gnome-shell",
        "kwin",
        "hyprland",
        "sway",
        "xorg",
        "xwayland",
        "wininit",
        "winlogon",
        "csrss",
        "services",
        "lsass",
    ]
    .iter()
    .any(|protected| name == *protected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn refuses_current_process() {
        let executor = ProcessActionExecutor::new();
        let resolver = ProcessResolver::new();
        let current = resolver.resolve(process::id()).unwrap();
        let error = executor
            .execute(&current.fingerprint(), ProcessAction::Terminate, false)
            .await
            .unwrap_err();
        assert!(matches!(error, ActionError::Protected { .. }));
    }

    #[tokio::test]
    async fn refuses_stale_process_fingerprint() {
        let executor = ProcessActionExecutor::new();
        let resolver = ProcessResolver::new();
        let mut fingerprint = resolver.resolve(process::id()).unwrap().fingerprint();
        fingerprint.executable = Some("/definitely/not/portui".into());
        let error = executor
            .execute(&fingerprint, ProcessAction::Terminate, false)
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            ActionError::Process(ProcessError::StalePid(_))
        ));
    }
}

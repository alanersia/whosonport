use std::{
    collections::HashSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use async_trait::async_trait;
use portui_actions::{ActionOutcome, ProcessAction, ProcessActionExecutor, stop_container};
use portui_config::Config;
use portui_core::{NetworkSnapshot, ProcessFingerprint, SnapshotWarning};
use portui_docker::{DockerApi, DockerProvider, reconcile};
use portui_network::{NetworkSnapshotProvider, SnapshotOptions, system_provider};
use portui_process::ProcessResolver;
use portui_project::ProjectResolver;
use portui_tui::UiBackend;

pub struct AppRuntime {
    config: Config,
    network: Arc<dyn NetworkSnapshotProvider>,
    process: ProcessResolver,
    project: ProjectResolver,
    process_actions: ProcessActionExecutor,
    docker: Option<Arc<DockerProvider>>,
    docker_error: Option<String>,
    cancellation: Mutex<Option<Arc<AtomicBool>>>,
}

impl AppRuntime {
    #[must_use]
    pub fn new(config: Config) -> Self {
        let (docker, docker_error) = if config.docker.enabled {
            match DockerProvider::connect(&config.docker.socket) {
                Ok(provider) => (Some(Arc::new(provider)), None),
                Err(error) => (None, Some(error.to_string())),
            }
        } else {
            (None, None)
        };
        Self {
            network: Arc::from(system_provider()),
            project: ProjectResolver::new(&config),
            config,
            process: ProcessResolver::new(),
            process_actions: ProcessActionExecutor::new(),
            docker,
            docker_error,
            cancellation: Mutex::new(None),
        }
    }

    pub async fn snapshot(&self, include_stopped: bool) -> Result<NetworkSnapshot, String> {
        let cancellation = Arc::new(AtomicBool::new(false));
        if let Ok(mut active) = self.cancellation.lock() {
            *active = Some(Arc::clone(&cancellation));
        }
        let options = SnapshotOptions {
            include_udp: self.config.display.show_udp,
            include_ipv6: self.config.display.show_ipv6,
        };
        let cancelled = Arc::clone(&cancellation);
        let network = Arc::clone(&self.network);
        let mut snapshot =
            tokio::task::spawn_blocking(move || network.snapshot(&options, &cancelled))
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| error.to_string())?;

        let owners = snapshot
            .bindings
            .iter()
            .filter_map(|binding| binding.owner_pid)
            .collect::<HashSet<_>>();
        let processes = self
            .process
            .resolve_many(&owners.into_iter().collect::<Vec<_>>());
        tracing::debug!(process_count = processes.len(), "process metadata resolved");
        for binding in &mut snapshot.bindings {
            binding.process = binding
                .owner_pid
                .and_then(|pid| processes.get(&pid).cloned());
        }

        if let Some(docker) = &self.docker {
            match docker.snapshot(include_stopped).await {
                Ok(docker_snapshot) => {
                    snapshot.bindings =
                        reconcile(std::mem::take(&mut snapshot.bindings), docker_snapshot);
                }
                Err(error) => snapshot
                    .warnings
                    .push(SnapshotWarning::DockerUnavailable(error.to_string())),
            }
        } else if let Some(error) = &self.docker_error {
            snapshot
                .warnings
                .push(SnapshotWarning::DockerUnavailable(error.clone()));
        }

        for binding in &mut snapshot.bindings {
            binding.project = self
                .project
                .resolve(binding.process.as_ref(), binding.container.as_ref());
        }
        if cancellation.load(Ordering::Relaxed) {
            return Err("refresh cancelled".into());
        }
        Ok(snapshot)
    }

    pub fn cancel(&self) {
        if let Ok(active) = self.cancellation.lock()
            && let Some(cancellation) = active.as_ref()
        {
            cancellation.store(true, Ordering::Relaxed);
        }
    }

    pub fn process_identity(&self, pid: u32) -> Result<portui_core::ProcessIdentity, String> {
        self.process.resolve(pid).map_err(|error| error.to_string())
    }

    pub async fn inspect_container(
        &self,
        name_or_id: &str,
    ) -> Result<portui_core::ContainerIdentity, String> {
        let docker = self.docker.as_ref().ok_or_else(|| {
            self.docker_error
                .clone()
                .unwrap_or_else(|| "Docker disabled".into())
        })?;
        docker
            .inspect(name_or_id)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn terminate_process(
        &self,
        fingerprint: &ProcessFingerprint,
        force: bool,
        allow_protected: bool,
    ) -> Result<String, String> {
        let action = if force {
            ProcessAction::ForceKill
        } else {
            ProcessAction::Terminate
        };
        self.process_actions
            .execute(fingerprint, action, allow_protected)
            .await
            .map(|outcome| match outcome {
                ActionOutcome::Exited => "process exited".into(),
                ActionOutcome::RequestedStillRunning => {
                    "signal delivered; process is still running".into()
                }
                ActionOutcome::ContainerStopped => "container stopped".into(),
            })
            .map_err(|error| error.to_string())
    }

    pub async fn stop_docker(
        &self,
        container: &portui_core::ContainerIdentity,
    ) -> Result<String, String> {
        let docker = self.docker.as_ref().ok_or_else(|| {
            self.docker_error
                .clone()
                .unwrap_or_else(|| "Docker disabled".into())
        })?;
        stop_container(
            docker.as_ref(),
            container,
            self.config.actions.container_stop_timeout_seconds,
        )
        .await
        .map(|_| "container stopped".into())
        .map_err(|error| error.to_string())
    }
}

#[async_trait]
impl UiBackend for AppRuntime {
    async fn refresh(&self) -> Result<NetworkSnapshot, String> {
        self.snapshot(false).await
    }

    fn cancel_refresh(&self) {
        self.cancel();
    }

    async fn terminate(&self, process: ProcessFingerprint, force: bool) -> Result<String, String> {
        self.terminate_process(&process, force, false).await
    }

    async fn stop_container(
        &self,
        container: portui_core::ContainerIdentity,
    ) -> Result<String, String> {
        self.stop_docker(&container).await
    }
}

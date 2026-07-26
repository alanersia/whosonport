use std::{
    collections::HashMap,
    ffi::OsStr,
    sync::Mutex,
    time::{Duration, Instant},
};

use portui_core::{ProcessFingerprint, ProcessIdentity, sanitize_untrusted};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind, Users};
use thiserror::Error;
use time::OffsetDateTime;

const CACHE_TTL: Duration = Duration::from_secs(5);
const MAX_COMMAND_LENGTH: usize = 300;

#[derive(Debug, Error)]
pub enum ProcessError {
    #[error("process {0} no longer exists")]
    NotFound(u32),
    #[error("metadata for process {0} is restricted")]
    PermissionDenied(u32),
    #[error("process identity changed for PID {0}")]
    StalePid(u32),
}

#[derive(Debug, Clone)]
struct CachedProcess {
    cached_at: Instant,
    identity: ProcessIdentity,
}

#[derive(Debug, Default)]
pub struct ProcessResolver {
    cache: Mutex<HashMap<u32, CachedProcess>>,
}

impl ProcessResolver {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn resolve(&self, pid: u32) -> Result<ProcessIdentity, ProcessError> {
        self.resolve_many(&[pid])
            .remove(&pid)
            .ok_or(ProcessError::NotFound(pid))
    }

    #[must_use]
    pub fn resolve_many(&self, pids: &[u32]) -> HashMap<u32, ProcessIdentity> {
        let now = Instant::now();
        let mut found = HashMap::new();
        let mut missing = Vec::new();
        if let Ok(cache) = self.cache.lock() {
            for pid in pids {
                if let Some(item) = cache.get(pid)
                    && now.duration_since(item.cached_at) <= CACHE_TTL
                {
                    found.insert(*pid, item.identity.clone());
                    continue;
                }
                missing.push(*pid);
            }
        }
        if missing.is_empty() {
            return found;
        }

        let native_pids = missing
            .iter()
            .copied()
            .map(Pid::from_u32)
            .collect::<Vec<_>>();
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&native_pids),
            true,
            ProcessRefreshKind::nothing()
                .with_cmd(UpdateKind::Always)
                .with_cwd(UpdateKind::Always)
                .with_exe(UpdateKind::Always)
                .with_user(UpdateKind::Always),
        );
        let users = Users::new_with_refreshed_list();
        for pid in missing {
            let Some(process) = system.process(Pid::from_u32(pid)) else {
                continue;
            };
            let (command, command_redacted) = redact_command(process.cmd());
            let user = process
                .user_id()
                .and_then(|id| users.get_user_by_id(id))
                .map(|user| sanitize_untrusted(user.name()));
            let identity = ProcessIdentity {
                pid,
                name: sanitize_untrusted(&process.name().to_string_lossy()),
                executable: process.exe().map(ToOwned::to_owned),
                command,
                current_directory: process.cwd().map(ToOwned::to_owned),
                user,
                parent_pid: process.parent().map(Pid::as_u32),
                started_at: OffsetDateTime::from_unix_timestamp(process.start_time() as i64).ok(),
                command_redacted,
            };
            found.insert(pid, identity.clone());
            if let Ok(mut cache) = self.cache.lock() {
                cache.insert(
                    pid,
                    CachedProcess {
                        cached_at: now,
                        identity,
                    },
                );
            }
        }
        if let Ok(mut cache) = self.cache.lock() {
            cache.retain(|pid, value| {
                found.contains_key(pid) || now.duration_since(value.cached_at) <= CACHE_TTL
            });
        }
        found
    }

    pub fn revalidate(
        &self,
        expected: &ProcessFingerprint,
    ) -> Result<ProcessIdentity, ProcessError> {
        self.invalidate(expected.pid);
        let current = self.resolve(expected.pid)?;
        if &current.fingerprint() == expected {
            Ok(current)
        } else {
            Err(ProcessError::StalePid(expected.pid))
        }
    }

    pub fn invalidate(&self, pid: u32) {
        if let Ok(mut cache) = self.cache.lock() {
            cache.remove(&pid);
        }
    }

    #[must_use]
    pub fn exists(&self, pid: u32) -> bool {
        self.invalidate(pid);
        self.resolve(pid).is_ok()
    }

    #[must_use]
    pub fn ancestry(&self, pid: u32, limit: usize) -> Vec<ProcessIdentity> {
        let mut ancestors = Vec::new();
        let mut current = Some(pid);
        for _ in 0..limit {
            let Some(value) = current.and_then(|value| self.resolve(value).ok()) else {
                break;
            };
            current = value.parent_pid;
            ancestors.push(value);
        }
        ancestors
    }
}

#[must_use]
pub fn redact_command(values: &[impl AsRef<OsStr>]) -> (Vec<String>, bool) {
    let mut redacted = false;
    let mut mask_next = false;
    let mut output = Vec::with_capacity(values.len());
    for value in values {
        let raw = sanitize_untrusted(&value.as_ref().to_string_lossy());
        if mask_next {
            output.push("<redacted>".into());
            redacted = true;
            mask_next = false;
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        if is_secret_flag(&lower) {
            output.push(raw);
            mask_next = true;
        } else if let Some((key, _)) = raw.split_once('=')
            && is_secret_key(key)
        {
            output.push(format!("{key}=<redacted>"));
            redacted = true;
        } else {
            output.push(raw);
        }
    }
    truncate_command(&mut output);
    (output, redacted)
}

fn is_secret_flag(value: &str) -> bool {
    matches!(
        value,
        "--password"
            | "--passwd"
            | "--token"
            | "--secret"
            | "--api-key"
            | "--apikey"
            | "--access-token"
            | "--auth-token"
            | "--credential"
    )
}

fn is_secret_key(key: &str) -> bool {
    let normalized = key
        .trim_start_matches('-')
        .replace(['-', '.'], "_")
        .to_ascii_uppercase();
    matches!(
        normalized.as_str(),
        "PASSWORD"
            | "PASSWD"
            | "TOKEN"
            | "SECRET"
            | "API_KEY"
            | "APIKEY"
            | "ACCESS_TOKEN"
            | "AUTH_TOKEN"
            | "CREDENTIAL"
            | "DATABASE_URL"
    )
}

fn truncate_command(command: &mut Vec<String>) {
    let mut remaining = MAX_COMMAND_LENGTH;
    for value in &mut *command {
        if remaining == 0 {
            value.clear();
            continue;
        }
        let mut allowed = remaining.min(value.len());
        while !value.is_char_boundary(allowed) {
            allowed = allowed.saturating_sub(1);
        }
        if value.len() > allowed {
            value.truncate(allowed);
            value.push('…');
        }
        remaining = remaining.saturating_sub(value.len() + 1);
    }
    command.retain(|value| !value.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn redacts_secret_forms() {
        let values = [
            OsString::from("server"),
            OsString::from("--token"),
            OsString::from("secret"),
            OsString::from("--password=hunter2"),
            OsString::from("DATABASE_URL=postgres://user:pass@host/db"),
        ];
        let (command, redacted) = redact_command(&values);
        assert!(redacted);
        assert_eq!(command[2], "<redacted>");
        assert_eq!(command[3], "--password=<redacted>");
        assert_eq!(command[4], "DATABASE_URL=<redacted>");
    }

    #[test]
    fn sanitizes_ansi() {
        let values = [OsString::from("bad\u{1b}[2Jname")];
        assert_eq!(redact_command(&values).0[0], "bad[2Jname");
    }

    #[test]
    fn bounds_displayed_command_length() {
        let values = [OsString::from("x".repeat(1_000))];
        let command = redact_command(&values).0.join(" ");
        assert!(command.len() <= MAX_COMMAND_LENGTH + '…'.len_utf8());
    }
}

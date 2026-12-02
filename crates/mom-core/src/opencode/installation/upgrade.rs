use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use serde::Deserialize;

use crate::error::{AppError, ErrorCode};

use super::{
    executable_command, inspect_path, inspect_selected, sanitized, stable_v2, version, Detected,
    Version, UPGRADE_TIMEOUT,
};

pub(super) use super::MIN_NATIVE_UPGRADE;

pub(crate) const LATEST_URL: &str = "https://opencode.ai/update/api/latest/cli/npm";
const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
pub(crate) static UPGRADE_LOCK: Mutex<()> = Mutex::new(());

pub(crate) fn http_client() -> Result<Client, AppError> {
    Client::builder()
        .timeout(HTTP_TIMEOUT)
        .connect_timeout(Duration::from_secs(5))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| AppError::configuration("OpenCode update HTTP initialization failed"))
}

pub(crate) fn fetch_bytes(client: &Client, url: &str, max_bytes: u64) -> Result<Vec<u8>, AppError> {
    let response = client
        .get(url)
        .header(reqwest::header::USER_AGENT, "opencode-mom")
        .send()
        .map_err(|_| AppError::configuration("OpenCode update request failed"))?;
    if !response.status().is_success() {
        return Err(AppError::configuration(format!(
            "OpenCode update request failed (HTTP {})",
            response.status().as_u16()
        )));
    }

    if response
        .content_length()
        .is_some_and(|length| length > max_bytes)
    {
        return Err(AppError::configuration(
            "OpenCode update response exceeds its size limit",
        ));
    }

    let mut bytes = Vec::new();
    response
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AppError::configuration("OpenCode update response could not be read"))?;
    if bytes.len() as u64 > max_bytes {
        return Err(AppError::configuration(
            "OpenCode update response exceeds its size limit",
        ));
    }

    Ok(bytes)
}

#[derive(Deserialize)]
pub(crate) struct Latest {
    channel: String,
    name: String,
    distribution: String,
    version: String,
    metadata: LatestMetadata,
    active: bool,
}

#[derive(Deserialize)]
struct LatestMetadata {
    package: String,
}

const PACKAGE: &str = "@opencode/cli";

pub(crate) fn latest_version(bytes: &[u8]) -> Result<Version, AppError> {
    let invalid = || {
        AppError::configuration("OpenCode update metadata is not an active stable V2 CLI release")
    };
    let latest: Latest = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if latest.channel != "latest"
        || latest.name != "cli"
        || latest.distribution != "npm"
        || !latest.active
        || latest.metadata.package != PACKAGE
    {
        return Err(invalid());
    }
    stable_v2(&latest.version).map_err(|_| invalid())
}

pub(crate) fn fetch_latest() -> Result<Version, AppError> {
    latest_version(&fetch_bytes(&http_client()?, LATEST_URL, 16 * 1024)?)
}

use super::OpenCodeInstallation;
use super::OpenCodeUpdateCheck;

pub fn check_for_update() -> Result<OpenCodeUpdateCheck, AppError> {
    let installation = super::get_installation()?;
    let latest = fetch_latest()?;
    let update_available = installation
        .version
        .as_deref()
        .and_then(version)
        .is_some_and(|current| {
            current.numbers[0] == 2 && !current.unstable && latest.numbers > current.numbers
        });
    Ok(OpenCodeUpdateCheck {
        installation,
        latest_version: latest.text,
        update_available,
    })
}

pub(crate) fn upgrade_command(detected: &Detected, target: &str) -> Result<Command, AppError> {
    let target = stable_v2(target)?.text;
    let source = detected
        .source
        .as_ref()
        .ok_or_else(|| AppError::validation("OpenCode installation ownership is unproven"))?;
    let binary = detected
        .logical
        .as_ref()
        .ok_or_else(|| AppError::validation("OpenCode binary is unavailable"))?;
    let method = match source {
        #[cfg(any(unix, test))]
        super::Source::Curl { .. } => "curl",
        super::Source::Manager { method, .. } => *method,
    };
    let mut command = executable_command(binary);
    command.args(["upgrade", &target, "--method", method]);
    sanitized(&mut command);
    command.stdout(Stdio::null());
    #[cfg(any(unix, test))]
    if let super::Source::Curl { home, .. } = source {
        command.env("HOME", home);
    }

    Ok(command)
}

#[cfg(unix)]
pub(crate) struct UpgradeProcess {
    pub(crate) child: std::process::Child,
    pub(crate) reaped: bool,
}

#[cfg(unix)]
impl Drop for UpgradeProcess {
    fn drop(&mut self) {
        if !self.reaped {
            let group = self.child.id() as libc::pid_t;
            // SAFETY: scalar arguments select only the group created by process_group(0).
            // This child is not known reaped; external reaping/PID reuse is not excluded.
            let _ = unsafe { libc::kill(-group, libc::SIGKILL) };
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(unix)]
pub(crate) fn run_upgrade(command: &mut Command, timeout: Duration) -> Result<(), AppError> {
    use std::os::unix::process::CommandExt;

    command.process_group(0);
    let mut child = UpgradeProcess {
        child: command.spawn().map_err(|error| {
            AppError::configuration(format!(
                "OpenCode upgrade could not start: {:?}",
                error.kind()
            ))
        })?,
        reaped: false,
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.child.try_wait() {
            Ok(Some(status)) => {
                child.reaped = true;
                if status.success() {
                    return Ok(());
                }

                return Err(AppError::configuration(format!(
                    "OpenCode upgrade failed (exit {:?}); use the installation's manual command",
                    status.code()
                )));
            }
            Err(error) => {
                return Err(AppError::configuration(format!(
                    "OpenCode upgrade wait failed: {:?}",
                    error.kind()
                )));
            }
            Ok(None) => {}
        }

        if Instant::now() >= deadline {
            return Err(AppError::configuration(
                "OpenCode upgrade timed out; check the selected installation before trying again",
            ));
        }
        std::thread::sleep(
            Duration::from_millis(20).min(deadline.saturating_duration_since(Instant::now())),
        );
    }
}

#[cfg(not(unix))]
pub(crate) fn run_upgrade(_: &mut Command, _: Duration) -> Result<(), AppError> {
    Err(AppError::configuration(
        "Automatic OpenCode upgrade is unsupported on this platform",
    ))
}

fn execute_upgrade(detected: &Detected, target: &str) -> Result<(), AppError> {
    run_upgrade(&mut upgrade_command(detected, target)?, UPGRADE_TIMEOUT)
}

pub(crate) fn verify_snapshot(
    detected: &Detected,
    expected_path: &str,
    expected_version: &str,
) -> Result<(), AppError> {
    if detected.info.binary_path.as_deref() != Some(expected_path)
        || detected.info.version.as_deref() != Some(expected_version)
    {
        return Err(AppError::validation(
            "OpenCode installation changed; refresh before upgrading",
        ));
    }

    if !detected.info.can_upgrade || detected.source.is_none() {
        return Err(AppError::validation(format!(
            "OpenCode automatic upgrade is unavailable ({}); use the installation's manual command",
            detected
                .info
                .upgrade_reason
                .as_deref()
                .unwrap_or("unsupported")
        )));
    }

    Ok(())
}

pub(crate) fn guarded_upgrade(
    expected_path: &str,
    expected_version: &str,
    target: &str,
    mut inspect: impl FnMut(Option<&Path>) -> Result<Detected, AppError>,
    latest: impl FnOnce() -> Result<Version, AppError>,
    execute: impl FnOnce(&Detected, &str) -> Result<(), AppError>,
) -> Result<OpenCodeInstallation, AppError> {
    let target = stable_v2(target)?;
    let current = stable_v2(expected_version)?;
    if current.numbers < MIN_NATIVE_UPGRADE {
        return Err(AppError::validation(
            "This OpenCode V2 version requires a manual upgrade",
        ));
    }

    if target.numbers <= current.numbers {
        return Err(AppError::validation(
            "OpenCode upgrades cannot downgrade or reinstall the current version",
        ));
    }

    let before = inspect(None)?;
    verify_snapshot(&before, expected_path, expected_version)?;
    if stable_v2(&latest()?.text)?.text != target.text {
        return Err(AppError::validation(
            "OpenCode target is no longer the latest stable V2 release; check again",
        ));
    }

    let refreshed = inspect(None)?;
    verify_snapshot(&refreshed, expected_path, expected_version)?;
    if before.logical != refreshed.logical
        || before.canonical != refreshed.canonical
        || before.source != refreshed.source
    {
        return Err(AppError::validation(
            "OpenCode installation source changed; refresh before upgrading",
        ));
    }
    execute(&refreshed, &target.text)?;
    let after = inspect(before.logical.as_deref())?;
    if after.logical != before.logical || after.info.version.as_deref() != Some(&target.text) {
        return Err(AppError::configuration("OpenCode upgrade finished, but the selected binary does not report the target version; no fallback installation was used"));
    }

    Ok(after.info)
}

pub fn upgrade(
    expected_binary_path: &str,
    expected_version: &str,
    target_version: &str,
) -> Result<OpenCodeInstallation, AppError> {
    let _guard = UPGRADE_LOCK
        .try_lock()
        .map_err(|_| AppError::new(ErrorCode::Busy, "OpenCode upgrade is already in progress"))?;
    guarded_upgrade(
        expected_binary_path,
        expected_version,
        target_version,
        |path| match path {
            Some(path) => inspect_path(path.to_path_buf(), dirs::home_dir().as_deref()),
            None => inspect_selected(),
        },
        fetch_latest,
        execute_upgrade,
    )
}

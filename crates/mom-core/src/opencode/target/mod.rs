use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

use crate::error::AppError;
use crate::paths::ConfigPaths;

mod persistence;
mod runtime;

#[cfg(not(windows))]
const MAX_BYTES: u64 = 8192;

#[cfg(any(windows, test))]
mod windows;

#[cfg(test)]
mod tests;

static RUNTIME: OnceLock<Arc<TargetRuntime>> = OnceLock::new();
static TRANSITION: Mutex<()> = Mutex::new(());

// `Selection` is part of the module surface; the persistence helpers below are
// only reachable from the platform module (windows) and tests, both of which
// pull them in through `super::*`.
pub(super) use persistence::Selection;
#[cfg(test)]
pub(super) use persistence::{load, updated};
#[cfg(any(windows, test))]
pub(super) use persistence::{nullable_string, password_valid, validate_selection};
// `persist` is exercised only by the plaintext (non-Windows) round-trip test.
#[cfg(all(test, not(windows)))]
pub(super) use persistence::persist;
// `Snapshot` and `SideEffectReservation` are returned by public methods, so they
// must be nameable from outside the crate (the desktop shell holds `Snapshot`).
pub use runtime::TargetRuntime;
pub use runtime::{SideEffectReservation, Snapshot};
// private_file is a crate-root module; expose it for tests that use `use super::*`
#[cfg(test)]
use crate::private_file;

/// Deserializes a value only when the JSON token is an object (map).
pub(super) struct JsonObject<T>(pub T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for JsonObject<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use std::fmt;
        use std::marker::PhantomData;

        struct ObjectVisitor<T>(PhantomData<T>);

        impl<'de, T: Deserialize<'de>> Visitor<'de> for ObjectVisitor<T> {
            type Value = JsonObject<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                T::deserialize(de::value::MapAccessDeserializer::new(map)).map(JsonObject)
            }
        }

        deserializer.deserialize_map(ObjectVisitor(PhantomData))
    }
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenCodeServiceTarget {
    pub mode: String,
    pub url: Option<String>,
    pub has_password: bool,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenCodeServiceStatus {
    pub target: OpenCodeServiceTarget,
    pub connected: bool,
    pub url: Option<String>,
    pub pid: Option<u32>,
    pub version: Option<String>,
    pub error: Option<String>,
}

impl persistence::Selection {
    pub(super) fn public(&self) -> OpenCodeServiceTarget {
        OpenCodeServiceTarget {
            mode: if self.url.is_some() {
                "explicit"
            } else {
                "shared"
            }
            .into(),
            url: self.url.clone(),
            has_password: self.password.is_some(),
        }
    }
}

pub fn transition() -> Result<MutexGuard<'static, ()>, AppError> {
    TRANSITION
        .lock()
        .map_err(|_| failure("transition unavailable"))
}

pub(super) fn transition_until(
    deadline: std::time::Instant,
) -> Result<MutexGuard<'static, ()>, AppError> {
    loop {
        if std::time::Instant::now() >= deadline {
            return Err(failure("transition timed out"));
        }

        match TRANSITION.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(failure("transition unavailable"))
            }
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(5))
            }
        }
    }
}

pub(super) fn failure(reason: &str) -> AppError {
    AppError::configuration(format!("OpenCode service target: {reason}."))
}

pub(super) fn normalize_url(value: &str) -> Result<String, AppError> {
    let invalid = || {
        AppError::validation("Use HTTP localhost, 127.0.0.1 or [::1] with an explicit positive port and no path, credentials, query or fragment")
    };
    if value.len() > 256 || value.chars().any(char::is_control) {
        return Err(invalid());
    }

    let authority = value.strip_prefix("http://").ok_or_else(invalid)?;
    let authority = authority.strip_suffix('/').unwrap_or(authority);
    let (host, port) = authority.rsplit_once(':').ok_or_else(invalid)?;
    if !matches!(host, "localhost" | "127.0.0.1" | "[::1]")
        || port.is_empty()
        || !port.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(invalid());
    }

    let port = port
        .parse::<u16>()
        .ok()
        .filter(|port| *port != 0)
        .ok_or_else(invalid)?;

    Ok(format!(
        "http://{}:{port}",
        if host == "localhost" {
            "127.0.0.1"
        } else {
            host
        }
    ))
}

pub fn initialize(paths: &ConfigPaths) -> Result<(), AppError> {
    let registration =
        registration_path(paths, std::env::var_os("XDG_STATE_HOME").map(PathBuf::from));
    let directory =
        std::env::current_dir().map_err(|_| failure("working directory unavailable"))?;
    RUNTIME
        .set(TargetRuntime::new(
            paths.app_config_dir().join("opencode-service.json"),
            registration,
            directory,
        ))
        .map_err(|_| failure("already initialized"))
}

pub fn registration_path(paths: &ConfigPaths, state_home: Option<PathBuf>) -> PathBuf {
    state_home
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| paths.home_dir().join(".local/state"))
        .join("opencode/service.json")
}

pub fn runtime() -> Result<&'static Arc<TargetRuntime>, AppError> {
    RUNTIME.get().ok_or_else(|| failure("not initialized"))
}

pub(crate) fn snapshot() -> Result<Snapshot, AppError> {
    runtime()?.snapshot()
}

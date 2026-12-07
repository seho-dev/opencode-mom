use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use crate::error::{AppError, ErrorCode};

use super::persistence::{persist, updated, Selection};
use super::{failure, transition, transition_until, OpenCodeServiceTarget};

pub struct State {
    pub selection: Result<Selection, AppError>,
    pub revision: u64,
}

pub struct TargetRuntime {
    pub path: PathBuf,
    pub registration: PathBuf,
    pub directory: PathBuf,
    pub state: RwLock<State>,
    pub in_flight: AtomicUsize,
}

pub struct SideEffectReservation(pub Option<Arc<TargetRuntime>>);

impl Drop for SideEffectReservation {
    fn drop(&mut self) {
        if let Some(runtime) = &self.0 {
            runtime.in_flight.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[derive(Clone)]
pub struct Snapshot {
    pub selection: Selection,
    pub revision: u64,
    pub runtime: Option<Arc<TargetRuntime>>,
}

impl Snapshot {
    pub fn reserve_side_effect(
        &self,
        deadline: std::time::Instant,
    ) -> Result<SideEffectReservation, AppError> {
        let _transition = transition_until(deadline)?;
        self.ensure_current()?;
        if let Some(runtime) = &self.runtime {
            runtime.in_flight.fetch_add(1, Ordering::SeqCst);
        }

        Ok(SideEffectReservation(self.runtime.clone()))
    }

    pub fn ensure_current(&self) -> Result<(), AppError> {
        if let Some(runtime) = &self.runtime {
            let state = runtime
                .state
                .read()
                .map_err(|_| failure("state unavailable"))?;
            if state.revision != self.revision {
                return Err(failure("target changed; retry the operation"));
            }
        }

        Ok(())
    }

    pub fn directory(&self) -> Option<&Path> {
        self.runtime
            .as_ref()
            .map(|runtime| runtime.directory.as_path())
    }

    /// Explicit URL and password for a direct connection; both None when the
    /// target is a shared/managed service.
    pub fn url_and_password(&self) -> (Option<&str>, Option<&str>) {
        (
            self.selection.url.as_deref(),
            self.selection.password.as_deref(),
        )
    }

    /// Public target info for the selection pinned to this revision.
    pub fn public_target(&self) -> OpenCodeServiceTarget {
        self.selection.public()
    }

    pub fn registration(&self) -> Result<&Path, AppError> {
        self.runtime
            .as_ref()
            .map(|runtime| runtime.registration.as_path())
            .ok_or_else(|| failure("registration path unavailable"))
    }

    pub fn detached(selection: Selection) -> Self {
        Self {
            selection,
            revision: 0,
            runtime: None,
        }
    }
}

impl TargetRuntime {
    pub fn new(path: PathBuf, registration: PathBuf, directory: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            state: RwLock::new(State {
                selection: super::persistence::load(&path),
                revision: 1,
            }),
            in_flight: AtomicUsize::new(0),
            path,
            registration,
            directory,
        })
    }

    pub fn snapshot(self: &Arc<Self>) -> Result<Snapshot, AppError> {
        let state = self
            .state
            .read()
            .map_err(|_| failure("state unavailable"))?;
        Ok(Snapshot {
            selection: state.selection.clone()?,
            revision: state.revision,
            runtime: Some(self.clone()),
        })
    }

    #[cfg(test)]
    pub fn set(
        self: &Arc<Self>,
        url: Option<String>,
        password: Option<String>,
        preflight: impl FnOnce() -> Result<(), AppError>,
    ) -> Result<Snapshot, AppError> {
        self.set_with_refresh(url, password, preflight, |()| ())
            .map(|(snapshot, ())| snapshot)
    }

    pub fn set_with_refresh<G, R>(
        self: &Arc<Self>,
        url: Option<String>,
        password: Option<String>,
        prepare: impl FnOnce() -> Result<G, AppError>,
        commit: impl FnOnce(G) -> R,
    ) -> Result<(Snapshot, R), AppError> {
        let _transition = transition()?;
        if self.in_flight.load(Ordering::SeqCst) != 0 {
            return Err(AppError::new(
                ErrorCode::Busy,
                "OpenCode service operation still in flight; wait before changing the target",
            ));
        }

        let selection = {
            let state = self
                .state
                .read()
                .map_err(|_| failure("state unavailable"))?;
            updated(state.selection.as_ref().ok(), url, password)?
        };
        let guards = prepare()?;
        let mut state = self
            .state
            .write()
            .map_err(|_| failure("state unavailable"))?;
        persist(&self.path, &selection)?;
        state.selection = Ok(selection.clone());
        state.revision += 1;
        let snapshot = Snapshot {
            selection,
            revision: state.revision,
            runtime: Some(self.clone()),
        };
        drop(state);
        // Only local invalidation is allowed here; native work/readers wait until finish.
        let refresh = commit(guards);

        Ok((snapshot, refresh))
    }
}

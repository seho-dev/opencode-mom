use std::sync::{Arc, Mutex, OnceLock};

use tokio::sync::watch;

use crate::error::{AppError, MutationDisposition};

#[derive(Default)]
struct State {
    closed: bool,
    active: usize,
    dispositions: [usize; 5],
}

pub struct AcceptedWork {
    state: Mutex<State>,
    changes: watch::Sender<usize>,
}

impl Default for AcceptedWork {
    fn default() -> Self {
        let (changes, _) = watch::channel(0);
        Self {
            state: Mutex::new(State::default()),
            changes,
        }
    }
}

impl AcceptedWork {
    pub fn accept(self: &Arc<Self>) -> Result<Permit, AppError> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.closed {
            return Err(AppError::new(
                crate::error::ErrorCode::ServiceUnavailable,
                "Application is shutting down",
            )
            .with_outcome(MutationDisposition::NotDispatched));
        }
        state.active += 1;
        self.changes.send_replace(state.active);
        Ok(Permit(self.clone()))
    }

    pub fn close(&self) {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .closed = true;
    }

    pub async fn join(&self) {
        let mut changes = self.changes.subscribe();
        loop {
            if *changes.borrow_and_update() == 0 {
                return;
            }
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn active(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .active
    }

    pub fn record_disposition(&self, disposition: MutationDisposition) {
        let index = match disposition {
            MutationDisposition::NotDispatched => 0,
            MutationDisposition::NotApplied => 1,
            MutationDisposition::Applied => 2,
            MutationDisposition::Partial => 3,
            MutationDisposition::Unknown => 4,
        };
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.dispositions[index] = state.dispositions[index].saturating_add(1);
    }

    pub fn dispositions(&self) -> [usize; 5] {
        self.state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .dispositions
    }

    pub async fn run_mutation<T: Send + 'static>(
        self: &Arc<Self>,
        task: impl std::future::Future<Output = Result<T, AppError>> + Send + 'static,
    ) -> Result<T, AppError> {
        use futures::FutureExt;
        let work = self.clone();
        self.run(async move {
            // catch_unwind wraps the task in-place; no inner spawn required.
            let result = std::panic::AssertUnwindSafe(task)
                .catch_unwind()
                .await
                .unwrap_or_else(|_| {
                    Err(AppError::configuration("Accepted mutation unavailable")
                        .with_outcome(MutationDisposition::Unknown))
                });
            let disposition = match &result {
                Ok(_) => MutationDisposition::Applied,
                Err(error) => error
                    .outcome
                    .map_or(MutationDisposition::Unknown, |outcome| outcome.disposition),
            };
            work.record_disposition(disposition);
            result
        })
        .await?
    }

    pub async fn run<T: Send + 'static>(
        self: &Arc<Self>,
        task: impl std::future::Future<Output = T> + Send + 'static,
    ) -> Result<T, AppError> {
        let permit = Arc::new(self.accept()?);
        let worker_permit = permit.clone();
        // Single coordinator task: owns the worker handle and the permit clone.
        // Awaiting its JoinHandle from the caller is cancellation-safe — aborting
        // the caller's await does not abort the coordinator; the worker_permit keeps
        // active > 0 until the task completes, satisfying join() drain semantics.
        let coordinator = tokio::spawn(async move {
            let _permit = worker_permit;
            task.await
        });
        coordinator.await.map_err(|_| {
            AppError::configuration("Accepted task unavailable")
                .with_outcome(MutationDisposition::Unknown)
        })
    }
}

pub struct Permit(Arc<AcceptedWork>);

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.active -= 1;
        self.0.changes.send_replace(state.active);
    }
}

pub fn global() -> &'static Arc<AcceptedWork> {
    static WORK: OnceLock<Arc<AcceptedWork>> = OnceLock::new();
    WORK.get_or_init(|| Arc::new(AcceptedWork::default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_close_and_admission_never_lose_accepted_work() {
        for _ in 0..100 {
            let work = Arc::new(AcceptedWork::default());
            let gate = Arc::new(std::sync::Barrier::new(2));
            let owner = work.clone();
            let start = gate.clone();
            let worker = std::thread::spawn(move || {
                start.wait();
                owner.accept()
            });
            gate.wait();
            work.close();
            let permit = worker.join().unwrap();
            match permit {
                Ok(permit) => {
                    assert_eq!(work.active(), 1);
                    assert!(tokio::time::timeout(Duration::from_millis(1), work.join())
                        .await
                        .is_err());
                    drop(permit);
                }
                Err(error) => assert_eq!(
                    error.outcome.unwrap().disposition,
                    MutationDisposition::NotDispatched
                ),
            }
            tokio::time::timeout(Duration::from_secs(1), work.join())
                .await
                .unwrap();
            assert_eq!(work.active(), 0);
            assert!(work.accept().is_err());
        }
    }

    #[tokio::test]
    async fn mutation_dispositions_survive_disconnected_waiters_and_panics() {
        let work = Arc::new(AcceptedWork::default());
        let (entered, entered_rx) = tokio::sync::oneshot::channel();
        let (release, release_rx) = tokio::sync::oneshot::channel();
        let owner = work.clone();
        let waiter = tokio::spawn(async move {
            owner
                .run_mutation(async move {
                    entered.send(()).unwrap();
                    release_rx.await.unwrap();
                    Ok::<_, AppError>(())
                })
                .await
        });
        entered_rx.await.unwrap();
        waiter.abort();
        release.send(()).unwrap();
        work.join().await;
        for disposition in [MutationDisposition::Partial, MutationDisposition::Unknown] {
            let _ = work
                .run_mutation(async move {
                    Err::<(), _>(AppError::configuration("private").with_outcome(disposition))
                })
                .await;
        }
        let _ = work
            .run_mutation::<()>(async {
                // `!` coerces into the mutation result type; the closure must
                // stay diverging so the panic is the only outcome.
                panic!("private panic")
            })
            .await;
        work.join().await;
        assert_eq!(work.dispositions(), [0, 0, 1, 1, 2]);
    }

    #[tokio::test]
    async fn shutdown_closes_admission_and_waits_after_waiter_cancellation() {
        let work = Arc::new(AcceptedWork::default());
        let permit = work.accept().unwrap();
        let (entered, entered_rx) = tokio::sync::oneshot::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let worker = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            entered.send(()).unwrap();
            release_rx.recv().unwrap();
        });
        entered_rx.await.unwrap();
        worker.abort();
        drop(worker);
        work.close();
        let error = match work.accept() {
            Ok(_) => panic!("shutdown must close admission"),
            Err(error) => error,
        };
        assert_eq!(
            error.outcome.unwrap().disposition,
            MutationDisposition::NotDispatched
        );
        assert!(tokio::time::timeout(Duration::from_millis(30), work.join())
            .await
            .is_err());
        assert_eq!(work.active(), 1);
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), work.join())
            .await
            .unwrap();
        assert_eq!(work.active(), 0);
    }

    #[tokio::test]
    async fn independent_registries_keep_closed_state_isolated() {
        let first = Arc::new(AcceptedWork::default());
        let second = Arc::new(AcceptedWork::default());

        let first_permit = first.accept().unwrap();
        first.close();
        assert!(first.accept().is_err());
        drop(first_permit);
        assert_eq!(first.active(), 0);

        let second_permit = second.accept().unwrap();
        drop(second_permit);
        assert_eq!(second.active(), 0);
    }

    #[tokio::test]
    async fn async_task_survives_waiter_and_shutdown_waits_for_completion() {
        let work = Arc::new(AcceptedWork::default());
        let (entered, entered_rx) = tokio::sync::oneshot::channel();
        let (release, release_rx) = tokio::sync::oneshot::channel();
        let (finished, finished_rx) = tokio::sync::oneshot::channel();
        let owner = work.clone();
        let waiter = tokio::spawn(async move {
            owner
                .run(async move {
                    entered.send(()).unwrap();
                    release_rx.await.unwrap();
                    finished.send(()).unwrap();
                })
                .await
        });
        entered_rx.await.unwrap();
        waiter.abort();
        work.close();
        assert_eq!(
            work.run(async {})
                .await
                .unwrap_err()
                .outcome
                .unwrap()
                .disposition,
            MutationDisposition::NotDispatched
        );
        assert!(tokio::time::timeout(Duration::from_millis(30), work.join())
            .await
            .is_err());
        release.send(()).unwrap();
        finished_rx.await.unwrap();
        tokio::time::timeout(Duration::from_secs(2), work.join())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn join_waits_until_all_concurrent_accepted_operations_drain() {
        let work = Arc::new(AcceptedWork::default());
        let mut permits = Vec::new();
        for _ in 0..3 {
            permits.push(work.accept().unwrap());
        }
        assert_eq!(work.active(), 3);
        work.close();

        assert!(
            tokio::time::timeout(Duration::from_millis(100), work.join())
                .await
                .is_err()
        );

        drop(permits.pop());
        assert_eq!(work.active(), 2);
        assert!(tokio::time::timeout(Duration::from_millis(30), work.join())
            .await
            .is_err());
        drop(permits);
        tokio::time::timeout(Duration::from_secs(2), work.join())
            .await
            .unwrap();
        assert_eq!(work.active(), 0);
    }
}

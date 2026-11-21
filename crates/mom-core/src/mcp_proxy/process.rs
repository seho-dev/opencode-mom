use std::{
    io,
    panic::AssertUnwindSafe,
    process::ExitStatus,
    sync::atomic::{AtomicBool, Ordering},
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};

use futures::FutureExt;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use tokio::{
    process::{ChildStdin, ChildStdout, Command},
    sync::{watch, Mutex as TokioMutex, OwnedSemaphorePermit, Semaphore},
    task::JoinHandle,
};

use crate::logging::{record, LogStatus, LogType};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessState {
    Starting,
    Active,
    Closing,
    Closed,
    CleanupFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseReason {
    Normal,
    #[cfg(test)]
    Timeout,
    #[cfg(test)]
    Quit,
}

impl std::fmt::Display for CloseReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Normal => write!(f, "normal"),
            #[cfg(test)]
            Self::Timeout => write!(f, "timeout"),
            #[cfg(test)]
            Self::Quit => write!(f, "quit"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessConfig {
    pub graceful_timeout: Duration,
    pub kill_timeout: Duration,
}

impl Default for ProcessConfig {
    fn default() -> Self {
        Self {
            graceful_timeout: Duration::from_millis(300),
            kill_timeout: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseOutcome {
    pub reason: CloseReason,
    pub exit_status: Option<ExitStatus>,
}

#[cfg(test)]
impl CloseOutcome {
    pub fn success(&self) -> bool {
        self.exit_status.is_some_and(|s| s.success())
    }
}

#[derive(Debug, Clone)]
pub enum ProcessError {
    SpawnFailed(String),
    CleanupFailed(String),
    InvalidStateTransition {
        from: ProcessState,
        to: &'static str,
    },
}

impl std::fmt::Display for ProcessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SpawnFailed(e) => write!(f, "process spawn failed: {e}"),
            Self::CleanupFailed(e) => write!(f, "process cleanup failed: {e}"),
            Self::InvalidStateTransition { from, to } => {
                write!(f, "invalid process state transition from {from:?} to {to}")
            }
        }
    }
}

impl std::error::Error for ProcessError {}

#[derive(Clone, Debug)]
pub struct OwnerBudget {
    semaphore: Arc<Semaphore>,
    limits: Arc<StdMutex<(usize, usize)>>,
    cleanup_failed: Arc<AtomicBool>,
    owners: Arc<StdMutex<Vec<std::sync::Weak<ProcessOwnerInner>>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetExhausted;

impl std::fmt::Display for BudgetExhausted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "process owner budget exhausted")
    }
}

impl std::error::Error for BudgetExhausted {}

impl OwnerBudget {
    pub fn active_processes(&self) -> Vec<ProcessOwner> {
        let mut owners = self
            .owners
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        owners.retain(|owner| owner.strong_count() > 0);
        owners
            .iter()
            .filter_map(std::sync::Weak::upgrade)
            .filter(|inner| {
                !matches!(
                    *inner
                        .state
                        .lock()
                        .unwrap_or_else(|error| error.into_inner()),
                    ProcessState::Closed
                )
            })
            .map(|inner| ProcessOwner { inner })
            .collect()
    }
    pub fn new(permits: usize) -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(permits)),
            limits: Arc::new(StdMutex::new((permits, 0))),
            cleanup_failed: Arc::new(AtomicBool::new(false)),
            owners: Arc::new(StdMutex::new(Vec::new())),
        }
    }

    pub fn try_acquire(&self) -> Result<OwnerPermit, BudgetExhausted> {
        let permit = self
            .semaphore
            .clone()
            .try_acquire_owned()
            .map_err(|_| BudgetExhausted)?;

        Ok(OwnerPermit::new(permit, self.clone()))
    }

    pub fn available_permits(&self) -> usize {
        self.semaphore.available_permits()
    }

    pub fn total_permits(&self) -> usize {
        self.limits
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .0
    }

    pub fn cleanup_failed(&self) -> bool {
        self.cleanup_failed.load(Ordering::SeqCst)
    }

    pub fn record_cleanup_failure(&self) {
        self.cleanup_failed.store(true, Ordering::SeqCst);
    }

    pub async fn wait_idle(&self) {
        let _ = self
            .semaphore
            .acquire_many(self.total_permits() as u32)
            .await;
    }

    pub fn used_permits(&self) -> usize {
        let (total, debt) = *self
            .limits
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        (total + debt).saturating_sub(self.available_permits())
    }

    pub fn set_limit(&self, permits: usize) {
        let mut limits = self
            .limits
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (total, debt) = &mut *limits;
        if permits < *total {
            let reduction = *total - permits;
            // Outstanding owners repay the reduction when their permits are released.
            *debt += reduction - self.semaphore.forget_permits(reduction);
        } else {
            let increase = permits - *total;
            let repaid = increase.min(*debt);
            *debt -= repaid;
            self.semaphore.add_permits(increase - repaid);
        }
        *total = permits;
    }
}

#[derive(Debug)]
pub struct OwnerPermit {
    inner: Option<OwnedSemaphorePermit>,
    budget: OwnerBudget,
}

impl OwnerPermit {
    pub fn budget(&self) -> &OwnerBudget {
        &self.budget
    }

    fn new(permit: OwnedSemaphorePermit, budget: OwnerBudget) -> Self {
        Self {
            inner: Some(permit),
            budget,
        }
    }

    pub fn release(&mut self) {
        if let Some(permit) = self.inner.take() {
            let mut limits = self
                .budget
                .limits
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if limits.1 > 0 {
                limits.1 -= 1;
                permit.forget();
            } else {
                drop(permit);
            }
        }
    }

    pub fn retain_exhausted(&mut self) {
        if let Some(permit) = self.inner.take() {
            permit.forget();
        }
    }
}

impl Drop for OwnerPermit {
    fn drop(&mut self) {
        self.release();
    }
}

type CloseReceiver = watch::Receiver<Option<Result<CloseOutcome, ProcessError>>>;

struct ProcessOwnerInner {
    id: String,
    started: std::time::Instant,
    service: StdMutex<String>,
    budget: OwnerBudget,
    state: StdMutex<ProcessState>,
    config: ProcessConfig,
    pid: Option<u32>,
    stdin: StdMutex<Option<ChildStdin>>,
    stdout: StdMutex<Option<ChildStdout>>,
    child: TokioMutex<Option<Box<dyn ChildWrapper>>>,
    permit: StdMutex<Option<OwnerPermit>>,
    tasks: StdMutex<Vec<JoinHandle<()>>>,
    close_coordinator: StdMutex<Option<CloseReceiver>>,
    cached_outcome: StdMutex<Option<CloseOutcome>>,
}

#[derive(Clone)]
pub struct ProcessOwner {
    inner: Arc<ProcessOwnerInner>,
}

impl ProcessOwner {
    pub fn identify(&self, service: &str) {
        *self
            .inner
            .service
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = service.to_string();
    }

    pub fn summary(&self) -> (String, String, u64) {
        (
            self.inner.id.clone(),
            self.inner
                .service
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone(),
            self.inner.started.elapsed().as_secs(),
        )
    }
    pub fn spawn(
        mut command: Command,
        permit: OwnerPermit,
        config: ProcessConfig,
    ) -> Result<Self, ProcessError> {
        command.stdin(std::process::Stdio::piped());
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::null());

        let mut wrap = CommandWrap::from(command);
        wrap.wrap(KillOnDrop);
        #[cfg(unix)]
        wrap.wrap(process_wrap::tokio::ProcessGroup::leader());
        #[cfg(windows)]
        wrap.wrap(process_wrap::tokio::JobObject);

        let mut child = wrap.spawn().map_err(|e| {
            record(
                LogType::McpProxy,
                LogStatus::Error,
                "mcp_proxy_process_spawn_failed",
            );
            ProcessError::SpawnFailed(e.to_string())
        })?;
        let pid = child.id();
        let stdin = child.stdin().take();
        let stdout = child.stdout().take();

        let inner = Arc::new(ProcessOwnerInner {
            id: uuid::Uuid::new_v4().to_string(),
            started: std::time::Instant::now(),
            service: StdMutex::new(String::new()),
            budget: permit.budget().clone(),
            state: StdMutex::new(ProcessState::Starting),
            config,
            pid,
            stdin: StdMutex::new(stdin),
            stdout: StdMutex::new(stdout),
            child: TokioMutex::new(Some(child)),
            permit: StdMutex::new(Some(permit)),
            tasks: StdMutex::new(Vec::new()),
            close_coordinator: StdMutex::new(None),
            cached_outcome: StdMutex::new(None),
        });

        record(
            LogType::McpProxy,
            LogStatus::Success,
            "mcp_proxy_process_started",
        );
        let mut owners = inner
            .budget
            .owners
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        owners.retain(|owner| owner.strong_count() > 0);
        owners.push(Arc::downgrade(&inner));
        drop(owners);
        Ok(Self { inner })
    }

    pub fn activate(&self) -> Result<(), ProcessError> {
        let mut state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());

        match *state {
            ProcessState::Starting => {
                *state = ProcessState::Active;

                Ok(())
            }
            ref current => Err(ProcessError::InvalidStateTransition {
                from: current.clone(),
                to: "Active",
            }),
        }
    }

    #[cfg(test)]
    pub fn state(&self) -> ProcessState {
        self.inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    #[cfg(test)]
    pub fn is_closed(&self) -> bool {
        matches!(self.state(), ProcessState::Closed)
    }

    pub fn pid(&self) -> Option<u32> {
        self.inner.pid
    }

    pub fn budget(&self) -> &OwnerBudget {
        &self.inner.budget
    }

    pub fn take_stdin(&self) -> Option<ChildStdin> {
        self.inner
            .stdin
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    pub fn take_stdout(&self) -> Option<ChildStdout> {
        self.inner
            .stdout
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    #[cfg(test)]
    pub fn attach_task(&self, handle: JoinHandle<()>) {
        let state = self
            .inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if matches!(
            *state,
            ProcessState::Closing | ProcessState::Closed | ProcessState::CleanupFailed(_)
        ) {
            handle.abort();
        } else {
            self.inner
                .tasks
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(handle);
        }
    }

    pub async fn close(&self, reason: CloseReason) -> Result<CloseOutcome, ProcessError> {
        let mut rx = {
            let mut coord = self
                .inner
                .close_coordinator
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if let Some(ref rx) = *coord {
                rx.clone()
            } else {
                let (tx, rx) = watch::channel(None);
                *coord = Some(rx.clone());
                let inner = self.inner.clone();
                tokio::spawn(async move {
                    let outcome = match AssertUnwindSafe(Self::execute_close(&inner, reason))
                        .catch_unwind()
                        .await
                    {
                        Ok(outcome) => outcome,
                        Err(_) => {
                            let message =
                                "close coordinator panicked; process outcome uncertain".to_string();
                            *inner
                                .state
                                .lock()
                                .unwrap_or_else(|error| error.into_inner()) =
                                ProcessState::CleanupFailed(message.clone());
                            if let Some(mut permit) = inner
                                .permit
                                .lock()
                                .unwrap_or_else(|error| error.into_inner())
                                .take()
                            {
                                permit.retain_exhausted();
                            }

                            Err(ProcessError::CleanupFailed(message))
                        }
                    };

                    if outcome.is_err() {
                        inner.budget.record_cleanup_failure();
                        record(
                            LogType::McpProxy,
                            LogStatus::Error,
                            "mcp_proxy_process_cleanup_failed",
                        );
                    } else {
                        record(
                            LogType::McpProxy,
                            LogStatus::Success,
                            "mcp_proxy_process_closed",
                        );
                    }

                    let _ = tx.send(Some(outcome));
                });
                rx
            }
        };

        loop {
            if let Some(ref res) = *rx.borrow() {
                return res.clone();
            }

            if rx.changed().await.is_err() {
                self.inner.budget.record_cleanup_failure();

                return Err(ProcessError::CleanupFailed(
                    "close coordinator task terminated unexpectedly".into(),
                ));
            }
        }
    }

    async fn execute_close(
        inner: &Arc<ProcessOwnerInner>,
        reason: CloseReason,
    ) -> Result<CloseOutcome, ProcessError> {
        // Step 1: Transition state atomically to Closing.
        {
            let mut state = inner
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());

            match *state {
                ProcessState::Closed => {
                    let cached = inner
                        .cached_outcome
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .clone();
                    return Ok(cached.unwrap_or(CloseOutcome {
                        reason,
                        exit_status: None,
                    }));
                }
                ProcessState::CleanupFailed(ref err) => {
                    return Err(ProcessError::CleanupFailed(err.clone()));
                }
                ProcessState::Starting | ProcessState::Active => {
                    *state = ProcessState::Closing;
                }
                ProcessState::Closing => {}
            }
        }

        // Step 2: Drop / shutdown stdin pipe so the child receives EOF if it's reading stdin.
        {
            let mut stdin_guard = inner
                .stdin
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let _ = stdin_guard.take();
        }

        // Steps 3-5: Signal group, then reap.
        //
        // R-022: The PGID equals the leader PID and is reserved while the leader
        // remains a waitable zombie.  All group signals must be sent before the
        // leader is reaped.  `waitid(WNOWAIT)` lets us observe leader exit without
        // consuming the zombie, so the PGID anchor is held for the entire signal
        // window.  `child.wait()` (ProcessGroupChild) then reaps the leader and all
        // descendants via waitpid(-pgid, …) in one call, so no post-reap group
        // signals are ever issued.
        let mut exit_status: Option<ExitStatus> = None;
        let mut failures = Vec::new();

        // --- Unix path ---
        #[cfg(unix)]
        {
            let pgid = inner.pid.filter(|&p| p > 0);

            // Helper: peek whether the leader has already exited without reaping it.
            // Returns true when waitid(WNOWAIT|WEXITED|WNOHANG) finds a waitable exit.
            let leader_exited_nowait = || -> bool {
                let Some(pid) = pgid else { return false };
                let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
                // SAFETY: WNOWAIT does not reap; we only observe.
                let r = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        pid as libc::id_t,
                        &mut info as *mut _,
                        libc::WNOWAIT | libc::WEXITED | libc::WNOHANG,
                    )
                };
                r == 0 && unsafe { info.si_pid() } != 0
            };

            // Phase A: EOF grace window.
            // If the leader exits cleanly within the graceful timeout, skip to signal
            // and reap.  We use waitid(WNOWAIT) to avoid consuming the zombie; the
            // actual reap happens in phase C.
            let graceful_elapsed = {
                let start = std::time::Instant::now();
                let deadline = start + inner.config.graceful_timeout;
                loop {
                    if leader_exited_nowait() {
                        break start.elapsed();
                    }
                    if std::time::Instant::now() >= deadline {
                        break inner.config.graceful_timeout;
                    }
                    // Yield to allow the child process to exit naturally.
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            };
            let leader_exited = leader_exited_nowait();

            // Phase B: Signal the process group while the leader zombie holds the PGID.
            if let Some(pid) = pgid {
                if !leader_exited {
                    // Leader is still running.  SIGTERM first, then wait a short grace.
                    // SAFETY: pid > 0 checked above; negation targets our owned group.
                    let _ = unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGTERM) };

                    let remaining = inner
                        .config
                        .graceful_timeout
                        .saturating_sub(graceful_elapsed);
                    let term_grace = remaining.min(Duration::from_millis(150));

                    if term_grace > Duration::ZERO {
                        let start = std::time::Instant::now();
                        let deadline = start + term_grace;
                        loop {
                            if leader_exited_nowait() {
                                break;
                            }
                            if std::time::Instant::now() >= deadline {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    }
                }

                if !leader_exited_nowait() {
                    // Leader still alive (or we just SIGTERM'd and it didn't respond).
                    // SIGKILL the whole group.
                    // SAFETY: same owned, nonzero PGID.
                    let _ = unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
                } else {
                    // Leader is now a zombie (exited from EOF or after SIGTERM).
                    // Zombie holds the PGID anchor.  Signal any live descendants.
                    // SAFETY: leader zombie anchors the PGID; signal reaches live descendants.
                    let _ = unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGTERM) };
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let _ = unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
                }
            }

            // Phase C: Reap leader and all descendants.
            // ProcessGroupChild::wait() calls waitpid(-pgid, …) until ECHILD, handling
            // all group members.  PGID is released only after this call returns.
            let reap_fut = async {
                let mut guard = inner.child.lock().await;
                if let Some(child) = guard.as_mut() {
                    child.wait().await
                } else {
                    Err(io::Error::new(io::ErrorKind::NotFound, "child not found"))
                }
            };

            match tokio::time::timeout(inner.config.kill_timeout, reap_fut).await {
                Ok(Ok(status)) => {
                    exit_status = Some(status);
                }
                Ok(Err(e)) => {
                    failures.push(format!("error reaping child process: {e}"));
                }
                Err(_) => {
                    failures.push("timeout reaping child process".to_string());
                }
            }
        }

        // --- Windows path ---
        #[cfg(windows)]
        {
            // EOF grace window.
            let child_wait_fut = async {
                let mut guard = inner.child.lock().await;
                if let Some(child) = guard.as_mut() {
                    match child.try_wait() {
                        Ok(Some(status)) => Ok(status),
                        Ok(None) => child.wait().await,
                        Err(e) => Err(e),
                    }
                } else {
                    Err(io::Error::new(io::ErrorKind::NotFound, "child not found"))
                }
            };

            let exited =
                match tokio::time::timeout(inner.config.graceful_timeout, child_wait_fut).await {
                    Ok(Ok(status)) => {
                        exit_status = Some(status);
                        true
                    }
                    _ => false,
                };

            if !exited {
                let mut guard = inner.child.lock().await;
                if let Some(child) = guard.as_mut() {
                    let _ = child.start_kill();
                }
                drop(guard);

                let reap_fut = async {
                    let mut guard = inner.child.lock().await;
                    if let Some(child) = guard.as_mut() {
                        child.wait().await
                    } else {
                        Err(io::Error::new(io::ErrorKind::NotFound, "child not found"))
                    }
                };

                match tokio::time::timeout(inner.config.kill_timeout, reap_fut).await {
                    Ok(Ok(status)) => {
                        exit_status = Some(status);
                    }
                    Ok(Err(e)) => {
                        failures.push(format!("error reaping child process: {e}"));
                    }
                    Err(_) => {
                        failures.push("timeout reaping child process".to_string());
                    }
                }
            }
        }

        // Step 6: Join any owned background worker tasks.
        let tasks: Vec<JoinHandle<()>> = {
            let mut guard = inner
                .tasks
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            guard.drain(..).collect()
        };

        for handle in tasks {
            handle.abort();

            if let Err(error) = handle.await {
                if !error.is_cancelled() {
                    failures.push(format!("owned process task failed: {error}"));
                }
            }
        }

        if !failures.is_empty() {
            let message = failures.join("; ");
            *inner
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner()) =
                ProcessState::CleanupFailed(message.clone());
            if let Some(mut permit) = inner
                .permit
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take()
            {
                if exit_status.is_some() {
                    permit.release();
                } else {
                    permit.retain_exhausted();
                }
            }

            return Err(ProcessError::CleanupFailed(message));
        }

        // Step 7: Transition to Closed (or CleanupFailed), release permit.
        let outcome = CloseOutcome {
            reason,
            exit_status,
        };

        *inner
            .cached_outcome
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(outcome.clone());
        *inner
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = ProcessState::Closed;

        inner
            .budget
            .owners
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .retain(|owner| owner.as_ptr() != Arc::as_ptr(inner) && owner.strong_count() > 0);

        if let Some(mut permit) = inner
            .permit
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
        {
            permit.release();
        }

        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[cfg(unix)]
    #[tokio::test]
    async fn registry_lists_only_live_owned_processes() {
        let budget = OwnerBudget::new(2);
        let mut command = Command::new("/bin/cat");
        command.arg("-u");
        let owner = ProcessOwner::spawn(
            command,
            budget.try_acquire().unwrap(),
            ProcessConfig::default(),
        )
        .unwrap();
        owner.identify("test-service");
        assert_eq!(budget.active_processes().len(), 1);
        assert_eq!(budget.active_processes()[0].summary().1, "test-service");
        let id = owner.summary().0;
        owner.close(CloseReason::Normal).await.unwrap();
        assert!(budget.active_processes().is_empty());
        let command = Command::new("/bin/cat");
        let next = ProcessOwner::spawn(
            command,
            budget.try_acquire().unwrap(),
            ProcessConfig::default(),
        )
        .unwrap();
        assert_ne!(next.summary().0, id);
        next.close(CloseReason::Normal).await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn registry_stays_bounded_without_listing_or_dropping_closed_owners() {
        let budget = OwnerBudget::new(1);
        let mut closed = Vec::new();
        for _ in 0..16 {
            let owner = ProcessOwner::spawn(
                Command::new("/bin/cat"),
                budget.try_acquire().unwrap(),
                ProcessConfig::default(),
            )
            .unwrap();
            assert_eq!(budget.owners.lock().unwrap().len(), 1);
            owner.close(CloseReason::Normal).await.unwrap();
            closed.push(owner);
            assert!(budget.owners.lock().unwrap().is_empty());
        }
        assert_eq!(budget.available_permits(), 1);
    }

    #[tokio::test]
    async fn normal_clean_exit_on_stdin_close() {
        let budget = OwnerBudget::new(4);
        let permit = budget.try_acquire().unwrap();
        assert_eq!(budget.available_permits(), 3);

        let cmd = Command::new("cat");
        let config = ProcessConfig {
            graceful_timeout: Duration::from_millis(300),
            kill_timeout: Duration::from_secs(2),
        };
        let owner = ProcessOwner::spawn(cmd, permit, config).unwrap();
        assert_eq!(owner.state(), ProcessState::Starting);
        owner.activate().unwrap();
        assert_eq!(owner.state(), ProcessState::Active);

        let _pid = owner.pid().unwrap();
        #[cfg(unix)]
        {
            let ps_before = Command::new("/bin/ps")
                .args(["-p", &_pid.to_string(), "-o", "pid="])
                .output()
                .await
                .unwrap();
            assert!(ps_before.status.success());
        }

        let outcome = owner.close(CloseReason::Normal).await.unwrap();
        assert_eq!(outcome.reason, CloseReason::Normal);
        assert!(outcome.success());
        assert_eq!(owner.state(), ProcessState::Closed);
        assert_eq!(budget.available_permits(), 4);

        #[cfg(unix)]
        {
            let ps_after = Command::new("/bin/ps")
                .args(["-p", &_pid.to_string(), "-o", "pid="])
                .output()
                .await
                .unwrap();
            assert!(!ps_after.status.success() || ps_after.stdout.is_empty());
        }
    }

    #[tokio::test]
    async fn child_that_hangs_is_killed_and_reaped_tasks_joined() {
        let budget = OwnerBudget::new(2);
        let permit = budget.try_acquire().unwrap();
        let config = ProcessConfig {
            graceful_timeout: Duration::from_millis(150),
            kill_timeout: Duration::from_millis(800),
        };

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 60"]);

        let owner = ProcessOwner::spawn(cmd, permit, config).unwrap();
        let _pid = owner.pid().unwrap();
        owner.activate().unwrap();

        let task_ran = Arc::new(AtomicBool::new(false));
        let task_finished = Arc::new(AtomicBool::new(false));
        let tr = task_ran.clone();
        let tf = task_finished.clone();
        let handle = tokio::spawn(async move {
            tr.store(true, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_secs(60)).await;
            tf.store(true, Ordering::SeqCst);
        });
        owner.attach_task(handle);

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(task_ran.load(Ordering::SeqCst));

        let outcome = owner.close(CloseReason::Timeout).await.unwrap();
        assert_eq!(outcome.reason, CloseReason::Timeout);
        assert_eq!(owner.state(), ProcessState::Closed);
        assert_eq!(budget.available_permits(), 2);

        assert!(!task_finished.load(Ordering::SeqCst));

        #[cfg(unix)]
        {
            let ps = Command::new("/bin/ps")
                .args(["-p", &_pid.to_string(), "-o", "pid="])
                .output()
                .await
                .unwrap();
            assert!(!ps.status.success() || ps.stdout.is_empty());
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn wrapper_leader_exits_first_descendant_group_killed_and_reaped() {
        let budget = OwnerBudget::new(2);
        let permit = budget.try_acquire().unwrap();
        let config = ProcessConfig {
            graceful_timeout: Duration::from_millis(200),
            kill_timeout: Duration::from_secs(1),
        };

        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 60 & echo $!; exit 0"]);

        let owner = ProcessOwner::spawn(cmd, permit, config).unwrap();
        let stdout = owner.take_stdout().unwrap();
        owner.activate().unwrap();

        use tokio::io::AsyncBufReadExt;
        let mut reader = tokio::io::BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let grandchild_pid: u32 = line.trim().parse().expect("grandchild PID");

        let ps_before = Command::new("/bin/ps")
            .args(["-p", &grandchild_pid.to_string(), "-o", "pid="])
            .output()
            .await
            .unwrap();
        assert!(ps_before.status.success());
        assert_eq!(
            String::from_utf8_lossy(&ps_before.stdout).trim(),
            grandchild_pid.to_string()
        );

        let _ = owner.close(CloseReason::Normal).await.unwrap();
        assert_eq!(owner.state(), ProcessState::Closed);
        assert_eq!(budget.available_permits(), 2);

        tokio::time::sleep(Duration::from_millis(100)).await;
        let ps_after = Command::new("/bin/ps")
            .args(["-p", &grandchild_pid.to_string(), "-o", "pid="])
            .output()
            .await
            .unwrap();
        assert!(!ps_after.status.success() || ps_after.stdout.is_empty());
    }

    #[tokio::test]
    async fn idempotent_repeated_close_concurrent_and_sequential() {
        let budget = OwnerBudget::new(1);
        let permit = budget.try_acquire().unwrap();
        let config = ProcessConfig {
            graceful_timeout: Duration::from_millis(150),
            kill_timeout: Duration::from_secs(1),
        };

        let cmd = Command::new("cat");
        let owner = ProcessOwner::spawn(cmd, permit, config).unwrap();
        owner.activate().unwrap();

        let mut handles = Vec::new();
        for _ in 0..5 {
            let owner_clone = owner.clone();
            handles.push(tokio::spawn(async move {
                owner_clone.close(CloseReason::Quit).await
            }));
        }

        let mut results = Vec::new();
        for handle in handles {
            results.push(handle.await.unwrap().unwrap());
        }

        let first = &results[0];
        for res in &results[1..] {
            assert_eq!(res.reason, first.reason);
            assert_eq!(res.exit_status, first.exit_status);
        }

        for _ in 0..3 {
            let seq = owner.close(CloseReason::Normal).await.unwrap();
            assert_eq!(seq.reason, first.reason);
            assert_eq!(seq.exit_status, first.exit_status);
        }

        assert_eq!(budget.available_permits(), 1);
        assert_eq!(owner.state(), ProcessState::Closed);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unrelated_process_is_not_touched_or_killed() {
        let mut unrelated = Command::new("sleep").arg("30").spawn().unwrap();
        let unrelated_pid = unrelated.id().unwrap();

        let budget = OwnerBudget::new(2);
        let permit = budget.try_acquire().unwrap();
        let config = ProcessConfig {
            graceful_timeout: Duration::from_millis(150),
            kill_timeout: Duration::from_millis(500),
        };

        let cmd = Command::new("cat");
        let owner = ProcessOwner::spawn(cmd, permit, config).unwrap();
        owner.activate().unwrap();

        owner.close(CloseReason::Normal).await.unwrap();

        let ps = Command::new("/bin/ps")
            .args(["-p", &unrelated_pid.to_string(), "-o", "pid="])
            .output()
            .await
            .unwrap();
        assert!(ps.status.success());
        assert_eq!(
            String::from_utf8_lossy(&ps.stdout).trim(),
            unrelated_pid.to_string()
        );

        let _ = unrelated.start_kill();
        let _ = unrelated.wait().await;
    }

    #[tokio::test]
    async fn budget_and_permit_lifecycle_and_cleanup_failed() {
        let budget = OwnerBudget::new(2);
        assert_eq!(budget.available_permits(), 2);

        let permit1 = budget.try_acquire().unwrap();
        let permit2 = budget.try_acquire().unwrap();
        assert_eq!(budget.available_permits(), 0);

        assert!(budget.try_acquire().is_err());

        let cmd = Command::new("cat");
        let owner1 = ProcessOwner::spawn(cmd, permit1, ProcessConfig::default()).unwrap();
        owner1.close(CloseReason::Normal).await.unwrap();
        assert_eq!(budget.available_permits(), 1);

        let mut permit2 = permit2;
        permit2.retain_exhausted();
        drop(permit2);
        assert_eq!(budget.available_permits(), 1);
    }

    #[tokio::test]
    async fn spawn_failure_releases_permit() {
        let budget = OwnerBudget::new(2);
        let permit = budget.try_acquire().unwrap();
        assert_eq!(budget.available_permits(), 1);

        let cmd = Command::new("non_existent_executable_path_12345");
        let res = ProcessOwner::spawn(cmd, permit, ProcessConfig::default());
        assert!(res.is_err());
        assert_eq!(budget.available_permits(), 2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn failed_reap_still_joins_tasks_and_reports_all_failures() {
        let budget = OwnerBudget::new(1);
        let owner = ProcessOwner::spawn(
            Command::new("cat"),
            budget.try_acquire().unwrap(),
            ProcessConfig {
                graceful_timeout: Duration::ZERO,
                kill_timeout: Duration::from_millis(5),
            },
        )
        .unwrap();
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        owner.attach_task(tokio::spawn(async move {
            ready_tx.send(()).unwrap();
            panic!("fake owned-task failure");
        }));
        ready_rx.await.unwrap();
        let child_guard = owner.inner.child.lock().await;
        let error = owner
            .close(CloseReason::Quit)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("timeout reaping"), "{error}");
        assert!(error.contains("fake owned-task failure"), "{error}");
        assert!(owner.inner.tasks.lock().unwrap().is_empty());
        assert_eq!(budget.available_permits(), 0);
        drop(child_guard);
        let mut child_guard = owner.inner.child.lock().await;
        let child = child_guard.as_mut().unwrap();
        let _ = child.start_kill();
        child.wait().await.unwrap();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn windows_job_object_lifecycle() {
        let budget = OwnerBudget::new(2);
        let permit = budget.try_acquire().unwrap();
        let mut cmd = Command::new("powershell");
        cmd.args(["-Command", "Start-Sleep -Seconds 60"]);
        let owner = ProcessOwner::spawn(cmd, permit, ProcessConfig::default()).unwrap();
        owner.close(CloseReason::Timeout).await.unwrap();
        assert_eq!(owner.state(), ProcessState::Closed);
        assert_eq!(budget.available_permits(), 2);
    }

    // R-022: group signals are sent only before the leader is reaped.  The PGID equals
    // the leader PID and remains reserved (the leader zombie is waitable) until
    // ProcessGroupChild::wait() reaps it.  An unrelated process therefore cannot recycle
    // the PGID during the signal window.  Verify by confirming close() completes cleanly
    // and an unrelated concurrent process is never touched.
    #[cfg(unix)]
    #[tokio::test]
    async fn r022_unrelated_process_survives_across_full_close_sequence() {
        // Canary: a process outside our group that must survive the entire close().
        let mut canary = Command::new("sleep").arg("30").spawn().unwrap();
        let canary_pid = canary.id().unwrap();

        let budget = OwnerBudget::new(2);
        let permit = budget.try_acquire().unwrap();
        let config = ProcessConfig {
            graceful_timeout: Duration::from_millis(300),
            kill_timeout: Duration::from_secs(2),
        };

        // `sh` forks a long-running grandchild then exits: leader gone before close(),
        // group still has a live member.  This is the maximal stress case for PGID reuse.
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 60 & echo $!; exit 0"]);
        let owner = ProcessOwner::spawn(cmd, permit, config).unwrap();
        let stdout = owner.take_stdout().unwrap();
        owner.activate().unwrap();

        use tokio::io::AsyncBufReadExt;
        let mut reader = tokio::io::BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let grandchild_pid: u32 = line.trim().parse().expect("grandchild PID");

        // Grandchild must be alive before close().
        let before = Command::new("/bin/ps")
            .args(["-p", &grandchild_pid.to_string(), "-o", "pid="])
            .output()
            .await
            .unwrap();
        assert!(before.status.success() && !before.stdout.is_empty());

        let _ = owner.close(CloseReason::Normal).await.unwrap();
        assert_eq!(owner.state(), ProcessState::Closed);
        assert_eq!(budget.available_permits(), 2);

        // Grandchild must be dead: ProcessGroupChild::wait() reaps the full group.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let after = Command::new("/bin/ps")
            .args(["-p", &grandchild_pid.to_string(), "-o", "pid="])
            .output()
            .await
            .unwrap();
        assert!(
            !after.status.success() || after.stdout.is_empty(),
            "grandchild {grandchild_pid} not reaped"
        );

        // Canary (different group, different PGID) must still be running.
        let canary_ps = Command::new("/bin/ps")
            .args(["-p", &canary_pid.to_string(), "-o", "pid="])
            .output()
            .await
            .unwrap();
        assert!(
            canary_ps.status.success() && !canary_ps.stdout.is_empty(),
            "canary {canary_pid} was wrongly killed"
        );
        let _ = canary.start_kill();
        let _ = canary.wait().await;
    }

    // R-022: When the leader exits in the graceful window and no descendants remain,
    // ProcessGroupChild::wait() reaps the group; no post-reap signals are issued.
    // close() must complete cleanly and release the permit.
    #[cfg(unix)]
    #[tokio::test]
    async fn r022_clean_exit_no_descendants_permit_released() {
        let budget = OwnerBudget::new(2);
        let permit = budget.try_acquire().unwrap();
        let config = ProcessConfig {
            graceful_timeout: Duration::from_millis(500),
            kill_timeout: Duration::from_secs(2),
        };

        let owner = ProcessOwner::spawn(Command::new("cat"), permit, config).unwrap();
        let pid = owner.pid().unwrap();
        owner.activate().unwrap();

        let outcome = owner.close(CloseReason::Normal).await.unwrap();
        assert!(outcome.success(), "cat should exit cleanly via EOF");
        assert_eq!(owner.state(), ProcessState::Closed);
        assert_eq!(budget.available_permits(), 2);

        // Leader must be reaped; ps returns non-zero or empty.
        let ps = Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "pid="])
            .output()
            .await
            .unwrap();
        assert!(
            !ps.status.success() || ps.stdout.is_empty(),
            "leader not reaped"
        );
    }
}

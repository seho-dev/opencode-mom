use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use mom_core::paths::ConfigPaths;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::server::Management;

/// A `Send + Clone` handle that can re-issue pairing codes from a background
/// thread. The only capability it exposes is `new_pairing`; callers cannot
/// reach any other session or work state through it.
#[derive(Clone)]
pub struct PairingReissuer(Arc<Management>);

impl PairingReissuer {
    pub fn new_pairing(&self) -> Option<String> {
        self.0.sessions.new_pairing()
    }
}

pub struct Listener {
    pub owner: Arc<Management>,
    pub address: SocketAddr,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<std::io::Result<()>>,
}

impl Listener {
    pub async fn bind(port: u16, paths: ConfigPaths) -> std::io::Result<Self> {
        Self::bind_with_owner(
            port,
            paths.clone(),
            None,
            Arc::new(mom_core::accepted_work::AcceptedWork::default()),
        )
        .await
    }

    pub async fn bind_with_owner(
        port: u16,
        paths: ConfigPaths,
        gui_origin: Option<&str>,
        work: Arc<mom_core::accepted_work::AcceptedWork>,
    ) -> std::io::Result<Self> {
        Self::bind_with_hooks(
            port,
            paths.clone(),
            gui_origin,
            work,
            crate::server::OwnerHooks::for_browser(paths.clone()),
        )
        .await
    }

    pub async fn bind_with_hooks(
        port: u16,
        paths: ConfigPaths,
        gui_origin: Option<&str>,
        work: Arc<mom_core::accepted_work::AcceptedWork>,
        hooks: crate::server::OwnerHooks,
    ) -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let address = listener.local_addr()?;
        let owner = Management::with_hooks(address.port(), gui_origin, paths, work, hooks)
            .ok_or_else(|| std::io::Error::other("invalid management boundary"))?;
        let router = crate::server::router(owner.clone());
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = stopped.await;
                })
                .await
        });
        Ok(Self {
            owner,
            address,
            stop: Some(stop),
            task,
        })
    }

    /// The port this listener is bound to.
    pub fn port(&self) -> u16 {
        self.address.port()
    }

    /// Issue a new one-time pairing code. Used by CLI `web` to print the code to the TTY.
    pub fn new_pairing(&self) -> Option<String> {
        self.owner.sessions.new_pairing()
    }

    /// Return a lightweight `Send + Clone` handle for background threads that
    /// need to re-issue pairing codes (e.g. CLI TTY refresh thread).
    pub fn pairing_reissuer(&self) -> PairingReissuer {
        PairingReissuer(self.owner.clone())
    }

    /// Issue a bearer token for one-shot callers (CLI `doctor`).
    pub fn issue_token(&self) -> Option<String> {
        self.owner.sessions.issue()
    }

    /// Issue a window-scoped bearer token for the Tauri bootstrap IPC command.
    pub fn bootstrap_token(&self, label: &str) -> Option<String> {
        self.owner.sessions.issue_for_window(label)
    }

    /// Read accepted-work disposition counters for post-shutdown reporting.
    pub fn work_dispositions(&self) -> [usize; 5] {
        self.owner.work.dispositions()
    }

    /// Close the accepted-work gate. Called by callers that manage shutdown
    /// ordering outside `Listener::shutdown` (e.g. the CLI `web` runtime).
    pub fn close_work(&self) {
        self.owner.work.close();
    }

    pub async fn shutdown(&mut self) -> std::io::Result<()> {
        self.owner.work.close();
        self.owner.sessions.close();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.owner.work.join().await;
        (&mut self.task)
            .await
            .map_err(|_| std::io::Error::other("management listener worker failed"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn binding_is_loopback_exact_and_shutdown_releases_port() {
        let home = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(home.path());
        let mut listener = Listener::bind(0, paths.clone()).await.unwrap();
        let address = listener.address;
        assert_eq!(address.ip(), Ipv4Addr::LOCALHOST);
        assert!(Listener::bind(address.port(), paths).await.is_err());
        let owner = listener.owner.clone();
        listener.shutdown().await.unwrap();
        assert!(owner.sessions.issue().is_none());
        assert!(owner.work.accept().is_err());
        let rebound = tokio::net::TcpListener::bind(address).await.unwrap();
        drop(rebound);
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn cancelled_shutdown_waiter_preserves_listener_and_retry_waits_for_permit() {
        let home = tempfile::tempdir().unwrap();
        let paths = ConfigPaths::for_home(home.path());
        let mut listener = Listener::bind(0, paths).await.unwrap();
        let address = listener.address;
        let owner = listener.owner.clone();

        // Phase 1: cancel ONLY the shutdown future, never the listener owner.
        // The accepted-work Permit parks shutdown in work.join().
        let permit = owner.work.accept().unwrap();
        let mut waiter = Box::pin(listener.shutdown());
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match std::future::Future::poll(waiter.as_mut(), &mut context) {
            std::task::Poll::Pending => {}
            std::task::Poll::Ready(_) => panic!("shutdown must wait for accepted work"),
        }
        drop(waiter);
        assert_eq!(owner.work.active(), 1);
        assert!(owner.work.accept().is_err());
        assert!(owner.sessions.issue().is_none());

        // Phase 2: the same owner resumes shutdown (&mut self, stop already
        // consumed via Option::take). The Permit keeps it parked; timeout drops
        // only the Pin pointer, then the SAME future resumes and completes once
        // the accepted Permit drains.
        let mut retry = Box::pin(listener.shutdown());
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(50), retry.as_mut())
                .await
                .is_err()
        );
        drop(permit);
        retry.await.unwrap();
        assert_eq!(owner.work.active(), 0);

        // Phase 3: the server JoinHandle was awaited by mutable reference, so
        // the port is actually released, not merely signalled.
        let rebound = tokio::net::TcpListener::bind(address).await.unwrap();
        drop(rebound);
        assert_eq!(std::fs::read_dir(home.path()).unwrap().count(), 0);
    }
}

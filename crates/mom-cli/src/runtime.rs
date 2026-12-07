use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use mom_core::http_server::HttpServer;
use mom_core::logging::LoggingService;
use mom_core::mcp_proxy::ProxyService;
use mom_core::paths::ConfigPaths;
use mom_http::listener::Listener;

pub struct Runtime {
    listener: Listener,
    logging: Arc<LoggingService>,
    proxy: Arc<ProxyService>,
    http: Option<Arc<HttpServer>>,
    #[cfg(all(unix, feature = "publication-test"))]
    _test_peer: Option<mom_core::mcp_proxy::process::ProcessOwner>,
}

impl Runtime {
    /// The loopback address the management API serves on.
    pub fn address(&self) -> SocketAddr {
        self.listener.address
    }

    /// Issue a new one-time pairing code for browser `web` mode.
    pub fn new_pairing(&self) -> Option<String> {
        self.listener.new_pairing()
    }

    /// Return a `Send + Clone` handle for the TTY pairing-refresh thread.
    /// The refresh thread is Unix-only (it reads `/dev/tty`), so the accessor is too.
    #[cfg(unix)]
    pub fn pairing_reissuer(&self) -> mom_http::listener::PairingReissuer {
        self.listener.pairing_reissuer()
    }

    /// Accepted-work disposition counters for post-shutdown reporting.
    pub fn work_dispositions(&self) -> [usize; 5] {
        self.listener.work_dispositions()
    }
    pub async fn start(paths: ConfigPaths, port: u16) -> Result<Self, ()> {
        mom_core::opencode::target::initialize(&paths).map_err(|_| ())?;
        let proxy = Arc::new(ProxyService::new(&paths).unwrap_or_else(|_| {
            eprintln!("Proxy configuration unavailable; using a disabled, non-writing fallback");
            ProxyService::new_disabled(&paths)
        }));
        let http = HttpServer::new(&paths, mom_core::mcp_proxy::router((*proxy).clone()))
            .map(Arc::new)
            .ok();
        let logging = LoggingService::new(&paths);
        logging.install();
        let hooks = mom_http::server::OwnerHooks {
            logging: Some(logging.clone()),
            proxy: Some(proxy.clone()),
            http: http.clone(),
            ..mom_http::server::OwnerHooks::for_browser(paths.clone())
        };
        let listener = match Listener::bind_with_hooks(
            port,
            paths,
            None,
            mom_core::accepted_work::global().clone(),
            hooks,
        )
        .await
        {
            Ok(listener) => listener,
            Err(_) => {
                let _ = logging.shutdown(Duration::from_secs(8));
                let _ = logging.join_shutdown();
                return Err(());
            }
        };
        #[cfg(all(unix, feature = "publication-test"))]
        let test_peer = if let Some(script) = std::env::var_os("MOM_PUBLICATION_TEST_PEER") {
            let mut command = tokio::process::Command::new("/bin/sh");
            command.arg(script);
            let permit = proxy.budget().try_acquire().map_err(|_| ())?;
            Some(
                mom_core::mcp_proxy::process::ProcessOwner::spawn(
                    command,
                    permit,
                    mom_core::mcp_proxy::process::ProcessConfig::default(),
                )
                .map_err(|_| ())?,
            )
        } else {
            None
        };
        if let Some(http) = &http {
            if http.start().await.is_err() {
                eprintln!("External MCP HTTP listener unavailable; management remains available");
            }
        } else {
            eprintln!("External MCP HTTP configuration unavailable; management remains available");
        }
        Ok(Self {
            listener,
            logging,
            proxy,
            http,
            #[cfg(all(unix, feature = "publication-test"))]
            _test_peer: test_peer,
        })
    }

    pub async fn shutdown(&mut self) -> Result<(), ()> {
        self.listener.close_work();
        if let Some(http) = &self.http {
            http.close_admission();
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        let proxy = self.proxy.clone();
        let http = self.http.clone();
        let cleanup = tokio::spawn(async move {
            let (http, proxy_result) = tokio::join!(
                async {
                    match http {
                        Some(http) => http.shutdown(Duration::from_secs(8)).await.is_ok(),
                        None => true,
                    }
                },
                proxy.shutdown(Duration::from_secs(8))
            );
            proxy.join_cleanup().await;
            http && proxy_result.is_ok() && !proxy.cleanup_failed()
        });
        let mut shutdown = Box::pin(async {
            let management = self.listener.shutdown().await;
            let usage =
                tokio::task::spawn_blocking(mom_core::opencode::token_usage::join_usage_workers)
                    .await;
            let proxy_cleanup = cleanup.await;
            let logging = self.logging.clone();
            let logging_timeout = deadline.saturating_duration_since(tokio::time::Instant::now());
            let logs = tokio::task::spawn_blocking(move || {
                let stopped = logging.shutdown(logging_timeout);
                let joined = logging.join_shutdown();
                stopped.and(joined)
            })
            .await;
            (management, usage, proxy_cleanup, logs)
        });
        let (incomplete, (management_result, usage, proxy_cleanup, logs)) =
            match tokio::time::timeout_at(deadline, shutdown.as_mut()).await {
                Ok(result) => (false, result),
                Err(_) => {
                    eprintln!("shutdown_incomplete: cleanup exceeded the reporting deadline");
                    (true, shutdown.as_mut().await)
                }
            };
        if !incomplete
            && management_result.is_ok()
            && matches!(usage, Ok(Ok(())))
            && matches!(proxy_cleanup, Ok(true))
            && matches!(logs, Ok(Ok(())))
        {
            Ok(())
        } else {
            Err(())
        }
    }
}

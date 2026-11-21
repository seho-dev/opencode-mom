use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::Router;
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::error::AppError;
use crate::logging::{operation, record, LogStatus, LogType};
use crate::paths::ConfigPaths;

pub mod auth;

#[cfg(test)]
mod tests_auth;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct MomHttpSettings {
    pub port: u16,
    pub allow_lan: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test(flavor = "current_thread")]
    async fn cancelled_http_transition_waiter_still_publishes_and_serves() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("mom-http.json");
        let http = Arc::new(HttpServer::new_with_path(path.clone(), Router::new()).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let settings = MomHttpSettings {
            port: listener.local_addr().unwrap().port(),
            allow_lan: false,
        };
        drop(listener);
        let guard = http.runtime.lock().await;
        let setter = http.clone();
        let waiter = tokio::spawn(async move { setter.set_settings(settings).await });
        tokio::task::yield_now().await;
        waiter.abort();
        assert!(waiter.await.unwrap_err().is_cancelled());
        drop(guard);
        tokio::time::timeout(Duration::from_secs(1), async {
            while http.bound_addr().await.is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("owned HTTP transition must outlive its waiter");
        assert_eq!(http.settings().await, settings);
        assert_eq!(
            serde_json::from_slice::<MomHttpSettings>(&std::fs::read(&path).unwrap()).unwrap(),
            settings
        );
        http.shutdown(Duration::from_secs(2)).await.unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn single_worker_transition_offloads_io_and_survives_cancel() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("mom-http.json");
        let router = Router::new().route("/health", axum::routing::get(|| async { "ok" }));
        let mut http = HttpServer::new_with_path(path.clone(), router).unwrap();
        let key = http.rotate_key(async { Ok(()) }).await.unwrap();
        let (entered_tx, mut entered_rx) = tokio::sync::mpsc::unbounded_channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let release_rx = std::sync::Mutex::new(release_rx);
        let runtime_thread = std::thread::current().id();
        http.publish_hook = Some(Arc::new(move || {
            assert_ne!(
                runtime_thread,
                std::thread::current().id(),
                "filesystem work must not run on the async worker"
            );
            entered_tx.send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let settings = MomHttpSettings {
            port: listener.local_addr().unwrap().port(),
            allow_lan: false,
        };
        drop(listener);
        let setter = http.clone();
        let waiter = tokio::spawn(async move { setter.set_settings(settings).await });
        tokio::time::timeout(Duration::from_secs(1), entered_rx.recv())
            .await
            .unwrap()
            .unwrap();
        waiter.abort();
        assert!(waiter.await.unwrap_err().is_cancelled());
        assert!(http.runtime.try_lock().is_err());
        release_tx.send(()).unwrap();
        assert_eq!(http.settings().await, settings);
        let addr = http.bound_addr().await.unwrap();
        assert_eq!(
            serde_json::from_slice::<MomHttpSettings>(&std::fs::read(&path).unwrap()).unwrap(),
            settings
        );
        assert_eq!(
            reqwest::Client::new()
                .get(format!("http://{addr}/health"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .status(),
            reqwest::StatusCode::OK
        );
        http.shutdown(Duration::from_secs(2)).await.unwrap();
    }
}

impl Default for MomHttpSettings {
    fn default() -> Self {
        Self {
            port: 18765,
            allow_lan: false,
        }
    }
}

impl MomHttpSettings {
    fn validate(self) -> Result<(), AppError> {
        if self.port == 0 {
            return Err(AppError::validation("MOM HTTP port must be in 1..=65535"));
        }

        Ok(())
    }
}

#[derive(Clone)]
pub struct HttpContext {
    pub shutdown_token: CancellationToken,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct HttpConfig {
    #[serde(flatten)]
    settings: MomHttpSettings,
    #[serde(default)]
    auth: auth::AuthConfig,
}

fn publish_config(path: &std::path::Path, config: &HttpConfig) -> Result<(), AppError> {
    let bytes = serde_json::to_vec_pretty(config)
        .map_err(|_| AppError::configuration("serialize MOM HTTP configuration"))?;
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    crate::private_file::publish(path, &bytes).map_err(|error| {
        AppError::configuration(format!("save MOM HTTP configuration: {error:?}"))
    })?;

    Ok(())
}

struct Runtime {
    settings: MomHttpSettings,
    bound_addr: Option<SocketAddr>,
    listener_handle: Option<JoinHandle<()>>,
    shutdown_token: CancellationToken,
}

#[derive(Clone)]
pub struct HttpServer {
    config_path: PathBuf,
    router: Router,
    runtime: Arc<Mutex<Runtime>>,
    auth: Arc<RwLock<auth::AuthState>>,
    shutdown_token: CancellationToken,
    admission_closed: CancellationToken,
    #[cfg(test)]
    publish_hook: Option<Arc<dyn Fn() + Send + Sync>>,
    #[cfg(test)]
    accepted_work: Arc<crate::accepted_work::AcceptedWork>,
}

pub type HttpServerState = Result<Arc<HttpServer>, AppError>;

impl HttpServer {
    pub fn new(paths: &ConfigPaths, router: Router) -> Result<Self, AppError> {
        Self::new_with_path(paths.app_config_dir().join("mom-http.json"), router)
    }

    pub fn new_with_path(config_path: PathBuf, router: Router) -> Result<Self, AppError> {
        let bytes = crate::private_file::read(&config_path, 8192).map_err(|error| {
            AppError::configuration(format!("read MOM HTTP settings: {error:?}"))
        })?;
        let value: serde_json::Value = match bytes {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| AppError::configuration("invalid MOM HTTP configuration"))?,
            None => serde_json::json!({}),
        };
        if !value.is_object() || value.get("auth").is_some_and(|auth| !auth.is_object()) {
            return Err(AppError::configuration("invalid MOM HTTP configuration"));
        }

        let mut config: HttpConfig = serde_json::from_value(value.clone())
            .map_err(|_| AppError::configuration("invalid MOM HTTP configuration"))?;
        config.settings.validate()?;
        if !value
            .as_object()
            .is_some_and(|object| object.contains_key("auth"))
        {
            config.auth.token_verifier = crate::mcp_proxy::config::legacy_http_verifier(
                &config_path.with_file_name("mcp-proxy.json"),
            )?;
            publish_config(&config_path, &config)?;
        }

        if config
            .auth
            .token_verifier
            .as_deref()
            .is_some_and(|verifier| !auth::valid_verifier(verifier))
        {
            return Err(AppError::configuration(
                "invalid MOM HTTP authentication verifier",
            ));
        }

        let shutdown_token = CancellationToken::new();
        Ok(Self {
            config_path,
            router,
            runtime: Arc::new(Mutex::new(Runtime {
                settings: config.settings,
                bound_addr: None,
                listener_handle: None,
                shutdown_token: shutdown_token.child_token(),
            })),
            auth: Arc::new(RwLock::new(auth::AuthState {
                config: config.auth,
                epoch: shutdown_token.child_token(),
            })),
            shutdown_token,
            admission_closed: CancellationToken::new(),
            #[cfg(test)]
            publish_hook: None,
            #[cfg(test)]
            accepted_work: crate::accepted_work::global().clone(),
        })
    }

    fn work(&self) -> &Arc<crate::accepted_work::AcceptedWork> {
        #[cfg(test)]
        return &self.accepted_work;
        #[cfg(not(test))]
        crate::accepted_work::global()
    }

    pub async fn settings(&self) -> MomHttpSettings {
        self.runtime.lock().await.settings
    }

    pub fn auth_ready(&self) -> bool {
        let state = self.auth.read().unwrap_or_else(|error| error.into_inner());
        !self.shutdown_token.is_cancelled() && state.config.token_verifier.is_some()
    }

    pub fn close_admission(&self) {
        self.admission_closed.cancel();
    }

    pub async fn rotate_key(
        &self,
        cleanup: impl std::future::Future<Output = Result<(), AppError>> + Send + 'static,
    ) -> Result<String, AppError> {
        let server = self.clone();
        let operation = Arc::new(operation(LogType::Http, "http_key_rotate"));
        let worker_operation = operation.clone();
        self.work()
            .run_mutation(async move {
                let result = server.rotate_key_owned(cleanup).await;
                worker_operation.finish(&result);
                result
            })
            .await
    }

    async fn rotate_key_owned(
        &self,
        cleanup: impl std::future::Future<Output = Result<(), AppError>>,
    ) -> Result<String, AppError> {
        let runtime = self.runtime.lock().await;
        if self.shutdown_token.is_cancelled() {
            return Err(AppError::configuration("MOM HTTP service is shutting down")
                .with_outcome(crate::error::MutationDisposition::NotDispatched));
        }

        let key = auth::generate_key();
        let config = HttpConfig {
            settings: runtime.settings,
            auth: auth::AuthConfig {
                token_verifier: Some(key.verifier),
            },
        };
        let path = self.config_path.clone();
        #[cfg(test)]
        let publish_hook = self.publish_hook.clone();
        let config = tokio::task::spawn_blocking(move || {
            #[cfg(test)]
            if let Some(hook) = publish_hook {
                hook();
            }
            publish_config(&path, &config)?;
            Ok::<_, AppError>(config)
        })
        .await
        .map_err(|error| {
            AppError::configuration(format!("save MOM HTTP key task failed: {error}"))
        })??;
        {
            let mut state = self.auth.write().unwrap_or_else(|error| error.into_inner());
            state.epoch.cancel();
            state.config = config.auth;
        }
        // Keep admission closed until all owners of the previous epoch are gone.
        if cleanup.await.is_err() {
            self.shutdown_token.cancel();
            record(
                LogType::Http,
                LogStatus::Error,
                "http_key_committed_cleanup_failed",
            );

            return Ok(key.raw_token);
        }

        let mut state = self.auth.write().unwrap_or_else(|error| error.into_inner());
        if !self.shutdown_token.is_cancelled() {
            state.epoch = if runtime.listener_handle.is_some() {
                runtime.shutdown_token.child_token()
            } else {
                self.shutdown_token.child_token()
            };
        }

        Ok(key.raw_token)
    }

    pub async fn bound_addr(&self) -> Option<SocketAddr> {
        let runtime = self.runtime.lock().await;
        runtime
            .listener_handle
            .as_ref()
            .filter(|handle| !handle.is_finished())
            .and(runtime.bound_addr)
    }

    pub async fn start(&self) -> Result<SocketAddr, AppError> {
        let operation = operation(LogType::Http, "http_start");
        let result = async {
            let mut runtime = self.runtime.lock().await;
            if self.shutdown_token.is_cancelled() {
                return Err(AppError::configuration("MOM HTTP service is shutting down"));
            }

            if runtime
                .listener_handle
                .as_ref()
                .is_some_and(|handle| !handle.is_finished())
            {
                return Ok(runtime.bound_addr.expect("running HTTP listener address"));
            }

            let listener = Self::bind(runtime.settings).await?;
            self.serve(&mut runtime, listener)
        }
        .await;
        operation.finish(&result);
        result
    }

    async fn bind(settings: MomHttpSettings) -> Result<TcpListener, AppError> {
        let host = if settings.allow_lan {
            "0.0.0.0"
        } else {
            "127.0.0.1"
        };
        TcpListener::bind((host, settings.port))
            .await
            .map_err(|error| AppError::configuration(format!("bind MOM HTTP listener: {error}")))
    }

    fn serve(&self, runtime: &mut Runtime, listener: TcpListener) -> Result<SocketAddr, AppError> {
        let addr = listener.local_addr().map_err(|error| {
            AppError::configuration(format!("read MOM HTTP listener address: {error}"))
        })?;
        if self.shutdown_token.is_cancelled() {
            return Err(AppError::configuration("MOM HTTP service is shutting down"));
        }

        let shutdown_token = self.shutdown_token.child_token();
        {
            let mut state = self.auth.write().unwrap_or_else(|error| error.into_inner());
            state.epoch.cancel();
            state.epoch = shutdown_token.child_token();
        }

        let mut router = self.router.clone();
        if router.has_routes() {
            router = router.route_layer(axum::middleware::from_fn_with_state(
                auth::HttpAuth {
                    settings: runtime.settings,
                    listener_token: shutdown_token.clone(),
                    admission_closed: self.admission_closed.clone(),
                    state: self.auth.clone(),
                },
                auth::enforce,
            ));
        }

        let stop = shutdown_token.clone();
        runtime.listener_handle = Some(tokio::spawn(async move {
            if axum::serve(listener, router)
                .with_graceful_shutdown(stop.cancelled_owned())
                .await
                .is_err()
            {
                record(LogType::Http, LogStatus::Error, "http_listener_failed");
            }
        }));
        runtime.shutdown_token = shutdown_token;
        runtime.bound_addr = Some(addr);

        Ok(addr)
    }

    pub async fn set_settings(&self, settings: MomHttpSettings) -> Result<(), AppError> {
        self.set_settings_with_cleanup(settings, async { Ok(()) })
            .await
    }

    pub async fn set_settings_with_cleanup(
        &self,
        settings: MomHttpSettings,
        cleanup: impl std::future::Future<Output = Result<(), AppError>> + Send + 'static,
    ) -> Result<(), AppError> {
        let server = self.clone();
        let operation = Arc::new(operation(LogType::Http, "http_settings_save"));
        let worker_operation = operation.clone();
        self.work()
            .run_mutation(async move {
                let result = async {
                    settings.validate().map_err(|error| {
                        error.with_outcome(crate::error::MutationDisposition::NotDispatched)
                    })?;
                    server.set_settings_owned(settings, cleanup).await
                }
                .await;
                worker_operation.finish(&result);
                result
            })
            .await
    }

    async fn set_settings_owned(
        &self,
        settings: MomHttpSettings,
        cleanup: impl std::future::Future<Output = Result<(), AppError>>,
    ) -> Result<(), AppError> {
        let mut runtime = self.runtime.lock().await;
        if self.shutdown_token.is_cancelled() {
            return Err(AppError::configuration("MOM HTTP service is shutting down")
                .with_outcome(crate::error::MutationDisposition::NotDispatched));
        }

        if settings == runtime.settings
            && runtime
                .listener_handle
                .as_ref()
                .is_some_and(|handle| !handle.is_finished())
        {
            return Ok(());
        }

        let was_running = runtime.bound_addr.is_some();
        self.auth
            .write()
            .unwrap_or_else(|error| error.into_inner())
            .epoch
            .cancel();

        if let Err(error) = Self::stop(&mut runtime, Duration::from_secs(8)).await {
            if cleanup.await.is_err() {
                self.shutdown_token.cancel();
                record(
                    LogType::Http,
                    LogStatus::Error,
                    "http_stopped_cleanup_failed",
                );
            }

            return Err(error);
        }

        let prepared = async {
            let listener = Self::bind(settings).await?;
            let path = self.config_path.clone();
            let config = HttpConfig {
                settings,
                auth: self
                    .auth
                    .read()
                    .unwrap_or_else(|error| error.into_inner())
                    .config
                    .clone(),
            };
            #[cfg(test)]
            let publish_hook = self.publish_hook.clone();
            tokio::task::spawn_blocking(move || {
                #[cfg(test)]
                if let Some(hook) = publish_hook {
                    hook();
                }
                publish_config(&path, &config)
            })
            .await
            .map_err(|error| {
                AppError::configuration(format!("save MOM HTTP settings task failed: {error}"))
            })??;
            record(LogType::Http, LogStatus::Success, "http_settings_committed");
            Ok::<_, AppError>(listener)
        }
        .await;
        let cleanup = cleanup.await;
        if cleanup.is_err() {
            self.shutdown_token.cancel();
            record(
                LogType::Http,
                LogStatus::Error,
                "http_admission_closed_cleanup_failed",
            );
        }

        match prepared {
            Ok(listener) => {
                runtime.settings = settings;
                if cleanup.is_ok() && !self.shutdown_token.is_cancelled() {
                    if let Err(error) = self.serve(&mut runtime, listener) {
                        if !self.shutdown_token.is_cancelled() {
                            return Err(
                                error.with_outcome(crate::error::MutationDisposition::Applied)
                            );
                        }
                    }
                }

                Ok(())
            }
            Err(error) => {
                if was_running && cleanup.is_ok() && !self.shutdown_token.is_cancelled() {
                    let restored = Self::bind(runtime.settings).await;
                    match restored.and_then(|listener| self.serve(&mut runtime, listener)) {
                        Ok(_) => {}
                        Err(restore_error) => {
                            return Err(AppError::configuration(format!(
                                "{error}; restore MOM HTTP listener: {restore_error}"
                            )));
                        }
                    }
                }

                Err(error)
            }
        }
    }

    async fn stop(runtime: &mut Runtime, deadline: Duration) -> Result<(), AppError> {
        runtime.shutdown_token.cancel();
        runtime.bound_addr = None;
        if let Some(mut handle) = runtime.listener_handle.take() {
            match tokio::time::timeout(deadline, &mut handle).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    return Err(AppError::configuration(format!(
                        "MOM HTTP listener task failed: {error}"
                    )))
                }
                Err(_) => {
                    handle.abort();

                    if let Err(error) = handle.await {
                        if !error.is_cancelled() {
                            record(LogType::Http, LogStatus::Error, "http_listener_task_failed");
                        }
                    }

                    return Err(AppError::configuration(
                        "timed out waiting for MOM HTTP shutdown",
                    ));
                }
            }
        }

        Ok(())
    }

    pub async fn shutdown(&self, deadline: Duration) -> Result<(), AppError> {
        let operation = operation(LogType::Http, "http_shutdown");
        let result = async {
            self.shutdown_token.cancel();
            let until = tokio::time::Instant::now() + deadline;
            let mut runtime = tokio::time::timeout_at(until, self.runtime.lock())
                .await
                .map_err(|_| AppError::configuration("timed out waiting for MOM HTTP shutdown"))?;
            Self::stop(
                &mut runtime,
                until.saturating_duration_since(tokio::time::Instant::now()),
            )
            .await
        }
        .await;
        operation.finish(&result);
        result
    }
}

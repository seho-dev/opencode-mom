pub(crate) use mom_core::accepted_work;
pub use mom_core::agents;
pub use mom_core::agents_md;
pub use mom_core::behavior;
mod commands;
pub use mom_core::custom_commands;
pub use mom_core::document;
pub(crate) use mom_core::http_server;
mod island;
pub(crate) use mom_core::logging;
pub use mom_core::mcp;
pub(crate) use mom_core::mcp_proxy;
pub use mom_core::models;
mod notifications;
pub use mom_core::paths;
pub mod power;
pub use mom_core::projection;
pub use mom_core::providers;
pub use mom_core::skills;
mod tray;

pub use mom_core::{error, jsonc};

use tauri::{Emitter, Manager};

pub fn run() {
    let island_notifications = std::sync::Arc::new(std::sync::Mutex::new(None));
    let setup_notifications = island_notifications.clone();
    let notification_owner = std::sync::Arc::new(std::sync::Mutex::new(None));
    let setup_notification_owner = notification_owner.clone();
    // 0: running, 1: shutting down, 2: ready to exit.
    let exit_flag = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
    let builder = tauri::Builder::default();
    let builder = builder.on_window_event(|window, event| {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        tray::on_window_event(window, event);
        island::on_window_event(window, event);
    });
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    let builder = builder.plugin(tauri_plugin_autostart::Builder::new().build());
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let builder = builder.plugin(tauri_plugin_notification::init());
    builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Err(error) = tray::open_main(app, None) {
                eprintln!("failed to restore main window: {error}");
            }
        }))
        .setup(move |app| {
            let paths = paths::ConfigPaths::from_environment()?;
            let logging = logging::LoggingService::new(&paths);
            logging.install();
            app.manage(logging.clone());
            mom_core::opencode::target::initialize(&paths)?;
            if let Ok(directory) = app.path().app_cache_dir() {
                let _ = std::fs::create_dir_all(&directory);
                mom_core::opencode::token_usage::initialize_usage_cache(directory);
            }
            let proxy = std::sync::Arc::new(mcp_proxy::ProxyService::new(&paths).unwrap_or_else(
                |error| {
                    eprintln!("warning: MCP proxy initialization failed; disabling proxy: {error}");
                    mcp_proxy::ProxyService::new_disabled(&paths)
                },
            ));
            app.manage(proxy.clone());
            app.manage(power::PowerService::new(paths.app_config_dir())?);
            app.manage(paths.clone());
            let target_app = app.handle().clone();
            let preferences_app = app.handle().clone();
            let preferences_paths = paths.clone();
            setup_http(app, &paths, &proxy);
            let management = tauri::async_runtime::block_on(mom_http::listener::Listener::bind_with_hooks(
                18766,
                paths.clone(),
                Some(if cfg!(dev) {
                    "http://localhost:1420"
                } else if cfg!(target_os = "windows") {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }),
                accepted_work::global().clone(),
                mom_http::server::OwnerHooks {
                    proxy: Some(proxy),
                    http: app.state::<http_server::HttpServerState>().inner().as_ref().ok().cloned(),
                    logging: Some(logging),
                    target_setter: Some(std::sync::Arc::new(move |url, password| {
                        commands::opencode::set_service_target(&target_app, url, password)
                    })),
                    preferences_saver: Some(std::sync::Arc::new(move |preferences| {
                        commands::app::save_preferences_owned(&preferences_app, &preferences_paths, preferences)
                    })),
                    desktop_operation: Some(std::sync::Arc::new({
                        let app = app.handle().clone();
                        move |operation, body| Box::pin(desktop_operation(app.clone(), operation, body))
                    })),
                    group_switched: Some(std::sync::Arc::new({
                        let app = app.handle().clone();
                        move || {
                            if app.emit_to("main", "tray:config-changed", ()).is_err() {
                                logging::record(
                                    logging::LogType::Group,
                                    logging::LogStatus::Error,
                                    "group_switch_committed_notify_failed",
                                );
                            }
                        }
                    })),
                    auth_mode: mom_http::server::AuthMode::Native,
                },
            ))?;
            app.manage(tokio::sync::Mutex::new(management));
            *setup_notification_owner
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = Some(app.handle().clone());
            notifications::setup(
                app.handle(),
                &paths,
                std::sync::Arc::downgrade(&setup_notification_owner),
            );
            *setup_notifications
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = Some(app.handle().clone());
            island::setup(
                app.handle(),
                &paths,
                std::sync::Arc::downgrade(&setup_notifications),
            );
            #[cfg(unix)]
            {
                use tokio::signal::unix::{signal, SignalKind};
                let (mut interrupt, mut terminate) = tauri::async_runtime::block_on(async {
                    Ok::<_, std::io::Error>((
                        signal(SignalKind::interrupt())?,
                        signal(SignalKind::terminate())?,
                    ))
                })?;
                let handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::select! {
                        _ = interrupt.recv() => {},
                        _ = terminate.recv() => {},
                    }
                    handle.exit(0);
                });
            }
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            tray::setup(app)?;
            #[cfg(feature = "publication-test")]
            if std::env::var_os("MOM_PUBLICATION_TEST_STAGE").is_some() {
                #[cfg(unix)]
                if let Some(script) = std::env::var_os("MOM_PUBLICATION_TEST_PEER") {
                    let mut command = tokio::process::Command::new("/bin/sh");
                    command.arg(script);
                    let permit = app.state::<std::sync::Arc<mcp_proxy::ProxyService>>()
                        .budget()
                        .try_acquire()
                        .map_err(|_| "test process budget unavailable")?;
                    let owner = tauri::async_runtime::block_on(async move {
                        mcp_proxy::process::ProcessOwner::spawn(
                            command,
                            permit,
                            mcp_proxy::process::ProcessConfig::default(),
                        )
                    })?;
                    app.manage(owner);
                }
                tauri::async_runtime::spawn(commands::publication_test(paths));
            }
            logging::record(
                logging::LogType::App,
                logging::LogStatus::Success,
                "app.started",
            );

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            management_bootstrap,
            commands::open_notification_settings,
            commands::open_logs_directory,
            commands::app::pick_project_folder,
            commands::open_project_page,
            commands::get_lid_protection,
            commands::set_lid_protection,
            tray::open_main_window,
            tray::hide_tray_window,
            tray::quit_app,
            commands::get_autostart,
            commands::set_autostart,
        ])
        .build(tauri::generate_context!())
        .expect("failed to run omo-switch Tauri shell")
        .run(move |app, event| match event {
            tauri::RunEvent::ExitRequested { api, code, .. } => {
                if exit_flag.load(std::sync::atomic::Ordering::SeqCst) != 2 {
                    api.prevent_exit();
                }

                if exit_flag
                    .compare_exchange(
                        0,
                        1,
                        std::sync::atomic::Ordering::SeqCst,
                        std::sync::atomic::Ordering::SeqCst,
                    )
                    .is_ok()
                {
                    accepted_work::global().close();
                    #[cfg(feature = "publication-test")]
                    if std::env::var_os("MOM_PUBLICATION_TEST_STAGE").is_some() {
                        let rejected = accepted_work::global().accept().is_err();
                        eprintln!("MOM_PUBLICATION_TEST_ADMISSION_CLOSED={rejected}");
                    }
                    if let Some(Ok(http)) = app
                        .try_state::<http_server::HttpServerState>()
                        .map(|state| state.inner().clone())
                    {
                        http.close_admission();
                    }
                    let app_handle = app.clone();
                    let exit_code = code.unwrap_or(0);
                    let proxy = app
                        .try_state::<std::sync::Arc<mcp_proxy::ProxyService>>()
                        .map(|proxy| proxy.inner().clone());
                    let exit_flag = exit_flag.clone();
                    tauri::async_runtime::spawn(async move {
                        let work = accepted_work::global();
                        let deadline =
                            tokio::time::Instant::now() + std::time::Duration::from_secs(8);
                        let http_cleanup = proxy.as_ref().map(|proxy| {
                            let proxy = proxy.clone();
                            let app = app_handle.clone();
                            tauri::async_runtime::spawn(async move {
                                shutdown_http(
                                    &app,
                                    &proxy,
                                    deadline.saturating_duration_since(tokio::time::Instant::now()),
                                )
                                .await;
                            })
                        });
                        if tokio::time::timeout_at(deadline, work.join())
                            .await
                            .is_err()
                        {
                            eprintln!(
                                "warning: shutdown_incomplete: {} accepted workers remain; tracked mutation dispositions [not_dispatched, not_applied, applied, partial, unknown]: {:?}",
                                work.active(), work.dispositions()
                            );
                            work.join().await;
                            eprintln!(
                                "warning: accepted workers drained after shutdown deadline; tracked mutation dispositions [not_dispatched, not_applied, applied, partial, unknown]: {:?}",
                                work.dispositions()
                            );
                        }
                        let counts = work.dispositions();
                        if !matches!(tauri::async_runtime::spawn_blocking(mom_core::opencode::token_usage::join_usage_workers).await, Ok(Ok(()))) {
                            eprintln!("warning: token usage worker cleanup failed");
                        }
                        if let Some(management) = app_handle.try_state::<tokio::sync::Mutex<mom_http::listener::Listener>>() {
                            if management.lock().await.shutdown().await.is_err() {
                                eprintln!("warning: shutdown_incomplete: management listener cleanup failed");
                            }
                        }
                        if counts[3] != 0 || counts[4] != 0 {
                            eprintln!(
                                "warning: accepted mutation outcomes require inspection; dispositions [not_dispatched, not_applied, applied, partial, unknown]: {counts:?}"
                            );
                        }
                        if let Some(service) =
                            app_handle.try_state::<notifications::NotificationService>()
                        {
                            service.shutdown();
                        }
                        if let Some(cleanup) = http_cleanup {
                            if cleanup.await.is_err() {
                                eprintln!("warning: shutdown_incomplete: HTTP cleanup task failed");
                            }
                        }
                        if let Some(proxy) = proxy {
                            if tokio::time::timeout_at(deadline, proxy.join_cleanup())
                                .await
                                .is_err()
                            {
                                eprintln!(
                                    "warning: shutdown_incomplete: MCP cleanup is still running"
                                );
                                proxy.join_cleanup().await;
                            }
                            if proxy.cleanup_failed() {
                                eprintln!("warning: shutdown_incomplete: MCP cleanup failed; recovery may be required");
                            }
                        }
                        let native_app = app_handle.clone();
                        let native_timeout =
                            deadline.saturating_duration_since(tokio::time::Instant::now());
                        if tauri::async_runtime::spawn_blocking(move || {
                            if let Some(service) = native_app.try_state::<power::PowerService>() {
                                    service.shutdown_with_timeout(native_timeout);
                                    service.join_shutdown();
                            }
                        })
                        .await
                        .is_err()
                        {
                            eprintln!("warning: shutdown_incomplete: power cleanup task failed");
                        }
                        logging::record(
                            logging::LogType::App,
                            logging::LogStatus::Success,
                            "app.stopped",
                        );
                        let logging_app = app_handle.clone();
                        let logging_timeout =
                            deadline.saturating_duration_since(tokio::time::Instant::now());
                        if tauri::async_runtime::spawn_blocking(move || {
                            if let Some(service) = logging_app.try_state::<std::sync::Arc<logging::LoggingService>>() {
                                if service.shutdown(logging_timeout).is_err() {
                                    eprintln!("warning: logging cleanup exceeded shutdown report deadline or failed; waiting for worker");
                                }
                                return service.join_shutdown();
                            }
                            Ok(())
                        })
                        .await
                        .map_or(true, |result| result.is_err())
                        {
                            eprintln!("warning: shutdown_incomplete: logging cleanup task failed");
                        }
                        exit_flag.store(2, std::sync::atomic::Ordering::SeqCst);
                        app_handle.exit(exit_code);
                    });
                }
            }
            tauri::RunEvent::Exit => {
                if let Some(service) = app.try_state::<notifications::NotificationService>() {
                    service.shutdown();
                }
                notification_owner
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .take();
                if let Some(service) = app.try_state::<island::IslandService>() {
                    service.shutdown();
                }
                island_notifications
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .take();
            }
            _ => {}
        });
}

async fn desktop_operation(
    app: tauri::AppHandle,
    operation: String,
    body: serde_json::Value,
) -> Result<serde_json::Value, error::AppError> {
    use error::{AppError, MutationDisposition};
    use serde::de::DeserializeOwned;

    fn parse<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, AppError> {
        serde_json::from_value(value).map_err(|_| {
            AppError::validation("Invalid desktop request")
                .with_outcome(MutationDisposition::NotDispatched)
        })
    }
    fn value<T: serde::Serialize>(result: T) -> Result<serde_json::Value, AppError> {
        serde_json::to_value(result)
            .map_err(|_| AppError::configuration("Desktop response unavailable"))
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Empty {}
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Settings {
        settings: models::NotificationSettings,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Enabled {
        enabled: bool,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct View {
        view: island::IslandView,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Session {
        session_id: String,
        expected_connection_generation: u64,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Send {
        session_id: String,
        text: String,
        message_id: String,
        expected_connection_generation: u64,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Permission {
        session_id: String,
        request_id: String,
        decision: String,
        expected_connection_generation: u64,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Question {
        session_id: String,
        form_id: String,
        answer: serde_json::Map<String, serde_json::Value>,
        expected_connection_generation: u64,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Cancel {
        session_id: String,
        form_id: String,
        expected_connection_generation: u64,
    }

    let tracked = match operation.as_str() {
        "island/enable" => Some("island_enabled_set"),
        "island/refresh" => Some("island_refresh"),
        "island/view" => Some("island_view_set"),
        "island/send" => Some("island_send"),
        "island/reply-permission" => Some("island_permission_reply"),
        "island/reply-question" => Some("island_question_reply"),
        "island/cancel-question" => Some("island_question_cancel"),
        "island/interrupt" => Some("island_interrupt"),
        _ => None,
    }
    .map(|event| logging::operation(logging::LogType::Island, event));
    let result = async {
        match operation.as_str() {
            "notifications/settings" => {
                let _: Empty = parse(body)?;
                value(app.state::<notifications::NotificationService>().settings())
            }
            "notifications/set-settings" => {
                let Settings { settings } = parse(body)?;
                let paths = app.state::<paths::ConfigPaths>().inner().clone();
                value(
                    tokio::task::spawn_blocking(move || {
                        app.state::<notifications::NotificationService>()
                            .set_settings(&paths, settings)
                    })
                    .await
                    .map_err(|_| {
                        AppError::configuration("Notification settings worker unavailable")
                            .with_outcome(MutationDisposition::Unknown)
                    })??,
                )
            }
            "notifications/permission" => {
                let _: Empty = parse(body)?;
                value(notifications::permission::get(&app).await?)
            }
            "notifications/request-permission" => {
                let _: Empty = parse(body)?;
                value(notifications::permission::request(&app).await?)
            }
            "island/state" => {
                let _: Empty = parse(body)?;
                value(app.state::<island::IslandService>().state())
            }
            "island/enable" => {
                let Enabled { enabled } = parse(body)?;
                let paths = app.state::<paths::ConfigPaths>().inner().clone();
                value(
                    tokio::task::spawn_blocking(move || {
                        island::on_main(&app, move |app| {
                            let service = app.state::<island::IslandService>();
                            service.set_enabled(app, &paths, enabled)?;
                            Ok(service.state())
                        })
                    })
                    .await
                    .map_err(|_| {
                        AppError::configuration("Mini Island worker unavailable")
                            .with_outcome(MutationDisposition::Unknown)
                    })??,
                )
            }
            "island/refresh" => {
                let _: Empty = parse(body)?;
                let service = app.state::<island::IslandService>();
                service.refresh(&app).await?;
                value(service.state())
            }
            "island/view" => {
                let View { view } = parse(body)?;
                let receiver = tokio::task::spawn_blocking(move || {
                    let generation = app.state::<island::IslandService>().enabled_generation()?;
                    island::on_main(&app, move |app| {
                        app.state::<island::IslandService>()
                            .set_view(app, view, generation)
                    })
                })
                .await
                .map_err(|_| AppError::configuration("Mini Island view worker unavailable"))??;
                receiver.await.map_err(|_| {
                    AppError::configuration("Mini Island native transition closed")
                })??;
                value(())
            }
            "island/messages" => {
                let Session {
                    session_id,
                    expected_connection_generation,
                } = parse(body)?;
                value(
                    app.state::<island::IslandService>()
                        .messages(session_id, expected_connection_generation)
                        .await?,
                )
            }
            "island/send" => {
                let Send {
                    session_id,
                    text,
                    message_id,
                    expected_connection_generation,
                } = parse(body)?;
                app.state::<island::IslandService>()
                    .request(
                        expected_connection_generation,
                        |api| async move { api.send(&session_id, &text, &message_id).await },
                        true,
                    )
                    .await?;
                value(())
            }
            "island/reply-permission" => {
                let Permission {
                    session_id,
                    request_id,
                    decision,
                    expected_connection_generation,
                } = parse(body)?;
                app.state::<island::IslandService>()
                    .request(
                        expected_connection_generation,
                        |api| async move {
                            api.reply_permission(&session_id, &request_id, &decision)
                                .await
                        },
                        true,
                    )
                    .await?;
                value(())
            }
            "island/reply-question" => {
                let Question {
                    session_id,
                    form_id,
                    answer,
                    expected_connection_generation,
                } = parse(body)?;
                app.state::<island::IslandService>()
                .request(
                    expected_connection_generation,
                    |api| async move { api.reply_question(&session_id, &form_id, answer).await },
                    true,
                )
                .await?;
                value(())
            }
            "island/cancel-question" => {
                let Cancel {
                    session_id,
                    form_id,
                    expected_connection_generation,
                } = parse(body)?;
                app.state::<island::IslandService>()
                    .request(
                        expected_connection_generation,
                        |api| async move { api.cancel_question(&session_id, &form_id).await },
                        true,
                    )
                    .await?;
                value(())
            }
            "island/interrupt" => {
                let Session {
                    session_id,
                    expected_connection_generation,
                } = parse(body)?;
                app.state::<island::IslandService>()
                    .request(
                        expected_connection_generation,
                        |api| async move { api.interrupt(&session_id).await },
                        true,
                    )
                    .await?;
                value(())
            }
            _ => Err(AppError::validation("Invalid desktop request")
                .with_outcome(MutationDisposition::NotDispatched)),
        }
    }
    .await;
    if let Some(tracked) = tracked {
        tracked.finish(&result);
    }
    result
}

#[tauri::command]
async fn management_bootstrap(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, tokio::sync::Mutex<mom_http::listener::Listener>>,
) -> Result<serde_json::Value, error::AppError> {
    let url = window
        .url()
        .map_err(|_| error::AppError::validation("Invalid native origin"))?;
    let listener = state.lock().await;
    bootstrap_session(window.label(), &url, &listener)
}

fn bootstrap_session(
    label: &str,
    url: &tauri::Url,
    listener: &mom_http::listener::Listener,
) -> Result<serde_json::Value, error::AppError> {
    if !matches!(label, "main" | "tray" | "island") {
        return Err(error::AppError::validation("Unsupported native window"));
    }
    let is_native =
        (url.scheme() == "tauri" && url.host_str() == Some("localhost") && url.port().is_none())
            || (url.scheme() == "http"
                && url.host_str() == Some("tauri.localhost")
                && url.port().is_none());
    #[cfg(dev)]
    let is_native = is_native
        || (url.scheme() == "http"
            && url.host_str() == Some("localhost")
            && url.port() == Some(1420));
    if !is_native || !url.username().is_empty() || url.password().is_some() {
        return Err(error::AppError::validation("Invalid native origin"));
    }
    let token = listener
        .bootstrap_token(label)
        .ok_or_else(|| error::AppError::configuration("Management session unavailable"))?;
    Ok(serde_json::json!({"endpoint":format!("http://{}", listener.address),"token":token}))
}

#[cfg(feature = "native-safety-test")]
#[doc(hidden)]
pub mod native_safety_test {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    pub fn bootstrap(
        label: &str,
        url: &str,
        listener: &mom_http::listener::Listener,
    ) -> Result<serde_json::Value, crate::error::AppError> {
        let url = url
            .parse()
            .map_err(|_| crate::error::AppError::validation("Invalid native origin"))?;
        crate::bootstrap_session(label, &url, listener)
    }

    pub struct Owner {
        runtime: Arc<mom_core::opencode::target::TargetRuntime>,
        power: crate::power::PowerService,
        island: crate::island::IslandService,
        notifications: crate::notifications::NotificationService,
    }

    impl Owner {
        pub fn new(root: &Path, target_path: PathBuf) -> Result<Self, crate::error::AppError> {
            let island = crate::island::IslandService::default();
            island.enable_for_safety_test();
            Ok(Self {
                runtime: mom_core::opencode::target::TargetRuntime::new(
                    target_path,
                    root.join("service.json"),
                    root.to_owned(),
                ),
                power: crate::power::PowerService::for_safety_test(root.to_owned())?,
                island,
                notifications: crate::notifications::NotificationService::for_safety_test(),
            })
        }

        pub fn set_preparing(&self, preparing: bool) {
            self.power.set_preparing_for_safety_test(preparing);
        }

        pub fn generations(&self) -> (u64, u64, u64) {
            (
                self.power.target_generation_for_safety_test(),
                self.island.generation_for_safety_test(),
                self.notifications.generation_for_safety_test(),
            )
        }

        pub fn snapshot(
            &self,
        ) -> Result<mom_core::opencode::target::Snapshot, crate::error::AppError> {
            self.runtime.snapshot()
        }

        pub fn set_target(
            &self,
            url: &str,
            finish: impl FnOnce(Option<u64>),
        ) -> Result<mom_core::opencode::target::OpenCodeServiceStatus, crate::error::AppError>
        {
            crate::commands::opencode::set_service_target_owned(
                &self.runtime,
                &self.power,
                &self.island,
                &self.notifications,
                Some(url.to_owned()),
                None,
                finish,
            )
        }
    }

    impl Drop for Owner {
        fn drop(&mut self) {
            self.power.shutdown();
            self.power.join_shutdown();
        }
    }
}

fn setup_http<R: tauri::Runtime>(
    app: &tauri::App<R>,
    paths: &paths::ConfigPaths,
    proxy: &mcp_proxy::ProxyService,
) {
    let http: http_server::HttpServerState = http_server::HttpServer::new(
        paths,
        axum::Router::new().merge(mcp_proxy::router(proxy.clone())),
    )
    .map(std::sync::Arc::new);
    app.manage(http.clone());

    match http {
        Ok(http) => {
            tauri::async_runtime::spawn(async move {
                if let Err(error) = http.start().await {
                    eprintln!("warning: failed to start MOM HTTP service: {error}");
                }
            });
        }
        Err(error) => {
            eprintln!(
                "warning: MOM HTTP service initialization failed; disabling HTTP service: {error}"
            );
        }
    }
}

async fn shutdown_http<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    proxy: &mcp_proxy::ProxyService,
    deadline: std::time::Duration,
) {
    let (http_result, proxy_result) = tokio::join!(
        async {
            if let Some(http) = app.try_state::<http_server::HttpServerState>() {
                if let Ok(http) = http.inner().as_ref() {
                    http.shutdown(deadline).await
                } else {
                    Ok(())
                }
            } else {
                Ok(())
            }
        },
        proxy.shutdown(deadline),
    );

    for error in [http_result, proxy_result]
        .into_iter()
        .filter_map(Result::err)
    {
        eprintln!("warning: failed to cleanly shut down MOM HTTP service: {error}");
    }
}

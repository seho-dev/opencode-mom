use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use crate::boundary::Boundary;
use crate::sessions::Sessions;
mod agents;
mod app;
mod catalog;
mod desktop;
mod proxy;
#[cfg(feature = "embedded-spa")]
mod spa;

mod diagnostics;
mod groups;
mod logging;
mod opencode;
mod plugins;
mod projects;
mod providers;
mod resources;
mod slim_presets;

pub type TargetSetter = Arc<
    dyn Fn(
            Option<String>,
            Option<String>,
        )
            -> Result<mom_core::opencode::target::OpenCodeServiceStatus, mom_core::error::AppError>
        + Send
        + Sync,
>;

/// Native listeners require Bearer tokens. CLI Web listeners enforce a same-origin request boundary.
#[derive(Default)]
pub enum AuthMode {
    #[default]
    Native,
    Browser,
}

pub struct OwnerHooks {
    pub proxy: Option<Arc<mom_core::mcp_proxy::ProxyService>>,
    pub http: Option<Arc<mom_core::http_server::HttpServer>>,
    pub logging: Option<Arc<mom_core::logging::LoggingService>>,
    pub target_setter: Option<TargetSetter>,
    pub preferences_saver: Option<PreferencesSaver>,
    pub desktop_operation: Option<DesktopOperation>,
    pub group_switched: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Request policy for this listener. Defaults to `AuthMode::Native`.
    pub auth_mode: AuthMode,
}

impl Default for OwnerHooks {
    fn default() -> Self {
        Self {
            proxy: None,
            http: None,
            logging: None,
            target_setter: None,
            preferences_saver: None,
            desktop_operation: None,
            group_switched: None,
            auth_mode: AuthMode::Native,
        }
    }
}

pub type PreferencesSaver = Arc<
    dyn Fn(mom_core::models::AppPreferences) -> Result<(), mom_core::error::AppError> + Send + Sync,
>;

pub type DesktopOperation = Arc<
    dyn Fn(
            String,
            serde_json::Value,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<serde_json::Value, mom_core::error::AppError>,
                    > + Send,
            >,
        > + Send
        + Sync,
>;

impl OwnerHooks {
    /// CLI `web` mode with standard portable hooks.
    pub fn for_browser(paths: mom_core::paths::ConfigPaths) -> Self {
        Self {
            auth_mode: AuthMode::Browser,
            ..Self::portable_hooks(paths)
        }
    }

    /// Native/GUI mode with no platform hooks installed.
    pub fn for_native() -> Self {
        Self::default()
    }

    pub(crate) fn portable_hooks(paths: mom_core::paths::ConfigPaths) -> Self {
        Self {
            target_setter: Some(Arc::new(|url, password| {
                mom_core::opencode::transport::set_target(
                    url,
                    password,
                    || Ok(()),
                    |()| (),
                    |()| (),
                )
            })),
            preferences_saver: Some(Arc::new(move |preferences| {
                let _write = mom_core::models::config_write_lock();
                let mut config = mom_core::models::load_config(&paths.config_file())?;
                config.state.preferences = preferences;
                mom_core::models::save_config(&paths.config_file(), &config)
            })),
            ..Self::default()
        }
    }
}

pub struct Management {
    hooks: OwnerHooks,
    preferences_transition: Arc<tokio::sync::Mutex<()>>,
    pub sessions: Sessions,
    boundary: Boundary,
    paths: Option<mom_core::paths::ConfigPaths>,
    pub work: Arc<mom_core::accepted_work::AcceptedWork>,
}

impl Management {
    pub fn with_hooks(
        port: u16,
        gui_origin: Option<&str>,
        paths: mom_core::paths::ConfigPaths,
        work: Arc<mom_core::accepted_work::AcceptedWork>,
        hooks: OwnerHooks,
    ) -> Option<Arc<Self>> {
        let sessions = Sessions::default();
        if matches!(hooks.auth_mode, AuthMode::Browser) {
            sessions.close();
        }
        Some(Arc::new(Self {
            preferences_transition: Arc::new(tokio::sync::Mutex::new(())),
            hooks,
            sessions,
            boundary: Boundary::new(port, gui_origin)?,
            paths: Some(paths),
            work,
        }))
    }
}

/// Build the full management router from a state handle. Kept outside
/// `impl Management` so state definition and route assembly stay separate:
/// handlers consume `Arc<Management>` one-way, `Management` never builds
/// routing.
pub fn router(state: Arc<Management>) -> Router {
    Router::new()
        .merge(providers::router())
        .merge(agents::router())
        .merge(app::router())
        .merge(catalog::router())
        .merge(desktop::router())
        .merge(proxy::router())
        .merge(groups::router())
        .merge(resources::router())
        .merge(opencode::router())
        .merge(plugins::router())
        .merge(slim_presets::router())
        .merge(diagnostics::router())
        .merge(logging::router())
        .merge(projects::router())
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(4096))
        .layer(middleware::from_fn_with_state(state.clone(), boundary))
        .with_state(state)
}

async fn fallback(request: Request) -> Response {
    #[cfg(feature = "embedded-spa")]
    if let Some(response) = spa::serve(&request) {
        return response;
    }
    let _ = request;
    failure(StatusCode::NOT_FOUND, "not_found", "API route not found")
}

fn failure(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({"ok":false,"error":{"code":code,"message":message}})),
    )
        .into_response()
}

fn unsupported_mutation(message: &str) -> Response {
    (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"ok":false,"error":{"code":"unsupported_capability","message":message},"outcome":{"disposition":"not_dispatched"}}))).into_response()
}

fn core_failure(error: mom_core::error::AppError) -> Response {
    use mom_core::error::ErrorCode;
    let (status, code, message) = match error.code {
        ErrorCode::NotFound => (StatusCode::NOT_FOUND, "not_found", "Resource not found"),
        ErrorCode::ReferencesBlocked => (
            StatusCode::CONFLICT,
            "references_blocked",
            "Resource is referenced",
        ),
        ErrorCode::ValidationFailed => (
            StatusCode::BAD_REQUEST,
            "validation_failed",
            "Configuration validation failed",
        ),
        ErrorCode::Busy => (StatusCode::CONFLICT, "busy", "Operation is busy"),
        ErrorCode::ServiceUnavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
            "Management admission unavailable",
        ),
        ErrorCode::ConfigurationFailed => (
            StatusCode::INTERNAL_SERVER_ERROR,
            "configuration_failed",
            "Configuration unavailable",
        ),
    };
    let mut error_obj = json!({"code": code, "message": message});
    if error.code == ErrorCode::ReferencesBlocked {
        error_obj["hint"] = json!("remove_references");
    }
    if let Some(ref public_detail) = error.public_detail {
        error_obj["detail"] = json!(public_detail.as_token().as_ref());
    }
    let mut body = json!({"ok": false, "error": error_obj});
    if let Some(outcome) = error.outcome {
        body["outcome"] = serde_json::to_value(outcome).expect("serializable mutation outcome");
    }
    (status, Json(body)).into_response()
}

fn bearer(request: &Request) -> Option<&str> {
    let headers = request.headers();
    if headers.get_all(header::AUTHORIZATION).iter().count() != 1 {
        return None;
    }
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

/// POST routes that are reads, not mutations. Centralized so the boundary
/// middleware and any future caller share one classification and mutations
/// never accidentally inherit read semantics (or vice versa).
const READ_STYLE_POST_ROUTES: &[&str] = &[
    "/api/v1/models/editor",
    "/api/v1/models/section",
    "/api/v1/plugins/removal-preview",
    "/api/v1/logging/query",
    "/api/v1/opencode/usage/snapshot",
    "/api/v1/proxy/servers/import",
    "/api/v1/notifications/settings",
    "/api/v1/notifications/permission",
    "/api/v1/island/state",
    "/api/v1/island/refresh",
    "/api/v1/island/messages",
];

/// Classify a request as a mutation for outcome-reporting purposes. Mutations
/// are non-read HTTP methods under `/api/v1/` that are not in the read-style
/// POST allowlist and not a `*/section` sub-resource read.
fn is_mutation(path: &str, method: &Method) -> bool {
    if !path.starts_with("/api/v1/") {
        return false;
    }
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return false;
    }
    if READ_STYLE_POST_ROUTES.contains(&path) {
        return false;
    }
    if path.ends_with("/section") {
        return false;
    }
    true
}

async fn boundary(State(owner): State<Arc<Management>>, request: Request, next: Next) -> Response {
    let mutation = is_mutation(request.uri().path(), request.method());
    let origin = request.headers().get(header::ORIGIN).cloned();
    let cors = matches!(owner.hooks.auth_mode, AuthMode::Native)
        && owner.boundary.valid_host(request.headers())
        && owner.boundary.valid_origin(request.headers(), true);
    let mut response = authorize(&owner, request, next, mutation).await;
    let headers = response.headers_mut();
    if cors {
        if let Some(origin) = origin {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
            headers.insert(header::VARY, HeaderValue::from_static("Origin"));
        }
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

fn boundary_failure(status: StatusCode, code: &str, message: &str, mutation: bool) -> Response {
    if mutation {
        (status, Json(json!({"ok":false,"error":{"code":code,"message":message},"outcome":{"disposition":"not_dispatched"}}))).into_response()
    } else {
        failure(status, code, message)
    }
}

async fn authorize(owner: &Management, request: Request, next: Next, mutation: bool) -> Response {
    if !owner.boundary.valid_host(request.headers()) {
        return boundary_failure(
            StatusCode::BAD_REQUEST,
            "validation_failed",
            "Invalid management authority",
            mutation,
        );
    }
    if !owner.boundary.valid_origin(request.headers(), false) {
        return boundary_failure(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Management origin rejected",
            mutation,
        );
    }
    if request.method() == Method::OPTIONS {
        if !request.uri().path().starts_with("/api/v1/") {
            return failure(StatusCode::NOT_FOUND, "not_found", "API route not found");
        }
        let headers = request.headers();
        let method = headers
            .get(header::ACCESS_CONTROL_REQUEST_METHOD)
            .and_then(|value| value.to_str().ok());
        let valid_headers = headers
            .get_all(header::ACCESS_CONTROL_REQUEST_HEADERS)
            .iter()
            .count()
            <= 1
            && headers
                .get(header::ACCESS_CONTROL_REQUEST_HEADERS)
                .is_none_or(|value| {
                    value.to_str().is_ok_and(|value| {
                        value.split(',').all(|name| {
                            matches!(
                                name.trim().to_ascii_lowercase().as_str(),
                                "authorization" | "content-type"
                            )
                        })
                    })
                });
        if matches!(owner.hooks.auth_mode, AuthMode::Browser)
            || !owner.boundary.valid_origin(headers, true)
            || headers
                .get_all(header::ACCESS_CONTROL_REQUEST_METHOD)
                .iter()
                .count()
                != 1
            || !matches!(
                method,
                Some("GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE")
            )
            || !valid_headers
        {
            return failure(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Management preflight rejected",
            );
        }
        let mut response = StatusCode::NO_CONTENT.into_response();
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, HEAD, POST, PUT, PATCH, DELETE"),
        );
        response.headers_mut().insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Authorization, Content-Type"),
        );
        return response;
    }
    if !request.uri().path().starts_with("/api/")
        && matches!(*request.method(), Method::GET | Method::HEAD)
    {
        return next.run(request).await;
    }
    match owner.hooks.auth_mode {
        AuthMode::Browser
            if !owner
                .boundary
                .valid_browser_request(request.headers(), request.method()) =>
        {
            return boundary_failure(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Local browser request rejected",
                mutation,
            );
        }
        AuthMode::Native
            if !bearer(&request).is_some_and(|token| owner.sessions.authenticate_bearer(token)) =>
        {
            return boundary_failure(
                StatusCode::UNAUTHORIZED,
                "unauthenticated",
                "Management authentication required",
                mutation,
            );
        }
        _ => {}
    }
    if !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) && (request
        .headers()
        .get_all(header::CONTENT_TYPE)
        .iter()
        .count()
        != 1
        || request
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            != Some("application/json"))
    {
        return boundary_failure(
            StatusCode::BAD_REQUEST,
            "validation_failed",
            "JSON content type required",
            mutation,
        );
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn browser_http_reads_require_the_local_boundary() {
        let home = tempfile::tempdir().unwrap();
        let paths = mom_core::paths::ConfigPaths::for_home(home.path());
        let config_file = paths.config_file();
        let mut listener = crate::listener::Listener::bind(0, paths).await.unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let origin = format!("http://{}", listener.address);
        let url = format!("{origin}/api/v1/capabilities");
        let preflight = client
            .request(reqwest::Method::OPTIONS, &url)
            .header("origin", &origin)
            .header("access-control-request-method", "GET")
            .header("access-control-request-headers", "x-mom-local")
            .send()
            .await
            .unwrap();
        assert_eq!(preflight.status(), 403);
        assert!(!preflight
            .headers()
            .contains_key("access-control-allow-origin"));
        assert_eq!(client.get(&url).send().await.unwrap().status(), 403);

        let local_get = |url: &str| {
            client
                .get(url.to_owned())
                .header("x-mom-local", "1")
                .header("sec-fetch-site", "same-origin")
        };

        let groups = local_get(&format!("{origin}/api/v1/groups"))
            .send()
            .await
            .unwrap();
        assert_eq!(groups.status(), 200);
        assert_eq!(groups.headers()["cache-control"], "no-store");
        let groups_body: serde_json::Value = groups.json().await.unwrap();
        assert_eq!(groups_body["data"], json!([]));
        let current: serde_json::Value = local_get(&format!("{origin}/api/v1/groups/current"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(current["data"], serde_json::Value::Null);
        assert!(
            !config_file.exists(),
            "read-only HTTP must not create config"
        );
        std::fs::create_dir_all(config_file.parent().unwrap()).unwrap();
        std::fs::write(&config_file, "not-json-secret-canary").unwrap();
        let invalid = local_get(&format!("{origin}/api/v1/groups"))
            .send()
            .await
            .unwrap();
        assert_eq!(invalid.status(), 400);
        assert!(!invalid.text().await.unwrap().contains("secret-canary"));
        assert_eq!(
            std::fs::read_to_string(&config_file).unwrap(),
            "not-json-secret-canary"
        );
        assert_eq!(
            local_get(&url)
                .header("origin", "https://evil.example")
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
        assert_eq!(
            local_get(&url)
                .header("host", "evil.example")
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
        listener.shutdown().await.unwrap();
        assert_eq!(listener.owner.work.active(), 0);
    }

    // ── R-014: core_failure redaction ────────────────────────────────────────

    async fn body_json(response: Response) -> serde_json::Value {
        let (_, body) = response.into_parts();
        let bytes = axum::body::to_bytes(body, 65536).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    /// `references_blocked` raw location detail must not reach the HTTP envelope.
    #[tokio::test]
    async fn references_blocked_does_not_forward_location_detail() {
        let error = mom_core::error::AppError::references(
            "agent 'coder' is still referenced",
            "Agent at ~/.config/opencode/config.json, Group at /project/.opencode.json",
        );
        assert!(error.detail.is_some(), "detail must be set internally");
        assert!(error.public_detail.is_none());

        let body = body_json(core_failure(error)).await;
        assert_eq!(body["error"]["code"], json!("references_blocked"));
        assert_eq!(body["error"]["message"], json!("Resource is referenced"));
        assert_eq!(
            body["error"]["hint"],
            json!("remove_references"),
            "references_blocked must carry remove_references hint: {body}"
        );
        assert!(
            body["error"].get("detail").is_none(),
            "references_blocked must not emit detail: {body}"
        );
        let text = body.to_string();
        assert!(
            !text.contains("config.json"),
            "location string leaked: {text}"
        );
    }

    /// Other error codes must not carry a `hint` key.
    #[tokio::test]
    async fn hint_absent_for_non_references_codes() {
        for error in [
            mom_core::error::AppError::not_found("x"),
            mom_core::error::AppError::validation("x"),
            mom_core::error::AppError::configuration("x"),
        ] {
            let body = body_json(core_failure(error)).await;
            assert!(
                body["error"].get("hint").is_none(),
                "hint must only appear on references_blocked: {body}"
            );
        }
    }

    /// `validation_failed` carries no `detail` key.
    #[tokio::test]
    async fn validation_failed_carries_no_detail() {
        let error = mom_core::error::AppError::validation("agent id 'bad id' contains spaces");
        let body = body_json(core_failure(error)).await;
        assert_eq!(body["error"]["code"], json!("validation_failed"));
        assert!(
            body["error"].get("detail").is_none(),
            "validation_failed must carry no detail: {body}"
        );
    }

    /// `configuration_failed` without `public_detail` carries no `detail` key.
    #[tokio::test]
    async fn configuration_failed_without_public_detail_carries_no_detail() {
        let error = mom_core::error::AppError::configuration(
            "write /home/user/.config/opencode.json: permission denied",
        );
        let body = body_json(core_failure(error)).await;
        assert_eq!(body["error"]["code"], json!("configuration_failed"));
        assert!(
            body["error"].get("detail").is_none(),
            "configuration_failed without public_detail must not emit detail: {body}"
        );
        let text = body.to_string();
        assert!(
            !text.contains("permission denied"),
            "raw IO message leaked: {text}"
        );
    }

    /// `message` is always the static generic string, never the raw internal message.
    #[tokio::test]
    async fn message_is_always_static_generic() {
        let cases: &[(mom_core::error::AppError, &str)] = &[
            (
                mom_core::error::AppError::not_found("provider 'acme' not found"),
                "Resource not found",
            ),
            (
                mom_core::error::AppError::validation("id must not be empty"),
                "Configuration validation failed",
            ),
            (
                mom_core::error::AppError::configuration("parse error: unexpected token at line 7"),
                "Configuration unavailable",
            ),
            (
                mom_core::error::AppError::references(
                    "agent 'x' is still referenced",
                    "Group at /path",
                ),
                "Resource is referenced",
            ),
        ];
        for (error, expected_msg) in cases {
            let raw_message = error.message.clone();
            let body = body_json(core_failure(error.clone())).await;
            let actual = body["error"]["message"].as_str().unwrap_or("");
            assert_eq!(
                actual, *expected_msg,
                "wrong generic message for {:?}",
                error.code
            );
            assert!(
                !body.to_string().contains(&raw_message),
                "raw internal message '{}' leaked: {body}",
                raw_message
            );
        }
    }

    // ── allowlisted plugin diagnostic tokens ─────────────────────────────────

    fn plugin_error(detail_token: &str) -> mom_core::error::AppError {
        use mom_core::error::{MutationDisposition, PublicDetail};
        let mut error = mom_core::error::AppError::configuration(
            "plugin update connection failed; outcome unknown",
        );
        error.detail = Some(detail_token.to_owned());
        error.public_detail = PublicDetail::from_token(detail_token);
        error.outcome = Some(mom_core::error::MutationOutcome::new(
            MutationDisposition::Unknown,
        ));
        error
    }

    #[tokio::test]
    async fn plugin_timeout_emits_correct_token() {
        let body = body_json(core_failure(plugin_error("plugin_update_timeout"))).await;
        assert_eq!(body["error"]["detail"], json!("plugin_update_timeout"));
        assert_eq!(body["error"]["message"], json!("Configuration unavailable"));
        assert_eq!(body["outcome"]["disposition"], json!("unknown"));
    }

    #[tokio::test]
    async fn plugin_connection_emits_correct_token() {
        let body = body_json(core_failure(plugin_error("plugin_update_connection"))).await;
        assert_eq!(body["error"]["detail"], json!("plugin_update_connection"));
    }

    #[tokio::test]
    async fn plugin_verification_emits_correct_token() {
        let body = body_json(core_failure(plugin_error("plugin_update_verification"))).await;
        assert_eq!(body["error"]["detail"], json!("plugin_update_verification"));
    }

    #[tokio::test]
    async fn plugin_runtime_http_emits_correct_token_with_status() {
        for status in [400u16, 503, 500] {
            let token = format!("plugin_update_runtime_http:{status}");
            let body = body_json(core_failure(plugin_error(&token))).await;
            assert_eq!(body["error"]["detail"], json!(token), "status {status}");
        }
    }

    /// An unrecognized detail token (no `public_detail`) must not appear in the envelope.
    #[tokio::test]
    async fn unrecognized_detail_token_is_suppressed() {
        let mut error = mom_core::error::AppError::configuration("plugin update failed");
        error.detail = Some("internal_error_code_xyz".to_owned());
        // public_detail intentionally left None
        let body = body_json(core_failure(error)).await;
        assert!(
            body["error"].get("detail").is_none(),
            "unrecognized detail token must not be forwarded: {body}"
        );
    }

    /// `PublicDetail::from_token` rejects HTTP status codes outside 100–599.
    #[test]
    fn runtime_http_out_of_range_is_rejected_by_from_token() {
        use mom_core::error::PublicDetail;
        for bad in [
            "plugin_update_runtime_http:99",
            "plugin_update_runtime_http:600",
            "plugin_update_runtime_http:0",
        ] {
            assert!(
                PublicDetail::from_token(bad).is_none(),
                "out-of-range status must not parse: {bad}"
            );
        }
    }
}

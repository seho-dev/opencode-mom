use super::*;
use axum::body::Body;

include!(concat!(env!("OUT_DIR"), "/spa_assets.rs"));

pub(super) fn serve(request: &Request) -> Option<Response> {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return None;
    }
    let path = request.uri().path();
    if path.starts_with("/api/")
        || path.len() > 2048
        || path.contains(['%', '\\'])
        || path.split('/').any(|part| part == "." || part == "..")
    {
        return None;
    }
    let relative = path.strip_prefix('/')?;
    let asset = ASSETS.iter().find(|(name, _)| *name == relative);
    let (name, bytes) = match asset {
        Some(asset) => *asset,
        None if !relative.starts_with("_app/")
            && !relative.starts_with("fonts/")
            && !relative
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .contains('.')
            && request
                .headers()
                .get(header::ACCEPT)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|accept| {
                    accept
                        .split(',')
                        .any(|part| part.trim().starts_with("text/html"))
                }) =>
        {
            *ASSETS.iter().find(|(name, _)| *name == "index.html")?
        }
        None => return None,
    };
    let content_type = match name.rsplit('.').next().unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "woff2" => "font/woff2",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        _ => return None,
    };
    let body = if request.method() == Method::HEAD {
        Body::empty()
    } else {
        Body::from(bytes)
    };
    let csp = format!("default-src 'self'; script-src 'self' 'sha256-{BOOTSTRAP_HASH}'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'");
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, bytes.len())
        .header(header::CONTENT_SECURITY_POLICY, csp)
        .header(header::X_FRAME_OPTIONS, "DENY")
        .body(body)
        .ok()
}

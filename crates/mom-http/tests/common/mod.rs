//! Shared wire fixtures for the mom-http integration suites.
//!
//! Two authorization shapes exist:
//!
//! * **Browser** — the local CLI `web` listener. A request is authorized by the
//!   single `x-mom-local: 1` marker plus same-origin browser metadata. No
//!   cookie, no pairing code, no session.
//! * **Native** — the desktop listener. A request is authorized by a
//!   per-window Bearer token.

#![allow(dead_code)]

use std::path::Path;

use mom_http::listener::Listener;
use reqwest::{Client, RequestBuilder};

/// The browser-local marker a Browser-mode request must carry exactly once.
pub const LOCAL_HEADER: &str = "x-mom-local";
/// The only value [`LOCAL_HEADER`] accepts.
pub const LOCAL_VALUE: &str = "1";

/// A client that never follows redirects and never uses a system proxy.
pub fn client() -> Client {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// Mark a request as a same-origin browser request from the local CLI page.
pub fn local(request: RequestBuilder, origin: &str) -> RequestBuilder {
    request
        .header(LOCAL_HEADER, LOCAL_VALUE)
        .header("origin", origin)
}

/// The exact loopback origin a listener serves.
pub fn origin_of(listener: &Listener) -> String {
    format!("http://127.0.0.1:{}", listener.address.port())
}

/// Seed the minimal valid configuration the read routes require.
pub fn seed_config(home: &Path) {
    let config = home.join(".config/opencode-mom/config.json");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, r#"{"groups":[],"projects":[],"state":{}}"#).unwrap();
}

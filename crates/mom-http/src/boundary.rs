use axum::http::HeaderMap;

pub struct Boundary {
    authority: String,
    origin: String,
    gui_origin: Option<String>,
    /// Instance-specific cookie name: `mom-session-{port}`.
    /// Cookies are not port-isolated by browsers, so embedding the port in the
    /// name prevents one CLI instance's cookie from being sent to another
    /// instance on a different port. The scope limitation is documented:
    /// the cookie's Domain is not set (defaults to the exact host) and
    /// Path=/api/v1 restricts it to the management API prefix only.
    cookie_name: String,
}

impl Boundary {
    pub fn new(port: u16, gui_origin: Option<&str>) -> Option<Self> {
        if port == 0
            || gui_origin.is_some_and(|origin| {
                !matches!(
                    origin,
                    "tauri://localhost" | "http://tauri.localhost" | "http://localhost:1420"
                )
            })
        {
            return None;
        }
        let authority = format!("127.0.0.1:{port}");
        Some(Self {
            cookie_name: format!("mom-session-{port}"),
            origin: format!("http://{authority}"),
            authority,
            gui_origin: gui_origin.map(str::to_owned),
        })
    }

    pub fn valid_host(&self, headers: &HeaderMap) -> bool {
        headers.get_all("host").iter().count() == 1
            && headers.get("host").and_then(|value| value.to_str().ok())
                == Some(self.authority.as_str())
            && !headers.keys().any(|name| {
                name.as_str() == "forwarded" || name.as_str().starts_with("x-forwarded-")
            })
    }

    pub fn valid_origin(&self, headers: &HeaderMap, required: bool) -> bool {
        match headers.get_all("origin").iter().count() {
            0 => !required,
            1 => headers
                .get("origin")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|origin| {
                    origin == self.origin || self.gui_origin.as_deref() == Some(origin)
                }),
            _ => false,
        }
    }

    pub fn same_origin(&self, headers: &HeaderMap) -> bool {
        headers.get_all("origin").iter().count() == 1
            && headers.get("origin").and_then(|value| value.to_str().ok())
                == Some(self.origin.as_str())
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    pub fn cookie_name(&self) -> &str {
        &self.cookie_name
    }

    /// Build the `Set-Cookie` header value for a new browser session.
    /// - `HttpOnly`: JS cannot read the token.
    /// - `SameSite=Strict`: browser will not send it cross-site (defense in depth).
    /// - `Path=/api/v1`: scope to the management API; the SPA root `/` does not
    ///   receive the cookie, limiting its exposure to fewer request paths.
    /// - No `Secure`: the management listener is loopback-only HTTP; there is no
    ///   TLS context to satisfy a Secure requirement. Same-origin enforcement and
    ///   the loopback bind are the primary isolation mechanism.
    /// - No `Domain`: defaults to the exact host, preventing sub-domain sharing
    ///   (irrelevant for 127.0.0.1 but correct posture).
    /// - Cookie name is port-scoped (`mom-session-{port}`) because browsers do
    ///   not isolate cookies by port. Two CLI instances on different ports get
    ///   distinct names and cannot accidentally share sessions.
    pub fn session_cookie(&self, token: &str) -> String {
        format!(
            "{}={}; Path=/api/v1; HttpOnly; SameSite=Strict",
            self.cookie_name, token
        )
    }

    /// Expire the session cookie so the browser clears it on logout.
    pub fn expired_session_cookie(&self) -> String {
        format!(
            "{}=; Path=/api/v1; HttpOnly; SameSite=Strict; Max-Age=0",
            self.cookie_name
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authority_and_origins_are_exact_and_forwarding_never_changes_identity() {
        let boundary = Boundary::new(18766, Some("tauri://localhost")).unwrap();
        let mut headers = HeaderMap::new();
        for host in [
            "localhost:18766",
            "127.0.0.1",
            "127.0.0.1:80",
            "evil:18766",
            "user@127.0.0.1:18766",
        ] {
            headers.insert("host", host.parse().unwrap());
            assert!(!boundary.valid_host(&headers));
        }
        headers.insert("host", "127.0.0.1:18766".parse().unwrap());
        assert!(boundary.valid_host(&headers));
        headers.insert("x-forwarded-host", "127.0.0.1:18766".parse().unwrap());
        assert!(!boundary.valid_host(&headers));
        headers.remove("x-forwarded-host");
        assert!(boundary.valid_origin(&headers, false));
        assert!(!boundary.valid_origin(&headers, true));
        for origin in ["null", "https://evil.example", "http://127.0.0.1:18767"] {
            headers.insert("origin", origin.parse().unwrap());
            assert!(!boundary.valid_origin(&headers, false));
        }
        headers.insert("origin", "tauri://localhost".parse().unwrap());
        assert!(boundary.valid_origin(&headers, true));
        assert!(!boundary.same_origin(&headers));
        headers.insert("origin", boundary.origin().parse().unwrap());
        assert!(boundary.same_origin(&headers));
        headers.append("origin", boundary.origin().parse().unwrap());
        assert!(!boundary.valid_origin(&headers, false));
    }

    #[test]
    fn cookie_name_is_port_scoped() {
        let b = Boundary::new(18766, None).unwrap();
        assert_eq!(b.cookie_name(), "mom-session-18766");
        let cookie = b.session_cookie("token-value");
        assert!(cookie.starts_with("mom-session-18766=token-value;"));
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Strict"));
        assert!(cookie.contains("Path=/api/v1"));
        assert!(!cookie.contains("Secure"));
    }

    #[test]
    fn expired_cookie_has_max_age_zero() {
        let b = Boundary::new(9000, None).unwrap();
        let expired = b.expired_session_cookie();
        assert!(expired.starts_with("mom-session-9000=;"));
        assert!(expired.contains("Max-Age=0"));
    }
}

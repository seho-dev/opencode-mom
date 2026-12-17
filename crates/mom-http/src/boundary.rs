use axum::http::{header, HeaderMap, Method};

pub struct Boundary {
    authority: String,
    origin: String,
    gui_origin: Option<String>,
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

    pub(crate) fn valid_browser_request(&self, headers: &HeaderMap, method: &Method) -> bool {
        if !single_header_is(headers, "x-mom-local", "1") {
            return false;
        }
        if matches!(*method, Method::GET | Method::HEAD) && !headers.contains_key(header::ORIGIN) {
            // Browser fetches can omit Origin on same-origin reads.
            single_header_is(headers, "sec-fetch-site", "same-origin")
        } else {
            single_header_is(headers, "origin", &self.origin)
        }
    }
}

fn single_header_is(headers: &HeaderMap, name: &str, expected: &str) -> bool {
    let mut values = headers.get_all(name).iter();
    values.next().is_some_and(|value| value == expected) && values.next().is_none()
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
        headers.insert("origin", "http://127.0.0.1:18766".parse().unwrap());
        assert!(boundary.valid_origin(&headers, true));
        headers.append("origin", "http://127.0.0.1:18766".parse().unwrap());
        assert!(!boundary.valid_origin(&headers, false));
    }

    #[test]
    fn browser_reads_require_origin_or_single_same_origin_fetch_header() {
        let boundary = Boundary::new(18766, Some("tauri://localhost")).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert("sec-fetch-site", "same-origin".parse().unwrap());
        assert!(!boundary.valid_browser_request(&headers, &Method::GET));
        headers.insert("x-mom-local", "1".parse().unwrap());
        assert!(boundary.valid_browser_request(&headers, &Method::HEAD));
        assert!(!boundary.valid_browser_request(&headers, &Method::POST));
        headers.append("sec-fetch-site", "same-origin".parse().unwrap());
        assert!(!boundary.valid_browser_request(&headers, &Method::GET));
        headers.insert("origin", "tauri://localhost".parse().unwrap());
        assert!(!boundary.valid_browser_request(&headers, &Method::GET));
        headers.insert("origin", "http://127.0.0.1:18766".parse().unwrap());
        assert!(boundary.valid_browser_request(&headers, &Method::GET));
        assert!(boundary.valid_browser_request(&headers, &Method::POST));
        headers.append("x-mom-local", "1".parse().unwrap());
        assert!(!boundary.valid_browser_request(&headers, &Method::POST));
    }
}

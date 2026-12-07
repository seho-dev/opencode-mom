use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rand::RngCore;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const SESSION_IDLE: Duration = Duration::from_secs(30 * 60);
const SESSION_LIFETIME: Duration = Duration::from_secs(8 * 60 * 60);
const PAIRING_LIFETIME: Duration = Duration::from_secs(5 * 60);
const MAX_SESSIONS: usize = 32;

/// Deadlines instead of start times: expiry is `now < deadline`, so aging a
/// session never needs `Instant - Duration`, which panics when the machine has
/// been up for less than the lifetime (a fresh Windows CI runner, for example).
struct Session {
    verifier: [u8; 32],
    expires_at: Instant,
    idle_until: Instant,
}

struct Pairing {
    verifier: [u8; 32],
    expires_at: Instant,
    attempts: u8,
}

#[derive(Default)]
struct State {
    closed: bool,
    /// Bearer sessions: used by GUI WebView and CLI tooling.
    sessions: Vec<Session>,
    /// Browser-only cookie sessions: issued only via the pairing flow in the
    /// CLI `web` mode and authenticated via `x-mom-session: 1` + same-origin.
    cookie_sessions: Vec<Session>,
    // Per-window verifier slot: a new bootstrap for the same label revokes the
    // previous session so repeated WebView reloads do not accumulate entries.
    window_verifiers: HashMap<String, [u8; 32]>,
    pairing: Option<Pairing>,
    failures: Vec<Instant>,
}

#[derive(Default)]
pub struct Sessions(Mutex<State>);

fn secret<const N: usize>() -> String {
    use std::fmt::Write;
    let mut bytes = [0; N];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let mut value = String::with_capacity(N * 2);
    for byte in bytes {
        write!(&mut value, "{byte:02x}").expect("writing to String");
    }
    value
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

fn live(session: &Session, now: Instant) -> bool {
    now < session.expires_at && now < session.idle_until
}

impl Sessions {
    pub fn new_pairing(&self) -> Option<String> {
        let code = secret::<16>();
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            return None;
        }
        state.pairing = Some(Pairing {
            verifier: digest(&code),
            expires_at: Instant::now() + PAIRING_LIFETIME,
            attempts: 0,
        });
        Some(code)
    }

    /// Issue a Bearer session directly (GUI bootstrap, CLI doctor, tests).
    pub fn issue(&self) -> Option<String> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        issue_bearer(&mut state, Instant::now())
    }

    /// Exchange a pairing code for a **cookie** session. The token is stored
    /// in the cookie session pool and must be authenticated via
    /// `authenticate_cookie`. The raw token value is set in an HttpOnly cookie
    /// by the HTTP layer; it is never sent in the JSON body.
    pub fn exchange_cookie(&self, code: &str) -> Option<String> {
        let now = Instant::now();
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state
            .failures
            .retain(|time| now.duration_since(*time) < Duration::from_secs(60));
        if state.failures.len() >= 20 {
            return None;
        }
        let valid = state.pairing.as_mut().is_some_and(|pairing| {
            if pairing.attempts >= 5 || now >= pairing.expires_at {
                return false;
            }
            pairing.attempts += 1;
            code.len() == 32 && bool::from(digest(code).ct_eq(&pairing.verifier))
        });
        if !valid {
            state.failures.push(now);
            return None;
        }
        state.pairing = None;
        issue_cookie(&mut state, now)
    }

    /// Authenticate a Bearer token (GUI / CLI tooling path).
    pub fn authenticate_bearer(&self, token: &str) -> bool {
        authenticate_in(&self.0, token, |state| &mut state.sessions)
    }

    /// Authenticate a cookie session token (browser path).
    pub fn authenticate_cookie(&self, token: &str) -> bool {
        authenticate_in(&self.0, token, |state| &mut state.cookie_sessions)
    }

    /// Issue a session tied to a named native window. If the same window label
    /// already owns a live session, that session is revoked first so repeated
    /// WebView reloads do not accumulate entries toward MAX_SESSIONS.
    pub fn issue_for_window(&self, label: &str) -> Option<String> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        // Revoke the previous session for this window label if present.
        if let Some(prev) = state.window_verifiers.remove(label) {
            state
                .sessions
                .retain(|s| !bool::from(prev.ct_eq(&s.verifier)));
        }
        let token = issue_bearer(&mut state, now)?;
        state
            .window_verifiers
            .insert(label.to_owned(), digest(&token));
        Some(token)
    }

    /// Revoke a Bearer session.
    pub fn revoke_bearer(&self, token: &str) {
        if token.len() != 64 {
            return;
        }
        let verifier = digest(token);
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state
            .sessions
            .retain(|session| !bool::from(verifier.ct_eq(&session.verifier)));
        state
            .window_verifiers
            .retain(|_, v| !bool::from(verifier.ct_eq(v)));
    }

    /// Revoke a cookie session.
    pub fn revoke_cookie(&self, token: &str) {
        if token.len() != 64 {
            return;
        }
        let verifier = digest(token);
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state
            .cookie_sessions
            .retain(|session| !bool::from(verifier.ct_eq(&session.verifier)));
    }

    pub fn close(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = State {
            closed: true,
            ..State::default()
        };
    }

    /// Number of live Bearer sessions. Exposed for integration-test assertions.
    #[cfg(any(test, feature = "native-safety-test"))]
    pub fn session_count(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .len()
    }

    /// Number of live cookie sessions. Exposed for integration-test assertions.
    #[cfg(any(test, feature = "native-safety-test"))]
    pub fn cookie_session_count(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cookie_sessions
            .len()
    }
}

fn authenticate_in<F>(mutex: &Mutex<State>, token: &str, pool: F) -> bool
where
    F: FnOnce(&mut State) -> &mut Vec<Session>,
{
    if token.len() != 64 {
        return false;
    }
    let now = Instant::now();
    let verifier = digest(token);
    let mut state = mutex.lock().unwrap_or_else(|e| e.into_inner());
    let sessions = pool(&mut state);
    sessions.retain(|session| live(session, now));
    if let Some(session) = sessions
        .iter_mut()
        .find(|session| bool::from(verifier.ct_eq(&session.verifier)))
    {
        session.idle_until = now + SESSION_IDLE;
        true
    } else {
        false
    }
}

fn issue_bearer(state: &mut State, now: Instant) -> Option<String> {
    if state.closed {
        return None;
    }
    state.sessions.retain(|session| live(session, now));
    if state.sessions.len() >= MAX_SESSIONS {
        return None;
    }
    let token = secret::<32>();
    state.sessions.push(Session {
        verifier: digest(&token),
        expires_at: now + SESSION_LIFETIME,
        idle_until: now + SESSION_IDLE,
    });
    Some(token)
}

fn issue_cookie(state: &mut State, now: Instant) -> Option<String> {
    if state.closed {
        return None;
    }
    state.cookie_sessions.retain(|session| live(session, now));
    // Cookie sessions share MAX_SESSIONS bound to avoid unbounded growth.
    if state.cookie_sessions.len() >= MAX_SESSIONS {
        return None;
    }
    let token = secret::<32>();
    state.cookie_sessions.push(Session {
        verifier: digest(&token),
        expires_at: now + SESSION_LIFETIME,
        idle_until: now + SESSION_IDLE,
    });
    Some(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_and_listener_rate_limit_cannot_be_reset_by_replacing_pairing() {
        let sessions = Sessions::default();
        let code = sessions.new_pairing().unwrap();
        sessions
            .0
            .lock()
            .unwrap()
            .pairing
            .as_mut()
            .unwrap()
            .expires_at = Instant::now();
        assert!(sessions.exchange_cookie(&code).is_none());
        for _ in 0..20 {
            sessions.new_pairing();
            assert!(sessions.exchange_cookie("wrong").is_none());
        }
        let code = sessions.new_pairing().unwrap();
        assert!(sessions.exchange_cookie(&code).is_none());
        let token = sessions.issue().unwrap();
        sessions.0.lock().unwrap().sessions[0].idle_until = Instant::now();
        assert!(!sessions.authenticate_bearer(&token));
        let token = sessions.issue().unwrap();
        sessions.0.lock().unwrap().sessions[0].expires_at = Instant::now();
        assert!(!sessions.authenticate_bearer(&token));
    }

    #[test]
    fn pairing_is_single_use_bounded_and_independent_of_session_revocation() {
        let sessions = Sessions::default();
        let code = sessions.new_pairing().unwrap();
        assert_eq!(code.len(), 32);
        let token = sessions.exchange_cookie(&code).unwrap();
        assert!(sessions.exchange_cookie(&code).is_none());
        assert!(sessions.authenticate_cookie(&token));
        sessions.revoke_cookie(&token);
        assert!(!sessions.authenticate_cookie(&token));
        let code = sessions.new_pairing().unwrap();
        for _ in 0..5 {
            assert!(sessions.exchange_cookie("incorrect").is_none());
        }
        assert!(sessions.exchange_cookie(&code).is_none());
        for _ in 0..MAX_SESSIONS {
            assert!(sessions.issue().is_some());
        }
        assert!(sessions.issue().is_none());
        sessions.close();
        assert!(sessions.issue().is_none());
        assert!(sessions.new_pairing().is_none());
    }

    // R-025: revoke must silently ignore tokens that cannot match any real session.
    #[test]
    fn revoke_ignores_short_and_empty_tokens() {
        let sessions = Sessions::default();
        let token = sessions.issue().unwrap();
        // These must not panic and must not revoke the real token.
        sessions.revoke_bearer("");
        sessions.revoke_bearer("tooshort");
        sessions.revoke_bearer(&"x".repeat(63));
        assert!(
            sessions.authenticate_bearer(&token),
            "real session must survive"
        );
        // Correct length still revokes.
        sessions.revoke_bearer(&token);
        assert!(!sessions.authenticate_bearer(&token));
    }

    // R-009: repeated bootstrap for the same window label supersedes the previous
    // session so the table never accumulates stale native entries.
    #[test]
    fn window_bootstrap_supersedes_previous_session_for_same_label() {
        let sessions = Sessions::default();

        let t1 = sessions.issue_for_window("main").unwrap();
        let t2 = sessions.issue_for_window("main").unwrap();

        // Second bootstrap supersedes the first.
        assert!(
            !sessions.authenticate_bearer(&t1),
            "superseded token must be invalid"
        );
        assert!(sessions.authenticate_bearer(&t2), "new token must be valid");

        // The table holds only one session for this label (not two).
        assert_eq!(
            sessions.0.lock().unwrap().sessions.len(),
            1,
            "supersession must not accumulate entries"
        );
    }

    // R-009: independent windows each hold their own slot; simultaneous sessions
    // are both valid and each reload only supersedes its own label.
    #[test]
    fn window_bootstrap_keeps_independent_sessions_for_different_labels() {
        let sessions = Sessions::default();

        let main1 = sessions.issue_for_window("main").unwrap();
        let tray1 = sessions.issue_for_window("tray").unwrap();

        // Reload main — only main's old session is superseded.
        let main2 = sessions.issue_for_window("main").unwrap();

        assert!(
            !sessions.authenticate_bearer(&main1),
            "main old token superseded"
        );
        assert!(
            sessions.authenticate_bearer(&tray1),
            "tray session untouched"
        );
        assert!(sessions.authenticate_bearer(&main2), "main new token valid");
        assert_eq!(
            sessions.0.lock().unwrap().sessions.len(),
            2,
            "one slot per label"
        );
    }

    // R-009: MAX_SESSIONS reload-storm guard: even 40 reloads on the same window
    // never exhaust the pool, and issue() can still create new sessions.
    #[test]
    fn window_bootstrap_does_not_exhaust_session_pool_under_repeated_reloads() {
        let sessions = Sessions::default();
        for _ in 0..40 {
            assert!(
                sessions.issue_for_window("main").is_some(),
                "each reload must succeed"
            );
        }
        assert_eq!(
            sessions.0.lock().unwrap().sessions.len(),
            1,
            "pool holds exactly one session after 40 reloads"
        );
        // Pool has 31 free slots; direct issue() still works.
        assert!(sessions.issue().is_some());
    }

    // R-025 + R-009: revoke via window supersession clears the window slot so
    // the next issue_for_window does not attempt to revoke an already-gone entry.
    #[test]
    fn window_slot_cleared_by_revoke_allows_clean_reissue() {
        let sessions = Sessions::default();
        let token = sessions.issue_for_window("island").unwrap();
        sessions.revoke_bearer(&token);
        assert!(!sessions.authenticate_bearer(&token));
        // No stale slot: next bootstrap succeeds and returns a fresh token.
        let token2 = sessions.issue_for_window("island").unwrap();
        assert!(sessions.authenticate_bearer(&token2));
    }

    // Cookie sessions are stored separately from Bearer sessions.
    #[test]
    fn cookie_and_bearer_sessions_are_independent() {
        let sessions = Sessions::default();

        // A cookie token must not authenticate as Bearer and vice versa.
        let code = sessions.new_pairing().unwrap();
        let cookie_token = sessions.exchange_cookie(&code).unwrap();
        assert!(sessions.authenticate_cookie(&cookie_token));
        assert!(!sessions.authenticate_bearer(&cookie_token));

        let bearer_token = sessions.issue().unwrap();
        assert!(sessions.authenticate_bearer(&bearer_token));
        assert!(!sessions.authenticate_cookie(&bearer_token));

        // Revoking cookie does not touch Bearer, and vice versa.
        sessions.revoke_cookie(&cookie_token);
        assert!(!sessions.authenticate_cookie(&cookie_token));
        assert!(sessions.authenticate_bearer(&bearer_token));

        sessions.revoke_bearer(&bearer_token);
        assert!(!sessions.authenticate_bearer(&bearer_token));
    }

    // Cookie pool expiry follows the same rules as Bearer.
    #[test]
    fn cookie_session_expires_on_idle_and_lifetime() {
        let sessions = Sessions::default();
        let code = sessions.new_pairing().unwrap();
        let token = sessions.exchange_cookie(&code).unwrap();
        sessions.0.lock().unwrap().cookie_sessions[0].idle_until = Instant::now();
        assert!(!sessions.authenticate_cookie(&token));

        let code = sessions.new_pairing().unwrap();
        let token = sessions.exchange_cookie(&code).unwrap();
        sessions.0.lock().unwrap().cookie_sessions[0].expires_at = Instant::now();
        assert!(!sessions.authenticate_cookie(&token));
    }

    // close() must wipe cookie sessions along with Bearer sessions.
    #[test]
    fn close_invalidates_cookie_sessions() {
        let sessions = Sessions::default();
        let code = sessions.new_pairing().unwrap();
        let token = sessions.exchange_cookie(&code).unwrap();
        assert!(sessions.authenticate_cookie(&token));
        sessions.close();
        assert!(!sessions.authenticate_cookie(&token));
        assert!(sessions.new_pairing().is_none());
    }
}

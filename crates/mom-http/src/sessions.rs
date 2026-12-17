use std::sync::Mutex;

use rand::RngCore;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

const MAX_SESSIONS: usize = 32;

struct Session {
    window: Option<String>,
    verifier: [u8; 32],
}

/// Native Bearer verifiers live until their window bootstraps again or the listener closes.
pub struct Sessions(Mutex<Option<Vec<Session>>>);

impl Default for Sessions {
    fn default() -> Self {
        Self(Mutex::new(Some(Vec::new())))
    }
}

fn secret() -> String {
    use std::fmt::Write;
    let mut bytes = [0; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let mut value = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut value, "{byte:02x}").expect("writing to String");
    }
    value
}

fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

impl Sessions {
    pub fn issue(&self) -> Option<String> {
        self.issue_token(None)
    }

    pub fn issue_for_window(&self, label: &str) -> Option<String> {
        self.issue_token(Some(label))
    }

    fn issue_token(&self, window: Option<&str>) -> Option<String> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let sessions = state.as_mut()?;
        if let Some(label) = window {
            sessions.retain(|session| session.window.as_deref() != Some(label));
        }
        if sessions.len() >= MAX_SESSIONS {
            return None;
        }
        let token = secret();
        sessions.push(Session {
            window: window.map(str::to_owned),
            verifier: digest(&token),
        });
        Some(token)
    }

    pub fn authenticate_bearer(&self, token: &str) -> bool {
        if token.len() != 64 {
            return false;
        }
        let verifier = digest(token);
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|sessions| {
                sessions
                    .iter()
                    .any(|session| bool::from(verifier.ct_eq(&session.verifier)))
            })
    }

    pub fn close(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    #[cfg(any(test, feature = "native-safety-test"))]
    pub fn session_count(&self) -> usize {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map_or(0, Vec::len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_are_bounded_and_listener_close_invalidates_tokens() {
        let sessions = Sessions::default();
        let token = sessions.issue_for_window("main").unwrap();
        for _ in 1..MAX_SESSIONS {
            assert!(sessions.issue().is_some());
        }
        assert!(sessions.issue().is_none());
        assert!(sessions.issue_for_window("island").is_none());
        let replacement = sessions.issue_for_window("main").unwrap();
        assert!(!sessions.authenticate_bearer(&token));
        assert!(sessions.authenticate_bearer(&replacement));
        sessions.close();
        assert!(!sessions.authenticate_bearer(&replacement));
        assert!(sessions.issue().is_none());
        assert!(sessions.issue_for_window("main").is_none());
    }

    #[test]
    fn repeated_window_bootstrap_replaces_only_its_own_token() {
        let sessions = Sessions::default();
        let tray = sessions.issue_for_window("tray").unwrap();
        let mut main = sessions.issue_for_window("main").unwrap();
        for _ in 0..40 {
            let previous = main;
            main = sessions.issue_for_window("main").unwrap();
            assert!(!sessions.authenticate_bearer(&previous));
        }
        assert!(sessions.authenticate_bearer(&main));
        assert!(sessions.authenticate_bearer(&tray));
        assert_eq!(sessions.session_count(), 2);
    }
}

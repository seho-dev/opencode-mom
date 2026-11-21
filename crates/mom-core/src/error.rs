use serde::Serialize;

/// Allowlisted public reason tokens for plugin update diagnostics. Only these values
/// may appear in the HTTP error envelope `detail` field; raw messages are never forwarded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PublicDetail {
    PluginUpdateTimeout,
    PluginUpdateConnection,
    PluginUpdateVerification,
    /// HTTP status code from the plugin runtime, e.g. `plugin_update_runtime_http:503`.
    #[serde(serialize_with = "serialize_runtime_http")]
    PluginUpdateRuntimeHttp(u16),
}

impl PublicDetail {
    /// Parse an allowlisted plugin diagnostic token string (produced by transport.rs).
    pub fn from_token(token: &str) -> Option<Self> {
        match token {
            "plugin_update_timeout" => Some(Self::PluginUpdateTimeout),
            "plugin_update_connection" => Some(Self::PluginUpdateConnection),
            "plugin_update_verification" => Some(Self::PluginUpdateVerification),
            other => {
                let status = other.strip_prefix("plugin_update_runtime_http:")?;
                let code: u16 = status.parse().ok()?;
                (100..=599)
                    .contains(&code)
                    .then_some(Self::PluginUpdateRuntimeHttp(code))
            }
        }
    }

    /// The wire token string emitted in the HTTP `detail` field.
    pub fn as_token(&self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::PluginUpdateTimeout => "plugin_update_timeout".into(),
            Self::PluginUpdateConnection => "plugin_update_connection".into(),
            Self::PluginUpdateVerification => "plugin_update_verification".into(),
            Self::PluginUpdateRuntimeHttp(code) => {
                format!("plugin_update_runtime_http:{code}").into()
            }
        }
    }
}

fn serialize_runtime_http<S: serde::Serializer>(code: &u16, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format!("plugin_update_runtime_http:{code}"))
}

/// Error codes exposed to the frontend. `busy` reports an ongoing guarded operation;
/// `conflict` remains reserved in the frontend contract but is not emitted here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    NotFound,
    ReferencesBlocked,
    ValidationFailed,
    ConfigurationFailed,
    Busy,
    ServiceUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MutationDisposition {
    NotDispatched,
    NotApplied,
    Applied,
    Partial,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct MutationOutcome {
    pub disposition: MutationDisposition,
}

impl MutationOutcome {
    pub fn new(disposition: MutationDisposition) -> Self {
        Self { disposition }
    }
}

/// The single error type for every backend operation. It serializes directly into the
/// frontend `CommandError` shape, with optional outcome evidence for tracked mutations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_detail: Option<PublicDetail>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<MutationOutcome>,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: None,
            public_detail: None,
            outcome: None,
        }
    }

    pub fn with_outcome(mut self, disposition: MutationDisposition) -> Self {
        self.outcome = Some(MutationOutcome::new(disposition));
        self
    }

    pub fn with_public_detail(mut self, detail: PublicDetail) -> Self {
        self.public_detail = Some(detail);
        self
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::NotFound, message)
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ValidationFailed, message)
    }

    pub fn configuration(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::ConfigurationFailed, message)
    }

    pub fn references(message: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            code: ErrorCode::ReferencesBlocked,
            message: message.into(),
            detail: Some(detail.into()),
            public_detail: None,
            outcome: None,
        }
    }

    /// Wraps an IO error with a short operation context and the involved path.
    pub fn io(context: &str, path: &std::path::Path, error: std::io::Error) -> Self {
        Self::new(
            ErrorCode::ConfigurationFailed,
            format!("{context} {}: {error}", path.display()),
        )
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.detail {
            Some(detail) => write!(formatter, "{} ({detail})", self.message),
            None => formatter.write_str(&self.message),
        }
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(error: std::io::Error) -> Self {
        Self::new(ErrorCode::ConfigurationFailed, error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn serialization_preserves_wire_codes_and_optional_detail() {
        for (code, wire_code) in [
            (ErrorCode::NotFound, "not_found"),
            (ErrorCode::ReferencesBlocked, "references_blocked"),
            (ErrorCode::ValidationFailed, "validation_failed"),
            (ErrorCode::ConfigurationFailed, "configuration_failed"),
            (ErrorCode::Busy, "busy"),
        ] {
            let mut error = AppError::new(code, "message");
            assert_eq!(
                serde_json::to_value(&error).unwrap(),
                json!({ "code": wire_code, "message": "message" })
            );

            error.detail = Some("detail".into());
            assert_eq!(
                serde_json::to_value(&error).unwrap(),
                json!({ "code": wire_code, "message": "message", "detail": "detail" })
            );
        }
    }

    #[test]
    fn outcome_is_explicit_and_preserves_existing_error_fields() {
        for (disposition, wire) in [
            (MutationDisposition::NotDispatched, "not_dispatched"),
            (MutationDisposition::NotApplied, "not_applied"),
            (MutationDisposition::Applied, "applied"),
            (MutationDisposition::Partial, "partial"),
            (MutationDisposition::Unknown, "unknown"),
        ] {
            let error = AppError::references("message", "detail").with_outcome(disposition);
            assert_eq!(
                serde_json::to_value(error).unwrap(),
                json!({
                    "code": "references_blocked", "message": "message", "detail": "detail",
                    "outcome": {"disposition": wire}
                })
            );
        }
        for error in [
            AppError::validation("outcome unknown; HTTP 500"),
            AppError::configuration("not dispatched"),
            AppError::references("message", "detail"),
            AppError::from(std::io::Error::other("write failed")),
        ] {
            assert!(error.outcome.is_none());
            assert!(serde_json::to_value(error)
                .unwrap()
                .get("outcome")
                .is_none());
        }
    }
}

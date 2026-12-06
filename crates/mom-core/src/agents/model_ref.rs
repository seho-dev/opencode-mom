use std::fmt;

use crate::error::AppError;

/// A stable OpenCode model reference. Only `provider/model` is valid.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModelRef {
    pub provider_id: String,
    pub model_id: String,
}

impl ModelRef {
    pub fn new(
        provider_id: impl Into<String>,
        model_id: impl Into<String>,
    ) -> Result<Self, AppError> {
        let provider_id = provider_id.into();
        let model_id = model_id.into();
        validate_id(&provider_id, IdKind::Provider)?;
        validate_id(&model_id, IdKind::Model)?;
        Ok(Self {
            provider_id,
            model_id,
        })
    }

    pub fn parse(value: &str) -> Result<Self, AppError> {
        // V2 selectors may carry a `#variant` suffix; it is not part of the model identity.
        let value = value.split('#').next().unwrap_or(value);
        let (provider_id, model_id) = value
            .split_once('/')
            .filter(|(provider_id, model_id)| !provider_id.is_empty() && !model_id.is_empty())
            .ok_or_else(|| invalid_model_ref(value))?;
        Self::new(provider_id, model_id)
    }

    pub fn as_str(&self) -> String {
        format!("{}/{}", self.provider_id, self.model_id)
    }
}

impl fmt::Display for ModelRef {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.as_str())
    }
}

fn invalid_model_ref(value: &str) -> AppError {
    AppError::validation(format!("invalid model reference: {value}"))
}

pub(crate) enum IdKind {
    Provider,
    Model,
}

pub(crate) fn validate_id(value: &str, kind: IdKind) -> Result<(), AppError> {
    // V2 model IDs may contain `/` (e.g. openrouter/anthropic/claude) but never `#`.
    if !(value.is_empty()
        || value.trim() != value
        || value.contains('#')
        || (matches!(kind, IdKind::Provider) && value.contains('/'))
        || value.chars().any(char::is_whitespace))
    {
        return Ok(());
    }
    Err(match kind {
        IdKind::Provider => AppError::validation(format!("invalid provider ID: {value}")),
        IdKind::Model => AppError::validation(format!("invalid model ID: {value}")),
    })
}

/// Where a model reference was found. Displayed to users when deletions are blocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReferenceSource {
    OpenCodeInlineAgent,
    MarkdownAgent,
    ApplicationGroup,
    SlimPreset,
    OmoAgent,
    OmoCategory,
}

impl ReferenceSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenCodeInlineAgent => "opencode-inline-agent",
            Self::MarkdownAgent => "markdown-agent",
            Self::ApplicationGroup => "application-group",
            Self::SlimPreset => "slim-preset",
            Self::OmoAgent => "omo-agent",
            Self::OmoCategory => "omo-category",
        }
    }
}

/// One real model binding with a displayable location.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModelReference {
    pub source: ReferenceSource,
    pub location: String,
    pub model_ref: ModelRef,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelReferenceIndex {
    pub(crate) references: Vec<ModelReference>,
}

impl ModelReferenceIndex {
    pub fn new(references: impl IntoIterator<Item = ModelReference>) -> Self {
        let mut references: Vec<_> = references.into_iter().collect();
        references.sort();
        references.dedup();
        Self { references }
    }

    pub fn references(&self) -> &[ModelReference] {
        &self.references
    }

    pub fn for_model(&self, model_ref: &ModelRef) -> Vec<ModelReference> {
        self.references
            .iter()
            .filter(|reference| &reference.model_ref == model_ref)
            .cloned()
            .collect()
    }

    pub fn for_provider(&self, provider_id: &str) -> Vec<ModelReference> {
        self.references
            .iter()
            .filter(|reference| reference.model_ref.provider_id == provider_id)
            .cloned()
            .collect()
    }
}

/// Formats the locations of blocking model references into a single detail string.
pub fn model_reference_locations(references: &[ModelReference]) -> String {
    references
        .iter()
        .map(|reference| format!("{} at {}", reference.source.as_str(), reference.location))
        .collect::<Vec<_>>()
        .join(", ")
}

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentReferenceKind {
    DefaultAgent,
    Command,
    PermissionTask,
    Group,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentReference {
    pub kind: AgentReferenceKind,
    pub owner: String,
}

pub type AgentReferenceIndex = BTreeMap<String, Vec<AgentReference>>;

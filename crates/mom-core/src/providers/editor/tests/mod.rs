use std::collections::BTreeMap;
use std::fs;

use serde_json::{json, Value};

use super::{
    create_model, create_provider, model_editor, model_section, provider_editor, provider_section,
    publish_with, rename_model, source, update_model, update_provider, FieldOp, ModelFields,
    ModelSection, ModelSummary, ProviderFields, ProviderSection, ProviderSummary,
};
use crate::document::JsoncDoc;
use crate::error::ErrorCode;
use crate::providers::ModelRef;

const OPENCODE_SCHEMA: &str = crate::document::OPENCODE_SCHEMA;

mod field_ops;
mod provider_ops;
mod model_ops;
mod validation;
mod create_rename;

fn home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn source_text() -> String {
    r#"{
  "providers": {
    "custom_llm": {
      "package": "@pkg/base",
      "settings": {
        "apiKey": "sk-original",
        "baseURL": "https://original.api.com",
        "vendorExtra": { "customOption": "preserved" }
      },
      "headers": { "X-Static": "static-value" },
      "models": {
        "nested/model": {
          "name": "Nested Model",
          "family": "nested",
          "disabled": true,
          "cost": { "input": 1.5, "output": 2.5, "cache": { "read": 0.25 } },
          "limit": { "context": 1000, "input": 100, "output": 200 },
          "capabilities": { "tools": true, "input": ["text"], "output": ["text"] },
          "settings": { "temperature": 0 },
          "headers": { "X-Model": "model-static" },
          "variants": [
            { "id": "fast", "settings": { "reasoning": false }, "body": { "n": 0 } },
            { "id": "slow" }
          ]
        }
      }
    }
  }
}
"#
    .to_owned()
}

fn write_source(path: &std::path::Path) {
    fs::write(path, source_text()).unwrap();
}

fn raw(path: &std::path::Path) -> Value {
    Value::Object(JsoncDoc::read(path, OPENCODE_SCHEMA).unwrap().raw().clone())
}

fn provider_json(path: &std::path::Path) -> Value {
    raw(path)
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("custom_llm"))
        .cloned()
        .unwrap()
}

fn model_json(path: &std::path::Path) -> Value {
    provider_json(path)
        .get("models")
        .and_then(Value::as_object)
        .and_then(|models| models.get("nested/model"))
        .cloned()
        .unwrap()
}

fn model_ref() -> ModelRef {
    ModelRef::parse("custom_llm/nested/model").unwrap()
}

fn tmp_home() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn seeded() -> String {
    r#"{
  "providers": {
    "custom_llm": {
      "package": "@pkg/base",
      "settings": {
        "apiKey": "sk-canary-provider",
        "baseURL": "https://canary-base.api.com",
        "vendorExtra": { "customOption": "canary-vendor" }
      },
      "headers": { "X-Static": "canary-static" },
      "models": {
        "nested/model": {
          "name": "Nested Model",
          "disabled": true,
          "settings": { "temperature": 0 },
          "headers": { "X-Model": "canary-model-header" },
          "variants": [
            { "id": "fast", "settings": { "reasoning": false }, "body": { "n": 0 } },
            { "id": "slow" }
          ]
        }
      }
    }
  }
}
"#
    .to_owned()
}

fn document(path: &std::path::Path) -> Value {
    Value::Object(JsoncDoc::read(path, OPENCODE_SCHEMA).unwrap().raw().clone())
}

fn provider(path: &std::path::Path) -> Value {
    document(path)
        .get("providers")
        .and_then(Value::as_object)
        .and_then(|providers| providers.get("custom_llm"))
        .cloned()
        .unwrap()
}

fn nested_model(path: &std::path::Path) -> Value {
    provider(path)
        .get("models")
        .and_then(Value::as_object)
        .and_then(|models| models.get("nested/model"))
        .cloned()
        .unwrap()
}

fn seed() -> (tempfile::TempDir, std::path::PathBuf) {
    let home = tmp_home();
    let path = home.path().join("opencode.jsonc");
    fs::write(&path, seeded()).unwrap();
    (home, path)
}


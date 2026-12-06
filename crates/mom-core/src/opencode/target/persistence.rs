use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::private_file::{self, PublishError, PublishOutcome, ReadError};
use crate::protected_data::SecretBytes;

#[cfg(not(windows))]
use super::MAX_BYTES;
#[cfg(windows)]
use super::windows;
use super::{failure, normalize_url};

#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    #[serde(deserialize_with = "nullable_string")]
    pub url: Option<String>,
    #[serde(deserialize_with = "nullable_string")]
    pub password: Option<String>,
}

pub fn nullable_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    Option::deserialize(deserializer)
}

pub fn password_valid(password: &str) -> bool {
    password.len() <= 4096 && !password.chars().any(char::is_control)
}

pub fn validate_selection(selection: Selection) -> Result<Selection, AppError> {
    match &selection.url {
        Some(url) => {
            let url = normalize_url(url).map_err(|_| failure("invalid configured endpoint"))?;
            if selection
                .password
                .as_deref()
                .is_some_and(|password| password.is_empty() || !password_valid(password))
            {
                return Err(failure("invalid configured password"));
            }
            Ok(Selection {
                url: Some(url),
                password: selection.password,
            })
        }
        None if selection.password.is_none() => Ok(selection),
        None => Err(failure("shared target cannot contain a password")),
    }
}

pub fn updated(
    old: Option<&Selection>,
    url: Option<String>,
    password: Option<String>,
) -> Result<Selection, AppError> {
    let Some(url) = url else {
        return Ok(Selection::default());
    };
    let url = normalize_url(&url)?;
    if password
        .as_deref()
        .is_some_and(|password| !password_valid(password))
    {
        return Err(AppError::validation(
            "Service password must be at most 4096 bytes without control characters",
        ));
    }

    let password = match password {
        Some(password) => (!password.is_empty()).then_some(password),
        None => old
            .filter(|old| old.url.as_deref() == Some(&url))
            .and_then(|old| old.password.clone()),
    };
    Ok(Selection {
        url: Some(url),
        password,
    })
}

pub fn load(path: &Path) -> Result<Selection, AppError> {
    #[cfg(not(windows))]
    let max = MAX_BYTES;
    #[cfg(windows)]
    let max = windows::MAX_FILE_BYTES as u64;

    let bytes = private_file::read(path, max).map_err(|error| match error {
        ReadError::Unreadable => failure("private configuration unreadable"),
        ReadError::NotRegular | ReadError::MetadataTooLarge => {
            failure("configuration must be a bounded regular file")
        }
        ReadError::TooLarge => failure("configuration byte limit exceeded"),
        ReadError::UnsafePermissions => {
            failure("configuration must be account-owned with mode 0600")
        }
        #[cfg(windows)]
        ReadError::ReparsePoint => failure("configuration reparse points are not supported"),
    })?;
    let Some(bytes) = bytes else {
        return Ok(Selection::default());
    };
    let bytes = SecretBytes(bytes);
    #[cfg(windows)]
    return windows::decode(&bytes.0, crate::protected_data::unprotect);
    #[cfg(not(windows))]
    {
        // Object-root check keeps non-object private configuration out of serde.
        let value: serde_json::Value =
            serde_json::from_slice(&bytes.0).map_err(|_| failure("invalid private configuration"))?;
        let serde_json::Value::Object(_) = value else {
            return Err(failure("invalid private configuration"));
        };
        let selection: Selection = serde_json::from_value(value)
            .map_err(|_| failure("invalid private configuration"))?;
        validate_selection(selection)
    }
}

pub fn persist(path: &Path, selection: &Selection) -> Result<(), AppError> {
    let directory = path
        .parent()
        .ok_or_else(|| failure("configuration directory unavailable"))?;
    fs::create_dir_all(directory).map_err(|_| failure("configuration directory unavailable"))?;
    #[cfg(not(windows))]
    let bytes = SecretBytes(
        serde_json::to_vec(selection).map_err(|_| failure("configuration serialization failed"))?,
    );
    #[cfg(windows)]
    let bytes = SecretBytes(windows::encode(selection, crate::protected_data::protect)?);

    #[cfg(not(windows))]
    let max = MAX_BYTES;
    #[cfg(windows)]
    let max = windows::MAX_FILE_BYTES as u64;

    if bytes.0.len() as u64 > max {
        return Err(failure("configuration byte limit exceeded"));
    }

    match private_file::publish(path, &bytes.0).map_err(|error| {
        failure(match error {
            PublishError::DirectoryUnavailable => "configuration directory unavailable",
            PublishError::TemporaryCreate => "private temporary file creation failed",
            PublishError::TemporaryWrite => "private configuration write failed",
            PublishError::Publication => "private configuration publication failed",
        })
    })? {
        PublishOutcome::Committed => {}
        PublishOutcome::CommittedWithWarning => {
            eprintln!("OpenCode service target saved, but directory sync failed");
        }
    }

    Ok(())
}



use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::AppError;

#[derive(Clone)]
pub struct Snapshot {
    pub path: PathBuf,
    pub aliases: Vec<PathBuf>,
    pub content: String,
    identity: fs::Metadata,
}

impl Snapshot {
    pub fn revision(&self) -> String {
        use sha2::{Digest, Sha256};

        let mut hash = Sha256::new();
        hash.update(b"mom-resource-revision-v1\0");
        hash.update(self.path.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update(self.content.as_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            hash.update(self.identity.dev().to_le_bytes());
            hash.update(self.identity.ino().to_le_bytes());
            hash.update(self.identity.mode().to_le_bytes());
        }
        #[cfg(not(unix))]
        {
            hash.update(format!("{:?}", self.identity.created().ok()).as_bytes());
            hash.update([u8::from(self.identity.permissions().readonly())]);
        }
        format!("{:x}", hash.finalize())
    }

    pub fn read(logical: &Path) -> Result<Option<Self>, AppError> {
        Self::read_with(logical, |_| {})
    }

    pub fn read_with(
        logical: &Path,
        after_resolve: impl FnOnce(&Path),
    ) -> Result<Option<Self>, AppError> {
        Self::read_inner(logical, after_resolve, |_| {})
    }

    fn read_inner(
        logical: &Path,
        after_resolve: impl FnOnce(&Path),
        before_read: impl FnOnce(&Path),
    ) -> Result<Option<Self>, AppError> {
        let path = match fs::canonicalize(logical) {
            Ok(path) => path,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                absent(logical)?;

                return Ok(None);
            }

            Err(error) => return Err(AppError::io("resolve", logical, error)),
        };
        after_resolve(logical);
        let identity = regular_file(&path)?;
        before_read(&path);
        let content =
            fs::read_to_string(&path).map_err(|error| AppError::io("read", &path, error))?;
        validate_source(logical, &path)?;
        validate_metadata(&path, &identity)?;
        Ok(Some(Self {
            path,
            aliases: vec![logical.to_owned()],
            content,
            identity,
        }))
    }

    pub fn validate(&self) -> Result<(), AppError> {
        for alias in &self.aliases {
            validate_source(alias, &self.path)?;
        }
        validate_metadata(&self.path, &self.identity)?;
        let current = fs::read_to_string(&self.path)
            .map_err(|error| AppError::io("read", &self.path, error))?;

        for alias in &self.aliases {
            validate_source(alias, &self.path)?;
        }
        validate_metadata(&self.path, &self.identity)?;
        if current != self.content {
            return Err(changed(&self.path));
        }

        Ok(())
    }
}

pub fn absent(path: &Path) -> Result<(), AppError> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AppError::io("inspect", path, error)),
        Ok(_) => Err(changed(path)),
    }
}

pub fn replace(
    updates: &[(Snapshot, String)],
    before_replace: impl FnMut(&Path) -> Result<(), AppError>,
) -> Result<(), AppError> {
    replace_inner(updates, |_| Ok(()), before_replace)
}

pub fn replace_checked(
    updates: &[(Snapshot, String)],
    validate: impl FnMut(&Path) -> Result<(), AppError>,
) -> Result<(), AppError> {
    replace_inner(updates, validate, |_| Ok(()))
}

fn replace_inner(
    updates: &[(Snapshot, String)],
    mut validate: impl FnMut(&Path) -> Result<(), AppError>,
    mut before_replace: impl FnMut(&Path) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let mut staged = Vec::new();
    let mut backups = Vec::new();
    let mut parents = Vec::new();
    let mut committed = 0usize;
    let result = (|| {
        for (snapshot, replacement) in updates {
            validate(&snapshot.path)?;
            snapshot.validate()?;
            let parent = Directory::ensure(
                snapshot
                    .path
                    .parent()
                    .ok_or_else(|| changed(&snapshot.path))?,
            )?;
            parent.validate()?;
            validate(&snapshot.path)?;
            parents.push(parent);
            let suffix = uuid::Uuid::new_v4().simple().to_string();
            let filename = snapshot
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy();
            let backup = snapshot
                .path
                .with_file_name(format!(".{filename}.{suffix}.bak"));
            write_new(&backup, snapshot.content.as_bytes())?;
            backups.push(backup);
            let temporary = snapshot
                .path
                .with_file_name(format!(".{filename}.{suffix}.tmp"));
            staged.push(temporary.clone());
            write_new(&temporary, replacement.as_bytes())?;
        }
        // ponytail: per-file atomicity and a last-check/rename race; .bak files recover partial failure.
        for (((snapshot, _), temporary), parent) in updates.iter().zip(&staged).zip(&parents) {
            before_replace(&snapshot.path)?;
            validate(&snapshot.path)?;
            snapshot.validate()?;
            parent.validate()?;
            fs::set_permissions(temporary, snapshot.identity.permissions())
                .map_err(|error| AppError::io("set permissions", temporary, error))?;
            fs::rename(temporary, &snapshot.path).map_err(|error| {
                AppError::io("replace (original retained in .bak)", &snapshot.path, error)
            })?;
            committed += 1;
        }

        Ok(())
    })();

    for temporary in staged {
        let _ = fs::remove_file(temporary);
    }

    if result.is_ok() {
        for backup in backups {
            if let Err(error) = fs::remove_file(&backup) {
                eprintln!(
                    "Saved resource, but could not remove recovery backup {}: {error}",
                    backup.display()
                );
            }
        }
    }
    result.map_err(|error: AppError| {
        if error.outcome.is_some() {
            error
        } else if committed == 0 {
            error.with_outcome(crate::error::MutationDisposition::NotDispatched)
        } else {
            error.with_outcome(crate::error::MutationDisposition::Partial)
        }
    })
}

pub fn delete_checked(
    logical: &Path,
    snapshot: &Snapshot,
    mut validate: impl FnMut(&Path) -> Result<(), AppError>,
) -> Result<(), AppError> {
    validate(logical)?;
    snapshot.validate()?;
    let parent = Directory::ensure(logical.parent().ok_or_else(|| changed(logical))?)?;
    let entry = parent
        .resolved
        .join(logical.file_name().ok_or_else(|| changed(logical))?);
    let identity =
        fs::symlink_metadata(&entry).map_err(|error| AppError::io("inspect", &entry, error))?;
    validate(logical)?;
    snapshot.validate()?;
    parent.validate()?;
    let current =
        fs::symlink_metadata(&entry).map_err(|error| AppError::io("inspect", &entry, error))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if current.dev() != identity.dev() || current.ino() != identity.ino() {
            return Err(changed(logical));
        }
    }

    #[cfg(not(unix))]
    if current.created().ok() != identity.created().ok()
        || current.file_type() != identity.file_type()
    {
        return Err(changed(logical));
    }
    // ponytail: last-check/unlink race; remove the selected entry, never its shared symlink target.
    fs::remove_file(&entry).map_err(|error| AppError::io("remove", logical, error))
}

pub struct Directory {
    pub logical: PathBuf,
    pub resolved: PathBuf,
    identity: fs::Metadata,
}

impl Directory {
    pub fn ensure(logical: &Path) -> Result<Self, AppError> {
        let resolved = match fs::canonicalize(logical) {
            Ok(resolved) => resolved,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                absent(logical)?;
                let parent = Self::ensure(logical.parent().ok_or_else(|| changed(logical))?)?;
                parent.validate()?;
                let resolved = parent
                    .resolved
                    .join(logical.file_name().ok_or_else(|| changed(logical))?);
                fs::create_dir(&resolved)
                    .map_err(|error| AppError::io("create directory", logical, error))?;
                parent.validate()?;
                resolved
            }

            Err(error) => return Err(AppError::io("resolve directory", logical, error)),
        };
        let directory = Self {
            logical: logical.to_owned(),
            identity: fs::symlink_metadata(&resolved)
                .map_err(|error| AppError::io("inspect directory", &resolved, error))?,
            resolved,
        };
        directory.validate()?;

        Ok(directory)
    }

    pub fn create_child(&self, name: &str) -> Result<Self, AppError> {
        self.validate()?;
        let resolved = self.resolved.join(name);
        absent(&resolved)?;
        fs::create_dir(&resolved)
            .map_err(|error| AppError::io("create directory", &resolved, error))?;
        self.validate()?;
        let child = Self {
            logical: self.logical.join(name),
            identity: fs::symlink_metadata(&resolved)
                .map_err(|error| AppError::io("inspect directory", &resolved, error))?,
            resolved,
        };
        child.validate()?;

        Ok(child)
    }

    pub fn validate(&self) -> Result<(), AppError> {
        let current = fs::symlink_metadata(&self.resolved)
            .map_err(|error| AppError::io("inspect directory", &self.resolved, error))?;
        if fs::canonicalize(&self.logical).map_err(|_| changed(&self.logical))? != self.resolved
            || !current.is_dir()
        {
            return Err(changed(&self.logical));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if current.dev() != self.identity.dev() || current.ino() != self.identity.ino() {
                return Err(changed(&self.logical));
            }
        }
        #[cfg(not(unix))]
        if current.created().ok() != self.identity.created().ok() {
            return Err(changed(&self.logical));
        }

        Ok(())
    }

    #[cfg(all(test, unix))]
    pub fn create_file(&self, name: &str, content: &str) -> Result<(), AppError> {
        self.create_file_checked(name, content, || Ok(()))
    }

    pub fn create_file_checked(
        &self,
        name: &str,
        content: &str,
        before_publish: impl FnOnce() -> Result<(), AppError>,
    ) -> Result<(), AppError> {
        self.validate()?;
        let target = self.resolved.join(name);
        absent(&target)?;
        let temporary = self
            .resolved
            .join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
        let mut committed = false;
        let result = (|| {
            write_new(&temporary, content.as_bytes())?;
            before_publish()?;
            self.validate()?;
            // Hard linking publishes complete content without replacing any existing file or symlink.
            fs::hard_link(&temporary, &target)
                .map_err(|error| AppError::io("create", &target, error))?;
            committed = true;

            Ok(())
        })();
        let _ = fs::remove_file(temporary);
        result.map_err(|error: AppError| {
            if error.outcome.is_some() {
                error
            } else if committed {
                error.with_outcome(crate::error::MutationDisposition::Applied)
            } else {
                error.with_outcome(crate::error::MutationDisposition::NotDispatched)
            }
        })
    }
}

#[cfg(all(test, unix))]
#[path = "resource_file/tests.rs"]
mod safety_tests;

fn changed(path: &Path) -> AppError {
    AppError::configuration(format!(
        "{} changed during deletion or save; retry",
        path.display()
    ))
}

fn regular_file(path: &Path) -> Result<fs::Metadata, AppError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| AppError::io("inspect", path, error))?;
    if !metadata.is_file() {
        return Err(AppError::configuration(format!(
            "{} is not a regular file; operation did not complete",
            path.display()
        )));
    }

    Ok(metadata)
}

fn validate_metadata(path: &Path, expected: &fs::Metadata) -> Result<(), AppError> {
    let current = regular_file(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if current.dev() != expected.dev()
            || current.ino() != expected.ino()
            || current.mode() != expected.mode()
        {
            return Err(changed(path));
        }
    }

    #[cfg(not(unix))]
    if current.created().ok() != expected.created().ok()
        || current.permissions().readonly() != expected.permissions().readonly()
    {
        return Err(changed(path));
    }

    Ok(())
}

fn validate_source(logical: &Path, resolved: &Path) -> Result<(), AppError> {
    if fs::canonicalize(logical).map_err(|_| changed(logical))? != resolved {
        return Err(changed(logical));
    }
    regular_file(resolved)?;

    Ok(())
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut file = options
        .open(path)
        .map_err(|error| AppError::io("create", path, error))?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|error| AppError::io("write", path, error))
}

/// Canonicalize a project root: absolute, non-root, directory, UTF-8, readable.
/// Lives here (not `paths`) so `models` can call it without depending on `paths`.
pub fn canonical_project_directory(path: &Path) -> Result<PathBuf, AppError> {
    if !path.is_absolute() {
        return Err(AppError::validation("project path must be absolute"));
    }

    let root = fs::canonicalize(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            AppError::not_found(format!("project root not found: {}", path.display()))
        } else {
            AppError::io("resolve project", path, error)
        }
    })?;
    if root.parent().is_none() {
        return Err(AppError::validation(
            "project path must not be a filesystem root",
        ));
    }

    if !root.is_dir() {
        return Err(AppError::validation("project path must be a directory"));
    }

    if root.to_str().is_none() {
        return Err(AppError::validation("project path must be valid UTF-8"));
    }

    let mut entries =
        fs::read_dir(&root).map_err(|error| AppError::io("read project", &root, error))?;
    if let Some(entry) = entries.next() {
        entry.map_err(|error| AppError::io("read project", &root, error))?;
    }

    Ok(root)
}

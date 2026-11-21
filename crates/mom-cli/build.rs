fn main() {
    if std::env::var_os("CARGO_FEATURE_PUBLICATION_TEST").is_some()
        && std::env::var("PROFILE").as_deref() == Ok("release")
    {
        panic!("publication-test must not be enabled in release builds");
    }
    // R-001: read the product-neutral workspace version, not the desktop manifest.
    let manifest = std::path::Path::new("../../Cargo.toml");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let source = std::fs::read_to_string(manifest).expect("workspace manifest");
    let version = workspace_version(&source).expect("workspace.package version");
    println!("cargo:rustc-env=MOM_APP_VERSION={version}");
}

fn workspace_version(text: &str) -> Option<&str> {
    let section = text.split("\n[").find_map(|chunk| {
        let trimmed = chunk.trim_start_matches('[');
        trimmed
            .starts_with("workspace.package]")
            .then_some(trimmed.splitn(2, '\n').nth(1).unwrap_or(""))
    })?;
    section
        .lines()
        .find_map(|line| line.trim().strip_prefix("version = "))
        .map(|v| v.trim_matches('"'))
}

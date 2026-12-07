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

include!("../workspace-version.rs");

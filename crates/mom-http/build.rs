fn main() {
    // R-001: read the product-neutral workspace version, not the desktop manifest.
    let manifest = std::path::Path::new("../../Cargo.toml");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let text = std::fs::read_to_string(manifest).expect("workspace manifest");
    let version = workspace_version(&text).expect("workspace.package version");
    println!("cargo:rustc-env=MOM_APP_VERSION={version}");

    #[cfg(feature = "embedded-spa")]
    embed_spa();
}

fn workspace_version(text: &str) -> Option<&str> {
    // Find the [workspace.package] section and extract its version key.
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

#[cfg(feature = "embedded-spa")]
fn embed_spa() {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    use std::path::{Path, PathBuf};

    fn files(root: &Path, dir: &Path, found: &mut Vec<PathBuf>) {
        let mut entries = std::fs::read_dir(dir)
            .unwrap_or_else(|_| {
                panic!(
                    "Missing SPA build at {}; run npm run build first",
                    root.display()
                )
            })
            .map(|entry| entry.expect("SPA directory entry").path())
            .collect::<Vec<_>>();
        entries.sort();
        for path in entries {
            let ty = std::fs::symlink_metadata(&path)
                .expect("SPA asset metadata")
                .file_type();
            assert!(!ty.is_symlink(), "SPA assets must not be symlinks");
            if ty.is_dir() {
                files(root, &path, found);
            } else if ty.is_file() {
                found.push(path);
            }
        }
    }

    let root = Path::new("../../build")
        .canonicalize()
        .expect("Missing SPA build; run npm run build first");
    println!("cargo:rerun-if-changed={}", root.display());
    let index = std::fs::read_to_string(root.join("index.html")).expect("Missing SPA index.html");
    let scripts: Vec<_> = index.match_indices("<script>").collect();
    assert_eq!(
        scripts.len(),
        1,
        "SPA must have exactly one inline bootstrap script"
    );
    let after = &index[scripts[0].0 + "<script>".len()..];
    let script = after
        .split_once("</script>")
        .expect("Unclosed SPA bootstrap script")
        .0;
    let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(script.as_bytes()));
    let mut generated = format!(
        "pub const BOOTSTRAP_HASH: &str = {hash:?};\npub static ASSETS: &[(&str, &[u8])] = &[\n"
    );
    let mut paths = Vec::new();
    files(&root, &root, &mut paths);
    let mut references = 0;
    for (offset, _) in index.match_indices("/_app/") {
        let tail = &index[offset..];
        let end = tail
            .find(['"', '\'', '?', '#', ' ', '<', '>'])
            .expect("Unterminated SPA asset reference");
        let relative = &tail[1..end];
        assert!(
            !relative
                .split('/')
                .any(|part| part == "." || part == ".." || part.is_empty())
                && paths
                    .iter()
                    .any(|path| path.strip_prefix(&root).ok() == Some(Path::new(relative))),
            "SPA index references a missing or invalid asset: {relative}"
        );
        references += 1;
    }
    assert!(references > 0, "SPA index has no application assets");
    let output = Path::new(&std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("spa-inputs");
    std::fs::create_dir_all(&output).expect("create SPA snapshot directory");
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let relative = path
            .strip_prefix(&root)
            .expect("SPA asset outside root")
            .to_str()
            .expect("SPA asset path is not UTF-8")
            .replace('\\', "/");
        let bytes = std::fs::read(&path).expect("SPA asset changed during snapshot");
        if relative == "index.html" {
            assert_eq!(bytes, index.as_bytes(), "SPA index changed during snapshot");
        }
        let snapshot = output.join(format!("{:x}", Sha256::digest(&bytes)));
        std::fs::write(&snapshot, bytes).expect("snapshot SPA asset");
        generated.push_str(&format!(
            "({relative:?}, include_bytes!({:?})),\n",
            snapshot.to_str().expect("SPA snapshot path is not UTF-8")
        ));
    }
    generated.push_str("];\n");
    std::fs::write(
        Path::new(&std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("spa_assets.rs"),
        generated,
    )
    .expect("write SPA asset manifest");
}

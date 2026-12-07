// Shared by the `mom-http` and `mom-cli` build scripts via `include!`.
// Both read the product-neutral workspace version from the root manifest (R-001),
// so one definition keeps the two build scripts from drifting apart.

fn workspace_version(text: &str) -> Option<&str> {
    // Find the [workspace.package] section and extract its version key.
    let section = text.split("\n[").find_map(|chunk| {
        chunk
            .trim_start_matches('[')
            .strip_prefix("workspace.package]")
    })?;
    section
        .lines()
        .find_map(|line| line.trim().strip_prefix("version = "))
        .map(|v| v.trim_matches('"'))
}

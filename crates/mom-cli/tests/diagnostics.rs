//! Read-only doctor contract coverage.
//! ponytail: file-tree snapshots walk the tiny isolated HOME recursively; fine
//! for a handful of files, add a depth/size cap if fixtures ever grow.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn run_cli(home: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_opencode-mom-cli"))
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env_remove("OPENCODE_CONFIG")
        .env_remove("OPENCODE_CONFIG_DIR")
        .env_remove("OPENCODE_BIN")
        .env_remove("XDG_STATE_HOME")
        .output()
        .unwrap()
}

fn config_file(home: &std::path::Path) -> std::path::PathBuf {
    home.join(".config/opencode-mom/config.json")
}

fn snapshot_tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push((
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    std::fs::read(&path).unwrap(),
                ));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    out
}

fn assert_clean(output: &Output) {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn doctor_json_on_absent_home_reports_read_only_diagnostics() {
    let home = tempfile::tempdir().unwrap();
    let output = run_cli(home.path(), &["--json", "doctor"]);
    assert_clean(&output);

    let text = String::from_utf8_lossy(&output.stdout);
    let body: Value = serde_json::from_slice(output.stdout.as_slice()).unwrap();
    assert_eq!(body["ok"], true);
    let data = &body["data"];
    assert_eq!(data["configurationValid"], true);
    assert_eq!(
        Path::new(data["paths"]["applicationConfig"].as_str().unwrap()),
        home.path().join(".config/opencode-mom/config.json")
    );
    assert_eq!(
        Path::new(data["paths"]["opencodeConfig"].as_str().unwrap()),
        home.path().join(".config/opencode/opencode.json")
    );

    // OpenCode status is a read-only shared probe: never connected, no auth.
    let opencode = &data["opencode"];
    assert_eq!(opencode["connected"], false);
    assert_eq!(opencode["target"]["mode"], "shared");
    assert!(opencode["target"]["url"].is_null());
    assert_eq!(opencode["target"]["hasPassword"], false);
    assert!(opencode["url"].is_null());
    assert!(opencode["pid"].is_null());
    assert!(opencode["version"].is_null());

    // Only the binary path is reported; version/upgrade inspection is deferred.
    assert_eq!(data["installation"]["inspection"], "not_run");
    assert!(data["installation"]
        .as_object()
        .unwrap()
        .contains_key("binaryPath"));
    assert_eq!(data["proxy"]["state"], "not_started_in_this_invocation");
    assert_eq!(data["managementPortAvailability"], "unknown");

    let warnings = data["warnings"].as_array().unwrap();
    assert_eq!(
        warnings.len(),
        1,
        "doctor reports the local security warning"
    );
    let warnings = warnings
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("compromised same-user process")),
        "missing security warning: {warnings:?}"
    );

    assert!(!text.contains("secret-canary"), "doctor leaked a secret");
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        0,
        "read-only doctor must not create files"
    );
}

#[test]
fn doctor_never_spawns_opencode_bin_canary_and_keeps_home_clean() {
    let home = tempfile::tempdir().unwrap();
    let canary = home.path().join("opencode-canary");
    let marker = home.path().join("spawned.marker");
    let sentinel = "secret-canary-spawned";
    std::fs::write(
        &canary,
        format!(
            "#!/bin/sh\necho {sentinel} > {}\necho '{{\"pid\":1,\"version\":\"9.9.9\"}}'\n",
            marker.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&canary, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let before = snapshot_tree(home.path());

    let output = Command::new(env!("CARGO_BIN_EXE_opencode-mom-cli"))
        .args(["--json", "doctor"])
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("OPENCODE_BIN", &canary)
        .env_remove("OPENCODE_CONFIG")
        .env_remove("OPENCODE_CONFIG_DIR")
        .env_remove("XDG_STATE_HOME")
        .output()
        .unwrap();
    assert_clean(&output);

    let text = String::from_utf8_lossy(&output.stdout);
    let body: Value = serde_json::from_slice(output.stdout.as_slice()).unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(
        body["data"]["installation"]["binaryPath"],
        canary.to_str().unwrap()
    );
    assert_eq!(body["data"]["installation"]["inspection"], "not_run");
    assert_eq!(body["data"]["opencode"]["connected"], false);

    assert!(!marker.exists(), "doctor must not spawn OPENCODE_BIN");
    assert!(
        !text.contains(sentinel),
        "doctor leaked the canary's output"
    );
    assert_eq!(
        snapshot_tree(home.path()),
        before,
        "doctor must not change files"
    );
}

#[test]
fn doctor_permissions_report_present_read_only_and_unix_mode_or_windows_absence() {
    let home = tempfile::tempdir().unwrap();
    // Seed an application config so the permission probe has a present,
    // genuinely read-only target (no write bits) with a known mode on Unix.
    let config = config_file(home.path());
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, r#"{"groups":[],"projects":[],"state":{}}"#).unwrap();
    // Mark read-only on every platform so `readOnly` is true on Windows too.
    let mut readonly = std::fs::metadata(&config).unwrap().permissions();
    readonly.set_readonly(true);
    std::fs::set_permissions(&config, readonly).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Pin the exact mode on Unix; mode is not reported on Windows.
        std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o444)).unwrap();
    }

    let output = run_cli(home.path(), &["--json", "doctor"]);
    assert_clean(&output);
    let body: Value = serde_json::from_slice(output.stdout.as_slice()).unwrap();
    assert_eq!(body["ok"], true);
    let permissions = &body["data"]["permissions"];
    let mut keys: Vec<&str> = permissions
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["appDirectory", "applicationConfig", "serviceTarget"]);

    // applicationConfig is present (seeded 0444) and reported read-only with a
    // mode only on Unix; Windows must not carry a mode field.
    assert_eq!(permissions["applicationConfig"]["status"], "present");
    assert_eq!(permissions["applicationConfig"]["readOnly"], true);
    #[cfg(unix)]
    assert_eq!(permissions["applicationConfig"]["mode"], 0o444);
    #[cfg(not(unix))]
    assert!(permissions["applicationConfig"].get("mode").is_none());

    // Seeding config created the app directory, so it is present too. The
    // service target was never created and must stay missing.
    assert_eq!(permissions["serviceTarget"]["status"], "missing");
    assert!(permissions["serviceTarget"].get("readOnly").is_none());
    #[cfg(not(unix))]
    assert!(permissions["serviceTarget"].get("mode").is_none());
    assert_eq!(permissions["appDirectory"]["status"], "present");
    assert!(permissions["appDirectory"]["readOnly"].is_boolean());
    #[cfg(unix)]
    assert!(permissions["appDirectory"]["mode"].as_u64().is_some());
    #[cfg(not(unix))]
    assert!(permissions["appDirectory"].get("mode").is_none());
}

#[test]
fn doctor_permissions_are_all_missing_on_absent_home() {
    let home = tempfile::tempdir().unwrap();
    let output = run_cli(home.path(), &["--json", "doctor"]);
    assert_clean(&output);
    let body: Value = serde_json::from_slice(output.stdout.as_slice()).unwrap();
    let permissions = &body["data"]["permissions"];
    for key in ["applicationConfig", "serviceTarget", "appDirectory"] {
        assert_eq!(permissions[key]["status"], "missing", "{key}");
        assert!(permissions[key].get("readOnly").is_none(), "{key}");
        #[cfg(not(unix))]
        assert!(permissions[key].get("mode").is_none(), "{key}");
    }
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        0,
        "read-only doctor must not create files"
    );
}

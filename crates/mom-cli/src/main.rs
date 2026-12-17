use std::process::ExitCode;
mod runtime;

const HELP: &str = "opencode-mom-cli [--json] web [--port N]\nopencode-mom-cli [--json] doctor\n\nWeb serves the management console on loopback. Use --json to print its URL without opening a browser.";

#[tokio::main]
async fn main() -> ExitCode {
    let mut args: Vec<_> = std::env::args().skip(1).collect();
    let json = args.iter().any(|arg| arg == "--json");
    args.retain(|arg| arg != "--json" && arg != "--no-color");
    if args == ["--help"] || args == ["-h"] {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if args == ["--version"] {
        println!("opencode-mom-cli {}", env!("MOM_APP_VERSION"));
        return ExitCode::SUCCESS;
    }
    if matches!(args.first().map(String::as_str), Some("web")) {
        return web(&args, json).await;
    }
    if args != ["doctor"] {
        output_error(json, "validation_failed", "Invalid command; use --help");
        return ExitCode::from(2);
    }
    match doctor().await {
        Ok(body) => {
            if json {
                println!("{body}");
            } else if body["ok"] == true {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&body["data"]).expect("JSON value")
                );
            } else {
                eprintln!(
                    "{}",
                    body["error"]["message"]
                        .as_str()
                        .unwrap_or("Local management request failed")
                );
            }
            ExitCode::from(exit_code(&body))
        }
        Err(()) => {
            output_error(
                json,
                "service_unavailable",
                "Local management request failed",
            );
            ExitCode::from(6)
        }
    }
}

async fn web(args: &[String], json: bool) -> ExitCode {
    let port = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["web"] => 0,
        ["web", "--port", port] => match port.parse::<u16>() {
            Ok(port) => port,
            Err(_) => {
                output_error(json, "validation_failed", "Invalid port");
                return ExitCode::from(2);
            }
        },
        _ => {
            output_error(json, "validation_failed", "Invalid command; use --help");
            return ExitCode::from(2);
        }
    };
    #[cfg(unix)]
    let mut signals = match (
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()),
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()),
    ) {
        (Ok(interrupt), Ok(terminate)) => (interrupt, terminate),
        _ => {
            output_error(
                json,
                "service_unavailable",
                "Could not register shutdown signals",
            );
            return ExitCode::from(1);
        }
    };
    let paths = match mom_core::paths::ConfigPaths::from_environment() {
        Ok(paths) => paths,
        Err(_) => {
            output_error(json, "configuration_failed", "Configuration unavailable");
            return ExitCode::from(1);
        }
    };
    let mut runtime = match runtime::Runtime::start(paths, port).await {
        Ok(runtime) => runtime,
        Err(_) => {
            output_error(json, "service_unavailable", "Host startup failed");
            return ExitCode::from(6);
        }
    };
    let url = format!("http://127.0.0.1:{}/", runtime.address().port());
    if json {
        println!("{}", serde_json::json!({"ok":true,"data":{"url":url}}));
    } else {
        eprintln!("Management available at {url}");
        // Only the interactive mode opens a browser: `--json` is the machine
        // mode used by scripts and tests, and a launcher window there is noise.
        if open_browser(&url).is_err() {
            eprintln!("Browser launch failed; open the printed management URL manually");
        }
    }
    #[cfg(unix)]
    let interrupted =
        tokio::select! { _ = signals.0.recv() => true, _ = signals.1.recv() => false };
    #[cfg(not(unix))]
    let interrupted = {
        let _ = tokio::signal::ctrl_c().await;
        true
    };
    let cleanup = runtime.shutdown().await;
    let dispositions = runtime.work_dispositions();
    if dispositions[3] != 0 || dispositions[4] != 0 {
        ExitCode::from(7)
    } else if cleanup.is_err() {
        ExitCode::from(1)
    } else if interrupted {
        ExitCode::from(130)
    } else {
        ExitCode::SUCCESS
    }
}

fn open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("/usr/bin/open");
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(windows)]
    let mut command = {
        let mut command = std::process::Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    let mut child = command
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    // `web` must never block on a third-party launcher: `/usr/bin/open` can sit
    // in LaunchServices indefinitely, which would stall the SIGINT/SIGTERM
    // shutdown path behind it. Reap in a detached thread so no zombie is left.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn exit_code(body: &serde_json::Value) -> u8 {
    if matches!(
        body["outcome"]["disposition"].as_str(),
        Some("unknown" | "partial")
    ) {
        return 7;
    }
    if body["ok"] == true {
        return 0;
    }
    match body["error"]["code"].as_str() {
        Some("not_found") => 4,
        Some("references_blocked" | "busy" | "unsupported_capability") => 5,
        Some("validation_failed") => 3,
        Some("unauthenticated" | "forbidden" | "service_unavailable") => 6,
        _ => 1,
    }
}

fn output_error(json: bool, code: &str, message: &str) {
    if json {
        println!(
            "{}",
            serde_json::json!({"ok":false,"error":{"code":code,"message":message}})
        );
    } else {
        eprintln!("{message}");
    }
}

async fn doctor() -> Result<serde_json::Value, ()> {
    let paths = mom_core::paths::ConfigPaths::from_environment().map_err(|_| ())?;
    let mut listener =
        mom_http::listener::Listener::bind_with_owner(0, paths, None, std::sync::Arc::default())
            .await
            .map_err(|_| ())?;
    let port = listener.address.port();
    let Some(token) = listener.issue_token() else {
        listener.shutdown().await.map_err(|_| ())?;
        return Err(());
    };
    let result = async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|_| ())?;
        let response = client
            .get(format!("http://127.0.0.1:{port}/api/v1/doctor"))
            .bearer_auth(token)
            .send()
            .await;
        let body = match response {
            Ok(response) => response.json::<serde_json::Value>().await.map_err(|_| ()),
            Err(_) => Err(()),
        };
        match body {
            Ok(body) if body["ok"].is_boolean() => Ok(body),
            _ => Err(()),
        }
    }
    .await;
    let cleanup = listener.shutdown().await;
    let usage_cleanup =
        tokio::task::spawn_blocking(mom_core::opencode::token_usage::join_usage_workers).await;
    if !matches!(usage_cleanup, Ok(Ok(()))) {
        eprintln!("Token usage worker cleanup failed");
    }
    cleanup.map_err(|_| ())?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uncertain_mutation_outcomes_override_error_code_and_success() {
        for disposition in ["unknown", "partial"] {
            assert_eq!(
                exit_code(
                    &serde_json::json!({"ok":false,"error":{"code":"configuration_failed"},"outcome":{"disposition":disposition}})
                ),
                7
            );
        }
        assert_eq!(
            exit_code(&serde_json::json!({"ok":false,"error":{"code":"not_found"}})),
            4
        );
        assert_eq!(exit_code(&serde_json::json!({"ok":true,"data":null})), 0);
    }
}

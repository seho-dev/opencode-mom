use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use opencode_mom_tauri::document::write_file;
use opencode_mom_tauri::error::ErrorCode;
use opencode_mom_tauri::paths::ConfigPaths;
use opencode_mom_tauri::skills;
use serde_json::json;

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("opencode-mom-resources-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn paths(&self) -> ConfigPaths {
        ConfigPaths::with_resource_parts(
            self.0.clone(),
            None,
            None,
            self.0.join(".config"),
            self.0.join("cwd"),
        )
    }

    fn write(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.0.join(relative);
        write_file(&path, content.as_bytes()).unwrap();
        path
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn serve(
    responses: Vec<(&str, u16, String, Option<usize>)>,
) -> (String, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let prefix = format!("/catalog/{}", uuid::Uuid::new_v4());
    let url = format!("http://{}{prefix}/", listener.local_addr().unwrap());
    let responses = responses
        .into_iter()
        .map(|(path, status, body, length)| (path.to_owned(), (status, body, length)))
        .collect::<BTreeMap<_, _>>();
    let expected = responses.len();
    let handle = thread::spawn(move || {
        let mut requests = Vec::new();
        for _ in 0..expected {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            loop {
                let mut buffer = [0; 1024];
                let count = stream.read(&mut buffer).unwrap();
                assert_ne!(count, 0);
                request.extend_from_slice(&buffer[..count]);
                if request.windows(4).any(|part| part == b"\r\n\r\n") {
                    break;
                }
            }

            let request = String::from_utf8(request).unwrap();
            let path = format!(
                "/catalog{}",
                request
                    .split_whitespace()
                    .nth(1)
                    .unwrap()
                    .strip_prefix(&prefix)
                    .unwrap()
            );
            let (status, body, length) = responses.get(&path).unwrap();
            write!(
                stream,
                "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                length.unwrap_or(body.len())
            )
            .unwrap();
            requests.push(path);
        }
        requests
    });
    (url, handle)
}

fn configure_catalog(home: &Home, source: &str) {
    home.write(
        ".config/opencode/opencode.jsonc",
        &json!({"skills":[source]}).to_string(),
    );
}

fn assert_catalog_requests(mut actual: Vec<String>, expected: &[&str]) {
    assert_eq!(
        actual.first().map(String::as_str),
        Some("/catalog/index.json")
    );
    actual.sort();
    let mut expected = expected
        .iter()
        .map(|path| path.to_string())
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(actual, expected);
}

#[test]
fn http_catalog_fetches_only_skill_markdown_and_keeps_url_provenance() {
    let home = Home::new();
    home.write(".config/opencode/skills/SKILL.md", "filesystem copy");
    let index = json!({"skills":[
        {"name":"Remote","version":"1.0","files":["script.sh","assets/logo.png","SKILL.md"]},
        {"name":"Later","version":"1.0","files":["SKILL.md"]},
        {"name":"Flat","version":"1.0","files":["Flat.md","ignore.py"]},
        {"name":"NoEntry","version":"1.0","files":["readme.md"]},
    ]})
    .to_string();
    let (url, server) = serve(vec![
        ("/catalog/index.json", 200, index, None),
        ("/catalog/Remote/SKILL.md", 200, "earlier body".to_owned(), None),
        ("/catalog/Later/SKILL.md", 200, "---\nname: Remote Display\nmetadata:\n  opencode/autoinvoke: 'false'\n---\nremote body".to_owned(), None),
        ("/catalog/Flat/Flat.md", 200, "flat body".to_owned(), None),
    ]);
    configure_catalog(&home, &url);
    let list = skills::list(&home.paths()).unwrap();
    assert!(list.diagnostics.is_empty(), "{:?}", list.diagnostics);
    assert_eq!(list.data.len(), 2);
    let remote = list.data.iter().find(|entry| entry.id == "SKILL").unwrap();
    assert_eq!(remote.kind, skills::SkillKind::Remote);
    assert_eq!(remote.path, format!("{url}Later/SKILL.md"));
    assert_eq!(remote.source, url);
    assert_eq!(remote.name, "Remote Display");
    assert!(!remote.autoinvoke);
    assert!(remote.content.ends_with("remote body"));
    let flat = list.data.iter().find(|entry| entry.id == "Flat").unwrap();
    assert_eq!(flat.path, format!("{url}Flat/Flat.md"));
    assert_eq!(flat.source, url);
    assert_catalog_requests(
        server.join().unwrap(),
        &[
            "/catalog/index.json",
            "/catalog/Remote/SKILL.md",
            "/catalog/Later/SKILL.md",
            "/catalog/Flat/Flat.md",
        ],
    );
}

#[test]
fn get_named_skill_resolves_entry_file_id_and_fetches_only_the_requested_body() {
    let home = Home::new();
    let index = json!({"skills":[
        {"name":"Wanted","version":"1","files":["Wanted.md"]},
        {"name":"Unrelated","version":"1","files":["SKILL.md"]},
    ]})
    .to_string();
    let (url, server) = serve(vec![
        ("/catalog/index.json", 200, index, None),
        (
            "/catalog/Wanted/Wanted.md",
            200,
            "wanted body".to_owned(),
            None,
        ),
    ]);
    configure_catalog(&home, &url);
    let skill = skills::get(&home.paths(), "Wanted").unwrap();
    assert_eq!(skill.id, "Wanted");
    assert_eq!(skill.content, "wanted body");
    assert_eq!(skill.path, format!("{url}Wanted/Wanted.md"));
    assert_eq!(skill.source, url);
    assert_eq!(
        server.join().unwrap(),
        vec!["/catalog/index.json", "/catalog/Wanted/Wanted.md"]
    );
}

#[test]
fn get_root_skill_reads_all_matching_catalog_entries_and_later_sources_win() {
    let home = Home::new();
    home.write(".config/opencode/skills/SKILL.md", "filesystem copy");
    let index = json!({"skills":[
        {"name":"First","files":["SKILL.md"]},
        {"name":"Second","files":["SKILL.md"]},
        {"name":"Other","files":["Other.md"]},
    ]})
    .to_string();
    let (first_url, first_server) = serve(vec![
        ("/catalog/index.json", 200, index, None),
        ("/catalog/First/SKILL.md", 200, "first".to_owned(), None),
        ("/catalog/Second/SKILL.md", 200, "second".to_owned(), None),
    ]);
    let (last_url, last_server) = serve(vec![
        (
            "/catalog/index.json",
            200,
            json!({"skills":[{"name":"Final","files":["SKILL.md"]}]}).to_string(),
            None,
        ),
        ("/catalog/Final/SKILL.md", 200, "final".to_owned(), None),
    ]);
    home.write(
        ".config/opencode/opencode.jsonc",
        &json!({"skills":[first_url,last_url]}).to_string(),
    );
    let entry = skills::get(&home.paths(), "SKILL").unwrap();
    assert_eq!(entry.content, "final");
    assert_eq!(entry.path, format!("{last_url}Final/SKILL.md"));
    assert_eq!(entry.source, last_url);
    assert_catalog_requests(
        first_server.join().unwrap(),
        &[
            "/catalog/index.json",
            "/catalog/First/SKILL.md",
            "/catalog/Second/SKILL.md",
        ],
    );
    assert_eq!(
        last_server.join().unwrap(),
        vec!["/catalog/index.json", "/catalog/Final/SKILL.md"]
    );
}

#[test]
fn get_skill_reports_matching_http_winner_failures_and_ignores_unrelated_catalog_entries() {
    for (status, body, expected) in [
        (200, "---\nname: Broken\n", ErrorCode::ValidationFailed),
        (404, "missing", ErrorCode::ConfigurationFailed),
    ] {
        let home = Home::new();
        home.write(".config/opencode/skills/SKILL.md", "filesystem shadow");
        let index = json!({"skills":[
            {"name":"First","files":["SKILL.md"]},
            {"name":"Broken","files":["SKILL.md"]},
            {"name":"Unrelated","files":["Unrelated.md","../unsafe"]},
        ]})
        .to_string();
        let (url, server) = serve(vec![
            ("/catalog/index.json", 200, index, None),
            (
                "/catalog/First/SKILL.md",
                200,
                "HTTP shadow".to_owned(),
                None,
            ),
            ("/catalog/Broken/SKILL.md", status, body.to_owned(), None),
        ]);
        configure_catalog(&home, &url);
        let error = skills::get(&home.paths(), "SKILL").unwrap_err();
        assert_eq!(error.code, expected);
        assert!(error.message.contains(&format!("{url}Broken/SKILL.md")));
        assert_catalog_requests(
            server.join().unwrap(),
            &[
                "/catalog/index.json",
                "/catalog/First/SKILL.md",
                "/catalog/Broken/SKILL.md",
            ],
        );
    }

    let home = Home::new();
    home.write(".config/opencode/skills/Visible.md", "visible");
    let (url, server) = serve(vec![(
        "/catalog/index.json",
        200,
        json!({"skills":[{"name":"Other","files":["SKILL.md","../unsafe"]}]}).to_string(),
        None,
    )]);
    configure_catalog(&home, &url);
    assert_eq!(
        skills::get(&home.paths(), "Visible").unwrap().content,
        "visible"
    );
    assert_eq!(server.join().unwrap(), vec!["/catalog/index.json"]);
}

#[test]
fn get_skill_fails_honestly_when_http_index_cannot_rule_out_a_requested_override() {
    for (status, body) in [(404, "missing"), (200, "{broken")] {
        for local in [false, true] {
            let home = Home::new();
            if local {
                home.write(".config/opencode/skills/Wanted.md", "possible shadow");
            }

            let (url, server) = serve(vec![("/catalog/index.json", status, body.to_owned(), None)]);
            configure_catalog(&home, &url);
            let error = skills::get(&home.paths(), "Wanted").unwrap_err();
            assert_ne!(error.code, ErrorCode::NotFound);
            assert!(error.message.contains(&url));
            assert_eq!(server.join().unwrap(), vec!["/catalog/index.json"]);
        }
    }

    let home = Home::new();
    home.write("last/Wanted.md", "verified final winner");
    let (url, server) = serve(vec![(
        "/catalog/index.json",
        404,
        "missing".to_owned(),
        None,
    )]);
    home.write(
        ".config/opencode/opencode.jsonc",
        &json!({"skills":[url,"~/last"]}).to_string(),
    );
    assert_eq!(
        skills::get(&home.paths(), "Wanted").unwrap().content,
        "verified final winner"
    );
    assert_eq!(server.join().unwrap(), vec!["/catalog/index.json"]);
}

#[test]
fn inaccessible_skill_source_and_malformed_config_leave_successful_sources_visible() {
    let home = Home::new();
    home.write(".claude/skills/Visible.md", "visible");
    home.write("not-a-directory", "plain file");
    home.write(
        ".config/opencode/opencode.json",
        r#"{"skills":["~/not-a-directory"]}"#,
    );
    home.write(".config/opencode/opencode.jsonc", "{malformed");
    let list = skills::list(&home.paths()).unwrap();
    assert_eq!(list.data.len(), 1);
    assert_eq!(list.data[0].id, "Visible");
    assert_eq!(list.diagnostics.len(), 2);
}


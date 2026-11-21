//! Unit coverage for the private DTO helpers, which are intentionally not public.
//! Lives as a `#[cfg(test)]` child module so helpers stay crate-internal.

use super::*;
use serde_json::json;

#[test]
fn slugify_id_and_command_extraction() {
    assert_eq!(slugify_id("My Test Server"), "my-test-server");
    assert_eq!(slugify_id("Server.Name/123"), "server-name-123");
    assert!(slugify_id("   ").starts_with("srv-"));

    let mut config_arr = serde_json::Map::new();
    config_arr.insert(
        "command".to_string(),
        json!(["node", "index.js", "--port", "3000"]),
    );
    let extracted = extract_command(&config_arr).unwrap();
    assert_eq!(extracted, vec!["node", "index.js", "--port", "3000"]);

    let mut config_str = serde_json::Map::new();
    config_str.insert("command".to_string(), json!("npx"));
    config_str.insert(
        "args".to_string(),
        json!(["-y", "@modelcontextprotocol/server-filesystem"]),
    );
    let extracted_str = extract_command(&config_str).unwrap();
    assert_eq!(
        extracted_str,
        vec!["npx", "-y", "@modelcontextprotocol/server-filesystem"]
    );

    let empty_cfg = serde_json::Map::new();
    assert!(extract_command(&empty_cfg).is_err());
}

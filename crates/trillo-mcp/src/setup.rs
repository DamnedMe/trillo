//! How to connect an agent to Trillo: the commands and settings the user
//! copies, or that Trillo writes for them.

/// The command that adds Trillo to Claude Code (for every project).
pub fn claude_code(url: &str, token: &str) -> String {
    format!(
        "claude mcp add --scope user --transport http trillo {url} --header \"Authorization: Bearer {token}\""
    )
}

/// The block for Codex's `~/.codex/config.toml`.
pub fn codex(url: &str, token: &str) -> String {
    format!(
        "[mcp_servers.trillo]\nurl = \"{url}\"\nhttp_headers = {{ \"Authorization\" = \"Bearer {token}\" }}\n"
    )
}

/// The JSON most other agents take (Cursor, VS Code, Claude Desktop with a
/// bridge, Windsurf…): `{"mcpServers": {"trillo": …}}`.
pub fn json(url: &str, token: &str) -> String {
    let v = serde_json::json!({
        "mcpServers": {
            "trillo": {
                "type": "http",
                "url": url,
                "headers": {"Authorization": format!("Bearer {token}")},
            }
        }
    });
    serde_json::to_string_pretty(&v).expect("JSON always serialises")
}

/// The link that adds Trillo to Cursor in one click.
pub fn cursor_link(url: &str, token: &str) -> String {
    use base64::Engine as _;
    let config = serde_json::json!({
        "url": url,
        "headers": {"Authorization": format!("Bearer {token}")},
    });
    let encoded = base64::engine::general_purpose::STANDARD.encode(config.to_string());
    format!("cursor://anysphere.cursor-deeplink/mcp/install?name=trillo&config={encoded}")
}

/// The link that adds Trillo to VS Code in one click.
pub fn vscode_link(url: &str, token: &str) -> String {
    let config = serde_json::json!({
        "name": "trillo",
        "type": "http",
        "url": url,
        "headers": {"Authorization": format!("Bearer {token}")},
    });
    format!("vscode:mcp/install?{}", encode(&config.to_string()))
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Adds (or replaces) the `trillo` server in Codex's config file text.
pub fn codex_config(existing: &str, url: &str, token: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in existing.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            skipping = t == "[mcp_servers.trillo]" || t.starts_with("[mcp_servers.trillo.");
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !out.is_empty() && !out.ends_with("\n\n") {
        out.push('\n');
    }
    out.push_str(&codex(url, token));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_config_replaces_only_its_own_block() {
        let before = "model = \"o3\"\n\n[mcp_servers.trillo]\nurl = \"old\"\n\n[mcp_servers.altro]\nurl = \"x\"\n";
        let after = codex_config(before, "http://127.0.0.1:1/mcp", "t");
        assert!(after.contains("model = \"o3\""));
        assert!(after.contains("[mcp_servers.altro]\nurl = \"x\""));
        assert!(!after.contains("old"));
        assert_eq!(after.matches("[mcp_servers.trillo]").count(), 1);
        let parsed: toml::Value = toml::from_str(&after).unwrap();
        assert_eq!(
            parsed["mcp_servers"]["trillo"]["url"].as_str(),
            Some("http://127.0.0.1:1/mcp")
        );
    }

    #[test]
    fn commands_carry_the_token() {
        assert!(claude_code("u", "abc").contains("Bearer abc"));
        assert!(json("u", "abc").contains("Bearer abc"));
        assert!(vscode_link("u", "abc").starts_with("vscode:mcp/install?%7B"));
        assert!(cursor_link("u", "abc").contains("config="));
    }
}

//! Generates MCP client configuration snippets for the user to copy.
//! Daze never modifies external application config files directly.

use serde_json::json;

use crate::wire::{PORT_VARIABLE, TOKEN_VARIABLE};

/// Configuration snippets containing the client token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    /// Complete JSON configuration file (e.g., for Claude Desktop).
    pub config_file: String,
    /// Single server entry to paste into an existing `mcpServers` object.
    pub config_entry: String,
    /// POSIX shell command to register Daze in Claude Code.
    pub claude_code_command: String,
}

/// Builds configuration snippets for the helper binary at `helper`.
pub fn setup(helper: &str, token: &str, port: u16) -> Setup {
    let port = port.to_string();
    let server = json!({
        "command": helper,
        "env": { TOKEN_VARIABLE: token, PORT_VARIABLE: port },
    });
    let pretty = |value| format!("{value:#}");
    let entry = pretty(json!({ "daze": server }));
    // Strip outer braces so the entry can be pasted into an existing object.
    let entry: Vec<&str> = entry
        .lines()
        .filter(|line| line.starts_with(' '))
        .map(|line| &line[2..])
        .collect();
    Setup {
        config_file: pretty(json!({ "mcpServers": { "daze": server } })),
        config_entry: entry.join("\n"),
        // Place a flag between the last `--env` and `daze` so `--env` does not consume the server name.
        claude_code_command: format!(
            "claude mcp add --scope user --env {TOKEN_VARIABLE}={token} --env \
             {PORT_VARIABLE}={port} --transport stdio daze -- {}",
            quoted(helper)
        ),
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_with_quotes_and_spaces_survives_every_form() {
        let path = r#"/Volumes/My "Apps"/It's/Daze.app/Contents/Helpers/daze-mcp"#;
        let setup = setup(path, "daze_token", 47_653);
        let file: serde_json::Value = serde_json::from_str(&setup.config_file).unwrap();
        assert_eq!(file["mcpServers"]["daze"]["command"], path);
        assert_eq!(file["mcpServers"]["daze"]["env"]["DAZE_MCP_PORT"], "47653");
        let entry = format!("{{{}}}", setup.config_entry);
        let entry: serde_json::Value = serde_json::from_str(&entry).unwrap();
        assert_eq!(entry["daze"], file["mcpServers"]["daze"]);

        // Verify how a POSIX shell parses the generated command.
        let script = setup
            .claude_code_command
            .replace("claude ", "printf '%s\\n' ");
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .output();
        let words = String::from_utf8(output.unwrap().stdout).unwrap();
        let words: Vec<&str> = words.lines().collect();
        assert_eq!(words[words.len() - 3..], ["daze", "--", path]);
        assert!(words.contains(&"DAZE_MCP_TOKEN=daze_token"));
    }
}

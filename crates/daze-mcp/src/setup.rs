//! The text that connects a client. Daze never changes another app's files: the user copies this.

use serde_json::json;

use crate::wire::{PORT_VARIABLE, TOKEN_VARIABLE};

/// How a client is told about Daze. Each text contains the token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    /// A whole configuration file, as Claude Desktop and many others take it.
    pub config_file: String,
    /// Only Daze's entry, for a file that lists other servers already.
    pub config_entry: String,
    /// The command that adds Daze to Claude Code, for a POSIX shell.
    pub claude_code_command: String,
}

/// `helper` is the full path of the helper inside Daze.app.
pub fn setup(helper: &str, token: &str, port: u16) -> Setup {
    let port = port.to_string();
    let server = json!({
        "command": helper,
        "env": { TOKEN_VARIABLE: token, PORT_VARIABLE: port },
    });
    let pretty = |value| format!("{value:#}");
    let entry = pretty(json!({ "daze": server }));
    // Without the outer braces, to paste between others.
    let entry: Vec<&str> = entry
        .lines()
        .filter(|line| line.starts_with(' '))
        .map(|line| &line[2..])
        .collect();
    Setup {
        config_file: pretty(json!({ "mcpServers": { "daze": server } })),
        config_entry: entry.join("\n"),
        // An option has to stand between the last `--env` and the name, which is otherwise read
        // as another variable.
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

        // What a shell makes of the command.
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

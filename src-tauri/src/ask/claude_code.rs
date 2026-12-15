//! Claude Code as the Ask panel's model (ADR-0036): the panel starts the `claude` installed on this
//! machine, as the VS Code extension does, so the answer uses the sign-in Claude Code already has
//! and needs no API key. Claude Code runs the tool loop itself; its only tools are the ones of
//! `quarry-mcp` (ADR-0034), started for the tab's connection alone.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use super::{AskEvent, MAX_CALLS, system_prompt, tool_specs};
use crate::domain::Connection;
use crate::error::{AppError, AppResult};
use crate::mcp::CONNECTION_ENV;

/// The MCP server's name in the configuration given to Claude Code; its tools are `mcp__quarry__*`.
const SERVER: &str = "quarry";

/// Where the two programs are. `None` looks them up; tests name stand-ins.
#[derive(Default)]
pub(super) struct Cli {
    pub claude: Option<PathBuf>,
    pub mcp: Option<PathBuf>,
}

fn failed(what: impl std::fmt::Display) -> AppError {
    AppError::Invalid(format!("Claude Code: {what}"))
}

fn find_claude() -> AppResult<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let name = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    std::env::split_paths(&path)
        // An app started from the Dock has no shell PATH: the places the installers use.
        .chain(
            home.iter()
                .flat_map(|h| [h.join(".local/bin"), h.join(".claude/local")]),
        )
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .ok_or_else(|| {
            failed("it was not found on this machine. Install it and sign in by running `claude` once, or choose the Claude API in the Ask settings")
        })
}

fn find_mcp() -> AppResult<PathBuf> {
    let name = if cfg!(windows) {
        "quarry-mcp.exe"
    } else {
        "quarry-mcp"
    };
    std::env::current_exe()?
        .parent()
        .map(|dir| dir.join(name))
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            failed(
                "quarry-mcp is not next to the app (in development: cargo build --bin quarry-mcp)",
            )
        })
}

/// The text of a tool result, which is a string or a list of text blocks.
fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

impl Cli {
    /// Asks Claude Code `question` about `conn`. Dropping the future kills Claude Code, and with
    /// it the MCP server and the statement it may be running.
    pub async fn run(
        &self,
        conn: &Connection,
        model: &str,
        question: &str,
        emit: &(dyn Fn(AskEvent) + Send + Sync),
    ) -> AppResult<()> {
        let claude = match &self.claude {
            Some(p) => p.clone(),
            None => find_claude()?,
        };
        let mcp = match &self.mcp {
            Some(p) => p.clone(),
            None => find_mcp()?,
        };
        let prefix = format!("mcp__{SERVER}__");
        let allowed: Vec<String> = tool_specs(conn.ai_access)
            .iter()
            .map(|t| format!("{prefix}{}", t.name))
            .collect();
        let servers = json!({"mcpServers": {SERVER: {
            "command": mcp,
            "args": [],
            // The server refuses every other connection, whatever the model asks for.
            "env": {CONNECTION_ENV: conn.id},
        }}});
        let system = format!(
            "{}\n\nEvery tool takes a `connection`: always pass \"{}\".",
            system_prompt(conn),
            conn.id
        );
        // An empty directory: no project settings, no CLAUDE.md, nothing to read.
        let cwd = std::env::temp_dir().join("quarry-ask");
        std::fs::create_dir_all(&cwd)?;

        let mut command = Command::new(&claude);
        command
            .args(["-p", "--output-format", "stream-json", "--verbose"])
            .args(["--include-partial-messages", "--no-session-persistence"])
            // Only Quarry's read-only server: none of the user's other MCP servers, no built-in
            // tool (no shell, no files, no web), no hooks or permissions from their settings.
            .args(["--strict-mcp-config", "--mcp-config", &servers.to_string()])
            .args(["--tools", "", "--setting-sources", ""])
            .args(["--permission-mode", "dontAsk"])
            .args(["--allowedTools", &allowed.join(",")])
            .args(["--system-prompt", &system]);
        if !model.is_empty() {
            command.args(["--model", model]);
        }
        let mut child = command
            .current_dir(&cwd)
            // The sign-in Claude Code has, not a key or another address from the environment:
            // a key would be billed as API use, an address would send the data elsewhere.
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("ANTHROPIC_AUTH_TOKEN")
            .env_remove("ANTHROPIC_BASE_URL")
            .env_remove("CLAUDECODE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| failed(format!("could not start {} ({e})", claude.display())))?;

        // The question goes in on stdin, so nothing in it can be read as an option.
        let mut stdin = child.stdin.take().expect("piped");
        stdin.write_all(question.as_bytes()).await?;
        drop(stdin);
        let mut errors = child.stderr.take().expect("piped");
        let stderr = tokio::spawn(async move {
            let mut text = String::new();
            let _ = errors.read_to_string(&mut text).await;
            text
        });

        let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
        // Tool calls waiting for their result, by id.
        let mut calls: HashMap<String, (String, Value)> = HashMap::new();
        let mut made = 0;
        let mut streamed = false;
        while let Some(line) = lines.next_line().await? {
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let blocks = || event["message"]["content"].as_array().into_iter().flatten();
            match event["type"].as_str().unwrap_or_default() {
                "system" if event["subtype"] == "init" => {
                    // Fail closed: if this Claude Code did not honour the flags above, stop
                    // before the question is sent.
                    let tools = event["tools"].as_array().into_iter().flatten();
                    if let Some(extra) = tools
                        .filter_map(Value::as_str)
                        .find(|t| !t.starts_with(&prefix))
                    {
                        return Err(failed(format!(
                            "it started with the tool {extra}, which Quarry did not offer; nothing was sent"
                        )));
                    }
                }
                "stream_event" => {
                    let delta = &event["event"]["delta"];
                    if let (Some("text_delta"), Some(text)) =
                        (delta["type"].as_str(), delta["text"].as_str())
                    {
                        streamed = true;
                        emit(AskEvent::Text { text: text.into() });
                    }
                }
                "assistant" => {
                    for block in blocks() {
                        match block["type"].as_str() {
                            Some("tool_use") => {
                                made += 1;
                                if made > MAX_CALLS {
                                    return Err(failed(format!(
                                        "stopped: the model made more than {MAX_CALLS} tool calls"
                                    )));
                                }
                                let name = block["name"].as_str().unwrap_or_default();
                                calls.insert(
                                    block["id"].as_str().unwrap_or_default().into(),
                                    (
                                        name.strip_prefix(&prefix).unwrap_or(name).into(),
                                        block["input"].clone(),
                                    ),
                                );
                            }
                            // Normally already streamed piece by piece.
                            Some("text") if !streamed => emit(AskEvent::Text {
                                text: block["text"].as_str().unwrap_or_default().into(),
                            }),
                            _ => {}
                        }
                    }
                    streamed = false;
                }
                "user" => {
                    for block in blocks().filter(|b| b["type"] == "tool_result") {
                        let id = block["tool_use_id"].as_str().unwrap_or_default();
                        if let Some((name, input)) = calls.remove(id) {
                            let error =
                                (block["is_error"] == true).then(|| text_of(&block["content"]));
                            emit(AskEvent::Tool { name, input, error });
                        }
                    }
                }
                "result" => {
                    return if event["is_error"] == true {
                        Err(failed(
                            event["result"]
                                .as_str()
                                .or(event["subtype"].as_str())
                                .unwrap_or("it reported an error"),
                        ))
                    } else {
                        Ok(())
                    };
                }
                _ => {}
            }
        }
        let status = child.wait().await?;
        let said = stderr.await.unwrap_or_default();
        let said: String = said.trim().chars().take(400).collect();
        Err(failed(format!(
            "it ended without an answer ({status}){}{said}. If it is not signed in, run `claude` in a terminal once",
            if said.is_empty() { "" } else { ": " }
        )))
    }
}

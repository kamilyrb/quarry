//! Claude Code as the Ask panel's model (ADR-0036): the panel starts the `claude` installed on this
//! machine, as the VS Code extension does, so the answer uses the sign-in Claude Code already has
//! and needs no API key. Claude Code runs the tool loop itself; its only tools are the ones of
//! `quarry-mcp` (ADR-0034), started for the tab's connection alone.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use super::{AskEvent, MAX_CALLS, system_prompt, tool_specs};
use crate::domain::Connection;
use crate::error::{AppError, AppResult};
use crate::mcp::Tools;

/// The MCP server's name in the configuration given to Claude Code; its tools are `mcp__quarry__*`.
const SERVER: &str = "quarry";

/// Where the two programs are. `None` looks them up; tests name stand-ins.
#[derive(Default)]
pub(super) struct Cli {
    pub claude: Option<PathBuf>,
    pub mcp: Option<PathBuf>,
    /// The directory Claude Code runs in: the app's own, so nobody else can put files there.
    pub cwd: PathBuf,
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
    /// Asks Claude Code `question` about `conn`. Dropping the future kills Claude Code and closes
    /// the socket its tools are served on; the caller cancels the statement that may be running.
    pub async fn run(
        &self,
        tools: &Arc<Tools>,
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
        // The id binds the MCP server to the connection: nothing that could be empty or expanded.
        if conn.id.is_empty()
            || !conn
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(failed("this connection's id cannot be passed to it"));
        }
        let prefix = format!("mcp__{SERVER}__");
        let allowed: Vec<String> = tool_specs(conn.ai_access)
            .iter()
            .map(|t| format!("{prefix}{}", t.name))
            .collect();
        // The tools are served here, in the app, for this connection alone; Claude Code only gets
        // a pipe to them. So the keychain is read by the app (once, cached) and by nothing else.
        let socket = Socket::open(tools.clone(), conn.id.clone())?;
        let servers = json!({"mcpServers": {SERVER: {
            "command": mcp,
            "args": ["--connect", socket.path],
        }}});
        let system = format!(
            "{}\n\nEvery tool takes a `connection`: always pass \"{}\".",
            system_prompt(conn),
            conn.id
        );
        // An empty directory: no project settings, no CLAUDE.md, nothing to read.
        std::fs::create_dir_all(&self.cwd)?;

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
        // The sign-in Claude Code has, not what the environment says: a key there would be billed
        // as API use; another backend, address, account or telemetry target would send the data
        // somewhere the panel does not show.
        for (name, _) in std::env::vars_os() {
            let name_text = name.to_string_lossy().to_uppercase();
            if ["ANTHROPIC_", "CLAUDE", "OTEL_"]
                .iter()
                .any(|p| name_text.starts_with(p))
                || name_text == "NODE_OPTIONS"
            {
                command.env_remove(&name);
            }
        }
        let mut child = command
            .current_dir(&self.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| failed(format!("could not start {} ({e})", claude.display())))?;

        // The question goes in on stdin, so nothing in it can be read as an option.
        let mut stdin = child.stdin.take().expect("piped");
        // A Claude Code that already exited is reported from its output below, not as a broken pipe.
        let _ = stdin.write_all(question.as_bytes()).await;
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
        let mut checked = false;
        while let Some(line) = lines.next_line().await? {
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let blocks = || event["message"]["content"].as_array().into_iter().flatten();
            let kind = event["type"].as_str().unwrap_or_default();
            if !checked && matches!(kind, "stream_event" | "assistant" | "user" | "result") {
                return Err(failed(
                    "it answered before saying which tools it has; stopped",
                ));
            }
            match kind {
                "system" if event["subtype"] == "init" => {
                    // Fail closed: a Claude Code that did not honour the flags above is killed
                    // before it can use a tool. (The question may already be on its way.)
                    let ours = |t: &Value| t.as_str().is_some_and(|t| t.starts_with(&prefix));
                    let only_ours = event["tools"]
                        .as_array()
                        .is_some_and(|tools| tools.iter().all(ours));
                    let one_server = event["mcp_servers"]
                        .as_array()
                        .is_none_or(|servers| servers.len() <= 1);
                    if !only_ours || !one_server {
                        return Err(failed(format!(
                            "it started with tools or MCP servers Quarry did not offer ({}); stopped before it could use them",
                            event["tools"]
                        )));
                    }
                    checked = true;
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

/// A socket in a directory of its own that only this user can enter, served until dropped.
pub(super) struct Socket {
    dir: PathBuf,
    pub path: PathBuf,
    serving: tokio::task::JoinHandle<()>,
}

impl Socket {
    #[cfg(unix)]
    pub fn open(tools: Arc<Tools>, connection: String) -> AppResult<Self> {
        use std::os::unix::fs::DirBuilderExt;

        // Short (a socket path has ~100 bytes) and unguessable; creating it fails if it exists.
        let name = uuid::Uuid::new_v4().simple().to_string();
        let dir = std::env::temp_dir().join(format!("quarry-{}", &name[..12]));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let path = dir.join("mcp");
        let listener = tokio::net::UnixListener::bind(&path).map_err(|e| {
            let _ = std::fs::remove_dir(&dir);
            failed(format!("could not open {} ({e})", path.display()))
        })?;
        let serving = tokio::spawn(async move {
            // Owned by this task, so the connections end with it when the socket is dropped.
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                connections.spawn(crate::mcp::serve_on(
                    tools.clone(),
                    connection.clone(),
                    stream,
                ));
            }
        });
        Ok(Self { dir, path, serving })
    }

    #[cfg(not(unix))]
    fn open(_: Arc<Tools>, _: String) -> AppResult<Self> {
        // shortcut: no named-pipe transport yet; add one when Windows is a target for the panel.
        Err(failed(
            "it is not supported on this system yet; choose the Claude API in the Ask settings",
        ))
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.serving.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

//! SSH tunnels through a group's bastion (ADR-0028), with the system `ssh` client: the user's
//! ~/.ssh/config, agent, keys and known_hosts apply as in a terminal.
//!
//! No local port is ever opened. Every PostgreSQL connection (the session, its metadata connection,
//! a reconnect, a cancel request) runs its own `ssh -W <db host>:<port>` and speaks to the database
//! over that process's stdin / stdout. So no other local process can reach or take over the tunnel,
//! and when the app goes away its pipes close and ssh exits by itself (db-safety-reviewer).
//! Host keys are always verified (`StrictHostKeyChecking=yes`), nothing is asked interactively
//! (`BatchMode`), and the agent and X11 are never forwarded to the bastion.

use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::error::{AppError, AppResult};

const STDERR_KEEP: usize = 4096;
const MESSAGE_MAX: usize = 300;

/// A validated bastion and database address; opens one ssh stream per PostgreSQL connection.
#[derive(Debug, Clone)]
pub struct SshRoute {
    /// The bastion as configured on the group, for display.
    pub target: String,
    destination: String,
    forward: String,
}

/// A stream through one `ssh -W` process; dropping it ends the process.
pub struct SshStream {
    stdout: ChildStdout,
    stdin: ChildStdin,
    /// Taken on drop; see `Drop`.
    child: Option<Child>,
    stderr: Arc<Mutex<String>>,
}

impl std::fmt::Debug for SshStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SshStream")
    }
}

fn bad_target(target: &str) -> AppError {
    AppError::Invalid(format!(
        "'{target}' is not an SSH host; use host, user@host or user@host:port"
    ))
}

/// The bastion as an ssh destination: an alias or `[user@]host`, optionally `:port`
/// (`ssh://[user@]host:port`). Option-like or odd input is refused: it reaches a command line.
pub fn destination(target: &str) -> AppResult<String> {
    let t = target.trim();
    if t.is_empty()
        || t.matches('@').count() > 1
        || !t
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-@:".contains(c))
    {
        return Err(bad_target(target));
    }
    let (userhost, port) = match t.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => {
            let port: u16 = p.parse().map_err(|_| bad_target(target))?;
            (h, Some(port))
        }
        Some(_) => return Err(bad_target(target)),
        None => (t, None),
    };
    // Neither part may look like an option (a ProxyCommand could pass %h / %r on to another tool).
    let (user, host) = match userhost.split_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, userhost),
    };
    if host.is_empty()
        || host.starts_with('-')
        || user.is_some_and(|u| u.is_empty() || u.starts_with('-'))
    {
        return Err(bad_target(target));
    }
    Ok(match port {
        Some(p) => format!("ssh://{userhost}:{p}"),
        None => userhost.to_string(),
    })
}

/// The database address as seen from the bastion, for `-W`: a name or an IP address (IPv6 bracketed).
fn forward(host: &str, port: u16) -> AppResult<String> {
    let h = host.trim();
    if h.is_empty()
        || h.starts_with('-')
        || !h
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-:".contains(c))
    {
        return Err(AppError::Invalid(format!(
            "'{host}' cannot be reached through a tunnel"
        )));
    }
    Ok(if h.contains(':') {
        format!("[{h}]:{port}")
    } else {
        format!("{h}:{port}")
    })
}

pub(crate) fn ssh_args(forward: &str, destination: &str) -> Vec<String> {
    // -a / -x: never forward the agent or X11 to the bastion, whatever the user's config says.
    let mut args: Vec<String> = ["-a", "-x", "-T"].map(String::from).to_vec();
    for opt in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ForwardAgent=no",
        "ForwardX11=no",
        "ClearAllForwardings=yes",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        "ConnectTimeout=10",
        "ControlMaster=no",
        "ControlPath=none",
        "PermitLocalCommand=no",
    ] {
        args.push("-o".into());
        args.push(opt.into());
    }
    args.push("-W".into());
    args.push(forward.into());
    args.push("--".into());
    args.push(destination.into());
    args
}

/// Tests replace `ssh` with a stand-in that relays to the database directly (no sshd needed).
#[cfg(test)]
pub static SSH_PROGRAM: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// The system client by absolute path where it is known, so nothing earlier on PATH (or, on
/// Windows, in the application's own folder) stands in for it.
fn ssh_program() -> std::path::PathBuf {
    #[cfg(test)]
    if let Some(p) = SSH_PROGRAM
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return p;
    }
    #[cfg(unix)]
    for p in [
        "/usr/bin/ssh",
        "/usr/local/bin/ssh",
        "/opt/homebrew/bin/ssh",
    ] {
        if std::path::Path::new(p).exists() {
            return p.into();
        }
    }
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        let p = std::path::Path::new(&root).join(r"System32\OpenSSH\ssh.exe");
        if p.exists() {
            return p;
        }
    }
    "ssh".into()
}

impl SshRoute {
    pub fn new(target: &str, db_host: &str, db_port: u16) -> AppResult<SshRoute> {
        Ok(SshRoute {
            target: target.trim().to_string(),
            destination: destination(target)?,
            forward: forward(db_host, db_port)?,
        })
    }

    pub fn open(&self) -> AppResult<SshStream> {
        let mut child = Command::new(ssh_program())
            .args(ssh_args(&self.forward, &self.destination))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| AppError::Tunnel(format!("could not start ssh: {e}")))?;
        let stderr = Arc::new(Mutex::new(String::new()));
        if let Some(mut err) = child.stderr.take() {
            let sink = stderr.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 512];
                while let Ok(n) = err.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let mut s = sink.lock().unwrap_or_else(|e| e.into_inner());
                    if s.len() < STDERR_KEEP {
                        s.push_str(&String::from_utf8_lossy(&buf[..n]));
                    }
                }
            });
        }
        let (Some(stdout), Some(stdin)) = (child.stdout.take(), child.stdin.take()) else {
            return Err(AppError::Tunnel("ssh started without pipes".into()));
        };
        Ok(SshStream {
            stdout,
            stdin,
            child: Some(child),
            stderr,
        })
    }
}

impl SshStream {
    /// A handle to read ssh's messages after the stream itself went to tokio-postgres.
    pub fn messages(&self) -> Arc<Mutex<String>> {
        self.stderr.clone()
    }
}

impl Drop for SshStream {
    /// Our end closes (stdin EOF), so ssh delivers what is still in flight (a cancel request) and
    /// exits on its own; if it has not within 5 seconds, it is killed. Without a runtime (the app
    /// is exiting) it is killed right away.
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn(async move {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(5), child.wait()).await;
                // Dropped here: `kill_on_drop` ends it if it is still running.
            });
        }
    }
}

impl AsyncRead for SshStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl AsyncWrite for SshStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

/// The last line ssh wrote, shortened, with a hint for an unknown host key.
pub fn describe(messages: &Mutex<String>) -> Option<String> {
    let err = messages.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let line = err.trim().lines().last()?.trim().to_string();
    let mut msg: String = line.chars().take(MESSAGE_MAX).collect();
    if msg.contains("Host key verification failed") {
        msg.push_str(
            " Connect once with ssh in a terminal to check and accept the bastion's host key.",
        );
    }
    Some(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_are_checked_before_they_reach_a_command_line() {
        assert_eq!(destination("bastion.internal").unwrap(), "bastion.internal");
        assert_eq!(destination(" kamil@bastion ").unwrap(), "kamil@bastion");
        assert_eq!(
            destination("kamil@bastion:2222").unwrap(),
            "ssh://kamil@bastion:2222"
        );
        assert_eq!(destination("prod-jump").unwrap(), "prod-jump");
        for bad in [
            "",
            "-oProxyCommand=touch /tmp/x",
            "k@-x",
            "-k@bastion",
            "bastion -oProxyCommand=x",
            "a@b@c",
            "@bastion",
            "kamil@",
            "bastion:port",
            "bastion:99999",
            "bastion;rm",
            "bastion$(x)",
            "b%hx",
            "b\u{0}x",
        ] {
            assert!(destination(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn forwards_and_arguments() {
        assert_eq!(forward("db.internal", 5432).unwrap(), "db.internal:5432");
        assert_eq!(forward("fd00::5", 5432).unwrap(), "[fd00::5]:5432");
        assert!(forward("-x", 1).is_err());
        assert!(forward("db internal", 1).is_err());
        let args = ssh_args("db.internal:5432", "kamil@bastion");
        for opt in [
            "StrictHostKeyChecking=yes",
            "BatchMode=yes",
            "ForwardAgent=no",
        ] {
            assert!(args.contains(&opt.to_string()), "{opt}");
        }
        assert!(args.contains(&"-a".to_string()) && !args.contains(&"-L".to_string()));
        assert_eq!(
            &args[args.len() - 4..],
            ["-W", "db.internal:5432", "--", "kamil@bastion"]
        );
    }
}

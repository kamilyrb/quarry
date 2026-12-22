//! Database auth proxies the app starts for a connection (ADR-0038): Google's AlloyDB Auth Proxy
//! and Cloud SQL Auth Proxy, with the user's own Google sign-in.
//!
//! Like the SSH tunnel (ADR-0028), no local TCP port is opened. Each session starts its own proxy,
//! listening on a Unix socket in a directory only this user can enter, and the proxy is killed
//! when the session goes away. The command line is built here from a known program and a checked
//! instance name: the workspace file never supplies a command.
//!
//! A proxy does not notice that its parent is gone, so it runs under a small watchdog that holds a
//! pipe from the app: when the pipe closes (the session is dropped, or the app or the MCP server
//! ends in any way, a crash included) the watchdog kills the proxy.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, ChildStdin, Command};

use crate::error::{AppError, AppResult};

const OUTPUT_KEEP: usize = 4096;
const MESSAGE_MAX: usize = 300;
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// Runs "$@" (the proxy) and kills it when stdin, the pipe from the app, closes. The shell exits
/// with the proxy, so a proxy that stops by itself is seen at once. The words after the script are
/// passed as arguments, never parsed by the shell.
const WATCHDOG: &str = r#"exec 3<&0
"$@" 3<&- &
p=$!
(cat <&3 >/dev/null 2>&1; kill "$p" 2>/dev/null) >/dev/null 2>&1 &
exec 3<&-
wait "$p""#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProxyKind {
    Alloydb,
    CloudSql,
}

/// How the proxy reaches the instance. Each proxy has its own default (AlloyDB: private, Cloud
/// SQL: public), so the choice is always stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyNetwork {
    Public,
    Private,
    Psc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxySetting {
    pub kind: ProxyKind,
    /// AlloyDB: `projects/P/locations/R/clusters/C/instances/I`. Cloud SQL: `project:region:instance`.
    pub instance: String,
    pub network: ProxyNetwork,
}

fn name_part(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

impl ProxySetting {
    pub fn label(&self) -> &'static str {
        match self.kind {
            ProxyKind::Alloydb => "AlloyDB Auth Proxy",
            ProxyKind::CloudSql => "Cloud SQL Auth Proxy",
        }
    }

    fn program(&self) -> &'static str {
        match self.kind {
            ProxyKind::Alloydb => "alloydb-auth-proxy",
            ProxyKind::CloudSql => "cloud-sql-proxy",
        }
    }

    /// The instance name reaches a command line and carries the proxy's own `?option=` syntax, so
    /// only the documented shape is accepted: lower-case names, digits and dashes.
    pub fn validate(&self) -> AppResult<()> {
        let parts: Vec<&str> = self.instance.split(['/', ':']).collect();
        let ok = match self.kind {
            ProxyKind::Alloydb => {
                !self.instance.contains(':')
                    && parts.len() == 8
                    && [parts[0], parts[2], parts[4], parts[6]]
                        == ["projects", "locations", "clusters", "instances"]
                    && [parts[1], parts[3], parts[5], parts[7]]
                        .iter()
                        .all(|p| name_part(p))
            }
            ProxyKind::CloudSql => {
                !self.instance.contains('/')
                    && parts.len() == 3
                    && parts.iter().all(|p| name_part(p))
            }
        };
        if ok {
            return Ok(());
        }
        Err(AppError::Invalid(match self.kind {
            ProxyKind::Alloydb => format!(
                "'{}' is not an AlloyDB instance; use projects/PROJECT/locations/REGION/clusters/CLUSTER/instances/INSTANCE",
                self.instance
            ),
            ProxyKind::CloudSql => format!(
                "'{}' is not a Cloud SQL instance; use project:region:instance",
                self.instance
            ),
        }))
    }

    fn args(&self, socket_dir: &Path) -> Vec<String> {
        // The proxy puts `.s.PGSQL.5432` into this directory, where the PostgreSQL client looks.
        let mut args = vec![format!(
            "{}?unix-socket-path={}",
            self.instance,
            socket_dir.display()
        )];
        match (self.kind, self.network) {
            (ProxyKind::Alloydb, ProxyNetwork::Public) => args.push("--public-ip".into()),
            (ProxyKind::CloudSql, ProxyNetwork::Private) => args.push("--private-ip".into()),
            (_, ProxyNetwork::Psc) => args.push("--psc".into()),
            // Each proxy's own default.
            (ProxyKind::Alloydb, ProxyNetwork::Private)
            | (ProxyKind::CloudSql, ProxyNetwork::Public) => {}
        }
        args
    }
}

/// Tests replace the proxy with a stand-in that relays to the test database.
#[cfg(test)]
pub static PROXY_PROGRAM: Mutex<Option<PathBuf>> = Mutex::new(None);
/// One test at a time may replace the program.
#[cfg(test)]
pub static PROXY_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Where the installers put the proxies, before PATH: an app started from the Dock has no shell
/// PATH, and a name earlier on PATH should not stand in for an installed proxy.
fn find_program(name: &str) -> AppResult<PathBuf> {
    #[cfg(test)]
    if let Some(p) = PROXY_PROGRAM
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
    {
        return Ok(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    ["/usr/local/bin", "/opt/homebrew/bin"]
        .map(PathBuf::from)
        .into_iter()
        .chain(home.iter().map(|h| h.join("google-cloud-sdk/bin")))
        .chain(std::env::split_paths(&path))
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
        .ok_or_else(|| {
            AppError::Proxy(format!(
                "{name} was not found on this machine. Install it, then connect again"
            ))
        })
}

/// One running proxy. Dropping it ends the process and removes its socket directory.
pub struct Proxy {
    dir: PathBuf,
    child: Child,
    /// The watchdog's pipe: closing it (on drop, or when this process ends) kills the proxy.
    alive: Option<ChildStdin>,
    output: Arc<Mutex<String>>,
}

impl std::fmt::Debug for Proxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Proxy")
    }
}

/// Keeps the end of what the proxy prints (it explains a failed start or a refused sign-in), and
/// keeps reading so the proxy never blocks on a full pipe.
fn keep_output(mut from: impl AsyncRead + Unpin + Send + 'static, into: Arc<Mutex<String>>) {
    tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        while let Ok(n) = from.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let mut kept = into.lock().unwrap_or_else(|e| e.into_inner());
            kept.push_str(&String::from_utf8_lossy(&buf[..n]));
            if kept.len() > OUTPUT_KEEP {
                let mut cut = kept.len() - OUTPUT_KEEP;
                while !kept.is_char_boundary(cut) {
                    cut += 1;
                }
                kept.drain(..cut);
            }
        }
    });
}

impl Proxy {
    /// The directory holding the proxy's PostgreSQL socket (`.s.PGSQL.5432`).
    pub fn socket_dir(&self) -> &Path {
        &self.dir
    }

    /// The last thing the proxy said, for an error message.
    pub fn describe(&self) -> Option<String> {
        let out = self.output.lock().unwrap_or_else(|e| e.into_inner());
        let line = out.trim().lines().last()?.trim();
        // The cause is at the end of the line ("...: googleapi: Error 403: ..."): keep the tail.
        let skip = line.chars().count().saturating_sub(MESSAGE_MAX);
        let mut msg: String = line.chars().skip(skip).collect();
        if skip > 0 {
            msg.insert(0, '…');
        }
        if msg.contains("Error 403") {
            msg.push_str(" The Google account the proxy uses may not open this instance. If GOOGLE_APPLICATION_CREDENTIALS is set, the proxy uses that account instead of your own sign-in.");
        }
        if msg.contains("could not find default credentials") || msg.contains("invalid_grant") {
            msg.push_str(" Sign in with `gcloud auth application-default login` in a terminal.");
        }
        Some(msg)
    }

    #[cfg(not(unix))]
    pub async fn start(_: &ProxySetting) -> AppResult<Proxy> {
        Err(AppError::Proxy(
            "starting a database proxy is not supported on this system yet".into(),
        ))
    }

    /// Starts the proxy and waits until its socket is there.
    #[cfg(unix)]
    pub async fn start(setting: &ProxySetting) -> AppResult<Proxy> {
        use std::os::unix::fs::DirBuilderExt;

        setting.validate()?;
        let program = find_program(setting.program())?;
        // Short (a socket path has ~100 bytes) and unguessable; creating it fails if it exists.
        // Only this user can enter it, so no other account on the machine reaches the database.
        let name = uuid::Uuid::new_v4().simple().to_string();
        let dir = std::env::temp_dir().join(format!("quarry-{}", &name[..12]));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;

        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", WATCHDOG, "quarry-proxy"])
            .arg(&program)
            .args(setting.args(&dir))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // Both proxies read their flags from the environment too (more instances, other ports, a
        // config file): only what is built above applies.
        for (key, _) in std::env::vars_os() {
            let k = key.to_string_lossy();
            if k.starts_with("ALLOYDB_") || k.starts_with("CSQL_PROXY_") {
                command.env_remove(&key);
            }
        }
        let mut child = command.spawn().map_err(|e| {
            let _ = std::fs::remove_dir(&dir);
            AppError::Proxy(format!("{} did not start: {e}", program.display()))
        })?;
        let output = Arc::new(Mutex::new(String::new()));
        if let Some(out) = child.stdout.take() {
            keep_output(out, output.clone());
        }
        if let Some(err) = child.stderr.take() {
            keep_output(err, output.clone());
        }
        let alive = child.stdin.take();
        let mut proxy = Proxy {
            dir,
            child,
            alive,
            output,
        };

        let socket = proxy.dir.join(".s.PGSQL.5432");
        let started = tokio::time::Instant::now();
        loop {
            if socket.exists() {
                return Ok(proxy);
            }
            let exited = proxy.child.try_wait().ok().flatten().is_some();
            if exited || started.elapsed() > START_TIMEOUT {
                // Let the last lines arrive.
                tokio::time::sleep(Duration::from_millis(200)).await;
                let said = proxy.describe();
                return Err(AppError::Proxy(match (exited, said) {
                    (_, Some(said)) => said,
                    (true, None) => format!("{} stopped without a message", setting.label()),
                    (false, None) => format!("{} did not become ready", setting.label()),
                }));
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        // Closing the pipe makes the watchdog kill the proxy; killing the watchdog itself would
        // leave the proxy running.
        self.alive.take();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(kind: ProxyKind, instance: &str, network: ProxyNetwork) -> ProxySetting {
        ProxySetting {
            kind,
            instance: instance.into(),
            network,
        }
    }

    #[test]
    fn only_documented_instance_names_reach_the_command_line() {
        use ProxyKind::*;
        use ProxyNetwork::*;
        let alloy = "projects/my-project/locations/europe-west4/clusters/prod-1/instances/main";
        assert!(setting(Alloydb, alloy, Public).validate().is_ok());
        assert!(
            setting(CloudSql, "my-project:europe-west4:dev", Public)
                .validate()
                .is_ok()
        );
        for bad in [
            "",
            "my-project:europe-west4:dev",
            "projects/p/locations/r/clusters/c/instances/i?port=5432",
            "projects/p/locations/r/clusters/c/instances/i --port=1",
            "projects/p/locations/r/clusters/c/instances/-i",
            "projects/p/locations/r/clusters/c/instances/i/extra",
            "projects/p/locations/r/clusters/c/databases/i",
            "projects/P/locations/r/clusters/c/instances/i",
            "--config-file=/tmp/x",
        ] {
            assert!(setting(Alloydb, bad, Public).validate().is_err(), "{bad}");
        }
        for bad in [
            "",
            alloy,
            "p:r",
            "p:r:i:x",
            "p:r:i?unix-socket-path=/tmp",
            "-p:r:i",
            "p:r:i --private-ip",
            "p:r:",
        ] {
            assert!(setting(CloudSql, bad, Public).validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn the_command_line_is_the_instance_on_a_private_socket_and_one_network_flag() {
        use ProxyKind::*;
        use ProxyNetwork::*;
        let dir = Path::new("/tmp/quarry-x");
        let alloy = "projects/p/locations/r/clusters/c/instances/i";
        let target = format!("{alloy}?unix-socket-path=/tmp/quarry-x");
        assert_eq!(
            setting(Alloydb, alloy, Private).args(dir),
            [target.as_str()]
        );
        assert_eq!(
            setting(Alloydb, alloy, Public).args(dir),
            [target.clone(), "--public-ip".into()]
        );
        assert_eq!(
            setting(Alloydb, alloy, Psc).args(dir),
            [target, "--psc".into()]
        );
        let sql = "p:r:i?unix-socket-path=/tmp/quarry-x".to_string();
        assert_eq!(setting(CloudSql, "p:r:i", Public).args(dir), [sql.as_str()]);
        assert_eq!(
            setting(CloudSql, "p:r:i", Private).args(dir),
            [sql, "--private-ip".into()]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_proxy_that_stops_is_reported_with_what_it_said_and_leaves_nothing_behind() {
        use std::os::unix::fs::PermissionsExt;
        let _one = PROXY_TESTS.lock().await;
        let dir = std::env::temp_dir().join(format!("quarry-proxy-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("proxy");
        std::fs::write(
            &fake,
            "#!/bin/sh\necho \"$1\" > \"$(dirname \"$0\")/arg\"\necho 'could not find default credentials' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        *PROXY_PROGRAM.lock().unwrap() = Some(fake);
        let err = Proxy::start(&setting(ProxyKind::CloudSql, "p:r:i", ProxyNetwork::Public))
            .await
            .unwrap_err();
        *PROXY_PROGRAM.lock().unwrap() = None;
        let AppError::Proxy(message) = err else {
            panic!("{err:?}")
        };
        assert!(
            message.contains("could not find default credentials"),
            "{message}"
        );
        assert!(
            message.contains("gcloud auth application-default login"),
            "{message}"
        );
        // The socket directory it was given is gone again.
        let arg = std::fs::read_to_string(dir.join("arg")).unwrap();
        let socket_dir = arg.trim().split_once("unix-socket-path=").unwrap().1;
        assert!(socket_dir.contains("quarry-"));
        assert!(!Path::new(socket_dir).exists());
        std::fs::remove_dir_all(dir).ok();
    }
}

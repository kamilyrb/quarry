//! Core workspace model: connection groups, connections and their environment (ADR-0004, ADR-0007).
//! Passwords are never part of this model; they live in the OS keychain.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Local,
    Dev,
    Staging,
    Prod,
}

impl Environment {
    /// Production connections always open read-only; writes need a temporary unlock.
    pub fn read_only_by_default(self) -> bool {
        matches!(self, Environment::Prod)
    }
}

/// The database engine a connection talks to (ADR-0032). Each one has a driver in `driver.rs`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Postgres,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub parent: Option<String>,
    /// Shared SSH bastion inherited by connections in this group. Safety settings are never inherited.
    pub ssh_host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub id: String,
    pub name: String,
    pub group: String,
    /// Workspace files written before ADR-0032 have no engine: they are PostgreSQL.
    #[serde(default)]
    pub engine: Engine,
    pub env: Environment,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    /// Extra opt-in read-only for non-prod environments. Ignored for prod, which is always read-only.
    #[serde(default)]
    pub read_only: bool,
    /// PEM file with the CA certificate(s) to verify the server against (ADR-0029). When set, only
    /// these CAs are trusted, not the system's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_cert: Option<String>,
    /// What the MCP server may do with this connection (ADR-0034). Only the app changes it.
    #[serde(default)]
    pub ai_access: AiAccess,
    /// The auth proxy the app starts to reach the database (ADR-0038); `host` and `port` are then
    /// not used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<crate::proxy::ProxySetting>,
}

/// Keychain account of the random key the app seals grants with (ADR-0034).
pub const AI_GRANT_SECRET: &str = "ai-grant-secret";

/// Keychain account of a connection's [`AiGrant`]; the password uses the bare id.
pub fn ai_grant_key(connection_id: &str) -> String {
    format!("ai-grant:{connection_id}")
}

/// The settings an AI access level was granted for. The workspace file can be edited by anything
/// running as the user (Claude Code included); the keychain item cannot be changed without the
/// app's own access (ADR-0034).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiGrant {
    pub level: AiAccess,
    /// Another engine is another target (ADR-0032).
    pub engine: Engine,
    pub env: Environment,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub database: String,
    pub ca_cert: Option<String>,
    /// The group's bastion the connection goes through.
    pub ssh: Option<String>,
    /// The proxy the connection goes through (ADR-0038). Left out when there is none, so grants
    /// sealed before it existed still match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<crate::proxy::ProxySetting>,
}

impl AiGrant {
    /// The keychain item for this grant: an HMAC of it and the connection's password, keyed with
    /// the app's random `key`. Creating a keychain item needs no approval, reading one does: a
    /// program running as the user cannot make an item that matches a file it edited, and without
    /// the key it cannot test password guesses against a seal either (ADR-0034).
    pub fn seal(&self, key: &str, connection_id: &str, password: &str) -> String {
        use hmac::{Hmac, KeyInit, Mac};
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes())
            .expect("HMAC takes a key of any length");
        // The id is part of the message: a seal cannot be copied to another connection. Bump the
        // label when the grant's fields change.
        mac.update(b"quarry-ai-grant-v2\n");
        mac.update(connection_id.as_bytes());
        mac.update(format!("\n{}\n", password.len()).as_bytes());
        mac.update(password.as_bytes());
        mac.update(
            serde_json::to_string(self)
                .expect("a grant is plain data")
                .as_bytes(),
        );
        mac.finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Whether `sealed` (the keychain item) is this grant's seal. Compared without an early exit.
    pub fn is_sealed_by(
        &self,
        sealed: &str,
        key: &str,
        connection_id: &str,
        password: &str,
    ) -> bool {
        same_seal(&self.seal(key, connection_id, password), sealed)
    }
}

/// Compares two seals without an early exit.
pub fn same_seal(expected: &str, sealed: &str) -> bool {
    expected.len() == sealed.len()
        && expected
            .bytes()
            .zip(sealed.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
}

/// A keychain item only the app can make (see [`AiGrant::seal`]): an HMAC of `fields`, keyed with
/// the app's random `key`. Each field is length-prefixed, so two lists never seal alike.
pub fn seal_fields(key: &str, label: &str, fields: &[&str]) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes())
        .expect("HMAC takes a key of any length");
    mac.update(label.as_bytes());
    for field in fields {
        mac.update(format!("\n{}\n", field.len()).as_bytes());
        mac.update(field.as_bytes());
    }
    mac.finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Ordered: each level allows everything the one before it does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiAccess {
    #[default]
    Off,
    /// Schema search and table structure; no query runs.
    Schema,
    /// Schema, plus read-only queries.
    Read,
}

impl Connection {
    pub fn opens_read_only(&self) -> bool {
        self.env.read_only_by_default() || self.read_only
    }

    /// Prod or read-only: changes and deletion need the name typed (ADR-0011, ADR-0017).
    pub fn is_protected(&self) -> bool {
        self.env == Environment::Prod || self.opens_read_only()
    }

    /// Same engine, server, role and database: the stored password belongs to `other` too.
    pub fn same_target(&self, other: &Connection) -> bool {
        self.engine == other.engine
            && self.host == other.host
            && self.port == other.port
            && self.user == other.user
            && self.database == other.database
            && self.proxy == other.proxy
    }

    /// A new protected connection that already gives AI access needs its name typed, like raising it later.
    pub fn creation_needs_confirmation(&self) -> bool {
        self.is_protected() && self.ai_access != AiAccess::Off
    }

    /// Saving `next` exposes more to the MCP server (ADR-0034): AI access raised on a protected
    /// connection, or a connection that has AI access becoming protected (relabelled prod / read-only).
    pub fn ai_exposure_raised(&self, next: &Connection) -> bool {
        next.ai_access != AiAccess::Off
            && next.is_protected()
            && (next.ai_access > self.ai_access || !self.is_protected())
    }

    /// What the app grants the MCP server for this connection as it is now (ADR-0034). Stored in the
    /// keychain on every save; the MCP server refuses a connection whose file no longer matches it.
    pub fn ai_grant(&self, ssh: Option<&str>) -> AiGrant {
        // No `..`: a new field does not compile until it is either granted or listed here as not
        // deciding where the password goes or what may run. `id` is the keychain key, `group` is
        // granted as its bastion (`ssh`), and the MCP server forces `read_only`.
        let Connection {
            id: _,
            name: _,
            group: _,
            read_only: _,
            engine,
            env,
            host,
            port,
            database,
            user,
            ca_cert,
            ai_access,
            proxy,
        } = self;
        AiGrant {
            level: *ai_access,
            engine: *engine,
            env: *env,
            host: host.clone(),
            port: *port,
            user: user.clone(),
            database: database.clone(),
            ca_cert: ca_cert.clone(),
            ssh: ssh.map(str::to_string),
            proxy: proxy.clone(),
        }
    }

    /// True if saving `next` over `self` needs a typed confirmation (ADR-0004, ADR-0011): it would make
    /// writes easier (leaving `prod`, or turning read-only off), or it changes the identity of a protected
    /// connection (name, or where its keychain password is sent).
    pub fn needs_confirmation_to_change_to(&self, next: &Connection) -> bool {
        let lowers = (self.env == Environment::Prod && next.env != Environment::Prod)
            || (self.opens_read_only() && !next.opens_read_only());
        let protected = self.is_protected();
        let identity_changed = self.name != next.name || !self.same_target(next);
        // A different trusted CA decides who may receive the password (ADR-0029).
        let trust_changed = self.ca_cert != next.ca_cert;
        lowers
            || self.ai_exposure_raised(next)
            || (protected && (identity_changed || trust_changed))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub groups: Vec<Group>,
    pub connections: Vec<Connection>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn(env: Environment, read_only: bool) -> Connection {
        Connection {
            id: "c".into(),
            name: "c".into(),
            group: "g".into(),
            engine: Default::default(),
            env,
            host: "localhost".into(),
            port: 5432,
            database: "app".into(),
            user: "u".into(),
            read_only,
            ca_cert: None,
            ai_access: AiAccess::Off,
            proxy: None,
        }
    }

    #[test]
    fn prod_is_always_read_only() {
        assert!(conn(Environment::Prod, false).opens_read_only());
    }

    #[test]
    fn non_prod_is_read_only_only_when_opted_in() {
        assert!(!conn(Environment::Dev, false).opens_read_only());
        assert!(conn(Environment::Staging, true).opens_read_only());
    }

    #[test]
    fn same_target_ignores_name_and_env_but_not_server() {
        let a = conn(Environment::Prod, false);
        let renamed = Connection {
            name: "other".into(),
            env: Environment::Dev,
            ..a.clone()
        };
        assert!(a.same_target(&renamed));
        for moved in [
            Connection {
                host: "evil".into(),
                ..a.clone()
            },
            Connection {
                port: 1,
                ..a.clone()
            },
            Connection {
                user: "x".into(),
                ..a.clone()
            },
            Connection {
                database: "x".into(),
                ..a.clone()
            },
        ] {
            assert!(!a.same_target(&moved));
        }
    }

    #[test]
    fn a_connection_without_an_engine_is_postgres() {
        let old = r#"{"id":"c","name":"c","group":"g","env":"prod","host":"h","port":5432,
            "database":"app","user":"u","readOnly":false}"#;
        let conn: Connection = serde_json::from_str(old).unwrap();
        assert_eq!(conn.engine, Engine::Postgres);
        let json = serde_json::to_value(&conn).unwrap();
        assert_eq!(json["engine"], "postgres");
        // An engine this build does not know is refused, not opened as PostgreSQL.
        let unknown = old.replace(r#""id":"c","#, r#""id":"c","engine":"oracle","#);
        assert!(serde_json::from_str::<Connection>(&unknown).is_err());
    }

    #[test]
    fn a_grant_seal_needs_the_password_and_fits_one_connection_and_one_grant() {
        let read = Connection {
            ai_access: AiAccess::Read,
            ..conn(Environment::Prod, false)
        };
        let grant = read.ai_grant(None);
        let seal = grant.seal("k", "c", "pw");
        assert!(grant.is_sealed_by(&seal, "k", "c", "pw"));
        assert!(!grant.is_sealed_by(&seal, "other-key", "c", "pw"));
        assert!(!grant.is_sealed_by(&seal, "k", "c", "other-pw"));
        assert!(!grant.is_sealed_by(&seal, "k", "other-id", "pw"));
        assert!(
            !read
                .ai_grant(Some("bastion"))
                .is_sealed_by(&seal, "k", "c", "pw")
        );
        let moved = Connection {
            host: "127.0.0.1".into(),
            ..read
        };
        assert!(!moved.ai_grant(None).is_sealed_by(&seal, "k", "c", "pw"));
        // What a forger without the password can write: the grant itself, or nothing useful.
        let plain = serde_json::to_string(&grant).unwrap();
        assert!(!grant.is_sealed_by(&plain, "k", "c", "pw"));
        assert!(!grant.is_sealed_by("", "k", "c", "pw"));
    }

    #[test]
    fn environment_serializes_lowercase() {
        assert_eq!(
            serde_json::to_string(&Environment::Prod).unwrap(),
            "\"prod\""
        );
    }

    #[test]
    fn changing_the_trusted_ca_of_a_protected_connection_needs_the_name() {
        let prod = conn(Environment::Prod, false);
        let pinned = Connection {
            ca_cert: Some("/etc/rds-ca.pem".into()),
            ..prod.clone()
        };
        assert!(prod.needs_confirmation_to_change_to(&pinned));
        assert!(pinned.needs_confirmation_to_change_to(&prod));
        let dev = conn(Environment::Dev, false);
        let dev_pinned = Connection {
            ca_cert: Some("/x.pem".into()),
            ..dev.clone()
        };
        assert!(!dev.needs_confirmation_to_change_to(&dev_pinned));
    }

    #[test]
    fn a_proxy_is_part_of_where_a_connection_goes() {
        use crate::proxy::{ProxyKind, ProxyNetwork, ProxySetting};
        let proxy = |instance: &str| {
            Some(ProxySetting {
                kind: ProxyKind::CloudSql,
                instance: instance.into(),
                network: ProxyNetwork::Public,
            })
        };
        let prod = conn(Environment::Prod, false);
        let proxied = Connection {
            proxy: proxy("p:r:prod"),
            ..prod.clone()
        };
        let moved = Connection {
            proxy: proxy("p:r:elsewhere"),
            ..prod.clone()
        };
        // Adding, removing or repointing it on a protected connection needs the name typed.
        assert!(prod.needs_confirmation_to_change_to(&proxied));
        assert!(proxied.needs_confirmation_to_change_to(&prod));
        assert!(proxied.needs_confirmation_to_change_to(&moved));
        let dev = conn(Environment::Dev, false);
        assert!(!dev.needs_confirmation_to_change_to(&Connection {
            proxy: proxy("p:r:dev"),
            ..dev.clone()
        }));
        // An AI grant is for one route: repointing the proxy in the file breaks its seal, and a
        // grant sealed before proxies existed still matches a connection without one.
        let seal = |c: &Connection| c.ai_grant(None).seal("key", "c", "pw");
        assert_ne!(seal(&proxied), seal(&moved));
        assert_ne!(seal(&proxied), seal(&prod));
        assert!(
            !serde_json::to_string(&prod.ai_grant(None))
                .unwrap()
                .contains("proxy")
        );
        // A workspace file without the field has no proxy, and one is written back as it was read.
        let json = serde_json::to_value(&proxied).unwrap();
        assert_eq!(json["proxy"]["kind"], "cloud-sql");
        assert_eq!(json["proxy"]["network"], "public");
        assert!(serde_json::to_value(&prod).unwrap().get("proxy").is_none());
    }

    #[test]
    fn raising_ai_access_on_a_protected_connection_needs_the_name() {
        let prod = conn(Environment::Prod, false);
        let read = Connection {
            ai_access: AiAccess::Read,
            ..prod.clone()
        };
        assert!(prod.needs_confirmation_to_change_to(&read));
        assert!(
            !read.needs_confirmation_to_change_to(&prod),
            "lowering is free"
        );
        let dev = conn(Environment::Dev, false);
        assert!(!dev.needs_confirmation_to_change_to(&Connection {
            ai_access: AiAccess::Read,
            ..dev.clone()
        }));
        // Relabelling as prod and opening AI access in one save is still a raise on a protected one.
        assert!(dev.needs_confirmation_to_change_to(&Connection {
            env: Environment::Prod,
            ai_access: AiAccess::Schema,
            ..dev.clone()
        }));
        // So is relabelling a connection that already has AI access (two saves, same end state).
        let dev_read = Connection {
            ai_access: AiAccess::Read,
            ..dev.clone()
        };
        for protected in [
            Connection {
                env: Environment::Prod,
                ..dev_read.clone()
            },
            Connection {
                read_only: true,
                ..dev_read.clone()
            },
        ] {
            assert!(dev_read.needs_confirmation_to_change_to(&protected));
        }
        assert_eq!(
            serde_json::from_str::<Connection>(
                r#"{"id":"c","name":"c","group":"g","env":"dev","host":"h","port":1,"database":"d","user":"u"}"#
            )
            .unwrap()
            .ai_access,
            AiAccess::Off,
            "older workspace files default to off"
        );
    }
}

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
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by the query executor in the next milestone")
    )]
    pub fn read_only_by_default(self) -> bool {
        matches!(self, Environment::Prod)
    }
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
    pub env: Environment,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    /// Extra opt-in read-only for non-prod environments. Ignored for prod, which is always read-only.
    #[serde(default)]
    pub read_only: bool,
}

impl Connection {
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "used by the query executor in the next milestone")
    )]
    pub fn opens_read_only(&self) -> bool {
        self.env.read_only_by_default() || self.read_only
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
            env,
            host: "localhost".into(),
            port: 5432,
            database: "app".into(),
            user: "u".into(),
            read_only,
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
    fn environment_serializes_lowercase() {
        assert_eq!(
            serde_json::to_string(&Environment::Prod).unwrap(),
            "\"prod\""
        );
    }
}

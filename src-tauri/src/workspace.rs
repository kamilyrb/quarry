//! Persists the workspace (groups + connections) as JSON in the app config directory.

use std::fs;
use std::path::{Path, PathBuf};

use crate::domain::{Connection, Group, Workspace};
use crate::error::{AppError, AppResult};

const FILE_NAME: &str = "workspace.json";

pub struct WorkspaceStore {
    path: PathBuf,
}

impl WorkspaceStore {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join(FILE_NAME),
        }
    }

    pub fn load(&self) -> AppResult<Workspace> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(serde_json::from_str(&text)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Workspace::default()),
            Err(e) => Err(e.into()),
        }
    }

    /// Writes to a temp file first, then renames, so a crash never leaves a half-written workspace.
    pub fn save(&self, ws: &Workspace) -> AppResult<()> {
        validate(ws)?;
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(ws)?)?;
        fs::rename(tmp, &self.path)?;
        Ok(())
    }

    pub fn upsert_group(&self, group: Group) -> AppResult<Workspace> {
        let mut ws = self.load()?;
        match ws.groups.iter_mut().find(|g| g.id == group.id) {
            Some(existing) => *existing = group,
            None => ws.groups.push(group),
        }
        self.save(&ws)?;
        Ok(ws)
    }

    /// Creates or updates a connection. Refuses changes that need a typed confirmation
    /// ([`Connection::needs_confirmation_to_change_to`]); use [`Self::confirm_connection_change`].
    pub fn upsert_connection(&self, conn: Connection) -> AppResult<Workspace> {
        self.write_connection(conn, None)
    }

    /// Like [`Self::upsert_connection`], but allows protected changes when `confirmation` equals the
    /// stored connection's current name.
    pub fn confirm_connection_change(
        &self,
        conn: Connection,
        confirmation: &str,
    ) -> AppResult<Workspace> {
        self.write_connection(conn, Some(confirmation))
    }

    fn write_connection(
        &self,
        conn: Connection,
        confirmation: Option<&str>,
    ) -> AppResult<Workspace> {
        let mut ws = self.load()?;
        match ws.connections.iter_mut().find(|c| c.id == conn.id) {
            Some(existing) => {
                // ADR-0032: another engine is another connection.
                if existing.engine != conn.engine {
                    return Err(AppError::Invalid(
                        "the database engine of a connection cannot be changed; create a new connection".into(),
                    ));
                }
                if existing.needs_confirmation_to_change_to(&conn)
                    && confirmation != Some(existing.name.as_str())
                {
                    return Err(AppError::ConfirmationRequired(format!(
                        "changing '{}' needs a typed confirmation of its name",
                        existing.name
                    )));
                }
                *existing = conn;
            }
            None => {
                if conn.creation_needs_confirmation() && confirmation != Some(conn.name.as_str()) {
                    return Err(AppError::ConfirmationRequired(format!(
                        "giving AI access to '{}' needs a typed confirmation of its name",
                        conn.name
                    )));
                }
                ws.connections.push(conn)
            }
        }
        self.save(&ws)?;
        Ok(ws)
    }

    /// Removes a connection. Prod and read-only connections need `confirmation` equal to their name,
    /// like other protected changes. Returns the workspace and the removed connection.
    pub fn delete_connection(
        &self,
        id: &str,
        confirmation: Option<&str>,
    ) -> AppResult<(Workspace, Connection)> {
        // The caller removes the keychain items of this id.
        reserved_id(id)?;
        let mut ws = self.load()?;
        let i = ws
            .connections
            .iter()
            .position(|c| c.id == id)
            .ok_or_else(|| AppError::Invalid(format!("unknown connection {id}")))?;
        let conn = &ws.connections[i];
        if conn.is_protected() && confirmation != Some(conn.name.as_str()) {
            return Err(AppError::ConfirmationRequired(format!(
                "deleting '{}' needs a typed confirmation of its name",
                conn.name
            )));
        }
        let removed = ws.connections.remove(i);
        self.save(&ws)?;
        Ok((ws, removed))
    }

    /// Removes an empty group. A group with subgroups or connections is refused, so deleting a group
    /// can never take connections (and their prod safety) with it.
    pub fn delete_group(&self, id: &str) -> AppResult<Workspace> {
        let mut ws = self.load()?;
        if !ws.groups.iter().any(|g| g.id == id) {
            return Err(AppError::Invalid(format!("unknown group {id}")));
        }
        if ws.groups.iter().any(|g| g.parent.as_deref() == Some(id))
            || ws.connections.iter().any(|c| c.group == id)
        {
            return Err(AppError::Invalid(
                "only empty groups can be deleted; move or delete its connections and subgroups first".into(),
            ));
        }
        ws.groups.retain(|g| g.id != id);
        self.save(&ws)?;
        Ok(ws)
    }

    /// The SSH bastion a connection in `group` goes through: the nearest group up the tree that sets
    /// one (ADR-0007, ADR-0028).
    pub fn inherited_ssh(&self, group: &str) -> AppResult<Option<String>> {
        let ws = self.load()?;
        let mut current = ws.groups.iter().find(|g| g.id == group);
        let mut seen = 0;
        while let Some(g) = current {
            if let Some(h) = g
                .ssh_host
                .as_deref()
                .map(str::trim)
                .filter(|h| !h.is_empty())
            {
                return Ok(Some(h.to_string()));
            }
            seen += 1;
            if seen > ws.groups.len() {
                break; // a cycle; the store refuses them, but never loop
            }
            current = g
                .parent
                .as_deref()
                .and_then(|p| ws.groups.iter().find(|x| x.id == p));
        }
        Ok(None)
    }

    pub fn connection(&self, id: &str) -> AppResult<Connection> {
        // Also here: a file edited by hand is not validated when it is read.
        reserved_id(id)?;
        self.load()?
            .connections
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| AppError::Invalid(format!("unknown connection {id}")))
    }
}

/// Connection ids are keychain accounts: one named like a grant item or the Ask panel's API key
/// would have that item sent to its host as a password (ADR-0034, ADR-0035).
fn reserved_id(id: &str) -> AppResult<()> {
    let id_lower = id.to_lowercase();
    if ["ai-grant", "ask-provider"]
        .iter()
        .any(|p| id_lower.starts_with(p))
    {
        return Err(AppError::Invalid(format!(
            "'{id}' cannot be a connection id"
        )));
    }
    Ok(())
}

fn validate(ws: &Workspace) -> AppResult<()> {
    let has_group = |id: &str| ws.groups.iter().any(|g| g.id == id);
    for g in &ws.groups {
        if let Some(parent) = &g.parent
            && !has_group(parent)
        {
            return Err(AppError::Invalid(format!(
                "group '{}' has unknown parent '{parent}'",
                g.id
            )));
        }
        // Walk up the parent chain; revisiting the start means a cycle.
        let mut cur = g.parent.as_deref();
        let mut steps = 0;
        while let Some(p) = cur {
            if p == g.id || steps > ws.groups.len() {
                return Err(AppError::Invalid(format!(
                    "group '{}' is part of a cycle",
                    g.id
                )));
            }
            cur = ws
                .groups
                .iter()
                .find(|x| x.id == p)
                .and_then(|x| x.parent.as_deref());
            steps += 1;
        }
    }
    for g in &ws.groups {
        if g.name.trim().is_empty() {
            return Err(AppError::Invalid(format!("group '{}' has no name", g.id)));
        }
    }
    // The connection name is what a user types to confirm protected changes, so it must identify
    // one connection.
    let mut names = std::collections::HashSet::new();
    for c in &ws.connections {
        reserved_id(&c.id)?;
        if c.name.trim().is_empty() {
            return Err(AppError::Invalid(format!(
                "connection '{}' has no name",
                c.id
            )));
        }
        if !names.insert(c.name.trim().to_lowercase()) {
            return Err(AppError::Invalid(format!(
                "another connection is already named '{}'",
                c.name
            )));
        }
        if let Some(proxy) = &c.proxy {
            proxy.validate()?;
            // `host` is what confirmations and the audit log show: it must not name another place
            // than the one the proxy really connects to (ADR-0038).
            if c.host != proxy.instance || c.port != 5432 {
                return Err(AppError::Invalid(format!(
                    "connection '{}' uses a proxy, so its host must be the proxy's instance and its port 5432",
                    c.id
                )));
            }
        }
        if !has_group(&c.group) {
            return Err(AppError::Invalid(format!(
                "connection '{}' has unknown group '{}'",
                c.id, c.group
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Environment;

    fn group(id: &str, parent: Option<&str>) -> Group {
        Group {
            id: id.into(),
            name: id.into(),
            icon: "folder".into(),
            parent: parent.map(Into::into),
            ssh_host: None,
        }
    }

    fn conn(id: &str, group: &str) -> Connection {
        Connection {
            id: id.into(),
            name: id.into(),
            group: group.into(),
            engine: Default::default(),
            env: Environment::Dev,
            host: "localhost".into(),
            port: 5432,
            database: "app".into(),
            user: "u".into(),
            read_only: false,
            ca_cert: None,
            ai_access: Default::default(),
            proxy: None,
        }
    }

    fn temp_store() -> (WorkspaceStore, PathBuf) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("quarry-test-{}-{n}", std::process::id()));
        (WorkspaceStore::new(&dir), dir)
    }

    #[test]
    fn missing_file_loads_empty_workspace() {
        let (store, dir) = temp_store();
        assert_eq!(store.load().unwrap(), Workspace::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn round_trips_groups_and_connections() {
        let (store, dir) = temp_store();
        store.upsert_group(group("platform", None)).unwrap();
        store.upsert_group(group("eu", Some("platform"))).unwrap();
        let ws = store.upsert_connection(conn("prod-eu", "eu")).unwrap();
        assert_eq!(store.load().unwrap(), ws);
        assert_eq!(ws.groups.len(), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_workspace_file_without_engines_loads_as_postgres() {
        let (store, dir) = temp_store();
        fs::create_dir_all(&dir).unwrap();
        // As written before ADR-0032.
        fs::write(
            &store.path,
            r#"{"groups":[{"id":"g","name":"G","icon":"folder","parent":null,"sshHost":null}],
                "connections":[{"id":"p","name":"payments","group":"g","env":"prod","host":"db",
                "port":5432,"database":"app","user":"u","readOnly":false}]}"#,
        )
        .unwrap();
        let conn = store.connection("p").unwrap();
        assert_eq!(conn.engine, crate::domain::Engine::Postgres);
        assert!(conn.opens_read_only());
        // Saved again, the engine is written out.
        store.upsert_group(group("other", None)).unwrap();
        assert!(
            fs::read_to_string(&store.path)
                .unwrap()
                .contains(r#""engine": "postgres""#)
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_proxied_connection_names_its_instance_and_nothing_else() {
        use crate::proxy::{ProxyKind, ProxyNetwork, ProxySetting};
        let (store, dir) = temp_store();
        store.upsert_group(group("g", None)).unwrap();
        let proxied = |host: &str, port: u16, instance: &str| Connection {
            host: host.into(),
            port,
            proxy: Some(ProxySetting {
                kind: ProxyKind::CloudSql,
                instance: instance.into(),
                network: ProxyNetwork::Public,
            }),
            ..conn("dev", "g")
        };
        store
            .upsert_connection(proxied("p:r:dev", 5432, "p:r:dev"))
            .unwrap();
        // The host shown in confirmations and the audit log cannot name another place.
        for bad in [
            proxied("db.internal", 5432, "p:r:dev"),
            proxied("p:r:dev", 6432, "p:r:dev"),
            proxied("p:r:i --port=1", 5432, "p:r:i --port=1"),
        ] {
            assert!(matches!(
                store.upsert_connection(bad),
                Err(AppError::Invalid(_))
            ));
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_new_prod_connection_with_ai_access_needs_its_name() {
        let (store, dir) = temp_store();
        store.upsert_group(group("g", None)).unwrap();
        let prod = Connection {
            env: Environment::Prod,
            ai_access: crate::domain::AiAccess::Read,
            ..conn("payments", "g")
        };
        assert!(matches!(
            store.upsert_connection(prod.clone()),
            Err(AppError::ConfirmationRequired(_))
        ));
        store.confirm_connection_change(prod, "payments").unwrap();
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_connection_in_unknown_group() {
        let ws = Workspace {
            groups: vec![],
            connections: vec![conn("a", "missing")],
        };
        assert!(validate(&ws).is_err());
    }

    #[test]
    fn protected_changes_need_typed_confirmation() {
        let (store, dir) = temp_store();
        store.upsert_group(group("g", None)).unwrap();
        let mut prod = conn("p", "g");
        prod.env = Environment::Prod;
        store.upsert_connection(prod.clone()).unwrap();

        let mut dev = prod.clone();
        dev.env = Environment::Dev;
        assert!(matches!(
            store.upsert_connection(dev.clone()),
            Err(AppError::ConfirmationRequired(_))
        ));
        assert!(
            store
                .confirm_connection_change(dev.clone(), "wrong")
                .is_err()
        );
        assert_eq!(store.connection("p").unwrap().env, Environment::Prod);
        store
            .confirm_connection_change(dev.clone(), &prod.name)
            .unwrap();
        assert_eq!(store.connection("p").unwrap().env, Environment::Dev);

        // Opt-in read-only on dev is protected the same way; raising safety never needs confirmation.
        let mut ro = dev.clone();
        ro.read_only = true;
        store.upsert_connection(ro.clone()).unwrap();
        assert!(store.upsert_connection(dev.clone()).is_err());
        store.upsert_connection(prod.clone()).unwrap();

        // Renaming or re-pointing a prod connection is protected too (no two-step rename, and the
        // keychain password is not silently sent to a new host).
        for change in [
            Connection {
                name: "x".into(),
                ..prod.clone()
            },
            Connection {
                host: "evil.example".into(),
                ..prod.clone()
            },
            Connection {
                user: "other".into(),
                ..prod.clone()
            },
        ] {
            assert!(matches!(
                store.upsert_connection(change.clone()),
                Err(AppError::ConfirmationRequired(_))
            ));
        }
        let renamed = Connection {
            name: "x".into(),
            ..prod.clone()
        };
        store
            .confirm_connection_change(renamed, &prod.name)
            .unwrap();
        // Unprotected (dev, read-write) connections change freely.
        let free = Connection {
            env: Environment::Dev,
            ..conn("d", "g")
        };
        store.upsert_connection(free.clone()).unwrap();
        store
            .upsert_connection(Connection {
                host: "h2".into(),
                ..free
            })
            .unwrap();
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn connection_names_are_required_and_unique() {
        let (store, dir) = temp_store();
        store.upsert_group(group("g", None)).unwrap();
        store.upsert_connection(conn("a", "g")).unwrap();
        let blank = Connection {
            name: "  ".into(),
            ..conn("b", "g")
        };
        assert!(store.upsert_connection(blank).is_err());
        let dup = Connection {
            name: conn("a", "g").name.to_uppercase(),
            ..conn("b", "g")
        };
        assert!(store.upsert_connection(dup).is_err());
        assert!(
            store
                .upsert_group(Group {
                    name: "".into(),
                    ..group("h", None)
                })
                .is_err()
        );
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn only_empty_groups_can_be_deleted() {
        let (store, dir) = temp_store();
        store.upsert_group(group("a", None)).unwrap();
        store.upsert_group(group("b", Some("a"))).unwrap();
        store.upsert_connection(conn("c", "b")).unwrap();
        assert!(store.delete_group("a").is_err(), "has a subgroup");
        assert!(store.delete_group("b").is_err(), "has a connection");
        store.delete_connection("c", None).unwrap();
        store.delete_group("b").unwrap();
        store.delete_group("a").unwrap();
        assert!(store.load().unwrap().groups.is_empty());
        assert!(store.delete_group("a").is_err(), "unknown");
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejects_group_cycles() {
        let ws = Workspace {
            groups: vec![group("a", Some("b")), group("b", Some("a"))],
            connections: vec![],
        };
        assert!(validate(&ws).is_err());
    }
}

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

    pub fn upsert_connection(&self, conn: Connection) -> AppResult<Workspace> {
        let mut ws = self.load()?;
        match ws.connections.iter_mut().find(|c| c.id == conn.id) {
            Some(existing) => *existing = conn,
            None => ws.connections.push(conn),
        }
        self.save(&ws)?;
        Ok(ws)
    }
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
    for c in &ws.connections {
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
            env: Environment::Dev,
            host: "localhost".into(),
            port: 5432,
            database: "app".into(),
            user: "u".into(),
            read_only: false,
        }
    }

    fn temp_store() -> (WorkspaceStore, PathBuf) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("socviewer-test-{}-{n}", std::process::id()));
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
    fn rejects_connection_in_unknown_group() {
        let ws = Workspace {
            groups: vec![],
            connections: vec![conn("a", "missing")],
        };
        assert!(validate(&ws).is_err());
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

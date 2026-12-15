//! Saved queries (ADR-0022), in the same local `history.db` as the query history. They are what the
//! user chose to keep, so they are stored as written (not masked); the file is private (0600).

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::History;
use crate::error::{AppError, AppResult};

const MAX_SQL_BYTES: usize = 1_000_000;
const MAX_NAME_CHARS: usize = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQuery {
    pub id: String,
    pub name: String,
    /// `""` for the top level; `/` nests (`Support/Refunds`).
    pub folder: String,
    pub description: Option<String>,
    pub sql: String,
    /// What the statements are (`read`, `write`, `ddl`, `mixed`), worked out by the frontend's
    /// classifier call when saving. A label only: running it goes through every check again.
    pub kind: Option<String>,
    /// Connection it was saved from, offered first when it is opened.
    pub connection_id: Option<String>,
    pub created: String,
    pub updated: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQueryInput {
    /// `None` creates a new one.
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub folder: String,
    pub description: Option<String>,
    pub sql: String,
    pub kind: Option<String>,
    pub connection_id: Option<String>,
}

fn clean_folder(folder: &str) -> String {
    folder
        .split('/')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

impl History {
    pub fn saved_queries(&self) -> AppResult<Vec<SavedQuery>> {
        self.with_db(|db| {
            let mut stmt = db.prepare(
                "SELECT id, name, folder, description, sql, kind, connection_id, created, updated \
                 FROM saved_queries ORDER BY folder COLLATE NOCASE, name COLLATE NOCASE",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(SavedQuery {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    folder: r.get(2)?,
                    description: r.get(3)?,
                    sql: r.get(4)?,
                    kind: r.get(5)?,
                    connection_id: r.get(6)?,
                    created: r.get(7)?,
                    updated: r.get(8)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Creates or updates one. Names are unique within a folder (ignoring case).
    pub fn save_query(&self, input: SavedQueryInput) -> AppResult<SavedQuery> {
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(AppError::Invalid("a saved query needs a name".into()));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(AppError::Invalid("the name is too long".into()));
        }
        if input.sql.trim().is_empty() {
            return Err(AppError::Invalid("there is no SQL to save".into()));
        }
        if input.sql.len() > MAX_SQL_BYTES {
            return Err(AppError::Invalid(
                "the query is too large to save (1 MB)".into(),
            ));
        }
        let folder = clean_folder(&input.folder);
        let description = input
            .description
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let id = input
            .id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        self.with_db(|db| {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let taken: Option<String> = tx
                .query_row(
                    "SELECT id FROM saved_queries WHERE folder = ?1 AND lower(name) = lower(?2) AND id <> ?3",
                    params![folder, name, id],
                    |r| r.get(0),
                )
                .optional()?;
            if taken.is_some() {
                return Err(AppError::Invalid(format!(
                    "a saved query named '{name}' already exists in this folder"
                )));
            }
            let changed = if input.id.is_some() {
                tx.execute(
                    "UPDATE saved_queries SET name = ?2, folder = ?3, description = ?4, sql = ?5, kind = ?6, \
                     connection_id = ?7, updated = ?8 WHERE id = ?1",
                    params![
                        id,
                        name,
                        folder,
                        description,
                        input.sql,
                        input.kind,
                        input.connection_id,
                        now
                    ],
                )?
            } else {
                0
            };
            if changed == 0 {
                if input.id.is_some() {
                    return Err(AppError::Invalid("that saved query no longer exists".into()));
                }
                tx.execute(
                    "INSERT INTO saved_queries (id, name, folder, description, sql, kind, connection_id, created, updated) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                    params![
                        id,
                        name,
                        folder,
                        description,
                        input.sql,
                        input.kind,
                        input.connection_id,
                        now
                    ],
                )?;
            }
            let saved = tx.query_row(
                "SELECT id, name, folder, description, sql, kind, connection_id, created, updated \
                 FROM saved_queries WHERE id = ?1",
                [&id],
                |r| {
                    Ok(SavedQuery {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        folder: r.get(2)?,
                        description: r.get(3)?,
                        sql: r.get(4)?,
                        kind: r.get(5)?,
                        connection_id: r.get(6)?,
                        created: r.get(7)?,
                        updated: r.get(8)?,
                    })
                },
            )?;
            tx.commit()?;
            Ok(saved)
        })
    }

    pub fn delete_saved_query(&self, id: &str) -> AppResult<()> {
        self.with_db(|db| {
            db.execute("DELETE FROM saved_queries WHERE id = ?1", [id])?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (History, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "quarry-saved-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        (History::new(&dir), dir)
    }

    fn input(name: &str, folder: &str) -> SavedQueryInput {
        SavedQueryInput {
            id: None,
            name: name.into(),
            folder: folder.into(),
            description: Some("  ".into()),
            sql: "SELECT * FROM orders WHERE id = :id".into(),
            kind: Some("read".into()),
            connection_id: Some("c1".into()),
        }
    }

    #[test]
    fn create_update_list_and_delete() {
        let (h, dir) = store();
        let a = h.save_query(input("Refunds", " Support / ")).unwrap();
        assert_eq!(a.folder, "Support");
        assert_eq!(a.description, None, "blank descriptions are dropped");
        h.save_query(input("active users", "")).unwrap();
        let names: Vec<_> = h
            .saved_queries()
            .unwrap()
            .into_iter()
            .map(|q| q.name)
            .collect();
        assert_eq!(
            names,
            ["active users", "Refunds"],
            "top level first, then folders"
        );

        let renamed = h
            .save_query(SavedQueryInput {
                id: Some(a.id.clone()),
                name: "Refunds 24h".into(),
                ..input("x", "Support")
            })
            .unwrap();
        assert_eq!(
            (renamed.id.as_str(), renamed.created.as_str()),
            (a.id.as_str(), a.created.as_str())
        );
        assert_eq!(renamed.name, "Refunds 24h");
        assert_eq!(h.saved_queries().unwrap().len(), 2);

        h.delete_saved_query(&a.id).unwrap();
        assert_eq!(h.saved_queries().unwrap().len(), 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn names_are_unique_per_folder_and_input_is_checked() {
        let (h, dir) = store();
        h.save_query(input("Refunds", "Support")).unwrap();
        assert!(h.save_query(input("refunds", "Support")).is_err());
        h.save_query(input("Refunds", "Finance")).unwrap();
        assert!(h.save_query(input("  ", "")).is_err());
        assert!(
            h.save_query(SavedQueryInput {
                sql: " ".into(),
                ..input("Empty", "")
            })
            .is_err()
        );
        assert!(
            h.save_query(SavedQueryInput {
                id: Some("gone".into()),
                ..input("Ghost", "")
            })
            .is_err()
        );
        // Saving the history clears neither.
        h.clear().unwrap();
        assert_eq!(h.saved_queries().unwrap().len(), 2);
        std::fs::remove_dir_all(dir).ok();
    }
}

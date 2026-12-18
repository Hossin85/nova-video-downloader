//! Key/value store (settings, engine registry) on top of the SQLite file.

use std::sync::Arc;

use rusqlite::params;

use super::Db;

/// Typed handle over the `app_settings` / `engines` tables.
#[derive(Clone)]
pub struct KvStore {
    db: Arc<Db>,
}

impl KvStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn get(&self, key: &str) -> crate::Result<Option<String>> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare("SELECT value FROM app_settings WHERE key = ?1")?;
        let mut rows = stmt.query([key])?;
        if let Some(row) = rows.next()? {
            return Ok(Some(row.get(0)?));
        }
        Ok(None)
    }

    pub fn set(&self, key: &str, value: &str) -> crate::Result<()> {
        let conn = self.db.conn();
        conn.execute(
            "INSERT INTO app_settings(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    pub fn delete(&self, key: &str) -> crate::Result<()> {
        let conn = self.db.conn();
        conn.execute("DELETE FROM app_settings WHERE key = ?1", [key])?;
        Ok(())
    }

    /// Upsert engine info (version snapshot written by the engines module).
    pub fn upsert_engine(&self, name: &str, version: &str, path: &str) -> crate::Result<()> {
        let conn = self.db.conn();
        conn.execute(
            "INSERT INTO engines(name, version, path, updated_at) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(name) DO UPDATE SET version = excluded.version, path = excluded.path, updated_at = excluded.updated_at",
            params![name, version, path, crate::utils::now_iso()],
        )?;
        Ok(())
    }

    pub fn list_engines(&self) -> crate::Result<Vec<(String, Option<String>, Option<String>)>> {
        let conn = self.db.conn();
        let mut stmt = conn.prepare("SELECT name, version, path FROM engines ORDER BY name")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Db;

    #[test]
    fn set_get_delete() {
        let kv = KvStore::new(Arc::new(Db::open_in_memory().unwrap()));
        assert_eq!(kv.get("x").unwrap(), None);
        kv.set("x", "{\"a\":1}").unwrap();
        assert_eq!(kv.get("x").unwrap().as_deref(), Some("{\"a\":1}"));
        kv.set("x", "2").unwrap();
        assert_eq!(kv.get("x").unwrap().as_deref(), Some("2"));
        kv.delete("x").unwrap();
        assert_eq!(kv.get("x").unwrap(), None);
    }

    #[test]
    fn engines_table() {
        let kv = KvStore::new(Arc::new(Db::open_in_memory().unwrap()));
        kv.upsert_engine("yt-dlp", "2024.12.13", "C:\\e\\yt-dlp.exe").unwrap();
        kv.upsert_engine("yt-dlp", "2025.01.01", "C:\\e\\yt-dlp.exe").unwrap();
        let list = kv.list_engines().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].1.as_deref(), Some("2025.01.01"));
    }
}

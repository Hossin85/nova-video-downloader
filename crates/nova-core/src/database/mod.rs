//! SQLite storage: schema, migrations and connection handling.

pub mod kv;
pub mod repo;

use std::path::Path;
use std::sync::Mutex;

/// A single SQLite connection guarded by a mutex.
///
/// `rusqlite::Connection` is `Send` but not `Sync`, so the mutex is what makes
/// `Db` shareable across async tasks. All operations are short (no download
/// work happens while the lock is held).
pub struct Db {
    conn: Mutex<rusqlite::Connection>,
}

impl Db {
    /// Open (and create if needed) the database file, applying pragmas and
    /// migrations.
    pub fn open(path: &Path) -> crate::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = rusqlite::Connection::open(path)?;
        Self::init(conn)
    }

    /// In-memory database, used by tests.
    pub fn open_in_memory() -> crate::Result<Self> {
        let conn = rusqlite::Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: rusqlite::Connection) -> crate::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        migrate(&conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// Lock and access the raw connection.
    pub fn conn(&self) -> std::sync::MutexGuard<'_, rusqlite::Connection> {
        match self.conn.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// Current schema version tracked in `app_meta`.
/// v2 (additive): `download_auth` stores per-job browser request headers
/// (`Referer`, `User-Agent`, `Cookie`) needed for authenticated downloads and
/// their resume. Existing tables/data are untouched by the migration.
const SCHEMA_VERSION: i64 = 2;

fn migrate(conn: &rusqlite::Connection) -> crate::Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS downloads (
            id              TEXT PRIMARY KEY,
            webpage_url     TEXT NOT NULL,
            download_url    TEXT,
            title           TEXT NOT NULL DEFAULT '',
            uploader        TEXT,
            source_site     TEXT,
            thumbnail       TEXT,
            quality_label   TEXT,
            format_selector TEXT,
            format_id       TEXT,
            container       TEXT,
            ext             TEXT,
            engine          TEXT NOT NULL DEFAULT 'ytdlp',
            filename        TEXT,
            out_dir         TEXT,
            out_path        TEXT,
            temp_dir        TEXT,
            total_bytes     INTEGER,
            downloaded_bytes INTEGER DEFAULT 0,
            status          TEXT NOT NULL DEFAULT 'queued',
            error           TEXT,
            error_code      TEXT,
            priority        INTEGER NOT NULL DEFAULT 0,
            queue_pos       INTEGER NOT NULL DEFAULT 0,
            subtitle_mode   TEXT NOT NULL DEFAULT 'none',
            audio_lang      TEXT,
            etag            TEXT,
            last_modified   TEXT,
            created_at      TEXT NOT NULL,
            updated_at      TEXT NOT NULL,
            completed_at    TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_downloads_status ON downloads(status);
        CREATE INDEX IF NOT EXISTS idx_downloads_created ON downloads(created_at DESC);

        CREATE TABLE IF NOT EXISTS app_settings (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS engines (
            name       TEXT PRIMARY KEY,
            version    TEXT,
            path       TEXT,
            updated_at TEXT
        );

        CREATE TABLE IF NOT EXISTS app_meta (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        -- v2 (additive): session headers captured from the browser for one
        -- download. Rows are removed when the download completes or is removed.
        CREATE TABLE IF NOT EXISTS download_auth (
            download_id TEXT PRIMARY KEY,
            referer     TEXT,
            user_agent  TEXT,
            cookie      TEXT,
            headers_json TEXT NOT NULL DEFAULT '[]',
            created_at  TEXT NOT NULL
        );
        "#,
    )?;

    let current: i64 = conn
        .query_row(
            "SELECT COALESCE((SELECT CAST(value AS INTEGER) FROM app_meta WHERE key = 'schema_version'), 0)",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);

    if current < SCHEMA_VERSION {
        // Future migrations go here, guarded by version checks.
        conn.execute(
            "INSERT INTO app_meta(key, value) VALUES('schema_version', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [SCHEMA_VERSION],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_creates_schema() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table'", [], |r| r.get(0))
            .unwrap();
        assert!(n >= 4);
        let v: i64 = conn
            .query_row(
                // read exactly the way production reads it (type-agnostic)
                "SELECT COALESCE(CAST(value AS INTEGER), 0) FROM app_meta WHERE key='schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
    }

    #[test]
    fn open_file_creates_parent_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("nested/deep/nova.db");
        let db = Db::open(&p).unwrap();
        assert!(p.exists());
        drop(db);
    }
}

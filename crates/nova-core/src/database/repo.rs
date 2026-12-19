//! Download records repository — history, queue state and live progress
//! persistence.

use rusqlite::{params, Connection, Row};
use serde::{Deserialize, Serialize};

use crate::utils;

/// Lifecycle of one download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadStatus {
    Queued,
    Downloading,
    Paused,
    Merging,
    Converting,
    Completed,
    Failed,
    Cancelled,
    /// Waiting for the user to resolve a filename conflict.
    Conflict,
}

impl DownloadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Merging => "merging",
            Self::Converting => "converting",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Conflict => "conflict",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "queued" => Self::Queued,
            "downloading" => Self::Downloading,
            "paused" => Self::Paused,
            "merging" => Self::Merging,
            "converting" => Self::Converting,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            "conflict" => Self::Conflict,
            _ => return None,
        })
    }
}

/// Sorting for history queries.
#[derive(Debug, Clone, Copy, Default)]
pub enum SortOrder {
    #[default]
    Newest,
    Oldest,
    NameAsc,
    SizeDesc,
}

impl SortOrder {
    fn sql(&self) -> &'static str {
        match self {
            Self::Newest => "created_at DESC",
            Self::Oldest => "created_at ASC",
            Self::NameAsc => "title COLLATE NOCASE ASC",
            Self::SizeDesc => "COALESCE(total_bytes, 0) DESC",
        }
    }
}

/// One row of the `downloads` table.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadRecord {
    pub id: String,
    pub webpage_url: String,
    pub download_url: Option<String>,
    pub title: String,
    pub uploader: Option<String>,
    pub source_site: Option<String>,
    pub thumbnail: Option<String>,
    pub quality_label: Option<String>,
    pub format_selector: Option<String>,
    pub format_id: Option<String>,
    pub container: Option<String>,
    pub ext: Option<String>,
    /// `ytdlp` or `native`
    pub engine: String,
    pub filename: Option<String>,
    pub out_dir: Option<String>,
    pub out_path: Option<String>,
    pub temp_dir: Option<String>,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub status: DownloadStatus,
    pub error: Option<String>,
    pub error_code: Option<String>,
    pub priority: i64,
    pub queue_pos: i64,
    pub subtitle_mode: String,
    pub audio_lang: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
}

const COLS: &str = "id, webpage_url, download_url, title, uploader, source_site, thumbnail, \
                    quality_label, format_selector, format_id, container, ext, engine, filename, \
                    out_dir, out_path, temp_dir, total_bytes, downloaded_bytes, status, error, \
                    error_code, priority, queue_pos, subtitle_mode, audio_lang, etag, \
                    last_modified, created_at, updated_at, completed_at";

/// SQLite integers are signed 64-bit: convert byte counts explicitly
/// (rusqlite no longer maps `u64` implicitly).
fn to_sql_u64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn to_sql_opt_u64(v: Option<u64>) -> Option<i64> {
    v.map(to_sql_u64)
}

fn from_sql_u64(v: i64) -> u64 {
    v.max(0) as u64
}

fn map_row(row: &Row<'_>) -> rusqlite::Result<DownloadRecord> {
    Ok(DownloadRecord {
        id: row.get("id")?,
        webpage_url: row.get("webpage_url")?,
        download_url: row.get("download_url")?,
        title: row.get("title")?,
        uploader: row.get("uploader")?,
        source_site: row.get("source_site")?,
        thumbnail: row.get("thumbnail")?,
        quality_label: row.get("quality_label")?,
        format_selector: row.get("format_selector")?,
        format_id: row.get("format_id")?,
        container: row.get("container")?,
        ext: row.get("ext")?,
        engine: row.get("engine")?,
        filename: row.get("filename")?,
        out_dir: row.get("out_dir")?,
        out_path: row.get("out_path")?,
        temp_dir: row.get("temp_dir")?,
        total_bytes: row.get::<_, Option<i64>>("total_bytes")?.map(from_sql_u64),
        downloaded_bytes: row
            .get::<_, i64>("downloaded_bytes")
            .map(from_sql_u64)
            .unwrap_or(0),
        status: DownloadStatus::parse(&row.get::<_, String>("status")?)
            .unwrap_or(DownloadStatus::Failed),
        error: row.get("error")?,
        error_code: row.get("error_code")?,
        priority: row.get("priority")?,
        queue_pos: row.get("queue_pos")?,
        subtitle_mode: row.get("subtitle_mode")?,
        audio_lang: row.get("audio_lang")?,
        etag: row.get("etag")?,
        last_modified: row.get("last_modified")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        completed_at: row.get("completed_at")?,
    })
}

/// Per-job request headers (from the browser session) used for authenticated
/// downloads. Stored outside the main record so they are never exposed to the
/// frontend or written into history exports, and deleted as soon as the job
/// completes or is removed.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DownloadAuth {
    pub referer: Option<String>,
    pub user_agent: Option<String>,
    pub cookie: Option<String>,
    /// Additional allow-listed headers as `[name, value]` pairs (e.g. Origin).
    #[serde(default)]
    pub headers: Vec<(String, String)>,
}

impl DownloadAuth {
    pub fn is_empty(&self) -> bool {
        self.referer.as_deref().unwrap_or("").is_empty()
            && self.user_agent.as_deref().unwrap_or("").is_empty()
            && self.cookie.as_deref().unwrap_or("").is_empty()
            && self.headers.is_empty()
    }

    /// Flatten into the header list understood by the HTTP engine.
    pub fn to_header_list(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (k, v) in &self.headers {
            out.push((k.clone(), v.clone()));
        }
        if let Some(v) = self.referer.as_deref().filter(|v| !v.is_empty()) {
            out.push(("Referer".into(), v.to_string()));
        }
        if let Some(v) = self.cookie.as_deref().filter(|v| !v.is_empty()) {
            out.push(("Cookie".into(), v.to_string()));
        }
        if let Some(v) = self.user_agent.as_deref().filter(|v| !v.is_empty()) {
            out.push(("User-Agent".into(), v.to_string()));
        }
        out
    }
}

pub fn save_download_auth(conn: &Connection, id: &str, auth: &DownloadAuth) -> crate::Result<()> {
    let headers = serde_json::to_string(&auth.headers)?;
    conn.execute(
        "INSERT INTO download_auth(download_id, referer, user_agent, cookie, headers_json, created_at) \
         VALUES(?1,?2,?3,?4,?5,?6) \
         ON CONFLICT(download_id) DO UPDATE SET referer=excluded.referer, user_agent=excluded.user_agent, \
         cookie=excluded.cookie, headers_json=excluded.headers_json",
        params![
            id,
            auth.referer,
            auth.user_agent,
            auth.cookie,
            headers,
            utils::now_iso()
        ],
    )?;
    Ok(())
}

pub fn get_download_auth(conn: &Connection, id: &str) -> crate::Result<Option<DownloadAuth>> {
    let mut stmt = conn.prepare(
        "SELECT referer, user_agent, cookie, headers_json FROM download_auth WHERE download_id=?1",
    )?;
    let mut rows = stmt.query([id])?;
    match rows.next()? {
        Some(row) => {
            let headers_json: String = row.get(3)?;
            let headers: Vec<(String, String)> = serde_json::from_str(&headers_json).unwrap_or_default();
            Ok(Some(DownloadAuth {
                referer: row.get(0)?,
                user_agent: row.get(1)?,
                cookie: row.get(2)?,
                headers,
            }))
        }
        None => Ok(None),
    }
}

pub fn delete_download_auth(conn: &Connection, id: &str) -> crate::Result<()> {
    conn.execute("DELETE FROM download_auth WHERE download_id = ?1", [id])?;
    Ok(())
}

/// Id of an unfinished job already downloading this exact URL (dedupe).
pub fn find_active_by_download_url(conn: &Connection, url: &str) -> crate::Result<Option<String>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM downloads WHERE download_url = ?1 \
         AND status IN ('queued','downloading','paused','merging','converting','conflict') \
         ORDER BY created_at DESC LIMIT 1",
    )?;
    let mut rows = stmt.query([url])?;
    match rows.next()? {
        Some(row) => Ok(Some(row.get(0)?)),
        None => Ok(None),
    }
}

/// Insert a new download record.
pub fn insert_download(conn: &Connection, r: &DownloadRecord) -> crate::Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO downloads ({COLS}) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)"
        ),
        params![
            r.id,
            r.webpage_url,
            r.download_url,
            r.title,
            r.uploader,
            r.source_site,
            r.thumbnail,
            r.quality_label,
            r.format_selector,
            r.format_id,
            r.container,
            r.ext,
            r.engine,
            r.filename,
            r.out_dir,
            r.out_path,
            r.temp_dir,
            to_sql_opt_u64(r.total_bytes),
            to_sql_u64(r.downloaded_bytes),
            r.status.as_str(),
            r.error,
            r.error_code,
            r.priority,
            r.queue_pos,
            r.subtitle_mode,
            r.audio_lang,
            r.etag,
            r.last_modified,
            r.created_at,
            r.updated_at,
            r.completed_at,
        ],
    )?;
    Ok(())
}

/// Update only the lifecycle status (plus optional error).
pub fn update_status(
    conn: &Connection,
    id: &str,
    status: DownloadStatus,
    error: Option<&str>,
    error_code: Option<&str>,
) -> crate::Result<()> {
    let completed_at = if status == DownloadStatus::Completed {
        Some(utils::now_iso())
    } else {
        None
    };
    conn.execute(
        "UPDATE downloads SET status=?2, error=?3, error_code=?4, updated_at=?5, completed_at=COALESCE(?6, completed_at) WHERE id=?1",
        params![id, status.as_str(), error, error_code, utils::now_iso(), completed_at],
    )?;
    Ok(())
}

/// Persist a progress checkpoint (called throttled, not on every sample).
pub fn update_progress(
    conn: &Connection,
    id: &str,
    downloaded: u64,
    total: Option<u64>,
    etag: Option<&str>,
    last_modified: Option<&str>,
) -> crate::Result<()> {
    conn.execute(
        "UPDATE downloads SET downloaded_bytes=?2, total_bytes=COALESCE(?3, total_bytes), \
         etag=COALESCE(?4, etag), last_modified=COALESCE(?5, last_modified), updated_at=?6 WHERE id=?1",
        params![
            id,
            to_sql_u64(downloaded),
            to_sql_opt_u64(total),
            etag,
            last_modified,
            utils::now_iso()
        ],
    )?;
    Ok(())
}

/// Store the final artifact info after success.
pub fn update_outcome(
    conn: &Connection,
    id: &str,
    out_path: &str,
    total: Option<u64>,
) -> crate::Result<()> {
    conn.execute(
        "UPDATE downloads SET out_path=?2, total_bytes=COALESCE(?3, total_bytes), downloaded_bytes=COALESCE(?3, downloaded_bytes) WHERE id=?1",
        params![id, out_path, to_sql_opt_u64(total)],
    )?;
    Ok(())
}

/// Queue position / priority update.
pub fn update_queue_pos(conn: &Connection, id: &str, queue_pos: i64, priority: i64) -> crate::Result<()> {
    conn.execute(
        "UPDATE downloads SET queue_pos=?2, priority=?3 WHERE id=?1",
        params![id, queue_pos, priority],
    )?;
    Ok(())
}

/// Update only the queue position, leaving the user-chosen priority intact.
pub fn update_queue_pos_only(conn: &Connection, id: &str, queue_pos: i64) -> crate::Result<()> {
    conn.execute(
        "UPDATE downloads SET queue_pos=?2 WHERE id=?1",
        params![id, queue_pos],
    )?;
    Ok(())
}

/// Update only the scheduling priority (`1` high, `0` normal, `-1` low).
pub fn update_priority(conn: &Connection, id: &str, priority: i64) -> crate::Result<()> {
    conn.execute(
        "UPDATE downloads SET priority=?2, updated_at=?3 WHERE id=?1",
        params![id, priority, utils::now_iso()],
    )?;
    Ok(())
}

pub fn get_download(conn: &Connection, id: &str) -> crate::Result<Option<DownloadRecord>> {
    let sql = format!("SELECT {COLS} FROM downloads WHERE id = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([id])?;
    match rows.next()? {
        Some(row) => Ok(Some(map_row(row)?)),
        None => Ok(None),
    }
}

/// List downloads with optional status filter, text search and sort.
pub fn list_downloads(
    conn: &Connection,
    status: Option<DownloadStatus>,
    query: Option<&str>,
    sort: SortOrder,
    limit: u32,
    offset: u32,
) -> crate::Result<Vec<DownloadRecord>> {
    let mut clauses: Vec<String> = Vec::new();
    if let Some(s) = status {
        clauses.push(format!("status = '{}'", s.as_str()));
    }
    if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
        let like = q.replace('\'', "''");
        clauses.push(format!(
            "(title LIKE '%{like}%' ESCAPE '\\' OR webpage_url LIKE '%{like}%' ESCAPE '\\' OR COALESCE(out_path,'') LIKE '%{like}%' ESCAPE '\\')"
        ));
    }
    let where_clause = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };
    let sql = format!(
        "SELECT {COLS} FROM downloads {where_clause} ORDER BY {} LIMIT ?1 OFFSET ?2",
        sort.sql()
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![limit, offset], map_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Records whose status is still in flight — used for restore on startup.
pub fn active_status_records(conn: &Connection) -> crate::Result<Vec<DownloadRecord>> {
    let sql = format!(
        "SELECT {COLS} FROM downloads WHERE status IN ('queued','downloading','merging','converting','conflict') ORDER BY queue_pos ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], map_row)?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

/// Count records per status (for badges).
pub fn counts_by_status(conn: &Connection) -> crate::Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare("SELECT status, COUNT(*) FROM downloads GROUP BY status")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r?);
    }
    Ok(out)
}

pub fn delete_download(conn: &Connection, id: &str) -> crate::Result<()> {
    conn.execute("DELETE FROM downloads WHERE id = ?1", [id])?;
    Ok(())
}

pub fn clear_all(conn: &Connection) -> crate::Result<()> {
    conn.execute("DELETE FROM downloads", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Db;

    fn rec(id: &str, title: &str, status: DownloadStatus) -> DownloadRecord {
        DownloadRecord {
            id: id.into(),
            webpage_url: "https://example.com/v/1".into(),
            download_url: None,
            title: title.into(),
            uploader: Some("ch".into()),
            source_site: Some("Example".into()),
            thumbnail: None,
            quality_label: Some("1080p".into()),
            format_selector: Some("bv*+ba/b".into()),
            format_id: None,
            container: Some("mp4".into()),
            ext: Some("mp4".into()),
            engine: "ytdlp".into(),
            filename: Some(format!("{title}_1080p.mp4")),
            out_dir: Some("C:\\Videos".into()),
            out_path: None,
            temp_dir: None,
            total_bytes: Some(1000),
            downloaded_bytes: 0,
            status,
            error: None,
            error_code: None,
            priority: 0,
            queue_pos: 0,
            subtitle_mode: "none".into(),
            audio_lang: None,
            etag: None,
            last_modified: None,
            created_at: utils::now_iso(),
            updated_at: utils::now_iso(),
            completed_at: None,
        }
    }

    #[test]
    fn roundtrip() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        let r = rec("id-1", "فيديو عربي", DownloadStatus::Queued);
        insert_download(&conn, &r).unwrap();
        let got = get_download(&conn, "id-1").unwrap().unwrap();
        assert_eq!(got.title, "فيديو عربي");
        assert_eq!(got.status, DownloadStatus::Queued);
        assert_eq!(got.quality_label.as_deref(), Some("1080p"));
    }

    #[test]
    fn status_and_progress_updates() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        insert_download(&conn, &rec("a", "x", DownloadStatus::Queued)).unwrap();
        update_progress(&conn, "a", 500, Some(1000), Some("\"v1\""), None).unwrap();
        update_status(&conn, "a", DownloadStatus::Downloading, None, None).unwrap();
        let g = get_download(&conn, "a").unwrap().unwrap();
        assert_eq!(g.downloaded_bytes, 500);
        assert_eq!(g.total_bytes, Some(1000));
        assert_eq!(g.etag.as_deref(), Some("\"v1\""));
        assert_eq!(g.status, DownloadStatus::Downloading);

        update_status(&conn, "a", DownloadStatus::Completed, None, None).unwrap();
        update_outcome(&conn, "a", "C:\\Videos\\x.mp4", Some(1000)).unwrap();
        let g = get_download(&conn, "a").unwrap().unwrap();
        assert_eq!(g.status, DownloadStatus::Completed);
        assert_eq!(g.completed_at, Some(g.completed_at.clone().unwrap()));
        assert_eq!(g.out_path.as_deref(), Some("C:\\Videos\\x.mp4"));
    }

    #[test]
    fn filters_and_search() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        insert_download(&conn, &rec("1", "Alpha", DownloadStatus::Completed)).unwrap();
        insert_download(&conn, &rec("2", "Beta", DownloadStatus::Failed)).unwrap();
        insert_download(&conn, &rec("3", "Gamma", DownloadStatus::Completed)).unwrap();

        let all = list_downloads(&conn, None, None, SortOrder::Newest, 100, 0).unwrap();
        assert_eq!(all.len(), 3);
        let done = list_downloads(
            &conn,
            Some(DownloadStatus::Completed),
            None,
            SortOrder::Newest,
            100,
            0,
        )
        .unwrap();
        assert_eq!(done.len(), 2);
        let hit =
            list_downloads(&conn, None, Some("alph"), SortOrder::Newest, 100, 0).unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].id, "1");

        let counts = counts_by_status(&conn).unwrap();
        let total: i64 = counts.iter().map(|(_, c)| *c).sum();
        assert_eq!(total, 3);
    }

    #[test]
    fn delete_and_clear() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        insert_download(&conn, &rec("1", "a", DownloadStatus::Completed)).unwrap();
        insert_download(&conn, &rec("2", "b", DownloadStatus::Completed)).unwrap();
        delete_download(&conn, "1").unwrap();
        assert!(get_download(&conn, "1").unwrap().is_none());
        clear_all(&conn).unwrap();
        assert!(list_downloads(&conn, None, None, SortOrder::Newest, 10, 0)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn active_records_for_restore() {
        let db = Db::open_in_memory().unwrap();
        let conn = db.conn();
        insert_download(&conn, &rec("1", "a", DownloadStatus::Downloading)).unwrap();
        insert_download(&conn, &rec("2", "b", DownloadStatus::Completed)).unwrap();
        insert_download(&conn, &rec("3", "c", DownloadStatus::Failed)).unwrap();
        let act = active_status_records(&conn).unwrap();
        assert_eq!(act.len(), 1);
        assert_eq!(act[0].id, "1");
    }
}

use std::collections::HashMap;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io;
use std::marker::PhantomData;
use std::os::fd::AsRawFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};

use crate::model::{Color, Note, State};

const NOTE_COLUMNS: &str = "id, content, color, x, y, w, h, z, state, keep_above, created_at, updated_at, deleted_at, formats, font";
/// Columns present in schema v1 databases (no `formats`); used when reading possibly-old corrupt files.
const NOTE_COLUMNS_V1: &str = "id, content, color, x, y, w, h, z, state, keep_above, created_at, updated_at, deleted_at";
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS notes (
    id INTEGER PRIMARY KEY,
    content TEXT NOT NULL,
    color INTEGER NOT NULL,
    x INTEGER,
    y INTEGER,
    w INTEGER,
    h INTEGER,
    z INTEGER,
    state INTEGER NOT NULL,
    keep_above INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER,
    updated_at INTEGER,
    deleted_at INTEGER NULL
);
CREATE TABLE IF NOT EXISTS config (key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT);
";
const BACKUP_INTERVAL_SECS: i64 = 86_400;
const BACKUP_KEEP: usize = 7;

#[derive(Debug)]
pub enum StoreError {
    Io(io::Error),
    Sql(rusqlite::Error),
    Locked(String),
    Integrity(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io(err) => write!(f, "store I/O error: {err}"),
            StoreError::Sql(err) => write!(f, "store database error: {err}"),
            StoreError::Locked(message) => write!(f, "store lock error: {message}"),
            StoreError::Integrity(message) => write!(f, "store integrity error: {message}"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Io(err) => Some(err),
            StoreError::Sql(err) => Some(err),
            StoreError::Locked(_) | StoreError::Integrity(_) => None,
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(err: io::Error) -> Self {
        StoreError::Io(err)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(err: rusqlite::Error) -> Self {
        StoreError::Sql(err)
    }
}

pub struct Store {
    conn: Connection,
    _lock: File,
    _not_send: PhantomData<Rc<()>>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Store, StoreError> {
        DirBuilder::new().recursive(true).mode(0o700).create(dir)?;

        let lock_path = dir.join("lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)?;
        // SAFETY: `lock` owns a valid open file descriptor for the duration of the call, and
        // flock only inspects that descriptor.
        let rc = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Err(StoreError::Locked(format!(
                "{} is already in use ({})",
                dir.display(),
                io::Error::last_os_error()
            )));
        }

        let conn = Connection::open(dir.join("notes.db"))?;
        conn.busy_timeout(Duration::from_millis(5_000))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        // Keep the write-ahead log small: it is checkpointed on quit and never grows past 1 MiB when idle.
        conn.pragma_update(None, "journal_size_limit", 1_048_576i64)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        ensure_column(&conn, "formats", "TEXT NOT NULL DEFAULT ''")?;
        ensure_column(&conn, "font", "TEXT NOT NULL DEFAULT ''")?;
        conn.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES ('schema_version', '1')",
            [],
        )?;

        Ok(Store {
            conn,
            _lock: lock,
            _not_send: PhantomData,
        })
    }

    pub fn quick_check(&self) -> Result<(), StoreError> {
        self.check("quick_check")
    }

    pub fn full_check(&self) -> Result<(), StoreError> {
        self.check("integrity_check")
    }

    fn check(&self, pragma: &str) -> Result<(), StoreError> {
        let mut stmt = self.conn.prepare(&format!("PRAGMA {pragma}"))?;
        let mut rows = stmt.query([])?;
        let mut problems = Vec::new();
        while let Some(row) = rows.next()? {
            let line: String = row.get(0)?;
            if line != "ok" {
                problems.push(line);
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(StoreError::Integrity(format!(
                "{pragma} failed: {}",
                problems.join("; ")
            )))
        }
    }

    pub fn create_note(
        &self,
        now: i64,
        color: Color,
        x: i64,
        y: i64,
        w: i64,
        h: i64,
    ) -> Result<i64, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO notes (content, color, x, y, w, h, z, state, keep_above, created_at, updated_at, deleted_at)
             VALUES ('', ?1, ?2, ?3, ?4, ?5, 0, ?6, 0, ?7, ?7, NULL)",
            params![color.as_i64(), x, y, w, h, State::Open.as_i64(), now],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    /// Moves WAL pages into the main file and truncates the WAL (called on clean quit).
    pub fn checkpoint(&self) -> Result<(), StoreError> {
        self.conn.pragma_update(None, "wal_checkpoint", "TRUNCATE")?;
        Ok(())
    }

    pub fn set_font(&self, id: i64, font: &str, now: i64) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE notes SET font = ?1, updated_at = ?2 WHERE id = ?3",
            params![font, now, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn update_content(&self, id: i64, text: &str, formats: &str, now: i64) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE notes SET content = ?1, formats = ?2, updated_at = ?3 WHERE id = ?4",
            params![text, formats, now, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn update_geometry(
        &self,
        id: i64,
        x: i64,
        y: i64,
        w: i64,
        h: i64,
    ) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE notes SET x = ?1, y = ?2, w = ?3, h = ?4 WHERE id = ?5",
            params![x, y, w, h, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_color(&self, id: i64, color: Color) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE notes SET color = ?1 WHERE id = ?2",
            params![color.as_i64(), id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Stores the stacking order of all open notes in ONE transaction (one disk sync, not one per note).
    pub fn set_z_all(&self, order: &[i64]) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        for (index, id) in order.iter().enumerate() {
            tx.execute("UPDATE notes SET z = ?1 WHERE id = ?2", params![index as i64, id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_keep_above(&self, id: i64, keep_above: bool) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE notes SET keep_above = ?1 WHERE id = ?2",
            params![keep_above as i64, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_state(&self, id: i64, state: State, now: i64) -> Result<(), StoreError> {
        let deleted_at = if state == State::Trashed {
            Some(now)
        } else {
            None
        };
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "UPDATE notes SET state = ?1, updated_at = ?2, deleted_at = ?3 WHERE id = ?4",
            params![state.as_i64(), now, deleted_at, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn purge_trashed(&self, older_than: i64) -> Result<usize, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let removed = tx.execute(
            "DELETE FROM notes WHERE state = ?1 AND deleted_at IS NOT NULL AND deleted_at < ?2",
            params![State::Trashed.as_i64(), older_than],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    /// Deletes hidden or trashed notes that have no text. Empty notes are not kept.
    pub fn purge_empty(&self) -> Result<usize, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let removed = tx.execute(
            "DELETE FROM notes WHERE state IN (?1, ?2) AND TRIM(content) = ''",
            params![State::Hidden.as_i64(), State::Trashed.as_i64()],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    pub fn purge_all_trashed(&self) -> Result<usize, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let removed = tx.execute(
            "DELETE FROM notes WHERE state = ?1",
            params![State::Trashed.as_i64()],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    pub fn list_by_state(&self, state: State) -> Result<Vec<Note>, StoreError> {
        let sql = format!(
            "SELECT {NOTE_COLUMNS} FROM notes WHERE state = ?1 ORDER BY updated_at DESC, id DESC"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(params![state.as_i64()], map_note)?;
        let mut notes = Vec::new();
        for row in rows {
            notes.push(row?);
        }
        Ok(notes)
    }

    pub fn get(&self, id: i64) -> Result<Option<Note>, StoreError> {
        let sql = format!("SELECT {NOTE_COLUMNS} FROM notes WHERE id = ?1");
        let note = self
            .conn
            .query_row(&sql, params![id], map_note)
            .optional()?;
        Ok(note)
    }

    /// Deletes a note outright, whatever its state (used for empty notes that are closed).
    pub fn discard_note(&self, id: i64) -> Result<bool, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let removed = tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(removed > 0)
    }

    pub fn delete_note(&self, id: i64) -> Result<bool, StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        let removed = tx.execute(
            "DELETE FROM notes WHERE id = ?1 AND state = ?2",
            params![id, State::Trashed.as_i64()],
        )?;
        tx.commit()?;
        Ok(removed > 0)
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>, StoreError> {
        let value = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(value)
    }

    pub fn get_config(&self, key: &str) -> Result<Option<String>, StoreError> {
        let value = self
            .conn
            .query_row("SELECT value FROM config WHERE key = ?1", params![key], |row| row.get(0))
            .optional()?;
        Ok(value)
    }

    #[allow(dead_code)] // used by tests and future preferences
    pub fn set_config(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO config(key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn backup_if_due(&self, dest_dir: &Path, now: i64) -> Result<bool, StoreError> {
        let day = now.div_euclid(BACKUP_INTERVAL_SECS);
        let last_day: Option<i64> = self
            .conn
            .query_row(
                "SELECT CAST(value AS INTEGER) FROM config WHERE key = 'last_backup_day'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if last_day == Some(day) {
            return Ok(false);
        }

        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dest_dir)?;

        let mut path = dest_dir.join(format!("notes-{now}.db"));
        let mut suffix = 0_u32;
        while path.exists() {
            suffix += 1;
            path = dest_dir.join(format!("notes-{now}-{suffix}.db"));
        }
        self.conn.execute(
            "VACUUM INTO ?1",
            params![path.to_string_lossy().to_string()],
        )?;
        self.conn.execute(
            "INSERT OR REPLACE INTO config(key, value) VALUES ('last_backup_day', ?1)",
            params![day.to_string()],
        )?;
        prune_backups(dest_dir, BACKUP_KEEP)?;
        Ok(true)
    }

    fn insert_note_raw(&self, note: &Note) -> rusqlite::Result<usize> {
        self.conn.execute(
            "INSERT OR REPLACE INTO notes (id, content, color, x, y, w, h, z, state, keep_above, created_at, updated_at, deleted_at, formats, font)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                note.id,
                note.content,
                note.color.as_i64(),
                note.x,
                note.y,
                note.w,
                note.h,
                note.z,
                note.state.as_i64(),
                note.keep_above as i64,
                note.created_at,
                note.updated_at,
                note.deleted_at,
                note.formats,
                note.font
            ],
        )
    }
}

fn map_note(row: &rusqlite::Row<'_>) -> rusqlite::Result<Note> {
    Ok(Note {
        id: row.get(0)?,
        content: row.get(1)?,
        color: Color::from_i64(row.get(2)?),
        x: row.get::<_, Option<i64>>(3)?.unwrap_or(0),
        y: row.get::<_, Option<i64>>(4)?.unwrap_or(0),
        w: row.get::<_, Option<i64>>(5)?.unwrap_or(0),
        h: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
        z: row.get::<_, Option<i64>>(7)?.unwrap_or(0),
        state: State::from_i64(row.get(8)?),
        keep_above: row.get::<_, i64>(9)? != 0,
        created_at: row.get::<_, Option<i64>>(10)?.unwrap_or(0),
        updated_at: row.get::<_, Option<i64>>(11)?.unwrap_or(0),
        deleted_at: row.get(12)?,
        formats: if row.as_ref().column_count() > 13 {
            row.get::<_, Option<String>>(13)?.unwrap_or_default()
        } else {
            String::new()
        },
        font: if row.as_ref().column_count() > 14 {
            row.get::<_, Option<String>>(14)?.unwrap_or_default()
        } else {
            String::new()
        },
    })
}

fn prune_backups(dir: &Path, keep: usize) -> Result<(), StoreError> {
    let mut backups: Vec<(SystemTime, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("notes-") || !name.ends_with(".db") {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .unwrap_or(UNIX_EPOCH);
        backups.push((modified, entry.path()));
    }
    backups.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, path) in backups.into_iter().skip(keep) {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(StoreError::Io(err)),
        }
    }
    Ok(())
}

#[derive(Debug, Default, Clone)]
pub struct RecoveryReport {
    pub recovered: bool,
    pub quarantine_dir: Option<PathBuf>,
    pub moved_files: Vec<PathBuf>,
    pub notes_copied: usize,
    pub notes_skipped: usize,
    pub config_copied: usize,
    pub config_skipped: usize,
    pub meta_copied: usize,
    pub meta_skipped: usize,
    pub errors: Vec<String>,
}

impl RecoveryReport {
    pub fn copied_total(&self) -> usize {
        self.notes_copied + self.config_copied + self.meta_copied
    }

    pub fn skipped_total(&self) -> usize {
        self.notes_skipped + self.config_skipped + self.meta_skipped
    }
}

fn is_corruption(err: &StoreError) -> bool {
    match err {
        StoreError::Integrity(_) => true,
        StoreError::Sql(err) => matches!(
            err.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
        ),
        StoreError::Io(_) | StoreError::Locked(_) => false,
    }
}

pub fn open_or_recover(dir: &Path) -> Result<(Store, RecoveryReport), StoreError> {
    match Store::open(dir) {
        Ok(store) => match store.quick_check() {
            Ok(()) => Ok((store, RecoveryReport::default())),
            Err(_) => {
                drop(store);
                recover(dir)
            }
        },
        Err(err) if is_corruption(&err) => recover(dir),
        Err(err) => Err(err),
    }
}

fn recover(dir: &Path) -> Result<(Store, RecoveryReport), StoreError> {
    let mut report = RecoveryReport {
        recovered: true,
        ..RecoveryReport::default()
    };
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_secs())
        .unwrap_or(0);
    let mut quarantine = dir.join(format!("corrupt-{ts}"));
    let mut suffix = 0_u32;
    while quarantine.exists() {
        suffix += 1;
        quarantine = dir.join(format!("corrupt-{ts}-{suffix}"));
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&quarantine)?;

    for name in ["notes.db", "notes.db-wal", "notes.db-shm"] {
        let source = dir.join(name);
        if source.exists() {
            let target = quarantine.join(name);
            std::fs::rename(&source, &target)?;
            report.moved_files.push(target);
        }
    }

    let store = Store::open(dir)?;
    let corrupt_db = quarantine.join("notes.db");
    if corrupt_db.exists() {
        copy_notes_best_effort(&corrupt_db, &store, &mut report);
        copy_kv_best_effort(&corrupt_db, &store.conn, "config", false, &mut report);
        copy_kv_best_effort(&corrupt_db, &store.conn, "meta", true, &mut report);
    }
    report.quarantine_dir = Some(quarantine);
    Ok((store, report))
}

fn copy_notes_best_effort(source: &Path, dest: &Store, report: &mut RecoveryReport) {
    let conn = match Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => conn,
        Err(err) => {
            report
                .errors
                .push(format!("notes: gagal membuka {}: {err}", source.display()));
            return;
        }
    };
    let sql = format!("SELECT {NOTE_COLUMNS_V1} FROM notes");
    let mut stmt = match conn.prepare(&sql) {
        Ok(stmt) => stmt,
        Err(err) => {
            report.errors.push(format!("notes: gagal menyiapkan query: {err}"));
            return;
        }
    };
    let mut rows = match stmt.query([]) {
        Ok(rows) => rows,
        Err(err) => {
            report.errors.push(format!("notes: gagal membaca data: {err}"));
            return;
        }
    };
    loop {
        match rows.next() {
            Ok(Some(row)) => match map_note(row) {
                Ok(note) => {
                    if let Err(err) = dest.insert_note_raw(&note) {
                        report.notes_skipped += 1;
                        report
                            .errors
                            .push(format!("notes: gagal menyalin catatan {}: {err}", note.id));
                    } else {
                        report.notes_copied += 1;
                    }
                }
                Err(err) => {
                    report.notes_skipped += 1;
                    report
                        .errors
                        .push(format!("notes: baris tidak terbaca: {err}"));
                }
            },
            Ok(None) => break,
            Err(err) => {
                report
                    .errors
                    .push(format!("notes: pembacaan berhenti: {err}"));
                break;
            }
        }
    }
}

fn copy_kv_best_effort(
    source: &Path,
    dest: &Connection,
    table: &str,
    skip_schema_version: bool,
    report: &mut RecoveryReport,
) {
    let mut copied = 0_usize;
    let mut skipped = 0_usize;
    let conn = match Connection::open_with_flags(source, OpenFlags::SQLITE_OPEN_READ_ONLY) {
        Ok(conn) => conn,
        Err(err) => {
            report
                .errors
                .push(format!("{table}: gagal membuka {}: {err}", source.display()));
            return;
        }
    };
    let select = format!("SELECT key, value FROM {table}");
    let insert_sql = format!("INSERT OR IGNORE INTO {table}(key, value) VALUES (?1, ?2)");
    let mut select_stmt = match conn.prepare(&select) {
        Ok(stmt) => stmt,
        Err(err) => {
            report
                .errors
                .push(format!("{table}: gagal menyiapkan query: {err}"));
            return;
        }
    };
    let mut insert_stmt = match dest.prepare(&insert_sql) {
        Ok(stmt) => stmt,
        Err(err) => {
            report
                .errors
                .push(format!("{table}: gagal menyiapkan target: {err}"));
            return;
        }
    };
    let mut rows = match select_stmt.query([]) {
        Ok(rows) => rows,
        Err(err) => {
            report
                .errors
                .push(format!("{table}: gagal membaca data: {err}"));
            return;
        }
    };
    loop {
        let row = match rows.next() {
            Ok(Some(row)) => row,
            Ok(None) => break,
            Err(err) => {
                report
                    .errors
                    .push(format!("{table}: pembacaan berhenti: {err}"));
                break;
            }
        };
        let key: String = match row.get(0) {
            Ok(key) => key,
            Err(err) => {
                skipped += 1;
                report
                    .errors
                    .push(format!("{table}: key tidak terbaca: {err}"));
                continue;
            }
        };
        if skip_schema_version && key == "schema_version" {
            continue;
        }
        let value: Option<String> = match row.get(1) {
            Ok(value) => value,
            Err(err) => {
                skipped += 1;
                report
                    .errors
                    .push(format!("{table}: value untuk '{key}' tidak terbaca: {err}"));
                continue;
            }
        };
        match insert_stmt.execute(params![key, value]) {
            Ok(_) => copied += 1,
            Err(err) => {
                skipped += 1;
                report
                    .errors
                    .push(format!("{table}: gagal menyalin '{key}': {err}"));
            }
        }
    }
    match table {
        "config" => {
            report.config_copied += copied;
            report.config_skipped += skipped;
        }
        "meta" => {
            report.meta_copied += copied;
            report.meta_skipped += skipped;
        }
        _ => {}
    }
}

pub const DEBOUNCE_MS: i64 = 500;
pub const DEADLINE_MS: i64 = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Schedule {
        id: i64,
        generation: u64,
        due_ms: i64,
    },
    Flush {
        id: i64,
        generation: u64,
    },
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    generation: u64,
    first_edit_ms: i64,
    due_ms: i64,
}

#[derive(Debug, Default)]
pub struct Scheduler {
    pending: HashMap<i64, Pending>,
    generations: HashMap<i64, u64>,
}

impl Scheduler {
    pub fn new() -> Self {
        Scheduler::default()
    }

    pub fn on_edit(&mut self, id: i64, now_ms: i64) -> Action {
        let expired = self
            .pending
            .get(&id)
            .is_some_and(|pending| now_ms >= pending.first_edit_ms + DEADLINE_MS);
        if expired && let Some(action) = self.flush(id) {
            return action;
        }

        if let Some(pending) = self.pending.get_mut(&id) {
            let hard_deadline = pending.first_edit_ms + DEADLINE_MS;
            pending.due_ms = (now_ms + DEBOUNCE_MS).min(hard_deadline);
            return Action::Schedule {
                id,
                generation: pending.generation,
                due_ms: pending.due_ms,
            };
        }

        let generation = self.generations.get(&id).copied().unwrap_or(0);
        let due_ms = now_ms + DEBOUNCE_MS;
        self.pending.insert(
            id,
            Pending {
                generation,
                first_edit_ms: now_ms,
                due_ms,
            },
        );
        Action::Schedule {
            id,
            generation,
            due_ms,
        }
    }

    pub fn on_flush(&mut self, id: i64) -> Option<Action> {
        self.flush(id)
    }

    #[allow(dead_code)]
    pub fn next_due(&self) -> Option<(i64, u64, i64)> {
        self.pending
            .iter()
            .map(|(id, pending)| (*id, pending.generation, pending.due_ms))
            .min_by_key(|entry| (entry.2, entry.0))
    }

    pub fn is_current(&self, id: i64, generation: u64) -> bool {
        self.pending
            .get(&id)
            .is_some_and(|pending| pending.generation == generation)
    }

    fn flush(&mut self, id: i64) -> Option<Action> {
        let pending = self.pending.remove(&id)?;
        let next = pending.generation.wrapping_add(1);
        self.generations.insert(id, next);
        Some(Action::Flush {
            id,
            generation: pending.generation,
        })
    }
}

/// Adds a column to databases created before it existed.
fn ensure_column(conn: &Connection, name: &str, definition: &str) -> Result<(), StoreError> {
    let mut stmt = conn.prepare("PRAGMA table_info(notes)")?;
    let has_column = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .any(|existing| existing == name);
    if !has_column {
        conn.execute(&format!("ALTER TABLE notes ADD COLUMN {name} {definition}"), [])?;
    }
    Ok(())
}

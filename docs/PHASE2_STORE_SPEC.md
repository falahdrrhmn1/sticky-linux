# Phase 2 spec: storage layer

Target files: src/main.rs (replace with `mod model; mod store;` and an empty fn main for now), src/model.rs, src/store.rs, tests/store.rs. NO GTK code.

## model.rs
- `pub enum Color { Yellow, Blue, Green, Pink, Purple, Gray }` with `as_i64`/`from_i64` (unknown -> Yellow).
- `pub enum State { Open=0, Hidden=1, Trashed=2 }` with `as_i64`/`from_i64`.
- `pub struct Note { pub id: i64, pub content: String, pub color: Color, pub x: i64, pub y: i64, pub w: i64, pub h: i64, pub z: i64, pub state: State, pub keep_above: bool, pub created_at: i64, pub updated_at: i64, pub deleted_at: Option<i64> }`

## store.rs
- `pub struct Store { conn: rusqlite::Connection, _lock: std::fs::File, _not_send: PhantomData<Rc<()>> }`
- `pub fn open(dir: &Path) -> Result<Store, StoreError>`:
  - create dir with mode 0700 (std::os::unix::fs::DirBuilderExt)
  - exclusive flock on `dir/lock` via libc::flock(LOCK_EX|LOCK_NB); on failure return a clear error
  - open `dir/notes.db`; PRAGMA journal_mode=WAL; synchronous=FULL; busy_timeout=5000; foreign_keys=ON
  - create schema if missing: notes(id INTEGER PRIMARY KEY, content TEXT NOT NULL, color INTEGER NOT NULL, x INTEGER, y INTEGER, w INTEGER, h INTEGER, z INTEGER, state INTEGER NOT NULL, keep_above INTEGER NOT NULL DEFAULT 0, created_at INTEGER, updated_at INTEGER, deleted_at INTEGER NULL); config(key TEXT PRIMARY KEY, value TEXT); meta(key TEXT PRIMARY KEY, value TEXT). Store schema_version=1 in meta.
- `pub fn quick_check(&self) -> Result<(), StoreError>` runs PRAGMA quick_check.
- `pub fn create_note(&self, now: i64, color: Color, x,y,w,h) -> Result<i64>`, `update_content(id, text, now)`, `update_geometry(id, x,y,w,h)`, `set_color(id, c)`, `set_z(id, z)`, `set_keep_above(id, bool)`, `set_state(id, State, now)` (sets deleted_at when Trashed, clears it when restored), `purge_trashed(older_than: i64) -> usize`, `list_by_state(State) -> Vec<Note>`, `get(id) -> Option<Note>`.
  - Each mutation = one transaction.
- `pub fn backup_if_due(&self, dest_dir: &Path, now: i64) -> Result<bool>`: VACUUM INTO once per day, keep newest 7 files.
- Recovery: `pub fn open_or_recover(dir) -> Result<(Store, RecoveryReport)>`: if quick_check fails, close connection, move notes.db, notes.db-wal, notes.db-shm (those that exist) to dir/corrupt-<unix ts>/, create fresh DB, then best-effort copy rows from the corrupt DB (read-only attach not required; open it separately read-only and iterate with SELECT, skipping rows that error). Report counts.

## Scheduler (pure, no timers)
- `pub struct Scheduler` with `on_edit(id, now_ms) -> Action` and `on_flush(id)`.
- Rule: debounce 500 ms (reset on each edit); deadline 2000 ms measured from the first unflushed edit (NOT reset). Returns the next due time or flush action. Per-note generation counter increments on flush; a stale scheduled action carries the old generation and must be ignored.
- Expose `pub fn next_due(&self) -> Option<(i64 id, u64 gen, i64 due_ms)>` or similar; keep it simple.

## Tests (tests/store.rs, use std::env::temp_dir with unique subdir, cleanup after)
- Unicode round-trip (Indonesian text, emoji), empty content, 1 MB content.
- persistence across close and reopen.
- second open of same dir fails while first is alive.
- garbage notes.db -> open_or_recover quarantines it and returns a fresh working store.
- purge_trashed removes only old trashed notes.
- backup_if_due: first call true, second same day false.
- scheduler: debounce resets; deadline does not reset; stale generation ignored.

## Acceptance
- `cargo test` passes. Paste the real summary line.
- Zero `unsafe` except the libc::flock call (document it with a SAFETY comment).
- No new crates beyond those already in Cargo.toml (tempfile only if essential).
Write the files first, then test. Keep the final answer under 25 lines.

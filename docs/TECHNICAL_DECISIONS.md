# Technical Decisions (Phase 1, revision 3)

Status: revision 3, after arch-review-1 and arch-review-2 (docs/reviews/). Still a design; no code or tests exist yet. Items marked PLANNED are not implemented. MEASURE = not yet collected.

## D1. Toolkit: GTK3 via gtk-rs
- Installed: gtk+-3.0 3.24.49. GTK4/libadwaita NOT installed (needs sudo, not approved).
- Target X11 + xfwm4 4.20. GTK3 is in maintenance mode; revisit when GTK4 can be installed.
- Rejected: Electron, Tauri, Python runtime.

## D2. Language: Rust stable. Zero `unsafe` planned; any occurrence documented in SECURITY_AUDIT.md.

## D3. Storage: SQLite via rusqlite, `bundled` feature
- Bundled avoids dependence on the system SQLite version.
- `Store` holds `Connection` plus `PhantomData<Rc<()>>`, making it `!Send` and `!Sync`. It lives on the GTK main thread only. PLANNED: compile-fail test asserting `Store: !Send`.
- Data directory: `$XDG_DATA_HOME/sticky-linux/`, created with mode 0700. Files are opened only from there.
- Single-instance: `flock` on a lock file in the data directory is the primary guard (works across sessions and users sharing a path). GApplication unique-app is only the UI-activation path (second launch raises the Notes window). `busy_timeout=5000` as fallback.

## D4. Schema (v1)
- `notes(id INTEGER PK, content TEXT, color INTEGER, x, y, w, h INTEGER, z INTEGER, state INTEGER, keep_above INTEGER, created_at, updated_at, deleted_at NULL)`
  - `state`: 0 = open, 1 = hidden, 2 = trashed.
  - `z`: stack position among open notes, rewritten when the order changes (window raised/lowered, detected via GTK focus/stacking events). Restore sorts by `z`. xfwm4 may still reorder windows; restore order is best-effort.
- `config(key TEXT PK, value TEXT)`, defaults in code.
- `meta(key TEXT PK, value TEXT)`: schema version, `clean_shutdown` flag, last full check, last backup date.

## D5. Durability
- `journal_mode=WAL`, `synchronous=FULL` for all commits.
- Text: per dirty note, two one-shot timers: debounce 500 ms (reset on keystroke), deadline 2 s from the first unsaved keystroke (not reset). Whichever fires first flushes. Owned by `store`.
- Geometry: commit after 300 ms without a geometry change (settle), plus on hide, delete, and quit. Not "at drag end": xfwm4 gives no reliable drag-end signal for all cases. Commits are at most one per settle period.
- Color, z, keep_above, create, hide, trash: commit immediately.
- Every flush cancels that note's pending timers and bumps its generation counter first, so a stale timer cannot overwrite newer state.
- Quit: if any flush fails, quit is cancelled and the user is told. Nothing is discarded silently.

## D6. Signals and main loop
- SIGTERM/SIGINT are handled with `g_unix_signal_add` on the GLib main loop, NOT a POSIX signal handler. The handler then runs the normal flush and quit path. SQLite is never called from signal context.

## D7. Stated loss guarantees (precise)
- SIGKILL / crash: at most the text typed in the last 2 s is lost, provided the main loop is not blocked. Blocking work is limited to startup checks and backups (D8), which run only at startup or clean quit. PLANNED test: type for 10 s, SIGKILL, check loss ≤ 2 s of input.
- Power loss: `synchronous=FULL` is intended to keep committed data. NOT VERIFIED. Claim stays "unverified" until tested with a dm-flakey or QEMU harness (Phase 5).
- Page cache, application buffering, and device write cache are separate layers; only the FULL commit path plus the filesystem's fsync behavior gives the guarantee.

## D8. Deletion, backup, recovery
- Close = hide (`state=1`), restorable from the Notes window. Launching the app again while it runs raises that window.
- Delete = trash (`state=2`, `deleted_at` set). Purge after 30 days, or via "Empty Trash" with confirmation. Purge and backup run at startup or clean quit only, never during normal use.
- Backup: `VACUUM INTO` at startup, at most once per day, keeping 7 files. Not a file copy of a live WAL DB.
- Startup check: `PRAGMA quick_check` every launch; `integrity_check` only after an unclean shutdown or weekly. Cost MEASURE.
- Corruption: close the connection, move `notes.db`, `-wal`, `-shm` (any that exist) into `corrupt-<timestamp>/`. Best-effort recovery: read each table with rusqlite and skip unreadable rows into a fresh DB. `.dump` is NOT used; it fails on corrupt DBs. The user is told what was recovered and what was not.

## D9. Undo/redo
- Byte-bounded, diff-based: 256 KiB history per note. Storage cost counted against the RAM budget (MEASURE with 20 notes).

## D10. Timers and threads
- No worker threads. No polling.
- Dirty-note timers as in D5. Caret blink runs only while a note has focus. Idle target is measured with no focused note.

## D11. Window behavior (X11 / xfwm4)
- New note: focus grabbed on creation. Restored notes: `set_focus_on_map(false)`.
- Restore clamps to the work area of the containing monitor; falls back to primary if that monitor is gone. MEASURE on hotplug.
- Workspaces: a note stays on the workspace it was made on. "Sticky on all workspaces" is a per-note option, default off. MEASURE on xfwm4 4.20.
- Always-on-top: per note, default off, via `set_keep_above`, persisted in `keep_above`.
- Decorations: standard xfwm4 title bar in v1. Custom title bar deferred until visual research.

## D12. Text editing (v1)
- Plain text in `GtkTextView`. No rich text in v1. Select all, copy, paste, Unicode from GTK. Undo per D9.

## D13. Colors
- Placeholder palette only. The macOS Stickies palette is NOT verified yet.

## D14. Tests (all PLANNED; none exist yet)
- Unit tests: model and undo logic.
- Integration: spawn binary, SIGKILL and SIGTERM at chosen points, relaunch, check persistence. Kill points are scheduled deterministically, not random, to avoid flakiness.
- Fault injection: failpoints in `store` for write errors (ENOSPC/EIO) under a test-only feature flag.
- Corruption: quarantine and recovery tests with truncated and garbage DB files, including with and without sidecars.
- Two-instance test via flock.
- Compile-fail test: `Store: !Send`.
- Xvfb for window placement; real XFCE for final QA.

## Resource budget (MEASURE on target)
- Idle RSS < 50 MB. Idle CPU ≈ 0%. Startup < 1 s. Binary size.
- Machine uses ~5.5 GiB of 7.3 GiB; measure process RSS, not system free memory.
- Disk: 6.4 GB free (88% used). Monitor `target/`; `cargo clean` after large builds.

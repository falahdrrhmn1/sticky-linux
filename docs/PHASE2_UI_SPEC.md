# Phase 2 spec: GTK3 UI (src/main.rs, src/app.rs, src/note_window.rs, src/notes_window.rs)

Storage API already exists: src/store.rs (Store, open_or_recover, Scheduler, DEBOUNCE_MS, DEADLINE_MS) and src/model.rs. Read only the signatures you need (rg -n 'pub fn|pub struct|pub enum' src/). Do not change store.rs semantics; if you need a new store method, add it and say so.

## Startup (main.rs)
- Data dir: $XDG_DATA_HOME/sticky-linux, fallback ~/.local/share/sticky-linux.
- open_or_recover(dir); on recovery, show a GTK message dialog with the RecoveryReport numbers.
- quick_check already runs inside open_or_recover; backup_if_due(dir/backups, now).
- Open a note window for every state=Open note, ordered by z. Restored windows: set_focus_on_map(false).
- If the lock is held by another instance: print a clear message to stderr and exit 1 (activation of the running instance is a later task; document it as limitation).

## Note window (note_window.rs)
- gtk::Window, default size 220x220, title hidden or "Catatan" (plain), GtkTextView with wrap WORD, left/right margins 8px.
- Background via CSS provider per Color. PLACEHOLDER hex values: Yellow #FFF7A6, Blue #A8D8FF, Green #B9F5B0, Pink #FFB8D8, Purple #D8B8FF, Gray #DCDCDC. Use one CssProvider for the whole app, per-note class names, NOT a new provider per window.
- Keyboard: Ctrl+N new note (grab focus), Ctrl+W hide note, Ctrl+Q quit app. Ctrl+Z/Ctrl+Y: GtkTextView has no undo; implement NOTHING for now and list it as a limitation.
- Right-click menu: Color submenu, Keep above (CheckMenuItem), Move to trash (confirm dialog).
- Window close (WM X button): hide, never delete. Flush before hide.

## Edit → persistence
- buffer.changed: id = note id; call scheduler.on_edit(id, now_ms). If it returns Action::Schedule, make one glib::timeout_add_local_once for due_ms - now_ms. If it returns Action::Flush, flush immediately.
- Flush: read the CURRENT buffer text at flush time (not the text that scheduled it), call store.update_content, then scheduler.on_flush / is_current check so a stale timer does nothing.
- Use a monotonic clock for now_ms (std::time::Instant from app start), not wall clock.
- No polling timers. A timer exists only while a note is dirty.

## Geometry
- connect configure-event: if position/size changed, schedule a one-shot 300 ms settle timer per window; on fire, store.update_geometry. Cancel and reschedule on each change (only one pending per window).
- Keep z in sync: when a window is focused in/out, recompute z order and store.set_z (immediate write).

## Colors and keep-above
- set_color and set_keep_above: immediate store write and immediate visual update.

## Quit
- Ctrl+Q and SIGTERM/SIGINT via glib::unix_signal_add_local (NOT libc signal handlers): flush all dirty notes; if any flush fails, show error dialog and CANCEL quit.
- Clean shutdown: store.set clean_shutdown=1 in meta (add a Store method set_meta/get_meta if missing); set 0 on startup after check.

## Notes window (notes_window.rs)
- Lists state=Hidden and state=Trashed notes (store.list_by_state). Each row: first line of text (truncated 40 chars), buttons Show (set Open and open window), Restore (from trash), Delete forever (confirm). Button "Empty trash" (confirm) uses purge_trashed(now).
- Opened from the File/menu-less UI: a Ctrl+L shortcut in any note, plus it opens automatically if there are zero open notes at startup.

## Constraints
- GTK3 only (gtk 0.18). No GTK4, no libadwaita, no new crates unless essential (state why).
- Single GTK main thread. No std::thread. No Arc<Mutex>.
- No unsafe. No network. No telemetry.

## Verification (must be done, report output)
1. `cargo build` succeeds; `cargo clippy --all-targets -- -D warnings` (report result honestly).
2. `cargo test` still passes.
3. Smoke test under Xvfb: `Xvfb :99 &` then `DISPLAY=:99 timeout 5 target/debug/sticky-linux` with XDG_DATA_HOME set to a temp dir; confirm exit is by timeout (no panic). Then create a note with xdotool or just run again to confirm persisted content reloads (run once to create a note via a debug flag `--create-demo` that inserts a note with text "uji", then run again without flags and check the window title/content via xdotool or by reading the DB with rusqlite test helper). Report exact commands and output.

Report: files changed, limitations, test output summary (real), and anything not done.

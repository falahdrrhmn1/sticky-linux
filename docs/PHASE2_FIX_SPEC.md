# Fix spec from code review (docs/reviews/code-review-ui-1.md)

Fix in this order. Keep changes minimal. Run `cargo build`, `cargo clippy --all-targets -- -D warnings`, `cargo test` after each group; all must pass.

## H1 (High) store.rs open_or_recover
- Only call recover() when the error is corruption (rusqlite ErrorCode::DatabaseCorrupt / NotADatabase, or quick_check failure). For other errors (locked, I/O, ENOSPC, busy) return the error without moving files.

## H2 (High) autosave failure (app.rs flush path)
- On update_content failure: keep the note dirty, re-arm a retry timer (2 s, one-shot, max 5 retries with 2 s backoff), and show a non-blocking warning in that note's window title or a GTK InfoBar ("Gagal menyimpan, mencoba lagi"). On success, clear the warning.
- On quit, if any note is still dirty after retries: keep the app open and show a blocking dialog with "Coba lagi" / "Keluar tanpa menyimpan" (default: Coba lagi).

## H3 (High) first-run / no-window state
- NotesWindow must have buttons "Catatan baru" (creates note and opens it) and "Keluar" (quit with the same flush rule).
- Add a Ctrl+N accelerator on NotesWindow.
- When the last open note is hidden, open NotesWindow automatically.

## M1 (Medium) geometry flush before close/quit/trash
- Before hide, trash, quit: if a geometry settle timer is pending, cancel it and commit update_geometry now. Cancelling the GLib source must not drop the value.

## M2 (Medium) restore clamp
- When restoring geometry, clamp x,y so the window's rectangle lies inside the work area of the monitor containing its origin (gdk Display/Monitor geometry); fall back to primary monitor.

## M3 (Medium) show_note ordering
- Open the window first; only set state=Open after the window was created successfully. On failure, leave state unchanged and show an error dialog.

## M4 (Medium) silent read/write errors in app.rs
- Do not render an empty list when list_by_state fails; show an error label instead.
- Failures of set_z/update_geometry: log AND retry once; surface a warning if still failing.

## M5 (Medium) recovery report
- copy_notes_best_effort / copy_kv_best_effort: record per-source errors in RecoveryReport (add field `errors: Vec<String>`) instead of silently returning. Show errors in the dialog.

## M6 (Medium) scheduled maintenance (D8)
- On startup (after open): run purge_trashed(now - 30 days) and, if clean_shutdown was 0 or the last full check is > 7 days, run integrity_check (add Store::full_check) and record the date in meta.

## L1 (Low) hidden notes out of z order
- Hidden/trashed notes must not be in the open z order; write z only for open notes and only when order changes.

## L2 (Low) empty trash boundary
- Empty trash must purge all trashed notes (use a separate Store::purge_all_trashed()), not deleted_at < now.

## L3 (Low) no panic on buffer access
- Replace view.buffer().expect(...) with a Option-handling path that returns early.

## L4 (Low) clean_shutdown flag order
- Set clean_shutdown=0 only after gtk::init succeeds.

## L5 (Low) unsafe documentation
- Create SECURITY_AUDIT.md (short): list the single unsafe block in store.rs (flock), why it is sound (valid fd from File, constant flags, return checked).

Report: per item, DONE or NOT DONE with reason, and the real cargo test summary line.

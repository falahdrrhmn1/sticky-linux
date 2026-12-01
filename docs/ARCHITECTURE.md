# Architecture (Phase 1, revision 2)

See docs/TECHNICAL_DECISIONS.md for rationale (D-numbers below refer to it).

## Modules (src/)
- `main.rs`: GApplication lifecycle, UI activation for second launch, `g_unix_signal_add` for SIGTERM/SIGINT (→ flush → quit), flock on data dir, startup checks and backup.
- `model.rs`: `Note`, `State` (open/hidden/trashed), `Color`, geometry clamping. Pure logic, no GTK types, unit-tested.
- `store.rs`: the only module that runs SQL. Owns the `Connection`. Owns the flush scheduler (debounce + 2 s deadline timers, per-note generation counter). `!Sync`.
- `window.rs`: one `NoteWindow` per open note: GtkTextView, geometry signals, drag-end detection, dirty tracking. Emits events to `manager`, never writes to DB directly.
- `manager.rs`: owns the set of note windows; create / hide / trash / restore; restore at startup; z-order bookkeeping.
- `undo.rs`: byte-bounded diff history per note (D9).
- `notes_window.rs`: the small list of hidden and trashed notes (D7). Opened by re-launching the app.
- `config.rs`: typed access to the `config` table with defaults.
- `log.rs`: stderr logging. No telemetry, no network.

## Data flow
1. Keystroke → `window` emits `Edited(id, gen)` → `store` marks dirty, (re)starts debounce timer; starts deadline timer if not already running.
2. Either timer fires, or a flush trigger occurs → `store` cancels both timers for that note, bumps generation, commits one transaction (synchronous=FULL).
3. Drag/resize end → `window` emits `GeometryDone(id, rect)` → `store` commits.
4. Color, z, hide, trash, create → `store` commits immediately.
5. Startup → `quick_check` (full check if unclean shutdown or weekly) → load notes with `state=0` → open windows; `state=1/2` only appear in the Notes window.

## Concurrency
- One thread only: the GTK main loop. `Store` is `!Send` and `!Sync` (D3). No `Mutex`/`Arc` around the DB.
- Single instance: flock on the data directory (D3). GApplication only activates the running instance.

## Failure handling
- Commit failure: retry once, then keep the in-memory state, show an error on that note, and block quit until a flush succeeds or the user explicitly chooses to quit with data at risk (default: cancel quit).
- DB corruption: D8 (quarantine existing sidecar files, best-effort row recovery, notify).

## Open items (blocking Phase 2)
- macOS Stickies visual reference (colors, default size, font, padding, title-bar look). Not researched yet.
- Confirm xfwm4 4.20 workspace/sticky behavior on this machine.
- Confirm user accepts the Notes window (D7) as the only extra UI.

# Sticky Linux

Native sticky notes for Linux (X11, XFCE/compiz), inspired by macOS Stickies.
Written in Rust with GTK 3. Fully offline, no telemetry, no network.

## Features
- Multiple notes, each with its own color, position, size and font.
- Plain formatting per selection: bold, italic, underline, strikethrough, font, size, text color, alignment, bullets, embedded images.
- Autosave to SQLite (WAL, `synchronous=FULL`), debounced; nothing needs to be saved manually.
- Close (×) hides a note; the Saved Notes window (⋯ on each note) lists hidden and trashed notes.
- `.stickynote` files: "Save to Desktop" writes one; double-click opens it as a new note.
- Single instance: launching again activates the running app (`--new-note` creates a note).

## Build and run
```sh
cargo build --release
./target/release/sticky-linux
```
Requires GTK 3 development files (`libgtk-3-dev`) and a C toolchain.

## Install launcher (no root)
```sh
scripts/install-launcher.sh
```
Installs the menu entry, icon, autostart at login (`--autostart`, stays quiet), and the `.stickynote` file type.

## Data
Stored in `$XDG_DATA_HOME/sticky-linux/notes.db` (default `~/.local/share/sticky-linux/`).
Empty notes are removed when closed. Daily backups are kept in `backups/`.

## Tests
```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

## Project docs
`docs/ARCHITECTURE.md`, `docs/TECHNICAL_DECISIONS.md`, `docs/VISUAL_REFERENCE.md`, `SECURITY_AUDIT.md`.

## Status
Personal project, tested on Debian 13 with XFCE and compiz. Visual match to macOS Stickies is approximate.

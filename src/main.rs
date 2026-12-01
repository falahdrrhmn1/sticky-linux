mod app;
mod format;
mod notefile;
mod model;
mod note_window;
mod notes_window;
mod store;
mod undo;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use gtk::prelude::*;

use model::Color;
use store::{open_or_recover, RecoveryReport, Store, StoreError};

const APP_ID: &str = "io.github.falahdrrhmn.StickyLinux";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let create_demo = args.iter().any(|arg| arg == "--create-demo");
    let new_note = args.iter().any(|arg| arg == "--new-note");
    // Started at login: stay in the background without opening Saved Notes.
    let autostart = args.iter().any(|arg| arg == "--autostart");
    let dir = data_dir();

    if create_demo {
        let (store, _report) = match open_or_recover(&dir) {
            Ok(opened) => opened,
            Err(err) => {
                eprintln!("sticky-linux: failed to open data dir {}: {err}", dir.display());
                return ExitCode::FAILURE;
            }
        };
        return create_demo_note(&store, app::wall_secs());
    }

    if gtk::init().is_err() {
        eprintln!("sticky-linux: failed to initialize GTK (check DISPLAY).");
        return ExitCode::FAILURE;
    }

    // A second launch does not open the database: it activates the running instance instead
    // (shows Saved Notes, or creates a note with --new-note).
    // Files given on the command line (double-clicked .stickynote files) are opened as notes.
    let files: Vec<PathBuf> = args
        .iter()
        .filter(|arg| !arg.starts_with("--"))
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .collect();
    let gapp = gtk::Application::new(Some(APP_ID), gtk::gio::ApplicationFlags::HANDLES_OPEN);
    if let Err(err) = gapp.register(None::<&gtk::gio::Cancellable>) {
        eprintln!("sticky-linux: failed to register application: {err}");
        return ExitCode::FAILURE;
    }
    if gapp.is_remote() {
        if autostart && files.is_empty() {
            // Already running (e.g. started twice at login): nothing to show.
            return ExitCode::SUCCESS;
        }
        if !files.is_empty() {
            let gfiles: Vec<gtk::gio::File> = files.iter().map(gtk::gio::File::for_path).collect();
            gapp.open(&gfiles, "");
        } else if new_note {
            gapp.activate_action("new-note", None);
        } else {
            gapp.activate();
        }
        return ExitCode::SUCCESS;
    }

    let (store, report) = match open_or_recover(&dir) {
        Ok(opened) => opened,
        Err(StoreError::Locked(message)) => {
            eprintln!("sticky-linux: database is locked by another process ({message}).");
            return ExitCode::FAILURE;
        }
        Err(err) => {
            eprintln!("sticky-linux: failed to open data dir {}: {err}", dir.display());
            return ExitCode::FAILURE;
        }
    };

    let now = app::wall_secs();
    run_maintenance(&store, now);
    match store.backup_if_due(&dir.join("backups"), now) {
        Ok(_) => {}
        Err(err) => eprintln!("sticky-linux: daily backup failed: {err}"),
    }

    if let Err(err) = store.set_meta("clean_shutdown", "0") {
        eprintln!("sticky-linux: failed to mark session running: {err}");
    }
    app::install_css();
    if report.recovered {
        show_recovery_dialog(&report);
    }

    let app = app::start(store);
    app::register_signal_handlers(&app);
    app::connect_application(&gapp, &app, autostart);
    {
        let app = app.clone();
        gapp.connect_open(move |_, gfiles, _| {
            for gfile in gfiles {
                if let Some(path) = gfile.path() {
                    app::import_note_file(&app, &path);
                }
            }
        });
    }
    // Keep the process alive even when every window is hidden.
    std::mem::forget(gapp.hold());
    let argv: Vec<String> = std::iter::once("sticky-linux".to_string())
        .chain(files.iter().map(|path| path.to_string_lossy().into_owned()))
        .collect();
    gapp.run_with_args(&argv);
    ExitCode::SUCCESS
}

const TRASH_RETENTION_SECS: i64 = 30 * 86_400;
const FULL_CHECK_INTERVAL_SECS: i64 = 7 * 86_400;

fn run_maintenance(store: &Store, now: i64) {
    match store.purge_empty() {
        Ok(0) => {}
        Ok(removed) => eprintln!("sticky-linux: {removed} empty notes removed"),
        Err(err) => eprintln!("sticky-linux: empty note cleanup failed: {err}"),
    }
    match store.purge_trashed(now.saturating_sub(TRASH_RETENTION_SECS)) {
        Ok(0) => {}
        Ok(removed) => eprintln!("sticky-linux: {removed} old trashed notes purged"),
        Err(err) => eprintln!("sticky-linux: scheduled trash purge failed: {err}"),
    }

    let clean = match store.get_meta("clean_shutdown") {
        Ok(value) => value,
        Err(err) => {
            eprintln!("sticky-linux: failed reading shutdown status: {err}");
            None
        }
    };
    let unclean = clean.as_deref() == Some("0");
    let last_check = match store.get_meta("last_full_check") {
        Ok(value) => value.and_then(|value| value.parse::<i64>().ok()),
        Err(err) => {
            eprintln!("sticky-linux: failed reading schedule integrity_check: {err}");
            None
        }
    };
    let check_due = last_check
        .map(|last| now.saturating_sub(last) > FULL_CHECK_INTERVAL_SECS)
        .unwrap_or(true);
    if !unclean && !check_due {
        return;
    }

    if unclean {
        eprintln!("sticky-linux: shutdown sebelumnya tidak clean; menjalankan integrity_check.");
    }
    match store.full_check() {
        Ok(()) => {
            if let Err(err) = store.set_meta("last_full_check", &now.to_string()) {
                eprintln!("sticky-linux: failed saving date integrity_check: {err}");
            }
        }
        Err(err) => eprintln!("sticky-linux: integrity_check failed: {err}"),
    }
}

fn data_dir() -> PathBuf {
    if let Some(value) = env::var_os("XDG_DATA_HOME")
        && !value.is_empty()
    {
        return PathBuf::from(value).join("sticky-linux");
    }
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".local").join("share").join("sticky-linux")
}

fn create_demo_note(store: &Store, now: i64) -> ExitCode {
    let id = match store.create_note(now, Color::Yellow, 200, 200, 220, 220) {
        Ok(id) => id,
        Err(err) => {
            eprintln!("sticky-linux: failed to create demo note: {err}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(err) = store.update_content(id, "uji", "", now) {
        eprintln!("sticky-linux: failed to fill demo note: {err}");
        return ExitCode::FAILURE;
    }
    if let Err(err) = store.set_meta("clean_shutdown", "1") {
        eprintln!("sticky-linux: failed mark shutdown clean: {err}");
    }
    println!("created note {id} with text \"uji\"");
    ExitCode::SUCCESS
}

fn show_recovery_dialog(report: &RecoveryReport) {
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Warning,
        gtk::ButtonsType::Close,
        &app::recovery_message(report),
    );
    dialog.set_title("Data recovery");
    dialog.run();
    dialog.close();
}

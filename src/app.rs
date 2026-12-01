use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use glib::ControlFlow;
use gtk::prelude::*;
use gtk::glib;

use crate::model::{Color, State};
use crate::note_window::{self, NoteWindow};
use crate::notes_window::NotesWindow;
use crate::notefile;
use crate::store::{Action, Scheduler, Store, StoreError};

pub type AppRef = Rc<RefCell<App>>;

const SAVE_RETRY_DELAY_MS: u64 = 2_000;
const SAVE_MAX_RETRIES: u32 = 5;

pub struct App {
    store: Store,
    scheduler: Scheduler,
    notes: HashMap<i64, NoteWindow>,
    order: Vec<i64>,
    notes_window: Option<Rc<NotesWindow>>,
    start: Instant,
    /// Pending deferred save of the stacking order (focus changes are batched).
    z_source: Option<glib::SourceId>,
}

impl App {
    fn new(store: Store) -> App {
        let order = match store.list_by_state(State::Open) {
            Ok(mut notes) => {
                // list_by_state is newest-edit-first (for Saved Notes); stacking needs z order.
                notes.sort_by_key(|note| (note.z, note.id));
                notes.into_iter().map(|note| note.id).collect()
            }
            Err(err) => {
                eprintln!("sticky-linux: failed to load note list: {err}");
                Vec::new()
            }
        };
        App {
            store,
            scheduler: Scheduler::new(),
            notes: HashMap::new(),
            order,
            notes_window: None,
            start: Instant::now(),
            z_source: None,
        }
    }

    fn now_ms(&self) -> i64 {
        self.start.elapsed().as_millis() as i64
    }

    fn now_secs(&self) -> i64 {
        wall_secs()
    }

    fn write_z(&mut self) -> Result<(), StoreError> {
        if let Some(source) = self.z_source.take() {
            source.remove();
        }
        let order = self.order.clone();
        match self.store.set_z_all(&order) {
            Ok(()) => Ok(()),
            Err(err) => {
                eprintln!("sticky-linux: failed to save note order: {err}; retrying");
                self.store.set_z_all(&order)
            }
        }
    }

    fn write_z_now(&mut self) {
        if let Err(err) = self.write_z() {
            glib::idle_add_local_once(move || {
                show_error(
                    None::<&gtk::Window>,
                    &format!("Failed to save note order: {err}"),
                );
            });
        }
    }

    fn write_window_now(
        &mut self,
        id: i64,
        require_generation: Option<u64>,
    ) -> Result<bool, StoreError> {
        let Some(mut window) = self.notes.remove(&id) else {
            return Ok(false);
        };
        let now = self.now_secs();
        let stale = require_generation
            .is_some_and(|generation| !self.scheduler.is_current(id, generation));
        let outcome = if stale || !window.dirty {
            if !window.dirty {
                window.retry_count = 0;
                window.set_save_message(None);
            }
            Ok(false)
        } else {
            if let Some(source) = window.flush_source.take() {
                source.remove();
            }
            let text = window.current_text();
            let formats = window.current_formats();
            match self.store.update_content(id, &text, &formats, now) {
                Ok(()) => {
                    self.scheduler.on_flush(id);
                    window.dirty = false;
                    window.retry_count = 0;
                    window.set_save_message(None);
                    Ok(true)
                }
                Err(err) => Err(err),
            }
        };
        self.notes.insert(id, window);
        outcome
    }

    fn flush_geometry_now(&mut self, id: i64) -> Result<(), StoreError> {
        let Some(window) = self.notes.get_mut(&id) else {
            return Ok(());
        };
        let Some(source) = window.geometry_source.take() else {
            return Ok(());
        };
        source.remove();
        let geometry = window.pending_geometry;
        if window.last_geometry == Some(geometry) {
            return Ok(());
        }
        let mut result = self.store.update_geometry(
            id,
            geometry.0,
            geometry.1,
            geometry.2,
            geometry.3,
        );
        if let Err(err) = &result {
            eprintln!("sticky-linux: failed to save note position {id}: {err}; retrying");
            result = self.store.update_geometry(
                id,
                geometry.0,
                geometry.1,
                geometry.2,
                geometry.3,
            );
        }
        result?;
        window.last_geometry = Some(geometry);
        Ok(())
    }

    fn flush_all_geometry(&mut self) -> Result<(), StoreError> {
        let ids: Vec<i64> = self.notes.keys().copied().collect();
        let mut first_error = None;
        for id in ids {
            if let Err(err) = self.flush_geometry_now(id)
                && first_error.is_none()
            {
                first_error = Some(err);
            }
        }
        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    fn store_flush_source(&mut self, id: i64, source: glib::SourceId) {
        let previous = match self.notes.get_mut(&id) {
            Some(window) => window.flush_source.replace(source),
            None => {
                source.remove();
                None
            }
        };
        if let Some(previous) = previous {
            previous.remove();
        }
    }

    fn flush_all(&mut self) -> Result<(), StoreError> {
        let ids: Vec<i64> = self.notes.keys().copied().collect();
        let mut first_error = None;
        for id in ids {
            if let Err(err) = self.write_window_now(id, None)
                && first_error.is_none()
            {
                first_error = Some(err);
            }
        }
        match first_error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

fn handle_save_failure(app: &AppRef, id: i64) {
    let should_retry = {
        let mut state = app.borrow_mut();
        let Some(window) = state.notes.get_mut(&id) else {
            return;
        };
        if window.retry_count >= SAVE_MAX_RETRIES {
            window.set_save_message(Some("Save failed"));
            false
        } else {
            window.retry_count += 1;
            window.set_save_message(Some("Save failed, retrying"));
            true
        }
    };
    if !should_retry {
        return;
    }

    let scheduled = app.clone();
    let source = glib::timeout_add_local_once(
        Duration::from_millis(SAVE_RETRY_DELAY_MS),
        move || {
            if let Ok(mut state) = scheduled.try_borrow_mut()
                && let Some(window) = state.notes.get_mut(&id)
            {
                window.retry_source = None;
            }
            let result = { scheduled.borrow_mut().write_window_now(id, None) };
            if let Err(err) = result {
                eprintln!(
                    "sticky-linux: retry saving note {id} failed: {err}"
                );
                handle_save_failure(&scheduled, id);
            }
        },
    );
    let mut state = app.borrow_mut();
    if let Some(window) = state.notes.get_mut(&id) {
        if let Some(previous) = window.retry_source.replace(source) {
            previous.remove();
        }
    } else {
        source.remove();
    }
}

pub fn install_css() {
    install_font_provider();
    let css = "
        window.note-yellow { background-image: none; background-color: #FFF7A6; }
        window.note-blue { background-image: none; background-color: #A8D8FF; }
        window.note-green { background-image: none; background-color: #B9F5B0; }
        window.note-pink { background-image: none; background-color: #FFB8D8; }
        window.note-purple { background-image: none; background-color: #D8B8FF; }
        window.note-gray { background-image: none; background-color: #DCDCDC; }
        box.note-header { min-height: 14px; background-color: rgba(0, 0, 0, 0.06); }
        label.note-header-label { color: rgba(0, 0, 0, 0.55); font-size: 10px; text-shadow: none; }
        button.note-close { min-width: 14px; min-height: 14px; padding: 0 3px; margin: 0 2px 0 4px; border: none; background-image: none; background-color: transparent; box-shadow: none; text-shadow: none; color: rgba(0, 0, 0, 0.5); font-size: 14px; font-weight: bold; }
        button.note-close:hover { color: rgba(0, 0, 0, 0.9); background-color: rgba(0, 0, 0, 0.08); }
        box.note-grip { min-width: 12px; min-height: 12px; background-image: none; background-color: transparent; }
        textview.note-text, textview.note-text text { background-image: none; background-color: transparent; color: #1A1A1A; text-shadow: none; }
        textview.note-text, textview.note-text text { caret-color: #1A1A1A; }
        box.note-grip label.note-grip-glyph, label.note-grip-glyph { color: rgba(0, 0, 0, 0.35); font-size: 11px; text-shadow: none; }
        textview.note-text text selection, textview.note-text text selection:focus { background-color: #B9DBFF; color: #1A1A1A; }
        scrolledwindow.note-scroll, scrolledwindow.note-scroll viewport { background-color: transparent; background-image: none; }
    ";
    let provider = gtk::CssProvider::new();
    if let Err(err) = provider.load_from_data(css.as_bytes()) {
        eprintln!("sticky-linux: CSS gagal dimuat: {err}");
        return;
    }
    if let Some(screen) = gtk::gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

pub fn start(store: Store) -> AppRef {
    let app = Rc::new(RefCell::new(App::new(store)));
    apply_font(&current_font(&app));
    let ids = {
        let state = app.borrow();
        state.order.clone()
    };
    for id in ids {
        open_note_window(&app, id, true);
    }
    app
}

pub fn wall_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|delta| delta.as_secs() as i64)
        .unwrap_or(0)
}

pub fn open_note_window(app: &AppRef, id: i64, restore: bool) -> bool {
    let existing = {
        let state = app.borrow();
        state
            .notes
            .get(&id)
            .map(|window| (window.window.clone(), window.view.clone()))
    };
    if let Some((window, view)) = existing {
        if !restore {
            window.set_focus_on_map(true);
            window.present_with_time(gtk::current_event_time());
            view.grab_focus();
        }
        return true;
    }

    let fetched = { app.borrow().store.get(id) };
    let note = match fetched {
        Ok(Some(note)) => note,
        Ok(None) => {
            app.borrow_mut().order.retain(|other| *other != id);
            return false;
        }
        Err(err) => {
            eprintln!("sticky-linux: failed to load note {id}: {err}");
            return false;
        }
    };

    let window = NoteWindow::new(app, &note);
    let gtk_window = window.window.clone();
    let view = window.view.clone();
    {
        let mut state = app.borrow_mut();
        if !state.order.contains(&id) {
            state.order.push(id);
            state.write_z_now();
        }
        state.notes.insert(id, window);
    }

    if restore {
        gtk_window.set_focus_on_map(false);
        gtk_window.show_all();
    } else {
        gtk_window.set_focus_on_map(true);
        gtk_window.show_all();
        // Use the timestamp of the current event (e.g. Ctrl+N) so the WM grants focus.
        gtk_window.present_with_time(gtk::current_event_time());
        view.grab_focus();
    }
    true
}

pub fn new_note(app: &AppRef) {
    new_note_at(app, None);
}

/// New note placed just below the mouse pointer (used by the panel icon), kept on screen.
pub fn new_note_near_pointer(app: &AppRef) {
    let spot = pointer_spot();
    new_note_at(app, spot);
}

/// Current pointer position, or None when it cannot be read.
fn pointer_spot() -> Option<(i32, i32)> {
    let display = gtk::gdk::Display::default()?;
    let seat = display.default_seat()?;
    let pointer = seat.pointer()?;
    let (_screen, x, y) = pointer.position();
    Some((x, y))
}

/// Top-left for a 220x220 note near `spot`, clamped to the monitor under that spot.
fn place_near(spot: (i32, i32)) -> (i64, i64) {
    const W: i32 = 220;
    const H: i32 = 220;
    let (cx, cy) = spot;
    let mut x = cx - 24;
    let mut y = cy + 12;
    if let Some(display) = gtk::gdk::Display::default()
        && let Some(monitor) = display.monitor_at_point(cx, cy) {
            let area = monitor.geometry();
            x = x.clamp(area.x(), (area.x() + area.width() - W).max(area.x()));
            y = y.clamp(area.y(), (area.y() + area.height() - H).max(area.y()));
        }
    (i64::from(x), i64::from(y))
}

fn new_note_at(app: &AppRef, spot: Option<(i32, i32)>) {
    let (now, x, y) = {
        let state = app.borrow();
        match spot {
            Some(spot) => {
                let (x, y) = place_near(spot);
                (state.now_secs(), x, y)
            }
            None => {
                let index = i64::try_from(state.notes.len()).unwrap_or(0) % 10;
                (state.now_secs(), 120 + index * 28, 120 + index * 28)
            }
        }
    };
    let created = {
        let state = app.borrow();
        state
            .store
            .create_note(now, next_note_color(app), x, y, 220, 220)
    };
    let id = match created {
        Ok(id) => id,
        Err(err) => {
            show_error(
                None::<&gtk::Window>,
                &format!("Failed to create note: {err}"),
            );
            return;
        }
    };
    {
        let state = app.borrow();
        if let Ok(Some(default_font)) = state.store.get_config("default_font")
            && !default_font.is_empty()
                && let Err(err) = state.store.set_font(id, &default_font, now) {
                    eprintln!("sticky-linux: failed to apply default font: {err}");
                }
    }
    if open_note_window(app, id, false) {
        note_focused(app, id);
    }
}

pub fn note_edited(app: &AppRef, id: i64) {
    let (action, now) = {
        let mut state = app.borrow_mut();
        if let Some(window) = state.notes.get_mut(&id) {
            window.dirty = true;
        }
        let now = state.now_ms();
        (state.scheduler.on_edit(id, now), now)
    };
    match action {
        Action::Schedule {
            generation,
            due_ms,
            ..
        } => {
            let delay = u64::try_from(due_ms - now).unwrap_or(0);
            let scheduled = app.clone();
            let source = glib::timeout_add_local_once(Duration::from_millis(delay), move || {
                flush_timer(&scheduled, id, generation);
            });
            if let Ok(mut state) = app.try_borrow_mut() {
                state.store_flush_source(id, source);
            }
        }
        Action::Flush { .. } => {
            let result = { app.borrow_mut().write_window_now(id, None) };
            if let Err(err) = result {
                eprintln!("sticky-linux: failed to save note {id}: {err}");
                handle_save_failure(app, id);
            }
        }
    }
}

fn flush_timer(app: &AppRef, id: i64, generation: u64) {
    let result = {
        let mut state = app.borrow_mut();
        if let Some(window) = state.notes.get_mut(&id) {
            window.flush_source = None;
        }
        state.write_window_now(id, Some(generation))
    };
    if let Err(err) = result {
        eprintln!("sticky-linux: failed to save note {id}: {err}");
        handle_save_failure(app, id);
    }
}

pub fn note_focused(app: &AppRef, id: i64) {
    let mut state = app.borrow_mut();
    if !state.notes.contains_key(&id) {
        return;
    }
    if state.order.last() == Some(&id) {
        return;
    }
    state.order.retain(|other| *other != id);
    state.order.push(id);
    // Defer the disk write: clicking a note (e.g. to drag it) must not block on fsync.
    if let Some(source) = state.z_source.take() {
        source.remove();
    }
    let scheduled = app.clone();
    state.z_source = Some(glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        let mut state = scheduled.borrow_mut();
        state.z_source = None;
        state.write_z_now();
    }));
}

pub fn note_configured(app: &AppRef, id: i64, geometry: (i32, i32, i32, i32)) {
    let mut state = app.borrow_mut();
    let Some(window) = state.notes.get_mut(&id) else {
        return;
    };
    // While collapsed the window is only a header; keep the real size saved.
    if window.collapsed {
        return;
    }
    let geometry = (
        i64::from(geometry.0),
        i64::from(geometry.1),
        i64::from(geometry.2),
        i64::from(geometry.3),
    );
    window.pending_geometry = geometry;
    if let Some(source) = window.geometry_source.take() {
        source.remove();
    }
    if window.last_geometry == Some(geometry) {
        return;
    }
    let scheduled = app.clone();
    let source = glib::timeout_add_local_once(Duration::from_millis(300), move || {
        commit_geometry(&scheduled, id);
    });
    window.geometry_source = Some(source);
}

fn commit_geometry(app: &AppRef, id: i64) {
    let result = { app.borrow_mut().flush_geometry_now(id) };
    if let Err(err) = result {
        show_error(
            None::<&gtk::Window>,
            &format!("Failed to save note position: {err}"),
        );
    }
}

pub fn hide_note(app: &AppRef, id: i64) {
    let has_window = { app.borrow().notes.contains_key(&id) };
    if !has_window {
        return;
    }
    let geometry_result = { app.borrow_mut().flush_geometry_now(id) };
    if let Err(err) = geometry_result {
        show_error(
            None::<&gtk::Window>,
            &format!("Failed to save note position before hiding: {err}"),
        );
    }
    let flushed = { app.borrow_mut().write_window_now(id, None) };
    if let Err(err) = flushed {
        show_error(
            None::<&gtk::Window>,
            &format!("Failed to save note before hiding: {err}"),
        );
        handle_save_failure(app, id);
        return;
    }

    let state_result = {
        let state = app.borrow();
        let now = state.now_secs();
        if note_is_empty(&state, id) {
            state.store.discard_note(id).map(|_| ())
        } else {
            state.store.set_state(id, State::Hidden, now)
        }
    };
    if let Err(err) = state_result {
        show_error(
            None::<&gtk::Window>,
            &format!("Failed to hide note: {err}"),
        );
        return;
    }

    let window = {
        let mut state = app.borrow_mut();
        state.order.retain(|other| *other != id);
        state.write_z_now();
        state.notes.get(&id).map(|window| window.window.clone())
    };
    if let Some(window) = window {
        window.hide();
    }
    refresh_notes_window(app);
}

pub fn show_note(app: &AppRef, id: i64) {
    let existed = { app.borrow().notes.contains_key(&id) };
    if !existed {
        place_near_saved_notes(app, id);
    }
    if !open_note_window(app, id, false) {
        show_error(
            None::<&gtk::Window>,
            &format!("Failed to open note {id}."),
        );
        return;
    }

    let state_result = {
        let state = app.borrow();
        let now = state.now_secs();
        state.store.set_state(id, State::Open, now)
    };
    if let Err(err) = state_result {
        show_error(
            None::<&gtk::Window>,
            &format!("Failed to open note: {err}"),
        );
        let window = {
            let mut state = app.borrow_mut();
            state.order.retain(|other| *other != id);
            state.write_z_now();
            if existed {
                state.notes.get(&id).map(|window| window.window.clone())
            } else {
                state.notes.remove(&id).map(|mut window| {
                    if let Some(handler) = window.delete_handler.take() {
                        window.window.disconnect(handler);
                    }
                    window.window.clone()
                })
            }
        };
        if let Some(window) = window {
            if existed {
                window.hide();
            } else {
                window.close();
            }
        }
        refresh_notes_window(app);
        return;
    }
    refresh_notes_window(app);
}

pub fn trash_note(app: &AppRef, id: i64) {
    let parent = {
        let state = app.borrow();
        state.notes.get(&id).map(|window| window.window.clone())
    };
    let Some(parent) = parent else {
        return;
    };
    if !confirm(&parent, "Move this note to the trash?") {
        return;
    }

    let geometry_result = { app.borrow_mut().flush_geometry_now(id) };
    if let Err(err) = geometry_result {
        show_error(
            Some(&parent),
            &format!("Failed to save note position before trashing: {err}"),
        );
    }
    let flushed = { app.borrow_mut().write_window_now(id, None) };
    if let Err(err) = flushed {
        show_error(
            Some(&parent),
            &format!("Failed to save note before trashing: {err}"),
        );
        handle_save_failure(app, id);
        return;
    }

    let state_result = {
        let state = app.borrow_mut();
        let now = state.now_secs();
        if note_is_empty(&state, id) {
            state.store.discard_note(id).map(|_| ())
        } else {
            state.store.set_state(id, State::Trashed, now)
        }
    };
    if let Err(err) = state_result {
        show_error(Some(&parent), &format!("Failed to trash note: {err}"));
        return;
    }

    let window = {
        let mut state = app.borrow_mut();
        state.order.retain(|other| *other != id);
        state.write_z_now();
        state.notes.remove(&id)
    };
    if let Some(mut window) = window {
        if let Some(handler) = window.delete_handler.take() {
            window.window.disconnect(handler);
        }
        window.window.close();
    }
    refresh_notes_window(app);
}

pub fn delete_forever(app: &AppRef, id: i64, parent: &gtk::Window) {
    if !confirm(parent, "Delete this note permanently?") {
        return;
    }
    let result = { app.borrow().store.delete_note(id) };
    if let Err(err) = result {
        show_error(Some(parent), &format!("Failed to delete note: {err}"));
    }
    refresh_notes_window(app);
}

pub fn empty_trash(app: &AppRef, parent: &gtk::Window) {
    if !confirm(parent, "Permanently delete all notes in the trash?") {
        return;
    }
    let result = { app.borrow().store.purge_all_trashed() };
    if let Err(err) = result {
        show_error(Some(parent), &format!("Failed to empty trash: {err}"));
    }
    refresh_notes_window(app);
}

pub fn set_note_color(app: &AppRef, id: i64, color: Color) {
    let result = { app.borrow().store.set_color(id, color) };
    if let Err(err) = result {
        show_error(
            None::<&gtk::Window>,
            &format!("Failed to change note color: {err}"),
        );
        return;
    }
    let window = {
        let state = app.borrow();
        state.notes.get(&id).map(|window| window.window.clone())
    };
    if let Some(window) = window {
        note_window::apply_color(&window, color);
    }
}

pub fn set_note_keep_above(app: &AppRef, id: i64, keep_above: bool) {
    let result = { app.borrow().store.set_keep_above(id, keep_above) };
    if let Err(err) = result {
        show_error(
            None::<&gtk::Window>,
            &format!("Failed to change always-on-top: {err}"),
        );
        return;
    }
    let window = {
        let state = app.borrow();
        state.notes.get(&id).map(|window| window.window.clone())
    };
    if let Some(window) = window {
        window.set_keep_above(keep_above);
    }
}

pub fn request_quit(app: &AppRef) {
    if !confirm_quit_after_flush(app) {
        return;
    }
    {
        let mut state = app.borrow_mut();
        if state.z_source.is_some() {
            state.write_z_now();
        }
    }
    let result = { app.borrow().store.set_meta("clean_shutdown", "1") };
    if let Err(err) = result {
        eprintln!("sticky-linux: failed to save clean shutdown status: {err}");
    }
    if let Err(err) = app.borrow().store.checkpoint() {
        eprintln!("sticky-linux: WAL checkpoint failed: {err}");
    }
    // The main loop is owned by GApplication::run, so quit through it.
    if let Some(application) = gtk::gio::Application::default() {
        application.quit();
    }
}

fn confirm_quit_after_flush(app: &AppRef) -> bool {
    loop {
        let geometry_result = { app.borrow_mut().flush_all_geometry() };
        if let Err(err) = geometry_result {
            eprintln!("sticky-linux: failed to save note position saat keluar: {err}");
            show_error(
                None::<&gtk::Window>,
                &format!("Failed to save note position on quit: {err}"),
            );
        }

        let flushed = { app.borrow_mut().flush_all() };
        let Err(err) = flushed else {
            return true;
        };
        eprintln!("sticky-linux: failed to save note on quit: {err}");
        {
            let mut state = app.borrow_mut();
            let ids: Vec<i64> = state
                .notes
                .iter()
                .filter(|(_, window)| window.dirty)
                .map(|(id, _)| *id)
                .collect();
            for id in ids {
                if let Some(window) = state.notes.get_mut(&id) {
                    window.set_save_message(Some("Save failed, retrying"));
                }
            }
        }

        let dialog = gtk::MessageDialog::new(
            None::<&gtk::Window>,
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Warning,
            gtk::ButtonsType::None,
            &format!("Failed to save note: {err}"),
        );
        dialog.set_title("Save failed");
        dialog.add_button("Try again", gtk::ResponseType::Ok);
        dialog.add_button("Quit tanpa menyimpan", gtk::ResponseType::Reject);
        dialog.set_default_response(gtk::ResponseType::Ok);
        let response = dialog.run();
        dialog.close();
        match response {
            gtk::ResponseType::Ok => continue,
            gtk::ResponseType::Reject => return true,
            _ => return false,
        }
    }
}

pub fn open_notes_window(app: &AppRef) {
    let existing = {
        let state = app.borrow();
        state.notes_window.clone()
    };
    if let Some(window) = existing {
        window.present();
        return;
    }

    let window = Rc::new(NotesWindow::new(app));
    {
        let mut state = app.borrow_mut();
        state.notes_window = Some(window.clone());
    }
    window.present();
    refresh_notes_window(app);
}

pub fn refresh_notes_window(app: &AppRef) {
    let (window, hidden, trashed) = {
        let state = app.borrow();
        let Some(window) = state.notes_window.clone() else {
            return;
        };
        let hidden = state.store.list_by_state(State::Hidden).map_err(|err| {
            eprintln!("sticky-linux: failed to load note tersembunyi: {err}");
            err.to_string()
        });
        let trashed = state.store.list_by_state(State::Trashed).map_err(|err| {
            eprintln!("sticky-linux: gagal memuat sampah: {err}");
            err.to_string()
        });
        (window, hidden, trashed)
    };
    window.refresh(&hidden, &trashed, app);
}

pub fn register_signal_handlers(app: &AppRef) {
    let sigterm = app.clone();
    glib::unix_signal_add_local(libc::SIGTERM, move || {
        request_quit(&sigterm);
        ControlFlow::Continue
    });
    let sigint = app.clone();
    glib::unix_signal_add_local(libc::SIGINT, move || {
        request_quit(&sigint);
        ControlFlow::Continue
    });
}

fn confirm(parent: &gtk::Window, message: &str) -> bool {
    let dialog = gtk::MessageDialog::new(
        Some(parent),
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Question,
        gtk::ButtonsType::YesNo,
        message,
    );
    dialog.set_title("Confirm");
    let response = dialog.run();
    dialog.close();
    response == gtk::ResponseType::Yes
}

fn show_error(parent: Option<&gtk::Window>, message: &str) {
    let dialog = gtk::MessageDialog::new(
        parent,
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Error,
        gtk::ButtonsType::Close,
        message,
    );
    dialog.set_title("Error");
    dialog.run();
    dialog.close();
}

pub fn recovery_message(report: &crate::store::RecoveryReport) -> String {
    let quarantine = report
        .quarantine_dir
        .as_ref()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "-".to_string());
    let errors = if report.errors.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nProblems during recovery:\n- {}",
            report.errors.join("\n- ")
        )
    };
    format!(
        "The damaged database was recovered.\n\nTotal recovered: {}\nTotal skipped: {}\nCatatan: {} copied, {} skipped\nConfig: {} copied, {} skipped\nMeta: {} copied, {} skipped\nQuarantine folder: {}{}",
        report.copied_total(),
        report.skipped_total(),
        report.notes_copied,
        report.notes_skipped,
        report.config_copied,
        report.config_skipped,
        report.meta_copied,
        report.meta_skipped,
        quarantine,
        errors
    )
}

pub const DEFAULT_FONT: &str = "Sans 13";

thread_local! {
    static FONT_PROVIDER: gtk::CssProvider = gtk::CssProvider::new();
}

/// Installs the font provider once; later calls to `apply_font` only reload its CSS.
fn install_font_provider() {
    FONT_PROVIDER.with(|provider| {
        if let Some(screen) = gtk::gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
    });
}

pub fn apply_font(font: &str) {
    let desc = gtk::pango::FontDescription::from_string(font);
    let family = desc.family().map(|f| f.to_string()).unwrap_or_else(|| "Sans".to_string());
    let points = (desc.size() as f64 / gtk::pango::SCALE as f64).max(6.0);
    let css = format!(
        "textview.note-text, textview.note-text text {{ font-family: \"{}\"; font-size: {:.1}pt; }}",
        family.replace(['\\', '"'], ""),
        points
    );
    FONT_PROVIDER.with(|provider| {
        if let Err(err) = provider.load_from_data(css.as_bytes()) {
            eprintln!("sticky-linux: font gagal diterapkan: {err}");
        }
    });
}

pub fn current_font(app: &AppRef) -> String {
    app.borrow()
        .store
        .get_config("font")
        .ok()
        .flatten()
        .unwrap_or_else(|| DEFAULT_FONT.to_string())
}




/// Saves a note as a `.stickynote` file (opens directly in Sticky Linux), or as plain text.
/// `ask_location` shows a save dialog; otherwise the file goes to the Desktop with a free name.
pub fn export_note(app: &AppRef, id: i64, parent: &gtk::Window, ask_location: bool) {
    save_note_file(app, id, parent, ask_location, false);
}

/// Plain-text export (.txt), for other programs.
pub fn export_text(app: &AppRef, id: i64, parent: &gtk::Window) {
    save_note_file(app, id, parent, true, true);
}

fn save_note_file(app: &AppRef, id: i64, parent: &gtk::Window, ask_location: bool, as_text: bool) {
    let (text, formats, color, font) = {
        let state = app.borrow();
        let stored = state.store.get(id).ok().flatten();
        let (color, font) = stored
            .as_ref()
            .map(|note| (note.color.as_i64(), note.font.clone()))
            .unwrap_or((0, String::new()));
        match state.notes.get(&id) {
            Some(window) => (window.current_text(), window.current_formats(), color, font),
            None => (
                stored.as_ref().map(|n| n.content.clone()).unwrap_or_default(),
                stored.map(|n| n.formats).unwrap_or_default(),
                color,
                font,
            ),
        }
    };
    let extension = if as_text { "txt" } else { notefile::EXTENSION };
    let first_line: String = text
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_')
        .take(40)
        .collect();
    let base = if first_line.trim().is_empty() {
        format!("Note-{id}")
    } else {
        first_line.trim().to_string()
    };
    let desktop = glib::user_special_dir(glib::UserDirectory::Desktop)
        .unwrap_or_else(glib::home_dir);

    let target = if ask_location {
        let dialog = gtk::FileChooserDialog::with_buttons(
            Some("Save note as"),
            Some(parent),
            gtk::FileChooserAction::Save,
            &[("Cancel", gtk::ResponseType::Cancel), ("Save", gtk::ResponseType::Accept)],
        );
        dialog.set_current_folder(&desktop);
        dialog.set_current_name(&format!("{base}.{extension}"));
        let answer = dialog.run();
        let path = dialog.filename();
        dialog.close();
        if answer != gtk::ResponseType::Accept {
            return;
        }
        match path {
            Some(path) => path,
            None => return,
        }
    } else {
        let mut path = desktop.join(format!("{base}.{extension}"));
        if path.exists() {
            path = desktop.join(format!("{base}-{id}.{extension}"));
        }
        path
    };

    let bytes = if as_text {
        text.into_bytes()
    } else {
        let origin = { app.borrow().store.get(id).ok().flatten().map(|note| (note.id, note.created_at)) };
        notefile::encode(&notefile::NoteFile {
            origin,
            color,
            font,
            formats,
            content: text,
        })
        .into_bytes()
    };
    if let Err(err) = std::fs::write(&target, bytes) {
        show_error(Some(parent), &format!("Failed to save to {}: {err}", target.display()));
    }
}

/// Opens a `.stickynote` file: shows the original note if it still exists, otherwise imports a copy.
pub fn import_note_file(app: &AppRef, path: &std::path::Path) {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("sticky-linux: cannot read {}: {err}", path.display());
            return;
        }
    };
    let file = match notefile::decode(&text) {
        Ok(file) => file,
        Err(err) => {
            eprintln!("sticky-linux: {}: {err}", path.display());
            return;
        }
    };
    // The file belongs to a note that still exists here: open that note instead of copying it.
    if let Some((origin_id, created_at)) = file.origin {
        let existing = { app.borrow().store.get(origin_id).ok().flatten() };
        if existing.is_some_and(|note| note.created_at == created_at) {
            show_note(app, origin_id);
            return;
        }
    }
    let (now, id) = {
        let state = app.borrow();
        let now = state.now_secs();
        let created = state.store.create_note(now, Color::from_i64(file.color), 120, 120, 220, 220);
        (now, created)
    };
    let id = match id {
        Ok(id) => id,
        Err(err) => {
            show_error(None::<&gtk::Window>, &format!("Failed to import note: {err}"));
            return;
        }
    };
    let saved = {
        let state = app.borrow();
        state
            .store
            .update_content(id, &file.content, &file.formats, now)
            .and_then(|()| state.store.set_font(id, &file.font, now))
    };
    if let Err(err) = saved {
        show_error(None::<&gtk::Window>, &format!("Failed to import note: {err}"));
        return;
    }
    if open_note_window(app, id, false) {
        note_focused(app, id);
    }
}

/// Base text size in points from the global font setting.
pub fn note_base_size(app: &AppRef, id: i64) -> f64 {
    let stored = { app.borrow().store.get(id).ok().flatten().map(|note| note.font) };
    match stored {
        Some(font) if !font.trim().is_empty() => {
            let desc = gtk::pango::FontDescription::from_string(&font);
            let points = desc.size() as f64 / gtk::pango::SCALE as f64;
            if points > 0.0 { points } else { base_font_size(app) }
        }
        _ => base_font_size(app),
    }
}

pub fn base_font_size(app: &AppRef) -> f64 {
    let desc = gtk::pango::FontDescription::from_string(&current_font(app));
    let points = desc.size() as f64 / gtk::pango::SCALE as f64;
    if points > 0.0 { points } else { 13.0 }
}

/// New notes cycle through the colors: each one is the next color after the last created note.
fn next_note_color(app: &AppRef) -> Color {
    const ORDER: [Color; 6] = [Color::Yellow, Color::Blue, Color::Green, Color::Pink, Color::Purple, Color::Gray];
    let state = app.borrow();
    let last = state
        .store
        .get_config("last_note_color")
        .ok()
        .flatten()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(ORDER.len() - 1);
    let next = (last + 1) % ORDER.len();
    if let Err(err) = state.store.set_config("last_note_color", &next.to_string()) {
        eprintln!("sticky-linux: failed to save color rotation: {err}");
    }
    ORDER[next]
}

/// Font for a whole note: stored per note and applied to its window only.
pub fn choose_note_font(app: &AppRef, id: i64, parent: &gtk::Window) {
    let (view, current) = {
        let state = app.borrow();
        let view = state.notes.get(&id).map(|w| w.view.clone());
        let current = state
            .store
            .get(id)
            .ok()
            .flatten()
            .map(|note| note.font)
            .filter(|font| !font.is_empty())
            .unwrap_or_else(|| current_font(app));
        (view, current)
    };
    let Some(view) = view else {
        return;
    };
    let Some(pick) = note_window::pick_font(parent, &view, &current, "Font for whole note") else {
        return;
    };
    let font = format!("{} {}", pick.family, pick.points);
    let result = {
        let state = app.borrow();
        state
            .store
            .set_font(id, &font, wall_secs())
            .and_then(|()| state.store.set_config("default_font", &font))
    };
    if let Err(err) = result {
        show_error(Some(parent), &format!("Failed to save font: {err}"));
        return;
    }
    let provider = { app.borrow().notes.get(&id).map(|w| w.font_provider.clone()) };
    if let Some(provider) = provider {
        note_window::apply_note_font(&provider, &font);
    }
    note_window::clear_font_tags(&view);
    note_window::refresh_caret(&view);
    note_edited(app, id);
}

/// Double-click on the header: collapse the note to its header bar, or expand it again.
pub fn toggle_collapse(app: &AppRef, id: i64) {
    let mut state = app.borrow_mut();
    let Some(note) = state.notes.get_mut(&id) else {
        return;
    };
    let (width, height) = note.window.size();
    if note.collapsed {
        note.body.show_all();
        note.collapsed = false;
        note.window.resize(width, note.expanded_height);
    } else {
        note.expanded_height = height;
        note.collapsed = true;
        note.body.hide();
        note.window.resize(width, 1);
    }
}

/// Shows a plain error dialog attached to `parent`.
pub fn show_error_message(parent: &gtk::Window, message: &str) {
    show_error(Some(parent), message);
}

/// Connects the GApplication (single-instance activation) to the running app.
pub fn connect_application(gapp: &gtk::Application, app: &AppRef, quiet_start: bool) {
    {
        // GApplication emits "activate" once when the primary instance starts; skip that when quiet.
        let app = app.clone();
        let first = std::cell::Cell::new(quiet_start);
        gapp.connect_activate(move |_| {
            if first.replace(false) {
                return;
            }
            open_notes_window(&app);
        });
    }
    let action = gtk::gio::SimpleAction::new("new-note", None);
    {
        let app = app.clone();
        action.connect_activate(move |_, _| new_note_near_pointer(&app));
    }
    gapp.add_action(&action);
}

/// True when the open note has no text (whitespace only counts as empty).
fn note_is_empty(state: &App, id: i64) -> bool {
    state
        .notes
        .get(&id)
        .map(|window| window.current_text().trim().is_empty())
        .unwrap_or(false)
}

/// Stores a position next to the Saved Notes window, so a note shown from the list appears there.
fn place_near_saved_notes(app: &AppRef, id: i64) {
    let state = app.borrow();
    let Some(notes) = state.notes_window.clone() else {
        return;
    };
    let Some(note) = state.store.get(id).ok().flatten() else {
        return;
    };
    let (nx, ny) = notes.window().position();
    let (nw, _) = notes.window().size();
    let (w, h) = (note.w.max(120), note.h.max(120));
    let screen_w = gtk::gdk::Display::default()
        .and_then(|display| display.primary_monitor())
        .map(|monitor| monitor.geometry().width())
        .unwrap_or(1920);
    let right = i64::from(nx) + i64::from(nw) + 12;
    let x = if right + w <= i64::from(screen_w) {
        right
    } else {
        (i64::from(nx) - w - 12).max(0)
    };
    if let Err(err) = state.store.update_geometry(id, x, i64::from(ny), w, h) {
        eprintln!("sticky-linux: failed to place note near Saved Notes: {err}");
    }
}

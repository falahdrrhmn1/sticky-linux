use gtk::glib;
use gtk::prelude::*;

use crate::app::{self, AppRef};
use crate::model::{Note, State};

pub struct NotesWindow {
    window: gtk::Window,
    list: gtk::Box,
}

impl NotesWindow {
    pub fn window(&self) -> &gtk::Window {
        &self.window
    }

    pub fn new(app: &AppRef) -> NotesWindow {
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Saved Notes");
        window.set_default_size(420, 420);
        window.set_border_width(12);

        let content = gtk::Box::new(gtk::Orientation::Vertical, 8);

        let heading = gtk::Label::new(Some("Hidden notes and trash"));
        heading.set_xalign(0.0);
        content.pack_start(&heading, false, false, 0);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let scrolled = gtk::ScrolledWindow::new(
            None::<&gtk::Adjustment>,
            None::<&gtk::Adjustment>,
        );
        scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scrolled.set_vexpand(true);
        scrolled.add(&list);
        content.pack_start(&scrolled, true, true, 0);

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let new_note = gtk::Button::with_label("New note");
        {
            let app_clone = app.clone();
            new_note.connect_clicked(move |_| {
                app::new_note(&app_clone);
            });
        }
        actions.pack_start(&new_note, false, false, 0);

        let empty = gtk::Button::with_label("Empty trash");
        {
            let app_clone = app.clone();
            let parent = window.clone();
            empty.connect_clicked(move |_| {
                app::empty_trash(&app_clone, &parent);
            });
        }
        actions.pack_start(&empty, false, false, 0);

        let quit = gtk::Button::with_label("Quit");
        {
            let app_clone = app.clone();
            quit.connect_clicked(move |_| {
                app::request_quit(&app_clone);
            });
        }
        actions.pack_end(&quit, false, false, 0);
        content.pack_start(&actions, false, false, 0);

        window.add(&content);
        // Children are hidden until shown; show the whole tree once so the list is visible.
        window.show_all();
        {
            let app_clone = app.clone();
            window.connect_key_press_event(move |_, event| {
                if event
                    .state()
                    .contains(gtk::gdk::ModifierType::CONTROL_MASK)
                    && event.keyval() == gtk::gdk::keys::constants::n
                {
                    app::new_note(&app_clone);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        window.connect_delete_event(move |window, _| {
            window.hide();
            glib::Propagation::Stop
        });

        NotesWindow { window, list }
    }

    pub fn present(&self) {
        self.window.present();
    }

    pub fn refresh(
        &self,
        hidden: &Result<Vec<Note>, String>,
        trashed: &Result<Vec<Note>, String>,
        app: &AppRef,
    ) {
        for child in self.list.children() {
            self.list.remove(&child);
        }

        let parent = self.window.clone();
        match hidden {
            Ok(notes) => {
                for note in notes {
                    let row = build_row(note, State::Hidden, app, &parent);
                    self.list.pack_start(&row, false, false, 0);
                }
            }
            Err(err) => {
                self.list.pack_start(
                    &error_label(&format!("Failed to load hidden notes: {err}")),
                    false,
                    false,
                    0,
                );
            }
        }
        match trashed {
            Ok(notes) => {
                for note in notes {
                    let row = build_row(note, State::Trashed, app, &parent);
                    self.list.pack_start(&row, false, false, 0);
                }
            }
            Err(err) => {
                self.list.pack_start(
                    &error_label(&format!("Failed to load trash: {err}")),
                    false,
                    false,
                    0,
                );
            }
        }
        if hidden.as_ref().is_ok_and(Vec::is_empty)
            && trashed.as_ref().is_ok_and(Vec::is_empty)
        {
            let label = gtk::Label::new(Some("No hidden or trashed notes."));
            label.set_xalign(0.0);
            self.list.pack_start(&label, false, false, 0);
        }
        self.list.show_all();
    }
}

fn error_label(message: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(message));
    label.set_xalign(0.0);
    label.set_line_wrap(true);
    label
}

fn build_row(note: &Note, state: State, app: &AppRef, parent: &gtk::Window) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let id = note.id;

    let label = gtk::Label::new(Some(&preview(&note.content)));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    row.pack_start(&label, true, true, 0);

    match state {
        State::Hidden => {
            let show = gtk::Button::with_label("Show");
            {
                let app_clone = app.clone();
                show.connect_clicked(move |_| {
                    app::show_note(&app_clone, id);
                });
            }
            row.pack_start(&show, false, false, 0);
        }
        State::Trashed => {
            let restore = gtk::Button::with_label("Restore");
            {
                let app_clone = app.clone();
                restore.connect_clicked(move |_| {
                    app::show_note(&app_clone, id);
                });
            }
            row.pack_start(&restore, false, false, 0);

            let delete = gtk::Button::with_label("Delete forever");
            {
                let app_clone = app.clone();
                let parent_clone = parent.clone();
                delete.connect_clicked(move |_| {
                    app::delete_forever(&app_clone, id, &parent_clone);
                });
            }
            row.pack_start(&delete, false, false, 0);
        }
        State::Open => {}
    }

    row
}

fn preview(text: &str) -> String {
    let first_line = text.lines().next().unwrap_or("");
    let mut preview: String = first_line.chars().take(40).collect();
    if first_line.chars().count() > 40 {
        preview.push('…');
    }
    if preview.is_empty() {
        "(empty)".to_string()
    } else {
        preview
    }
}

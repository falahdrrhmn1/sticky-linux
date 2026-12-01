use gtk::prelude::*;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::undo;

use crate::app::{self, AppRef};
use crate::model::{Color, Note};

const COLORS: [Color; 6] = [
    Color::Yellow,
    Color::Blue,
    Color::Green,
    Color::Pink,
    Color::Purple,
    Color::Gray,
];

pub fn color_class(color: Color) -> &'static str {
    match color {
        Color::Yellow => "note-yellow",
        Color::Blue => "note-blue",
        Color::Green => "note-green",
        Color::Pink => "note-pink",
        Color::Purple => "note-purple",
        Color::Gray => "note-gray",
    }
}

fn color_label(color: Color) -> &'static str {
    match color {
        Color::Yellow => "Yellow",
        Color::Blue => "Blue",
        Color::Green => "Green",
        Color::Pink => "Pink",
        Color::Purple => "Purple",
        Color::Gray => "Gray",
    }
}

pub fn apply_color(window: &gtk::Window, color: Color) {
    let context = window.style_context();
    for candidate in COLORS {
        context.remove_class(color_class(candidate));
    }
    context.add_class(color_class(color));
}

/// An image embedded in the note: its anchor in the buffer and its PNG bytes as base64.
#[derive(Clone)]
pub struct ImageEntry {
    pub anchor: gtk::TextChildAnchor,
    pub data_b64: String,
}

pub struct NoteWindow {
    /// Per-note font provider; reloaded when the note's font changes.
    pub font_provider: gtk::CssProvider,
    pub images: Rc<RefCell<Vec<ImageEntry>>>,
    pub window: gtk::Window,
    pub view: gtk::TextView,
    pub header_label: gtk::Label,
    pub dirty: bool,
    pub retry_count: u32,
    pub flush_source: Option<glib::SourceId>,
    pub retry_source: Option<glib::SourceId>,
    pub geometry_source: Option<glib::SourceId>,
    pub pending_geometry: (i64, i64, i64, i64),
    pub last_geometry: Option<(i64, i64, i64, i64)>,
    pub delete_handler: Option<glib::SignalHandlerId>,
    /// Body (text + grip) shown or hidden by double-clicking the header.
    pub body: gtk::Overlay,
    pub collapsed: bool,
    pub expanded_height: i32,
}

fn clamp_to_work_area(x: i64, y: i64, width: i32, height: i32) -> (i32, i32) {
    let x = i32::try_from(x).unwrap_or(0);
    let y = i32::try_from(y).unwrap_or(0);
    let Some(display) = gtk::gdk::Display::default() else {
        return (x, y);
    };
    let monitor = display
        .monitor_at_point(x, y)
        .or_else(|| display.primary_monitor());
    let Some(monitor) = monitor else {
        return (x, y);
    };
    let area = monitor.workarea();
    let max_x = area.x() + (area.width() - width).max(0);
    let max_y = area.y() + (area.height() - height).max(0);
    (x.clamp(area.x(), max_x), y.clamp(area.y(), max_y))
}

impl NoteWindow {
    pub fn new(app: &AppRef, note: &Note) -> NoteWindow {
        let id = note.id;
        let width = if note.w > 0 { note.w as i32 } else { 220 };
        let height = if note.h > 0 { note.h as i32 } else { 220 };
        let (x, y) = clamp_to_work_area(note.x, note.y, width, height);

        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Note");
        window.set_default_size(width, height);
        window.move_(x, y);
        window.set_keep_above(note.keep_above);
        apply_color(&window, note.color);

        let font_provider = gtk::CssProvider::new();
        apply_note_font(&font_provider, &note.font);
        let view = gtk::TextView::new();
        view.style_context()
            .add_provider(&font_provider, gtk::STYLE_PROVIDER_PRIORITY_USER);
        view.set_wrap_mode(gtk::WrapMode::Word);
        view.set_left_margin(10);
        view.set_right_margin(10);
        view.set_top_margin(8);
        view.set_bottom_margin(8);
        view.style_context().add_class("note-text");

        let scroller = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.style_context().add_class("note-scroll");
        scroller.add(&view);
        window.set_decorated(false);
        window.set_icon_name(Some("sticky-linux"));
        window.set_type_hint(gtk::gdk::WindowTypeHint::Normal);

        let header = gtk::EventBox::new();
        header.style_context().add_class("note-header");
        header.add_events(
            gtk::gdk::EventMask::BUTTON_PRESS_MASK
                | gtk::gdk::EventMask::BUTTON_RELEASE_MASK
                | gtk::gdk::EventMask::POINTER_MOTION_MASK,
        );
        // Drag starts only after the pointer moves; a plain click (or double-click) must not start a move.
        let press_origin: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));
        let header_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let close = gtk::Button::with_label("×");
        close.style_context().add_class("note-close");
        close.set_tooltip_text(Some("Hide (Ctrl+W)"));
        // Opens Saved Notes (the hub with hidden notes, trash and New note).
        let menu_button = gtk::Button::with_label("\u{22EF}");
        menu_button.style_context().add_class("note-close");
        menu_button.set_tooltip_text(Some("Saved Notes"));
        {
            let app_clone = app.clone();
            menu_button.connect_clicked(move |_| app::open_notes_window(&app_clone));
        }
        let header_label = gtk::Label::new(None);
        header_label.style_context().add_class("note-header-label");
        let minimize = gtk::Button::with_label("−");
        minimize.style_context().add_class("note-close");
        minimize.set_tooltip_text(Some("Minimize"));
        {
            let window_clone = window.clone();
            minimize.connect_clicked(move |_| window_clone.iconify());
        }
        header_box.pack_end(&close, false, false, 0);
        header_box.pack_end(&minimize, false, false, 0);
        header_box.pack_start(&menu_button, false, false, 0);
        header_box.pack_start(&header_label, true, true, 0);
        header.add(&header_box);
        {
            let app_clone = app.clone();
            close.connect_clicked(move |_| app::hide_note(&app_clone, id));
        }
        {
            let app_header = app.clone();
            let origin = press_origin.clone();
            header.connect_button_press_event(move |_, event| {
                if event.button() != 1 {
                    return glib::Propagation::Proceed;
                }
                if event.event_type() == gtk::gdk::EventType::DoubleButtonPress {
                    origin.set(None);
                    app::toggle_collapse(&app_header, id);
                    return glib::Propagation::Stop;
                }
                if event.event_type() == gtk::gdk::EventType::ButtonPress {
                    origin.set(Some(event.root()));
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        {
            let window_clone = window.clone();
            let origin = press_origin.clone();
            header.connect_motion_notify_event(move |_, event| {
                if let Some((ox, oy)) = origin.get() {
                    let (rx, ry) = event.root();
                    if (rx - ox).abs() + (ry - oy).abs() > 4.0 {
                        origin.set(None);
                        window_clone.begin_move_drag(1, rx as i32, ry as i32, event.time());
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            });
        }
        {
            let origin = press_origin.clone();
            header.connect_button_release_event(move |_, _| {
                origin.set(None);
                glib::Propagation::Proceed
            });
        }

        let grip = gtk::EventBox::new();
        grip.style_context().add_class("note-grip");
        grip.add_events(gtk::gdk::EventMask::BUTTON_PRESS_MASK);
        grip.set_halign(gtk::Align::End);
        grip.set_valign(gtk::Align::End);
        grip.set_size_request(18, 18);
        let grip_glyph = gtk::Label::new(Some("\u{25E2}"));
        grip_glyph.style_context().add_class("note-grip-glyph");
        grip.add(&grip_glyph);
        {
            let window_clone = window.clone();
            grip.connect_button_press_event(move |_, event| {
                if event.button() == 1 {
                    let (rx, ry) = event.root();
                    window_clone.begin_resize_drag(
                        gtk::gdk::WindowEdge::SouthEast,
                        1,
                        rx as i32,
                        ry as i32,
                        event.time(),
                    );
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }

        let body = gtk::Overlay::new();
        body.add(&scroller);
        body.add_overlay(&grip);
        let layout = gtk::Box::new(gtk::Orientation::Vertical, 0);
        layout.pack_start(&header, false, false, 0);
        layout.pack_start(&body, true, true, 0);
        window.add(&layout);

        let buffer = gtk::TextBuffer::new(None::<&gtk::TextTagTable>);
        buffer.set_text(&note.content);
        crate::format::apply(&buffer, &note.formats);
        view.set_buffer(Some(&buffer));
        let images: Rc<RefCell<Vec<ImageEntry>>> = Rc::new(RefCell::new(Vec::new()));
        restore_images(&view, &images, &note.formats);

        let history = Rc::new(RefCell::new(undo::History::new(&note.content)));
        let applying = Rc::new(Cell::new(false));
        {
            let app_clone = app.clone();
            let history = history.clone();
            let applying = applying.clone();
            let last_len = Rc::new(Cell::new(buffer.char_count()));
            // Style at the caret, remembered so typing after deleting everything keeps it.
            let pending_attrs: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
            buffer.connect_changed(move |buf| {
                let len = buf.char_count();
                if !applying.get() {
                    let (start, end) = buf.bounds();
                    let text = buf.text(&start, &end, false).map(|t| t.to_string()).unwrap_or_default();
                    history.borrow_mut().record(&text, undo::monotonic_ms());
                    // Inserted text ends at the cursor: continue the neighbouring style.
                    let inserted = len - last_len.get();
                    if inserted > 0 {
                        let cursor = buf.cursor_position();
                        let start = cursor - inserted;
                        let names = crate::format::inherit_attributes(buf, start, cursor);
                        if names.is_empty() && !pending_attrs.borrow().is_empty() {
                            crate::format::apply_attrs(buf, &pending_attrs.borrow(), start, cursor);
                        }
                    }
                    let cursor = buf.cursor_position();
                    let here = crate::format::attrs_at(buf, cursor - 1);
                    if !here.is_empty() {
                        *pending_attrs.borrow_mut() = here;
                    }
                }
                last_len.set(len);
                app::note_edited(&app_clone, id);
            });
        }

        {
            let app_clone = app.clone();
            let view_for_keys = view.clone();
            let history_for_keys = history.clone();
            let applying_for_keys = applying.clone();
        {
            let app_clone = app.clone();
            view.connect_key_press_event(move |view, event| {
                let key = event.keyval();
                let handled = if key == gtk::gdk::keys::constants::Return
                    || key == gtk::gdk::keys::constants::KP_Enter
                {
                    view.buffer().map(|b| crate::format::on_enter(&b)).unwrap_or(false)
                } else if key == gtk::gdk::keys::constants::space {
                    view.buffer().map(|b| crate::format::on_space(&b)).unwrap_or(false)
                } else {
                    false
                };
                if handled {
                    app::note_edited(&app_clone, id);
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            });
        }

            window.connect_key_press_event(move |_, event| {
                if !event.state().contains(gtk::gdk::ModifierType::CONTROL_MASK) {
                    return glib::Propagation::Proceed;
                }
                match event.keyval() {
                    key if key == gtk::gdk::keys::constants::n => {
                        app::new_note(&app_clone);
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::w => {
                        app::hide_note(&app_clone, id);
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::q => {
                        app::request_quit(&app_clone);
                        glib::Propagation::Stop
                    }
                    key if (key == gtk::gdk::keys::constants::l || key == gtk::gdk::keys::constants::L) && event.state().contains(gtk::gdk::ModifierType::SHIFT_MASK) => {
                        toggle_bullets_and_save(&view_for_keys, &app_clone, id);
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::b || key == gtk::gdk::keys::constants::B => {
                        toggle_style_and_save(&view_for_keys, &app_clone, id, "b");
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::i || key == gtk::gdk::keys::constants::I => {
                        toggle_style_and_save(&view_for_keys, &app_clone, id, "i");
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::u || key == gtk::gdk::keys::constants::U => {
                        toggle_style_and_save(&view_for_keys, &app_clone, id, "u");
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::equal
                        || key == gtk::gdk::keys::constants::plus
                        || key == gtk::gdk::keys::constants::KP_Add =>
                    {
                        if let Some(view) = view_for_keys.buffer() {
                            let size = crate::format::size_at(&view, app::note_base_size(&app_clone, id));
                            crate::format::set_exclusive(&view, &format!("size={}", size + 1.0));
                            refresh_caret(&view_for_keys);
                            app::note_edited(&app_clone, id);
                        }
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::minus
                        || key == gtk::gdk::keys::constants::KP_Subtract =>
                    {
                        if let Some(view) = view_for_keys.buffer() {
                            let size = crate::format::size_at(&view, app::note_base_size(&app_clone, id));
                            crate::format::set_exclusive(&view, &format!("size={}", (size - 1.0).max(6.0)));
                            refresh_caret(&view_for_keys);
                            app::note_edited(&app_clone, id);
                        }
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::l => {
                        app::open_notes_window(&app_clone);
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::z || key == gtk::gdk::keys::constants::Z => {
                        let redo = event.state().contains(gtk::gdk::ModifierType::SHIFT_MASK);
                        apply_history(&view_for_keys, &history_for_keys, &applying_for_keys, redo);
                        glib::Propagation::Stop
                    }
                    key if key == gtk::gdk::keys::constants::y || key == gtk::gdk::keys::constants::Y => {
                        apply_history(&view_for_keys, &history_for_keys, &applying_for_keys, true);
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
        }

        {
            let menu = gtk::Menu::new();

            let color_item = gtk::MenuItem::with_label("Color");
            let color_menu = gtk::Menu::new();
            for color in COLORS {
                let item = gtk::MenuItem::with_label(color_label(color));
                let app_clone = app.clone();
                item.connect_activate(move |_| {
                    app::set_note_color(&app_clone, id, color);
                });
                color_menu.append(&item);
            }
            color_item.set_submenu(Some(&color_menu));
            menu.append(&color_item);

            let keep = gtk::CheckMenuItem::with_label("Always on top");
            keep.set_active(note.keep_above);
            {
                let app_clone = app.clone();
                keep.connect_toggled(move |item| {
                    app::set_note_keep_above(&app_clone, id, item.is_active());
                });
            }
            menu.append(&keep);

            menu.append(&gtk::SeparatorMenuItem::new());
            let format_item = gtk::MenuItem::with_label("Format");
            let format_menu = gtk::Menu::new();
            for (label, name) in [("Bold", "b"), ("Italic", "i"), ("Underline", "u"), ("Strikethrough", "s")] {
                let item = gtk::MenuItem::with_label(label);
                let app_clone = app.clone();
                let view_clone = view.clone();
                item.connect_activate(move |_| toggle_style_and_save(&view_clone, &app_clone, id, name));
                format_menu.append(&item);
            }
            format_menu.append(&gtk::SeparatorMenuItem::new());
            for (label, just) in [("Align left", "left"), ("Align center", "center"), ("Align right", "right")] {
                let item = gtk::MenuItem::with_label(label);
                let app_clone = app.clone();
                let view_clone = view.clone();
                item.connect_activate(move |_| {
                    if let Some(buffer) = view_clone.buffer() {
                        crate::format::set_exclusive(&buffer, &format!("just={just}"));
                        app::note_edited(&app_clone, id);
                    }
                });
                format_menu.append(&item);
            }
            format_menu.append(&gtk::SeparatorMenuItem::new());
            let color_format = gtk::MenuItem::with_label("Text color");
            let color_format_menu = gtk::Menu::new();
            for (label, hex) in crate::format::COLOR_CHOICES {
                let item = gtk::MenuItem::with_label(label);
                let app_clone = app.clone();
                let view_clone = view.clone();
                item.connect_activate(move |_| {
                    if let Some(buffer) = view_clone.buffer() {
                        crate::format::set_exclusive(&buffer, &format!("fg={hex}"));
                        app::note_edited(&app_clone, id);
                    }
                });
                color_format_menu.append(&item);
            }
            color_format.set_submenu(Some(&color_format_menu));
            format_menu.append(&color_format);
            format_menu.append(&gtk::SeparatorMenuItem::new());
            let image_item = gtk::MenuItem::with_label("Insert image…");
            {
                let app_clone = app.clone();
                let view_clone = view.clone();
                let images_clone = images.clone();
                let window_clone = window.clone();
                image_item.connect_activate(move |_| {
                    insert_image_dialog(&view_clone, &images_clone, &window_clone, &app_clone, id);
                });
            }
            format_menu.append(&image_item);
            let bullet_item = gtk::MenuItem::with_label("Bullet list");
            {
                let app_clone = app.clone();
                let view_clone = view.clone();
                bullet_item.connect_activate(move |_| toggle_bullets_and_save(&view_clone, &app_clone, id));
            }
            format_menu.append(&bullet_item);
            format_menu.append(&gtk::SeparatorMenuItem::new());
            let note_font_item = gtk::MenuItem::with_label("Font for whole note…");
            {
                let app_clone = app.clone();
                let window_clone = window.clone();
                note_font_item.connect_activate(move |_| {
                    app::choose_note_font(&app_clone, id, &window_clone);
                });
            }
            format_menu.append(&note_font_item);
            let font_item = gtk::MenuItem::with_label("Font for selection…");
            {
                let app_clone = app.clone();
                let view_clone = view.clone();
                let window_clone = window.clone();
                font_item.connect_activate(move |_| {
                    choose_selection_font(&view_clone, &app_clone, id, &window_clone);
                });
            }
            format_menu.append(&font_item);
            format_item.set_submenu(Some(&format_menu));
            menu.append(&format_item);
            let text_item = gtk::MenuItem::with_label("Export as text (.txt)…");
            {
                let app_clone = app.clone();
                let window_clone = window.clone();
                text_item.connect_activate(move |_| {
                    app::export_text(&app_clone, id, &window_clone);
                });
            }
            let desktop_item = gtk::MenuItem::with_label("Save to Desktop");
            {
                let app_clone = app.clone();
                let window_clone = window.clone();
                desktop_item.connect_activate(move |_| {
                    app::export_note(&app_clone, id, &window_clone, false);
                });
            }
            menu.append(&desktop_item);
            let save_as_item = gtk::MenuItem::with_label("Save as…");
            {
                let app_clone = app.clone();
                let window_clone = window.clone();
                save_as_item.connect_activate(move |_| {
                    app::export_note(&app_clone, id, &window_clone, true);
                });
            }
            menu.append(&save_as_item);
            menu.append(&text_item);

            menu.append(&gtk::SeparatorMenuItem::new());

            let trash = gtk::MenuItem::with_label("Move to trash");
            {
                let app_clone = app.clone();
                trash.connect_activate(move |_| {
                    app::trash_note(&app_clone, id);
                });
            }
            menu.append(&trash);
            menu.show_all();

            let menu_clone = menu.clone();
            view.connect_button_press_event(move |_, event| {
                if event.button() == 3 {
                    menu_clone.popup_at_pointer(Some(&**event));
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }

        {
            let app_clone = app.clone();
            window.connect_focus_in_event(move |_, _| {
                app::note_focused(&app_clone, id);
                glib::Propagation::Proceed
            });
        }

        {
            let app_clone = app.clone();
            window.connect_configure_event(move |_, event| {
                let (x, y) = event.position();
                let (w, h) = event.size();
                app::note_configured(
                    &app_clone,
                    id,
                    (x, y, i32::try_from(w).unwrap_or(i32::MAX), i32::try_from(h).unwrap_or(i32::MAX)),
                );
                false
            });
        }

        let delete_handler = {
            let app_clone = app.clone();
            window.connect_delete_event(move |_, _| {
                app::hide_note(&app_clone, id);
                glib::Propagation::Stop
            })
        };

        let last_geometry = if note.w > 0 && note.h > 0 {
            Some((note.x, note.y, note.w, note.h))
        } else {
            None
        };
        let pending_geometry = (note.x, note.y, note.w, note.h);

        NoteWindow {
            header_label,
            window,
            view,
            dirty: false,
            retry_count: 0,
            flush_source: None,
            retry_source: None,
            geometry_source: None,
            pending_geometry,
            last_geometry,
            delete_handler: Some(delete_handler),
            images: images.clone(),
            font_provider,
            body: body.clone(),
            collapsed: false,
            expanded_height: height,
        }
    }

    pub fn current_formats(&self) -> String {
        match self.view.buffer() {
            Some(buffer) => {
                let mut out = crate::format::serialize(&buffer);
                for entry in self.images.borrow().iter() {
                    if entry.anchor.is_deleted() {
                        continue;
                    }
                    let offset = buffer.iter_at_child_anchor(&entry.anchor).offset();
                    out.push_str(&format!("img {} {}\n", offset, entry.data_b64));
                }
                out
            }
            None => String::new(),
        }
    }

    pub fn current_text(&self) -> String {
        let Some(buffer) = self.view.buffer() else {
            return String::new();
        };
        let (start, end) = buffer.bounds();
        buffer.text(&start, &end, false).map(|text| text.to_string()).unwrap_or_default()
    }

    pub fn set_save_message(&self, message: Option<&str>) {
        match message {
            Some(message) => {
                self.window.set_title(&format!("Note — {message}"));
                self.header_label.set_text(message);
            }
            None => {
                self.window.set_title("Note");
                self.header_label.set_text("");
            }
        }
    }
}

impl Drop for NoteWindow {
    fn drop(&mut self) {
        if let Some(source) = self.flush_source.take() {
            source.remove();
        }
        if let Some(source) = self.retry_source.take() {
            source.remove();
        }
        if let Some(source) = self.geometry_source.take() {
            source.remove();
        }
    }
}

/// Applies one undo (or redo) step to the view's buffer without recording it again.
fn apply_history(
    view: &gtk::TextView,
    history: &Rc<RefCell<undo::History>>,
    applying: &Rc<Cell<bool>>,
    redo: bool,
) {
    let Some(buffer) = view.buffer() else {
        return;
    };
    let (start, end) = buffer.bounds();
    let current = buffer.text(&start, &end, false).map(|t| t.to_string()).unwrap_or_default();
    let next = {
        let mut h = history.borrow_mut();
        if redo { h.redo() } else { h.undo() }
    };
    let Some(next) = next else {
        return;
    };
    // Replace only the changed middle part so text formatting outside it survives.
    let a: Vec<char> = current.chars().collect();
    let b: Vec<char> = next.chars().collect();
    let prefix = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
    let max_suffix = a.len().min(b.len()) - prefix;
    let suffix = a.iter().rev().zip(b.iter().rev()).take(max_suffix).take_while(|(x, y)| x == y).count();
    let replacement: String = b[prefix..b.len() - suffix].iter().collect();
    applying.set(true);
    let mut start = buffer.iter_at_offset(prefix as i32);
    let mut end = buffer.iter_at_offset((a.len() - suffix) as i32);
    buffer.delete(&mut start, &mut end);
    let mut insert_at = buffer.iter_at_offset(prefix as i32);
    buffer.insert(&mut insert_at, &replacement);
    applying.set(false);
    buffer.place_cursor(&insert_at);
    if let Some(mark) = buffer.get_insert() {
        view.scroll_mark_onscreen(&mark);
    }
}

/// Toggles a style over the selection, then schedules a save.
fn toggle_style_and_save(view: &gtk::TextView, app: &AppRef, id: i64, name: &str) {
    let Some(buffer) = view.buffer() else {
        return;
    };
    if crate::format::toggle_style(&buffer, name) {
        refresh_caret(view);
        app::note_edited(app, id);
    }
}

/// Font family and size for the selection, or for the whole note when nothing is selected.
fn choose_selection_font(view: &gtk::TextView, app: &AppRef, id: i64, parent: &gtk::Window) {
    let Some(buffer) = view.buffer() else {
        return;
    };
    // An empty note has no text to style yet: a "selection" font then means the whole note.
    if buffer.char_count() == 0 {
        app::choose_note_font(app, id, parent);
        return;
    }
    let Some(pick) = pick_font(parent, view, &app::current_font(app), "Font for selection") else {
        return;
    };
    crate::format::set_exclusive(&buffer, &format!("fam={}", pick.family));
    crate::format::set_exclusive(&buffer, &format!("size={}", pick.points));
    refresh_caret(view);
    app::note_edited(app, id);
}

fn toggle_bullets_and_save(view: &gtk::TextView, app: &AppRef, id: i64) {
    let Some(buffer) = view.buffer() else {
        return;
    };
    crate::format::toggle_bullets(&buffer);
    app::note_edited(app, id);
}


/// Per-note font: CSS on this text view only (empty = use the global font).
/// The provider is attached at USER priority so it beats the global provider.
pub fn apply_note_font(provider: &gtk::CssProvider, font: &str) {
    let css = if font.trim().is_empty() {
        String::new()
    } else {
        let desc = gtk::pango::FontDescription::from_string(font);
        let family = desc
            .family()
            .map(|f| f.to_string())
            .unwrap_or_else(|| "Sans".to_string())
            .replace(['\\', '"'], "");
        let points = (desc.size() as f64 / gtk::pango::SCALE as f64).max(6.0);
        format!(
            "textview.note-text {{ font-family: \"{family}\"; font-size: {points:.1}pt; }} textview.note-text text {{ font-family: \"{family}\"; font-size: {points:.1}pt; }}"
        )
    };
    if let Err(err) = provider.load_from_data(css.as_bytes()) {
        eprintln!("sticky-linux: failed to apply note font: {err}");
    }
}

/// Result of the font dialog.
pub struct FontPick {
    pub family: String,
    pub points: f64,
}

/// Small font dialog: family list and size as a number (no slider).
pub fn pick_font(parent: &gtk::Window, view: &gtk::TextView, current: &str, title: &str) -> Option<FontPick> {
    let dialog = gtk::Dialog::with_buttons(
        Some(title),
        Some(parent),
        gtk::DialogFlags::MODAL,
        &[("Cancel", gtk::ResponseType::Cancel), ("Apply", gtk::ResponseType::Accept)],
    );
    let desc = gtk::pango::FontDescription::from_string(current);
    let current_family = desc.family().map(|f| f.to_string()).unwrap_or_else(|| "Sans".to_string());
    let current_points = desc.size() as f64 / gtk::pango::SCALE as f64;

    let mut families: Vec<String> = view
        .pango_context()
        .list_families()
        .iter()
        .map(|family| family.name().to_string())
        .collect();
    families.sort();
    families.dedup();

    // Search box filters a short, scrollable list of families (no popup that steals focus).
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search fonts"));
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    for family in &families {
        let label = gtk::Label::new(Some(family));
        label.set_xalign(0.0);
        label.set_margin_start(8);
        label.set_margin_end(8);
        label.set_margin_top(4);
        label.set_margin_bottom(4);
        list.add(&label);
        if *family == current_family
            && let Some(row) = list.row_at_index(list.children().len() as i32 - 1) {
                list.select_row(Some(&row));
            }
    }
    list.set_filter_func(Some(Box::new({
        let search = search.clone();
        move |row: &gtk::ListBoxRow| {
            let needle = search.text().to_lowercase();
            let label = row.child().and_then(|child| child.downcast::<gtk::Label>().ok());
            label.is_some_and(|label| label.text().to_lowercase().contains(&needle))
        }
    })));
    search.connect_search_changed({
        let list = list.clone();
        move |_| list.invalidate_filter()
    });
    let list_scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    list_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    list_scroll.set_min_content_height(200);
    list_scroll.set_min_content_width(300);
    list_scroll.add(&list);
    dialog.set_default_size(340, 340);

    let size = gtk::SpinButton::with_range(6.0, 72.0, 1.0);
    size.set_value(if current_points > 0.0 { current_points } else { 13.0 });

    let grid = gtk::Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(12);
    grid.set_border_width(12);
    grid.attach(&search, 0, 0, 2, 1);
    grid.attach(&list_scroll, 0, 1, 2, 1);
    grid.attach(&gtk::Label::new(Some("Size")), 0, 2, 1, 1);
    grid.attach(&size, 1, 2, 1, 1);
    dialog.content_area().pack_start(&grid, true, true, 0);
    dialog.show_all();

    let result = if dialog.run() == gtk::ResponseType::Accept {
        let chosen = chosen_family(&list, &search);
        chosen.map(|family| FontPick {
            family,
            points: size.value(),
        })
    } else {
        None
    };
    dialog.close();
    result
}

/// Scales an image down so neither side exceeds `max` pixels.
fn fit(pixbuf: gtk::gdk_pixbuf::Pixbuf, max: i32) -> Option<gtk::gdk_pixbuf::Pixbuf> {
    let (w, h) = (pixbuf.width(), pixbuf.height());
    if w <= max && h <= max {
        return Some(pixbuf);
    }
    let scale = f64::from(max) / f64::from(w.max(h));
    let nw = ((f64::from(w) * scale).round() as i32).max(1);
    let nh = ((f64::from(h) * scale).round() as i32).max(1);
    pixbuf.scale_simple(nw, nh, gtk::gdk_pixbuf::InterpType::Bilinear)
}

fn add_image_at(
    view: &gtk::TextView,
    images: &Rc<RefCell<Vec<ImageEntry>>>,
    offset: i32,
    pixbuf: &gtk::gdk_pixbuf::Pixbuf,
    data_b64: String,
) {
    let Some(buffer) = view.buffer() else {
        return;
    };
    let mut iter = buffer.iter_at_offset(offset);
    let Some(anchor) = buffer.create_child_anchor(&mut iter) else {
        return;
    };
    let image = gtk::Image::from_pixbuf(Some(pixbuf));
    image.show();
    view.add_child_at_anchor(&image, &anchor);
    images.borrow_mut().push(ImageEntry { anchor, data_b64 });
}

/// Restores embedded images from `img <offset> <base64>` lines. Each offset holds a placeholder
/// character from the saved text, which is replaced by the image anchor.
fn restore_images(view: &gtk::TextView, images: &Rc<RefCell<Vec<ImageEntry>>>, formats: &str) {
    let Some(buffer) = view.buffer() else {
        return;
    };
    for line in formats.lines() {
        let Some(rest) = line.strip_prefix("img ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let (Some(offset), Some(data)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Ok(offset) = offset.parse::<i32>() else {
            continue;
        };
        let Some(bytes) = crate::format::base64_decode(data) else {
            continue;
        };
        let glib_bytes = glib::Bytes::from_owned(bytes);
        let stream = gtk::gio::MemoryInputStream::from_bytes(&glib_bytes);
        let Ok(pixbuf) = gtk::gdk_pixbuf::Pixbuf::from_stream(&stream, None::<&gtk::gio::Cancellable>) else {
            continue;
        };
        if offset < 0 || offset >= buffer.char_count() {
            continue;
        }
        let mut start = buffer.iter_at_offset(offset);
        let mut end = buffer.iter_at_offset(offset + 1);
        buffer.delete(&mut start, &mut end);
        add_image_at(view, images, offset, &pixbuf, data.to_string());
    }
}

fn insert_image_dialog(
    view: &gtk::TextView,
    images: &Rc<RefCell<Vec<ImageEntry>>>,
    parent: &gtk::Window,
    app: &AppRef,
    id: i64,
) {
    let dialog = gtk::FileChooserDialog::with_buttons(
        Some("Insert image"),
        Some(parent),
        gtk::FileChooserAction::Open,
        &[("Cancel", gtk::ResponseType::Cancel), ("Insert", gtk::ResponseType::Accept)],
    );
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Images"));
    filter.add_mime_type("image/png");
    filter.add_mime_type("image/jpeg");
    filter.add_mime_type("image/gif");
    filter.add_mime_type("image/bmp");
    dialog.add_filter(filter);
    let answer = dialog.run();
    let path = dialog.filename();
    dialog.close();
    if answer != gtk::ResponseType::Accept {
        return;
    }
    let Some(path) = path else {
        return;
    };
    let Ok(source) = gtk::gdk_pixbuf::Pixbuf::from_file(&path) else {
        app::show_error_message(parent, "Could not read this image file.");
        return;
    };
    let Some(pixbuf) = fit(source, 240) else {
        return;
    };
    let Ok(png) = pixbuf.save_to_bufferv("png", &[]) else {
        return;
    };
    let data = crate::format::base64_encode(&png);
    let Some(buffer) = view.buffer() else {
        return;
    };
    let offset = buffer.cursor_position();
    add_image_at(view, images, offset, &pixbuf, data);
    app::note_edited(app, id);
}

/// Clears per-selection font family and size so the note's own font applies everywhere.
pub fn clear_font_tags(view: &gtk::TextView) {
    if let Some(buffer) = view.buffer() {
        crate::format::clear_font_tags(&buffer);
    }
}

/// Forces the caret and text to be redrawn after a font or size change, so the caret matches the new size.
pub fn refresh_caret(view: &gtk::TextView) {
    if let Some(buffer) = view.buffer() {
        let cursor = buffer.iter_at_offset(buffer.cursor_position());
        buffer.place_cursor(&cursor);
    }
    // Relayout too: an empty note keeps its old line metrics until the view is resized.
    view.queue_resize();
    view.queue_draw();
}

/// Family to apply: the search text (exact match, else first visible row), else the selected row.
fn chosen_family(list: &gtk::ListBox, search: &gtk::SearchEntry) -> Option<String> {
    let label_of = |row: &gtk::ListBoxRow| {
        row.child()
            .and_then(|child| child.downcast::<gtk::Label>().ok())
            .map(|label| label.text().to_string())
    };
    // Typed search wins over the highlighted row: the dialog pre-selects the current font,
    // which would otherwise silently override what the user searched for.
    let needle = search.text().to_string().trim().to_lowercase();
    if needle.is_empty()
        && let Some(name) = list.selected_row().and_then(|row| label_of(&row)) {
            return Some(name);
        }
    let visible: Vec<String> = list
        .children()
        .iter()
        .filter_map(|widget| widget.downcast_ref::<gtk::ListBoxRow>())
        .filter(|row| row.is_child_visible())
        .filter_map(label_of)
        .collect();
    visible
        .iter()
        .find(|name| name.to_lowercase() == needle)
        .or_else(|| visible.first())
        .cloned()
}

//! Rich text formatting for a note: GtkTextTags stored as character ranges.
//!
//! Serialized form (`formats` column): one span per line, `start end tagname`, offsets in characters.
//! Tag names: `b`, `i`, `u`, `s` (bold, italic, underline, strikethrough),
//! `fam=<family>`, `size=<points>`, `fg=#RRGGBB`, `just=left|center|right`.

use gtk::prelude::*;

const EXCLUSIVE_PREFIXES: [&str; 4] = ["fam=", "size=", "fg=", "just="];

pub const COLOR_CHOICES: [(&str, &str); 5] = [
    ("Black", "#1A1A1A"),
    ("Red", "#C0392B"),
    ("Blue", "#1F5FBF"),
    ("Green", "#2E7D32"),
    ("Purple", "#7B1FA2"),
];

/// Creates a tag for a serialized name and sets its properties. None for unknown names.
fn new_tag(name: &str) -> Option<gtk::TextTag> {
    let tag = gtk::TextTag::new(Some(name));
    match name {
        "b" => tag.set_weight(700),
        "i" => tag.set_style(gtk::pango::Style::Italic),
        "u" => tag.set_underline(gtk::pango::Underline::Single),
        "s" => tag.set_strikethrough(true),
        _ => {
            if let Some(family) = name.strip_prefix("fam=") {
                tag.set_family(Some(family));
            } else if let Some(size) = name.strip_prefix("size=") {
                tag.set_size_points(size.parse::<f64>().ok()?);
            } else if let Some(color) = name.strip_prefix("fg=") {
                tag.set_foreground(Some(color));
            } else {
                let just = name.strip_prefix("just=")?;
                tag.set_justification(match just {
                    "center" => gtk::Justification::Center,
                    "right" => gtk::Justification::Right,
                    _ => gtk::Justification::Left,
                });
            }
        }
    }
    Some(tag)
}

fn lookup_tag(buffer: &gtk::TextBuffer, name: &str) -> Option<gtk::TextTag> {
    buffer.tag_table()?.lookup(name)
}

fn ensure_tag(buffer: &gtk::TextBuffer, name: &str) -> Option<gtk::TextTag> {
    if let Some(tag) = lookup_tag(buffer, name) {
        return Some(tag);
    }
    let tag = new_tag(name)?;
    if let Some(table) = buffer.tag_table() {
        table.add(&tag);
    }
    Some(tag)
}

fn tag_names(buffer: &gtk::TextBuffer) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(table) = buffer.tag_table() {
        table.foreach(|tag| {
            if let Some(name) = tag.name() {
                names.push(name.to_string());
            }
        });
    }
    names
}

/// Serializes every formatting span in the buffer.
pub fn serialize(buffer: &gtk::TextBuffer) -> String {
    let mut out = String::new();
    for name in tag_names(buffer) {
        let Some(tag) = lookup_tag(buffer, &name) else {
            continue;
        };
        let mut it = buffer.start_iter();
        let mut open_at: Option<i32> = None;
        loop {
            if it.toggles_tag(Some(&tag)) {
                if it.has_tag(&tag) {
                    open_at = Some(it.offset());
                } else if let Some(start) = open_at.take() {
                    out.push_str(&format!("{} {} {}\n", start, it.offset(), name));
                }
            }
            if !it.forward_to_tag_toggle(Some(&tag)) {
                break;
            }
        }
        // A span that runs to the end of the buffer may not produce an end toggle.
        if let Some(start) = open_at {
            out.push_str(&format!("{} {} {}\n", start, buffer.end_iter().offset(), name));
        }
    }
    out
}

/// Applies serialized spans to a buffer that already holds the text. Unknown lines are ignored.
pub fn apply(buffer: &gtk::TextBuffer, formats: &str) {
    let max = buffer.end_iter().offset();
    for line in formats.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(a), Some(b), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(start), Ok(end)) = (a.parse::<i32>(), b.parse::<i32>()) else {
            continue;
        };
        if start >= end || end > max {
            continue;
        }
        if let Some(tag) = ensure_tag(buffer, name) {
            let s = buffer.iter_at_offset(start);
            let e = buffer.iter_at_offset(end);
            buffer.apply_tag(&tag, &s, &e);
        }
    }
}

/// Current target range: the selection, or the whole note when nothing is selected.
pub fn target_range(buffer: &gtk::TextBuffer) -> (gtk::TextIter, gtk::TextIter) {
    match buffer.selection_bounds() {
        Some((s, e)) if s.offset() != e.offset() => (s, e),
        _ => buffer.bounds(),
    }
}

fn range_has_tag(tag: &gtk::TextTag, start: &gtk::TextIter, end: &gtk::TextIter) -> bool {
    let mut it = *start;
    while it.offset() < end.offset() {
        if !it.has_tag(tag) {
            return false;
        }
        if !it.forward_char() {
            break;
        }
    }
    true
}

/// Toggles a style tag (b/i/u/s) over the target range. Returns false when the range is empty.
pub fn toggle_style(buffer: &gtk::TextBuffer, name: &str) -> bool {
    let (start, end) = target_range(buffer);
    if start.offset() == end.offset() {
        return false;
    }
    let Some(tag) = ensure_tag(buffer, name) else {
        return false;
    };
    if range_has_tag(&tag, &start, &end) {
        buffer.remove_tag(&tag, &start, &end);
    } else {
        buffer.apply_tag(&tag, &start, &end);
    }
    true
}

/// Sets an exclusive attribute (font family, size, color, alignment) over the target range.
pub fn set_exclusive(buffer: &gtk::TextBuffer, name: &str) {
    let (start, end) = target_range(buffer);
    for existing in tag_names(buffer) {
        if EXCLUSIVE_PREFIXES.iter().any(|p| existing.starts_with(p) && name.starts_with(p))
            && let Some(tag) = lookup_tag(buffer, &existing) {
                buffer.remove_tag(&tag, &start, &end);
            }
    }
    if let Some(tag) = ensure_tag(buffer, name) {
        buffer.apply_tag(&tag, &start, &end);
    }
}

/// Current font size in points at the target start, falling back to `base`.
pub fn size_at(buffer: &gtk::TextBuffer, base: f64) -> f64 {
    let (start, _) = target_range(buffer);
    for name in tag_names(buffer) {
        if let (Some(size), Some(tag)) = (name.strip_prefix("size="), lookup_tag(buffer, &name))
            && start.has_tag(&tag)
                && let Ok(points) = size.parse::<f64>() {
                    return points;
                }
    }
    base
}

const BULLET: &str = "\u{2022} ";

/// Adds "• " to each selected line, or removes it when every selected line already has it.
pub fn toggle_bullets(buffer: &gtk::TextBuffer) {
    let (start, end) = target_range(buffer);
    let mut line_starts = Vec::new();
    let mut it = start;
    it.set_line_offset(0);
    loop {
        line_starts.push(it.offset());
        if it.line() >= end.line() || !it.forward_line() {
            break;
        }
    }
    let all_bulleted = line_starts.iter().all(|&offset| {
        let line_start = buffer.iter_at_offset(offset);
        let mut after = line_start;
        for _ in 0..BULLET.chars().count() {
            if !after.forward_char() {
                return false;
            }
        }
        buffer.text(&line_start, &after, false).is_some_and(|t| t.as_str() == BULLET)
    });
    // Edit from the last line backwards so earlier offsets stay valid.
    for &offset in line_starts.iter().rev() {
        if all_bulleted {
            let mut a = buffer.iter_at_offset(offset);
            let mut b = buffer.iter_at_offset(offset + BULLET.chars().count() as i32);
            buffer.delete(&mut a, &mut b);
        } else {
            let mut at = buffer.iter_at_offset(offset);
            buffer.insert(&mut at, BULLET);
        }
    }
}

const BULLET_PREFIX: &str = "\u{2022} ";

/// Text of the current line from its start up to the cursor.
fn text_before_cursor(buffer: &gtk::TextBuffer) -> (String, gtk::TextIter) {
    let cursor = buffer.iter_at_offset(buffer.cursor_position());
    let mut line_start = cursor;
    line_start.set_line_offset(0);
    let text = buffer.text(&line_start, &cursor, false).map(|t| t.to_string()).unwrap_or_default();
    (text, cursor)
}

/// Enter inside a bullet line continues the list; Enter on an empty bullet ends it.
/// Returns true when the key was handled.
pub fn on_enter(buffer: &gtk::TextBuffer) -> bool {
    let (before, _) = text_before_cursor(buffer);
    let Some(rest) = before.strip_prefix(BULLET_PREFIX) else {
        return false;
    };
    if rest.trim().is_empty() {
        // End the list: remove the empty bullet, then start a plain line.
        let mut start = buffer.iter_at_offset(buffer.cursor_position() - before.chars().count() as i32);
        let mut end = buffer.iter_at_offset(buffer.cursor_position());
        buffer.delete(&mut start, &mut end);
        buffer.insert_at_cursor("\n");
    } else {
        buffer.insert_at_cursor(&format!("\n{BULLET_PREFIX}"));
    }
    true
}

/// Typing a space right after "-" at line start turns the dash into a bullet.
pub fn on_space(buffer: &gtk::TextBuffer) -> bool {
    let (before, _) = text_before_cursor(buffer);
    if before != "-" {
        return false;
    }
    let mut start = buffer.iter_at_offset(buffer.cursor_position() - 1);
    let mut end = buffer.iter_at_offset(buffer.cursor_position());
    buffer.delete(&mut start, &mut end);
    buffer.insert_at_cursor(BULLET_PREFIX);
    true
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (with padding). Used to store embedded images in the `formats` column.
pub fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Decodes base64 produced by `base64_encode`. None on malformed input.
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    for chunk in bytes.chunks(4) {
        let mut n: u32 = 0;
        let mut pad = 0;
        for &c in chunk {
            n <<= 6;
            if c == b'=' {
                pad += 1;
            } else {
                let v = B64.iter().position(|&x| x == c)? as u32;
                n |= v;
            }
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// Tags that describe a character's appearance and are carried over to newly typed text.
fn is_inheritable(name: &str) -> bool {
    matches!(name, "b" | "i" | "u" | "s") || EXCLUSIVE_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Style names (bold, italic, font, size, color, alignment) of the character at `offset`.
pub fn attrs_at(buffer: &gtk::TextBuffer, offset: i32) -> Vec<String> {
    if offset < 0 || offset >= buffer.char_count() {
        return Vec::new();
    }
    buffer
        .iter_at_offset(offset)
        .tags()
        .iter()
        .filter_map(|tag| tag.name().map(|name| name.to_string()))
        .filter(|name| is_inheritable(name))
        .collect()
}

/// Applies the given style names to [start, end).
pub fn apply_attrs(buffer: &gtk::TextBuffer, names: &[String], start: i32, end: i32) {
    if start >= end {
        return;
    }
    let from = buffer.iter_at_offset(start);
    let to = buffer.iter_at_offset(end);
    for name in names {
        if let Some(tag) = lookup_tag(buffer, name) {
            buffer.apply_tag(&tag, &from, &to);
        }
    }
}

/// New text at [start, end) takes the style of the character before it, or after it at the start.
/// Returns false when neither neighbour has a style (the caller may then use the remembered style).
pub fn inherit_attributes(buffer: &gtk::TextBuffer, start: i32, end: i32) -> Vec<String> {
    let source = if start > 0 { start - 1 } else { end };
    let names = attrs_at(buffer, source);
    apply_attrs(buffer, &names, start, end);
    names
}

/// Removes font family and size tags across the whole note (used by "Font for whole note").
pub fn clear_font_tags(buffer: &gtk::TextBuffer) {
    let (start, end) = buffer.bounds();
    for name in tag_names(buffer) {
        if (name.starts_with("fam=") || name.starts_with("size="))
            && let Some(tag) = lookup_tag(buffer, &name) {
                buffer.remove_tag(&tag, &start, &end);
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_roundtrip() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"\x00\xff\x10binary data"] {
            assert_eq!(base64_decode(&base64_encode(data)).unwrap(), data);
        }
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert!(base64_decode("abc").is_none());
    }
}

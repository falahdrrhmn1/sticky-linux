//! The `.stickynote` file format: one note with its text, formatting, color and font.
//!
//! Layout (UTF-8 text, one field per line):
//! ```text
//! STICKY-LINUX-NOTE 1
//! color=<0..5>
//! font=<base64 of the font description>
//! formats=<base64 of the formatting spans, including embedded images>
//! content=<base64 of the note text>
//! ```
//! Text and formatting are base64 so any character (newlines, Unicode, images) round-trips safely.

use crate::format::{base64_decode, base64_encode};

pub const EXTENSION: &str = "stickynote";
const HEADER: &str = "STICKY-LINUX-NOTE 1";

#[derive(Debug, PartialEq, Eq)]
pub struct NoteFile {
    pub color: i64,
    pub font: String,
    pub formats: String,
    pub content: String,
}

pub fn encode(note: &NoteFile) -> String {
    format!(
        "{HEADER}\ncolor={}\nfont={}\nformats={}\ncontent={}\n",
        note.color,
        base64_encode(note.font.as_bytes()),
        base64_encode(note.formats.as_bytes()),
        base64_encode(note.content.as_bytes()),
    )
}

pub fn decode(text: &str) -> Result<NoteFile, String> {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err("not a Sticky Linux note file".to_string());
    }
    let mut color = None;
    let mut font = None;
    let mut formats = None;
    let mut content = None;
    for line in lines {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "color" => color = value.parse::<i64>().ok(),
            "font" => font = Some(decode_text(value)?),
            "formats" => formats = Some(decode_text(value)?),
            "content" => content = Some(decode_text(value)?),
            _ => {}
        }
    }
    Ok(NoteFile {
        color: color.unwrap_or(0).clamp(0, 5),
        font: font.unwrap_or_default(),
        formats: formats.unwrap_or_default(),
        content: content.ok_or("note file has no content")?,
    })
}

fn decode_text(value: &str) -> Result<String, String> {
    let bytes = base64_decode(value).ok_or("corrupted field in note file")?;
    String::from_utf8(bytes).map_err(|_| "note file is not valid UTF-8".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_keeps_text_formats_and_unicode() {
        let note = NoteFile {
            color: 3,
            font: "Serif 20".into(),
            formats: "0 4 b\n1 3 size=19\nimg 2 aGVsbG8=\n".into(),
            content: "Halo dunia 🙂\nbaris dua\n\n• item".into(),
        };
        assert_eq!(decode(&encode(&note)).unwrap(), note);
    }

    #[test]
    fn rejects_other_files_and_damage() {
        assert!(decode("hello world").is_err());
        assert!(decode("STICKY-LINUX-NOTE 1\ncontent=!!!\n").is_err());
        assert!(decode("STICKY-LINUX-NOTE 1\ncolor=0\n").is_err());
    }
}

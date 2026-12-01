#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Color {
    Yellow,
    Blue,
    Green,
    Pink,
    Purple,
    Gray,
}

impl Color {
    pub fn as_i64(self) -> i64 {
        match self {
            Color::Yellow => 0,
            Color::Blue => 1,
            Color::Green => 2,
            Color::Pink => 3,
            Color::Purple => 4,
            Color::Gray => 5,
        }
    }

    pub fn from_i64(value: i64) -> Color {
        match value {
            1 => Color::Blue,
            2 => Color::Green,
            3 => Color::Pink,
            4 => Color::Purple,
            5 => Color::Gray,
            _ => Color::Yellow,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    Open = 0,
    Hidden = 1,
    Trashed = 2,
}

impl State {
    pub fn as_i64(self) -> i64 {
        self as i64
    }

    pub fn from_i64(value: i64) -> State {
        match value {
            1 => State::Hidden,
            2 => State::Trashed,
            _ => State::Open,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    pub content: String,
    pub color: Color,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub z: i64,
    pub state: State,
    pub keep_above: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
    /// Serialized text formatting spans (see note_window::serialize_formats).
    pub formats: String,
    /// Per-note font as a Pango description (e.g. "Serif 15"); empty = global default.
    pub font: String,
}

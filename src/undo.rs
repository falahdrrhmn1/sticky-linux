//! Undo/redo for plain text, snapshot-based with byte budget (TECHNICAL_DECISIONS D9).
//! Pure logic: no GTK types. Consecutive edits within COALESCE_MS are merged into one step.

use std::collections::VecDeque;

pub const BUDGET_BYTES: usize = 256 * 1024;
pub const COALESCE_MS: i64 = 1_000;

#[derive(Debug, Default)]
pub struct History {
    current: String,
    past: VecDeque<(String, i64)>,
    future: Vec<String>,
    bytes: usize,
}

impl History {
    pub fn new(initial: &str) -> Self {
        History { current: initial.to_string(), ..Default::default() }
    }

    /// Call after every buffer change with the new full text.
    pub fn record(&mut self, new_text: &str, now_ms: i64) {
        if new_text == self.current {
            return;
        }
        let coalesce = matches!(self.past.back(), Some((_, t)) if now_ms - t < COALESCE_MS)
            && self.future.is_empty();
        if !coalesce {
            let old = std::mem::replace(&mut self.current, new_text.to_string());
            self.bytes += old.len();
            self.past.push_back((old, now_ms));
            self.future.clear();
            self.trim();
        } else {
            self.current = new_text.to_string();
            if let Some(last) = self.past.back_mut() {
                last.1 = now_ms;
            }
        }
    }

    pub fn undo(&mut self) -> Option<String> {
        let (prev, _) = self.past.pop_back()?;
        self.bytes -= prev.len();
        let cur = std::mem::replace(&mut self.current, prev.clone());
        self.future.push(cur);
        Some(prev)
    }

    pub fn redo(&mut self) -> Option<String> {
        let next = self.future.pop()?;
        let cur = std::mem::replace(&mut self.current, next.clone());
        self.bytes += cur.len();
        self.past.push_back((cur, 0));
        Some(next)
    }

    fn trim(&mut self) {
        while self.bytes > BUDGET_BYTES {
            match self.past.pop_front() {
                Some((old, _)) => self.bytes -= old.len(),
                None => break,
            }
        }
    }
}

/// Milliseconds since first call (monotonic, for coalescing).
pub fn monotonic_ms() -> i64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_roundtrip_unicode() {
        let mut h = History::new("");
        h.record("halo", 0);
        h.record("halo 🙂", 5_000);
        assert_eq!(h.undo().as_deref(), Some("halo"));
        assert_eq!(h.undo().as_deref(), Some(""));
        assert_eq!(h.undo(), None);
        assert_eq!(h.redo().as_deref(), Some("halo"));
        assert_eq!(h.redo().as_deref(), Some("halo 🙂"));
        assert_eq!(h.redo(), None);
    }

    #[test]
    fn fast_typing_is_coalesced() {
        let mut h = History::new("");
        for (i, text) in ["a", "ab", "abc"].iter().enumerate() {
            h.record(text, i as i64 * 100);
        }
        assert_eq!(h.undo().as_deref(), Some(""));
        assert_eq!(h.undo(), None);
    }

    #[test]
    fn new_edit_clears_redo() {
        let mut h = History::new("a");
        h.record("ab", 0);
        h.record("abc", 5_000);
        h.undo();
        h.record("abx", 9_000);
        assert_eq!(h.redo(), None);
    }

    #[test]
    fn budget_drops_oldest() {
        let mut h = History::new("");
        let big = "x".repeat(100 * 1024);
        for i in 0..5 {
            h.record(&format!("{i}{big}"), i * 5_000);
        }
        assert!(h.bytes <= BUDGET_BYTES);
    }

}

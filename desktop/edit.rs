//! Caja de escribir, sin dibujo.
use std::time::{Duration, Instant};

/// Color de lo elegido.
pub const SELECTION_BG: u32 = 0x3317_62df;

fn prev_char_boundary(text: &str, pos: usize) -> usize {
    let mut p = pos.saturating_sub(1).min(text.len());
    while p > 0 && !text.is_char_boundary(p) {
        p -= 1;
    }
    p
}

fn next_char_boundary(text: &str, pos: usize) -> usize {
    let mut p = (pos + 1).min(text.len());
    while p < text.len() && !text.is_char_boundary(p) {
        p += 1;
    }
    p
}

fn prev_word_boundary(text: &str, pos: usize) -> usize {
    let mut p = pos.min(text.len());
    while p > 0 {
        let q = prev_char_boundary(text, p);
        let ch = text[q..p].chars().next().unwrap_or(' ');
        if ch.is_alphanumeric() {
            break;
        }
        p = q;
    }
    while p > 0 {
        let q = prev_char_boundary(text, p);
        let ch = text[q..p].chars().next().unwrap_or(' ');
        if !ch.is_alphanumeric() {
            break;
        }
        p = q;
    }
    p
}

fn next_word_boundary(text: &str, pos: usize) -> usize {
    let mut p = pos.min(text.len());
    while p < text.len() {
        let q = next_char_boundary(text, p);
        let ch = text[p..q].chars().next().unwrap_or(' ');
        p = q;
        if ch.is_alphanumeric() {
            break;
        }
    }
    while p < text.len() {
        let q = next_char_boundary(text, p);
        let ch = text[p..q].chars().next().unwrap_or(' ');
        if !ch.is_alphanumeric() {
            break;
        }
        p = q;
    }
    p
}

/// Texto que se escribe: cursor, selección y borrado. Lo usan los campos de una
/// página y la barra de direcciones; quien la tiene la dibuja.
#[derive(Clone)]
pub struct EditBox {
    pub text: String,
    pub caret: usize,
    pub anchor: usize,
    pub focused: bool,
    pub dragging: bool,
    pub scroll_x: f32,
    /// Máximo de bytes, y si admite saltos de línea.
    pub limit: usize,
    pub multiline: bool,
    blink_at: Instant,
    blink_on: bool,
}

impl EditBox {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            caret: 0,
            anchor: 0,
            focused: false,
            dragging: false,
            scroll_x: 0.0,
            limit: 8192,
            multiline: false,
            blink_at: Instant::now(),
            blink_on: true,
        }
    }

    pub fn unfocus(&mut self) {
        self.focused = false;
        self.dragging = false;
        self.anchor = self.caret;
        self.scroll_x = 0.0;
        self.blink_on = true;
    }

    pub fn focus_select_all(&mut self) {
        self.focused = true;
        self.dragging = false;
        self.anchor = 0;
        self.caret = self.text.len();
        self.scroll_x = 0.0;
        self.reset_blink();
    }

    pub fn reset_blink(&mut self) {
        self.blink_on = true;
        self.blink_at = Instant::now();
    }

    pub fn caret_shown(&self) -> bool {
        self.focused && self.blink_on
    }

    pub fn needs_caret_tick(&self) -> bool {
        self.focused && self.blink_at.elapsed() >= Duration::from_millis(530)
    }

    pub fn tick_caret(&mut self) -> bool {
        if self.needs_caret_tick() {
            self.blink_on = !self.blink_on;
            self.blink_at = Instant::now();
            return true;
        }
        false
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        if self.focused && self.anchor != self.caret {
            Some((self.anchor.min(self.caret), self.anchor.max(self.caret)))
        } else {
            None
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        self.selection().map(|(a, b)| self.text[a..b].to_owned())
    }

    pub fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            self.text.replace_range(a..b, "");
            self.caret = a;
            self.anchor = a;
            true
        } else {
            false
        }
    }

    pub fn insert_char(&mut self, c: char) -> bool {
        if c.is_control() && !(self.multiline && c == '\n') || (self.text.len() + c.len_utf8()) > self.limit {
            return false;
        }
        self.delete_selection();
        self.text.insert(self.caret, c);
        self.caret += c.len_utf8();
        self.anchor = self.caret;
        self.reset_blink();
        true
    }

    pub fn insert_str(&mut self, s: &str) -> bool {
        let clean: String = s.chars().filter(|c| !c.is_control() || self.multiline && *c == '\n').collect();
        if clean.is_empty() {
            return false;
        }
        self.delete_selection();
        let mut added = 0usize;
        for ch in clean.chars() {
            if self.text.len() + ch.len_utf8() > self.limit {
                break;
            }
            self.text.insert(self.caret, ch);
            self.caret += ch.len_utf8();
            added += 1;
        }
        self.anchor = self.caret;
        self.reset_blink();
        added > 0
    }

    pub fn backspace(&mut self, ctrl: bool) -> bool {
        if self.selection().is_some() {
            self.delete_selection();
            self.reset_blink();
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let target = if ctrl {
            prev_word_boundary(&self.text, self.caret)
        } else {
            prev_char_boundary(&self.text, self.caret)
        };
        self.text.drain(target..self.caret);
        self.caret = target;
        self.anchor = target;
        self.reset_blink();
        true
    }

    pub fn delete_forward(&mut self, ctrl: bool) -> bool {
        if self.selection().is_some() {
            self.delete_selection();
            self.reset_blink();
            return true;
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let target = if ctrl {
            next_word_boundary(&self.text, self.caret)
        } else {
            next_char_boundary(&self.text, self.caret)
        };
        self.text.drain(self.caret..target);
        self.anchor = self.caret;
        self.reset_blink();
        true
    }

    pub fn move_left(&mut self, shift: bool) {
        if !shift {
            if let Some((a, _)) = self.selection() {
                self.caret = a;
            } else {
                self.caret = prev_char_boundary(&self.text, self.caret);
            }
            self.anchor = self.caret;
        } else {
            self.caret = prev_char_boundary(&self.text, self.caret);
        }
        self.reset_blink();
    }

    pub fn move_right(&mut self, shift: bool) {
        if !shift {
            if let Some((_, b)) = self.selection() {
                self.caret = b;
            } else {
                self.caret = next_char_boundary(&self.text, self.caret);
            }
            self.anchor = self.caret;
        } else {
            self.caret = next_char_boundary(&self.text, self.caret);
        }
        self.reset_blink();
    }

    pub fn move_home(&mut self, shift: bool) {
        self.caret = 0;
        if !shift {
            self.anchor = 0;
        }
        self.reset_blink();
    }

    pub fn move_end(&mut self, shift: bool) {
        self.caret = self.text.len();
        if !shift {
            self.anchor = self.caret;
        }
        self.reset_blink();
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.reset_blink();
    }

}

//! Las preguntas de una página (`alert`, `confirm`, `prompt`), sobre ella. Dicen
//! siempre qué sitio pregunta, para que no se haga pasar por el navegador.
use crate::edit::EditBox;
use crate::fonts::{FontBook, FontKey};
use crate::keys::Key;
use crate::paint::Canvas;
use crate::web::live::Question;

pub struct Asking { pub q: Question, edit: EditBox }

type Area = (f32, f32, f32, f32);
fn inside(a: Area, x: f32, y: f32) -> bool { x >= a.0 && x <= a.0 + a.2 && y >= a.1 && y <= a.1 + a.3 }
const TEXT: f32 = 15.0;
const LINE: f32 = 22.0;

struct Plan { all: Area, lines: Vec<String>, field: Option<Area>, yes: Area, no: Option<Area> }

impl Asking {
    pub fn new(q: Question) -> Self {
        let mut edit = EditBox::new();
        edit.insert_str(&q.start);
        edit.select_all();
        Self { q, edit }
    }
    fn plan(&self, fonts: &FontBook, (w, h): (f32, f32), top: f32) -> Plan {
        let wide = 440.0f32.min(w - 24.0).max(160.0);
        let key = FontKey::new(TEXT, false, false, false);
        let mut lines = Vec::new();
        for part in self.q.text.split('\n') {
            let mut line = String::new();
            for word in part.split_whitespace() {
                let next = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
                if !line.is_empty() && fonts.measure(key, &next) > wide - 48.0 { lines.push(std::mem::replace(&mut line, word.to_owned())) } else { line = next }
            }
            lines.push(line);
        }
        let most = (((h - top - 180.0) / LINE).max(1.0)) as usize;
        if lines.len() > most { lines.truncate(most); if let Some(l) = lines.last_mut() { l.push('…') } }
        let asks = self.q.kind == "prompt";
        let tall = 52.0 + lines.len() as f32 * LINE + if asks { 48.0 } else { 0.0 } + 68.0;
        let (x, y) = ((w - wide) / 2.0, top + 16.0);
        let low = y + tall - 52.0;
        let yes = (x + wide - 24.0 - 104.0, low, 104.0, 36.0);
        Plan { all: (x, y, wide, tall), field: asks.then(|| (x + 24.0, low - 52.0, wide - 48.0, 36.0)), yes, no: (self.q.kind != "alert").then(|| (yes.0 - 112.0, low, 104.0, 36.0)), lines }
    }
    pub fn paint(&self, canvas: &mut Canvas, fonts: &FontBook, size: (f32, f32), top: f32, site: &str) {
        let p = self.plan(fonts, size, top);
        let (x, y, w, h) = p.all;
        canvas.fill_rect(0.0, 0.0, size.0, size.1, 0x4d00_0000);
        canvas.draw_shadow(x, y, w, h, 14.0, (0.0, 6.0, 24.0, 0.0, 0x4d00_0000));
        canvas.draw_box_frame(x, y, w, h, 14.0, 0xffff_ffff, [1.0; 4], 0xffd5_dce6, false);
        let bold = FontKey::new(14.0, true, false, false);
        canvas.push_clip(x + 24.0, y, w - 48.0, h, 0.0);
        canvas.draw_text(fonts, bold, 0xff17_3d79, &format!("{site} dice:"), x + 24.0, y + 18.0, 22.0);
        let key = FontKey::new(TEXT, false, false, false);
        for (i, l) in p.lines.iter().enumerate() { canvas.draw_text(fonts, key, 0xff23_3750, l, x + 24.0, y + 48.0 + i as f32 * LINE, LINE); }
        canvas.pop_clip();
        if let Some(f) = p.field {
            canvas.draw_box_frame(f.0, f.1, f.2, f.3, 6.0, 0xffff_ffff, [1.5; 4], 0xff17_62df, false);
            canvas.push_clip(f.0 + 8.0, f.1, f.2 - 16.0, f.3, 0.0);
            let at = |n: usize| fonts.measure(key, &self.edit.text[..n]);
            let slide = (at(self.edit.caret) - f.2 + 24.0).max(0.0);
            if let Some((a, b)) = self.edit.selection() { canvas.fill_rect(f.0 + 8.0 + at(a) - slide, f.1 + 7.0, at(b) - at(a), 22.0, crate::edit::SELECTION_BG) }
            canvas.draw_text(fonts, key, 0xff00_0000, &self.edit.text, f.0 + 8.0 - slide, f.1 + 7.0, 22.0);
            canvas.fill_rect(f.0 + 8.0 + at(self.edit.caret) - slide, f.1 + 8.0, 1.4, 20.0, 0xff00_0000);
            canvas.pop_clip();
        }
        for (a, text, back, ink) in [(Some(p.yes), "Aceptar", 0xff17_62df, 0xffff_ffff), (p.no, "Cancelar", 0xffe9_eff8, 0xff17_3d79)] {
            let Some(a) = a else { continue };
            canvas.fill_round_rect(a.0, a.1, a.2, a.3, 18.0, back);
            let tw = fonts.measure(bold, text);
            canvas.draw_text(fonts, bold, ink, text, a.0 + (a.2 - tw) / 2.0, a.1 + 7.0, 22.0);
        }
    }
    fn say(&self, yes: bool) { let _ = self.q.reply.send(yes.then(|| self.edit.text.clone())); }
    /// Cierto si con esto ya se ha contestado.
    pub fn click(&mut self, fonts: &FontBook, size: (f32, f32), top: f32, x: f32, y: f32) -> bool {
        let p = self.plan(fonts, size, top);
        let yes = inside(p.yes, x, y);
        if !yes && !p.no.is_some_and(|n| inside(n, x, y)) { return false }
        self.say(yes);
        true
    }
    pub fn key(&mut self, key: Key, ctrl: bool, shift: bool, clip: &mut dyn FnMut(Option<String>) -> Option<String>) -> bool {
        match key {
            Key::Return => { self.say(true); return true }
            Key::Escape => { self.say(false); return true }
            _ if self.q.kind != "prompt" => {}
            Key::Backspace => { self.edit.backspace(ctrl); }
            Key::Delete => { self.edit.delete_forward(ctrl); }
            Key::Left => self.edit.move_left(shift),
            Key::Right => self.edit.move_right(shift),
            Key::Home => self.edit.move_home(shift),
            Key::End => self.edit.move_end(shift),
            Key::Space => { self.edit.insert_char(' '); }
            Key::Char('v' | 'V') if ctrl => if let Some(s) = clip(None) { self.edit.insert_str(&s); },
            Key::Char('a' | 'A') if ctrl => self.edit.select_all(),
            Key::Char(c) if !ctrl => { self.edit.insert_char(c); }
            _ => {}
        }
        false
    }
}

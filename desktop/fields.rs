//! Lo que se escribe y se marca en los formularios de la página abierta.
use crate::edit::EditBox;
use crate::fonts::FontBook;
use crate::layout::{self, Tree};
use crate::paint::Canvas;
use crate::web::forms::{self, Control, Form, Request};
use crate::keys::Key;
use std::collections::HashSet;

/// Sitio de un control en la ventana: izquierda, arriba, derecha, abajo.
#[derive(Debug, Clone)]
pub struct FieldRect {
    pub area: (f32, f32, f32, f32),
    /// La parte que se ve y se puede pulsar.
    pub hit: (f32, f32, f32, f32),
    pub control: usize,
    /// El control en sí, y no su etiqueta.
    pub elem: Option<usize>,
}

pub fn field_at(seen: &[FieldRect], x: f32, y: f32) -> Option<&FieldRect> {
    seen.iter().rev().find(|r| x >= r.hit.0 && x <= r.hit.2 && y >= r.hit.1 && y <= r.hit.3)
}

pub struct Focus {
    pub control: usize,
    pub edit: EditBox,
}

/// Lista abierta de un `<select>`.
pub struct Popup {
    pub control: usize,
    area: (f32, f32, f32, f32),
    first: usize,
}

#[derive(Default)]
pub struct Fields {
    pub controls: Vec<Control>,
    initial: Vec<Control>,
    forms: Vec<Form>,
    pub focus: Option<Focus>,
    pub popup: Option<Popup>,
    touched: HashSet<usize>,
    pub pressed: Option<usize>,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// La tecla no es para el formulario.
    Ignored,
    Done,
    Send(Request),
}

const ROW: f32 = 30.0;
const MOST_ROWS: usize = 10;
const PASTE_LIMIT: usize = 1 << 20;

impl Fields {
    pub fn new(forms: &[Form], controls: &[Control]) -> Self {
        Self { controls: controls.to_vec(), initial: controls.to_vec(), forms: forms.to_vec(), ..Self::default() }
    }

    /// La página llega dos veces, sin y con scripts: lo que ya se ha escrito
    /// en la primera pasa a la segunda.
    pub fn carry(&mut self, old: Self) {
        let place = |all: &[Control], i: usize| {
            let same = |c: &Control| (c.form, c.kind.clone(), c.name.clone(), c.tag.clone());
            let key = same(&all[i]);
            (all[..i].iter().filter(|c| same(c) == key).count(), key)
        };
        let find = |new: &[Control], i: usize| {
            let wanted = place(&old.controls, i);
            (0..new.len()).find(|&j| place(new, j) == wanted)
        };
        for &i in &old.touched {
            if let Some(j) = find(&self.controls, i) {
                let c = &old.controls[i];
                self.controls[j].value = c.value.clone();
                self.controls[j].checked = c.checked;
                if self.controls[j].choices.len() == c.choices.len() { self.controls[j].choices = c.choices.clone() }
                self.touched.insert(j);
            }
        }
        if let Some(f) = old.focus {
            if let Some(j) = find(&self.controls, f.control) {
                // Sin tocarlo, manda el valor que ha puesto la página.
                if f.edit.text == self.controls[j].value { self.focus = Some(Focus { control: j, edit: f.edit }) } else { self.focus_on(j) }
            }
        }
    }

    pub fn form_handle(&self, form: usize) -> Option<String> {
        self.forms.get(form).map(|f| f.handle.clone()).filter(|h| !h.is_empty())
    }
    pub fn form_at(&self, handle: &str) -> Option<usize> {
        self.forms.iter().position(|f| f.handle == handle)
    }
    pub fn control_at(&self, handle: &str) -> Option<usize> {
        self.controls.iter().position(|c| !handle.is_empty() && c.handle == handle)
    }
    /// La página ya sabe todo lo escrito: a partir de ahora manda ella.
    pub fn untouch(&mut self) { self.touched.clear() }

    pub fn autofocus(&mut self) {
        if self.focus.is_none() {
            if let Some(i) = self.controls.iter().position(|c| c.autofocus && c.writable() && c.focusable()) { self.focus_on(i) }
        }
    }

    pub fn focus_on(&mut self, i: usize) {
        self.popup = None;
        let Some(c) = self.controls.get(i).filter(|c| c.focusable()) else { self.focus = None; return };
        let mut edit = EditBox::new();
        edit.limit = PASTE_LIMIT;
        edit.multiline = c.multiline;
        edit.focused = true;
        if c.writable() { edit.text = c.value.clone() }
        edit.caret = edit.text.len();
        edit.anchor = edit.caret;
        self.focus = Some(Focus { control: i, edit });
    }

    pub fn blur(&mut self) -> bool {
        self.popup = None;
        self.focus.take().is_some()
    }

    fn typed(&mut self) {
        let Some(f) = &self.focus else { return };
        if self.controls[f.control].value != f.edit.text {
            self.controls[f.control].value = f.edit.text.clone();
            self.touched.insert(f.control);
        }
    }

    pub fn submit(&self, form: Option<usize>, pressed: Option<usize>, base: &str) -> Outcome {
        form.and_then(|f| forms::request(&self.forms, &self.controls, f, pressed, base)).map_or(Outcome::Done, Outcome::Send)
    }

    fn enter(&self, i: usize, base: &str) -> Outcome {
        let form = self.controls[i].form;
        let button = form.and_then(|f| forms::default_button(&self.controls, f));
        // Un botón de envío apagado impide enviar.
        if button.is_some_and(|b| self.controls[b].disabled) { return Outcome::Done }
        self.submit(form, button, base)
    }

    /// Pulsar un control: marcarlo, abrir su lista o enviar.
    pub fn activate(&mut self, i: usize, area: Option<(f32, f32, f32, f32)>, base: &str) -> Outcome {
        let Some(c) = self.controls.get(i).filter(|c| !c.disabled).cloned() else { return Outcome::Done };
        match c.kind.as_str() {
            "checkbox" => { self.controls[i].checked = !c.checked; self.touched.insert(i); }
            "radio" => {
                self.controls[i].checked = true;
                forms::keep_one(&mut self.controls, i);
                // Todo el grupo cuenta como tocado.
                for (j, o) in self.controls.iter().enumerate() { if o.kind == "radio" && o.form == c.form && o.name == c.name { self.touched.insert(j); } }
            }
            "reset" => {
                for j in 0..self.controls.len() { if self.controls[j].form == c.form { self.controls[j] = self.initial[j].clone(); self.touched.remove(&j); } }
            }
            _ if c.submits() => return self.submit(c.form, Some(i), base),
            _ if c.tag == "select" => if let Some(area) = area {
                let at = c.choices.iter().position(|o| o.2).unwrap_or(0);
                self.popup = Some(Popup { control: i, area, first: at.saturating_sub(MOST_ROWS / 2).min(c.choices.len().saturating_sub(MOST_ROWS)) });
            },
            _ => {}
        }
        Outcome::Done
    }

    fn choose(&mut self, i: usize, at: usize) {
        for (j, c) in self.controls[i].choices.iter_mut().enumerate() { c.2 = j == at }
        self.touched.insert(i);
    }

    /// Pasa al control siguiente o al anterior.
    fn step(&mut self, back: bool, seen: &[FieldRect]) {
        let mut order: Vec<usize> = seen.iter().filter(|r| r.elem.is_some()).map(|r| r.control).filter(|&i| self.controls[i].focusable()).collect();
        order.sort_unstable();
        order.dedup();
        if order.is_empty() { return }
        let n = order.len();
        let at = self.focus.as_ref().and_then(|f| order.iter().position(|&i| i == f.control));
        let next = match at { Some(p) => (p + if back { n - 1 } else { 1 }) % n, None if back => n - 1, None => 0 };
        self.focus_on(order[next]);
        if let Some(f) = &mut self.focus { f.edit.select_all() }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn key(&mut self, key: Key, ctrl: bool, alt: bool, shift: bool, tree: &Tree, fonts: &FontBook, seen: &[FieldRect], base: &str, clip: &mut dyn FnMut(Option<String>) -> Option<String>) -> Outcome {
        if key == Key::Tab && !ctrl {
            self.step(shift, seen);
            return if self.focus.is_some() { Outcome::Done } else { Outcome::Ignored };
        }
        let Some(focus) = &mut self.focus else { return Outcome::Ignored };
        let i = focus.control;
        let c = self.controls[i].clone();
        let rect = seen.iter().find(|r| r.control == i && r.elem.is_some());
        if !c.writable() {
            return match key {
                Key::Escape => { if self.popup.take().is_none() { self.blur(); } Outcome::Done }
                Key::Return if self.popup.is_some() => { self.popup = None; Outcome::Done }
                Key::Return if matches!(c.kind.as_str(), "checkbox" | "radio") => self.enter(i, base),
                Key::Space | Key::Return => { let area = rect.map(|r| r.area); self.activate(i, area, base) }
                Key::Up | Key::Down if c.tag == "select" && !c.choices.is_empty() => {
                    let at = c.choices.iter().position(|o| o.2).unwrap_or(0);
                    self.choose(i, if key == Key::Up { at.saturating_sub(1) } else { (at + 1).min(c.choices.len() - 1) });
                    Outcome::Done
                }
                _ => Outcome::Ignored,
            };
        }
        let edit = &mut focus.edit;
        let before = (edit.text.clone(), edit.caret);
        let write = !c.readonly;
        match key {
            Key::Escape => { self.blur(); return Outcome::Done }
            Key::Return if c.multiline => { if write { edit.insert_char('\n'); } }
            Key::Return => return self.enter(i, base),
            Key::Backspace => { if write { edit.backspace(ctrl); } }
            Key::Delete => { if write { edit.delete_forward(ctrl); } }
            Key::Left => edit.move_left(shift),
            Key::Right => edit.move_right(shift),
            Key::Up | Key::Down if c.multiline => {
                if let Some((r, n)) = rect.and_then(|r| r.elem.map(|n| (r, n))) {
                    let to = layout::caret_row(&tree.elems[n], edit, fonts, r.area, if key == Key::Up { -1 } else { 1 });
                    edit.caret = to;
                    if !shift { edit.anchor = to }
                    edit.reset_blink();
                }
            }
            Key::Up | Key::Down | Key::PageUp | Key::PageDown => return Outcome::Ignored,
            Key::Home => edit.move_home(shift),
            Key::End => edit.move_end(shift),
            Key::Space => { if write { edit.insert_char(' '); } }
            Key::Char(ch) if ctrl => match ch.to_ascii_lowercase() {
                'a' => edit.select_all(),
                // Una contraseña no se copia.
                'c' | 'x' if c.kind != "password" => if let Some(s) = edit.selected_text() {
                    clip(Some(s));
                    if ch.eq_ignore_ascii_case(&'x') && write { edit.delete_selection(); }
                },
                'v' if write => if let Some(s) = clip(None) { edit.insert_str(&s); },
                _ => return Outcome::Ignored,
            },
            Key::Char(_) if alt => return Outcome::Ignored,
            Key::Char(ch) => { if write { edit.insert_char(ch); } }
            _ => return Outcome::Ignored,
        }
        let long = |s: &str| s.encode_utf16().count();
        if c.limit.is_some_and(|m| long(&edit.text) > m && long(&edit.text) > long(&before.0)) {
            (edit.text, edit.caret) = before;
            edit.anchor = edit.caret;
        }
        self.typed();
        Outcome::Done
    }

    /// Botón del ratón sobre un control: pone el cursor donde se ha pulsado.
    pub fn press(&mut self, r: &FieldRect, x: f32, y: f32, tree: &Tree, fonts: &FontBook) {
        self.pressed = Some(r.control);
        if self.focus.as_ref().map(|f| f.control) != Some(r.control) { self.focus_on(r.control) }
        self.point(r, x, y, tree, fonts, false);
        if let Some(f) = &mut self.focus { f.edit.dragging = r.elem.is_some() && self.controls[r.control].writable() }
    }

    pub fn drag(&mut self, seen: &[FieldRect], x: f32, y: f32, tree: &Tree, fonts: &FontBook) -> bool {
        let Some(i) = self.focus.as_ref().filter(|f| f.edit.dragging).map(|f| f.control) else { return false };
        let Some(r) = seen.iter().find(|r| r.control == i && r.elem.is_some()) else { return false };
        self.point(r, x, y, tree, fonts, true);
        true
    }

    fn point(&mut self, r: &FieldRect, x: f32, y: f32, tree: &Tree, fonts: &FontBook, select: bool) {
        let (Some(n), Some(f)) = (r.elem, &mut self.focus) else { return };
        if !self.controls[r.control].writable() { return }
        f.edit.caret = layout::caret_at(&tree.elems[n], &f.edit, fonts, r.area, x, y);
        if !select { f.edit.anchor = f.edit.caret }
        f.edit.reset_blink();
    }

    fn popup_box(&self, win: (u32, u32)) -> Option<(f32, f32, f32, f32, usize)> {
        let p = self.popup.as_ref()?;
        let n = self.controls[p.control].choices.len().min(MOST_ROWS);
        let h = n as f32 * ROW + 8.0;
        let w = (p.area.2 - p.area.0).max(140.0);
        let below = p.area.3 + 2.0;
        let y = if below + h <= win.1 as f32 { below } else { (p.area.1 - h - 2.0).max(0.0) };
        Some((p.area.0.min(win.0 as f32 - w).max(0.0), y, w, h, n))
    }

    /// Fila de la lista abierta que hay en ese punto.
    fn popup_row(&self, win: (u32, u32), x: f32, y: f32) -> Option<usize> {
        let (l, t, w, _, n) = self.popup_box(win)?;
        let row = ((y - t - 4.0) / ROW).floor();
        (x >= l && x <= l + w && row >= 0.0 && row < n as f32).then(|| row as usize + self.popup.as_ref().map_or(0, |p| p.first))
    }

    /// Con una lista abierta, un clic elige en ella o la cierra.
    pub fn popup_click(&mut self, win: (u32, u32), x: f32, y: f32) -> bool {
        let row = self.popup_row(win, x, y);
        let Some(p) = self.popup.take() else { return false };
        if let Some(row) = row { self.choose(p.control, row) }
        true
    }

    pub fn popup_scroll(&mut self, rows: i32) -> bool {
        let Some(p) = &mut self.popup else { return false };
        let last = self.controls[p.control].choices.len().saturating_sub(MOST_ROWS);
        p.first = (p.first as i32 + rows).clamp(0, last as i32) as usize;
        true
    }

    pub fn paint_popup(&self, canvas: &mut Canvas, fonts: &FontBook, win: (u32, u32), mouse: (f32, f32)) {
        let (Some((x, y, w, h, n)), Some(p)) = (self.popup_box(win), &self.popup) else { return };
        let key = crate::fonts::FontKey::new(14.0, false, false, false);
        canvas.draw_shadow(x, y, w, h, 8.0, (0.0, 3.0, 8.0, 0.0, 0x40 << 24));
        canvas.draw_box_frame(x, y, w, h, 8.0, 0xffff_ffff, [1.0; 4], 0xffc0_c8d3, false);
        let over = self.popup_row(win, mouse.0, mouse.1);
        for (row, (label, _, on)) in self.controls[p.control].choices.iter().enumerate().skip(p.first).take(n) {
            let top = y + 4.0 + (row - p.first) as f32 * ROW;
            if over == Some(row) || *on { canvas.fill_rect(x + 1.0, top, w - 2.0, ROW, if over == Some(row) { 0xffe3_ecfd } else { 0xfff1_f4f9 }) }
            canvas.push_clip(x + 8.0, top, w - 16.0, ROW, 0.0);
            canvas.draw_text(fonts, key, 0xff20_2732, label, x + 12.0, top + (ROW - fonts.linespace(key)) * 0.5, fonts.linespace(key));
            canvas.pop_clip();
        }
    }
}

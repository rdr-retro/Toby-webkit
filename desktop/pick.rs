//! Elegir texto de la página con el ratón, para copiarlo.
//!
//! Un sitio del texto es cuántas letras (sin contar espacios) hay delante de él
//! en toda la página: así vale aunque los renglones se vuelvan a partir.
use crate::flow::Fragment;
use crate::fonts::{FontBook, FontKey};
use crate::layout::ElementData;
use std::collections::HashMap;

/// Un trozo de texto tal como se ve en la ventana.
#[derive(Clone, Copy)]
pub struct Spot { pub frag: usize, pub key: FontKey, pub area: (f32, f32, f32, f32) }

/// Un trozo de texto en el orden de la página.
pub struct Bit { frag: usize, parent: usize, x: f32, y: f32, column: f32, start: usize, count: usize }

/// Qué parte de un trozo está elegida, y cuánto sigue el color hasta el siguiente.
pub type Marked = HashMap<usize, (usize, usize, f32)>;

pub struct Pick {
    /// Donde se empezó y donde está el ratón: principio y final de cada uno.
    from: (usize, usize),
    to: (usize, usize),
    pub dragging: bool,
    /// 1 letra, 2 palabra, 3 párrafo.
    unit: u8,
}

fn real(t: &str) -> usize { t.chars().filter(|c| !c.is_whitespace()).count() }

/// El texto de la página, en orden.
pub fn index(elems: &[ElementData], frags: &[Fragment], root: usize) -> Vec<Bit> {
    fn walk(elems: &[ElementData], frags: &[Fragment], i: usize, parent: usize, at: (f32, f32), out: &mut Vec<Bit>, depth: usize) {
        let Some(f) = frags.get(i).filter(|_| depth < 300) else { return };
        let (x, y) = (at.0 + f.x, at.1 + f.y);
        if let Some(t) = &f.text {
            let g = &elems[f.node].style.layout;
            let count = real(t);
            if g.no_pick || g.hidden || count == 0 { return }
            let start = out.last().map_or(0, |b| b.start + b.count);
            out.push(Bit { frag: i, parent, x, y, column: frags[parent].cw, start, count });
            return;
        }
        let inner = if f.anon || f.holder { (x, y) } else { (x + f.left, y + f.top) };
        for c in &f.children { walk(elems, frags, *c, i, inner, out, depth + 1) }
    }
    let mut out = Vec::new();
    walk(elems, frags, root, root, (0.0, 0.0), &mut out, 0);
    out
}

/// Byte donde empieza la letra número `n`, sin contar espacios.
fn byte(t: &str, n: usize) -> usize { t.char_indices().filter(|c| !c.1.is_whitespace()).nth(n).map_or(t.trim_end().len(), |c| c.0) }

/// Trozo y byte del texto más cercano a un punto: antes que nada, en su columna.
fn nearest(spots: &[Spot], list: &[Bit], frags: &[Fragment], fonts: &FontBook, (x, y): (f32, f32)) -> Option<(usize, usize)> {
    let place: HashMap<usize, usize> = list.iter().enumerate().map(|(i, b)| (b.frag, i)).collect();
    let far = |a: f32, b: f32, v: f32| (a - v).max(v - b).max(0.0);
    let (s, at) = spots.iter().filter_map(|s| {
        let i = *place.get(&s.frag)?;
        let left = s.area.0 - frags[s.frag].x;
        Some((s, i, far(left, left + list[i].column, x) * 3.0 + far(s.area.1, s.area.3, y) + far(s.area.0, s.area.2, x) * 0.001))
    }).min_by(|a, b| a.2.total_cmp(&b.2)).map(|r| (r.0, r.1))?;
    let text = frags[s.frag].text.as_deref()?;
    let mut before = 0.0;
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        let after = fonts.measure(s.key, &text[..end]);
        if x - s.area.0 < (before + after) / 2.0 { return Some((at, i)) }
        before = after;
    }
    Some((at, text.len()))
}

impl Pick {
    /// `times`: cuántas veces seguidas se ha pulsado.
    pub fn start(spots: &[Spot], list: &[Bit], frags: &[Fragment], fonts: &FontBook, at: (f32, f32), times: u8) -> Option<Pick> {
        let mut p = Pick { from: (0, 0), to: (0, 0), dragging: true, unit: times.clamp(1, 3) };
        p.from = p.reach(spots, list, frags, fonts, at)?;
        p.to = p.from;
        Some(p)
    }
    pub fn all(list: &[Bit]) -> Option<Pick> {
        let end = list.last().map(|b| b.start + b.count)?;
        Some(Pick { from: (0, 0), to: (end, end), dragging: false, unit: 1 })
    }
    fn reach(&self, spots: &[Spot], list: &[Bit], frags: &[Fragment], fonts: &FontBook, at: (f32, f32)) -> Option<(usize, usize)> {
        let (i, b) = nearest(spots, list, frags, fonts, at)?;
        let text = frags[list[i].frag].text.as_deref()?;
        let place = |b: usize| list[i].start + real(&text[..b]);
        Some(match self.unit {
            1 => (place(b), place(b)),
            2 => {
                let letter = |c: char| c.is_alphanumeric() || c == '_';
                let a = text[..b].char_indices().rev().take_while(|c| letter(c.1)).last().map_or(b, |c| c.0);
                let z = b + text[b..].chars().take_while(|c| letter(*c)).map(char::len_utf8).sum::<usize>();
                // Sobre un signo se coge el signo.
                let z = if a == z { text[z..].chars().next().map_or(z, |c| z + c.len_utf8()) } else { z };
                (place(a), place(z))
            }
            _ => {
                let mine = |b: &&Bit| b.parent == list[i].parent;
                (list.iter().find(mine)?.start, list.iter().rev().find(mine).map(|b| b.start + b.count)?)
            }
        })
    }
    /// El ratón se ha movido. Dice si ha cambiado algo.
    pub fn follow(&mut self, spots: &[Spot], list: &[Bit], frags: &[Fragment], fonts: &FontBook, at: (f32, f32)) -> bool {
        match self.reach(spots, list, frags, fonts, at) { Some(to) if to != self.to => { self.to = to; true } _ => false }
    }
    /// Alarga lo elegido hasta un punto, como con mayúsculas.
    pub fn range(&self) -> (usize, usize) { (self.from.0.min(self.to.0), self.from.1.max(self.to.1)) }
    pub fn is_empty(&self) -> bool { let r = self.range(); r.0 >= r.1 }

    fn parts<'a>(&self, list: &'a [Bit], frags: &'a [Fragment]) -> Vec<(&'a Bit, &'a str, usize, usize)> {
        let (a, z) = self.range();
        list.iter().filter(|b| b.start < z && b.start + b.count > a).filter_map(|b| {
            let t = frags.get(b.frag)?.text.as_deref()?;
            let from = if a <= b.start { 0 } else { byte(t, a - b.start) };
            let to = if z >= b.start + b.count { t.len() } else { let n = byte(t, z - b.start - 1); n + t[n..].chars().next().map_or(0, char::len_utf8) };
            (from < to).then_some((b, t, from, to))
        }).collect()
    }
    pub fn marked(&self, list: &[Bit], frags: &[Fragment]) -> Marked {
        let parts = self.parts(list, frags);
        parts.iter().enumerate().map(|(i, p)| {
            let next = parts.get(i + 1).filter(|n| n.0.parent == p.0.parent && (n.0.y - p.0.y).abs() < 2.0 && n.0.x > p.0.x);
            (p.0.frag, (p.2, p.3, next.map_or(0.0, |n| (n.0.x - p.0.x - frags[p.0.frag].w).max(0.0))))
        }).collect()
    }
    /// Lo elegido, como texto: un renglón partido vuelve a ser uno.
    pub fn text(&self, elems: &[ElementData], list: &[Bit], frags: &[Fragment]) -> String {
        let mut out = String::new();
        let mut last: Option<&Bit> = None;
        for (b, t, from, to) in self.parts(list, frags) {
            if let Some(a) = last {
                let (fa, fb) = (&frags[a.frag], &frags[b.frag]);
                let same_line = (a.y + fa.h / 2.0 - b.y - fb.h / 2.0).abs() < fa.h.max(fb.h) / 2.0 && b.x + 0.5 >= a.x;
                let tag = |b: &Bit| elems[frags[b.parent].node].tag.as_str();
                let wide = |b: &Bit| matches!(tag(b), "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "blockquote");
                if fa.breaks > 0 { for _ in 0..fa.breaks { out.push('\n') } }
                else if a.parent == b.parent { if (!same_line || b.x - a.x - fa.w > elems[fb.node].style.size * 0.12) && !out.ends_with(' ') { out.push(' ') } }
                else if same_line { out.push(if matches!(tag(b), "td" | "th") { '\t' } else { ' ' }) }
                else { out.push_str(if wide(a) || wide(b) { "\n\n" } else { "\n" }) }
            }
            out.push_str(&t[from..to]);
            last = Some(b);
        }
        out.replace('\u{a0}', " ")
    }
}

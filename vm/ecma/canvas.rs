//! El lienzo de `<canvas>`: dibujo en dos dimensiones sobre una imagen.
//!
//! Las clases que ven los scripts están en `canvas.js`; aquí está lo que
//! dibuja. El camino se guarda ya en puntos del lienzo, como pide el estándar:
//! cambiar la transformación no mueve lo que ya se ha trazado.
use super::dom::dom;
use super::object::{Cx, Err};
use super::value::{Id, Str, Val, Val::*};
use super::vm::Vm;
use crate::web::{css_box, css_values, svg};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use tiny_skia::{BlendMode, Color, FillRule, FilterQuality, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint, Path, PathBuilder, Pattern, Pixmap, PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, Stroke, StrokeDash, Transform};

fn js(s: &str) -> Val { Str(Str::new(s)) }
type Res<T = Val> = Result<T, Err>;

/// Más puntos no se dan: un lienzo así se queda sin imagen.
const MOST: u64 = 64_000_000;

#[derive(Clone, Copy)]
enum Seg { Move(f32, f32), Line(f32, f32), Quad(f32, f32, f32, f32), Cubic(f32, f32, f32, f32, f32, f32), Close }

/// Con qué se pinta.
#[derive(Clone)]
enum Ink { Plain(u32), Shade(Rc<Shade>), Tile(Rc<Pixmap>, u8, Transform) }
struct Shade { kind: u8, at: [f32; 6], stops: Vec<(f32, u32)> }

#[derive(Clone)]
struct Font { family: u16, px: f32, bold: bool, italic: bool, mono: bool }

#[derive(Clone)]
struct State {
    m: Transform, ink: [Ink; 2], alpha: f32,
    wide: f32, miter: f32, cap: LineCap, join: LineJoin, dash: Vec<f32>, dash_at: f32,
    font: Font, align: u8, base: u8, mode: BlendMode, copy: bool, smooth: bool,
    clip: Option<Rc<Mask>>,
    /// Si el recorte es un rectángulo derecho, cuál: lo que cae dentro no lo necesita.
    room: Option<Rect>,
    shadow: (u32, f32, f32, f32),
}
impl State {
    fn new() -> State {
        State {
            m: Transform::identity(), ink: [Ink::Plain(0xff000000), Ink::Plain(0xff000000)], alpha: 1.0,
            wide: 1.0, miter: 10.0, cap: LineCap::Butt, join: LineJoin::Miter, dash: vec![], dash_at: 0.0,
            font: Font { family: css_box::family("sans-serif"), px: 10.0, bold: false, italic: false, mono: false }, align: 0, base: 3,
            mode: BlendMode::SourceOver, copy: false, smooth: true, clip: None, room: None, shadow: (0, 0.0, 0.0, 0.0),
        }
    }
}

pub struct Easel {
    w: u32, h: u32, pm: Option<Pixmap>, st: State, stack: Vec<State>,
    path: Vec<Seg>, start: (f32, f32), at: Option<(f32, f32)>,
    id: u32,
    /// Cuántas veces ha cambiado, y cuál se ha enseñado ya.
    version: Cell<u64>, shown: Cell<u64>, dirty: Cell<bool>,
    /// Lleva algo de otro sitio: no se puede leer.
    pub foreign: bool,
}

/// Lo que se enseña de cada lienzo, para quien pinta la página.
static SHOWN: Mutex<Option<HashMap<u32, (u64, Arc<Pixmap>)>>> = Mutex::new(None);
static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
const NAME: &str = "lienzo:";

/// Imagen de un lienzo por el nombre que lleva en el árbol: medida y RGBA.
pub fn picture(key: &str) -> Option<(u32, u32, Vec<u8>)> {
    let id = key.strip_prefix(NAME)?.split(':').next()?.parse().ok()?;
    let pm = SHOWN.lock().ok()?.as_ref()?.get(&id)?.1.clone();
    Some((pm.width(), pm.height(), plain(pm.data())))
}
pub fn is_picture(key: &str) -> bool { key.starts_with(NAME) }

/// Sin multiplicar por la transparencia, como lo quiere todo el mundo.
fn plain(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    for p in out.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a != 255 && a != 0 { for c in &mut p[..3] { *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8 } }
    }
    out
}

impl Drop for Easel {
    fn drop(&mut self) { if let Ok(mut s) = SHOWN.lock() { if let Some(s) = s.as_mut() { s.remove(&self.id); } } }
}

impl Easel {
    fn new(w: u32, h: u32) -> Easel {
        let mut e = Easel { w: 0, h: 0, pm: None, st: State::new(), stack: vec![], path: vec![], start: (0.0, 0.0), at: None, id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed), version: Cell::new(0), shown: Cell::new(0), dirty: Cell::new(false), foreign: false };
        e.reset(w, h);
        e
    }
    /// Cambiar de medida lo deja como nuevo.
    fn reset(&mut self, w: u32, h: u32) {
        (self.w, self.h) = (w, h);
        self.pm = if w == 0 || h == 0 || w as u64 * h as u64 > MOST { None } else { Pixmap::new(w, h) };
        (self.st, self.foreign) = (State::new(), false);
        self.stack.clear();
        self.path.clear();
        self.at = None;
    }
    /// El nombre de lo que hay ahora, dejándolo a mano de quien pinta.
    pub fn show(&self) -> Option<(String, u32, u32)> {
        let pm = self.pm.as_ref()?;
        let v = self.version.get();
        self.dirty.set(false);
        if self.shown.get() != v + 1 {
            self.shown.set(v + 1);
            if let Ok(mut s) = SHOWN.lock() { s.get_or_insert_default().insert(self.id, (v, Arc::new(pm.clone()))); }
        }
        Some((format!("{NAME}{}:{v}", self.id), self.w, self.h))
    }

    // --- Camino ---------------------------------------------------------

    fn point(&self, x: f32, y: f32) -> (f32, f32) { let m = self.st.m; (m.sx * x + m.kx * y + m.tx, m.ky * x + m.sy * y + m.ty) }
    fn move_to(&mut self, x: f32, y: f32) { let p = self.point(x, y); self.path.push(Seg::Move(p.0, p.1)); (self.start, self.at) = ((x, y), Some((x, y))) }
    fn line_to(&mut self, x: f32, y: f32) { if self.at.is_none() { return self.move_to(x, y) } let p = self.point(x, y); self.path.push(Seg::Line(p.0, p.1)); self.at = Some((x, y)) }
    fn cubic_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) { if self.at.is_none() { self.move_to(a, b) } let (p, q, r) = (self.point(a, b), self.point(c, d), self.point(x, y)); self.path.push(Seg::Cubic(p.0, p.1, q.0, q.1, r.0, r.1)); self.at = Some((x, y)) }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) { if self.at.is_none() { self.move_to(a, b) } let (p, r) = (self.point(a, b), self.point(x, y)); self.path.push(Seg::Quad(p.0, p.1, r.0, r.1)); self.at = Some((x, y)) }
    fn close(&mut self) { if self.at.is_some() { self.path.push(Seg::Close); self.at = Some(self.start) } }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) { self.move_to(x, y); self.line_to(x + w, y); self.line_to(x + w, y + h); self.line_to(x, y + h); self.close(); self.move_to(x, y) }
    #[allow(clippy::too_many_arguments)]
    fn ellipse(&mut self, x: f64, y: f64, rx: f64, ry: f64, turn: f64, from: f64, to: f64, back: bool) {
        use std::f64::consts::{FRAC_PI_2, TAU};
        let sweep = if !back { if to - from >= TAU { TAU } else { (to - from).rem_euclid(TAU) } } else if from - to >= TAU { -TAU } else { -(from - to).rem_euclid(TAU) };
        let (s, c) = turn.sin_cos();
        let on = |a: f64| { let (px, py) = (rx * a.cos(), ry * a.sin()); (x + px * c - py * s, y + px * s + py * c) };
        let p = on(from);
        self.line_to(p.0 as f32, p.1 as f32);
        let n = (sweep.abs() / FRAC_PI_2 - 1e-9).ceil().max(0.0) as usize;
        if n == 0 { return }
        let step = sweep / n as f64;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        for i in 0..n {
            let (a, b) = (from + step * i as f64, from + step * (i + 1) as f64);
            let slope = |a: f64| { let (px, py) = (-rx * a.sin() * k, ry * a.cos() * k); (px * c - py * s, px * s + py * c) };
            let (p, q, u, v) = (on(a), on(b), slope(a), slope(b));
            self.cubic_to((p.0 + u.0) as f32, (p.1 + u.1) as f32, (q.0 - v.0) as f32, (q.1 - v.1) as f32, q.0 as f32, q.1 as f32);
        }
    }
    fn arc_to(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, r: f64) {
        let Some((x0, y0)) = self.at else { return self.move_to(x1 as f32, y1 as f32) };
        let (x0, y0) = (x0 as f64, y0 as f64);
        let (ax, ay, bx, by) = (x0 - x1, y0 - y1, x2 - x1, y2 - y1);
        let (la, lb) = (ax.hypot(ay), bx.hypot(by));
        let turn = ax * by - ay * bx;
        if la == 0.0 || lb == 0.0 || r == 0.0 || turn.abs() < 1e-9 * la * lb { return self.line_to(x1 as f32, y1 as f32) }
        let half = ((ax * bx + ay * by) / (la * lb)).clamp(-1.0, 1.0).acos() / 2.0;
        let far = r / half.tan();
        let (px, py) = (x1 + ax / la * far, y1 + ay / la * far);
        let (qx, qy) = (x1 + bx / lb * far, y1 + by / lb * far);
        let (mx, my) = (ax / la + bx / lb, ay / la + by / lb);
        let d = r / half.sin() / mx.hypot(my);
        let (cx, cy) = (x1 + mx * d, y1 + my * d);
        self.ellipse(cx, cy, r, r, 0.0, (py - cy).atan2(px - cx), (qy - cy).atan2(qx - cx), turn > 0.0);
    }
    fn built(&self) -> Option<Path> {
        let mut b = PathBuilder::new();
        for s in &self.path { match *s { Seg::Move(x, y) => b.move_to(x, y), Seg::Line(x, y) => b.line_to(x, y), Seg::Quad(a, c, x, y) => b.quad_to(a, c, x, y), Seg::Cubic(a, c, d, e, x, y) => b.cubic_to(a, c, d, e, x, y), Seg::Close => b.close() } }
        b.finish()
    }

    // --- Pintar ---------------------------------------------------------

    fn stroke(&self) -> Stroke {
        let s = &self.st;
        let dash = if s.dash.is_empty() { None } else { let mut d = s.dash.clone(); if d.len() % 2 == 1 { d.extend(s.dash.clone()) } StrokeDash::new(d, s.dash_at) };
        Stroke { width: s.wide, miter_limit: s.miter, line_cap: s.cap, line_join: s.join, dash }
    }
    /// Pinta algo que ya está en puntos del lienzo. `lines`: su contorno.
    fn paint(&mut self, path: &Path, ink: usize, rule: FillRule, lines: Option<(&Stroke, Transform)>) {
        let st = self.st.clone();
        if st.shadow.0 >> 24 != 0 && (st.shadow.1 != 0.0 || st.shadow.2 != 0.0 || st.shadow.3 != 0.0) { self.shade(&st, |pm, p, m| draw(pm, path, p, rule, lines, m, None)) }
        let Some(shader) = shader(&st.ink[ink], st.m, st.alpha) else { return };
        let mut p = Paint { shader, anti_alias: true, ..Paint::default() };
        let Some(pm) = self.pm.as_mut() else { return };
        if whole(st.mode, st.copy) {
            // Estas mezclas cambian también lo que queda fuera de lo dibujado.
            let Some(mut layer) = Pixmap::new(pm.width(), pm.height()) else { return };
            draw(&mut layer, path, &p, rule, lines, Transform::identity(), None);
            lay(pm, &layer, &st);
        } else {
            p.blend_mode = st.mode;
            // Lo que cae entero dentro de un recorte recto no lo nota.
            let grow = lines.map_or(0.0, |(s, m)| (s.width * s.miter_limit.max(1.5) + 1.0) * m.sx.hypot(m.ky).max(m.kx.hypot(m.sy)));
            let b = path.bounds();
            let inside = st.room.is_some_and(|r| b.left() - grow >= r.left() && b.top() - grow >= r.top() && b.right() + grow <= r.right() && b.bottom() + grow <= r.bottom());
            draw(pm, path, &p, rule, lines, Transform::identity(), st.clip.as_deref().filter(|_| !inside));
        }
        self.touch();
    }
    fn touch(&mut self) { self.version.set(self.version.get() + 1); }
    /// La sombra de lo que se dibuja: lo mismo, de un color, movido y borroso.
    fn shade(&mut self, st: &State, f: impl Fn(&mut Pixmap, &Paint, Transform)) {
        let Some(pm) = self.pm.as_mut() else { return };
        let Some(mut layer) = Pixmap::new(pm.width(), pm.height()) else { return };
        let mut p = Paint { anti_alias: true, ..Paint::default() };
        p.set_color(tone(st.shadow.0, st.alpha));
        f(&mut layer, &p, Transform::from_translate(st.shadow.2, st.shadow.3));
        blur(&mut layer, st.shadow.1 / 2.0);
        lay(pm, &layer, st);
    }
    fn image(&mut self, from: &Pixmap, s: [f32; 4], d: [f32; 4]) {
        let st = self.st.clone();
        let (mut s, mut d) = (s, d);
        for k in 0..2 { if s[k + 2] < 0.0 { s[k] += s[k + 2]; s[k + 2] = -s[k + 2] } if d[k + 2] < 0.0 { d[k] += d[k + 2]; d[k + 2] = -d[k + 2] } }
        if s[2] == 0.0 || s[3] == 0.0 || d[2] == 0.0 || d[3] == 0.0 { return }
        let (kx, ky) = (d[2] / s[2], d[3] / s[3]);
        // Solo la parte que existe.
        let (x0, y0, x1, y1) = (s[0].max(0.0), s[1].max(0.0), (s[0] + s[2]).min(from.width() as f32), (s[1] + s[3]).min(from.height() as f32));
        let Some(r) = Rect::from_ltrb(d[0] + (x0 - s[0]) * kx, d[1] + (y0 - s[1]) * ky, d[0] + (x1 - s[0]) * kx, d[1] + (y1 - s[1]) * ky) else { return };
        let Some(path) = PathBuilder::from_rect(r).transform(st.m) else { return };
        let at = Transform::from_row(kx, 0.0, 0.0, ky, d[0] - s[0] * kx, d[1] - s[1] * ky);
        let same = st.m.is_identity() && kx == 1.0 && ky == 1.0 && at.tx.fract() == 0.0 && at.ty.fract() == 0.0;
        let q = if !st.smooth || same { FilterQuality::Nearest } else { FilterQuality::Bilinear };
        let mut p = Paint { shader: Pattern::new(from.as_ref(), SpreadMode::Pad, q, st.alpha, st.m.pre_concat(at)), anti_alias: true, ..Paint::default() };
        let Some(pm) = self.pm.as_mut() else { return };
        if whole(st.mode, st.copy) {
            let Some(mut layer) = Pixmap::new(pm.width(), pm.height()) else { return };
            draw(&mut layer, &path, &p, FillRule::Winding, None, Transform::identity(), None);
            lay(pm, &layer, &st);
        } else { p.blend_mode = st.mode; draw(pm, &path, &p, FillRule::Winding, None, Transform::identity(), st.clip.as_deref()) }
        self.touch();
    }
    fn clip(&mut self, rule: FillRule) {
        let (w, h) = (self.w.max(1), self.h.max(1));
        let mut mask = match &self.st.clip { Some(m) => (**m).clone(), None => { let Some(mut m) = Mask::new(w, h) else { return }; m.data_mut().fill(255); m } };
        match self.built() {
            Some(p) => {
                let flat = self.path.iter().all(|s| !matches!(s, Seg::Quad(..) | Seg::Cubic(..)));
                let b = p.bounds();
                let pts = self.path.iter().filter(|s| matches!(s, Seg::Line(..))).count();
                let square = flat && pts == 3 && self.st.m.kx == 0.0 && self.st.m.ky == 0.0 && self.path.iter().all(|s| if let Seg::Move(x, y) | Seg::Line(x, y) = s { (*x == b.left() || *x == b.right()) && (*y == b.top() || *y == b.bottom()) } else { true });
                self.st.room = if !square { None } else { match (self.st.clip.is_some(), self.st.room) { (false, _) => Some(b), (true, Some(r)) => r.intersect(&b), _ => None } };
                mask.intersect_path(&p, rule, true, Transform::identity());
            }
            None => { mask.data_mut().fill(0); self.st.room = None }
        }
        self.st.clip = Some(Rc::new(mask));
    }
    /// ¿Está ese punto dentro de lo trazado?
    fn hit(&self, x: f32, y: f32, rule: FillRule, lines: bool) -> bool {
        let Some(mut p) = self.built() else { return false };
        if lines { let Some(back) = self.st.m.invert() else { return false }; let Some(s) = p.transform(back).and_then(|p| p.stroke(&self.stroke(), 1.0)).and_then(|p| p.transform(self.st.m)) else { return false }; p = s }
        let Some(mut m) = Mask::new(1, 1) else { return false };
        m.fill_path(&p, if lines { FillRule::Winding } else { rule }, false, Transform::from_translate(0.5 - x, 0.5 - y));
        m.data()[0] > 0
    }
    /// Letras en su sitio, y lo que miden: ancho, alto y fondo de la fuente.
    fn letters(&self, text: &str) -> Letters {
        let f = &self.st.font;
        let t: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
        crate::android::letters(f.family, f.px, f.bold, f.italic, f.mono, &t)
    }
    fn offset(&self, l: &Letters) -> (f32, f32) {
        let x = match self.st.align { 1 => -l.wide, 2 => -l.wide / 2.0, _ => 0.0 };
        let y = match self.st.base { 0 => l.up, 1 => l.up * 0.8, 2 => (l.up - l.down) / 2.0, 3 => 0.0, 4 => -l.down * 0.5, _ => -l.down };
        (x, y)
    }
    fn text(&mut self, text: &str, x: f32, y: f32, most: Option<f32>, lines: bool) {
        let l = self.letters(text);
        let k = most.filter(|m| l.wide > *m).map_or(1.0, |m| m / l.wide);
        let (dx, dy) = self.offset(&l);
        let own = Transform::from_row(k, 0.0, 0.0, 1.0, x + dx * k, y + dy);
        let mut b = PathBuilder::new();
        for p in &l.shapes { b.push_path(p) }
        let Some(path) = b.finish() else { return };
        if !lines { if let Some(p) = path.transform(self.st.m.pre_concat(own)) { self.paint(&p, 0, FillRule::Winding, None) } return }
        let Some(p) = path.transform(own) else { return };
        let (s, m) = (self.stroke(), self.st.m);
        if m.invert().is_some() { self.paint(&p, 1, FillRule::Winding, Some((&s, m))) }
    }
    fn stroke_now(&mut self) {
        let Some(p) = self.built() else { return };
        let (s, m) = (self.stroke(), self.st.m);
        // Se traza en las medidas de quien dibuja: la línea también se deforma.
        if let Some(p) = m.invert().and_then(|back| p.transform(back)) { self.paint(&p, 1, FillRule::Winding, Some((&s, m))) }
    }
}

pub struct Letters { pub shapes: Vec<Path>, pub wide: f32, pub up: f32, pub down: f32 }

fn draw(pm: &mut Pixmap, path: &Path, p: &Paint, rule: FillRule, lines: Option<(&Stroke, Transform)>, m: Transform, mask: Option<&Mask>) {
    match lines { Some((s, own)) => { let mut p = p.clone(); if let Some(back) = own.invert() { p.shader.transform(back) } pm.stroke_path(path, &p, s, own.post_concat(m), mask) } None => pm.fill_path(path, p, rule, m, mask) }
}
fn whole(m: BlendMode, copy: bool) -> bool { copy || matches!(m, BlendMode::SourceIn | BlendMode::SourceOut | BlendMode::DestinationIn | BlendMode::DestinationAtop) }
/// Pone una capa entera con la mezcla que toque.
fn lay(pm: &mut Pixmap, layer: &Pixmap, st: &State) {
    let p = PixmapPaint { opacity: 1.0, blend_mode: if st.copy { BlendMode::Source } else { st.mode }, quality: FilterQuality::Nearest };
    pm.draw_pixmap(0, 0, layer.as_ref(), &p, Transform::identity(), st.clip.as_deref());
}
fn tone(c: u32, alpha: f32) -> Color {
    let k = |n: u32| (c >> n & 255) as f32 / 255.0;
    Color::from_rgba(k(16), k(8), k(0), (k(24) * alpha).clamp(0.0, 1.0)).unwrap_or(Color::TRANSPARENT)
}
fn shader(ink: &Ink, m: Transform, alpha: f32) -> Option<Shader<'_>> {
    match ink {
        Ink::Plain(c) => Some(Shader::SolidColor(tone(*c, alpha))),
        Ink::Tile(pm, how, own) => {
            // Repetir solo a lo largo o a lo ancho no lo hay: se repite en los dos.
            Some(Pattern::new(pm.as_ref().as_ref(), if *how == 3 { SpreadMode::Pad } else { SpreadMode::Repeat }, FilterQuality::Bilinear, alpha, m.pre_concat(*own)))
        }
        Ink::Shade(g) => {
            let a = g.at;
            let mut stops: Vec<(f32, u32)> = g.stops.clone();
            if stops.is_empty() { return None }
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            if g.kind == 0 {
                if (a[0], a[1]) == (a[2], a[3]) { return None }
                let l = stops.iter().map(|s| GradientStop::new(s.0, tone(s.1, alpha))).collect();
                return LinearGradient::new(Point::from_xy(a[0], a[1]), Point::from_xy(a[2], a[3]), l, SpreadMode::Pad, m);
            }
            // Dos círculos: la biblioteca solo sabe empezar en un punto, así que
            // el radio de dentro se pasa a los colores.
            let (r0, r1) = (a[2], a[5]);
            let (from, to, r0, r1) = if r0 <= r1 { ((a[0], a[1]), (a[3], a[4]), r0, r1) } else { for s in &mut stops { s.0 = 1.0 - s.0 } stops.reverse(); ((a[3], a[4]), (a[0], a[1]), r1, r0) };
            if r1 <= 0.0 { return None }
            let k = r0 / r1;
            let l = stops.iter().map(|s| GradientStop::new(k + s.0 * (1.0 - k), tone(s.1, alpha))).collect();
            RadialGradient::new(Point::from_xy(from.0, from.1), Point::from_xy(to.0, to.1), r1, l, SpreadMode::Pad, m)
        }
    }
}
/// Tres pasadas de media: muy parecido a una campana.
fn blur(pm: &mut Pixmap, sigma: f32) {
    if sigma <= 0.0 { return }
    let r = ((sigma * 1.88 - 1.0) / 2.0).round().clamp(1.0, 200.0) as usize;
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let data = pm.data_mut();
    let mut line = vec![0u8; w.max(h) * 4];
    for _ in 0..3 { for (count, len, step, jump) in [(h, w, 4, w * 4), (w, h, w * 4, 4)] { for i in 0..count {
        let at = |k: usize| i * jump + k * step;
        for c in 0..4 {
            let mut sum: u32 = (0..r.min(len)).map(|k| data[at(k) + c] as u32).sum();
            for k in 0..len {
                if k + r < len { sum += data[at(k + r) + c] as u32 }
                line[k * 4 + c] = (sum / (2 * r as u32 + 1)) as u8;
                if k >= r { sum -= data[at(k - r) + c] as u32 }
            }
        }
        for k in 0..len { data[at(k)..at(k) + 4].copy_from_slice(&line[k * 4..k * 4 + 4]) }
    } } }
}

// --- Lo que ve canvas.js ---------------------------------------------------

fn easel<'a>(vm: &'a mut Vm, id: &Val) -> Option<&'a mut Easel> { let Num(n) = id else { return None }; dom(vm).easels.get_mut(&(*n as u32)) }
fn nums<const K: usize>(vm: &mut Vm, c: &Cx, from: usize) -> Res<Option<[f64; K]>> {
    let mut out = [0.0; K];
    for (i, o) in out.iter_mut().enumerate() { let v = c.a(vm, from + i); *o = vm.to_num(&v)?; if !o.is_finite() { return Ok(None) } }
    Ok(Some(out))
}
fn said(c: u32) -> String { let a = c >> 24; if a == 255 { format!("#{:06x}", c & 0xffffff) } else { let k = (a as f64 / 255.0 * 1000.0).round() / 1000.0; let k = if ((k * 100.0).round() / 100.0 * 255.0).round() as u32 == a { (k * 100.0).round() / 100.0 } else { k }; format!("rgba({}, {}, {}, {k})", c >> 16 & 255, c >> 8 & 255, c & 255) } }
fn font_of(s: &str, old: f32) -> Option<(Font, String)> {
    let (mut bold, mut italic, mut said) = (false, false, vec![]);
    let mut rest = s.trim();
    loop {
        let (word, tail) = rest.split_once(char::is_whitespace)?;
        let tail = tail.trim_start();
        let size = word.split('/').next()?;
        let cut = size.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(size.len());
        let px = match (size[..cut].parse::<f32>(), &size[cut..]) { (Ok(n), "px") => Some(n), (Ok(n), "pt") => Some(n * 4.0 / 3.0), (Ok(n), "em") => Some(n * old), (Ok(n), "rem") => Some(n * 16.0), (Ok(n), "%") => Some(n * old / 100.0), (Err(_), "small") => Some(13.0), (Err(_), "medium") => Some(16.0), (Err(_), "large") => Some(18.0), _ => None };
        if let Some(px) = px.filter(|p| *p >= 0.0) {
            if tail.is_empty() { return None }
            let low = tail.to_ascii_lowercase();
            let mono = ["monospace", "mono", "courier", "consolas", "menlo"].iter().any(|f| low.contains(f));
            said.push(format!("{px}px"));
            said.push(tail.to_owned());
            return Some((Font { family: css_box::family(tail), px, bold, italic, mono }, said.join(" ")));
        }
        match word.to_ascii_lowercase().as_str() {
            "normal" => {}
            "italic" | "oblique" => { italic = true; said.push("italic".into()) }
            "small-caps" | "condensed" | "expanded" => said.push(word.to_owned()),
            "bold" | "bolder" => { bold = true; said.push("bold".into()) }
            "lighter" => said.push("lighter".into()),
            w => { let n: u32 = w.parse().ok().filter(|n| (1..=1000).contains(n))?; bold = n >= 600; if n != 400 { said.push(if n == 700 { "bold".into() } else { n.to_string() }) } }
        }
        rest = tail;
    }
}
const MODES: [(&str, BlendMode); 26] = [("source-over", BlendMode::SourceOver), ("source-in", BlendMode::SourceIn), ("source-out", BlendMode::SourceOut), ("source-atop", BlendMode::SourceAtop), ("destination-over", BlendMode::DestinationOver), ("destination-in", BlendMode::DestinationIn), ("destination-out", BlendMode::DestinationOut), ("destination-atop", BlendMode::DestinationAtop), ("lighter", BlendMode::Plus), ("copy", BlendMode::Source), ("xor", BlendMode::Xor), ("multiply", BlendMode::Multiply), ("screen", BlendMode::Screen), ("overlay", BlendMode::Overlay), ("darken", BlendMode::Darken), ("lighten", BlendMode::Lighten), ("color-dodge", BlendMode::ColorDodge), ("color-burn", BlendMode::ColorBurn), ("hard-light", BlendMode::HardLight), ("soft-light", BlendMode::SoftLight), ("difference", BlendMode::Difference), ("exclusion", BlendMode::Exclusion), ("hue", BlendMode::Hue), ("saturation", BlendMode::Saturation), ("color", BlendMode::Color), ("luminosity", BlendMode::Luminosity)];

/// Marca que hay algo nuevo que enseñar; la página se vuelve a pintar.
fn changed(vm: &mut Vm, id: &Val) {
    let d = dom(vm);
    let Num(n) = id else { return };
    let Some(e) = d.easels.get(&(*n as u32)) else { return };
    if !e.dirty.replace(true) { if let Some(i) = d.drawn.iter().find(|v| *v.1 == *n as u32).map(|v| *v.0) { d.version += 1; d.painted += 1; d.touch(i) } }
}

pub fn install(vm: &mut Vm, h: Id) {
    let o = vm.object();
    vm.put(h, "draw", Obj(o));
    macro_rules! on { ($n:literal, $l:literal, $f:expr) => { vm.method(o, $n, $l, $f); } }
    // Un lienzo nuevo; con un nodo, el suyo.
    on!("open", 3, |vm, c| {
        let a = c.a(vm, 0);
        let n = super::dom::node(vm, &a);
        let Some([w, hh]) = nums::<2>(vm, c, 1)? else { return Ok(Num(0.0)) };
        let d = dom(vm);
        if let Some(id) = n.and_then(|n| d.drawn.get(&n)) { return Ok(Num(*id as f64)) }
        let e = Easel::new(w as u32, hh as u32);
        let id = e.id;
        d.easels.insert(id, e);
        if let Some(n) = n { d.drawn.insert(n, id); d.version += 1; d.painted += 1; d.touch(n) }
        Ok(Num(id as f64))
    });
    on!("size", 3, |vm, c| { let id = c.a(vm, 0); let Some([w, h]) = nums::<2>(vm, c, 1)? else { return Ok(Undef) }; if let Some(e) = easel(vm, &id) { e.reset(w as u32, h as u32); e.touch() } changed(vm, &id); Ok(Undef) });
    on!("save", 1, |vm, c| { let id = c.a(vm, 0); if let Some(e) = easel(vm, &id) { if e.stack.len() < 10_000 { e.stack.push(e.st.clone()) } } Ok(Undef) });
    on!("restore", 1, |vm, c| { let id = c.a(vm, 0); if let Some(e) = easel(vm, &id) { if let Some(s) = e.stack.pop() { e.st = s } } Ok(Undef) });
    on!("num", 3, |vm, c| {
        let id = c.a(vm, 0);
        let Some([k, v]) = nums::<2>(vm, c, 1)? else { return Ok(Bool(false)) };
        let v = v as f32;
        let Some(e) = easel(vm, &id) else { return Ok(Bool(false)) };
        let s = &mut e.st;
        let ok = match k as u8 { 0 => (0.0..=1.0).contains(&v), 1 | 2 => v > 0.0, 4 => v >= 0.0, _ => true };
        if ok { match k as u8 { 0 => s.alpha = v, 1 => s.wide = v, 2 => s.miter = v, 3 => s.dash_at = v, 4 => s.shadow.1 = v, 5 => s.shadow.2 = v, 6 => s.shadow.3 = v, _ => s.smooth = v != 0.0 } }
        Ok(Bool(ok))
    });
    // 0: relleno, 1: línea, 2: sombra. Da el color como se lee luego.
    on!("color", 3, |vm, c| {
        let (id, k) = (c.a(vm, 0), c.a(vm, 1).truth() as usize + (matches!(c.a(vm, 1), Num(n) if n == 2.0)) as usize);
        let t = vm.text(&c.a(vm, 2))?;
        let col = if t.trim().eq_ignore_ascii_case("currentcolor") { Some(0xff000000) } else { css_values::color(&t) };
        let (Some(col), Some(e)) = (col, easel(vm, &id)) else { return Ok(Null) };
        if k == 2 { e.st.shadow.0 = col } else { e.st.ink[k] = Ink::Plain(col) }
        Ok(js(&said(col)))
    });
    on!("isColor", 1, |vm, c| { let t = vm.text(&c.a(vm, 0))?; Ok(Bool(css_values::color(&t).is_some())) });
    // Degradado: qué se pinta, su forma, sus medidas y sus colores.
    on!("shade", 5, |vm, c| {
        let id = c.a(vm, 0);
        let Some([k, kind]) = nums::<2>(vm, c, 1)? else { return Ok(Undef) };
        let (at, stops) = (vm.list(&c.a(vm, 3))?, vm.list(&c.a(vm, 4))?);
        let mut g = Shade { kind: kind as u8, at: [0.0; 6], stops: vec![] };
        for (i, v) in at.iter().take(6).enumerate() { g.at[i] = vm.to_num(v)? as f32 }
        for p in stops.chunks(2) { let (n, t) = (vm.to_num(&p[0])? as f32, vm.text(&p[1])?); g.stops.push((n, css_values::color(&t).unwrap_or(0))) }
        if let Some(e) = easel(vm, &id) { e.st.ink[k as usize & 1] = Ink::Shade(Rc::new(g)) }
        Ok(Undef)
    });
    on!("tile", 5, |vm, c| {
        let (id, from) = (c.a(vm, 0), c.a(vm, 2));
        let Some([k]) = nums::<1>(vm, c, 1)? else { return Ok(Undef) };
        let Some([how]) = nums::<1>(vm, c, 3)? else { return Ok(Undef) };
        let l = vm.list(&c.a(vm, 4))?;
        let mut m = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0];
        for (i, v) in l.iter().take(6).enumerate() { m[i] = vm.to_num(v)? as f32 }
        let Some((pm, foreign)) = easel(vm, &from).and_then(|e| e.pm.clone().map(|p| (p, e.foreign))) else { return Ok(Undef) };
        if let Some(e) = easel(vm, &id) { e.foreign |= foreign; e.st.ink[k as usize & 1] = Ink::Tile(Rc::new(pm), how as u8, Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5])) }
        Ok(Undef)
    });
    on!("word", 3, |vm, c| {
        let (id, k) = (c.a(vm, 0), vm.to_num(&c.a(vm, 1))? as u8);
        let t = vm.text(&c.a(vm, 2))?;
        let Some(e) = easel(vm, &id) else { return Ok(Bool(false)) };
        let s = &mut e.st;
        Ok(Bool(match (k, t.as_str()) {
            (0, t) => match MODES.iter().find(|m| m.0 == t) { Some(m) => { (s.mode, s.copy) = (m.1, t == "copy"); true } None => false },
            (1, "butt") => { s.cap = LineCap::Butt; true } (1, "round") => { s.cap = LineCap::Round; true } (1, "square") => { s.cap = LineCap::Square; true }
            (2, "miter") => { s.join = LineJoin::Miter; true } (2, "round") => { s.join = LineJoin::Round; true } (2, "bevel") => { s.join = LineJoin::Bevel; true }
            (3, "left" | "start") => { s.align = 0; true } (3, "right" | "end") => { s.align = 1; true } (3, "center") => { s.align = 2; true }
            (4, t) => match ["top", "hanging", "middle", "alphabetic", "ideographic", "bottom"].iter().position(|b| *b == t) { Some(i) => { s.base = i as u8; true } None => false },
            _ => false,
        }))
    });
    on!("font", 2, |vm, c| { let id = c.a(vm, 0); let t = vm.text(&c.a(vm, 1))?; let Some(e) = easel(vm, &id) else { return Ok(Null) }; Ok(match font_of(&t, 10.0) { Some((f, s)) => { e.st.font = f; js(&s) } None => Null }) });
    on!("dash", 2, |vm, c| { let id = c.a(vm, 0); let l = vm.list(&c.a(vm, 1))?; let mut d = vec![]; for v in &l { d.push(vm.to_num(v)? as f32) } if d.iter().any(|n| !n.is_finite() || *n < 0.0) { return Ok(Bool(false)) } if d.iter().all(|n| *n == 0.0) { d.clear() } if let Some(e) = easel(vm, &id) { e.st.dash = d } Ok(Bool(true)) });
    // Transformación: ponerla, multiplicarla o leerla.
    on!("matrix", 8, |vm, c| {
        let id = c.a(vm, 0);
        if c.n < 3 { let Some(e) = easel(vm, &id) else { return Ok(Null) }; let m = e.st.m; return Ok(vm.array([m.sx, m.ky, m.kx, m.sy, m.tx, m.ty].iter().map(|n| Num(*n as f64)).collect())) }
        let set = c.a(vm, 1).truth();
        let Some(a) = nums::<6>(vm, c, 2)? else { return Ok(Undef) };
        let t = Transform::from_row(a[0] as f32, a[1] as f32, a[2] as f32, a[3] as f32, a[4] as f32, a[5] as f32);
        if let Some(e) = easel(vm, &id) {
            let old = e.st.m;
            e.st.m = if set { t } else { old.pre_concat(t) };
            // El punto actual no se mueve: se dice con las medidas nuevas.
            if let (Some((x, y)), Some(back)) = (e.at, e.st.m.invert()) { let go = |x: f32, y: f32| { let mut p = Point::from_xy(old.sx * x + old.kx * y + old.tx, old.ky * x + old.sy * y + old.ty); back.map_point(&mut p); (p.x, p.y) }; (e.at, e.start) = (Some(go(x, y)), go(e.start.0, e.start.1)) }
        }
        Ok(Undef)
    });
    macro_rules! path { ($n:literal, $k:literal, $f:expr) => { on!($n, $k, |vm, c| { let id = c.a(vm, 0); let Some(a) = nums::<$k>(vm, c, 1)? else { return Ok(Undef) }; if let Some(e) = easel(vm, &id) { if e.path.len() < 2_000_000 { let f: fn(&mut Easel, [f64; $k]) = $f; f(e, a) } } Ok(Undef) }); } }
    path!("begin", 0, |e, _| { e.path.clear(); e.at = None });
    path!("close", 0, |e, _| e.close());
    path!("move", 2, |e, a| e.move_to(a[0] as f32, a[1] as f32));
    path!("line", 2, |e, a| e.line_to(a[0] as f32, a[1] as f32));
    path!("quad", 4, |e, a| e.quad_to(a[0] as f32, a[1] as f32, a[2] as f32, a[3] as f32));
    path!("cubic", 6, |e, a| e.cubic_to(a[0] as f32, a[1] as f32, a[2] as f32, a[3] as f32, a[4] as f32, a[5] as f32));
    path!("ellipse", 8, |e, a| e.ellipse(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7] != 0.0));
    path!("arcTo", 5, |e, a| e.arc_to(a[0], a[1], a[2], a[3], a[4]));
    path!("rect", 4, |e, a| e.rect(a[0] as f32, a[1] as f32, a[2] as f32, a[3] as f32));
    on!("svg", 2, |vm, c| { let id = c.a(vm, 0); let t = vm.text(&c.a(vm, 1))?; if let Some(e) = easel(vm, &id) { for l in svg::strokes(&t) { for (i, p) in l.iter().enumerate() { if i == 0 { e.move_to(p.0, p.1) } else { e.line_to(p.0, p.1) } } if l.len() > 2 && l.first() == l.last() { e.close() } } } Ok(Undef) });
    on!("bounds", 1, |vm, c| { let id = c.a(vm, 0); let Some(b) = easel(vm, &id).and_then(|e| e.built()).map(|p| p.bounds()) else { return Ok(Null) }; Ok(vm.array([b.left(), b.top(), b.right(), b.bottom()].iter().map(|n| Num(*n as f64)).collect())) });
    // Guarda y repone el camino: un `Path2D` no toca el que hay a medias.
    on!("keep", 1, |vm, c| { let id = c.a(vm, 0); if let Some(e) = easel(vm, &id) { let old = (std::mem::take(&mut e.path), e.start, e.at.take()); dom(vm).kept_path.push(Box::new(old)) } Ok(Undef) });
    on!("back", 1, |vm, c| { let id = c.a(vm, 0); let old = dom(vm).kept_path.pop().and_then(|b| b.downcast::<(Vec<Seg>, (f32, f32), Option<(f32, f32)>)>().ok()); if let (Some(old), Some(e)) = (old, easel(vm, &id)) { (e.path, e.start, e.at) = *old } Ok(Undef) });
    on!("fill", 2, |vm, c| { let id = c.a(vm, 0); let r = rule(&c.a(vm, 1)); if let Some(e) = easel(vm, &id) { if let Some(p) = e.built() { e.paint(&p, 0, r, None) } } changed(vm, &id); Ok(Undef) });
    on!("stroke", 1, |vm, c| { let id = c.a(vm, 0); if let Some(e) = easel(vm, &id) { e.stroke_now() } changed(vm, &id); Ok(Undef) });
    on!("clip", 2, |vm, c| { let id = c.a(vm, 0); let r = rule(&c.a(vm, 1)); if let Some(e) = easel(vm, &id) { e.clip(r) } Ok(Undef) });
    on!("hit", 5, |vm, c| { let id = c.a(vm, 0); let Some([x, y]) = nums::<2>(vm, c, 1)? else { return Ok(Bool(false)) }; let (r, l) = (rule(&c.a(vm, 3)), c.a(vm, 4).truth()); Ok(Bool(easel(vm, &id).is_some_and(|e| e.hit(x as f32, y as f32, r, l)))) });
    // 0: rellena, 1: traza, 2: borra.
    on!("box", 6, |vm, c| {
        let id = c.a(vm, 0);
        let Some([k, x, y, w, h]) = nums::<5>(vm, c, 1)? else { return Ok(Undef) };
        let [x, y, w, h] = [x as f32, y as f32, w as f32, h as f32];
        if let Some(e) = easel(vm, &id) {
            let old = (std::mem::take(&mut e.path), e.start, e.at);
            if w != 0.0 && h != 0.0 { e.rect(x, y, w, h); e.path.pop(); } else if k == 1.0 { e.move_to(x, y); e.line_to(x + w, y + h) }
            match k as u8 {
                0 => { if let Some(p) = e.built() { e.paint(&p, 0, FillRule::Winding, None) } }
                1 => e.stroke_now(),
                _ => {
                    let all = e.st.clip.is_none() && e.st.m.kx == 0.0 && e.st.m.ky == 0.0 && { let (a, b) = (e.point(x, y), e.point(x + w, y + h)); a.0.min(b.0) <= 0.0 && a.1.min(b.1) <= 0.0 && a.0.max(b.0) >= e.w as f32 && a.1.max(b.1) >= e.h as f32 };
                    let (p, clip) = (e.built(), e.st.clip.clone());
                    if let Some(pm) = e.pm.as_mut() { if all { pm.fill(Color::TRANSPARENT) } else if let Some(p) = p { let ink = Paint { blend_mode: BlendMode::Clear, anti_alias: true, ..Paint::default() }; pm.fill_path(&p, &ink, FillRule::Winding, Transform::identity(), clip.as_deref()) } }
                    e.touch();
                }
            }
            (e.path, e.start, e.at) = old;
        }
        changed(vm, &id);
        Ok(Undef)
    });
    on!("text", 6, |vm, c| {
        let id = c.a(vm, 0);
        let (lines, t) = (c.a(vm, 1).truth(), vm.text(&c.a(vm, 2))?);
        let Some([x, y]) = nums::<2>(vm, c, 3)? else { return Ok(Undef) };
        let most = c.a(vm, 5);
        let most = if let Undef = most { None } else { Some(vm.to_num(&most)? as f32) };
        if most.is_some_and(|m| m.is_nan() || m <= 0.0) { return Ok(Undef) }
        if let Some(e) = easel(vm, &id) { e.text(&t, x as f32, y as f32, most, lines) }
        changed(vm, &id);
        Ok(Undef)
    });
    on!("measure", 2, |vm, c| {
        let id = c.a(vm, 0);
        let t = vm.text(&c.a(vm, 1))?;
        let Some(e) = easel(vm, &id) else { return Ok(Null) };
        let l = e.letters(&t);
        let (dx, dy) = e.offset(&l);
        let b = l.shapes.iter().map(|p| p.bounds()).fold(None, |a: Option<[f32; 4]>, b| Some(match a { None => [b.left(), b.top(), b.right(), b.bottom()], Some(a) => [a[0].min(b.left()), a[1].min(b.top()), a[2].max(b.right()), a[3].max(b.bottom())] })).unwrap_or([0.0; 4]);
        let px = e.st.font.px;
        let out = [l.wide, -(b[0] + dx), b[2] + dx, -(b[1] + dy), b[3] + dy, l.up - dy, l.down + dy, px * 0.8 - dy, px * 0.2 + dy];
        Ok(vm.array(out.iter().map(|n| Num(*n as f64)).collect()))
    });
    on!("image", 10, |vm, c| {
        let (id, from) = (c.a(vm, 0), c.a(vm, 1));
        let Some(a) = nums::<8>(vm, c, 2)? else { return Ok(Undef) };
        let a = a.map(|n| n as f32);
        // De un lienzo a sí mismo también se puede.
        let Some((pm, foreign)) = easel(vm, &from).and_then(|e| e.pm.clone().map(|p| (p, e.foreign))) else { return Ok(Undef) };
        if let Some(e) = easel(vm, &id) { e.foreign |= foreign; e.image(&pm, [a[0], a[1], a[2], a[3]], [a[4], a[5], a[6], a[7]]) }
        changed(vm, &id);
        Ok(Undef)
    });
    // Una imagen de la página, lista para dibujarla: su número y su medida.
    on!("photo", 2, |vm, c| {
        let u = vm.text(&c.a(vm, 0))?;
        if let Some(n) = dom(vm).photos.get(&u) { let n = *n; let s = easel(vm, &Num(n as f64)).map_or((0, 0), |e| (e.w, e.h)); return Ok(vm.array(vec![Num(n as f64), Num(s.0 as f64), Num(s.1 as f64)])) }
        let Some((w, h, mut data)) = crate::android::photo(&u) else { return Ok(Null) };
        for p in data.chunks_exact_mut(4) { let a = p[3] as u32; if a != 255 { for c in &mut p[..3] { *c = ((*c as u32 * a + 127) / 255) as u8 } } }
        let mut e = Easel::new(1, 1);
        (e.w, e.h) = (w, h);
        e.pm = tiny_skia::IntSize::from_wh(w, h).and_then(|s| Pixmap::from_vec(data, s));
        e.foreign = c.a(vm, 1).truth();
        let id = e.id;
        let d = dom(vm);
        d.easels.insert(id, e);
        d.photos.insert(u, id);
        Ok(vm.array(vec![Num(id as f64), Num(w as f64), Num(h as f64)]))
    });
    on!("clean", 1, |vm, c| { let id = c.a(vm, 0); Ok(Bool(easel(vm, &id).is_none_or(|e| !e.foreign))) });
    // Lee puntos: RGBA, y nada fuera del lienzo.
    on!("read", 5, |vm, c| {
        let id = c.a(vm, 0);
        let Some([x, y, w, h]) = nums::<4>(vm, c, 1)? else { return Ok(Null) };
        let (x, y, w, h) = (x as i64, y as i64, w as usize, h as usize);
        if w as u64 * h as u64 > MOST { return vm.type_error("Out of memory at ImageData creation") }
        let mut out = vec![0u8; w * h * 4];
        if let Some((pm, e)) = easel(vm, &id).and_then(|e| { let s = (e.w as i64, e.h as i64); e.pm.as_ref().map(|p| (p, s)) }) {
            for j in 0..h as i64 {
                let (sy, a, b) = (y + j, x.max(0), (x + w as i64).min(e.0));
                if sy < 0 || sy >= e.1 || a >= b { continue }
                let (from, to) = (((sy * e.0 + a) * 4) as usize, ((j * w as i64 + a - x) * 4) as usize);
                let n = (b - a) as usize * 4;
                out[to..to + n].copy_from_slice(&pm.data()[from..from + n]);
            }
        }
        Ok(super::page::bytes_val(vm, plain(&out)))
    });
    // Escribe puntos tal cual, sin mezcla ni recorte.
    on!("write", 10, |vm, c| {
        let (id, data) = (c.a(vm, 0), c.a(vm, 1));
        let Some([w, dx, dy, x0, y0, x1, y1]) = nums::<7>(vm, c, 2)? else { return Ok(Undef) };
        let data = super::page::bytes_of(vm, &data);
        if let Some(e) = easel(vm, &id) {
            let (ew, eh) = (e.w as i64, e.h as i64);
            if let Some(pm) = e.pm.as_mut() {
                let out = pm.data_mut();
                for y in y0 as i64..y1 as i64 { for x in x0 as i64..x1 as i64 {
                    let (tx, ty) = (x + dx as i64, y + dy as i64);
                    let from = ((y * w as i64 + x) * 4) as usize;
                    if tx < 0 || ty < 0 || tx >= ew || ty >= eh || from + 4 > data.len() { continue }
                    let to = ((ty * ew + tx) * 4) as usize;
                    let a = data[from + 3] as u32;
                    for k in 0..3 { out[to + k] = ((data[from + k] as u32 * a + 127) / 255) as u8 }
                    out[to + 3] = a as u8;
                } }
            }
            e.touch();
        }
        changed(vm, &id);
        Ok(Undef)
    });
    // El lienzo como fichero: PNG o JPEG.
    on!("file", 3, |vm, c| {
        let id = c.a(vm, 0);
        let (jpeg, q) = (c.a(vm, 1).truth(), vm.to_num(&c.a(vm, 2))?);
        let Some((w, h, data)) = easel(vm, &id).and_then(|e| e.pm.as_ref().map(|p| (p.width(), p.height(), p.data().to_vec()))) else { return Ok(Null) };
        let mut out = std::io::Cursor::new(Vec::new());
        let ok = if jpeg {
            // Sin transparencia: lo vacío queda negro.
            let rgb: Vec<u8> = data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            let q = if (0.0..=1.0).contains(&q) { (q * 100.0) as u8 } else { 92 };
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q.max(1)).encode(&rgb, w, h, image::ExtendedColorType::Rgb8).is_ok()
        } else { use image::ImageEncoder; image::codecs::png::PngEncoder::new(&mut out).write_image(&plain(&data), w, h, image::ExtendedColorType::Rgba8).is_ok() };
        Ok(if ok { super::page::bytes_val(vm, out.into_inner()) } else { Null })
    });
}
fn rule(v: &Val) -> FillRule { if let Str(s) = v { if s.text() == "evenodd" { return FillRule::EvenOdd } } FillRule::Winding }

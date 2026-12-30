//! Software painting primitives shared by the window loop and --screenshot.
//!
//! Backed by a tiny-skia pixmap (premultiplied RGBA) with anti-aliased vector
//! fills, rounded rings via EvenOdd paths, layered shadows and a clip stack.
//! Output for native presentation is opaque `0xFFRRGGBB`.

use crate::fonts::{FontBook, FontKey};
use std::collections::HashMap;
use std::path::Path as FsPath;
use std::rc::Rc;
use tiny_skia::{
    Color, FillRule, IntSize, Mask, Paint, Path, PathBuilder, Pixmap, PremultipliedColorU8, Rect, Transform,
};

pub fn channels(argb: u32) -> (u8, u8, u8, u8) {
    (
        ((argb >> 16) & 0xff) as u8,
        ((argb >> 8) & 0xff) as u8,
        (argb & 0xff) as u8,
        (argb >> 24) as u8,
    )
}

#[inline]
pub fn alpha_of(argb: u32) -> u8 {
    (argb >> 24) as u8
}

pub fn paint(argb: u32) -> Paint<'static> {
    let (r, g, b, a) = channels(argb);
    let mut p = Paint::default();
    p.set_color_rgba8(r, g, b, a);
    p.anti_alias = true;
    p
}

/// Cuánto se redondea cada esquina, a lo ancho y a lo alto, desde arriba a la
/// izquierda y en el sentido del reloj.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Round([(f32, f32); 4]);
impl From<f32> for Round { fn from(r: f32) -> Round { Round([(r, r); 4]) } }
impl Round {
    pub fn of(c: &[((f32, f32), (f32, f32)); 4], w: f32, h: f32) -> Round { Round(c.map(|(x, y)| ((x.0 + w * x.1 / 100.0).max(0.0), (y.0 + h * y.1 / 100.0).max(0.0)))).fit(w, h) }
    /// Las que no caben encogen todas a la vez.
    fn fit(self, w: f32, h: f32) -> Round {
        let r = self.0;
        let k = [(w, r[0].0 + r[1].0), (w, r[3].0 + r[2].0), (h, r[0].1 + r[3].1), (h, r[1].1 + r[2].1)].iter().filter(|s| s.1 > s.0).map(|s| s.0.max(0.0) / s.1).fold(1.0, f32::min);
        Round(r.map(|c| (c.0 * k, c.1 * k)))
    }
    fn by(self, k: f32) -> Round { Round(self.0.map(|c| (c.0 * k, c.1 * k))) }
    pub fn most(&self) -> f32 { self.0.iter().map(|c| c.0.min(c.1)).fold(0.0, f32::max) }
    fn flat(&self) -> bool { self.0.iter().all(|c| c.0 < 0.5 || c.1 < 0.5) }
    /// Las de dentro de un borde de esos anchos.
    pub fn less(self, [t, r, b, l]: [f32; 4]) -> Round {
        let c = |c: (f32, f32), x: f32, y: f32| ((c.0 - x).max(0.0), (c.1 - y).max(0.0));
        Round([c(self.0[0], l, t), c(self.0[1], r, t), c(self.0[2], r, b), c(self.0[3], l, b)])
    }
}

pub fn round_rect_path(x: f32, y: f32, w: f32, h: f32, round: impl Into<Round>) -> Option<Path> {
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let round = round.into().fit(w, h);
    if round.flat() {
        let rect = Rect::from_xywh(x, y, w, h)?;
        return Some(PathBuilder::from_rect(rect));
    }
    // Lo que falta para que un arco de cuarto de vuelta llegue a la punta.
    const K: f32 = 1.0 - 0.552_284_8;
    let [a, b, c, d] = round.0;
    let (r, u) = (x + w, y + h);
    let mut pb = PathBuilder::new();
    pb.move_to(x + a.0, y);
    pb.line_to(r - b.0, y);
    if b.0 > 0.0 { pb.cubic_to(r - b.0 * K, y, r, y + b.1 * K, r, y + b.1) }
    pb.line_to(r, u - c.1);
    if c.0 > 0.0 { pb.cubic_to(r, u - c.1 * K, r - c.0 * K, u, r - c.0, u) }
    pb.line_to(x + d.0, u);
    if d.0 > 0.0 { pb.cubic_to(x + d.0 * K, u, x, u - d.1 * K, x, u - d.1) }
    pb.line_to(x, y + a.1);
    if a.0 > 0.0 { pb.cubic_to(x, y + a.1 * K, x + a.0 * K, y, x + a.0, y) }
    pb.close();
    pb.finish()
}

#[inline(always)]
pub fn div255(v: u32) -> u32 { (v + 128 + ((v + 128) >> 8)) >> 8 }

/// Mezcla un color sobre un píxel del lienzo.
#[inline(always)]
pub fn blend(px: &mut [u8], argb: u32, a: u32) {
    if a == 0 { return }
    let keep = 255 - a;
    px[0] = div255((argb >> 16 & 255) * a + px[0] as u32 * keep) as u8;
    px[1] = div255((argb >> 8 & 255) * a + px[1] as u32 * keep) as u8;
    px[2] = div255((argb & 255) * a + px[2] as u32 * keep) as u8;
    px[3] = div255(255 * a + px[3] as u32 * keep) as u8;
}

pub fn to_premultiplied_pixmap(img: &image::RgbaImage) -> Option<Pixmap> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let mut pm = Pixmap::new(w, h)?;
    for (dst, src) in pm.pixels_mut().iter_mut().zip(img.pixels()) {
        let a = src[3] as u32;
        let r = ((src[0] as u32 * a + 127) / 255) as u8;
        let g = ((src[1] as u32 * a + 127) / 255) as u8;
        let b = ((src[2] as u32 * a + 127) / 255) as u8;
        *dst = PremultipliedColorU8::from_rgba(r, g, b, src[3]).unwrap_or(PremultipliedColorU8::TRANSPARENT);
    }
    Some(pm)
}

/// Cuántos píxeles de la pantalla hace falta para uno de la página.
static SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1f32.to_bits());
#[allow(dead_code)]
pub fn set_scale(k: f32) { SCALE.store(k.clamp(1.0, 5.0).to_bits(), std::sync::atomic::Ordering::Relaxed) }
pub fn scale() -> f32 { f32::from_bits(SCALE.load(std::sync::atomic::Ordering::Relaxed)) }

/// Repite una orden de dibujo con las medidas ya en píxeles de la pantalla. Por
/// dentro solo se trabaja con esas; quien pinta usa siempre las de la página.
macro_rules! sized {
    ($s:ident, $k:ident, $act:expr) => {
        if $s.k != 1.0 { let $k = std::mem::replace(&mut $s.k, 1.0); let r = $act; $s.k = $k; return r }
    };
}

fn shape_of(polygons: &[Vec<(f32, f32)>], scale: f32, tx: f32, ty: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for poly in polygons.iter().filter(|p| p.len() >= 3) {
        pb.move_to(tx + poly[0].0 * scale, ty + poly[0].1 * scale);
        for &(px, py) in &poly[1..] { pb.line_to(tx + px * scale, ty + py * scale) }
        pb.close();
    }
    pb.finish()
}

pub struct Canvas {
    pub pixmap: Pixmap,
    /// Píxeles de la pantalla por cada uno de la página.
    k: f32,
    /// Lo que se mande pintar no se ve.
    off: bool,
    /// Effective axis-aligned clip rectangle per stack level (window coords).
    clip_rects: Vec<(f32, f32, f32, f32)>,
    /// Por cada recorte, la máscara de sus esquinas redondas y las de sus
    /// padres. Un recorte recto no necesita ninguna.
    masks: Vec<Option<Rc<Mask>>>,
    /// La misma máscara con el rectángulo ya aplicado, si ha hecho falta.
    full: Vec<Option<Rc<Mask>>>,
}

/// Recortes guardados, para pintar más tarde como si se siguiera allí.
pub struct Clips(Vec<(f32, f32, f32, f32)>, Vec<Option<Rc<Mask>>>, Vec<Option<Rc<Mask>>>);
impl Clips {
    /// Solo el borde de la ventana.
    pub fn outer(mut self) -> Self { self.0.truncate(1); self.1.truncate(1); self.2.truncate(1); self }
    pub fn inside(&self) -> bool { self.0.len() > 1 }
}

impl Canvas {
    pub fn new(width: u32, height: u32, background_argb: u32) -> Self {
        let w = width.clamp(1, 8192);
        let h = height.clamp(1, 8192);
        let k = scale();
        Self::sheet(w, h, background_argb, k)
    }

    /// Un lienzo que mide `w` por `h` y tiene `k` puntos por cada uno de ellos.
    pub fn sheet(w: u32, h: u32, background_argb: u32, k: f32) -> Self {
        let (w, h) = ((w as f32 * k).round().max(1.0) as u32, (h as f32 * k).round().max(1.0) as u32);
        let mut pixmap = Pixmap::new(w, h).expect("valid viewport dimensions");
        pixmap.fill(Color::from_rgba8(
            ((background_argb >> 16) & 0xff) as u8,
            ((background_argb >> 8) & 0xff) as u8,
            (background_argb & 0xff) as u8,
            0xff,
        ));
        Self {
            pixmap,
            k,
            off: false,
            clip_rects: vec![(0.0, 0.0, w as f32, h as f32)],
            masks: Vec::new(),
            full: Vec::new(),
        }
    }

    /// Deja de pintar si `on`, y da lo que había para volver a ponerlo.
    pub fn mute(&mut self, on: bool) -> bool { let was = self.off; self.off |= on; was }
    pub fn mute_as(&mut self, was: bool) { self.off = was }

    /// Color de la esquina de abajo a la derecha.
    pub fn corner(&self) -> u32 {
        let d = self.pixmap.data();
        let p = &d[d.len() - 4..];
        u32::from_le_bytes([p[2], p[1], p[0], 255])
    }

    pub fn width(&self) -> u32 {
        if self.k == 1.0 { self.pixmap.width() } else { (self.pixmap.width() as f32 / self.k).round() as u32 }
    }

    pub fn height(&self) -> u32 {
        if self.k == 1.0 { self.pixmap.height() } else { (self.pixmap.height() as f32 / self.k).round() as u32 }
    }

    /// Lienzo sin nada, para dibujar algo suelto.
    pub fn blank(w: u32, h: u32) -> Canvas { let mut c = Canvas::sheet(w.clamp(1, 8192), h.clamp(1, 8192), 0, 1.0); c.pixmap.data_mut().fill(0); c }
    /// Lienzo transparente que mide `w` por `h` de la página.
    pub fn clear(w: u32, h: u32) -> Canvas { let mut c = Canvas::new(w, h, 0); c.pixmap.data_mut().fill(0); c }
    /// Deja vacío el borde: al girarlo o escalarlo, fuera de él no hay nada, y
    /// no lo último que hubiera, repetido.
    pub fn hem(&mut self) {
        let (w, h) = (self.pixmap.width() as usize, self.pixmap.height() as usize);
        let d = self.pixmap.data_mut();
        d[..w * 4].fill(0);
        d[(h - 1) * w * 4..].fill(0);
        for y in 0..h { d[y * w * 4..y * w * 4 + 4].fill(0); d[(y + 1) * w * 4 - 4..(y + 1) * w * 4].fill(0) }
    }
    /// Lienzo transparente del mismo tamaño y con los mismos recortes.
    pub fn clear_twin(&self) -> Canvas {
        let pixmap = Pixmap::new(self.pixmap.width(), self.pixmap.height()).expect("medida válida");
        Canvas { pixmap, k: self.k, off: self.off, clip_rects: self.clip_rects.clone(), masks: self.masks.clone(), full: self.full.clone() }
    }
    /// Pone encima un lienzo igual de grande, más o menos transparente.
    pub fn fade(&mut self, top: &Canvas, alpha: f32) {
        let k = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
        for (d, s) in self.pixmap.data_mut().chunks_exact_mut(4).zip(top.pixmap.data().chunks_exact(4)) {
            if s[3] == 0 { continue }
            let rest = 255 - (s[3] as u32 * k + 127) / 255;
            for i in 0..4 { d[i] = ((s[i] as u32 * k + d[i] as u32 * rest + 127) / 255).min(255) as u8 }
        }
    }
    pub fn clips(&self) -> Clips { Clips(self.clip_rects.clone(), self.masks.clone(), self.full.clone()) }
    /// Cambia los recortes vigentes y da los que había.
    pub fn use_clips(&mut self, c: Clips) -> Clips {
        Clips(std::mem::replace(&mut self.clip_rects, c.0), std::mem::replace(&mut self.masks, c.1), std::mem::replace(&mut self.full, c.2))
    }

    pub fn clip_bounds(&self) -> (f32, f32, f32, f32) {
        let c = *self.clip_rects.last().unwrap();
        if self.k == 1.0 { c } else { (c.0 / self.k, c.1 / self.k, c.2 / self.k, c.3 / self.k) }
    }

    pub fn intersects(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if w <= 0.0 || h <= 0.0 {
            return false;
        }
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        x + w > cx0 && y + h > cy0 && x < cx1 && y < cy1
    }

    pub fn push_clip(&mut self, x: f32, y: f32, w: f32, h: f32, radius: impl Into<Round>) {
        let radius = radius.into();
        sized!(self, k, self.push_clip(x * k, y * k, w * k, h * k, radius.by(k)));
        let radius = radius.fit(w, h);
        let (px0, py0, px1, py1) = self.clip_bounds();
        let nx0 = x.max(px0).clamp(px0, px1);
        let ny0 = y.max(py0).clamp(py0, py1);
        let nx1 = (x + w).min(px1).clamp(nx0, px1);
        let ny1 = (y + h).min(py1).clamp(ny0, py1);
        self.clip_rects.push((nx0, ny0, nx1, ny1));

        let parent = self.round();
        let empty = nx1 <= nx0 || ny1 <= ny0;
        let mask = if radius.flat() || empty {
            parent
        } else {
            round_rect_path(x, y, w, h, radius).and_then(|p| {
                let mut m = Mask::new(self.width(), self.height())?;
                m.fill_path(&p, FillRule::Winding, true, Transform::identity());
                if let Some(up) = parent {
                    for (a, b) in m.data_mut().iter_mut().zip(up.data()) {
                        *a = div255(*a as u32 * *b as u32) as u8;
                    }
                }
                Some(Rc::new(m))
            })
        };
        self.masks.push(mask);
        self.full.push(None);
    }

    pub fn pop_clip(&mut self) {
        if self.clip_rects.len() > 1 {
            self.clip_rects.pop();
            self.masks.pop();
            self.full.pop();
        }
    }

    fn round(&self) -> Option<Rc<Mask>> {
        self.masks.last().cloned().flatten()
    }

    /// Recorte actual en píxeles enteros: los que tienen el centro dentro.
    fn pixels(&self) -> (i32, i32, i32, i32) {
        let c = self.clip_bounds();
        let edge = |v: f32| (v - 0.5).ceil() as i32;
        (edge(c.0), edge(c.1), edge(c.2), edge(c.3))
    }

    /// Máscara para dibujar un trazado que ocupa `b`. Si cabe entero en el
    /// recorte basta con la de las esquinas, que casi nunca hay.
    fn mask_for(&mut self, b: Rect) -> Option<Rc<Mask>> {
        let c = self.clip_bounds();
        if b.left() >= c.0 - 0.01 && b.top() >= c.1 - 0.01 && b.right() <= c.2 + 0.01 && b.bottom() <= c.3 + 0.01 || self.full.is_empty() {
            return self.round();
        }
        if let Some(Some(m)) = self.full.last() {
            return Some(m.clone());
        }
        let (x0, y0, x1, y1) = self.pixels();
        let (w, h) = (self.width() as usize, self.height() as usize);
        let (x0, y0, x1, y1) = (x0.max(0) as usize, y0.max(0) as usize, (x1.max(0) as usize).min(w), (y1.max(0) as usize).min(h));
        let mut data = vec![0u8; w * h];
        let round = self.round();
        for y in y0..y1 {
            if x1 <= x0 { break }
            let row = y * w + x0..y * w + x1;
            match &round {
                Some(m) => data[row.clone()].copy_from_slice(&m.data()[row]),
                None => data[row].fill(255),
            }
        }
        let m = Mask::from_vec(data, IntSize::from_wh(w as u32, h as u32)?).map(Rc::new);
        *self.full.last_mut()? = m.clone();
        m
    }

    fn fill(&mut self, path: &Path, argb: u32, rule: FillRule) {
        if self.off { return }
        let mask = self.mask_for(path.bounds());
        self.pixmap.fill_path(path, &paint(argb), rule, Transform::identity(), mask.as_deref());
    }

    /// Mezcla un color en una fila; `cover` da de 0 a 255 en cada columna.
    fn row(&mut self, y: i32, x0: i32, x1: i32, argb: u32, round: Option<&Mask>, cover: impl Fn(i32) -> u32) {
        let w = self.width() as usize;
        let from = y as usize * w;
        let alpha = argb >> 24;
        let line = &mut self.pixmap.data_mut()[(from + x0 as usize) * 4..(from + x1 as usize) * 4];
        for (i, px) in line.chunks_exact_mut(4).enumerate() {
            let mut a = div255(alpha * cover(x0 + i as i32));
            if let Some(m) = round { a = div255(a * m.data()[from + x0 as usize + i] as u32) }
            blend(px, argb, a);
        }
    }

    /// Rectángulo de un color, con los bordes suavizados si caen entre píxeles.
    fn plain_rect(&mut self, x: f32, y: f32, w: f32, h: f32, argb: u32) {
        if self.off { return }
        let c = self.pixels();
        let (r, b) = (x + w, y + h);
        let (x0, x1) = ((x.floor() as i32).max(c.0), (r.ceil() as i32).min(c.2));
        let (y0, y1) = ((y.floor() as i32).max(c.1), (b.ceil() as i32).min(c.3));
        if x0 >= x1 || y0 >= y1 { return }
        let round = self.round();
        let part = |p: i32, a: f32, b: f32| (((b.min(p as f32 + 1.0) - a.max(p as f32)).clamp(0.0, 1.0)) * 255.0 + 0.5) as u32;
        // Columnas llenas del todo: entre la primera y la última.
        let (full0, full1) = ((x.ceil() as i32).max(x0), (r.floor() as i32).min(x1));
        let solid = argb >> 24 == 255 && round.is_none();
        let color = [(argb >> 16) as u8, (argb >> 8) as u8, argb as u8, 255];
        for row in y0..y1 {
            let v = part(row, y, b);
            if v == 0 { continue }
            if full0 >= full1 {
                self.row(row, x0, x1, argb, round.as_deref(), |p| div255(v * part(p, x, r)));
                continue;
            }
            if x0 < full0 { self.row(row, x0, full0, argb, round.as_deref(), |p| div255(v * part(p, x, r))) }
            if solid && v == 255 {
                let from = row as usize * self.width() as usize;
                for px in self.pixmap.data_mut()[(from + full0 as usize) * 4..(from + full1 as usize) * 4].chunks_exact_mut(4) { px.copy_from_slice(&color) }
            } else {
                self.row(row, full0, full1, argb, round.as_deref(), |_| v);
            }
            if full1 < x1 { self.row(row, full1, x1, argb, round.as_deref(), |p| div255(v * part(p, x, r))) }
        }
    }

    pub fn fill_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, argb: u32) {
        sized!(self, k, self.fill_round_rect(x * k, y * k, w * k, h * k, radius * k, argb));
        if alpha_of(argb) == 0 || w <= 0.0 || h <= 0.0 || !self.intersects(x, y, w, h) {
            return;
        }
        if radius < 0.5 {
            self.plain_rect(x, y, w, h, argb);
        } else if let Some(path) = round_rect_path(x, y, w, h, radius) {
            self.fill(&path, argb, FillRule::Winding);
        }
    }

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, argb: u32) {
        self.fill_round_rect(x, y, w, h, 0.0, argb);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_box_frame(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, bg: u32, bws: [f32; 4], border_color: u32, skip_bg: bool) {
        self.draw_frame(x, y, w, h, radius, if skip_bg { 0 } else { bg }, bws, [border_color; 4], [1; 4])
    }

    /// Fondo y bordes, sin costuras. Cada lado, con su ancho, su color y su forma:
    /// 1 seguido, 2 rayas, 3 puntos y 4 doble.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_frame(&mut self, x: f32, y: f32, w: f32, h: f32, round: impl Into<Round>, bg: u32, bws: [f32; 4], mut tones: [u32; 4], mut forms: [u8; 4]) {
        let round = round.into();
        sized!(self, k, self.draw_frame(x * k, y * k, w * k, h * k, round.by(k), bg, bws.map(|v| v * k), tones, forms));
        if w <= 0.0 || h <= 0.0 || !self.intersects(x, y, w, h) { return }
        let round = round.fit(w, h);
        let mut e = [bws[0].clamp(0.0, h), bws[1].clamp(0.0, w), bws[2].clamp(0.0, h), bws[3].clamp(0.0, w)];
        for i in 0..4 { if forms[i] == 0 { e[i] = 0.0 } }
        // Un lado que no mide nada no tiene color que decir.
        let Some(first) = (0..4).find(|i| e[*i] > 0.0) else { return self.fill_round(x, y, w, h, round, bg) };
        for i in 0..4 { if e[i] <= 0.0 { (tones[i], forms[i]) = (tones[first], forms[first]) } }
        let same = tones.iter().all(|t| *t == tones[0]) && forms.iter().all(|f| *f == forms[0]);
        // Bajo un borde opaco el fondo no se ve: se queda a la mitad, para que
        // no asome por fuera al suavizar las esquinas.
        let k = if same && forms[0] == 1 && alpha_of(tones[0]) == 255 { e.map(|v| v * 0.5) } else { [0.0; 4] };
        self.fill_round(x + k[3], y + k[0], w - k[1] - k[3], h - k[0] - k[2], round.less(k), bg);
        let ring = |from: [f32; 4], to: [f32; 4]| {
            let mut p = PathBuilder::new();
            let at = |v: [f32; 4]| round_rect_path(x + v[3], y + v[0], w - v[1] - v[3], h - v[0] - v[2], round.less(v));
            if let Some(o) = at(from) { p.push_path(&o) }
            if let Some(i) = at(to) { p.push_path(&i) }
            p.finish()
        };
        if same && matches!(forms[0], 1 | 4) {
            if alpha_of(tones[0]) == 0 { return }
            let third = e.map(|v| v / 3.0);
            let parts = if forms[0] == 4 && e.iter().any(|v| *v >= 3.0) { vec![([0.0; 4], third), (third.map(|v| v * 2.0), e)] } else { vec![([0.0; 4], e)] };
            for (a, b) in parts { if let Some(p) = ring(a, b) { self.fill(&p, tones[0], FillRule::EvenOdd) } }
            return;
        }
        let even = e.iter().all(|v| (*v - e[0]).abs() < 0.01);
        if same && even && !round.flat() {
            let m = [e[0] / 2.0; 4];
            if let Some(p) = round_rect_path(x + m[0], y + m[0], w - e[0], h - e[0], round.less(m)) { self.dashes(&p, e[0], tones[0], forms[0], None) }
            return;
        }
        // Lados distintos: cada uno en su trozo, partidos por las esquinas.
        let inner = (x + e[3], y + e[0], x + w - e[1], y + h - e[2]);
        if !round.flat() { self.push_clip(x, y, w, h, round) }
        for i in 0..4 {
            if e[i] <= 0.0 || alpha_of(tones[i]) == 0 { continue }
            if matches!(forms[i], 2 | 3) {
                let m = e[i] / 2.0;
                let (a, b) = match i { 0 => ((x, y + m), (x + w, y + m)), 1 => ((x + w - m, y), (x + w - m, y + h)), 2 => ((x, y + h - m), (x + w, y + h - m)), _ => ((x + m, y), (x + m, y + h)) };
                let mut p = PathBuilder::new();
                p.move_to(a.0, a.1);
                p.line_to(b.0, b.1);
                if let Some(p) = p.finish() { self.dashes(&p, e[i], tones[i], forms[i], Some((b.0 - a.0) + (b.1 - a.1))) }
                continue;
            }
            let (l, t, r, b) = inner;
            let corners = match i { 0 => [(x, y), (x + w, y), (r, t), (l, t)], 1 => [(x + w, y), (x + w, y + h), (r, b), (r, t)], 2 => [(x + w, y + h), (x, y + h), (l, b), (r, b)], _ => [(x, y + h), (x, y), (l, t), (l, b)] };
            let mut p = PathBuilder::new();
            p.move_to(corners[0].0, corners[0].1);
            for c in &corners[1..] { p.line_to(c.0, c.1) }
            p.close();
            if let Some(p) = p.finish() { self.fill(&p, tones[i], FillRule::Winding) }
        }
        if !round.flat() { self.pop_clip() }
    }

    fn fill_round(&mut self, x: f32, y: f32, w: f32, h: f32, round: Round, argb: u32) {
        if alpha_of(argb) == 0 || w <= 0.0 || h <= 0.0 || !self.intersects(x, y, w, h) { return }
        if round.flat() { self.plain_rect(x, y, w, h, argb) } else if let Some(p) = round_rect_path(x, y, w, h, round) { self.fill(&p, argb, FillRule::Winding) }
    }

    /// Un borde a rayas (2) o a puntos (3). Con `len`, encajan de punta a punta.
    fn dashes(&mut self, path: &Path, wide: f32, argb: u32, form: u8, len: Option<f32>) {
        if self.off { return }
        let (on, step) = if form == 3 { if wide < 2.0 { (wide, wide * 2.0) } else { (0.01, wide * 2.0) } } else { (wide * 2.0, wide * 2.0 + (wide * 1.5).max(2.0)) };
        let step = len.filter(|l| *l > on + step).map_or(step, |l| { let l = l - if on < 0.1 { wide } else { on }; l / (l / step).round().max(1.0) });
        let from = if on < 0.1 && len.is_some() { -wide / 2.0 } else { 0.0 };
        let round = on < 0.1;
        let stroke = tiny_skia::Stroke { width: wide, line_cap: if round { tiny_skia::LineCap::Round } else { tiny_skia::LineCap::Butt }, dash: tiny_skia::StrokeDash::new(vec![on, (step - on).max(0.1)], from), ..Default::default() };
        let mask = self.mask_for(path.bounds().outset(wide, wide).unwrap_or(path.bounds()));
        self.pixmap.stroke_path(path, &paint(argb), &stroke, Transform::identity(), mask.as_deref());
    }

    /// Un rectángulo pintado con un degradado.
    pub fn fill_shader(&mut self, (x, y, w, h): (f32, f32, f32, f32), mut shader: tiny_skia::Shader) {
        sized!(self, k, { shader.transform(Transform::from_scale(k, k)); self.fill_shader((x * k, y * k, w * k, h * k), shader) });
        if self.off { return }
        let c = self.clip_bounds();
        let Some(r) = Rect::from_ltrb(x.max(c.0), y.max(c.1), (x + w).min(c.2), (y + h).min(c.3)) else { return };
        let mask = self.mask_for(r);
        self.pixmap.fill_rect(r, &Paint { shader, anti_alias: true, ..Default::default() }, Transform::identity(), mask.as_deref());
    }

    fn part(&self, (x, y, w, h): (f32, f32, f32, f32)) -> (usize, usize, usize, usize) {
        let (l, t) = (x.floor().max(0.0) as usize, y.floor().max(0.0) as usize);
        (l.min(self.width() as usize), t.min(self.height() as usize), ((x + w).ceil().max(0.0) as usize).min(self.width() as usize), ((y + h).ceil().max(0.0) as usize).min(self.height() as usize))
    }
    /// Deja solo lo que tapa otro lienzo, dentro de un trozo.
    pub fn keep(&mut self, sheet: &Canvas, at: (f32, f32, f32, f32)) {
        sized!(self, k, self.keep(sheet, (at.0 * k, at.1 * k, at.2 * k, at.3 * k)));
        let (l, t, r, b) = self.part(at);
        let wide = self.width() as usize;
        let d = self.pixmap.data_mut();
        for y in t..b { for i in (y * wide + l)..(y * wide + r.max(l)) {
            let a = sheet.pixmap.data()[i * 4 + 3] as u32;
            if a < 255 { for v in &mut d[i * 4..i * 4 + 4] { *v = div255(*v as u32 * a) as u8 } }
        } }
    }
    /// Pone encima un trozo de otro lienzo, más o menos transparente.
    pub fn fade_part(&mut self, top: &Canvas, alpha: f32, at: (f32, f32, f32, f32)) {
        sized!(self, k, self.fade_part(top, alpha, (at.0 * k, at.1 * k, at.2 * k, at.3 * k)));
        let k = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
        let (l, t, r, b) = self.part(at);
        let wide = self.width() as usize;
        let d = self.pixmap.data_mut();
        for y in t..b { for i in (y * wide + l)..(y * wide + r.max(l)) {
            let s = &top.pixmap.data()[i * 4..i * 4 + 4];
            if s[3] == 0 { continue }
            let rest = 255 - div255(s[3] as u32 * k);
            for c in 0..4 { d[i * 4 + c] = (div255(s[c] as u32 * k) + div255(d[i * 4 + c] as u32 * rest)).min(255) as u8 }
        } }
    }

    /// Pone encima un lienzo girado y escalado alrededor de un punto.
    /// `from` es el punto de la página donde empieza ese lienzo.
    #[allow(clippy::too_many_arguments)]
    pub fn turn(&mut self, top: &Canvas, from: (f32, f32), alpha: f32, degrees: f32, scale: (f32, f32), (x, y): (f32, f32), at: (f32, f32, f32, f32)) {
        sized!(self, k, self.turn(top, (from.0 * k, from.1 * k), alpha, degrees, scale, (x * k, y * k), (at.0 * k, at.1 * k, at.2 * k, at.3 * k)));
        if scale.0 == 0.0 || scale.1 == 0.0 { return }
        let t = Transform::from_translate(x, y).pre_concat(Transform::from_rotate(degrees)).pre_concat(Transform::from_scale(scale.0, scale.1)).pre_concat(Transform::from_translate(-x, -y)).pre_concat(Transform::from_translate(from.0, from.1));
        let (l, u) = (at.0.max(0.0).floor(), at.1.max(0.0).floor());
        let (r, d) = ((at.0 + at.2).min(self.width() as f32).ceil(), (at.1 + at.3).min(self.height() as f32).ceil());
        let Some(all) = Rect::from_ltrb(l, u, r, d) else { return };
        let mask = self.mask_for(all);
        let paint = tiny_skia::Paint { shader: tiny_skia::Pattern::new(top.pixmap.as_ref(), tiny_skia::SpreadMode::Pad, tiny_skia::FilterQuality::Bilinear, alpha.clamp(0.0, 1.0), t), anti_alias: false, ..Default::default() };
        self.pixmap.fill_rect(all, &paint, Transform::identity(), mask.as_deref());
    }

    /// Sombra por dentro: lo que queda entre la caja y otra más pequeña, movida.
    /// Borrosa, en varias capas.
    pub fn draw_inner_shadow(&mut self, (x, y, w, h): (f32, f32, f32, f32), round: Round, (dx, dy, blur, grow, color): (f32, f32, f32, f32, u32)) {
        sized!(self, k, self.draw_inner_shadow((x * k, y * k, w * k, h * k), round.by(k), (dx * k, dy * k, blur * k, grow * k, color)));
        if w <= 0.0 || h <= 0.0 || !self.intersects(x, y, w, h) { return }
        let steps = if blur < 0.5 { 1 } else { (blur.ceil() as usize).clamp(2, 16) };
        let each = 1.0 - (1.0 - (alpha_of(color) as f32 / 255.0).min(0.999)).powf(1.0 / steps as f32);
        let tone = color & 0xff_ffff | ((each * 255.0).round() as u32) << 24;
        self.push_clip(x, y, w, h, round);
        for i in 0..steps {
            let k = grow + if steps == 1 { 0.0 } else { blur * ((i as f32 + 0.5) / steps as f32 - 0.5) };
            let (l, t, r, b) = (x + dx + k, y + dy + k, x + dx + w - k, y + dy + h - k);
            let mut p = PathBuilder::new();
            let far = dx.abs().max(dy.abs()) + blur + grow.abs() + 2.0;
            if let Some(r) = Rect::from_ltrb(x - far, y - far, x + w + far, y + h + far) { p.push_rect(r) }
            if r > l && b > t { if let Some(i) = round_rect_path(l, t, r - l, b - t, round.less([k.max(0.0); 4])) { p.push_path(&i) } }
            if let Some(p) = p.finish() { self.fill(&p, tone, FillRule::EvenOdd) }
        }
        self.pop_clip();
    }

    /// Sombra de una caja: dx, dy, borroso, lo que crece y color. Debajo de la
    /// caja no se pinta, por si es transparente.
    pub fn draw_shadow(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, (dx, dy, blur, grow, color): (f32, f32, f32, f32, u32)) {
        sized!(self, k, self.draw_shadow(x * k, y * k, w * k, h * k, radius * k, (dx * k, dy * k, blur * k, grow * k, color)));
        if self.off { return }
        let full = alpha_of(color) as f32;
        let (l, t, r, b) = (x + dx - grow, y + dy - grow, x + dx + w + grow, y + dy + h + grow);
        let out = blur + 1.0;
        if full == 0.0 || r <= l || b <= t || !self.intersects(l - out, t - out, r - l + 2.0 * out, b - t + 2.0 * out) { return }
        // Lejos del borde, `d`: una campana de la mitad de ancho que el borroso.
        let soft = |d: f32| if blur < 0.5 { (0.5 - d).clamp(0.0, 1.0) } else { 1.0 / (1.0 + (1.702 * d / (blur / 2.0)).exp()) };
        let table: Vec<u32> = (0..=(out as usize * 2 + 2) * 8).map(|i| (soft(i as f32 / 8.0 - out - 1.0) * full + 0.5) as u32).collect();
        let look = |d: f32| if d < -out { full as u32 } else { table.get(((d + out + 1.0) * 8.0) as usize).copied().unwrap_or(0) };
        let far = |px: f32, py: f32, (l, t, r, b): (f32, f32, f32, f32), rad: f32| {
            let (qx, qy) = ((l + rad - px).max(px - (r - rad)), (t + rad - py).max(py - (b - rad)));
            qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad
        };
        let own = radius.min(w * 0.5).min(h * 0.5).max(0.0);
        let rad = if own > 0.0 { (own + grow).max(0.0) } else { 0.0 }.min((r - l) * 0.5).min((b - t) * 0.5);
        let round = self.round();
        let c = self.pixels();
        let (x0, x1) = (((l - out).floor() as i32).max(c.0), ((r + out).ceil() as i32).min(c.2));
        let (y0, y1) = (((t - out).floor() as i32).max(c.1), ((b + out).ceil() as i32).min(c.3));
        let color = color | 0xff00_0000;
        for row in y0..y1 {
            let py = row as f32 + 0.5;
            let at = |p: i32| { let px = p as f32 + 0.5; let cover = (0.5 + far(px, py, (x, y, x + w, y + h), own)).clamp(0.0, 1.0); if cover <= 0.0 { 0 } else { (look(far(px, py, (l, t, r, b), rad)) as f32 * cover) as u32 } };
            // De la parte recta de la caja no se ve nada: se salta.
            let inside = py > y + own + 1.0 && py < y + h - own - 1.0;
            let (a, z) = if inside { ((x.ceil() as i32 + 1).clamp(x0, x1.max(x0)), ((x + w).floor() as i32 - 1).clamp(x0, x1.max(x0))) } else { (x1, x1) };
            self.row(row, x0, a.max(x0), color, round.as_deref(), at);
            if z > a { self.row(row, z, x1, color, round.as_deref(), at) } else if inside { self.row(row, a.max(x0), x1, color, round.as_deref(), at) }
        }
    }


    #[allow(clippy::too_many_arguments)]
    pub fn draw_image(
        &mut self,
        cache: &mut HashMap<String, Pixmap>,
        images: &HashMap<String, image::RgbaImage>,
        key: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: impl Into<Round>,
    ) -> bool {
        let radius = radius.into();
        sized!(self, k, self.draw_image(cache, images, key, x * k, y * k, w * k, h * k, radius.by(k)));
        if w < 1.0 || h < 1.0 || !self.intersects(x, y, w, h) {
            return false;
        }
        // Se guarda ya con la medida en que se ve: escalar cuesta mucho más
        // que copiar, y al reducir promedia en vez de saltarse puntos.
        let (tw, th) = (w.round().max(1.0) as u32, h.round().max(1.0) as u32);
        if tw as u64 * th as u64 > 16_000_000 { return false }
        let name = format!("{tw}x{th} {key}");
        if !cache.contains_key(&name) {
            let Some(img) = images.get(key).filter(|i| i.width() > 0 && i.height() > 0) else { return false };
            let drawn = if (img.width(), img.height()) == (tw, th) { None } else { crate::android::redraw(img, tw, th) };
            let pm = if drawn.is_some() { drawn } else if (img.width(), img.height()) == (tw, th) { to_premultiplied_pixmap(img) } else {
                to_premultiplied_pixmap(&image::imageops::resize(img, tw, th, image::imageops::FilterType::Triangle))
            };
            let Some(pm) = pm else { return false };
            if cache.len() >= 600 { cache.clear() }
            cache.insert(name.clone(), pm);
        }
        let Some(pm) = cache.get(&name) else { return false };
        if !radius.flat() { self.push_clip(x, y, w, h, radius) }
        self.copy(pm, x.round() as i32, y.round() as i32);
        if !radius.flat() { self.pop_clip() }
        true
    }

    /// Pone una imagen sin escalar, respetando el recorte.
    fn copy(&mut self, src: &Pixmap, dx: i32, dy: i32) {
        if self.off { return }
        let c = self.pixels();
        let (x0, x1) = (dx.max(c.0), (dx + src.width() as i32).min(c.2));
        let (y0, y1) = (dy.max(c.1), (dy + src.height() as i32).min(c.3));
        if x0 >= x1 || y0 >= y1 { return }
        let round = self.round();
        let (w, sw) = (self.width() as usize, src.width() as usize);
        for y in y0..y1 {
            let (to, from) = (y as usize * w + x0 as usize, (y - dy) as usize * sw + (x0 - dx) as usize);
            let n = (x1 - x0) as usize;
            let line = &src.data()[from * 4..(from + n) * 4];
            let dst = &mut self.pixmap.data_mut()[to * 4..(to + n) * 4];
            let mask = round.as_ref().map(|m| &m.data()[to..to + n]);
            for i in 0..n {
                let (s, d) = (&line[i * 4..i * 4 + 4], &mut dst[i * 4..i * 4 + 4]);
                let m = mask.map_or(255, |m| m[i] as u32);
                let a = div255(s[3] as u32 * m);
                if a == 255 { d.copy_from_slice(s) } else if a > 0 {
                    for k in 0..4 { d[k] = (div255(s[k] as u32 * m) + div255(d[k] as u32 * (255 - a))).min(255) as u8 }
                }
            }
        }
    }

    /// Las formas de un dibujo, con sus recortes. Lo recortado se pinta entero
    /// aparte y se recorta al final, de una vez: así el borde queda suave.
    pub fn draw_shapes(&mut self, shapes: &[(u32, Vec<Vec<(f32, f32)>>)], scale: f32, tx: f32, ty: f32) {
        sized!(self, k, self.draw_shapes(shapes, scale * k, tx * k, ty * k));
        let mut i = 0;
        while i < shapes.len() {
            let (color, group) = &shapes[i];
            i += 1;
            if *color != crate::web::CLIP { if *color != crate::web::UNCLIP { self.fill_svg_group(group, scale, tx, ty, *color) } continue }
            // Hasta donde se cierra este recorte.
            let from = i;
            let mut deep = 1;
            while i < shapes.len() && deep > 0 { match shapes[i].0 { crate::web::CLIP => deep += 1, crate::web::UNCLIP => deep -= 1, _ => {} } i += 1 }
            let Some(path) = shape_of(group, scale, tx, ty) else { continue };
            let (c, b) = (self.clip_bounds(), path.bounds());
            let (l, t) = (b.left().max(c.0).floor(), b.top().max(c.1).floor());
            let (w, h) = (b.right().min(c.2).ceil() - l, b.bottom().min(c.3).ceil() - t);
            if w < 1.0 || h < 1.0 { continue }
            let mut part = Canvas::blank(w as u32, h as u32);
            part.draw_shapes(&shapes[from..i], scale, tx - l, ty - t);
            let Some(mut m) = Mask::new(w as u32, h as u32) else { continue };
            m.fill_path(&path, FillRule::EvenOdd, true, Transform::from_translate(-l, -t));
            for (p, a) in part.pixmap.data_mut().chunks_exact_mut(4).zip(m.data()) { if *a < 255 { for v in p { *v = div255(*v as u32 * *a as u32) as u8 } } }
            self.copy(&part.pixmap, l as i32, t as i32);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_svg_group(
        &mut self,
        polygons: &[Vec<(f32, f32)>],
        scale: f32,
        tx: f32,
        ty: f32,
        color_argb: u32,
    ) {
        sized!(self, k, self.fill_svg_group(polygons, scale * k, tx * k, ty * k, color_argb));
        if alpha_of(color_argb) == 0 || !scale.is_finite() {
            return;
        }
        if let Some(path) = shape_of(polygons, scale, tx, ty) {
            self.fill(&path, color_argb, FillRule::EvenOdd);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_text(
        &mut self,
        fonts: &FontBook,
        key: FontKey,
        argb: u32,
        text: &str,
        x: f32,
        line_top: f32,
        line_height: f32,
    ) -> f32 {
        sized!(self, k, self.draw_text(fonts, key.grown(k), argb, text, x * k, line_top * k, line_height * k) / k);
        if alpha_of(argb) == 0 || text.is_empty() {
            return line_top + line_height * 0.5;
        }
        // Lo que queda arriba o abajo se descarta sin medirlo.
        if !self.intersects(f32::MIN / 4.0, line_top - line_height, f32::MAX / 2.0, line_height * 3.0) {
            return line_top + line_height * 0.5;
        }
        if !self.intersects(x, line_top, fonts.measure(key, text).max(1.0), line_height.max(1.0)) {
            return line_top + line_height * 0.5;
        }
        if self.off { return line_top + line_height * 0.5 }
        let (clip, round) = (self.pixels(), self.round());
        let (baseline, big) = fonts.draw(&mut self.pixmap, key, argb, text, x, line_top, line_height, clip, round.as_deref());
        for path in big { self.fill(&path, argb, FillRule::Winding) }
        baseline
    }

    /// Round-capped, round-joined vector stroke in window coordinates.
    pub fn stroke_path(&mut self, path: &Path, argb: u32, width: f32) {
        sized!(self, k, if let Some(p) = path.clone().transform(Transform::from_scale(k, k)) { self.stroke_path(&p, argb, width * k) });
        if alpha_of(argb) == 0 || width <= 0.0 || !width.is_finite() {
            return;
        }
        if self.off { return }
        let mut p = paint(argb);
        p.anti_alias = true;
        let stroke = tiny_skia::Stroke {
            width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..tiny_skia::Stroke::default()
        };
        let mask = path.bounds().outset(width, width).and_then(|b| self.mask_for(b));
        self.pixmap.stroke_path(path, &p, &stroke, Transform::identity(), mask.as_deref());
    }

    /// Blits another canvas (pixel-aligned) respecting this canvas's clip stack.
    pub fn blit(&mut self, src: &Canvas, dx: i32, dy: i32) {
        sized!(self, k, self.blit(src, (dx as f32 * k).round() as i32, (dy as f32 * k).round() as i32));
        self.copy(&src.pixmap, dx, dy);
    }

    /// Copia entera de otro lienzo igual de grande, sin reservar memoria.
    pub fn take_from(&mut self, src: &Canvas) {
        self.pixmap.data_mut().copy_from_slice(src.pixmap.data());
    }

    /// Opaque `0xFFRRGGBB` framebuffer ready for any native window backend.
    pub fn to_framebuffer(&self) -> Vec<u32> {
        // El fondo siempre es opaco, así que basta con cambiar el orden.
        self.pixmap.data().chunks_exact(4).map(|p| u32::from_le_bytes([p[2], p[1], p[0], 255])).collect()
    }

    pub fn save_png(&self, path: &FsPath) -> Result<(), String> {
        let mut buf = Vec::with_capacity((self.pixmap.width() * self.pixmap.height() * 4) as usize);
        for px in self.pixmap.pixels() {
            let a = px.alpha();
            if a == 255 || a == 0 {
                buf.extend_from_slice(&[px.red(), px.green(), px.blue(), a]);
            } else {
                let af = a as u32;
                buf.extend_from_slice(&[
                    (px.red() as u32 * 255 / af).min(255) as u8,
                    (px.green() as u32 * 255 / af).min(255) as u8,
                    (px.blue() as u32 * 255 / af).min(255) as u8,
                    a,
                ]);
            }
        }
        image::save_buffer_with_format(
            path,
            &buf,
            self.pixmap.width(),
            self.pixmap.height(),
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|e| format!("no se pudo guardar {}: {e}", path.display()))
    }
}

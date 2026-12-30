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

pub fn round_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.clamp(0.0, w * 0.5).min(h * 0.5);
    if r < 0.5 {
        let rect = Rect::from_xywh(x, y, w, h)?;
        return Some(PathBuilder::from_rect(rect));
    }
    const K: f32 = 0.552_284_8;
    let k = r * K;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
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

pub struct Canvas {
    pub pixmap: Pixmap,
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
        let mut pixmap = Pixmap::new(w, h).expect("valid viewport dimensions");
        pixmap.fill(Color::from_rgba8(
            ((background_argb >> 16) & 0xff) as u8,
            ((background_argb >> 8) & 0xff) as u8,
            (background_argb & 0xff) as u8,
            0xff,
        ));
        Self {
            pixmap,
            clip_rects: vec![(0.0, 0.0, w as f32, h as f32)],
            masks: Vec::new(),
            full: Vec::new(),
        }
    }

    /// Color de la esquina de abajo a la derecha.
    pub fn corner(&self) -> u32 {
        let d = self.pixmap.data();
        let p = &d[d.len() - 4..];
        u32::from_le_bytes([p[2], p[1], p[0], 255])
    }

    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    /// Lienzo sin nada, para dibujar algo suelto.
    pub fn blank(w: u32, h: u32) -> Canvas { let mut c = Canvas::new(w, h, 0); c.pixmap.data_mut().fill(0); c }
    /// Lienzo transparente del mismo tamaño y con los mismos recortes.
    pub fn clear_twin(&self) -> Canvas {
        let pixmap = Pixmap::new(self.pixmap.width(), self.pixmap.height()).expect("medida válida");
        Canvas { pixmap, clip_rects: self.clip_rects.clone(), masks: self.masks.clone(), full: self.full.clone() }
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
        *self.clip_rects.last().unwrap()
    }

    pub fn intersects(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        if w <= 0.0 || h <= 0.0 {
            return false;
        }
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        x + w > cx0 && y + h > cy0 && x < cx1 && y < cy1
    }

    pub fn push_clip(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        let (px0, py0, px1, py1) = self.clip_bounds();
        let nx0 = x.max(px0).clamp(px0, px1);
        let ny0 = y.max(py0).clamp(py0, py1);
        let nx1 = (x + w).min(px1).clamp(nx0, px1);
        let ny1 = (y + h).min(py1).clamp(ny0, py1);
        self.clip_rects.push((nx0, ny0, nx1, ny1));

        let parent = self.round();
        let empty = nx1 <= nx0 || ny1 <= ny0;
        let mask = if radius < 0.5 || empty {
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

    fn side_trapezoids(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        [t, r, b, l]: [f32; 4],
        color: u32,
    ) {
        let mut pb = PathBuilder::new();
        if t > 0.0 {
            pb.move_to(x, y);
            pb.line_to(x + w, y);
            pb.line_to(x + w - r, y + t);
            pb.line_to(x + l, y + t);
            pb.close();
        }
        if r > 0.0 {
            pb.move_to(x + w, y);
            pb.line_to(x + w, y + h);
            pb.line_to(x + w - r, y + h - b);
            pb.line_to(x + w - r, y + t);
            pb.close();
        }
        if b > 0.0 {
            pb.move_to(x, y + h);
            pb.line_to(x + l, y + h - b);
            pb.line_to(x + w - r, y + h - b);
            pb.line_to(x + w, y + h);
            pb.close();
        }
        if l > 0.0 {
            pb.move_to(x, y);
            pb.line_to(x + l, y + t);
            pb.line_to(x + l, y + h - b);
            pb.line_to(x, y + h);
            pb.close();
        }
        if let Some(path) = pb.finish() {
            self.fill(&path, color, FillRule::Winding);
        }
    }

    /// Background + border in one pass without seams or double compositing.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_box_frame(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        bg: u32,
        bws: [f32; 4],
        border_color: u32,
        skip_bg: bool,
    ) {
        if w <= 0.0 || h <= 0.0 || !self.intersects(x, y, w, h) {
            return;
        }
        let [t, r, b, l] = [
            bws[0].max(0.0).min(h),
            bws[1].max(0.0).min(w),
            bws[2].max(0.0).min(h),
            bws[3].max(0.0).min(w),
        ];
        let has_border =
            alpha_of(border_color) != 0 && (t > 0.0 || r > 0.0 || b > 0.0 || l > 0.0);
        let uniform = (t - r).abs() < 0.01 && (t - b).abs() < 0.01 && (t - l).abs() < 0.01;

        if !has_border {
            if !skip_bg && alpha_of(bg) > 0 {
                self.fill_round_rect(x, y, w, h, radius, bg);
            }
            return;
        }

        if !skip_bg && alpha_of(bg) > 0 {
            // Bajo un borde opaco el fondo no se ve: se queda a la mitad, para
            // que no asome por fuera al suavizar las esquinas.
            let k = if uniform && alpha_of(border_color) == 255 { t * 0.5 } else { 0.0 };
            self.fill_round_rect(x + k, y + k, w - 2.0 * k, h - 2.0 * k, (radius - k).max(0.0), bg);
        }
        if uniform {
            let iw = w - 2.0 * t;
            let ih = h - 2.0 * t;
            let mut full = PathBuilder::new();
            if let Some(op) = round_rect_path(x, y, w, h, radius) {
                full.push_path(&op);
            }
            if iw > 0.0 && ih > 0.0 {
                if let Some(ip) = round_rect_path(x + t, y + t, iw, ih, (radius - t).max(0.0)) {
                    full.push_path(&ip);
                }
            }
            if let Some(ring) = full.finish() {
                self.fill(&ring, border_color, FillRule::EvenOdd);
            }
        } else {
            self.side_trapezoids(x, y, w, h, [t, r, b, l], border_color);
        }
    }

    /// Pone encima un lienzo girado y escalado alrededor de un punto.
    pub fn turn(&mut self, top: &Canvas, alpha: f32, degrees: f32, scale: (f32, f32), (x, y): (f32, f32), at: (f32, f32, f32, f32)) {
        if scale.0 == 0.0 || scale.1 == 0.0 { return }
        let t = Transform::from_translate(x, y).pre_concat(Transform::from_rotate(degrees)).pre_concat(Transform::from_scale(scale.0, scale.1)).pre_concat(Transform::from_translate(-x, -y));
        let (l, u) = (at.0.max(0.0).floor(), at.1.max(0.0).floor());
        let (r, d) = ((at.0 + at.2).min(self.width() as f32).ceil(), (at.1 + at.3).min(self.height() as f32).ceil());
        let Some(all) = Rect::from_ltrb(l, u, r, d) else { return };
        let mask = self.mask_for(all);
        let paint = tiny_skia::Paint { shader: tiny_skia::Pattern::new(top.pixmap.as_ref(), tiny_skia::SpreadMode::Pad, tiny_skia::FilterQuality::Bilinear, alpha.clamp(0.0, 1.0), t), anti_alias: false, ..Default::default() };
        self.pixmap.fill_rect(all, &paint, Transform::identity(), mask.as_deref());
    }

    /// Sombra de una caja: dx, dy, borroso, lo que crece y color. Debajo de la
    /// caja no se pinta, por si es transparente.
    pub fn draw_shadow(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, (dx, dy, blur, grow, color): (f32, f32, f32, f32, u32)) {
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
            let at = |p: i32| { let px = p as f32 + 0.5; if far(px, py, (x, y, x + w, y + h), own) < -0.5 { 0 } else { look(far(px, py, (l, t, r, b), rad)) } };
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
        radius: f32,
    ) -> bool {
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
            let pm = if (img.width(), img.height()) == (tw, th) { to_premultiplied_pixmap(img) } else {
                to_premultiplied_pixmap(&image::imageops::resize(img, tw, th, image::imageops::FilterType::Triangle))
            };
            let Some(pm) = pm else { return false };
            if cache.len() >= 600 { cache.clear() }
            cache.insert(name.clone(), pm);
        }
        let Some(pm) = cache.get(&name) else { return false };
        if radius >= 0.5 { self.push_clip(x, y, w, h, radius) }
        self.copy(pm, x.round() as i32, y.round() as i32);
        if radius >= 0.5 { self.pop_clip() }
        true
    }

    /// Pone una imagen sin escalar, respetando el recorte.
    fn copy(&mut self, src: &Pixmap, dx: i32, dy: i32) {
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

    #[allow(clippy::too_many_arguments)]
    pub fn fill_svg_group(
        &mut self,
        polygons: &[Vec<(f32, f32)>],
        scale: f32,
        tx: f32,
        ty: f32,
        color_argb: u32,
    ) {
        if alpha_of(color_argb) == 0 || !scale.is_finite() {
            return;
        }
        let mut pb = PathBuilder::new();
        for poly in polygons {
            if poly.len() < 3 {
                continue;
            }
            pb.move_to(tx + poly[0].0 * scale, ty + poly[0].1 * scale);
            for &(px, py) in &poly[1..] {
                pb.line_to(tx + px * scale, ty + py * scale);
            }
            pb.close();
        }
        if let Some(path) = pb.finish() {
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
        let (clip, round) = (self.pixels(), self.round());
        let (baseline, big) = fonts.draw(&mut self.pixmap, key, argb, text, x, line_top, line_height, clip, round.as_deref());
        for path in big { self.fill(&path, argb, FillRule::Winding) }
        baseline
    }

    /// Round-capped, round-joined vector stroke in window coordinates.
    pub fn stroke_path(&mut self, path: &Path, argb: u32, width: f32) {
        if alpha_of(argb) == 0 || width <= 0.0 || !width.is_finite() {
            return;
        }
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
        let mut buf = Vec::with_capacity((self.width() * self.height() * 4) as usize);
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
            self.width(),
            self.height(),
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|e| format!("no se pudo guardar {}: {e}", path.display()))
    }
}

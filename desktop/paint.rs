//! Software painting primitives shared by the window loop and --screenshot.
//!
//! Backed by a tiny-skia pixmap (premultiplied RGBA) with anti-aliased vector
//! fills, rounded rings via EvenOdd paths, layered shadows and a clip stack.
//! Output for native presentation is opaque `0xFFRRGGBB`.

use crate::fonts::{FontBook, FontKey};
use std::collections::HashMap;
use std::path::Path as FsPath;
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, IntSize, Mask, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, PremultipliedColorU8, Rect, Transform,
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
    /// Non-empty whenever at least one clip is active (len == clip_rects.len() - 1).
    masks: Vec<Mask>,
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
        }
    }

    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    pub fn height(&self) -> u32 {
        self.pixmap.height()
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

        let prev = self.masks.last();
        let mut mask = match prev {
            Some(m) => m.clone(),
            None => Mask::from_vec(
                vec![255; (self.width() * self.height()) as usize],
                IntSize::from_wh(self.width(), self.height()).unwrap(),
            )
            .unwrap(),
        };
        if nx1 <= nx0 || ny1 <= ny0 || w <= 0.0 || h <= 0.0 {
            mask.data_mut().fill(0);
        } else if let Some(p) = round_rect_path(x, y, w, h, radius) {
            mask.intersect_path(&p, FillRule::Winding, radius >= 0.5, Transform::identity());
        } else {
            mask.data_mut().fill(0);
        }
        self.masks.push(mask);
    }

    pub fn pop_clip(&mut self) {
        if self.clip_rects.len() > 1 {
            self.clip_rects.pop();
            self.masks.pop();
        }
    }

    pub fn fill_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, argb: u32) {
        if alpha_of(argb) == 0 || w <= 0.0 || h <= 0.0 || !self.intersects(x, y, w, h) {
            return;
        }
        let p = paint(argb);
        let mask = self.masks.last();
        if radius < 0.5 {
            let (cx0, cy0, cx1, cy1) = self.clip_bounds();
            let rx = x.max(cx0);
            let ry = y.max(cy0);
            let rw = (x + w).min(cx1) - rx;
            let rh = (y + h).min(cy1) - ry;
            if rw <= 0.0 || rh <= 0.0 {
                return;
            }
            if let Some(r) = Rect::from_xywh(rx, ry, rw, rh) {
                // tiny-skia no admite ahí rectángulos que pisan dos columnas
                // sin llenar ninguna, como el cursor de escribir.
                if rx.ceil() + 1.0 > (rx + rw).floor() {
                    self.pixmap.fill_path(&PathBuilder::from_rect(r), &p, FillRule::Winding, Transform::identity(), mask);
                } else {
                    self.pixmap.fill_rect(r, &p, Transform::identity(), mask);
                }
            }
        } else if let Some(path) = round_rect_path(x, y, w, h, radius) {
            self.pixmap
                .fill_path(&path, &p, FillRule::Winding, Transform::identity(), mask);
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
            self.pixmap.fill_path(
                &path,
                &paint(color),
                FillRule::Winding,
                Transform::identity(),
                self.masks.last(),
            );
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
            self.fill_round_rect(x, y, w, h, radius, bg);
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
                self.pixmap.fill_path(
                    &ring,
                    &paint(border_color),
                    FillRule::EvenOdd,
                    Transform::identity(),
                    self.masks.last(),
                );
            }
        } else {
            self.side_trapezoids(x, y, w, h, [t, r, b, l], border_color);
        }
    }

    pub fn draw_shadow(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        shadow: (f32, f32, f32, u32),
    ) {
        let (dx, dy, blur, color) = shadow;
        let a_total = alpha_of(color);
        if a_total == 0 || w <= 0.0 || h <= 0.0 || !self.intersects(x + dx, y + dy, w, h) {
            return;
        }
        let steps = (blur.round() as i32).clamp(1, 8).max(1) as usize;
        let target = a_total as f32 / 255.0;
        // Choose per-layer alpha so compositing N SourceOver layers gives target alpha.
        let per_layer = 1.0 - (1.0 - target).powf(1.0 / steps as f32);
        let a = (per_layer * 255.0).round().clamp(1.0, 255.0) as u8;
        let argb = ((a as u32) << 24) | (color & 0x00ff_ffff);
        for i in (1..=steps).rev() {
            let expand = i as f32;
            self.fill_round_rect(
                x + dx - expand,
                y + dy - expand,
                w + 2.0 * expand,
                h + 2.0 * expand,
                radius + expand,
                argb,
            );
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
        if !cache.contains_key(key) {
            match images.get(key).and_then(to_premultiplied_pixmap) {
                Some(pm) => {
                    cache.insert(key.to_owned(), pm);
                }
                None => return false,
            }
        }
        let Some(pm) = cache.get(key) else {
            return false;
        };
        let (iw, ih) = (pm.width() as f32, pm.height() as f32);
        if iw <= 0.0 || ih <= 0.0 {
            return false;
        }
        if radius >= 0.5 {
            self.push_clip(x, y, w, h, radius);
        }
        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Bilinear,
        };
        let transform = Transform::from_row(w / iw, 0.0, 0.0, h / ih, x, y);
        self.pixmap
            .draw_pixmap(0, 0, pm.as_ref(), &paint, transform, self.masks.last());
        if radius >= 0.5 {
            self.pop_clip();
        }
        true
    }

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
            self.pixmap.fill_path(
                &path,
                &paint(color_argb),
                FillRule::EvenOdd,
                Transform::identity(),
                self.masks.last(),
            );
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
        if !self.intersects(x, line_top, fonts.measure(key, text).max(1.0), line_height.max(1.0)) {
            return line_top + line_height * 0.5;
        }
        let mask = self.masks.last();
        fonts.draw(&mut self.pixmap, key, argb, text, x, line_top, line_height, mask)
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
        self.pixmap.stroke_path(
            path,
            &p,
            &stroke,
            Transform::identity(),
            self.masks.last(),
        );
    }

    /// Blits another canvas (pixel-aligned) respecting this canvas's clip stack.
    pub fn blit(&mut self, src: &Canvas, dx: i32, dy: i32) {
        let pp = PixmapPaint {
            opacity: 1.0,
            blend_mode: BlendMode::SourceOver,
            quality: FilterQuality::Nearest,
        };
        self.pixmap.draw_pixmap(
            dx,
            dy,
            src.pixmap.as_ref(),
            &pp,
            Transform::identity(),
            self.masks.last(),
        );
    }

    /// Opaque `0xFFRRGGBB` framebuffer ready for any native window backend.
    pub fn to_framebuffer(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity((self.width() * self.height()) as usize);
        for px in self.pixmap.pixels() {
            let a = px.alpha();
            if a == 255 {
                out.push(0xff00_0000 | ((px.red() as u32) << 16) | ((px.green() as u32) << 8) | px.blue() as u32);
            } else {
                let af = a.max(1) as u32;
                let r = (px.red() as u32 * 255 / af).min(255);
                let g = (px.green() as u32 * 255 / af).min(255);
                let b = (px.blue() as u32 * 255 / af).min(255);
                out.push(0xff00_0000 | (r << 16) | (g << 8) | b);
            }
        }
        out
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

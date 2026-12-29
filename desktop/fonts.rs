//! Embedded vector fonts rendered through tiny-skia paths.
//!
//! No OS font rasterizer is used, so glyph shapes, advances and hinting-free
//! outlines are identical on Windows, macOS, Linux and FreeBSD.

use ab_glyph::{Font, FontArc, GlyphId, OutlineCurve, PxScale, ScaleFont};
use crate::paint::{blend, div255};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

const ROBOTO_REGULAR: &[u8] = include_bytes!("fonts/Roboto-Regular.ttf");
const ROBOTO_BOLD: &[u8] = include_bytes!("fonts/Roboto-Bold.ttf");
const DROID_SANS: &[u8] = include_bytes!("fonts/DroidSans.ttf");
const DROID_BOLD: &[u8] = include_bytes!("fonts/DroidSans-Bold.ttf");
const DROID_MONO: &[u8] = include_bytes!("fonts/DroidSansMono.ttf");
const SYMBOLS: &[u8] = include_bytes!("fonts/NotoSansSymbols-Subset.ttf");
const SERIF: &[u8] = include_bytes!("fonts/NotoSerif-Regular-Subset.ttf");
const SERIF_ITALIC: &[u8] = include_bytes!("fonts/NotoSerif-Italic-Subset.ttf");

const F_REGULAR: usize = 0;
const F_BOLD: usize = 1;
const F_DROID: usize = 2;
const F_DROID_BOLD: usize = 3;
const F_MONO: usize = 4;
const F_SYMBOLS: usize = 5;
const F_SERIF: usize = 6;
const F_SERIF_ITALIC: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontKey {
    size_bits: u32,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
}

impl FontKey {
    pub fn new(size: f32, bold: bool, italic: bool, mono: bool) -> Self {
        let px = if size.is_finite() {
            size.clamp(1.0, 400.0)
        } else {
            16.0
        };
        Self {
            size_bits: px.to_bits(),
            bold,
            italic,
            mono,
        }
    }

    #[inline]
    pub fn px(self) -> f32 {
        f32::from_bits(self.size_bits)
    }
}

/// Letra ya dibujada: cuánto tapa cada píxel, y dónde cae respecto al cursor.
struct Stamp { left: i32, top: i32, w: i32, h: i32, cover: Vec<u8> }

type StampKey = (FontKey, usize, u16, u8);

#[derive(Clone)]
struct ShapedGlyph {
    font: usize,
    id: GlyphId,
    x: f32,
}

type Shape = (Rc<[ShapedGlyph]>, f32);

pub struct FontBook {
    fonts: Vec<FontArc>,
    /// Em-to-pixel scale factor per font at a given CSS px size depends only
    /// on units_per_em; we compute `PxScale` on the fly (cheap arithmetic).
    shapes: RefCell<HashMap<FontKey, HashMap<Box<str>, Shape>>>,
    stamps: RefCell<HashMap<StampKey, Option<Rc<Stamp>>>>,
    outlines: RefCell<HashMap<(usize, GlyphId), Option<Path>>>,
}

impl FontBook {
    pub fn new() -> Self {
        let data = [
            ROBOTO_REGULAR,
            ROBOTO_BOLD,
            DROID_SANS,
            DROID_BOLD,
            DROID_MONO,
            SYMBOLS,
            SERIF,
            SERIF_ITALIC,
        ];
        let mut fonts = Vec::with_capacity(data.len());
        for bytes in data {
            match FontArc::try_from_slice(bytes) {
                Ok(f) => fonts.push(f),
                Err(e) => panic!("Embedded font is invalid: {e}"),
            }
        }
        Self {
            fonts,
            shapes: RefCell::new(HashMap::new()),
            stamps: RefCell::new(HashMap::new()),
            outlines: RefCell::new(HashMap::new()),
        }
    }

    #[inline]
    fn units(&self, font: usize) -> f32 {
        self.fonts[font].units_per_em().unwrap_or(1000.0).max(1.0)
    }

    #[inline]
    fn em_scale(&self, font: usize, px: f32) -> f32 {
        px / self.units(font)
    }

    /// PxScale expected by ab_glyph so that `h_scale_factor == size / units_per_em`.
    #[inline]
    fn scaled(&self, font: usize, px: f32) -> ab_glyph::PxScaleFont<&FontArc> {
        let f = &self.fonts[font];
        let s = self.em_scale(font, px);
        f.as_scaled(PxScale::from(s * f.height_unscaled()))
    }

    fn primary(&self, key: FontKey) -> usize {
        if key.mono {
            F_MONO
        } else if key.bold {
            F_BOLD
        } else {
            F_REGULAR
        }
    }

    fn pick(&self, key: FontKey, ch: char) -> (usize, GlyphId) {
        let order: &[usize] = if key.mono {
            if key.bold {
                &[F_MONO, F_BOLD, F_DROID_BOLD, F_SYMBOLS, F_SERIF]
            } else {
                &[F_MONO, F_REGULAR, F_DROID, F_SYMBOLS, F_SERIF]
            }
        } else if key.bold {
            if key.italic {
                &[F_BOLD, F_DROID_BOLD, F_SYMBOLS, F_SERIF_ITALIC]
            } else {
                &[F_BOLD, F_DROID_BOLD, F_SYMBOLS, F_SERIF]
            }
        } else if key.italic {
            &[F_REGULAR, F_DROID, F_SYMBOLS, F_SERIF_ITALIC, F_SERIF]
        } else {
            &[F_REGULAR, F_DROID, F_SYMBOLS, F_SERIF]
        };
        for &fi in order {
            let id = self.fonts[fi].glyph_id(ch);
            if id.0 != 0 {
                return (fi, id);
            }
        }
        (self.primary(key), self.fonts[self.primary(key)].glyph_id('\u{fffd}'))
    }

    #[inline]
    fn invisible(ch: char) -> bool {
        matches!(
            ch,
            '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{feff}' | '\u{ad}' | '\r' | '\u{2028}' | '\u{2029}'
        )
    }

    fn shape(&self, key: FontKey, text: &str) -> (Vec<ShapedGlyph>, f32) {
        let px = key.px();
        let mut out = Vec::with_capacity(text.len().min(256));
        let mut prev: Option<(usize, GlyphId)> = None;
        let mut x = 0.0f32;
        for ch in text.chars() {
            if Self::invisible(ch) {
                continue;
            }
            let (fi, id) = self.pick(key, ch);
            let sf = self.scaled(fi, px);
            if let Some((pfi, pid)) = prev {
                if pfi == fi {
                    x += sf.kern(pid, id);
                }
            }
            let advance = sf.h_advance(id).max(0.0);
            out.push(ShapedGlyph { font: fi, id, x });
            x += advance;
            prev = Some((fi, id));
        }
        (out, x)
    }

    pub fn measure(&self, key: FontKey, text: &str) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        self.shaped(key, text).1
    }

    /// Letras colocadas de un texto, guardadas para no repetir la cuenta.
    fn shaped(&self, key: FontKey, text: &str) -> Shape {
        if let Some(s) = self.shapes.borrow().get(&key).and_then(|m| m.get(text)) {
            return s.clone();
        }
        let (glyphs, w) = self.shape(key, text);
        let shape: Shape = (glyphs.into(), w);
        if text.len() <= 640 {
            let mut all = self.shapes.borrow_mut();
            let map = all.entry(key).or_default();
            if map.len() >= 16000 { map.clear() }
            map.insert(text.into(), shape.clone());
        }
        shape
    }

    /// Dibuja una letra una sola vez por tamaño y cuarto de píxel.
    fn stamp(&self, key: FontKey, font: usize, id: GlyphId, quarter: u8) -> Option<Rc<Stamp>> {
        let name = (key, font, id.0, quarter);
        if let Some(s) = self.stamps.borrow().get(&name) { return s.clone() }
        let made = self.outline(font, id).and_then(|path| {
            let path = path.transform(self.place(key, font, quarter as f32 / 4.0, 0.0))?;
            let b = path.bounds();
            let (left, top) = (b.left().floor() as i32 - 1, b.top().floor() as i32 - 1);
            let (w, h) = (b.right().ceil() as i32 + 1 - left, b.bottom().ceil() as i32 + 1 - top);
            let mut pm = Pixmap::new(w as u32, h as u32)?;
            let mut paint = Paint::default();
            paint.anti_alias = true;
            let at = Transform::from_translate(-left as f32, -top as f32);
            pm.fill_path(&path, &paint, FillRule::Winding, at, None);
            if key.bold && font != F_BOLD && font != F_DROID_BOLD {
                // Negrita fingida para las fuentes que no la tienen.
                let stroke = Stroke { width: (key.px() * 0.038).max(0.5), ..Stroke::default() };
                pm.stroke_path(&path, &paint, &stroke, at, None);
            }
            Some(Rc::new(Stamp { left, top, w, h, cover: pm.data().chunks_exact(4).map(|p| p[3]).collect() }))
        });
        let mut map = self.stamps.borrow_mut();
        if map.len() >= 20000 { map.clear() }
        map.insert(name, made.clone());
        made
    }

    fn place(&self, key: FontKey, font: usize, x: f32, y: f32) -> Transform {
        let s = self.em_scale(font, key.px());
        Transform::from_row(s, 0.0, if key.italic { 0.21 * s } else { 0.0 }, -s, x, y)
    }

    /// Height of one natural line box when `line-height` is normal.
    pub fn linespace(&self, key: FontKey) -> f32 {
        let fi = self.primary(key);
        let s = self.em_scale(fi, key.px());
        let f = &self.fonts[fi];
        ((f.ascent_unscaled() - f.descent_unscaled() + f.line_gap_unscaled().max(0.0)) * s)
            .max(1.0)
    }

    /// Offset from top of the line box to the text baseline (CSS half-leading).
    pub fn baseline(&self, key: FontKey, line_height: f32) -> f32 {
        let fi = self.primary(key);
        let sf = self.scaled(fi, key.px());
        // When glyph fallback mixes fonts with different metrics, using the
        // primary font metrics keeps baselines aligned across a line.
        (line_height - sf.height()) * 0.5 + sf.ascent()
    }

    fn outline(&self, font: usize, id: GlyphId) -> Option<Path> {
        if let Some(p) = self.outlines.borrow().get(&(font, id)) {
            return p.clone();
        }
        let built = self.fonts[font].outline(id).and_then(|outline| {
            // ab_glyph flattens contours into (start, ...end) segments without
            // explicit MoveTo/Close markers: a new contour starts whenever the
            // segment start does not match the previous segment end. Emit
            // move_to/close per contour so islands (dot of 'i', counter of 'o')
            // are never bridged together by straight lines.
            let mut pb = PathBuilder::new();
            let mut prev_end: Option<ab_glyph::Point> = None;
            for curve in &outline.curves {
                let (from, to) = match *curve {
                    OutlineCurve::Line(p0, p1) => (p0, p1),
                    OutlineCurve::Quad(p0, _, p2) => (p0, p2),
                    OutlineCurve::Cubic(p0, _, _, p3) => (p0, p3),
                };
                let disconnected = match prev_end {
                    None => true,
                    Some(pe) => (pe.x - from.x).abs() > 1e-3 || (pe.y - from.y).abs() > 1e-3,
                };
                if disconnected {
                    if prev_end.is_some() {
                        pb.close();
                    }
                    pb.move_to(from.x, from.y);
                }
                match *curve {
                    OutlineCurve::Line(_, p1) => pb.line_to(p1.x, p1.y),
                    OutlineCurve::Quad(_, p1, p2) => pb.quad_to(p1.x, p1.y, p2.x, p2.y),
                    OutlineCurve::Cubic(_, p1, p2, p3) => {
                        pb.cubic_to(p1.x, p1.y, p2.x, p2.y, p3.x, p3.y)
                    }
                }
                prev_end = Some(to);
            }
            if prev_end.is_some() {
                pb.close();
            }
            pb.finish()
        });
        let mut map = self.outlines.borrow_mut();
        if map.len() >= 16384 {
            map.clear();
        }
        map.insert((font, id), built.clone());
        built
    }

    /// Draws `text` with left edge at `x` and line box top at `line_top`, inside
    /// the pixel rectangle `clip` and the optional rounded mask.
    /// Returns the baseline y used (for underline/strike positioning) and the
    /// glyphs too big to be cached, as paths the caller has to fill.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        pixmap: &mut Pixmap,
        key: FontKey,
        argb: u32,
        text: &str,
        x: f32,
        line_top: f32,
        line_height: f32,
        clip: (i32, i32, i32, i32),
        mask: Option<&tiny_skia::Mask>,
    ) -> (f32, Vec<Path>) {
        // En un píxel entero las letras salen nítidas y todas a la misma altura.
        let baseline = (line_top + self.baseline(key, line_height)).round();
        let mut big = Vec::new();
        let alpha = argb >> 24;
        if alpha == 0 || text.is_empty() { return (baseline, big) }
        let width = pixmap.width() as i32;
        let clip = (clip.0.max(0), clip.1.max(0), clip.2.min(width), clip.3.min(pixmap.height() as i32));
        let data = pixmap.data_mut();
        for gl in self.shaped(key, text).0.iter() {
            let at = x + gl.x;
            if key.px() > 80.0 {
                big.extend(self.outline(gl.font, gl.id).and_then(|p| p.transform(self.place(key, gl.font, at, baseline))));
                continue;
            }
            let at = (at * 4.0).round() as i32;
            let Some(s) = self.stamp(key, gl.font, gl.id, at.rem_euclid(4) as u8) else { continue };
            let (l, t) = (at.div_euclid(4) + s.left, baseline as i32 + s.top);
            let (x0, x1) = (l.max(clip.0), (l + s.w).min(clip.2));
            if x0 >= x1 { continue }
            for y in t.max(clip.1)..(t + s.h).min(clip.3) {
                let from = ((y - t) * s.w + x0 - l) as usize;
                let to = (y * width + x0) as usize;
                let n = (x1 - x0) as usize;
                for (i, (px, &c)) in data[to * 4..(to + n) * 4].chunks_exact_mut(4).zip(&s.cover[from..from + n]).enumerate() {
                    if c == 0 { continue }
                    let mut a = div255(alpha * c as u32);
                    if let Some(m) = mask { a = div255(a * m.data()[to + i] as u32) }
                    blend(px, argb, a);
                }
            }
        }
        (baseline, big)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_char(ch: char, size: f32) -> (Pixmap, f32, f32) {
        let book = FontBook::new();
        let key = FontKey::new(size, false, false, false);
        let w = (size * 3.0) as u32 + 20;
        let h = (size * 3.0) as u32 + 40;
        let mut pm = Pixmap::new(w, h).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(255, 255, 255, 255));
        let line_top = 10.0;
        let line_h = size * 1.3;
        let x = size * 0.5;
        let baseline = book.draw(&mut pm, key, 0xff00_0000, &ch.to_string(), x, line_top, line_h, (0, 0, w as i32, h as i32), None).0;
        (pm, x, baseline)
    }

    fn dark_rows(pm: &Pixmap) -> Vec<u32> {
        let mut rows = Vec::new();
        for y in 0..pm.height() {
            let mut has_dark = false;
            for x in 0..pm.width() {
                let idx = (y * pm.width() + x) as usize * 4;
                let d = pm.data();
                if d[idx] < 160 {
                    has_dark = true;
                    break;
                }
            }
            if has_dark {
                rows.push(y);
            }
        }
        rows
    }

    #[test]
    fn dot_of_i_is_disconnected_from_stem() {
        let (pm, _x, _b) = render_char('i', 56.0);
        let rows = dark_rows(&pm);
        assert!(rows.len() > 10, "glyph 'i' produced too few pixels");
        let mut gaps = 0;
        for pair in rows.windows(2) {
            if pair[1] > pair[0] + 1 {
                gaps += 1;
            }
        }
        assert!(gaps >= 1, "dot of 'i' is bridged to its stem (missing contour break)");
    }

    #[test]
    fn counter_of_o_is_hollow_and_inside_baseline() {
        let size = 64.0f32;
        let (pm, x, baseline) = render_char('o', size);
        let mid_y = (baseline - size * 0.25).round() as u32;
        let rows = dark_rows(&pm);
        let min_y = *rows.first().unwrap() as f32;
        let max_y = *rows.last().unwrap() as f32;
        // 'o' should sit between baseline and roughly baseline - 0.6em (not way offscreen).
        assert!(max_y <= baseline + 4.0 && min_y > baseline - size * 0.9);
        // Sample a horizontal run through the middle of 'o': dark - light - dark.
        let mut runs = 0;
        let mut prev_dark = false;
        let mut min_x = u32::MAX;
        let mut max_x = 0u32;
        for px in 0..pm.width() {
            let idx = ((mid_y.min(pm.height() - 1) * pm.width() + px) * 4) as usize;
            let dark = pm.data()[idx] < 160;
            if dark {
                min_x = min_x.min(px);
                max_x = max_x.max(px);
            }
            if dark && !prev_dark {
                runs += 1;
            }
            prev_dark = dark;
        }
        assert!(runs >= 2, "letter 'o' counter is filled/bridged (runs={runs})");
        assert!(max_x > min_x && min_x >= x as u32 - 4);
    }
}

//! Embedded vector fonts rendered through tiny-skia paths.
//!
//! No OS font rasterizer is used, so glyph shapes, advances and hinting-free
//! outlines are identical on Windows, macOS, Linux and FreeBSD.

use ab_glyph::{VariableFont, Font, FontArc, GlyphId, OutlineCurve, PxScale, ScaleFont};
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
    /// Familia que pide la página; 0 si ninguna.
    family: u16,
    weight: u16,
    /// Hueco de más tras cada letra.
    gap_bits: u32,
}

impl FontKey {
    pub fn of(self, family: u16) -> Self { Self { family, ..self } }
    /// Grosor con número (0, el de siempre) y separación entre letras.
    pub fn tuned(self, weight: u16, gap: f32) -> Self { Self { weight: if weight == 0 { self.weight } else { weight }, gap_bits: if gap.is_finite() { gap.to_bits() } else { 0 }, ..self } }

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
            family: 0,
            weight: if bold { 700 } else { 400 },
            gap_bits: 0,
        }
    }

    #[inline]
    pub fn px(self) -> f32 {
        f32::from_bits(self.size_bits)
    }
    /// La misma letra, `k` veces más grande.
    pub fn grown(self, k: f32) -> Self { Self { size_bits: (self.px() * k).to_bits(), gap_bits: (f32::from_bits(self.gap_bits) * k).to_bits(), ..self } }
}

/// Letra ya dibujada: cuánto tapa cada píxel, y dónde cae respecto al cursor.
struct Stamp { left: i32, top: i32, w: i32, h: i32, cover: Vec<u8> }

/// Cuánto tapa de verdad un píxel de una letra oscura.
static FIRM: std::sync::LazyLock<[u8; 256]> = std::sync::LazyLock::new(|| std::array::from_fn(|i| (255.0 * (i as f32 / 255.0).powf(0.84)).round() as u8));

type StampKey = (FontKey, usize, u16, u8);

#[derive(Clone)]
struct ShapedGlyph {
    font: usize,
    id: GlyphId,
    x: f32,
}

type Shape = (Rc<[ShapedGlyph]>, f32);

/// Fuente traída por una página, y para qué sirve.
struct WebFace { font: usize, weight: u16, bold: bool, italic: bool, ranges: Vec<(u32, u32)>, joins: crate::woff::Ligatures }

pub struct FontBook {
    fonts: Vec<FontArc>,
    web: HashMap<String, Vec<WebFace>>,
    /// Familias ya buscadas: qué nombres suyos hay.
    named: RefCell<HashMap<u16, Rc<[String]>>>,
    /// Qué listas de fuentes piden remates.
    serifs: RefCell<HashMap<u16, bool>>,
    /// Em-to-pixel scale factor per font at a given CSS px size depends only
    /// on units_per_em; we compute `PxScale` on the fly (cheap arithmetic).
    shapes: RefCell<HashMap<FontKey, HashMap<Box<str>, Shape>>>,
    stamps: RefCell<HashMap<StampKey, Option<Rc<Stamp>>>>,
    outlines: RefCell<HashMap<(usize, GlyphId), Option<Path>>>,
    heights: RefCell<HashMap<usize, [f32; 4]>>,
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
            web: HashMap::new(),
            named: RefCell::new(HashMap::new()),            serifs: Default::default(),
            shapes: RefCell::new(HashMap::new()),
            stamps: RefCell::new(HashMap::new()),
            outlines: RefCell::new(HashMap::new()),
            heights: Default::default(),
        }
    }

    /// Añade una fuente de la página. Lo ya medido deja de valer.
    pub fn add(&mut self, face: &crate::web::FontFace, data: Vec<u8>) -> bool {
        let joins = crate::woff::ligatures(&data);
        // Una fuente variable trae todos los grosores: se sacan los corrientes.
        let varies = ab_glyph::FontRef::try_from_slice(&data).is_ok_and(|f| f.variations().iter().any(|a| &a.tag == b"wght"));
        let steps: Vec<u16> = if varies { [300, 400, 500, 600, 700, 800].into_iter().filter(|w| (face.weight.0..=face.weight.1).contains(w)).collect() } else { vec![] };
        let mut made = false;
        for w in if steps.is_empty() { vec![face.weight.0] } else { steps } {
            let Ok(mut font) = ab_glyph::FontVec::try_from_vec(data.clone()) else { return false };
            if varies { font.set_variation(b"wght", w as f32); }
            self.fonts.push(FontArc::new(font));
            self.web.entry(face.family.clone()).or_default().push(WebFace { font: self.fonts.len() - 1, weight: w, bold: w >= 600, italic: face.italic, ranges: face.ranges.clone(), joins: joins.clone() });
            made = true;
        }
        if !made { return false }
        self.forget();
        true
    }
    /// Al cambiar de página, las suyas se van con ella.
    pub fn clear_web(&mut self) {
        if self.web.is_empty() { return }
        self.web.clear();
        self.fonts.truncate(F_SERIF_ITALIC + 1);
        self.forget();
    }
    fn forget(&mut self) {
        self.named.borrow_mut().clear();
        self.shapes.borrow_mut().clear();
        self.stamps.borrow_mut().clear();
        self.outlines.borrow_mut().clear();
    }
    /// La página pide letra con remates: manda la primera de la lista que se conozca.
    /// En negrita no hay, así que se queda la otra.
    fn with_serif(&self, key: FontKey) -> bool {
        if key.bold || key.family == 0 { return false }
        *self.serifs.borrow_mut().entry(key.family).or_insert_with(|| crate::web::css_box::families(key.family).iter().find_map(|n| match n.as_str() {
            "serif" | "georgia" | "times" | "times new roman" | "cambria" | "garamond" | "palatino" | "palatino linotype" | "book antiqua" | "baskerville" | "ui-serif" | "noto serif" => Some(true),
            "sans-serif" | "arial" | "helvetica" | "helvetica neue" | "roboto" | "system-ui" | "-apple-system" | "segoe ui" | "verdana" | "tahoma" | "ui-sans-serif" | "monospace" => Some(false),
            _ => None,
        }).unwrap_or(false))
    }
    fn names(&self, family: u16) -> Rc<[String]> {
        self.named.borrow_mut().entry(family).or_insert_with(|| crate::web::css_box::families(family).iter().filter(|n| self.web.contains_key(*n)).cloned().collect::<Vec<_>>().into()).clone()
    }
    /// La de la página que mejor sirve para una letra.
    fn web_face(&self, key: FontKey, ch: Option<char>) -> Option<&WebFace> {
        if key.family == 0 || self.web.is_empty() { return None }
        for name in self.names(key.family).iter() {
            let best = self.web[name].iter().filter(|f| ch.is_none_or(|c| (f.ranges.is_empty() || f.ranges.iter().any(|r| (r.0..=r.1).contains(&(c as u32)))) && self.fonts[f.font].glyph_id(c).0 != 0)).min_by_key(|f| (f.italic != key.italic, f.bold != key.bold, f.weight.abs_diff(key.weight)));
            if best.is_some() { return best }
        }
        None
    }
    fn face_of(&self, font: usize) -> Option<&WebFace> { if font <= F_SERIF_ITALIC { return None } self.web.values().flatten().find(|f| f.font == font) }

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
        if let Some(f) = self.web_face(key, Some('x')).or_else(|| self.web_face(key, None)) { return f.font }
        if key.mono {
            F_MONO
        } else if self.with_serif(key) {
            if key.italic { F_SERIF_ITALIC } else { F_SERIF }
        } else if key.bold {
            F_BOLD
        } else {
            F_REGULAR
        }
    }

    fn pick(&self, key: FontKey, ch: char) -> (usize, GlyphId) {
        if let Some(f) = self.web_face(key, Some(ch)) { return (f.font, self.fonts[f.font].glyph_id(ch)) }
        let order: &[usize] = if key.mono {
            if key.bold {
                &[F_MONO, F_BOLD, F_DROID_BOLD, F_SYMBOLS, F_SERIF]
            } else {
                &[F_MONO, F_REGULAR, F_DROID, F_SYMBOLS, F_SERIF]
            }
        } else if self.with_serif(key) {
            if key.italic { &[F_SERIF_ITALIC, F_SERIF, F_REGULAR, F_DROID, F_SYMBOLS] } else { &[F_SERIF, F_REGULAR, F_DROID, F_SYMBOLS] }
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
            '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{ad}' | '\u{34f}' | '\u{61c}'
                | '\u{180b}'..='\u{180f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e0fff}' | '\u{0}'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{7f}'..='\u{9f}'
        )
    }

    fn shape(&self, key: FontKey, text: &str) -> (Vec<ShapedGlyph>, f32) {
        let px = key.px();
        let mut out = Vec::with_capacity(text.len().min(256));
        let mut prev: Option<(usize, GlyphId)> = None;
        let mut x = 0.0f32;
        let mut list: Vec<(usize, GlyphId)> = text.chars().filter(|c| !Self::invisible(*c)).map(|c| self.pick(key, c)).collect();
        if list.iter().any(|g| g.0 > F_SERIF_ITALIC) { self.join(&mut list) }
        for (fi, id) in list {
            let sf = self.scaled(fi, px);
            if let Some((pfi, pid)) = prev {
                if pfi == fi {
                    x += sf.kern(pid, id);
                }
            }
            let advance = sf.h_advance(id).max(0.0) + f32::from_bits(key.gap_bits);
            out.push(ShapedGlyph { font: fi, id, x });
            x += advance;
            prev = Some((fi, id));
        }
        (out, x)
    }

    /// Cambia las letras que van juntas por su dibujo: así se piden los iconos.
    fn join(&self, list: &mut Vec<(usize, GlyphId)>) {
        let mut at = 0;
        while at < list.len() {
            let (font, id) = list[at];
            if let Some(set) = self.face_of(font).and_then(|f| f.joins.get(&id.0)) {
                let fits = |rest: &[u16]| rest.len() < list.len() - at && rest.iter().zip(&list[at + 1..]).all(|(r, g)| g.0 == font && g.1 .0 == *r);
                if let Some((rest, to)) = set.iter().filter(|l| fits(&l.0)).max_by_key(|l| l.0.len()) {
                    let (n, to) = (rest.len(), *to);
                    list[at].1 = GlyphId(to);
                    list.drain(at + 1..at + 1 + n);
                }
            }
            at += 1;
        }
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
            let path = self.fitted(key, font, path);
            let b = path.bounds();
            let (left, top) = (b.left().floor() as i32 - 1, b.top().floor() as i32 - 1);
            let (w, h) = (b.right().ceil() as i32 + 1 - left, b.bottom().ceil() as i32 + 1 - top);
            let mut pm = Pixmap::new(w as u32, h as u32)?;
            let mut paint = Paint::default();
            paint.anti_alias = true;
            let at = Transform::from_translate(-left as f32, -top as f32);
            pm.fill_path(&path, &paint, FillRule::Winding, at, None);
            if key.bold && font != F_BOLD && font != F_DROID_BOLD && !self.face_of(font).is_some_and(|f| f.bold) {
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

    /// Alturas que se repiten en una fuente, en su escala: hasta dónde baja la
    /// `p`, y hasta dónde suben la `x`, la `H` y la `d`.
    fn heights(&self, font: usize) -> [f32; 4] {
        if let Some(h) = self.heights.borrow().get(&font) { return *h }
        let edge = |c: char, top: bool| self.outline(font, self.fonts[font].glyph_id(c)).map_or(0.0, |p| { let b = p.bounds(); if top { b.bottom() } else { b.top() } });
        let h = [edge('p', false), edge('x', true), edge('H', true), edge('d', true)];
        self.heights.borrow_mut().insert(font, h);
        h
    }

    /// Lleva esas alturas a píxeles enteros: los bordes de arriba y de abajo de
    /// las letras salen nítidos en vez de repartidos entre dos filas. A lo ancho
    /// no se toca nada. En letras grandes no hace falta.
    fn fitted(&self, key: FontKey, font: usize, path: Path) -> Path {
        if !(7.0..=36.0).contains(&key.px()) { return path }
        let s = self.em_scale(font, key.px());
        let [low, x, cap, high] = self.heights(font).map(|h| h * s);
        if x <= 2.0 || cap <= x { return path }
        // Las curvas asoman un poco de la línea: a este tamaño, ese poco sobra.
        let over = key.px() * 0.022;
        let mut knots: Vec<(f32, f32)> = vec![];
        if low < -1.0 { knots.extend([(low - over, low.round()), (low, low.round())]) }
        knots.extend([(-over, 0.0), (0.0, 0.0)]);
        // La `x` sube antes que baja: así se lee mejor.
        for (v, to) in [(x, (x + 0.6).floor()), (cap, cap.round()), (high, high.round())] {
            let last = knots[knots.len() - 1];
            if v > last.0 + 0.2 && to > last.1 { knots.extend([(v, to), (v + over, to)]) }
        }
        let fit = |y: f32| {
            let v = -y;
            let (a, z) = (knots[0], knots[knots.len() - 1]);
            if v <= a.0 { return -(v - a.0 + a.1) }
            if v >= z.0 { return -(v - z.0 + z.1) }
            let i = knots.iter().position(|k| k.0 >= v).unwrap_or(1).max(1);
            let (p, q) = (knots[i - 1], knots[i]);
            -(p.1 + (q.1 - p.1) * (v - p.0) / (q.0 - p.0).max(1e-4))
        };
        let mut pb = PathBuilder::new();
        for g in path.segments() {
            use tiny_skia::PathSegment::*;
            match g {
                MoveTo(p) => pb.move_to(p.x, fit(p.y)),
                LineTo(p) => pb.line_to(p.x, fit(p.y)),
                QuadTo(a, p) => pb.quad_to(a.x, fit(a.y), p.x, fit(p.y)),
                CubicTo(a, b, p) => pb.cubic_to(a.x, fit(a.y), b.x, fit(b.y), p.x, fit(p.y)),
                Close => pb.close(),
            }
        }
        pb.finish().unwrap_or(path)
    }

    fn place(&self, key: FontKey, font: usize, x: f32, y: f32) -> Transform {
        let s = self.em_scale(font, key.px());
        Transform::from_row(s, 0.0, if key.italic && !self.face_of(font).is_some_and(|f| f.italic) { 0.21 * s } else { 0.0 }, -s, x, y)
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

    /// Las letras de un texto como dibujos, desde el origen y con la línea en
    /// cero, y lo que miden: ancho, alto y fondo.
    pub fn shapes_of(&self, key: FontKey, text: &str) -> (Vec<Path>, f32, f32, f32) {
        let (glyphs, wide) = self.shaped(key, text);
        let list = glyphs.iter().filter_map(|g| self.outline(g.font, g.id)?.transform(self.place(key, g.font, g.x, 0.0))).collect();
        let f = self.scaled(self.primary(key), key.px());
        (list, wide, f.ascent(), -f.descent())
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
        // El ojo ve más finas las letras oscuras sobre claro: se refuerzan un poco.
        let dark = (argb >> 16 & 255) * 3 + (argb >> 8 & 255) * 6 + (argb & 255) < 1400;
        let firm = |c: u8| if dark { FIRM[c as usize] as u32 } else { c as u32 };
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
                    let mut a = div255(alpha * firm(c));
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
    fn small_letters_sit_on_whole_pixels_and_invisible_ones_do_not_show() {
        let book = FontBook::new();
        for size in [12.0, 13.0, 14.0, 16.0, 20.0] {
            let key = FontKey::new(size, false, false, false);
            let (f, id) = book.pick(key, 'z');
            let s = book.stamp(key, f, id, 0).unwrap();
            let row = |y: i32| (0..s.w).map(|x| s.cover[((y - s.top) * s.w + x) as usize] as u32).max().unwrap_or(0);
            let rows: Vec<i32> = (s.top..s.top + s.h).filter(|y| row(*y) > 0).collect();
            assert_eq!(rows.last(), Some(&-1), "se apoya en la línea");
            assert!(row(rows[0]) > 200, "arriba, una fila entera y no media: {size}");
        }
        let key = FontKey::new(16.0, false, false, false);
        assert_eq!(book.measure(key, "a\u{2060}b\u{200e}\u{fe0f}"), book.measure(key, "ab"));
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

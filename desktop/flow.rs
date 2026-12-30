//! Colocación de cajas: bloques, texto en línea, flotantes, flex, rejilla,
//! tablas y posicionadas. Trabaja con anchos ya resueltos y no dibuja nada:
//! deja un árbol de `Fragment` con el sitio de cada caja y cada trozo de texto.
//!
//! No depende de la ventana ni del sistema: la letra se mide con `FontBook` y
//! las imágenes llegan ya medidas.
use crate::fonts::FontBook;
use crate::layout::{Child, ElementData};
use crate::web::css_grid::{Line, Track, Tracks};
use crate::web::{Align, Display, Float};
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct Fragment {
    pub node: usize,
    pub text: Option<String>,
    pub children: Vec<usize>,
    /// Esquina del margen, dentro del contenido de quien la contiene.
    pub x: f32,
    pub y: f32,
    /// Medida con margen.
    pub w: f32,
    pub h: f32,
    /// Medida del contenido y dónde empieza.
    pub cw: f32,
    pub ch: f32,
    pub left: f32,
    pub top: f32,
    /// Márgenes que han quedado: los que se juntan los pone quien contiene.
    pub m: [f32; 4],
    /// Agrupa sin ser una caja de la página: no se pinta.
    pub anon: bool,
    /// Sitio de una caja posicionada, que se coloca al final.
    pub holder: bool,
    /// Saltos de línea escritos que van detrás de este texto.
    pub breaks: u8,
}

/// Lo que impone quien contiene, con relleno y borde pero sin margen.
#[derive(Clone, Copy, Default)]
struct Want { w: Option<f32>, h: Option<f32>, shrink: bool }

struct Edges { m: [f32; 4], p: [f32; 4], b: [f32; 4] }
impl Edges {
    fn across(&self) -> f32 { self.p[1] + self.p[3] + self.b[1] + self.b[3] }
    fn down(&self) -> f32 { self.p[0] + self.p[2] + self.b[0] + self.b[2] }
}

/// Zonas ocupadas por flotantes dentro de un mismo contexto.
#[derive(Default)]
struct Floats { all: Vec<(f32, f32, f32, f32, bool)> }

impl Floats {
    /// Hueco libre entre `x0` y `x1` en la franja `y..y+h`.
    fn gap(&self, y: f32, h: f32, x0: f32, x1: f32) -> (f32, f32) {
        let (mut l, mut r) = (x0, x1);
        for &(fx0, fx1, fy0, fy1, left) in &self.all {
            if fy1 <= y + 0.01 || fy0 >= y + h.max(1.0) { continue; }
            if left { l = l.max(fx1) } else { r = r.min(fx0) }
        }
        (l, r.max(l))
    }
    /// Dónde acaba el siguiente flotante por debajo de `y`.
    fn next(&self, y: f32) -> Option<f32> {
        self.all.iter().map(|f| f.3).filter(|b| *b > y + 0.01).min_by(f32::total_cmp)
    }
    fn below(&self, y: f32, sides: u8) -> f32 {
        self.all.iter().filter(|f| sides & if f.4 { 1 } else { 2 } != 0).map(|f| f.3).fold(y, f32::max)
    }
}

/// Una pieza de una línea.
enum Piece {
    /// Texto sin espacios. `space`: el que lleva delante; `split`: se puede
    /// cortar la línea antes.
    Word { node: usize, text: String, w: f32, space: f32, split: bool },
    Box { frag: usize, space: f32, split: bool },
    Open { node: usize, space: f32 },
    Close { node: usize },
    Break { node: usize },
    Float { node: usize },
    Holder { node: usize },
}

/// Margen que se junta: lo mayor de los positivos y de los negativos.
type Margin = (f32, f32);
/// Solo espacios de los que se juntan; el fijo (`&nbsp;`) sí ocupa.
pub(super) fn blank(t: &str) -> bool { t.trim_matches([' ', '\n', '\t', '\r', '\u{c}']).is_empty() }
fn join(a: Margin, b: Margin) -> Margin { (a.0.max(b.0), a.1.min(b.1)) }
fn margin(v: f32) -> Margin { (v.max(0.0), v.min(0.0)) }
fn size(m: Margin) -> f32 { m.0 + m.1 }

const MOST_BOXES: usize = 120_000;
const DEEPEST: usize = 220;

pub struct Flow<'a> {
    elems: &'a [ElementData],
    fonts: &'a FontBook,
    /// Medidas de las imágenes ya descargadas, por dirección.
    dims: &'a HashMap<String, (u32, u32)>,
    viewport: (f32, f32),
    pub frags: Vec<Fragment>,
    /// Ancho mínimo y preferido del contenido de cada caja.
    sizes: Vec<Option<(f32, f32)>>,
    /// Margen de abajo que la última caja deja para su vecina.
    tail: Margin,
    /// Alto fijo de la caja que se está llenando, para los altos en %.
    inner: Option<f32>,
    depth: usize,
}

fn fin(v: f32) -> f32 { if v.is_finite() { v.clamp(-1.0e6, 1.0e6) } else { 0.0 } }

fn is_wide(c: char) -> bool { matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xffef) }

/// Reparto de `justify-content`: desplazamiento inicial y extra entre cajas.
fn spread(code: u8, free: f32, n: usize) -> (f32, f32) {
    let n = n as f32;
    match code {
        1 => (free / 2.0, 0.0),
        2 => (free, 0.0),
        3 if n > 1.0 => (0.0, free.max(0.0) / (n - 1.0)),
        4 => (free.max(0.0) / (n + 1.0), free.max(0.0) / (n + 1.0)),
        5 => (free.max(0.0) / n / 2.0, free.max(0.0) / n),
        _ => (0.0, 0.0),
    }
}

impl<'a> Flow<'a> {
    pub fn new(elems: &'a [ElementData], fonts: &'a FontBook, dims: &'a HashMap<String, (u32, u32)>, viewport: (f32, f32)) -> Self {
        Self { elems, fonts, dims, viewport, frags: Vec::new(), sizes: vec![None; elems.len()], tail: (0.0, 0.0), inner: None, depth: 0 }
    }

    /// Coloca el documento entero y devuelve su caja.
    pub fn document(&mut self) -> usize {
        let width = self.viewport.0;
        let root = self.lay(0, width, Some(self.viewport.1), Want { w: Some(width), ..Want::default() }, None);
        self.settle(root);
        root
    }

    // ---- medidas de una caja ----

    fn edges(&self, n: usize, room: f32) -> Edges {
        let e = &self.elems[n];
        let g = &e.style.layout;
        let pick = |px: [f32; 4], pct: [Option<f32>; 4], off: [f32; 4]| std::array::from_fn(|i| fin(pct[i].map_or(px[i], |p| room * p / 100.0 + off[i])));
        let cell = matches!(e.style.display, Display::Cell | Display::Row);
        Edges { m: if cell { [0.0; 4] } else { pick(e.style.margin, g.margin_pct, g.off.margin) }, p: pick(e.style.padding, g.pad_pct, g.off.pad), b: e.bws() }
    }

    /// Ancho pedido para el contenido.
    fn asked_width(&self, n: usize, room: Option<f32>, e: &Edges) -> Option<f32> {
        let s = &self.elems[n].style;
        let w = match s.layout.width_pct { Some(p) => room? * p / 100.0 + s.layout.off.width, None => s.width? };
        Some((w - if s.layout.border_box { e.across() } else { 0.0 }).max(0.0))
    }
    fn asked_height(&self, n: usize, room: Option<f32>, e: &Edges) -> Option<f32> {
        let s = &self.elems[n].style;
        let h = match s.layout.height_pct { Some(p) => room? * p / 100.0 + s.layout.off.height, None => s.height? };
        Some((h - if s.layout.border_box { e.down() } else { 0.0 }).max(0.0))
    }
    fn hold_width(&self, n: usize, room: f32, e: &Edges, w: f32) -> f32 {
        let g = &self.elems[n].style.layout;
        let inner = |v: f32| (v - if g.border_box { e.across() } else { 0.0 }).max(0.0);
        let most = g.max_pct.map(|p| room * p / 100.0 + g.off.max).or(g.max_width).map_or(f32::MAX, inner);
        let least = inner(g.min_pct.map_or(g.min_width, |p| room * p / 100.0 + g.off.min));
        w.min(most).max(least).max(0.0)
    }
    fn hold_height(&self, n: usize, e: &Edges, h: f32) -> f32 {
        let g = &self.elems[n].style.layout;
        let inner = |v: f32| (v - if g.border_box { e.down() } else { 0.0 }).max(0.0);
        h.min(g.max_height.map_or(f32::MAX, inner)).max(if g.min_height > 0.0 { inner(g.min_height) } else { 0.0 })
    }

    fn replaced(&self, n: usize) -> bool { matches!(self.elems[n].tag.as_str(), "img" | "svg" | "video" | "input" | "textarea" | "select" | "canvas") || matches!(self.elems[n].tag.as_str(), "button" | "iframe") && self.elems[n].children.is_empty() }

    /// Tiene medida propia y no se estira: una imagen sí, un campo o un botón no.
    pub(super) fn rigid(&self, n: usize) -> bool { self.replaced(n) && !self.control(n) }
    pub(super) fn control(&self, n: usize) -> bool { let e = &self.elems[n]; matches!(e.tag.as_str(), "button" | "select" | "textarea") || e.tag == "input" && !matches!(e.kind.as_str(), "checkbox" | "radio" | "range" | "image" | "color") }

    /// Medida propia de imágenes y controles.
    fn natural(&self, n: usize) -> (f32, f32) {
        let e = &self.elems[n];
        let f = e.font_key();
        let line = self.fonts.linespace(f);
        match e.tag.as_str() {
            "img" | "video" => match self.dims.get(&e.url) {
                Some(&(w, h)) => (w as f32, h as f32),
                None if e.tag == "video" => (300.0, 150.0),
                None if e.label.is_empty() => (0.0, 0.0),
                None => (self.fonts.measure(f, &e.label), line),
            },
            "svg" if e.view[2] <= 0.0 => (300.0, 150.0),
            "svg" => (e.view[2], e.view[3].max(0.0)),
            "canvas" => (e.view[2], e.view[3]),
            "iframe" => (300.0, 150.0),
            "select" => (e.choices.iter().map(|c| self.fonts.measure(f, &c.0)).fold(0.0, f32::max) + 28.0, line.max(18.0)),
            // `view` trae sus columnas y sus filas.
            "textarea" => (8.5 * e.view[2], e.style.layout.line.filter(|l| *l > 0.0).unwrap_or(line) * e.view[3]),
            "input" if matches!(e.kind.as_str(), "checkbox" | "radio") => (13.0, 13.0),
            "input" if e.kind == "range" => (129.0, 16.0),
            _ if matches!(e.kind.as_str(), "button" | "submit" | "reset") || e.tag == "button" => {
                (self.fonts.measure(f, if e.label.is_empty() { &e.value } else { &e.label }), line)
            }
            // Un campo mide lo que las letras que caben en él.
            _ => (e.style.layout.letters * e.style.size * 0.55, line),
        }
    }

    /// Contenido de una caja con medida propia: guarda la proporción.
    fn natural_box(&self, n: usize, w: Option<f32>, h: Option<f32>) -> (f32, f32) {
        let (iw, ih) = self.natural(n);
        let picture = matches!(self.elems[n].tag.as_str(), "img" | "svg" | "video" | "canvas") && !(self.elems[n].tag == "svg" && self.elems[n].view[2] <= 0.0);
        let ratio = self.elems[n].style.layout.ratio.or((picture && iw > 0.0 && ih > 0.0).then(|| iw / ih.max(0.01)));
        match (w, h, ratio) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some(r)) => (w, w / r),
            (None, Some(h), Some(r)) => (h * r, h),
            _ => (w.unwrap_or(iw), h.unwrap_or(ih)),
        }
    }

    fn inline(&self, n: usize) -> bool {
        let e = &self.elems[n];
        e.style.display == Display::Inline && !self.replaced(n) && e.style.float == Float::None && !e.absolute()
    }
    /// Caja que va dentro de una línea, entera.
    fn atomic(&self, n: usize) -> bool {
        let e = &self.elems[n];
        e.style.float == Float::None && !e.absolute()
            && (matches!(e.style.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid) || self.replaced(n) && !matches!(e.style.display, Display::Block | Display::Flex | Display::Grid | Display::Table))
    }
    fn blocky(&self, n: usize) -> bool { !self.inline(n) && !self.atomic(n) || self.inline(n) && self.holds_block(n, 0) }
    /// Un enlace o un `span` con bloques dentro se comporta como un bloque.
    fn holds_block(&self, n: usize, depth: usize) -> bool {
        depth < 24 && self.elems[n].children.iter().any(|c| match c {
            Child::Elem(c) => {
                let e = &self.elems[*c];
                !e.gone() && !e.absolute() && e.style.float == Float::None && !self.atomic(*c) && (!self.inline(*c) || self.holds_block(*c, depth + 1))
            }
            Child::Text(_) => false,
        })
    }
    /// ¿Empieza un contexto propio? Los flotantes y los márgenes no lo cruzan.
    fn own_context(&self, n: usize) -> bool {
        let e = &self.elems[n];
        n == 0 || e.style.layout.overflow_hidden || e.style.float != Float::None || e.absolute() || self.atomic(n)
            || matches!(e.style.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid | Display::Table | Display::Cell | Display::InlineBlock)
    }

    // ---- anchos mínimo y preferido ----

    /// Con relleno, borde y margen.
    fn outer_sizes(&mut self, n: usize) -> (f32, f32) {
        let e = self.edges(n, 0.0);
        let extra = e.across() + e.m[1] + e.m[3];
        let (lo, hi) = self.content_sizes(n);
        (lo + extra, hi + extra)
    }

    fn content_sizes(&mut self, n: usize) -> (f32, f32) {
        if let Some(s) = self.sizes[n] { return s; }
        if self.depth > DEEPEST { return (0.0, 0.0); }
        self.depth += 1;
        let elems = self.elems;
        let e = self.edges(n, 0.0);
        let s = &elems[n].style;
        let sizes = if let Some(w) = self.asked_width(n, None, &e) {
            // Una imagen con tope en % puede encoger, diga lo que diga su ancho.
            (if self.replaced(n) && s.layout.max_pct.is_some() { 0.0 } else { w }, w)
        } else if self.replaced(n) {
            let (w, _) = self.natural_box(n, None, self.asked_height(n, None, &e));
            // Un campo o una imagen en % puede encoger del todo.
            (if s.layout.width_pct.is_some() || s.layout.max_pct.is_some() { 0.0 } else { w }, w)
        } else {
            match s.display {
                Display::Flex | Display::InlineFlex => self.flex_sizes(n),
                Display::Grid | Display::InlineGrid => self.grid_sizes(n),
                Display::Table => {
                    let t = self.table(n);
                    let gaps = t.spacing * (t.columns.len() as f32 + 1.0);
                    (t.columns.iter().map(|c| c.0).sum::<f32>() + gaps, t.columns.iter().map(|c| c.1).sum::<f32>() + gaps)
                }
                _ => self.flow_sizes(n, &elems[n].children),
            }
        };
        let sizes = (self.hold_width(n, 0.0, &e, sizes.0), if s.layout.max_pct.is_some() { sizes.1 } else { self.hold_width(n, 0.0, &e, sizes.1) });
        let sizes = (fin(sizes.0), fin(sizes.1).max(fin(sizes.0)));
        // `width` o `min-width: max-content`: ni quien la contiene la puede encoger.
        let sizes = if s.layout.by.contains(&2) { (sizes.1, sizes.1) } else if s.layout.by[0] == 1 { (sizes.0, sizes.0) } else { sizes };
        self.depth -= 1;
        self.sizes[n] = Some(sizes);
        sizes
    }

    fn flow_sizes(&mut self, n: usize, children: &[Child]) -> (f32, f32) {
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        let mut at = 0;
        while at < children.len() {
            let end = self.run_end(children, at);
            if end == at {
                if let Child::Elem(c) = &children[at] {
                    if !self.elems[*c].absolute() && !self.elems[*c].gone() {
                        let s = self.outer_sizes(*c);
                        (lo, hi) = (lo.max(s.0), hi.max(s.1));
                    }
                }
                at += 1;
                continue;
            }
            let mut pieces = Vec::new();
            self.pieces(n, &children[at..end], &mut pieces, &mut 0.0, true);
            let (mut line, mut word) = (0.0f32, 0.0f32);
            let whole = self.elems[n].style.layout.nowrap;
            for p in &pieces {
                let keep = whole && matches!(p, Piece::Box { .. });
                let mut least = None;
                let (w, space, split) = match p {
                    Piece::Word { w, space, split, .. } => (*w, *space, *split),
                    Piece::Box { frag, space, split } => { least = Some((*frag >> 32) as f32 / 64.0); ((*frag as u32) as f32 / 64.0, *space, *split) }
                    Piece::Open { node, space } => { let e = self.edges(*node, 0.0); (e.m[3] + e.b[3] + e.p[3], *space, false) }
                    Piece::Close { node } => { let e = self.edges(*node, 0.0); (e.m[1] + e.b[1] + e.p[1], 0.0, false) }
                    Piece::Break { .. } => { (line, word) = (0.0, 0.0); continue; }
                    Piece::Float { node } => {
                        let s = self.outer_sizes(*node);
                        lo = lo.max(s.0);
                        (s.1, 0.0, false)
                    }
                    Piece::Holder { .. } => continue,
                };
                line += if line > 0.0 { space } else { 0.0 } + w;
                let w = least.unwrap_or(w);
                word = if split && !keep { w } else { word + space + w };
                lo = lo.max(if split && !keep { w } else { word.min(line) });
                hi = hi.max(line);
            }
            at = end;
        }
        (lo, hi)
    }

    // ---- caja ----

    fn push(&mut self, f: Fragment) -> usize { self.frags.push(f); self.frags.len() - 1 }
    fn put(&mut self, parent: usize, child: usize, x: f32, y: f32) {
        (self.frags[child].x, self.frags[child].y) = (fin(x), fin(y));
        self.frags[parent].children.push(child);
    }

    /// Coloca la caja `n` en un hueco de ancho `room`. `at`: los flotantes del
    /// contexto y dónde queda la esquina del margen de la caja dentro de él.
    fn lay(&mut self, n: usize, room: f32, tall: Option<f32>, want: Want, at: Option<(&mut Floats, f32, f32)>) -> usize {
        let elems = self.elems;
        let e = self.edges(n, room);
        let s = &elems[n].style;
        let mark = self.push(Fragment { node: n, ..Fragment::default() });
        self.tail = (0.0, 0.0);
        if self.frags.len() > MOST_BOXES || self.depth > DEEPEST { return mark; }
        self.depth += 1;
        let free = (room - e.m[1] - e.m[3] - e.across()).max(0.0);
        let replaced = self.replaced(n);
        let table = s.display == Display::Table;
        let mut height = want.h.map(|h| (h - e.down()).max(0.0)).or_else(|| self.asked_height(n, tall, &e).map(|h| self.hold_height(n, &e, h)));
        let asked = self.asked_width(n, Some(room), &e);
        let width = match want.w {
            Some(w) => (w - e.across()).max(0.0),
            None => {
                let w = match asked {
                    Some(w) => w,
                    None if s.layout.by[0] != 0 && !replaced => { let (lo, hi) = self.content_sizes(n); match s.layout.by[0] { 1 => lo, 2 => hi, _ => hi.min(free.max(lo)) } }
                    None if replaced => {
                        let (w, _) = self.natural_box(n, None, height);
                        if matches!(elems[n].tag.as_str(), "img" | "video" | "svg" | "canvas" | "iframe") { w } else { w.min(free) }
                    }
                    None if want.shrink || table || self.own_width(n) => {
                        let (lo, hi) = self.content_sizes(n);
                        hi.min(free.max(lo))
                    }
                    None => free,
                };
                let w = self.hold_width(n, room, &e, w);
                if table && asked.is_some() { w.max(self.content_sizes(n).0) } else { w }
            }
        };
        if height.is_none() && !replaced { height = s.layout.ratio.map(|r| width / r); }
        let mut tail = (0.0, 0.0);
        // El documento mide lo que su contenido, pero `height: 100%` dentro de él es
        // el alto de la ventana.
        let height_in = if n == 0 { tall } else { height };
        let content = if replaced {
            self.natural_box(n, Some(width), height).1
        } else {
            match s.display {
                Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid => {
                    let go = |s: &mut Self, h: Option<f32>| if matches!(s.elems[n].style.display, Display::Grid | Display::InlineGrid) { s.grid(mark, n, width, h) } else { s.flex(mark, n, width, h) };
                    let used = go(self, height);
                    // Con un alto mínimo que no se llena, lo de dentro se reparte en él.
                    let least = self.hold_height(n, &e, used);
                    if height.is_none() && least > used + 0.5 { self.frags[mark].children.clear(); go(self, Some(least)) } else { used }
                }
                Display::Table => self.lay_table(mark, n, width, height),
                _ => {
                    // Un elemento de flex, rejilla o tabla también: sus márgenes no salen.
                    let own = at.is_none() || self.own_context(n);
                    let mut mine = Floats::default();
                    let (floats, ox, oy) = match at {
                        Some((f, x, y)) if !own => (f, x + e.m[3] + e.b[3] + e.p[3], y + e.m[0] + e.b[0] + e.p[0]),
                        _ => (&mut mine, 0.0, 0.0),
                    };
                    let open_top = !own && e.p[0] == 0.0 && e.b[0] == 0.0;
                    let open_low = !own && e.p[2] == 0.0 && e.b[2] == 0.0 && height.is_none();
                    let (mut h, low) = self.flow(mark, n, &elems[n].children, width, height_in, floats, (ox, oy), open_top);
                    if own { h = h.max(floats.below(0.0, 3) - oy) }
                    if open_low && h + 0.5 >= s.layout.min_height { tail = low } else { h += size(low).max(-h) }
                    h
                }
            }
        };
        if s.layout.dots && s.layout.overflow_hidden { self.dot(mark, n, width) }
        let ch = height.unwrap_or_else(|| self.hold_height(n, &e, content));
        let f = &mut self.frags[mark];
        (f.cw, f.ch, f.m) = (fin(width), fin(ch), e.m);
        (f.left, f.top) = (e.m[3] + e.b[3] + e.p[3], e.m[0] + e.b[0] + e.p[0]);
        (f.w, f.h) = (f.cw + e.across() + e.m[1] + e.m[3], f.ch + e.down() + e.m[0] + e.m[2]);
        if elems[n].tag == "button" { self.middle(mark, content) }
        self.tail = tail;
        self.depth -= 1;
        mark
    }

    /// Acaba en puntos suspensivos las líneas que no caben.
    fn dot(&mut self, mark: usize, n: usize, width: f32) {
        let kids = self.frags[mark].children.clone();
        let mut full: Vec<f32> = Vec::new();
        for c in kids {
            let (x, y, w) = (self.frags[c].x, self.frags[c].y, self.frags[c].w);
            if full.iter().any(|l| (l - y).abs() < 1.0) && x > 0.0 { self.frags[c].text = self.frags[c].text.take().map(|_| String::new()); self.frags[c].w = 0.0; continue }
            if x + w <= width + 0.5 { continue }
            let node = self.frags[c].node;
            let Some(text) = self.frags[c].text.clone() else { continue };
            let f = self.elems[node].font_key();
            let room = width - x - self.fonts.measure(self.elems[n].font_key(), "…");
            let mut keep = 0;
            for (i, ch) in text.char_indices() { let end = i + ch.len_utf8(); if self.fonts.measure(f, &text[..end]) > room { break } keep = end }
            let cut = format!("{}…", text[..keep].trim_end());
            self.frags[c].w = self.fonts.measure(f, &cut);
            self.frags[c].text = Some(cut);
            full.push(y);
        }
    }

    /// Cajas que miden lo que su contenido aunque haya más sitio.
    fn own_width(&self, n: usize) -> bool {
        let e = &self.elems[n];
        e.style.float != Float::None || matches!(e.style.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid) || e.tag == "button"
    }

    /// Los botones centran su contenido a lo alto.
    fn middle(&mut self, f: usize, content: f32) {
        let extra = (self.frags[f].ch - content) / 2.0;
        if extra > 0.5 { for c in self.frags[f].children.clone() { self.frags[c].y += extra } }
    }

    /// Cambia el alto de una caja ya colocada y reparte el sitio nuevo.
    fn stretch(&mut self, f: usize, tall: f32) {
        let n = self.frags[f].node;
        if self.frags[f].anon || self.frags[f].text.is_some() { return; }
        let e = self.edges(n, 0.0);
        let old = self.frags[f].ch;
        let new = self.hold_height(n, &e, (tall - (self.frags[f].h - old)).max(0.0));
        let extra = new - old;
        if extra.abs() < 0.05 { return; }
        self.frags[f].ch = new;
        self.frags[f].h += extra;
        if self.elems[n].tag == "button" { return self.middle(f, old); }
        let g = &self.elems[n].style.layout;
        if !matches!(self.elems[n].style.display, Display::Flex | Display::InlineFlex) { return; }
        let kids: Vec<usize> = self.frags[f].children.iter().copied().filter(|c| !self.frags[*c].holder).collect();
        if g.column {
            let grow = |s: &Self, c: usize| if s.frags[c].anon { 0.0 } else { s.elems[s.frags[c].node].style.layout.flex_grow };
            let total: f32 = kids.iter().map(|c| grow(self, *c)).sum();
            let (first, between) = if total > 0.0 { (0.0, 0.0) } else { spread(g.justify, extra, kids.len()) };
            let mut push = first;
            for c in kids {
                self.frags[c].y += push;
                if total > 0.0 {
                    let more = extra * grow(self, c) / total;
                    let h = self.frags[c].h;
                    self.stretch(c, h + more);
                    push += more;
                }
                push += between;
            }
        } else if !g.wrap {
            for c in kids {
                let own = &self.elems[self.frags[c].node].style;
                let align = choose(if self.frags[c].anon { 0 } else { own.layout.align_self }, g.items);
                match align {
                    0 if own.height.is_none() && own.layout.height_pct.is_none() => { let h = self.frags[c].h; self.stretch(c, h.max(new)) }
                    1 => self.frags[c].y += extra / 2.0,
                    2 => self.frags[c].y += extra,
                    _ => {}
                }
            }
        }
    }

    // ---- bloques ----

    /// Final del tramo de contenido en línea que empieza en `at`; igual a `at`
    /// si ahí hay un bloque.
    fn run_end(&self, children: &[Child], at: usize) -> usize {
        let mut end = at;
        let mut real = false;
        for (i, c) in children.iter().enumerate().skip(at) {
            match c {
                Child::Text(t) => { if !blank(t) { real = true } }
                Child::Elem(c) => {
                    let e = &self.elems[*c];
                    if e.gone() || e.absolute() || e.style.float != Float::None { if i == at { real = true } } else if self.blocky(*c) { break } else { real = true }
                }
            }
            end = i + 1;
        }
        // Solo espacios entre dos bloques: no hay línea.
        if !real { return at; }
        end
    }

    /// Margen de arriba de un bloque, junto con el de su primer hijo.
    fn top_margin(&self, n: usize, room: f32, depth: usize) -> Margin {
        let e = self.edges(n, room);
        let mut own = margin(e.m[0]);
        if depth > 40 || self.own_context(n) || e.p[0] > 0.0 || e.b[0] > 0.0 || self.replaced(n) { return own; }
        let kids = &self.elems[n].children;
        for (i, c) in kids.iter().enumerate() {
            match c {
                Child::Text(t) if blank(t) => continue,
                Child::Text(_) => return own,
                Child::Elem(c) => {
                    let ce = &self.elems[*c];
                    if ce.gone() || ce.absolute() || ce.style.float != Float::None || self.inline(*c) && self.hollow(*c, depth + 1) { continue; }
                    if self.run_end(kids, i) != i || ce.style.layout.clear != 0 { return own; }
                    own = join(own, self.top_margin(*c, room, depth + 1));
                    // Un bloque vacío junta también el de abajo, y sigue el próximo.
                    if !self.hollow(*c, depth + 1) { return own }
                    own = join(own, margin(self.edges(*c, room).m[2]));
                }
            }
        }
        own
    }

    /// No ocupa nada ni lleva dentro nada que ocupe.
    fn hollow(&self, n: usize, depth: usize) -> bool {
        let (e, g) = (self.edges(n, 0.0), &self.elems[n].style.layout);
        let flat = if self.inline(n) { [1, 3].iter().all(|i| e.p[*i] == 0.0 && e.b[*i] == 0.0 && e.m[*i] == 0.0) } else { e.p[0] + e.p[2] + e.b[0] + e.b[2] == 0.0 && self.elems[n].style.height.is_none_or(|h| h == 0.0) && g.height_pct.is_none() && g.min_height == 0.0 && g.ratio.is_none() };
        depth < 40 && flat && !self.own_context(n) && !self.replaced(n) && self.elems[n].tag != "br"
            && self.elems[n].children.iter().all(|c| match c { Child::Text(t) => blank(t), Child::Elem(c) => { let e = &self.elems[*c]; e.gone() || e.absolute() || e.style.float != Float::None || self.hollow(*c, depth + 1) } })
    }

    /// Bloques uno debajo de otro y líneas entre ellos. Devuelve el alto y el
    /// margen que queda por debajo.
    #[allow(clippy::too_many_arguments)]
    fn flow(&mut self, mark: usize, n: usize, children: &[Child], width: f32, tall: Option<f32>, floats: &mut Floats, at: (f32, f32), open_top: bool) -> (f32, Margin) {
        let old = std::mem::replace(&mut self.inner, tall);
        let out = self.flow_in(mark, n, children, width, tall, floats, at, open_top);
        self.inner = old;
        out
    }
    #[allow(clippy::too_many_arguments)]
    fn flow_in(&mut self, mark: usize, n: usize, children: &[Child], width: f32, tall: Option<f32>, floats: &mut Floats, (ox, oy): (f32, f32), open_top: bool) -> (f32, Margin) {
        let elems = self.elems;
        let mut y = 0.0f32;
        let mut last: Margin = (0.0, 0.0);
        let mut start = true;
        let mut at = 0;
        while at < children.len() {
            if self.frags.len() > MOST_BOXES { break; }
            let end = self.run_end(children, at);
            if end > at {
                let begin = y + size(last);
                let used = self.lines(mark, n, &children[at..end], width, begin, floats, (ox, oy));
                if used > 0.0 { (y, last, start) = (begin + used, (0.0, 0.0), false) }
                at = end;
                continue;
            }
            let Child::Elem(c) = &children[at] else { at += 1; continue };
            let c = *c;
            at += 1;
            let ce = &elems[c];
            if ce.gone() { continue; }
            // El primer margen de una caja abierta ya lo ha puesto quien la contiene.
            let hoisted = start && open_top;
            let own_top = self.top_margin(c, width, 0);
            let above = if hoisted { (0.0, 0.0) } else { join(last, own_top) };
            let mut top = y + size(above);
            if ce.style.layout.clear != 0 {
                let low = floats.below(oy + top, ce.style.layout.clear) - oy;
                if low > top { top = low }
            }
            let (mut x, mut room) = (0.0, width);
            if self.own_context(c) && !floats.all.is_empty() {
                // Una caja con contexto propio no se mete bajo los flotantes.
                let need = self.outer_sizes(c).0.min(width);
                loop {
                    let (l, r) = floats.gap(oy + top, 1.0, ox, ox + width);
                    (x, room) = (l - ox, r - l);
                    if room + 0.5 >= need { break; }
                    match floats.next(oy + top) { Some(b) => top = b - oy, None => break }
                }
            }
            let e = self.edges(c, width);
            let f = self.lay(c, room, tall, Want::default(), Some((floats, ox + x, oy + top - e.m[0])));
            let mut tail = self.tail;
            // Los verticales ya están contados: la caja se queda sin ellos.
            {
                let f = &mut self.frags[f];
                f.top -= f.m[0];
                f.h -= f.m[0] + f.m[2];
                (f.m[0], f.m[2]) = (0.0, 0.0);
            }
            let slack = room - self.frags[f].w;
            let auto = ce.style.layout.auto_margin;
            let shift = match (auto[3], auto[1]) {
                (true, true) => slack.max(0.0) / 2.0,
                (true, false) => slack.max(0.0),
                (false, false) if self.narrow(c) => self.legacy(n, slack),
                _ => 0.0,
            };
            self.put(mark, f, x + shift, top);
            let h = self.frags[f].h;
            tail = join(tail, margin(e.m[2]));
            if h <= 0.0 && !self.own_context(c) {
                // Caja vacía: sus márgenes se juntan y no ocupa.
                last = join(if hoisted { own_top } else { above }, tail);
                if hoisted { last = (0.0, 0.0) }
                continue;
            }
            (y, last, start) = (top + h, tail, false);
        }
        (y, last)
    }

    /// `<center>` y `align` mueven también las cajas estrechas.
    fn legacy(&self, n: usize, slack: f32) -> f32 {
        let e = &self.elems[n];
        match (e.moves, e.style.align) {
            (true, Align::Center) => slack.max(0.0) / 2.0,
            (true, Align::Right) => slack.max(0.0),
            _ => 0.0,
        }
    }
    fn narrow(&self, c: usize) -> bool {
        let s = &self.elems[c].style;
        s.display == Display::Table || s.width.is_some() || s.layout.width_pct.is_some() || s.layout.max_width.is_some()
    }

    // ---- líneas ----

    /// Aplana el contenido en línea. Con `measure`, las cajas no se colocan:
    /// su ancho preferido viaja en `frag`, en 1/64 de píxel.
    fn pieces(&mut self, n: usize, children: &[Child], out: &mut Vec<Piece>, space: &mut f32, measure: bool) {
        let elems = self.elems;
        for c in children {
            match c {
                Child::Text(raw) => self.words(n, raw, out, space),
                Child::Elem(c) => {
                    let c = *c;
                    let e = &elems[c];
                    if e.gone() { continue; }
                    if e.absolute() { out.push(Piece::Holder { node: c }); continue; }
                    if e.style.float != Float::None { out.push(Piece::Float { node: c }); continue; }
                    if e.tag == "br" { out.push(Piece::Break { node: c }); *space = 0.0; continue; }
                    if e.tag == "wbr" { continue; }
                    if self.inline(c) && !self.holds_block(c, 0) {
                        if self.depth > DEEPEST { continue; }
                        self.depth += 1;
                        out.push(Piece::Open { node: c, space: 0.0 });
                        self.pieces(c, &e.children, out, space, measure);
                        out.push(Piece::Close { node: c });
                        self.depth -= 1;
                        continue;
                    }
                    // Para medir: el mínimo y el preferido, en 1/64 de punto.
                    let frag = if measure { let s = self.outer_sizes(c); (((s.0 * 64.0) as u32 as usize) << 32) | (s.1 * 64.0) as u32 as usize } else { usize::MAX - c };
                    out.push(Piece::Box { frag, space: std::mem::take(space).abs(), split: true });
                }
            }
        }
    }

    fn words(&self, n: usize, raw: &str, out: &mut Vec<Piece>, space: &mut f32) {
        let e = &self.elems[n];
        if e.style.size <= 0.0 { return; }
        let f = e.font_key();
        let gap = self.fonts.measure(f, " ");
        if e.style.layout.pre {
            let kind = e.style.layout.pre_kind;
            for (i, line) in raw.split('\n').enumerate() {
                if i > 0 { out.push(Piece::Break { node: n }); *space = 0.0; }
                if line.is_empty() { continue; }
                if kind > 0 {
                    // Se parte por los espacios; los del principio de una línea se ven.
                    let mut rest = line;
                    let mut first = i > 0;
                    while !rest.is_empty() {
                        let word = rest.trim_start_matches([' ', '\t', '\r']);
                        let blank = rest.len() - word.len();
                        let end = word.find([' ', '\t', '\r']).unwrap_or(word.len());
                        let show = first && kind == 1;
                        let text = if show { format!("{}{}", " ".repeat(blank), &word[..end]) } else { word[..end].to_owned() };
                        let before = if blank == 0 || first { 0.0 } else if kind == 1 { gap * blank as f32 } else { gap };
                        if text.is_empty() { *space = before.max(*space); break }
                        let w = self.fonts.measure(f, &text);
                        let before = before.max(std::mem::take(space).abs());
                        out.push(Piece::Word { node: n, text, w, space: before, split: before > 0.0 });
                        (rest, first) = (&word[end..], false);
                    }
                    continue;
                }
                let text = line.replace('\t', "    ").replace('\r', "");
                let w = self.fonts.measure(f, &text);
                out.push(Piece::Word { node: n, text, w, space: 0.0, split: false });
            }
            return;
        }
        let mut word = String::new();
        // Tras un guion o entre ideogramas también se puede cortar.
        let mut split = false;
        let flush = |word: &mut String, split: bool, space: &mut f32, out: &mut Vec<Piece>| {
            if word.is_empty() { return; }
            let text = std::mem::take(word);
            let w = self.fonts.measure(f, &text);
            let space = std::mem::take(space);
            out.push(Piece::Word { node: n, text, w, split: split || space > 0.0, space: space.abs() });
        };
        for ch in raw.chars() {
            if matches!(ch, ' ' | '\n' | '\t' | '\r' | '\u{c}') {
                flush(&mut word, split, space, out);
                // El espacio es de quien lo escribe: si no parte líneas, por ahí no se corta.
                split = false;
                if *space <= 0.0 { *space = if e.style.layout.nowrap { -gap } else { gap } }
            } else if ch == '\u{200b}' || ch == '\u{ad}' {
                flush(&mut word, split, space, out);
                split = !e.style.layout.nowrap;
            } else if is_wide(ch) {
                flush(&mut word, split, space, out);
                word.push(ch);
                flush(&mut word, !e.style.layout.nowrap, space, out);
                split = !e.style.layout.nowrap;
            } else {
                word.push(ch);
                if ch == '-' && word.chars().count() > 2 {
                    flush(&mut word, split, space, out);
                    split = !e.style.layout.nowrap;
                }
            }
        }
        flush(&mut word, split, space, out);
    }

    /// Alto de línea de una caja y lo que queda por encima de la base.
    fn leading(&self, n: usize) -> (f32, f32) {
        let e = &self.elems[n];
        let f = e.font_key();
        let h = e.style.layout.line.filter(|l| *l >= 0.0).unwrap_or_else(|| self.fonts.linespace(f));
        (h, self.fonts.baseline(f, h))
    }

    /// La base de una caja metida en una línea: la de su último texto.
    fn base_of(&self, f: usize, depth: usize) -> Option<f32> {
        let b = &self.frags[f];
        if b.text.is_some() { return Some(b.y + self.fonts.baseline(self.elems[b.node].font_key(), b.h)); }
        if depth > 40 || !b.anon && self.elems[b.node].style.layout.overflow_hidden { return None; }
        if !b.anon && self.elems[b.node].style.display == Display::Table {
            // Si ninguna celda de la primera fila va por su base, vale el pie de la fila.
            let row = b.children.iter().map(|c| &self.frags[*c]).find(|r| r.node == b.node || self.elems[r.node].style.display == Display::Row);
            if let Some(r) = row { if r.children.iter().all(|c| matches!(self.elems[self.frags[*c].node].style.layout.valign, 1 | 2 | 6)) { return Some(b.y + b.top + r.y + r.h) } }
        }
        let flex = !b.anon && matches!(self.elems[b.node].style.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid);
        // Una imagen se apoya en su borde de abajo.
        let one = |c: &usize| {
            let f = &self.frags[*c];
            if f.holder { return None }
            if f.text.is_none() && !f.anon && self.replaced(f.node) && !self.control(f.node) && (flex || self.atomic(f.node)) { return Some(f.y + f.h - if flex { f.m[2] } else { 0.0 }) }
            self.base_of(*c, depth + 1)
        };
        // En una caja flexible manda lo primero; en las demás, la última línea.
        if flex { b.children.iter().find_map(one) } else { b.children.iter().rev().find_map(one) }.map(|v| b.y + b.top + v)
    }

    /// Reparte contenido en línea a partir de `y0` y devuelve el alto usado.
    #[allow(clippy::too_many_arguments)]
    fn lines(&mut self, mark: usize, n: usize, children: &[Child], width: f32, y0: f32, floats: &mut Floats, (ox, oy): (f32, f32)) -> f32 {
        let mut pieces = Vec::new();
        self.pieces(n, children, &mut pieces, &mut 0.0, false);
        let style = &self.elems[n].style;
        let (keep, align, chop) = (style.layout.nowrap, style.align, style.layout.break_word);
        let (strut, _) = self.leading(n);
        let mut line: Vec<(f32, f32, usize)> = Vec::new(); // x, ancho, pieza
        let mut open: Vec<(usize, f32)> = Vec::new();
        let mut late: Vec<usize> = Vec::new();
        let (mut y, mut used) = (y0, 0.0f32);
        // Un trozo puede partirse: la cola vuelve a la lista.
        let mut i = 0;
        let mut empty = true;
        let (mut l, mut r) = floats.gap(oy + y, strut, ox, ox + width);
        // Último sitio donde se podía cortar: piezas puestas, ancho y pieza.
        let mut cutter: Option<(usize, f32, usize)> = None;
        while i < pieces.len() {
            let room = r - l;
            match &pieces[i] {
                Piece::Holder { node } => {
                    let node = *node;
                    let f = self.push(Fragment { node, holder: true, ..Fragment::default() });
                    self.put(mark, f, l - ox + used, y);
                    i += 1;
                }
                Piece::Float { node } => {
                    let node = *node;
                    let need = self.outer_sizes(node).1.min(width);
                    if !empty && used + need > room + 0.5 { late.push(node) } else {
                        self.float(mark, node, width, y, floats, (ox, oy));
                        (l, r) = floats.gap(oy + y, strut, ox, ox + width);
                    }
                    i += 1;
                }
                Piece::Break { node } => {
                    let node = *node;
                    let blank = self.leading(node).0;
                    let h = self.close_line(mark, n, &pieces, &mut line, &mut open, l - ox, room, used, y, align, strut);
                    y += if empty { blank } else { h };
                    if let Some(last) = self.frags[mark].children.last().copied() { let b = &mut self.frags[last].breaks; *b = b.saturating_add(1).min(3) }
                    (used, empty, cutter) = (0.0, true, None);
                    for f in std::mem::take(&mut late) { self.float(mark, f, width, y, floats, (ox, oy)) }
                    (l, r) = floats.gap(oy + y, strut, ox, ox + width);
                    i += 1;
                }
                Piece::Open { node, .. } => {
                    let e = self.edges(*node, width);
                    line.push((used, 0.0, i));
                    used += e.m[3] + e.b[3] + e.p[3];
                    i += 1;
                }
                Piece::Close { node } => {
                    let e = self.edges(*node, width);
                    line.push((used, 0.0, i));
                    used += e.b[1] + e.p[1] + e.m[1];
                    i += 1;
                }
                Piece::Word { .. } | Piece::Box { .. } => {
                    if let Piece::Box { frag, .. } = &mut pieces[i] {
                        if *frag > usize::MAX / 2 {
                            let c = usize::MAX - *frag;
                            let f = self.lay(c, width, self.inner, Want { shrink: true, ..Want::default() }, None);
                            *frag = f;
                        }
                    }
                    let (w, space, split) = match &pieces[i] {
                        Piece::Word { w, space, split, .. } => (*w, *space, *split),
                        Piece::Box { frag, space, split } => (self.frags[*frag].w, *space, *split),
                        _ => unreachable!(),
                    };
                    let space = if empty { 0.0 } else { space };
                    let own_keep = matches!(pieces[i], Piece::Box { .. }) && keep;
                    if used + space + w > room + 0.1 {
                        if !empty && split && !own_keep {
                            let h = self.close_line(mark, n, &pieces, &mut line, &mut open, l - ox, room, used, y, align, strut);
                            y += h;
                            (used, empty, cutter) = (0.0, true, None);
                            for f in std::mem::take(&mut late) { self.float(mark, f, width, y, floats, (ox, oy)) }
                            (l, r) = floats.gap(oy + y, strut, ox, ox + width);
                            continue;
                        }
                        if let (false, Some((keep, w, at))) = (empty || split || own_keep, cutter.take()) {
                            // Va pegada a lo anterior: baja todo desde el último corte.
                            line.truncate(keep);
                            let h = self.close_line(mark, n, &pieces, &mut line, &mut open, l - ox, room, w, y, align, strut);
                            y += h;
                            (used, empty, i) = (0.0, true, at);
                            for f in std::mem::take(&mut late) { self.float(mark, f, width, y, floats, (ox, oy)) }
                            (l, r) = floats.gap(oy + y, strut, ox, ox + width);
                            continue;
                        }
                        if empty && room + 0.5 < width {
                            // No cabe al lado de los flotantes: más abajo.
                            if let Some(b) = floats.next(oy + y) {
                                y = b - oy;
                                (l, r) = floats.gap(oy + y, strut, ox, ox + width);
                                continue;
                            }
                        }
                        if chop && !matches!(&pieces[i], Piece::Word { node, .. } if self.elems[*node].style.layout.nowrap) && used + space < room {
                            if let Some(tail) = self.cut(&mut pieces[i], room - used - space) { pieces.insert(i + 1, tail) }
                        }
                    }
                    let w = match &pieces[i] { Piece::Word { w, .. } => *w, _ => w };
                    if split && !empty && !own_keep {
                        // Los elementos que se abren justo antes bajan con ella.
                        let mut back = line.len();
                        while back > 0 && matches!(pieces[line[back - 1].2], Piece::Open { .. }) { back -= 1 }
                        cutter = Some(if back < line.len() { (back, line[back].0, line[back].2) } else { (back, used, i) });
                    }
                    line.push((used + space, w, i));
                    used += space + w;
                    empty = false;
                    i += 1;
                }
            }
        }
        let room = r - l;
        if !empty { y += self.close_line(mark, n, &pieces, &mut line, &mut open, l - ox, room, used, y, align, strut) }
        else if !line.is_empty() { self.close_line(mark, n, &pieces, &mut line, &mut open, l - ox, room, used, y, align, 0.0); }
        for f in late { self.float(mark, f, width, y, floats, (ox, oy)) }
        y - y0
    }

    /// Parte una palabra más ancha que el hueco; devuelve lo que sobra.
    fn cut(&self, piece: &mut Piece, room: f32) -> Option<Piece> {
        let Piece::Word { node, text, w, .. } = piece else { return None };
        let f = self.elems[*node].font_key();
        let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        // Siempre queda al menos una letra en cada lado.
        let fit = ends[..ends.len().saturating_sub(1)].partition_point(|e| self.fonts.measure(f, &text[..*e]) <= room).max(1);
        let at = *ends.get(fit - 1).filter(|e| **e < text.len())?;
        let rest = text.split_off(at);
        *w = self.fonts.measure(f, text);
        let width = self.fonts.measure(f, &rest);
        Some(Piece::Word { node: *node, text: rest, w: width, space: 0.0, split: true })
    }

    fn float(&mut self, mark: usize, node: usize, width: f32, y: f32, floats: &mut Floats, (ox, oy): (f32, f32)) {
        let f = self.lay(node, width, self.inner, Want { shrink: true, ..Want::default() }, None);
        let (w, h) = (self.frags[f].w, self.frags[f].h);
        let left = self.elems[node].style.float == Float::Left;
        // Nunca por encima de un flotante anterior.
        let mut top = floats.all.iter().map(|f| f.2).fold(oy + y, f32::max);
        top = floats.below(top, self.elems[node].style.layout.clear);
        let x = loop {
            let (l, r) = floats.gap(top, h.max(1.0), ox, ox + width);
            if r - l + 0.5 >= w { break if left { l } else { r - w }; }
            match floats.next(top) { Some(b) => top = b, None => break if left { l } else { r - w } }
        };
        if w > 0.0 && h > 0.0 { floats.all.push((x, x + w, top, top + h, left)) }
        self.put(mark, f, x - ox, top - oy);
    }

    /// Coloca las piezas de una línea y devuelve su alto.
    #[allow(clippy::too_many_arguments)]
    fn close_line(&mut self, mark: usize, n: usize, pieces: &[Piece], line: &mut Vec<(f32, f32, usize)>, open: &mut Vec<(usize, f32)>, x0: f32, room: f32, used: f32, y: f32, align: Align, strut: f32) -> f32 {
        let line = std::mem::take(line);
        let (mut up, mut down) = if strut > 0.0 { let (h, b) = self.leading(n); (b, h - b) } else { (0.0, 0.0) };
        let mut edge = 0.0f32;
        // Cuánto sube cada pieza respecto a la base de la línea.
        let raise = |s: &Self, node: usize| -> f32 {
            let e = &s.elems[node];
            match e.style.layout.valign { 7 => e.style.size * 0.4, 8 => -e.style.size * 0.2, _ => 0.0 }
        };
        // Lo que sube cada pieza: lo suyo y lo de todos los elementos donde está.
        let mut held: Vec<(usize, f32)> = open.iter().map(|o| (o.0, raise(self, o.0))).collect();
        let mut lifts: HashMap<usize, f32> = HashMap::new();
        for &(_, _, i) in &line {
            match &pieces[i] {
                Piece::Open { node, .. } => held.push((*node, raise(self, *node))),
                Piece::Close { node } => if let Some(k) = held.iter().rposition(|h| h.0 == *node) { held.remove(k); },
                _ => { let all: f32 = held.iter().map(|h| h.1).sum(); if all != 0.0 { lifts.insert(i, all); } }
            }
        }
        let lift_of = |i: usize| lifts.get(&i).copied().unwrap_or(0.0);
        let mut boxes: Vec<(usize, f32, f32)> = Vec::new(); // pieza, alto, base
        for &(_, _, i) in &line {
            match &pieces[i] {
                Piece::Word { node, .. } => {
                    let (h, b) = self.leading(*node);
                    let lift = lift_of(i);
                    up = up.max(b + lift);
                    down = down.max(h - b - lift);
                }
                Piece::Box { frag, .. } => {
                    let h = self.frags[*frag].h;
                    let node = self.frags[*frag].node;
                    let code = self.elems[node].style.layout.valign;
                    let base = match code {
                        1 => h / 2.0 + self.elems[n].style.size * 0.25,
                        _ if matches!(self.elems[node].tag.as_str(), "img" | "svg" | "video" | "canvas" | "iframe") => h,
                        _ if self.replaced(node) => {
                            let f = self.elems[node].font_key();
                            let fr = &self.frags[*frag];
                            fr.top + (fr.ch - self.fonts.linespace(f)) / 2.0 + self.fonts.baseline(f, self.fonts.linespace(f))
                        }
                        _ => self.base_of(*frag, 0).map_or(h, |b| b - self.frags[*frag].y),
                    } + lift_of(i) + if matches!(code, 7 | 8) { raise(self, node) } else { 0.0 };
                    boxes.push((i, h, base));
                    if matches!(code, 2 | 6) { edge = edge.max(h) } else {
                        up = up.max(base);
                        down = down.max(h - base);
                    }
                }
                _ => {}
            }
        }
        let tall = (up + down).max(edge);
        let shift = x0 + match align { Align::Center => (room - used).max(0.0) / 2.0, Align::Right => (room - used).max(0.0), _ => 0.0 };
        // Fondos y bordes de lo que sigue abierto, por debajo del texto.
        let mut frames: Vec<(usize, f32, f32, bool, bool)> = Vec::new();
        let mut now: Vec<(usize, f32, bool)> = open.drain(..).map(|(n, _)| (n, 0.0, false)).collect();
        for &(x, _, i) in &line {
            match &pieces[i] {
                Piece::Open { node, .. } => now.push((*node, x + self.edges(*node, 0.0).m[3], true)),
                Piece::Close { node } => if let Some(k) = now.iter().rposition(|o| o.0 == *node) {
                    let (node, from, first) = now.remove(k);
                    let e = self.edges(node, 0.0);
                    frames.push((node, from, x + e.b[1] + e.p[1], first, true));
                },
                _ => {}
            }
        }
        for (node, from, first) in now {
            frames.push((node, from, used, first, false));
            open.push((node, 0.0));
        }
        frames.sort_by_key(|f| f.0);
        for (node, from, to, first, end) in frames {
            let s = &self.elems[node].style;
            let e = self.edges(node, 0.0);
            let shown = s.background.is_some_and(|c| c >> 24 != 0) || e.b.iter().any(|b| *b > 0.0) || !s.layout.bg.is_empty() || s.layout.shadow.is_some();
            if !shown || to <= from { continue; }
            let key = self.elems[node].font_key();
            let h = self.fonts.linespace(key);
            let mut f = Fragment { node, cw: (to - from - if first { e.b[3] + e.p[3] } else { 0.0 } - if end { e.b[1] + e.p[1] } else { 0.0 }).max(0.0), ch: h, ..Fragment::default() };
            (f.left, f.top) = (if first { e.b[3] + e.p[3] } else { 0.0 }, e.b[0] + e.p[0]);
            (f.w, f.h) = (to - from, h + e.down());
            let f = self.push(f);
            self.put(mark, f, shift + from, y + up - self.fonts.baseline(key, h) - e.b[0] - e.p[0]);
        }
        // Las palabras seguidas de un mismo elemento forman un solo trozo.
        let mut last: Option<(usize, usize, f32)> = None; // elemento, trozo, fin
        for &(x, w, i) in &line {
            match &pieces[i] {
                Piece::Word { node, text, space, .. } => {
                    if let Some((same, f, end)) = last {
                        if same == *node {
                            let gap = x - end;
                            let b = &mut self.frags[f];
                            if let Some(t) = &mut b.text {
                                if gap > 0.01 && *space > 0.0 { t.push(' ') }
                                t.push_str(text);
                            }
                            b.w = x + w - (b.x - shift);
                            b.cw = b.w;
                            last = Some((same, f, x + w));
                            continue;
                        }
                    }
                    let (h, b) = self.leading(*node);
                    let lift = lift_of(i);
                    let f = self.push(Fragment { node: *node, text: Some(text.clone()), w, h, cw: w, ch: h, ..Fragment::default() });
                    self.put(mark, f, shift + x, y + up - b - lift);
                    last = Some((*node, f, x + w));
                }
                Piece::Box { frag, .. } => {
                    let (h, base) = boxes.iter().find(|b| b.0 == i).map_or((0.0, 0.0), |b| (b.1, b.2));
                    let top = match self.elems[self.frags[*frag].node].style.layout.valign { 6 => 0.0, 2 => tall - h, _ => up - base };
                    self.put(mark, *frag, shift + x, y + top);
                    last = None;
                }
                _ => last = None,
            }
        }
        tall
    }
}

include!("flow_flex.rs");
include!("flow_table.rs");

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Tree;
    use crate::web;

    /// Sitio de cada elemento con `id`, en la página: x, y, ancho y alto del borde.
    fn boxes(html: &str, width: f32) -> HashMap<String, (f32, f32, f32, f32)> {
        let page = web::render_viewport(&format!("<!doctype html><style>*{{margin:0;padding:0}}</style>{html}"), "https://ejemplo.test/", 1.0, false, (width, 600.0));
        let tree = Tree::from_visuals(&page.visuals, "https://ejemplo.test/");
        let (fonts, dims) = (FontBook::new(), HashMap::new());
        let mut flow = Flow::new(&tree.elems, &fonts, &dims, (width, 600.0));
        let root = flow.document();
        fn walk(f: &Flow, i: usize, x: f32, y: f32, out: &mut HashMap<String, (f32, f32, f32, f32)>) {
            let b = &f.frags[i];
            let (x, y) = (x + b.x, y + b.y);
            if b.text.is_none() && !b.anon {
                // Las pruebas ponen el nombre en `order`, que no cambia nada en bloques.
                let name = f.elems[b.node].style.layout.z_index;
                if name != 0 { out.insert(name.to_string(), (x + b.m[3], y + b.m[0], b.w - b.m[1] - b.m[3], b.h - b.m[0] - b.m[2])); }
            }
            for c in &b.children { walk(f, *c, x + b.left, y + b.top, out) }
        }
        let mut out = HashMap::new();
        walk(&flow, root, 0.0, 0.0, &mut out);
        out
    }

    #[track_caller]
    fn at(all: &HashMap<String, (f32, f32, f32, f32)>, id: u32, want: (f32, f32, f32, f32)) {
        let got = all[&id.to_string()];
        let near = |a: f32, b: f32| (a - b).abs() < 0.6;
        assert!(near(got.0, want.0) && near(got.1, want.1) && near(got.2, want.2) && near(got.3, want.3), "caja {id}: {got:?}, no {want:?}");
    }

    #[test]
    fn margins_join_between_and_through_blocks() {
        let b = boxes("<div style='z-index:1;margin:10px 0 20px;height:30px'></div><div style='z-index:2;margin-top:15px'><p style='z-index:3;margin:40px 0;height:10px'></p></div><div style='z-index:4;height:5px;padding-left:10%;width:50%;box-sizing:border-box;margin:0 auto'></div>", 400.0);
        at(&b, 1, (0.0, 10.0, 400.0, 30.0));
        at(&b, 3, (0.0, 80.0, 400.0, 10.0));
        at(&b, 2, (0.0, 80.0, 400.0, 10.0));
        at(&b, 4, (100.0, 130.0, 200.0, 5.0));
        // Una columna encoge hasta el `min-width` de lo que lleva, o si se desplaza.
        let long = "a".repeat(200);
        let b = boxes(&format!("<style>.g{{display:grid;grid-template-columns:1fr}}</style><div class=g><p style='z-index:1;margin:0;min-width:0'>{long}</p></div><div class=g><p style='z-index:2;margin:0;overflow-x:auto'>{long}</p></div><div class=g><p style='z-index:3;margin:0'>{long}</p></div>"), 400.0);
        assert_eq!((b["1"].2, b["2"].2), (400.0, 400.0));
        assert!(b["3"].2 > 700.0);
        // Lo vacío que va delante no corta la unión, sea etiqueta en línea o bloque.
        let b = boxes("<div style='height:10px'></div><main style='z-index:1'><x-a><i style='display:none'>a</i></x-a> <div></div><p style='z-index:2;margin:24px 0 0;height:5px'></p></main><section style='z-index:3'><b>&nbsp;</b><p style='z-index:4;margin:24px 0 0;height:5px'></p></section>", 400.0);
        at(&b, 1, (0.0, 34.0, 400.0, 5.0));
        at(&b, 2, (0.0, 34.0, 400.0, 5.0));
        assert_eq!(b["3"].1, 39.0);
        assert!(b["4"].1 > 70.0);
    }

    #[test]
    fn text_goes_around_floats_and_clear_goes_below() {
        let b = boxes("<div style='z-index:1;float:left;width:100px;height:50px'></div><div style='z-index:2;float:right;width:60px;height:20px'></div><div style='z-index:3;overflow:hidden;height:10px'></div><div style='z-index:4;clear:left;height:10px'></div><div style='z-index:5;overflow:hidden'><i style='z-index:6;float:left;width:30px;height:25px'></i></div>", 400.0);
        at(&b, 1, (0.0, 0.0, 100.0, 50.0));
        at(&b, 2, (340.0, 0.0, 60.0, 20.0));
        at(&b, 3, (100.0, 0.0, 240.0, 10.0));
        at(&b, 4, (0.0, 50.0, 400.0, 10.0));
        at(&b, 5, (0.0, 60.0, 400.0, 25.0));
    }

    #[test]
    fn flex_grows_shrinks_wraps_and_aligns() {
        let b = boxes("<div style='display:flex;gap:10px;height:40px;align-items:center'><b style='z-index:1;flex:1;height:10px'></b><b style='z-index:2;flex:2;align-self:stretch'></b><b style='z-index:3;width:50px;height:20px;flex-shrink:0;margin-left:auto'></b></div>\
            <div style='display:flex;flex-wrap:wrap;justify-content:space-between;row-gap:5px'><b style='z-index:4;width:150px;height:10px'></b><b style='z-index:5;width:150px;height:20px'></b><b style='z-index:6;width:150px;height:10px'></b></div>\
            <div style='display:flex;flex-direction:column;height:100px'><b style='z-index:7;height:20px'></b><b style='z-index:8;flex:1'></b></div>", 400.0);
        at(&b, 1, (0.0, 15.0, 110.0, 10.0));
        at(&b, 2, (120.0, 0.0, 220.0, 40.0));
        at(&b, 3, (350.0, 10.0, 50.0, 20.0));
        at(&b, 5, (250.0, 40.0, 150.0, 20.0));
        at(&b, 6, (0.0, 65.0, 150.0, 10.0));
        at(&b, 8, (0.0, 95.0, 400.0, 80.0));
    }

    #[test]
    fn grid_tracks_areas_spans_and_repeat() {
        let b = boxes("<div style='display:grid;grid-template-columns:100px 1fr 2fr;gap:10px;grid-template-areas:\"a b b\" \"a c d\"'><b style='z-index:1;grid-area:a'></b><b style='z-index:2;grid-area:b;height:20px'></b><b style='z-index:3;grid-area:c;height:30px'></b><b style='z-index:4;grid-area:d'></b></div>\
            <div style='display:grid;grid-template-columns:repeat(auto-fill,minmax(90px,1fr))'><b style='z-index:5;height:5px'></b><b style='z-index:6;grid-column:span 2;height:5px'></b><b style='z-index:7;grid-column:1/-1;height:5px'></b></div>", 420.0);
        at(&b, 1, (0.0, 0.0, 100.0, 60.0));
        at(&b, 2, (110.0, 0.0, 310.0, 20.0));
        at(&b, 3, (110.0, 30.0, 100.0, 30.0));
        at(&b, 4, (220.0, 30.0, 200.0, 30.0));
        at(&b, 6, (105.0, 60.0, 210.0, 5.0));
        at(&b, 7, (0.0, 65.0, 420.0, 5.0));
    }

    #[test]
    fn tables_share_columns_and_spans() {
        let b = boxes("<table style='z-index:1;width:300px;border-spacing:0'><tr><td style='z-index:2;width:100px;height:20px'></td><td style='z-index:3' rowspan=2></td></tr><tr><td style='z-index:4;height:30px'></td></tr><tr><td style='z-index:5;height:10px' colspan=2></td></tr></table>", 400.0);
        at(&b, 1, (0.0, 0.0, 300.0, 60.0));
        at(&b, 2, (0.0, 0.0, 100.0, 20.0));
        at(&b, 3, (100.0, 0.0, 200.0, 50.0));
        at(&b, 4, (0.0, 20.0, 100.0, 30.0));
        at(&b, 5, (0.0, 50.0, 300.0, 10.0));
    }

    #[test]
    fn cells_without_a_row_make_one_as_tall_as_their_table() {
        let b = boxes("<div style='z-index:1;height:74px;width:206px'><div style='z-index:2;display:inline-block;height:100%'><div style='z-index:3;display:table;height:100%'><div style='z-index:4;display:table-cell;vertical-align:middle'><b style='z-index:5;display:block;width:52px;height:30px'></b></div></div></div></div>", 400.0);
        at(&b, 2, (0.0, 0.0, 52.0, 74.0));
        at(&b, 3, (0.0, 0.0, 52.0, 74.0));
        at(&b, 4, (0.0, 0.0, 52.0, 74.0));
        at(&b, 5, (0.0, 22.0, 52.0, 30.0));
        // Dos seguidas, una sin texto y otra con él, quedan a la misma altura.
        let cell = |i: usize, t: &str| format!("<div style='display:inline-block;height:100%'><div style='z-index:{i};display:table;height:100%'><div style='display:table-cell;vertical-align:middle'>{t}</div></div></div>");
        let b = boxes(&format!("<div style='height:74px;width:206px'>{}{}</div>", cell(1, "<b style='display:block;width:52px;height:30px'></b>"), cell(2, "hola")), 400.0);
        assert_eq!((b["1"].1, b["2"].1), (0.0, 0.0));
    }

    #[test]
    fn positioned_boxes_use_the_nearest_positioned_parent() {
        let b = boxes("<div style='height:10px'></div><div style='position:relative;height:100px;margin-left:50px;border:5px solid red'><div style='padding:7px'><b style='z-index:1;position:absolute;right:10px;bottom:0;width:20px;height:30px'></b><b style='z-index:2;position:absolute;inset:0'></b><b style='z-index:3;position:absolute;left:50%;width:10px;height:10px'></b></div></div>", 400.0);
        at(&b, 1, (365.0, 85.0, 20.0, 30.0));
        at(&b, 2, (55.0, 15.0, 340.0, 100.0));
        at(&b, 3, (225.0, 22.0, 10.0, 10.0));
    }

    #[test]
    fn a_long_line_breaks_between_words_even_inside_links() {
        let b = boxes("<p style='z-index:1;font-size:16px;line-height:20px;width:200px'>Uno dos <a href='/x'>tres cuatro cinco seis siete ocho nueve</a>, diez once doce trece.</p><p style='z-index:2;line-height:20px;white-space:nowrap;width:50px'>uno dos tres cuatro cinco</p>", 400.0);
        let lines = b["1"].3 / 20.0;
        assert!((2.5..5.5).contains(&lines) && lines.fract() < 0.01, "{lines} líneas");
        at(&b, 2, (0.0, b["1"].3, 50.0, 20.0));
    }

    #[test]
    fn a_percentage_of_the_window_height_is_its_height() {
        let all = boxes("<style>html,body{height:100%}main{height:100%;display:flex;flex-direction:column;z-index:1}i{display:block;flex-grow:1;z-index:2}b{display:block;height:50px;z-index:3}</style><main><i></i><b></b></main>", 400.0);
        at(&all, 1, (0.0, 0.0, 400.0, 600.0));
        at(&all, 2, (0.0, 0.0, 400.0, 550.0));
        at(&all, 3, (0.0, 550.0, 400.0, 50.0));
    }
    #[test]
    fn a_text_area_measures_its_rows() {
        let all = boxes("<textarea rows=1 style='border:0;padding:0;line-height:22px;display:block;z-index:1'></textarea><textarea style='border:0;padding:0;line-height:22px;display:block;z-index:2'></textarea>", 400.0);
        assert_eq!((all["1"].3, all["2"].3), (22.0, 44.0));
    }

    #[test]
    fn a_calc_can_mix_a_share_and_points() {
        let all = boxes("<div style='display:flex;column-gap:10px'><i style='z-index:1;display:block;width:calc(25% - ((10px * 2)/3));height:9px'></i><i style='z-index:2;display:block;width:calc(50% + 6px);height:9px'></i></div><p style='z-index:3;margin-left:calc(100% - 50px);padding:0 calc(5% + 1px);height:9px'></p>", 400.0);
        at(&all, 1, (0.0, 0.0, 93.33, 9.0));
        at(&all, 2, (103.33, 0.0, 206.0, 9.0));
        at(&all, 3, (350.0, 9.0, 50.0, 9.0));
    }

    #[test]
    fn written_spaces_can_still_wrap() {
        let line = |css: &str, text: &str| boxes(&format!("<p style='z-index:1;font:10px/20px a;width:100px;{css}'>{text}</p>"), 400.0)["1"].3;
        let long = "uno dos tres cuatro cinco seis siete ocho";
        assert!(line("white-space:pre-wrap", long) >= 40.0);
        assert_eq!(line("white-space:pre", long), 20.0);
        assert_eq!(line("white-space:pre-line", "a\n   b"), 40.0);
        assert_eq!(line("padding:var(--no) 5px;height:9px", "a"), 9.0);
    }
}

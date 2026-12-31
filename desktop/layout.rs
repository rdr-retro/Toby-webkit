//! Box/flow/flex layout and painting of Toby nav's `Visual` stream.
//!
//! Everything is laid out in document coordinates and software-rendered into
//! a tiny-skia pixmap. No native controls are created: form widgets are painted
//! statically (box, border, value or placeholder text).

use crate::edit::EditBox;
use crate::fields::{FieldRect, Fields};
use crate::flow::Flow;
use crate::fonts::{FontBook, FontKey};
use crate::paint::{Clips, alpha_of, Canvas, Round};
use crate::web::{self, Display, Style, Visual};
use image::RgbaImage;
use std::collections::{HashMap, HashSet};
use tiny_skia::Pixmap;

pub type LinkRect = (f32, f32, f32, f32, String);

#[derive(Debug, Clone)]
pub enum Child {
    Elem(usize),
    Text(String),
}

pub struct ElementData {
    pub tag: String,
    pub style: std::sync::Arc<Style>,
    pub url: String,
    pub label: String,
    /// Cómo se escribe `label` en un campo vacío.
    pub hint: Option<std::sync::Arc<Style>>,
    pub kind: String,
    pub value: String,
    pub view: [f32; 4],
    pub polygons: std::sync::Arc<Vec<(u32, Vec<Vec<(f32, f32)>>)>>,
    pub choices: Vec<(String, String, bool)>,
    pub children: Vec<Child>,
    /// Destino del enlace que la contiene, si hay alguno.
    pub link: String,
    /// Lleva `align`: mueve también las cajas que tiene dentro.
    pub moves: bool,
    /// Número que le toca en su lista.
    pub ordinal: usize,
    /// Control del formulario que es, o al que lleva por estar en su etiqueta.
    pub control: Option<usize>,
    pub checked: bool,
    pub multiline: bool,
    /// Nombre interno en el motor, e `id` de la página.
    pub handle: String,
    pub id: String,
    /// Cuánto se ha desplazado por dentro.
    pub scroll: f32,
    /// Solo en el campo donde se está escribiendo.
    pub edit: Option<EditBox>,
}

impl ElementData {
    pub fn is_block(&self) -> bool {
        matches!(
            self.style.display,
            Display::Block
                | Display::Flex
                | Display::Grid
                | Display::InlineGrid
                | Display::Row
                | Display::Table
                | Display::Cell
        )
    }

    /// No tiene caja. Lo que solo es invisible (`visibility`, `opacity: 0`) sí
    /// ocupa su sitio.
    pub fn gone(&self) -> bool { self.style.display_none }

    pub fn absolute(&self) -> bool {
        matches!(self.style.layout.position, 2 | 3)
    }

    pub fn bws(&self) -> [f32; 4] {
        [0, 1, 2, 3].map(|i| self.style.border_room(i).min(100.0))
    }

    pub fn font_key(&self) -> FontKey {
        FontKey::new(
            self.style.size,
            self.style.bold,
            self.style.layout.italic,
            self.style.layout.mono,
        )
        .of(self.style.layout.family)
        .tuned(self.style.layout.weight, self.style.layout.letter)
    }
}

pub struct Tree {
    pub elems: Vec<ElementData>,
    /// Texto elegido con el ratón.
    pub marked: crate::pick::Marked,
}

fn is_control(e: &ElementData) -> bool { matches!(e.tag.as_str(), "input" | "textarea" | "button" | "select") }

fn is_button(e: &ElementData) -> bool {
    e.tag == "button" || matches!(e.kind.as_str(), "button" | "submit" | "reset")
}

impl Tree {
    pub fn from_visuals(visuals: &[std::sync::Arc<Visual>], base_url: &str) -> Self {
        let mut root_style = Style {
            display: Display::Block,
            size: 16.0,
            ..Style::default()
        };
        root_style.margin = [0.0; 4];
        root_style.padding = [0.0; 4];
        let mut elems = vec![ElementData {
            tag: "#document".to_owned(),
            style: root_style.into(),
            url: String::new(),
            label: String::new(),
            hint: None,
            kind: String::new(),
            value: String::new(),
            view: [0.0; 4],
            polygons: Default::default(),
            choices: Vec::new(),
            children: Vec::new(),
            link: String::new(),
            moves: false,
            ordinal: 0,
            control: None,
            checked: false,
            multiline: false,
            handle: String::new(),
            id: String::new(),
            scroll: 0.0,
            edit: None,
        }];
        let mut stack: Vec<usize> = vec![0];
        for v in visuals {
            match &**v {
                Visual::Choice(label, value, selected) => {
                    let parent = *stack.last().unwrap_or(&0);
                    elems[parent]
                        .choices
                        .push((label.clone(), value.clone(), *selected));
                }
                Visual::Text(depth, text) => {
                    let d = (*depth + 1).min(stack.len());
                    stack.truncate(d);
                    if stack.is_empty() {
                        stack.push(0);
                    }
                    let parent = *stack.last().unwrap_or(&0);
                    elems[parent].children.push(Child::Text(text.clone()));
                }
                Visual::Box {
                    depth,
                    tag,
                    style,
                    url,
                    label,
                    hint,
                    kind,
                    value,
                    view,
                    polygons,
                    control,
                    handle,
                    id,
                    ..
                } => {
                    let d = (*depth + 1).min(stack.len());
                    stack.truncate(d);
                    if stack.is_empty() {
                        stack.push(0);
                    }
                    let parent = *stack.last().unwrap_or(&0);
                    let mut style = style.clone();
                    if style.layout.bg.loose() || style.layout.mask.loose() {
                        let g = &mut std::sync::Arc::make_mut(&mut style).layout;
                        g.bg.resolve(|u| web::resolve_url(base_url, u));
                        g.mask.resolve(|u| web::resolve_url(base_url, u));
                    }
                    let idx = elems.len();
                    let link = if tag == "a" && !url.is_empty() { url.clone() } else { elems[parent].link.clone() };
                    let ordinal = 1 + if style.layout.list_item { elems[parent].children.iter().filter(|c| matches!(c, Child::Elem(c) if elems[*c].style.layout.list_item)).count() } else { 0 };
                    let control = control.or(elems[parent].control);
                    elems.push(ElementData {
                        control,
                        checked: false,
                        multiline: tag == "textarea",
                        handle: handle.clone(),
                        id: id.clone(),
                        scroll: 0.0,
                        edit: None,
                        link,
                        moves: style.layout.moves,
                        ordinal,
                        tag: tag.clone(),
                        style: style.clone(),
                        url: url.clone(),
                        label: label.clone(),
                        hint: hint.clone(),
                        kind: kind.clone(),
                        value: value.clone(),
                        view: *view,
                        polygons: polygons.clone(),
                        choices: Vec::new(),
                        children: Vec::new(),
                    });
                    elems[parent].children.push(Child::Elem(idx));
                    stack.push(idx);
                }
            }
        }
        Self { elems, marked: Default::default() }
    }

    /// Pone en los controles lo que se ha escrito y marcado.
    pub fn sync(&mut self, fields: &Fields) {
        for e in &mut self.elems {
            if !is_control(e) { continue }
            let Some((i, c)) = e.control.and_then(|i| fields.controls.get(i).map(|c| (i, c))) else { continue };
            if e.value != c.value { e.value.clone_from(&c.value) }
            if e.kind != c.kind { e.kind.clone_from(&c.kind) }
            e.choices.clone_from(&c.choices);
            e.checked = c.checked;
            e.multiline = c.multiline;
            e.edit = fields.focus.as_ref().filter(|f| f.control == i).map(|f| f.edit.clone());
        }
    }

    /// Lo dibujado en cada `<canvas>`, si no lo tiene ya quien pregunta.
    pub fn drawings(&self, known: impl Fn(&str) -> bool) -> Vec<(String, RgbaImage)> {
        self.elems[1..].iter().filter(|e| e.tag == "canvas" && !e.url.is_empty() && !known(&e.url)).filter_map(|e| { let (w, h, d) = crate::web::ecma::canvas::picture(&e.url)?; Some((e.url.clone(), RgbaImage::from_raw(w, h, d)?)) }).collect()
    }
    /// Candidate image URLs (already resolved) to fetch for this page.
    pub fn image_candidates(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for e in &self.elems[1..] {
            if matches!(e.tag.as_str(), "img" | "video") && !e.url.is_empty() && seen.insert(e.url.clone()) {
                out.push(e.url.clone());
            }
            for u in e.style.layout.bg.urls().chain(e.style.layout.mask.urls()) { if seen.insert(u.to_owned()) { out.push(u.to_owned()) } }
        }
        out
    }
}

/// Fuentes de la página que hacen falta para las letras que se ven.
pub fn faces_used(tree: &Tree, faces: &[web::FontFace]) -> Vec<web::FontFace> {
    let mut need: HashMap<(u16, u16, bool), HashSet<char>> = HashMap::new();
    for e in &tree.elems {
        let g = &e.style.layout;
        if g.family == 0 { continue }
        let set = need.entry((g.family, if g.weight != 0 { g.weight } else if e.style.bold { 700 } else { 400 }, g.italic)).or_default();
        for c in &e.children { if let Child::Text(t) = c { set.extend(t.chars()) } }
        set.extend(e.label.chars().chain(e.value.chars()));
    }
    let mut out: Vec<web::FontFace> = Vec::new();
    for ((family, want, italic), letters) in need {
        for name in web::css_box::families(family).iter() {
            // De cada letra, la variante más parecida a la pedida.
            let fits: Vec<&web::FontFace> = faces.iter().filter(|f| f.family == *name).collect();
            let far = |f: &web::FontFace| { (f.italic != italic, if want < f.weight.0 { f.weight.0 - want } else { want.saturating_sub(f.weight.1) }) };
            let Some(best) = fits.iter().map(|f| far(f)).min() else { continue };
            for f in fits.iter().filter(|f| far(f) == best && (f.ranges.is_empty() || letters.iter().any(|c| f.ranges.iter().any(|r| (r.0..=r.1).contains(&(*c as u32)))))) { if !letters.is_empty() && !out.contains(f) { out.push((*f).clone()) } }
        }
    }
    out
}

pub use crate::flow::Fragment;

pub fn compute_layout(
    tree: &Tree,
    fonts: &FontBook,
    image_dims: &HashMap<String, (u32, u32)>,
    viewport: (f32, f32),
) -> (Vec<Fragment>, usize, f32) {
    let mut flow = Flow::new(&tree.elems, fonts, image_dims, viewport);
    let root = flow.document();
    let h = flow.frags[root].h;
    (flow.frags, root, h)
}

/// Zona que se desplaza por dentro: dónde se ve, qué elemento es y su tope.
#[derive(Debug, Clone)]
pub struct Scroller {
    pub area: (f32, f32, f32, f32),
    pub elem: usize,
    pub most: f32,
}

pub struct Rendered {
    pub canvas: Canvas,
    pub links: Vec<LinkRect>,
    pub fields: Vec<FieldRect>,
    /// Qué elemento se ve en cada sitio; manda el último pintado.
    pub hits: Vec<((f32, f32, f32, f32), usize)>,
    pub scrollers: Vec<Scroller>,
    /// Los textos que se ven, para poder elegirlos.
    pub spots: Vec<crate::pick::Spot>,
    pub content_height: f32,
}

/// Lo que hace falta para pintar una página y lo que se va apuntando.
struct Painter<'a> {
    elems: &'a [ElementData],
    frags: &'a [Fragment],
    fonts: &'a FontBook,
    images: &'a HashMap<String, RgbaImage>,
    cache: &'a mut HashMap<String, Pixmap>,
    canvas: Canvas,
    links: Vec<LinkRect>,
    fields: Vec<FieldRect>,
    hits: Vec<((f32, f32, f32, f32), usize)>,
    scrollers: Vec<Scroller>,
    spots: Vec<crate::pick::Spot>,
    marked: &'a crate::pick::Marked,
    /// Lo que se pinta después, por encima de lo normal.
    layers: Vec<Layer>,
    tops: Vec<Layer>,
    /// Grupos transparentes que quedan: cada uno cuesta un lienzo.
    veils: usize,
    /// Medida de la caja que contiene a la que se va a pintar.
    around: (f32, f32),
    scroll_y: f32,
    bottom: f32,
}

/// `turn` es su lugar en el documento: a igual número, manda el que va después.
/// Caja que va en otra capa, con todo lo necesario para pintarla en su turno.
struct Layer { idx: usize, x: f32, y: f32, shift: f32, z: i32, turn: usize, clips: Clips, around: (f32, f32) }
const MOST_VEILS: usize = 24;

#[allow(clippy::too_many_arguments)]
pub fn paint_page(
    tree: &Tree,
    frags: &[Fragment],
    root: usize,
    fonts: &FontBook,
    images: &HashMap<String, RgbaImage>,
    pixmap_cache: &mut HashMap<String, Pixmap>,
    viewport_px: (u32, u32),
    page_bg: Option<u32>,
    scroll_y: f32,
    top_pad: f32,
) -> Rendered {
    let mut p = Painter {
        elems: &tree.elems,
        frags,
        fonts,
        images,
        cache: pixmap_cache,
        canvas: Canvas::new(viewport_px.0, viewport_px.1, page_bg.unwrap_or(0xffff_ffff)),
        links: Vec::new(),
        fields: Vec::new(),
        hits: Vec::new(),
        scrollers: Vec::new(),
        spots: Vec::new(),
        marked: &tree.marked,
        layers: Vec::new(),
        tops: Vec::new(),
        veils: MOST_VEILS,
        around: (0.0, 0.0),
        scroll_y,
        bottom: top_pad + frags[root].h,
    };
    p.paint(root, 0.0, top_pad - scroll_y, scroll_y, 0);
    p.stack(0);
    // La capa de encima, cuando ya está todo lo demás.
    while !p.tops.is_empty() {
        p.layers = std::mem::take(&mut p.tops);
        for l in &mut p.layers { l.clips = p.canvas.clips().outer() }
        p.stack(0);
    }
    Rendered {
        canvas: p.canvas,
        links: p.links,
        fields: p.fields,
        hits: p.hits,
        scrollers: p.scrollers,
        spots: p.spots,
        content_height: p.bottom,
    }
}

/// Hasta dónde llega lo que hay dentro de una caja, desde su contenido.
fn extent(elems: &[ElementData], frags: &[Fragment], idx: usize, depth: usize) -> f32 {
    let mut most = 0.0f32;
    if depth > 300 { return most }
    for &c in &frags[idx].children {
        let f = &frags[c];
        let g = &elems[f.node].style.layout;
        let boxed = !f.anon && !f.holder && f.text.is_none();
        if boxed && g.position == 3 { continue }
        most = most.max(f.y + f.h);
        if !(boxed && g.overflow_hidden) { most = most.max(f.y + f.top + extent(elems, frags, c, depth + 1)) }
    }
    most
}

/// Altura en la página de un elemento, para ir a él.
pub fn top_of(tree: &Tree, frags: &[Fragment], root: usize, id: &str) -> Option<f32> {
    fn find(elems: &[ElementData], frags: &[Fragment], i: usize, y: f32, id: &str, depth: usize) -> Option<f32> {
        let f = &frags[i];
        if depth > 300 { return None }
        if elems[f.node].id == id && !f.anon { return Some(y + f.y) }
        f.children.iter().find_map(|&c| find(elems, frags, c, y + f.y + f.top, id, depth + 1))
    }
    find(&tree.elems, frags, root, 0.0, id, 0)
}

/// Lo que ocupa una caja con todo lo que lleva dentro.
fn reach(frags: &[Fragment], i: usize, x: f32, y: f32, r: &mut [f32; 4], depth: usize) {
    let f = &frags[i];
    let (x, y) = (x + f.x, y + f.y);
    *r = [r[0].min(x), r[1].min(y), r[2].max(x + f.w), r[3].max(y + f.h)];
    if depth < 60 { for c in &f.children { reach(frags, *c, x, y, r, depth + 1) } }
}

/// Se ve girada o con otra escala.
fn turned(g: &web::css_box::Geometry) -> bool { g.rotate % 360.0 != 0.0 || g.scale != (1.0, 1.0) }

/// Cuánto se aparta una caja de su sitio sin mover a las demás. `around` es la
/// medida de quien la contiene, para lo que va en %.
fn drift(e: &ElementData, b: &Fragment, around: (f32, f32)) -> (f32, f32) {
    let g = &e.style.layout;
    let (mut x, mut y) = (g.translate.0 + b.w * g.translate_pct.0 / 100.0, g.translate.1 + b.h * g.translate_pct.1 / 100.0);
    if g.position == 1 {
        let side = |i: usize, all: f32| g.inset[i].or(g.inset_pct[i].map(|p| all * p / 100.0 + g.off.inset[i]));
        x += side(3, around.0).unwrap_or_else(|| -side(1, around.0).unwrap_or(0.0));
        y += side(0, around.1).unwrap_or_else(|| -side(2, around.1).unwrap_or(0.0));
    }
    (x, y)
}

/// Dónde ha quedado cada elemento en la página, sin su margen: izquierda,
/// arriba, ancho y alto. Uno partido en varias líneas ocupa lo que todas juntas.
pub fn boxes(tree: &Tree, frags: &[Fragment], root: usize) -> Vec<(String, [f32; 4])> {
    fn walk(elems: &[ElementData], frags: &[Fragment], i: usize, x: f32, y: f32, around: (f32, f32), out: &mut HashMap<usize, [f32; 4]>, depth: usize) {
        let f = &frags[i];
        if depth > 300 { return }
        let (mut x, mut y) = (x + f.x, y + f.y);
        if !f.anon && !f.holder && f.text.is_none() { let d = drift(&elems[f.node], f, around); (x, y) = (x + d.0, y + d.1) }
        let inside = if f.anon || f.holder { around } else { (f.cw, f.ch) };
        // El texto suelto mide a quien lo lleva, si es de los que van en línea.
        let own = !f.anon && !f.holder && (f.text.is_none() || !elems[f.node].is_block());
        if own {
            let m = if f.text.is_some() { [0.0; 4] } else { f.m };
            let r = [x + m[3], y + m[0], x + f.w - m[1], y + f.h - m[2]];
            out.entry(f.node).and_modify(|o| *o = [o[0].min(r[0]), o[1].min(r[1]), o[2].max(r[2]), o[3].max(r[3])]).or_insert(r);
        }
        let scroll = if own { elems[f.node].scroll } else { 0.0 };
        for &c in &f.children { walk(elems, frags, c, x + f.left, y + f.top - scroll, inside, out, depth + 1) }
    }
    let mut out = HashMap::new();
    if root < frags.len() { walk(&tree.elems, frags, root, 0.0, 0.0, (0.0, 0.0), &mut out, 0) }
    let mut list: Vec<(usize, [f32; 4])> = out.into_iter().filter(|(n, _)| !tree.elems[*n].handle.is_empty() && !tree.elems[*n].tag.starts_with("::")).collect();
    list.sort_by_key(|b| b.0);
    list.into_iter().map(|(n, r)| (tree.elems[n].handle.clone(), [r[0], r[1], (r[2] - r[0]).max(0.0), (r[3] - r[1]).max(0.0)])).collect()
}

impl Painter<'_> {
fn note(&mut self, n: usize, (l, t, r, b): (f32, f32, f32, f32)) {
    if self.elems[n].style.layout.untouchable { return }
    let c = self.canvas.clip_bounds();
    let area = (l.max(c.0), t.max(c.1), r.min(c.2), b.min(c.3));
    if area.2 > area.0 && area.3 > area.1 { self.hits.push((area, n)) }
}

/// Pinta las capas apuntadas desde `from`, de abajo arriba. Las que vayan
/// saliendo por el camino entran en el mismo reparto.
fn stack(&mut self, from: usize) {
    while self.layers.len() > from {
        let Some(at) = (from..self.layers.len()).min_by_key(|i| (self.layers[*i].z, self.layers[*i].turn)) else { return };
        let l = self.layers.remove(at);
        let g = &self.elems[self.frags[l.idx].node].style.layout;
        let (inside, bottom) = (l.clips.inside() || g.position == 3, self.bottom);
        self.around = l.around;
        let old = self.canvas.use_clips(l.clips);
        let (turns, masked) = (turned(g), !g.mask.is_empty());
        if (turns || masked || g.opacity < 1.0) && g.opacity > 0.0 && self.veils > 0 {
            // Se pinta derecho en un lienzo aparte; luego se recorta, se gira y
            // se pone encima. Solo el trozo donde cae, para que quepan muchas.
            let b = &self.frags[l.idx];
            let d = drift(&self.elems[b.node], b, l.around);
            let (x0, y0) = (l.x + b.x + d.0 + b.m[3], l.y + b.y + d.1 + b.m[0]);
            let (w0, h0) = (b.w - b.m[1] - b.m[3], b.h - b.m[0] - b.m[2]);
            let (x, y) = (x0 + w0 * g.origin.0 + g.origin_px.0, y0 + h0 * g.origin.1 + g.origin_px.1);
            let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            if masked { r = [x0, y0, x0 + w0, y0 + h0] } else { reach(self.frags, l.idx, l.x + d.0, l.y + d.1, &mut r, 0) }
            let (sin, cos) = g.rotate.to_radians().sin_cos();
            let mut to = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for (px, py) in [(r[0], r[1]), (r[2], r[1]), (r[0], r[3]), (r[2], r[3])] {
                let (px, py) = ((px - x) * g.scale.0, (py - y) * g.scale.1);
                let (px, py) = (x + px * cos - py * sin, y + px * sin + py * cos);
                to = [to[0].min(px), to[1].min(py), to[2].max(px), to[3].max(py)];
            }
            // Con sitio para las sombras.
            let more = if masked { 1.0 } else { 48.0 };
            let to = (to[0] - more, to[1] - more, to[2] - to[0] + 2.0 * more, to[3] - to[1] + 2.0 * more);
            // Lo que solo es transparente se pinta siempre: puede llevar cosas lejos.
            if (turns || masked) && !self.canvas.intersects(to.0, to.1, to.2, to.3) { self.canvas.use_clips(old); if !inside { self.bottom = bottom.max(r[3] + self.scroll_y) } continue }
            if !(turns || masked) || to.2 * to.3 > 40_000.0 { self.veils -= 1 }
            // De lo girado o escalado puede hacer falta un trozo que cae fuera de la
            // ventana: el lienzo empieza donde empiece ese trozo.
            let (mut sx, mut sy) = (0.0, 0.0);
            let mut top = if turns {
                let v = self.canvas.clip_bounds();
                let v = [v.0.max(to.0), v.1.max(to.1), v.2.min(to.0 + to.2), v.3.min(to.1 + to.3)];
                let mut need = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                for (px, py) in [(v[0], v[1]), (v[2], v[1]), (v[0], v[3]), (v[2], v[3])] {
                    let (px, py) = (px - x, py - y);
                    let safe = |k: f32| if k.abs() < 1e-3 { 1e-3f32.copysign(k) } else { k };
                    let (px, py) = (x + (px * cos + py * sin) / safe(g.scale.0), y + (py * cos - px * sin) / safe(g.scale.1));
                    need = [need[0].min(px), need[1].min(py), need[2].max(px), need[3].max(py)];
                }
                let (ww, wh) = (self.canvas.width() as f32, self.canvas.height() as f32);
                let (left, up) = (need[0].max(r[0] - more).floor() - 1.0, need[1].max(r[1] - more).floor() - 1.0);
                let (right, low) = (need[2].min(r[2] + more).ceil() + 1.0, need[3].min(r[3] + more).ceil() + 1.0);
                if left >= 0.0 && up >= 0.0 && right <= ww && low <= wh { self.canvas.clear_twin() } else {
                    (sx, sy) = (left, up);
                    Canvas::clear((right - left).clamp(1.0, ww * 3.0) as u32, (low - up).clamp(1.0, wh * 3.0) as u32)
                }
            } else { self.canvas.clear_twin() };
            if turns { let whole = top.clips().outer(); top.use_clips(whole); }
            let mut under = std::mem::replace(&mut self.canvas, top);
            let marks = (self.hits.len(), self.links.len(), self.fields.len(), self.scrollers.len(), self.spots.len(), self.tops.len());
            self.paint(l.idx, l.x - sx, l.y - sy, l.shift, 0);
            if (sx, sy) != (0.0, 0.0) {
                let back = |a: &mut (f32, f32, f32, f32)| *a = (a.0 + sx, a.1 + sy, a.2 + sx, a.3 + sy);
                for h in &mut self.hits[marks.0..] { back(&mut h.0) }
                for k in &mut self.links[marks.1..] { (k.0, k.1, k.2, k.3) = (k.0 + sx, k.1 + sy, k.2 + sx, k.3 + sy) }
                for f in &mut self.fields[marks.2..] { back(&mut f.area); back(&mut f.hit) }
                for z in &mut self.scrollers[marks.3..] { back(&mut z.area) }
                for s in &mut self.spots[marks.4..] { back(&mut s.area) }
                for t in &mut self.tops[marks.5..] { (t.x, t.y) = (t.x + sx, t.y + sy) }
            }
            if masked {
                let mut sheet = self.canvas.clear_twin();
                let whole = sheet.clips().outer();
                sheet.use_clips(whole);
                crate::shade::paint_backdrop(&g.mask, (x0 - sx, y0 - sy, w0, h0), Round::default(), self.images, self.cache, &mut sheet);
                self.canvas.keep(&sheet, (x0 - sx, y0 - sy, w0, h0));
            }
            std::mem::swap(&mut self.canvas, &mut under);
            if turns { under.hem(); self.canvas.turn(&under, (sx, sy), g.opacity, g.rotate, g.scale, (x, y), to) }
            else if masked { self.canvas.fade_part(&under, g.opacity, (x0, y0, w0, h0)) }
            else { self.canvas.fade(&under, g.opacity) }
        } else {
            // Transparente del todo: no se ve, pero se puede pulsar.
            let was = self.canvas.mute(g.opacity <= 0.0);
            self.paint(l.idx, l.x, l.y, l.shift, 0);
            self.canvas.mute_as(was);
        }
        self.canvas.use_clips(old);
        if inside { self.bottom = bottom }
    }
}

/// `shift` es cuánto se ha movido ya por desplazamientos.
fn paint(&mut self, idx: usize, base_x: f32, base_y: f32, shift: f32, depth: usize) {
    let (elems, frags, fonts, images, scroll_y) = (self.elems, self.frags, self.fonts, self.images, self.scroll_y);
    if depth > 300 || idx >= frags.len() {
        return;
    }
    let b = &frags[idx];
    let around = self.around;
    let e = &elems[b.node];
    let s = &e.style;
    let g = &s.layout;

    if let Some(text) = &b.text {
        let key = e.font_key();
        let line_h = b.h.max(1.0);
        let px = base_x + b.x;
        let py = base_y + b.y;
        self.bottom = self.bottom.max(py + scroll_y + b.h);
        if g.hidden { return }
        if !g.no_pick && self.canvas.intersects(px, py, b.w.max(1.0), line_h) {
            self.spots.push(crate::pick::Spot { frag: idx, key, area: (px, py, px + b.w, py + line_h) });
            if let Some((from, to, more)) = self.marked.get(&idx).filter(|m| m.1 <= text.len()) {
                let (l, r) = (fonts.measure(key, &text[..*from]), fonts.measure(key, &text[..*to]));
                self.canvas.fill_rect(px + l, py, r - l + more, line_h, crate::edit::SELECTION_BG);
            }
        }
        if alpha_of(s.color) != 0 {
            let tw = fonts.measure(key, text);
            let baseline = self.canvas.draw_text(fonts, key, s.color, text, px, py, line_h);
            let th = (key.px() * 0.06).max(1.0);
            if s.underline {
                self.canvas.fill_rect(px, baseline + (key.px() * 0.07).max(1.0), tw, th, s.color);
            }
            if s.strike {
                self.canvas.fill_rect(px, py + line_h * 0.5, tw, th, s.color);
            }
        }
        self.note(b.node, (px, py, px + b.w, py + line_h));
        if !e.link.is_empty() && b.w > 0.0 {
            self.links.push((px, py, px + b.w, py + line_h, e.link.clone()));
        }
        if let Some(control) = e.control.filter(|_| b.w > 0.0) {
            let area = (px, py, px + b.w, py + line_h);
            self.fields.push(FieldRect { area, hit: area, control, elem: None });
        }
        return;
    }

    if !b.anon && !b.holder && (g.clipped[0] && matches!(g.position, 2 | 3) || g.clipped[1]) { return }
    if !b.anon && !b.holder && depth > 0 && ((g.position != 0 || g.lifted) && g.z_index >= 0 || g.position == 3 || g.opacity < 1.0 || turned(g) || !g.mask.is_empty()) {
        if g.top {
            let (y, shift) = if g.position == 3 { (base_y + shift, 0.0) } else { (base_y, shift) };
            self.tops.push(Layer { idx, x: base_x, y, shift, z: g.z_index, turn: b.node, clips: self.canvas.clips().outer(), around });
            return;
        }
        let (y, shift, clips) = if g.position == 3 { (base_y + shift, 0.0, self.canvas.clips().outer()) } else { (base_y, shift, self.canvas.clips()) };
        self.layers.push(Layer { idx, x: base_x, y, shift, z: if g.position == 0 && !g.lifted { 0 } else { g.z_index }, turn: b.node, clips, around });
        return;
    }
    // Con número propio, fija o transparente, reparte sus capas ella misma.
    let own = !b.anon && !b.holder && depth == 0 && (g.position != 0 && g.z_set || g.lifted || matches!(g.position, 3 | 4) || g.opacity < 1.0 || turned(g) || !g.mask.is_empty());
    let first = self.layers.len();
    let mut bx = base_x + b.x;
    let mut by = base_y + b.y;
    if b.anon || b.holder {
        for &child in &b.children {
            self.around = around;
            self.paint(child, bx, by, shift, depth + 1);
        }
        return;
    }
    let (dx, dy) = drift(e, b, around);
    (bx, by) = (bx + dx, by + dy);

    let m = b.m;
    let left = bx + m[3];
    let top = by + m[0];
    let w = (b.w - m[1] - m[3]).max(0.0);
    let h = (b.h - m[0] - m[2]).max(0.0);
    let cx = bx + b.left;
    let cy = by + b.top;
    self.bottom = self.bottom.max(top + scroll_y + h);

    // Invisible: ocupa su sitio, pero ni se pinta ni se pulsa. Lo de dentro puede verse.
    let was = self.canvas.mute(g.hidden);
    if w > 0.0 && h > 0.0 && !g.hidden { self.note(b.node, (left, top, left + w, top + h)) }
    let bg = if g.bg.text { 0 } else { s.background.unwrap_or(0) };
    let bws = e.bws();
    let round = Round::of(&g.corners, w, h);
    let radius = round.most();

    // Debajo de un diálogo la página se oscurece y no se puede pulsar.
    if e.tag == "dialog" && !g.hidden && g.position == 3 && g.z_index > i32::MAX - 2000 {
        let (ww, wh) = (self.canvas.width() as f32, self.canvas.height() as f32);
        self.canvas.fill_rect(0.0, 0.0, ww, wh, 0x3300_0000);
        self.hits.push(((0.0, 0.0, ww, wh), b.node));
        self.note(b.node, (left, top, left + w, top + h));
    }
    // La primera escrita queda encima.
    for sh in g.shadows.iter().rev() { self.canvas.draw_shadow(left, top, w, h, radius, *sh) }

    let control = is_control(e);
    let mark = matches!(e.kind.as_str(), "checkbox" | "radio" | "range") && e.tag == "input";
    if !mark { self.canvas.draw_frame(left, top, w, h, round, bg, bws, [0, 1, 2, 3].map(|i| s.border_tone(i)), s.border_styles); }
    if let Some(i) = e.control.filter(|_| w > 0.0 && h > 0.0 && !g.hidden) {
        // Solo cuenta lo que se ve dentro de los recortes de sus padres.
        let (l, t, r, d) = self.canvas.clip_bounds();
        let hit = (left.max(l), top.max(t), (left + w).min(r), (top + h).min(d));
        if control || hit.2 > hit.0 && hit.3 > hit.1 {
            self.fields.push(FieldRect { area: (left, top, left + w, top + h), hit, control: i, elem: control.then_some(b.node) });
        }
        if e.edit.is_some() && matches!(e.tag.as_str(), "button" | "select") {
            self.canvas.draw_box_frame(left - 2.0, top - 2.0, w + 4.0, h + 4.0, radius + 2.0, 0, [2.0; 4], 0xff17_62df, false);
        }
    }

    if !g.bg.is_empty() && !g.bg.text && w > 0.0 && h > 0.0 {
        let area = (left + bws[3], top + bws[0], w - bws[1] - bws[3], h - bws[0] - bws[2]);
        crate::shade::paint_backdrop(&g.bg, area, round.less(bws), images, self.cache, &mut self.canvas);
    }

    for sh in g.insets.iter().rev() { self.canvas.draw_inner_shadow((left + bws[3], top + bws[0], w - bws[1] - bws[3], h - bws[0] - bws[2]), round.less(bws), *sh) }

    let key = e.font_key();
    if control {
        paint_static_control(e, key, fonts, &mut self.canvas, left, top, w, h, bws, b.children.len(), s.color);
    } else if e.tag == "svg" {
        if self.canvas.intersects(cx, cy, b.cw, b.ch) {
            let (vx, vy, vw, vh) = if e.view[2] > 0.0 { (e.view[0], e.view[1], e.view[2], e.view[3]) } else { (0.0, 0.0, b.cw, b.ch) };
            let scale = (b.cw / vw.max(0.001)).min(b.ch / vh.max(0.001));
            let tx = cx + (b.cw - vw * scale) * 0.5 - vx * scale;
            let ty = cy + (b.ch - vh * scale) * 0.5 - vy * scale;
            if g.overflow_hidden { self.canvas.push_clip(cx, cy, b.cw, b.ch, 0.0) }
            self.canvas.draw_shapes(&e.polygons, scale, tx, ty);
            if g.overflow_hidden { self.canvas.pop_clip() }
        }
    } else if e.tag == "video" {
        if b.cw > 0.0 && b.ch > 0.0 {
            self.canvas.fill_rect(cx, cy, b.cw, b.ch, 0xff00_0000);
            if !e.url.is_empty() {
                self.canvas.draw_image(self.cache, images, &e.url, cx, cy, b.cw, b.ch, 0.0);
            }
        }
    } else if e.tag == "canvas" {
        self.canvas.draw_image(self.cache, images, &e.url, cx, cy, b.cw, b.ch, radius);
    } else if e.tag == "img" {
        if b.cw > 0.0 && b.ch > 0.0 {
            // `object-fit`: cómo se ajusta a una caja de otra forma.
            let (iw, ih) = images.get(&e.url).map_or((0.0, 0.0), |i| (i.width() as f32, i.height() as f32));
            let k = if iw < 1.0 || ih < 1.0 { 0.0 } else { let (a, b) = (b.cw / iw, b.ch / ih); match g.object_fit { 1 => a.min(b), 2 => a.max(b), 3 => 1.0, 4 => a.min(b).min(1.0), _ => 0.0 } };
            let drew = if k > 0.0 {
                self.canvas.push_clip(cx, cy, b.cw, b.ch, round.less([top - cy, 0.0, 0.0, left - cx].map(|v| -v)));
                let (w, h) = (iw * k, ih * k);
                let drew = self.canvas.draw_image(self.cache, images, &e.url, cx + (b.cw - w) / 2.0, cy + (b.ch - h) / 2.0, w, h, 0.0);
                self.canvas.pop_clip();
                drew
            } else { self.canvas.draw_image(self.cache, images, &e.url, cx, cy, b.cw, b.ch, round.less([cy - top, 0.0, 0.0, cx - left])) };
            if !drew && !e.label.is_empty() {
                let tw = fonts.measure(key, &e.label);
                let lh = fonts.linespace(key);
                let tx = cx + (b.cw - tw) * 0.5;
                let ty = cy + (b.ch - lh) * 0.5;
                self.canvas.push_clip(cx, cy, b.cw, b.ch, 0.0);
                self.canvas.draw_text(fonts, key, s.color, &e.label, tx, ty, lh);
                self.canvas.pop_clip();
            }
        }
    }
    if g.list_item && g.list_style != 0 && s.display == Display::Block {
        paint_marker(e, key, fonts, &mut self.canvas, cx, cy);
    }

    self.canvas.mute_as(was);

    // Lo que se sale de la página entera se ve desplazándola, no se recorta.
    let clip = g.overflow_hidden && !matches!(e.tag.as_str(), "html" | "body") && b.cw > 0.0 && b.ch > 0.0;
    let inner = (left + bws[3], top + bws[0], (w - bws[1] - bws[3]).max(0.0), (h - bws[0] - bws[2]).max(0.0));
    let mut moved = 0.0;
    let bottom = self.bottom;
    if clip {
        self.canvas.push_clip(inner.0, inner.1, inner.2, inner.3, radius);
        if g.scrolls {
            let room = inner.3 - s.padding[0] - s.padding[2];
            let most = (extent(elems, frags, idx, 0) - room).max(0.0);
            if most > 1.0 {
                moved = e.scroll.clamp(0.0, most);
                let c = self.canvas.clip_bounds();
                self.scrollers.push(Scroller { area: c, elem: b.node, most });
            }
        }
    }
    for &child in &b.children {
        self.around = (b.cw, b.ch);
        self.paint(child, cx, cy - moved, shift + moved, depth + 1);
    }
    if own { self.stack(first) }
    if clip {
        if !g.hidden && (self.scrollers.last().is_some_and(|z| z.elem == b.node) || moved > 0.0) {
            if let Some(z) = self.scrollers.iter().rev().find(|z| z.elem == b.node) {
                let size = (inner.3 * inner.3 / (inner.3 + z.most)).max(24.0).min(inner.3);
                let at = inner.1 + (inner.3 - size) * moved / z.most;
                self.canvas.fill_round_rect(inner.0 + inner.2 - 8.0, at + 2.0, 5.0, size - 4.0, 2.5, 0x6020_2833);
            }
        }
        self.canvas.pop_clip();
        self.bottom = bottom;
    }

    if e.tag == "a" && !e.url.is_empty() && !g.hidden && w > 0.0 && h > 0.0 {
        self.links.push((left, top, left + w, top + h, e.url.clone()));
    }
}
}

/// Imagen de fondo con su medida, su sitio y su repetición, recortada a la caja.
/// Punto o número de un elemento de lista, a la izquierda de su contenido.
fn paint_marker(e: &ElementData, key: FontKey, fonts: &FontBook, canvas: &mut Canvas, x: f32, y: f32) {
    let s = &e.style;
    let line = s.layout.line.filter(|l| *l > 0.0).unwrap_or_else(|| fonts.linespace(key));
    let dot = (s.size * 0.34).max(3.0);
    let (left, mid) = (x - s.size * 0.5 - dot, y + line * 0.5);
    match s.layout.list_style {
        1 => canvas.fill_round_rect(left, mid - dot / 2.0, dot, dot, dot / 2.0, s.color),
        2 => canvas.draw_box_frame(left, mid - dot / 2.0, dot, dot, dot / 2.0, 0, [1.0; 4], s.color, false),
        3 => canvas.fill_rect(left, mid - dot / 2.0, dot, dot, s.color),
        kind => {
            let text = match kind {
                5 => format!("{}.", char::from(b'a' + ((e.ordinal - 1) % 26) as u8)),
                6 => format!("{}.", roman(e.ordinal)),
                _ => format!("{}.", e.ordinal),
            };
            let w = fonts.measure(key, &text);
            canvas.draw_text(fonts, key, s.color, &text, x - w - s.size * 0.35, y, line);
        }
    }
}

fn roman(mut n: usize) -> String {
    let mut out = String::new();
    for (v, t) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] {
        while n >= v && out.len() < 40 { out.push_str(t); n -= v }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn paint_static_control(
    e: &ElementData,
    key: FontKey,
    fonts: &FontBook,
    canvas: &mut Canvas,
    left: f32,
    top: f32,
    w: f32,
    h: f32,
    bws: [f32; 4],
    child_count: usize,
    fg: u32,
) {
    if e.kind == "hidden" || w < 1.0 || h < 1.0 {
        return;
    }
    let s = &e.style;
    let inner_x = left + bws[3];
    let inner_y = top + bws[0];
    let inner_w = (w - bws[1] - bws[3]).max(1.0);
    let inner_h = (h - bws[0] - bws[2]).max(1.0);

    if is_button(e) {
        // Con algo dentro, se pinta como cualquier caja.
        if e.tag == "button" && child_count > 0 { return }
        let label = if !e.label.is_empty() { &e.label } else { &e.value };
        if label.is_empty() {
            return;
        }
        let tw = fonts.measure(key, label);
        let lh = fonts.linespace(key);
        canvas.push_clip(inner_x, inner_y, inner_w, inner_h, 0.0);
        canvas.draw_text(
            fonts,
            key,
            fg,
            label,
            left + (w - tw) * 0.5,
            top + (h - lh) * 0.5,
            lh,
        );
        canvas.pop_clip();
        return;
    }

    if e.tag == "select" {
        let caption = if !e.choices.is_empty() {
            let idx = e.choices.iter().rposition(|c| c.2).unwrap_or(0);
            e.choices[idx].0.as_str()
        } else if !e.label.is_empty() {
            e.label.as_str()
        } else {
            e.value.as_str()
        };
        let lh = fonts.linespace(key);
        canvas.push_clip(inner_x, inner_y, inner_w, inner_h, 0.0);
        canvas.draw_text(
            fonts,
            key,
            fg,
            caption,
            left + s.padding[3] + bws[3] + 4.0,
            top + (h - lh) * 0.5,
            lh,
        );
        canvas.pop_clip();
        if !s.layout.bare && w > 24.0 {
            // La flecha de que hay más para elegir.
            let (x, y) = (left + w - bws[1] - 12.0, top + h * 0.5);
            for (a, b) in [(-4.0, 0.0), (0.0, 4.0)] {
                let (ya, yb) = if a < 0.0 { (-2.0, 2.0) } else { (2.0, -2.0) };
                canvas.fill_svg_group(&[vec![(x + a, y + ya - 0.8), (x + b, y + yb - 0.8), (x + b, y + yb + 0.8), (x + a, y + ya + 0.8)]], 1.0, 0.0, 0.0, fg);
            }
        }
        return;
    }

    if matches!(e.kind.as_str(), "checkbox" | "radio") {
        paint_check(e, canvas, left, top, w, h);
        return;
    }
    if e.kind == "range" {
        let (lo, hi) = (e.view[0], e.view[1].max(e.view[0]));
        let at = e.value.trim().parse::<f32>().unwrap_or((lo + hi) / 2.0).clamp(lo, hi);
        let part = if hi > lo { (at - lo) / (hi - lo) } else { 0.0 };
        let (r, mid) = (8.0f32.min(w / 2.0), top + h / 2.0);
        let x = left + r + (w - 2.0 * r) * part;
        canvas.fill_round_rect(left, mid - 2.5, w, 5.0, 2.5, 0xffd3_d7dd);
        canvas.fill_round_rect(left, mid - 2.5, x - left, 5.0, 2.5, 0xff17_62df);
        canvas.fill_round_rect(x - r, mid - r, 2.0 * r, 2.0 * r, r, 0xff17_62df);
        return;
    }
    if e.kind == "file" { return }

    let t = text_box(e, fonts, (left, top, left + w, top + h));
    let shown = shown(e, &e.value);
    let lines = rows(e, fonts, key, &shown, t.w);
    let (sx, sy) = e.edit.as_ref().map_or((0.0, 0.0), |f| offset(e, fonts, key, &shown, &lines, spot(e, f.caret, &e.value), &t));
    canvas.push_clip(t.x - 1.0, t.y, t.w + 2.0, t.h, 0.0);
    if shown.is_empty() && !e.label.is_empty() {
        let (key, color) = match &e.hint {
            Some(h) => { let g = &h.layout; let a = ((h.color >> 24) as f32 * g.opacity.clamp(0.0, 1.0)) as u32; (FontKey::new(h.size, h.bold, g.italic, g.mono).of(g.family).tuned(g.weight, g.letter), h.color & 0xff_ffff | a << 24) }
            None => (key, 0xff75_7575),
        };
        canvas.draw_text(fonts, key, color, &e.label, t.x, t.y, t.line);
    }
    let marked = e.edit.as_ref().and_then(|f| f.selection()).map(|(a, b)| (spot(e, a, &e.value), spot(e, b, &e.value)));
    let caret = e.edit.as_ref().filter(|f| f.caret_shown()).map(|f| spot(e, f.caret, &e.value));
    let row = caret.map(|c| row_of(&lines, c));
    for (i, &(a, b)) in lines.iter().enumerate() {
        let y = t.y + i as f32 * t.line - sy;
        if y + t.line < t.y || y > t.y + t.h { continue }
        let at = |p: usize| t.x - sx + fonts.measure(key, &shown[a..p]);
        if let Some((from, to)) = marked.map(|(f, g)| (f.max(a), g.min(b))).filter(|(f, g)| f < g) {
            canvas.fill_rect(at(from), y, at(to) - at(from), t.line, crate::edit::SELECTION_BG);
        }
        canvas.draw_text(fonts, key, fg, &shown[a..b], t.x - sx, y, t.line);
        if row == Some(i) {
            canvas.fill_rect(at(caret.unwrap_or(a).min(b)), y + 1.0, 1.4, t.line - 2.0, fg);
        }
    }
    canvas.pop_clip();
}

/// Hueco del texto de un campo dentro de su caja.
struct TextBox { x: f32, y: f32, w: f32, h: f32, line: f32 }

fn text_box(e: &ElementData, fonts: &FontBook, (l, t, r, b): (f32, f32, f32, f32)) -> TextBox {
    let (p, bw) = (e.style.padding, e.bws());
    let own = fonts.linespace(e.font_key());
    let line = if e.tag == "textarea" { e.style.layout.line.filter(|l| *l >= own * 0.8).unwrap_or(own) } else { own };
    let (x, w) = (l + p[3] + bw[3], (r - l - p[1] - p[3] - bw[1] - bw[3]).max(1.0));
    let (y, h) = if e.tag == "textarea" {
        (t + p[0] + bw[0], (b - t - p[0] - p[2] - bw[0] - bw[2]).max(line))
    } else {
        // En una línea va centrado entre los bordes.
        (t + bw[0] + ((b - t - bw[0] - bw[2]) - line) * 0.5, line)
    };
    TextBox { x, y, w, h, line }
}

const DOT: &str = "\u{2022}";

/// Una contraseña se ve como puntos.
fn shown(e: &ElementData, value: &str) -> String {
    if e.kind == "password" { DOT.repeat(value.chars().count()) } else { value.to_owned() }
}
/// Posición del cursor en el texto que se ve.
fn spot(e: &ElementData, caret: usize, value: &str) -> usize {
    let caret = caret.min(value.len());
    if e.kind == "password" { value[..caret].chars().count() * DOT.len() } else { caret }
}

/// Renglones del campo, como trozos del texto. Solo parte los de varias líneas.
fn rows(e: &ElementData, fonts: &FontBook, key: FontKey, text: &str, width: f32) -> Vec<(usize, usize)> {
    if !e.multiline { return vec![(0, text.len())] }
    let mut out = Vec::new();
    let mut from = 0;
    for part in text.split('\n') {
        let end = from + part.len();
        let (mut start, mut space, mut wide, mut buf) = (from, None, 0.0, [0u8; 4]);
        for (i, c) in part.char_indices() {
            let i = from + i;
            wide += fonts.measure(key, c.encode_utf8(&mut buf));
            if wide > width && i > start && c != ' ' {
                let cut = space.filter(|s| *s > start).unwrap_or(i);
                out.push((start, cut));
                start = cut;
                space = None;
                wide = fonts.measure(key, &text[start..i + c.len_utf8()]);
            }
            if c == ' ' { space = Some(i + 1) }
        }
        out.push((start, end));
        from = end + 1;
    }
    out
}
fn row_of(lines: &[(usize, usize)], caret: usize) -> usize {
    lines.iter().rposition(|l| l.0 <= caret).unwrap_or(0)
}

/// Cuánto se corre el texto para que se vea el cursor.
fn offset(e: &ElementData, fonts: &FontBook, key: FontKey, text: &str, lines: &[(usize, usize)], caret: usize, t: &TextBox) -> (f32, f32) {
    let row = row_of(lines, caret);
    let x = if e.multiline { 0.0 } else { (fonts.measure(key, &text[..caret]) - t.w + 2.0).max(0.0) };
    (x, ((row + 1) as f32 * t.line - t.h).max(0.0))
}

fn nearest(fonts: &FontBook, key: FontKey, text: &str, (a, b): (usize, usize), x: f32) -> usize {
    let (mut at, mut buf) = (0.0, [0u8; 4]);
    for (i, c) in text[a..b].char_indices() {
        let w = fonts.measure(key, c.encode_utf8(&mut buf));
        if x < at + w * 0.5 { return a + i }
        at += w;
    }
    b
}

/// Letra que hay en un punto de la ventana.
pub fn caret_at(e: &ElementData, edit: &EditBox, fonts: &FontBook, area: (f32, f32, f32, f32), x: f32, y: f32) -> usize {
    let (key, t) = (e.font_key(), text_box(e, fonts, area));
    let text = shown(e, &edit.text);
    let lines = rows(e, fonts, key, &text, t.w);
    let caret = spot(e, edit.caret, &edit.text);
    // Si no se estaba escribiendo aquí, el texto se ve desde el principio.
    let (sx, sy) = if e.edit.is_some() { offset(e, fonts, key, &text, &lines, caret, &t) } else { (0.0, 0.0) };
    let row = (((y - t.y + sy) / t.line).floor().max(0.0) as usize).min(lines.len() - 1);
    let at = nearest(fonts, key, &text, lines[row], x - t.x + sx);
    if e.kind == "password" { edit.text.char_indices().nth(at / DOT.len()).map_or(edit.text.len(), |c| c.0) } else { at }
}

/// Letra que queda encima o debajo del cursor.
pub fn caret_row(e: &ElementData, edit: &EditBox, fonts: &FontBook, area: (f32, f32, f32, f32), step: i32) -> usize {
    let (key, t) = (e.font_key(), text_box(e, fonts, area));
    let lines = rows(e, fonts, key, &edit.text, t.w);
    let row = row_of(&lines, edit.caret);
    let to = row as i32 + step;
    if to < 0 { return 0 }
    if to as usize >= lines.len() { return edit.text.len() }
    let x = fonts.measure(key, &edit.text[lines[row].0..edit.caret]);
    nearest(fonts, key, &edit.text, lines[to as usize], x)
}

/// Casilla u opción, marcada o sin marcar.
fn paint_check(e: &ElementData, canvas: &mut Canvas, left: f32, top: f32, w: f32, h: f32) {
    let side = w.min(h);
    let (x, y) = (left + (w - side) * 0.5, top + (h - side) * 0.5);
    let round = if e.kind == "radio" { side * 0.5 } else { side * 0.18 };
    let blue = 0xff17_62df;
    let edge = if e.checked || e.edit.is_some() { blue } else { 0xff76_7f8b };
    let fill = if e.checked && e.kind == "checkbox" { blue } else { 0xffff_ffff };
    canvas.draw_box_frame(x, y, side, side, round, fill, [1.0; 4], edge, false);
    if !e.checked { return }
    if e.kind == "radio" {
        canvas.fill_round_rect(x + side * 0.25, y + side * 0.25, side * 0.5, side * 0.5, side * 0.25, blue);
    } else {
        let tick = vec![(0.20, 0.52), (0.30, 0.42), (0.43, 0.56), (0.71, 0.27), (0.81, 0.37), (0.43, 0.76)];
        canvas.fill_svg_group(&[tick], side, x, y, 0xffff_ffff);
    }
}

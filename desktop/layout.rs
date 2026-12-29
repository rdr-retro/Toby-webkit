//! Box/flow/flex layout and painting of ASTEROID's `Visual` stream.
//!
//! Everything is laid out in document coordinates and software-rendered into
//! a tiny-skia pixmap. No native controls are created: form widgets are painted
//! statically (box, border, value or placeholder text).

use crate::flow::Flow;
use crate::fonts::{FontBook, FontKey};
use crate::paint::{alpha_of, Canvas};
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
    pub style: Style,
    pub url: String,
    pub label: String,
    pub kind: String,
    pub value: String,
    pub view: [f32; 4],
    pub polygons: Vec<(u32, Vec<Vec<(f32, f32)>>)>,
    pub bg_image: String,
    pub choices: Vec<(String, String, bool)>,
    pub children: Vec<Child>,
    /// Destino del enlace que la contiene, si hay alguno.
    pub link: String,
    /// Lleva `align`: mueve también las cajas que tiene dentro.
    pub moves: bool,
    /// Número que le toca en su lista.
    pub ordinal: usize,
}

impl ElementData {
    pub fn is_block(&self) -> bool {
        matches!(
            self.style.display,
            Display::Block
                | Display::Flex
                | Display::Grid
                | Display::Row
                | Display::Table
                | Display::Cell
        )
    }

    pub fn gone(&self) -> bool {
        self.style.layout.hidden
            || self.style.display_none
            || self.style.layout.opacity == 0.0
    }

    pub fn absolute(&self) -> bool {
        matches!(self.style.layout.position, 2 | 3)
    }

    pub fn bws(&self) -> [f32; 4] {
        if self.style.border_style {
            self.style.border_widths.map(|v| v.max(0.0).min(100.0))
        } else {
            [0.0; 4]
        }
    }

    pub fn font_key(&self) -> FontKey {
        FontKey::new(
            self.style.size,
            self.style.bold,
            self.style.layout.italic,
            self.style.layout.mono,
        )
    }
}

pub struct Tree {
    pub elems: Vec<ElementData>,
}

fn is_button(e: &ElementData) -> bool {
    e.tag == "button" || matches!(e.kind.as_str(), "button" | "submit" | "reset")
}

impl Tree {
    pub fn from_visuals(visuals: &[Visual], base_url: &str) -> Self {
        let mut root_style = Style {
            display: Display::Block,
            size: 16.0,
            ..Style::default()
        };
        root_style.margin = [0.0; 4];
        root_style.padding = [0.0; 4];
        let mut elems = vec![ElementData {
            tag: "#document".to_owned(),
            style: root_style,
            url: String::new(),
            label: String::new(),
            kind: String::new(),
            value: String::new(),
            view: [0.0; 4],
            polygons: Vec::new(),
            bg_image: String::new(),
            choices: Vec::new(),
            children: Vec::new(),
            link: String::new(),
            moves: false,
            ordinal: 0,
        }];
        let mut stack: Vec<usize> = vec![0];
        for v in visuals {
            match v {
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
                    kind,
                    value,
                    view,
                    polygons,
                    ..
                } => {
                    let d = (*depth + 1).min(stack.len());
                    stack.truncate(d);
                    if stack.is_empty() {
                        stack.push(0);
                    }
                    let parent = *stack.last().unwrap_or(&0);
                    let bg_image = if style.layout.bg_image.is_empty()
                        || style.layout.bg_image.starts_with("data:")
                    {
                        style.layout.bg_image.clone()
                    } else {
                        web::resolve_url(base_url, &style.layout.bg_image)
                    };
                    let idx = elems.len();
                    let link = if tag == "a" && !url.is_empty() { url.clone() } else { elems[parent].link.clone() };
                    let ordinal = 1 + if style.layout.list_item { elems[parent].children.iter().filter(|c| matches!(c, Child::Elem(c) if elems[*c].style.layout.list_item)).count() } else { 0 };
                    elems.push(ElementData {
                        link,
                        moves: style.layout.moves,
                        ordinal,
                        tag: tag.clone(),
                        style: style.clone(),
                        url: url.clone(),
                        label: label.clone(),
                        kind: kind.clone(),
                        value: value.clone(),
                        view: *view,
                        polygons: polygons.clone(),
                        bg_image,
                        choices: Vec::new(),
                        children: Vec::new(),
                    });
                    elems[parent].children.push(Child::Elem(idx));
                    stack.push(idx);
                }
            }
        }
        Self { elems }
    }

    /// Candidate image URLs (already resolved) to fetch for this page.
    pub fn image_candidates(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for e in &self.elems[1..] {
            if matches!(e.tag.as_str(), "img" | "video") && !e.url.is_empty() && seen.insert(e.url.clone()) {
                out.push(e.url.clone());
            }
            if !e.bg_image.is_empty() && seen.insert(e.bg_image.clone()) {
                out.push(e.bg_image.clone());
            }
        }
        out
    }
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

pub struct Rendered {
    pub canvas: Canvas,
    pub links: Vec<LinkRect>,
    pub content_height: f32,
}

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
    let bg = page_bg.unwrap_or(0xffff_ffff);
    let mut canvas = Canvas::new(viewport_px.0, viewport_px.1, bg);
    let mut links = Vec::new();
    let mut max_doc_bottom: f32 = top_pad + frags[root].h;
    paint_box(
        &tree.elems,
        frags,
        root,
        0.0,
        top_pad - scroll_y,
        scroll_y,
        fonts,
        images,
        pixmap_cache,
        &mut canvas,
        &mut links,
        &mut max_doc_bottom,
        0,
    );
    Rendered {
        canvas,
        links,
        content_height: max_doc_bottom.max(top_pad + frags[root].h),
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_box(
    elems: &[ElementData],
    frags: &[Fragment],
    idx: usize,
    base_x: f32,
    base_y: f32,
    scroll_y: f32,
    fonts: &FontBook,
    images: &HashMap<String, RgbaImage>,
    pixmap_cache: &mut HashMap<String, Pixmap>,
    canvas: &mut Canvas,
    links: &mut Vec<LinkRect>,
    max_doc_bottom: &mut f32,
    depth: usize,
) {
    if depth > 300 || idx >= frags.len() {
        return;
    }
    let b = &frags[idx];
    let e = &elems[b.node];
    let s = &e.style;
    let g = &s.layout;

    if let Some(text) = &b.text {
        let key = e.font_key();
        let line_h = b.h.max(1.0);
        let px = base_x + b.x;
        let py = base_y + b.y;
        *max_doc_bottom = (*max_doc_bottom).max(py + scroll_y + b.h);
        if alpha_of(s.color) != 0 {
            let tw = fonts.measure(key, text);
            let baseline = canvas.draw_text(fonts, key, s.color, text, px, py, line_h);
            let th = (key.px() * 0.06).max(1.0);
            if s.underline {
                canvas.fill_rect(px, baseline + (key.px() * 0.07).max(1.0), tw, th, s.color);
            }
            if s.strike {
                canvas.fill_rect(px, py + line_h * 0.5, tw, th, s.color);
            }
        }
        if !e.link.is_empty() && b.w > 0.0 {
            links.push((px, py, px + b.w, py + line_h, e.link.clone()));
        }
        return;
    }

    let mut bx = base_x + b.x;
    let mut by = base_y + b.y;
    if b.anon || b.holder {
        for &child in &b.children {
            paint_box(elems, frags, child, bx, by, scroll_y, fonts, images, pixmap_cache, canvas, links, max_doc_bottom, depth + 1);
        }
        return;
    }
    if g.position == 1 {
        // Relativa: se mueve al pintar, sin cambiar el sitio de las demás.
        let near = |a: Option<f32>, b: Option<f32>| a.unwrap_or_else(|| -b.unwrap_or(0.0));
        bx += near(g.inset[3], g.inset[1]);
        by += near(g.inset[0], g.inset[2]);
    }
    bx += g.translate.0 + b.w * g.translate_pct.0 / 100.0;
    by += g.translate.1 + b.h * g.translate_pct.1 / 100.0;

    let m = b.m;
    let left = bx + m[3];
    let top = by + m[0];
    let w = (b.w - m[1] - m[3]).max(0.0);
    let h = (b.h - m[0] - m[2]).max(0.0);
    let cx = bx + b.left;
    let cy = by + b.top;
    *max_doc_bottom = (*max_doc_bottom).max(top + scroll_y + h);

    // Sin saber dibujar la máscara, mejor nada que un cuadro de color.
    let bg = if g.masked { 0 } else { s.background.unwrap_or(0) };
    let bws = e.bws();
    let radius = g.radius.max(0.0);

    if let Some(sh) = g.shadow {
        canvas.draw_shadow(left, top, w, h, radius, sh);
    }

    let control = matches!(e.tag.as_str(), "input" | "textarea" | "button" | "select");
    canvas.draw_box_frame(left, top, w, h, radius, bg, bws, s.border_color, false);

    if !e.bg_image.is_empty() && w > 0.0 && h > 0.0 {
        let area = (left + bws[3], top + bws[0], w - bws[1] - bws[3], h - bws[0] - bws[2]);
        paint_background(e, area, radius, images, pixmap_cache, canvas);
    }

    let key = e.font_key();
    if control {
        paint_static_control(e, key, fonts, canvas, left, top, w, h, bws, b.children.len(), s.color);
    } else if e.tag == "svg" {
        if b.cw > 0.0 && b.ch > 0.0 {
            let (vx, vy, vw, vh) = (e.view[0], e.view[1], e.view[2], e.view[3]);
            let scale = (b.cw / vw.max(0.001)).min(b.ch / vh.max(0.001));
            let tx = cx + (b.cw - vw * scale) * 0.5 - vx * scale;
            let ty = cy + (b.ch - vh * scale) * 0.5 - vy * scale;
            for (fill, group) in &e.polygons {
                canvas.fill_svg_group(group, scale, tx, ty, *fill);
            }
        }
    } else if e.tag == "video" {
        if b.cw > 0.0 && b.ch > 0.0 {
            canvas.fill_rect(cx, cy, b.cw, b.ch, 0xff00_0000);
            if !e.url.is_empty() {
                canvas.draw_image(pixmap_cache, images, &e.url, cx, cy, b.cw, b.ch, 0.0);
            }
        }
    } else if e.tag == "img" {
        if b.cw > 0.0 && b.ch > 0.0 {
            let drew = canvas.draw_image(pixmap_cache, images, &e.url, cx, cy, b.cw, b.ch, radius);
            if !drew && !e.label.is_empty() {
                let tw = fonts.measure(key, &e.label);
                let lh = fonts.linespace(key);
                let tx = cx + (b.cw - tw) * 0.5;
                let ty = cy + (b.ch - lh) * 0.5;
                canvas.push_clip(cx, cy, b.cw, b.ch, 0.0);
                canvas.draw_text(fonts, key, s.color, &e.label, tx, ty, lh);
                canvas.pop_clip();
            }
        }
    }
    if g.list_item && g.list_style != 0 && s.display == Display::Block {
        paint_marker(e, key, fonts, canvas, cx, cy);
    }

    let clip = g.overflow_hidden && b.cw > 0.0 && b.ch > 0.0;
    if clip {
        canvas.push_clip(
            left + bws[3],
            top + bws[0],
            (w - bws[1] - bws[3]).max(0.0),
            (h - bws[0] - bws[2]).max(0.0),
            radius,
        );
    }

    for &child in &b.children {
        paint_box(
            elems,
            frags,
            child,
            cx,
            cy,
            scroll_y,
            fonts,
            images,
            pixmap_cache,
            canvas,
            links,
            max_doc_bottom,
            depth + 1,
        );
    }

    if clip {
        canvas.pop_clip();
    }

    if e.tag == "a" && !e.url.is_empty() && w > 0.0 && h > 0.0 {
        links.push((left, top, left + w, top + h, e.url.clone()));
    }
}

/// Imagen de fondo con su medida, su sitio y su repetición, recortada a la caja.
fn paint_background(e: &ElementData, (x, y, w, h): (f32, f32, f32, f32), radius: f32, images: &HashMap<String, RgbaImage>, cache: &mut HashMap<String, Pixmap>, canvas: &mut Canvas) {
    let Some(img) = images.get(&e.bg_image) else { return };
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    if iw < 1.0 || ih < 1.0 || w <= 0.0 || h <= 0.0 || !canvas.intersects(x, y, w, h) { return; }
    let g = &e.style.layout;
    let fixed = |px: Option<f32>, pct: Option<f32>, side: f32| px.or(pct.map(|p| side * p / 100.0));
    let (tw, th) = match g.bg_fit {
        1 => { let k = (w / iw).max(h / ih); (iw * k, ih * k) }
        2 => { let k = (w / iw).min(h / ih); (iw * k, ih * k) }
        3 => match (fixed(g.bg_size.0, g.bg_size_pct.0, w), fixed(g.bg_size.1, g.bg_size_pct.1, h)) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (a, a * ih / iw),
            (None, Some(b)) => (b * iw / ih, b),
            _ => (iw, ih),
        },
        _ => (iw, ih),
    };
    if tw < 0.5 || th < 0.5 { return; }
    let at = |px: f32, pct: Option<f32>, side: f32, size: f32| pct.map_or(px, |p| (side - size) * p / 100.0);
    let (ox, oy) = (at(g.bg_at.0, g.bg_at_pct.0, w, tw), at(g.bg_at.1, g.bg_at_pct.1, h, th));
    // Primera copia a la izquierda del borde y cuántas hacen falta.
    let span = |o: f32, size: f32, side: f32, again: bool| if again { let first = o - (o / size).ceil() * size; (first, (((side - first) / size).ceil() as i32).clamp(1, 400)) } else { (o, 1) };
    let ((x0, nx), (y0, ny)) = (span(ox, tw, w, g.bg_repeat.0), span(oy, th, h, g.bg_repeat.1));
    canvas.push_clip(x, y, w, h, radius);
    for j in 0..ny {
        for i in 0..nx {
            let (px, py) = (x + x0 + i as f32 * tw, y + y0 + j as f32 * th);
            if canvas.intersects(px, py, tw, th) { canvas.draw_image(cache, images, &e.bg_image, px, py, tw, th, 0.0); }
        }
    }
    canvas.pop_clip();
}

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
        let _ = child_count;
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
        return;
    }

    let tx = left + s.padding[3] + bws[3];
    let tw_max = (w - s.padding[1] - s.padding[3] - bws[1] - bws[3]).max(1.0);
    let ty = top + bws[0] + 1.0;
    let th = (h - bws[0] - bws[2] - 2.0).max(1.0);
    let lh = fonts.linespace(key);

    canvas.push_clip(tx, ty, tw_max, th, 0.0);
    if !e.value.is_empty() {
        if e.tag == "textarea" {
            for (i, line) in e.value.split('\n').enumerate() {
                canvas.draw_text(fonts, key, fg, line, tx, ty + i as f32 * lh, lh);
            }
        } else {
            let shown: String = if e.kind == "password" {
                "\u{2022}".repeat(e.value.chars().count())
            } else {
                e.value.clone()
            };
            canvas.draw_text(fonts, key, fg, &shown, tx, ty + (th - lh) * 0.5, lh);
        }
    } else if !e.label.is_empty() {
        canvas.draw_text(fonts, key, 0xff75_7575, &e.label, tx, ty + (th - lh) * 0.5, lh);
    }
    canvas.pop_clip();
}

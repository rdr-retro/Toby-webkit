//! Box/flow/flex layout and painting of ASTEROID's `Visual` stream.
//!
//! Everything is laid out in document coordinates and software-rendered into
//! a tiny-skia pixmap. No native controls are created: form widgets are painted
//! statically (box, border, value or placeholder text).

use crate::fonts::{FontBook, FontKey};
use crate::paint::{alpha_of, Canvas};
use crate::web::{self, Align, Display, Float, Style, Visual};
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
            self.style.layout.pre,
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
                    elems.push(ElementData {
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

#[derive(Debug, Clone)]
pub struct Fragment {
    pub node: usize,
    pub text: Option<String>,
    pub children: Vec<usize>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub cw: f32,
    pub ch: f32,
    pub left: f32,
    pub top: f32,
}

impl Fragment {
    fn new(node: usize, w: f32, h: f32, text: Option<String>) -> Self {
        Self {
            node,
            text,
            children: Vec::new(),
            x: 0.0,
            y: 0.0,
            w,
            h,
            cw: w,
            ch: h,
            left: 0.0,
            top: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowAlign {
    Align(Align),
    FloatLeft,
    FloatRight,
}

struct Row {
    parts: Vec<(f32, usize)>,
    width: f32,
    top: f32,
    h: f32,
    align: RowAlign,
}

struct FlowState {
    line: Vec<(f32, usize)>,
    rows: Vec<Row>,
    used: f32,
    y: f32,
    widest: f32,
    space: f32,
    cap: f32,
}

struct FlexItem {
    elem: Option<usize>,
    text: String,
    order: i32,
}

pub struct Layout<'a> {
    pub elems: &'a [ElementData],
    pub fonts: &'a FontBook,
    /// Decoded image dimensions keyed by resolved URL.
    pub image_dims: &'a HashMap<String, (u32, u32)>,
    pub viewport: (f32, f32),
    pub frags: Vec<Fragment>,
    boxes: usize,
    fragments: usize,
    aborted: bool,
}

fn offset_code(code: u8, free: f32) -> f32 {
    let f = if free.is_finite() { free.max(0.0) } else { 0.0 };
    match code {
        1 => 0.5 * f,
        2 => f,
        _ => 0.0,
    }
}

fn align_offset(a: Align, free: f32) -> f32 {
    let f = if free.is_finite() { free.max(0.0) } else { 0.0 };
    match a {
        Align::Center => 0.5 * f,
        Align::Right => f,
        _ => 0.0,
    }
}

fn row_offset(a: RowAlign, free: f32) -> f32 {
    let f = if free.is_finite() { free.max(0.0) } else { 0.0 };
    match a {
        RowAlign::Align(Align::Center) => 0.5 * f,
        RowAlign::Align(Align::Right) | RowAlign::FloatRight => f,
        _ => 0.0,
    }
}

fn justify_spec(j: u8) -> (f32, f32) {
    match j {
        3 => (-1.0, 0.0),
        4 => (1.0, 1.0),
        _ => (0.0, 0.5),
    }
}

fn expand_tabs(s: &str, tab: usize) -> String {
    let mut out = String::with_capacity(s.len());
    let mut col = 0usize;
    for c in s.chars() {
        if c == '\t' {
            let n = tab - (col % tab);
            for _ in 0..n {
                out.push(' ');
            }
            col += n;
        } else {
            out.push(c);
            col += 1;
        }
    }
    out
}

fn is_coll_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{000c}')
}

fn clean(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

impl<'a> Layout<'a> {
    pub fn new(
        elems: &'a [ElementData],
        fonts: &'a FontBook,
        image_dims: &'a HashMap<String, (u32, u32)>,
        viewport: (f32, f32),
    ) -> Self {
        Self {
            elems,
            fonts,
            image_dims,
            viewport,
            frags: Vec::new(),
            boxes: 0,
            fragments: 0,
            aborted: false,
        }
    }

    pub fn layout_root(&mut self, width: f32) -> usize {
        self.layout(0, width, false, None, None, None)
    }

    fn place(&mut self, parent: usize, child: usize, x: f32, y: f32) {
        if parent == child || child >= self.frags.len() || parent >= self.frags.len() {
            return;
        }
        self.frags[child].x = clean(x, 0.0);
        self.frags[child].y = clean(y, 0.0);
        self.frags[parent].children.push(child);
    }

    fn new_text_frag(&mut self, n_idx: usize, text: String, w: f32, h: f32) -> usize {
        self.fragments += 1;
        if self.fragments > 100000 {
            self.aborted = true;
        }
        let idx = self.frags.len();
        self.frags
            .push(Fragment::new(n_idx, clean(w, 0.0).max(0.0), clean(h, 1.0).max(0.0), Some(text)));
        idx
    }

    #[allow(clippy::too_many_arguments)]
    pub fn layout(
        &mut self,
        n_idx: usize,
        available: f32,
        shrink: bool,
        forced: Option<f32>,
        forced_h: Option<f32>,
        parent_h: Option<f32>,
    ) -> usize {
        self.boxes += 1;
        if self.boxes > 75000 {
            self.aborted = true;
        }
        let elems = self.elems;
        let e = &elems[n_idx];
        let s = &e.style;
        let g = &s.layout;
        let m = [
            clean(s.margin[0], 0.0),
            clean(s.margin[1], 0.0),
            clean(s.margin[2], 0.0),
            clean(s.margin[3], 0.0),
        ];
        let bws = e.bws();
        let pt = s.padding[0] + bws[0];
        let pr = s.padding[1] + bws[1];
        let pb = s.padding[2] + bws[2];
        let pl = s.padding[3] + bws[3];
        let dx = pl + pr;
        let dy = pt + pb;
        let (mt, mr, mb, ml) = (m[0], m[1], m[2], m[3]);

        let w_px = s.width.unwrap_or(-1.0);
        let h_px = s.height.unwrap_or(-1.0);
        let wp = g.width_pct.unwrap_or(-1.0);
        let hp = g.height_pct.unwrap_or(-1.0);
        let minw = g.min_width;
        let maxw = g.max_width.unwrap_or(-1.0);
        let maxp = g.max_pct.unwrap_or(-1.0);
        let minh = g.min_height;
        let maxh = g.max_height;

        let avail = clean(available, self.viewport.0).max(0.0);
        let mut extent = (avail - ml - mr - dx).max(1.0);
        let constraint = if maxp < 0.0 { maxw } else { avail * maxp / 100.0 };
        if constraint >= 0.0 {
            extent = extent.min((constraint - if g.border_box { dx } else { 0.0 }).max(1.0));
        }
        let explicit = if wp < 0.0 { w_px } else { avail * wp / 100.0 };
        let width: Option<f32> = if let Some(f) = forced {
            Some((f - ml - mr - dx).max(1.0))
        } else if explicit >= 0.0 {
            Some(extent.min((explicit - if g.border_box { dx } else { 0.0 }).max(0.0)))
        } else {
            None
        };
        let vh = parent_h.unwrap_or(self.viewport.1);
        let height: Option<f32> = if let Some(fh) = forced_h {
            Some((fh - dy).max(0.0))
        } else if h_px >= 0.0 {
            Some((h_px - if g.border_box { dy } else { 0.0 }).max(0.0))
        } else if hp >= 0.0 && vh != 0.0 {
            Some((vh * hp / 100.0 - if g.border_box { dy } else { 0.0 }).max(0.0))
        } else {
            None
        };
        let cap = width.unwrap_or(extent).max(0.0);
        let fit = width.is_none() && (shrink || !e.is_block() || s.float != Float::None);

        let box_idx = self.frags.len();
        self.frags.push(Fragment::new(n_idx, 0.0, 0.0, None));

        let tag = e.tag.as_str();
        let (intrinsic, natural_h) = if self.aborted {
            (0.0, 0.0)
        } else if matches!(tag, "input" | "textarea" | "button" | "select") {
            let f = e.font_key();
            let label_or_value = if !e.label.is_empty() {
                e.label.as_str()
            } else {
                e.value.as_str()
            };
            let mut intrinsic = if is_button(e) {
                self.fonts.measure(f, label_or_value)
            } else {
                150.0
            };
            let mut natural_h = self.fonts.linespace(f);
            if is_button(e) && label_or_value.is_empty() && !e.children.is_empty() {
                let (i2, h2) = self.flow(box_idx, cap, true, height);
                intrinsic = i2;
                natural_h = h2;
            }
            if tag == "select" {
                let mut mx = 0.0f32;
                for (caption, _, _) in &e.choices {
                    mx = mx.max(self.fonts.measure(f, caption));
                }
                intrinsic = mx + 32.0;
                natural_h = natural_h.max(18.0);
            }
            if tag == "textarea" {
                natural_h *= 2.0;
            }
            (intrinsic, natural_h)
        } else if matches!(tag, "img" | "svg" | "video") {
            let photo = if matches!(tag, "img" | "video") {
                self.image_dims.get(&e.url).copied()
            } else {
                None
            };
            let (iw, ih) = if let Some((pw, ph)) = photo {
                (pw as f32, ph as f32)
            } else if tag == "video" {
                (320.0, 180.0)
            } else if tag == "svg" {
                (e.view[2], e.view[3])
            } else {
                let f = e.font_key();
                let mw = self.fonts.measure(f, &e.label);
                let mh = if !e.label.is_empty() {
                    self.fonts.linespace(f)
                } else {
                    0.0
                };
                (mw, mh)
            };
            let h_val = height.unwrap_or(0.0);
            let intrinsic = if height.is_none() || ih == 0.0 {
                iw
            } else {
                h_val * iw / ih
            };
            let base_w = if width.is_none() {
                cap.min(intrinsic)
            } else {
                width.unwrap_or(cap)
            };
            let natural_h = if iw != 0.0 { base_w * ih / iw } else { ih };
            (intrinsic, natural_h)
        } else if matches!(
            s.display,
            Display::Flex | Display::InlineFlex | Display::Grid | Display::Row
        ) {
            self.flex(box_idx, cap, height, fit)
        } else {
            self.flow(box_idx, cap, fit, height)
        };

        let cw_target = if let Some(w) = width {
            w
        } else if fit {
            extent.min(intrinsic)
        } else {
            extent
        };
        let minimum = (minw - if g.border_box { dx } else { 0.0 }).max(0.0);
        {
            let b = &mut self.frags[box_idx];
            b.cw = clean(extent.min(cw_target.max(minimum)), 0.0).max(0.0);
            b.ch = clean(height.unwrap_or(natural_h), 0.0).max(0.0);
            if minh > 0.0 {
                b.ch = b.ch.max(minh - if g.border_box { dy } else { 0.0 });
            }
            if let Some(mh) = maxh {
                b.ch = b.ch.min((mh - if g.border_box { dx } else { 0.0 }).max(0.0));
            }
            b.left = ml + pl;
            b.top = mt + pt;
            b.w = (b.cw + dx + ml + mr).max(0.0);
            b.h = (b.ch + dy + mt + mb).max(0.0);
        }
        box_idx
    }

    fn place_absolutes(&mut self, box_idx: usize, cap: f32, height: Option<f32>) {
        let elems = self.elems;
        let n_idx = self.frags[box_idx].node;
        let mut abs_children = Vec::new();
        for c in &elems[n_idx].children {
            if let Child::Elem(ci) = c {
                let ce = &elems[*ci];
                if ce.absolute() && !ce.gone() {
                    abs_children.push(*ci);
                }
            }
        }
        for ci in abs_children {
            if self.aborted {
                break;
            }
            let f = self.layout(ci, cap, true, None, None, None);
            let g = &elems[ci].style.layout;
            let h = height.unwrap_or(self.frags[box_idx].ch);
            let (fw, fh) = (self.frags[f].w, self.frags[f].h);
            let (top, right, bottom, left) = (g.inset[0], g.inset[1], g.inset[2], g.inset[3]);
            let (tp, rp, bp, lp) = (
                g.inset_pct[0],
                g.inset_pct[1],
                g.inset_pct[2],
                g.inset_pct[3],
            );
            let x = if let Some(l) = left {
                l
            } else if let Some(lp) = lp {
                cap * lp / 100.0
            } else if let Some(r) = right {
                cap - r - fw
            } else if let Some(rp) = rp {
                cap - cap * rp / 100.0 - fw
            } else {
                0.0
            };
            let y = if let Some(t) = top {
                t
            } else if let Some(tp) = tp {
                h * tp / 100.0
            } else if let Some(b) = bottom {
                h - b - fh
            } else if let Some(bp) = bp {
                h - h * bp / 100.0 - fh
            } else {
                0.0
            };
            self.place(box_idx, f, x, y);
        }
    }

    fn flex_text(&mut self, n_idx: usize, text: &str, font: FontKey) -> usize {
        let w = self.fonts.measure(font, text);
        let ls = self.fonts.linespace(font);
        self.new_text_frag(n_idx, text.to_owned(), w, ls)
    }

    fn flex_floor(&self, ci: usize, current_w: f32) -> f32 {
        let elems = self.elems;
        let ce = &elems[ci];
        let s = &ce.style;
        let mut text = ce.label.clone();
        if text.is_empty() {
            let mut parts: Vec<String> = Vec::new();
            self.collect_descendant_text(ci, &mut parts, 0);
            text = parts.join(" ").trim().to_owned();
        }
        let bws = ce.bws();
        let _ = current_w;
        let pad = s.padding[1] + s.padding[3] + bws[1] + bws[3];
        let mar = s.margin[1] + s.margin[3];
        s.layout
            .min_width
            .max(self.fonts.measure(ce.font_key(), &text) + pad + mar)
    }

    fn collect_descendant_text(&self, idx: usize, out: &mut Vec<String>, depth: usize) {
        if depth > 64 || out.len() > 256 {
            return;
        }
        for c in &self.elems[idx].children {
            match c {
                Child::Text(t) => out.push(t.clone()),
                Child::Elem(ci) => self.collect_descendant_text(*ci, out, depth + 1),
            }
        }
    }

    fn flex(&mut self, box_idx: usize, cap: f32, height: Option<f32>, fit: bool) -> (f32, f32) {
        let elems = self.elems;
        let n_idx = self.frags[box_idx].node;
        let ne = &elems[n_idx];
        let ns = &ne.style;
        let g = &ns.layout;
        let row = ns.display == Display::Row;
        let n_font = ne.font_key();

        if ns.display == Display::Grid {
            let mut items: Vec<FlexItem> = Vec::new();
            for c in &ne.children {
                match c {
                    Child::Text(s) if !s.trim().is_empty() => items.push(FlexItem {
                        elem: None,
                        text: s.trim().to_owned(),
                        order: 0,
                    }),
                    Child::Elem(ci) => {
                        let ce = &elems[*ci];
                        if !ce.gone() && !ce.absolute() {
                            items.push(FlexItem {
                                elem: Some(*ci),
                                text: String::new(),
                                order: 0,
                            });
                        }
                    }
                    _ => {}
                }
            }
            let mut frags = Vec::with_capacity(items.len());
            for it in &items {
                if self.aborted {
                    break;
                }
                match it.elem {
                    None => frags.push(self.flex_text(n_idx, &it.text, n_font)),
                    Some(ci) => {
                        frags.push(self.layout(ci, cap, true, None, None, height));
                    }
                }
            }
            if frags.is_empty() {
                self.place_absolutes(box_idx, cap, height);
                return (0.0, 0.0);
            }
            let w = frags.iter().map(|&f| self.frags[f].w).fold(0.0f32, f32::max);
            let sum_h: f32 = frags.iter().map(|&f| self.frags[f].h).sum();
            let h = sum_h + g.gap * (frags.len() as f32 - 1.0);
            let total_h = height.unwrap_or(h);
            let mut pos = offset_code(g.justify, (total_h - h).max(0.0));
            for &f in &frags {
                let fw = self.frags[f].w;
                let fh = self.frags[f].h;
                self.place(box_idx, f, offset_code(g.items, (if fit { w } else { cap }) - fw), pos);
                pos += fh + g.gap;
            }
            self.place_absolutes(box_idx, cap, height);
            return (w, h);
        }

        let mut items: Vec<FlexItem> = Vec::new();
        for c in &ne.children {
            match c {
                Child::Text(s) if !s.trim().is_empty() => items.push(FlexItem {
                    elem: None,
                    text: s.trim().to_owned(),
                    order: 0,
                }),
                Child::Elem(ci) => {
                    let ce = &elems[*ci];
                    if !ce.gone() && !ce.absolute() {
                        items.push(FlexItem {
                            elem: Some(*ci),
                            text: String::new(),
                            order: ce.style.layout.order,
                        });
                    }
                }
                _ => {}
            }
        }
        items.sort_by_key(|it| it.order);

        let mut is_deferred = vec![false; items.len()];
        let mut frags: Vec<usize> = Vec::with_capacity(items.len());
        for (i, it) in items.iter().enumerate() {
            if self.aborted {
                break;
            }
            match it.elem {
                None => frags.push(self.flex_text(n_idx, &it.text, n_font)),
                Some(ci) => {
                    let wp = elems[ci].style.layout.width_pct.unwrap_or(-1.0);
                    if row && wp >= 0.0 {
                        is_deferred[i] = true;
                        let dummy = self.frags.len();
                        self.frags.push(Fragment::new(n_idx, 0.0, 0.0, None));
                        frags.push(dummy); // replaced in the percentage pass below
                    } else {
                        let shrink_flag = !g.column || g.items != 0;
                        frags.push(self.layout(ci, cap, shrink_flag, None, None, height));
                    }
                }
            }
        }
        if frags.is_empty() {
            return (0.0, 0.0);
        }
        // If aborted mid-loop, remaining slots become zero-size fragments so
        // parallel indexing with `items` never panics.
        while frags.len() < items.len() {
            let idx = self.frags.len();
            self.frags.push(Fragment::new(n_idx, 0.0, 0.0, None));
            frags.push(idx);
        }

        let mut gap = g.gap;
        let gaps = gap * (frags.len() as f32 - 1.0);

        if row {
            let flex_total: f32 = is_deferred
                .iter()
                .zip(items.iter())
                .filter(|(d, _)| **d)
                .map(|(_, it)| match it.elem {
                    Some(ci) => elems[ci].style.layout.width_pct.unwrap_or(0.0),
                    None => 0.0,
                })
                .sum();
            let fixed: f32 = frags
                .iter()
                .zip(&is_deferred)
                .filter(|(_, d)| !**d)
                .map(|(&f, _)| self.frags[f].w)
                .sum();
            let mut remaining = (cap - fixed - gaps).max(0.0);
            if flex_total > 0.0 && remaining < (cap * 0.35).min(245.0) {
                remaining = (cap * 0.35).min(245.0);
            }
            for i in 0..frags.len() {
                if self.aborted {
                    break;
                }
                if is_deferred[i] {
                    if let Some(ci) = items[i].elem {
                        let wp = elems[ci].style.layout.width_pct.unwrap_or(0.0);
                        let size = remaining * wp / flex_total.max(1.0);
                        frags[i] = self.layout(ci, size, false, Some(size), None, None);
                    }
                } else if let Some(ci) = items[i].elem {
                    let fw = self.frags[frags[i]].w;
                    if fixed > cap - remaining && fixed > 0.0 {
                        let size = (cap - remaining - gaps) * fw / fixed;
                        frags[i] = self.layout(ci, size, false, Some(size), None, None);
                    }
                }
            }
        }

        if !row && !g.column && g.wrap && !fit {
            let mut lines: Vec<Vec<(Option<usize>, usize)>> = Vec::new();
            let mut line: Vec<(Option<usize>, usize)> = Vec::new();
            let mut used = 0.0f32;
            for (it, &f) in items.iter().zip(frags.iter()) {
                let fw = self.frags[f].w;
                if !line.is_empty() && used + gap + fw > cap {
                    lines.push(std::mem::take(&mut line));
                    used = 0.0;
                }
                if !line.is_empty() {
                    used += gap;
                }
                used += fw;
                line.push((it.elem, f));
            }
            if !line.is_empty() {
                lines.push(line);
            }
            if lines.len() > 1 {
                let mut y = 0.0f32;
                let mut widest = 0.0f32;
                for line in &lines {
                    let lw: f32 = line.iter().map(|(_, f)| self.frags[*f].w).sum::<f32>()
                        + gap * (line.len() as f32 - 1.0);
                    let lh = line
                        .iter()
                        .map(|(_, f)| self.frags[*f].h)
                        .fold(0.0f32, f32::max);
                    widest = widest.max(lw);
                    let mut x = offset_code(g.justify, cap - lw);
                    let mut extra_gap = 0.0f32;
                    if g.justify >= 3 && line.len() > 1 {
                        let (adj, frac) = justify_spec(g.justify);
                        extra_gap = (cap - lw) / (line.len() as f32 + adj);
                        x = extra_gap * frac;
                    }
                    for &(ce_opt, f) in line {
                        let ca = ce_opt
                            .map(|ci| elems[ci].style.layout.align_self)
                            .unwrap_or(0);
                        let align = if ca != 0 { ca } else { g.items };
                        let fh = self.frags[f].h;
                        self.place(box_idx, f, x, y + offset_code(align, lh - fh));
                        x += self.frags[f].w + gap + extra_gap;
                    }
                    y += lh + gap;
                }
                self.place_absolutes(box_idx, cap, height);
                return (widest, y - gap);
            }
        }

        if !row && !g.column {
            let total: f32 = frags.iter().map(|&f| self.frags[f].w).sum();
            let grow: f32 = items
                .iter()
                .map(|it| match it.elem {
                    Some(ci) => elems[ci].style.layout.flex_grow.max(0.0),
                    None => 0.0,
                })
                .sum();
            if grow > 0.0 && !fit && total + gaps < cap {
                let free = cap - total - gaps;
                for i in 0..frags.len() {
                    if let Some(ci) = items[i].elem {
                        let cg = elems[ci].style.layout.flex_grow.max(0.0);
                        if cg != 0.0 {
                            let fw = self.frags[frags[i]].w;
                            let size = fw + free * cg / grow;
                            frags[i] = self.layout(ci, size, false, Some(size), None, None);
                        }
                    }
                }
            }
            if total + gaps > cap && total > 0.0 {
                let shrinkable: f32 = items
                    .iter()
                    .zip(frags.iter())
                    .map(|(it, &f)| match it.elem {
                        Some(ci) if elems[ci].style.layout.flex_shrink > 0.0 => self.frags[f].w,
                        _ => 0.0,
                    })
                    .sum();
                let excess = total + gaps - cap;
                if shrinkable > 0.0 {
                    for i in 0..frags.len() {
                        if let Some(ci) = items[i].elem {
                            if elems[ci].style.layout.flex_shrink > 0.0 {
                                let fw = self.frags[frags[i]].w;
                                let cut = excess * fw / shrinkable;
                                let size = self.flex_floor(ci, fw).max(fw - cut);
                                if size < fw {
                                    frags[i] = self.layout(ci, size, false, Some(size), None, None);
                                }
                            }
                        }
                    }
                }
            }
        }

        let (w, h, free) = if g.column {
            let grow: f32 = items
                .iter()
                .map(|it| match it.elem {
                    Some(ci) => elems[ci].style.layout.flex_grow.max(0.0),
                    None => 0.0,
                })
                .sum();
            let h0: f32 = frags.iter().map(|&f| self.frags[f].h).sum::<f32>() + gaps;
            if grow > 0.0 && height.is_some() && h0 < height.unwrap_or(0.0) {
                let free_h = height.unwrap_or(0.0) - h0;
                for i in 0..frags.len() {
                    if let Some(ci) = items[i].elem {
                        let cg = elems[ci].style.layout.flex_grow.max(0.0);
                        if cg != 0.0 {
                            let fh = self.frags[frags[i]].h;
                            frags[i] = self.layout(
                                ci,
                                cap,
                                g.items != 0,
                                None,
                                Some(fh + free_h * cg / grow),
                                None,
                            );
                        }
                    }
                }
            }
            let w = frags.iter().map(|&f| self.frags[f].w).fold(0.0f32, f32::max);
            let h = frags.iter().map(|&f| self.frags[f].h).sum::<f32>() + gaps;
            let free = (height.unwrap_or(h) - h).max(0.0);
            (w, h, free)
        } else {
            let w = frags.iter().map(|&f| self.frags[f].w).sum::<f32>() + gaps;
            let h = frags.iter().map(|&f| self.frags[f].h).fold(0.0f32, f32::max);
            let free = if fit { 0.0 } else { (cap - w).max(0.0) };
            (w, h, free)
        };

        let mut pos = offset_code(g.justify, free);
        if g.column && g.justify >= 3 && frags.len() > 1 {
            let (adj, frac) = justify_spec(g.justify);
            let extra = free / (frags.len() as f32 + adj).max(1.0);
            gap += extra;
            pos = extra * frac;
        }
        if !g.column && g.justify >= 3 {
            let (adj, frac) = justify_spec(g.justify);
            let extra = free / (frags.len() as f32 + adj).max(1.0);
            gap += extra;
            pos = extra * frac;
        }

        for &f in &frags {
            let fw = self.frags[f].w;
            let fh = self.frags[f].h;
            let f_node = self.frags[f].node;
            if g.column {
                let fa = elems[f_node].style.layout.align_self;
                let align = if fa != 0 { fa } else { g.items };
                self.place(box_idx, f, offset_code(align, (if fit { w } else { cap }) - fw), pos);
                pos += fh + gap;
            } else {
                let align = if row {
                    let fv = elems[f_node].style.layout.valign;
                    if fv != 0 { fv } else { g.valign }
                } else {
                    let fa = elems[f_node].style.layout.align_self;
                    if fa != 0 { fa } else { g.items }
                };
                let cross = height.unwrap_or(h) - fh;
                let y = if align == 1 {
                    cross / 2.0
                } else {
                    offset_code(align, cross)
                };
                self.place(box_idx, f, pos, y);
                pos += fw + gap;
            }
        }
        self.place_absolutes(box_idx, cap, height);
        (w, h)
    }

    fn flow(
        &mut self,
        box_idx: usize,
        cap: f32,
        fit: bool,
        height: Option<f32>,
    ) -> (f32, f32) {
        let elems = self.elems;
        let n_idx = self.frags[box_idx].node;
        let ne = &elems[n_idx];
        let ns = &ne.style;
        let n_font = ne.font_key();
        let gline = ns.layout.line.unwrap_or(-1.0);
        let leading = if gline >= 0.0 {
            gline
        } else {
            self.fonts.linespace(n_font)
        }
        .max(0.5);
        let cap_safe = cap.max(1.0);
        let nowrap = ns.layout.nowrap;
        let parent_align = ns.align;
        let mut st = FlowState {
            line: Vec::new(),
            rows: Vec::new(),
            used: 0.0,
            y: 0.0,
            widest: 0.0,
            space: 0.0,
            cap: cap_safe,
        };

        for c in &ne.children {
            if self.aborted {
                break;
            }
            match c {
                Child::Text(raw) => {
                    if ns.size <= 0.0 {
                        continue;
                    }
                    if ns.layout.pre {
                        for (i, part) in raw.split('\n').enumerate() {
                            if i > 0 {
                                self.flow_flush(&mut st, parent_align, leading);
                            }
                            if !part.is_empty() {
                                let expanded = expand_tabs(part, 8);
                                self.flow_word(&mut st, n_idx, &expanded, leading, n_font);
                            }
                        }
                    } else {
                        let mut cur = String::new();
                        let mut in_ws = false;
                        for ch in raw.chars() {
                            if is_coll_ws(ch) {
                                if !in_ws {
                                    if !cur.is_empty() {
                                        self.flow_word(&mut st, n_idx, &cur, leading, n_font);
                                        cur.clear();
                                    }
                                    in_ws = true;
                                }
                                st.space = self.fonts.measure(n_font, " ");
                            } else {
                                in_ws = false;
                                cur.push(ch);
                            }
                        }
                        if !cur.is_empty() {
                            self.flow_word(&mut st, n_idx, &cur, leading, n_font);
                        }
                    }
                }
                Child::Elem(ci) => {
                    let ce = &elems[*ci];
                    if ce.gone() || ce.absolute() {
                        continue;
                    }
                    if ce.tag == "br" {
                        let cl = ce.style.layout.line.unwrap_or(-1.0);
                        let blank = if cl >= 0.0 { cl } else { leading };
                        self.flow_flush(&mut st, parent_align, blank);
                        continue;
                    }
                    if ce.style.float != Float::None && ce.is_block() {
                        self.flow_flush(&mut st, parent_align, 0.0);
                        let part = self.layout(*ci, cap, true, None, None, height);
                        let pw = self.frags[part].w;
                        let ph = self.frags[part].h;
                        let row_align = if ce.style.float == Float::Left {
                            RowAlign::FloatLeft
                        } else {
                            RowAlign::FloatRight
                        };
                        let mut merged = false;
                        if let Some(last) = st.rows.last() {
                            if last.align == row_align && (last.top + last.h - st.y).abs() < 0.1 {
                                let old = st.rows.pop().unwrap();
                                st.y = old.top;
                                let mut parts = old.parts;
                                parts.push((old.width, part));
                                let total = old.width + pw;
                                let tall = old.h.max(ph);
                                st.rows.push(Row {
                                    parts,
                                    width: total,
                                    top: st.y,
                                    h: tall,
                                    align: row_align,
                                });
                                st.widest = st.widest.max(total);
                                st.y += tall;
                                merged = true;
                            }
                        }
                        if !merged {
                            st.rows.push(Row {
                                parts: vec![(0.0, part)],
                                width: pw,
                                top: st.y,
                                h: ph,
                                align: row_align,
                            });
                            st.widest = st.widest.max(pw);
                            st.y += ph;
                        }
                        continue;
                    }
                    let part = self.layout(*ci, cap, fit || !ce.is_block(), None, None, height);
                    if ce.is_block() {
                        self.flow_flush(&mut st, parent_align, 0.0);
                        let cg = &ce.style.layout;
                        let align = if cg.auto_margin[3] || cg.auto_margin[1] {
                            if cg.auto_margin[3] && cg.auto_margin[1] {
                                Align::Center
                            } else if cg.auto_margin[3] {
                                Align::Right
                            } else {
                                Align::Left
                            }
                        } else {
                            parent_align
                        };
                        let pw = self.frags[part].w;
                        let ph = self.frags[part].h;
                        st.rows.push(Row {
                            parts: vec![(0.0, part)],
                            width: pw,
                            top: st.y,
                            h: ph,
                            align: RowAlign::Align(align),
                        });
                        st.widest = st.widest.max(pw);
                        st.y += ph;
                    } else {
                        self.flow_inline(&mut st, parent_align, part, nowrap);
                    }
                }
            }
        }
        self.flow_flush(&mut st, parent_align, 0.0);
        let actual = if fit { cap.min(st.widest) } else { cap };
        for row in &st.rows {
            let start = row_offset(row.align, actual - row.width);
            for &(x, part) in &row.parts {
                let ph = self.frags[part].h;
                self.place(box_idx, part, start + x, row.top + (row.h - ph) * 0.5);
            }
        }
        self.place_absolutes(box_idx, cap, Some(st.y));
        (st.widest, st.y)
    }

    fn flow_flush(&mut self, st: &mut FlowState, align: Align, blank: f32) {
        let h = if st.line.is_empty() {
            blank
        } else {
            st.line
                .iter()
                .map(|(_, p)| self.frags[*p].h)
                .fold(blank, f32::max)
        };
        if !st.line.is_empty() {
            let parts = std::mem::take(&mut st.line);
            st.rows.push(Row {
                parts,
                width: st.used,
                top: st.y,
                h,
                align: RowAlign::Align(align),
            });
        }
        st.widest = st.widest.max(st.used);
        st.y += h;
        st.used = 0.0;
        st.space = 0.0;
        st.line.clear();
    }

    fn flow_inline(&mut self, st: &mut FlowState, align: Align, part: usize, nowrap: bool) {
        self.fragments += 1;
        if self.fragments > 100000 {
            self.aborted = true;
            return;
        }
        let pw = self.frags[part].w;
        if !st.line.is_empty() && !nowrap && st.used + st.space + pw > st.cap + 0.1 {
            self.flow_flush(st, align, 0.0);
        }
        if !st.line.is_empty() {
            st.used += st.space;
        }
        st.space = 0.0;
        st.line.push((st.used, part));
        st.used += pw;
    }

    fn flow_word(
        &mut self,
        st: &mut FlowState,
        n_idx: usize,
        text: &str,
        leading: f32,
        font: FontKey,
    ) {
        let chars: Vec<char> = text.chars().collect();
        let total = chars.len();
        if total == 0 {
            return;
        }
        let cap = st.cap.max(1.0);
        let size = self.elems[n_idx].style.size.max(1.0);
        let nowrap = self.elems[n_idx].style.layout.nowrap;
        let align = self.elems[n_idx].style.align;
        let mut start = 0usize;
        while start < total && !self.aborted {
            let limit = (total - start).min(2048);
            let mut end = limit.min(((cap / size) as usize + 1).max(1)).max(1);
            let mut buf = String::with_capacity(end);
            let measure_prefix = |buf: &mut String, n: usize| -> f32 {
                buf.clear();
                for &c in &chars[start..start + n] {
                    buf.push(c);
                }
                self.fonts.measure(font, buf)
            };
            while end < limit && measure_prefix(&mut buf, end) < cap {
                end = (end * 2).min(limit);
            }
            let mut lo = if measure_prefix(&mut buf, end) <= cap { end } else { 1 };
            let mut hi = end;
            while lo < hi {
                let mid = (lo + hi + 1) / 2;
                if measure_prefix(&mut buf, mid) <= cap {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            lo = lo.max(1).min(total - start);
            buf.clear();
            for &c in &chars[start..start + lo] {
                buf.push(c);
            }
            let pw = self.fonts.measure(font, &buf);
            let frag = self.new_text_frag(n_idx, buf.clone(), pw, leading);
            self.flow_inline(st, align, frag, nowrap);
            start += lo;
        }
    }
}

pub fn compute_layout(
    tree: &Tree,
    fonts: &FontBook,
    image_dims: &HashMap<String, (u32, u32)>,
    viewport: (f32, f32),
) -> (Vec<Fragment>, usize, f32) {
    let mut l = Layout::new(&tree.elems, fonts, image_dims, viewport);
    let root = l.layout_root(viewport.0);
    let h = l.frags[root].h;
    (l.frags, root, h)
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
        "",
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
    link: &str,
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
        let key = FontKey::new(s.size, s.bold, g.italic, g.pre);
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
        if !link.is_empty() && b.w > 0.0 {
            links.push((px, py, px + b.w, py + line_h, link.to_owned()));
        }
        return;
    }

    let mut bx = base_x + b.x;
    let mut by = base_y + b.y;
    bx += g.translate.0 + b.w * g.translate_pct.0 / 100.0;
    by += g.translate.1 + b.h * g.translate_pct.1 / 100.0;

    let m = s.margin;
    let left = bx + m[3];
    let top = by + m[0];
    let w = (b.w - m[1] - m[3]).max(0.0);
    let h = (b.h - m[0] - m[2]).max(0.0);
    let cx = bx + b.left;
    let cy = by + b.top;
    *max_doc_bottom = (*max_doc_bottom).max(top + scroll_y + h);

    let bg = s.background.unwrap_or(0);
    let bws = e.bws();
    let radius = g.radius.max(0.0);

    if let Some(sh) = g.shadow {
        canvas.draw_shadow(left, top, w, h, radius, sh);
    }

    let control = matches!(e.tag.as_str(), "input" | "textarea" | "button" | "select");
    canvas.draw_box_frame(left, top, w, h, radius, bg, bws, s.border_color, false);

    if !e.bg_image.is_empty() && b.cw > 0.0 && b.ch > 0.0 {
        canvas.draw_image(
            pixmap_cache,
            images,
            &e.bg_image,
            cx,
            cy,
            b.cw,
            b.ch,
            0.0,
        );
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
    } else if e.tag == "li" {
        let bw = fonts.measure(key, "\u{2022}");
        let lh = fonts.linespace(key);
        canvas.draw_text(
            fonts,
            key,
            s.color,
            "\u{2022}",
            cx - 11.0 - bw * 0.5,
            cy + s.size * 0.5 - lh * 0.5,
            lh,
        );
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

    let own_link;
    let dest = if e.tag == "a" && !e.url.is_empty() {
        own_link = e.url.clone();
        own_link.as_str()
    } else {
        link
    };

    for &child in &b.children {
        paint_box(
            elems,
            frags,
            child,
            cx,
            cy,
            scroll_y,
            dest,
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

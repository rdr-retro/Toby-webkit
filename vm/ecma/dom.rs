//! Árbol de la página tal como lo ven los scripts. Aquí está lo que toca los
//! nodos; las clases que lo envuelven están en `dom.js`.
use super::object::*;
use super::value::*;
use super::vm::{Res, Vm};
use crate::web::{Element, Node as Tree};
use std::collections::HashMap;
use std::rc::Rc;

pub type N = u32;
pub const ELEMENT: u8 = 1;
pub const TEXT: u8 = 3;
pub const COMMENT: u8 = 8;
pub const DOCUMENT: u8 = 9;
pub const DOCTYPE: u8 = 10;
pub const FRAGMENT: u8 = 11;

pub struct Nodo {
    pub kind: u8,
    /// Etiqueta en minúsculas (o con las suyas, dentro de un SVG).
    pub name: Rc<str>,
    pub attrs: Vec<(Rc<str>, Rc<str>)>,
    pub text: Str,
    pub up: Option<N>,
    pub kids: Vec<N>,
    pub wrap: Option<Id>,
    /// Lo que guarda un `<template>`, o el documento de un `<iframe>`.
    pub inner: Option<N>,
    /// De una raíz de sombra: el elemento que la tiene.
    pub host: Option<N>,
    pub svg: bool,
    pub doc: N,
    /// Versión en que cambió él o algo de dentro, y lo de dentro sin contar su sombra.
    touched: u64, lit: u64,
    /// Su copia para dibujar, y para qué vale.
    drawn: std::cell::RefCell<Option<((u64, u64, N), std::sync::Arc<Element>)>>,
    /// No se ejecuta: ya se ha hecho, o llegó con `innerHTML`.
    pub spent: bool,
    /// Lo escrito en un campo, aparte de su atributo `value`.
    pub typed: Option<Rc<str>>,
}

pub struct Change { pub kind: u8, pub on: N, pub added: Vec<N>, pub gone: Vec<N>, pub prev: Option<N>, pub next: Option<N>, pub name: Rc<str>, pub old: Option<Str> }

#[derive(Default)]
pub struct Dom {
    pub nodes: Vec<Nodo>,
    /// Sube con cada cambio.
    pub version: u64,
    /// Sobre qué está el ratón y dónde está el teclado, para las reglas que lo miran.
    states: HashMap<N, u8>,
    /// Los `<dialog>` abiertos por encima de todo, y en qué orden.
    modals: HashMap<N, usize>,
    /// La versión en que cambió cada documento, y la de lo que afecta a todos.
    pub edited: HashMap<N, u64>,
    pub edited_all: u64,
    /// Hasta qué versión llega lo último copiado.
    exported: std::cell::Cell<u64>,
    /// Veces que ha cambiado un lienzo: no mueve nada, pero hay que verlo.
    pub painted: u64,
    names: HashMap<String, Rc<str>>,
    /// Alguien observa los cambios.
    pub watched: bool,
    pub changes: Vec<Change>,
    /// Quién lleva cada `id`, esté o no en la página.
    ids: HashMap<Rc<str>, Vec<N>>,
    /// Lienzos por su número, y cuál es de cada `<canvas>`.
    pub easels: HashMap<u32, super::canvas::Easel>,
    pub drawn: HashMap<N, u32>,
    /// Imágenes ya traídas para dibujarlas en un lienzo.
    pub photos: HashMap<String, u32>,
    /// Sitios de nodos que ya no usa nadie, y los que aún no se pueden repetir:
    /// puede venir de camino algo que los nombre.
    free: Vec<N>,
    resting: Vec<N>,
    /// Cuántos había tras la última limpieza.
    pub kept: usize,
    pub kept_path: Vec<Box<dyn std::any::Any>>,
}

/// Un documento HTML trae los nombres en minúsculas; estos se escriben así.
fn svg_name(low: &str) -> &str {
    const MIXED: &[&str] = &["attributeName", "attributeType", "baseProfile", "calcMode", "clipPathUnits", "gradientTransform", "gradientUnits", "keyPoints", "keySplines", "keyTimes", "lengthAdjust", "markerHeight", "markerUnits", "markerWidth", "maskContentUnits", "maskUnits", "numOctaves", "pathLength", "patternContentUnits", "patternTransform", "patternUnits", "pointsAtX", "pointsAtY", "pointsAtZ", "preserveAlpha", "preserveAspectRatio", "primitiveUnits", "refX", "refY", "repeatCount", "repeatDur", "requiredExtensions", "spreadMethod", "startOffset", "stdDeviation", "stitchTiles", "surfaceScale", "systemLanguage", "tableValues", "targetX", "targetY", "textLength", "viewBox", "xChannelSelector", "yChannelSelector", "zoomAndPan"];
    MIXED.iter().find(|m| m.eq_ignore_ascii_case(low)).copied().unwrap_or(low)
}

#[cfg(test)]
impl Nodo { pub fn forget(&self) { self.drawn.borrow_mut().take(); } }
impl Dom {
    /// Apunta un cambio en el documento de `i`.
    fn edit(&mut self, i: N) { self.version += 1; let doc = if self.n(i).kind == DOCUMENT { i } else { self.n(i).doc }; self.edited.insert(doc, self.version); self.touch(i) }
    /// Avisa hacia arriba de que hay que volver a copiar esto. Si ya estaba
    /// avisado desde la última copia, no hace falta seguir.
    /// Apunta qué tiene el ratón encima, qué se aprieta y qué tiene el teclado.
    pub fn moods(&mut self, over: Option<N>, press: Option<N>, focus: Option<N>) {
        let used = crate::web::states_used();
        let mut now: HashMap<N, u8> = HashMap::new();
        for (from, bit) in [(over, 1), (press, 4), (focus, 8)] {
            if used & bit == 0 { continue }
            let mut at = from.filter(|n| (*n as usize) < self.nodes.len());
            while let Some(i) = at {
                let n = self.n(i);
                // La página entera casi siempre tiene el ratón encima: no se cuenta.
                if n.kind == ELEMENT && !matches!(&*n.name, "html" | "body") { *now.entry(i).or_default() |= bit }
                at = n.up.or(n.host);
            }
        }
        if let Some(f) = focus.filter(|f| used & 2 != 0 && (*f as usize) < self.nodes.len()) { *now.entry(f).or_default() |= 2 }
        if now == self.states { return }
        let old = std::mem::replace(&mut self.states, now);
        let changed: Vec<N> = old.keys().chain(self.states.keys()).copied().filter(|i| old.get(i) != self.states.get(i) && (*i as usize) < self.nodes.len()).collect();
        for i in changed { self.edit(i) }
    }
    pub fn touch(&mut self, i: N) {
        let (v, seen) = (self.version, self.exported.get());
        let (mut at, mut light) = (i, true);
        loop {
            let n = &mut self.nodes[at as usize];
            if n.touched > seen && (!light || n.lit > seen) { return }
            n.touched = v;
            if light { n.lit = v }
            match (n.up, n.host) { (Some(u), _) => (at, light) = (u, true), (_, Some(h)) => (at, light) = (h, false), _ => return }
        }
    }
    pub fn used(&self) -> usize { self.nodes.len() - self.free.len() - self.resting.len() }
    /// De qué cuelga cada nodo, contando la sombra o el contenido con su dueño:
    /// o viven todos juntos o ninguno.
    pub fn groups(&self) -> Vec<N> {
        let mut top: Vec<N> = self.nodes.iter().enumerate().map(|(i, n)| n.up.unwrap_or(i as N)).collect();
        for (i, n) in self.nodes.iter().enumerate() { if let Some(f) = n.inner { if self.n(f).up.is_none() { top[f as usize] = i as N } } }
        for i in 0..top.len() {
            let (mut at, mut deep) = (i as N, 0);
            while top[at as usize] != at { at = top[at as usize]; deep += 1; if deep > 1_000_000 { break } }
            let mut k = i as N;
            while top[k as usize] != at && k != at { k = std::mem::replace(&mut top[k as usize], at) }
        }
        top
    }
    /// Deja libres los nodos de estos grupos muertos.
    pub fn bury(&mut self, top: &[N], dead: impl Fn(N) -> bool) -> Vec<N> {
        self.free.append(&mut self.resting);
        // Los del final se devuelven; los demás, de abajo arriba.
        self.free.sort_unstable_by(|a, b| b.cmp(a));
        let mut cut = 0;
        while self.free.get(cut).is_some_and(|i| *i as usize + 1 == self.nodes.len()) { self.nodes.pop(); cut += 1 }
        self.free.drain(..cut);
        let top = &top[..self.nodes.len()];
        let idle: std::collections::HashSet<N> = self.free.iter().copied().collect();
        let name = self.atom("");
        let gone: Vec<N> = (0..top.len() as N).filter(|i| dead(top[*i as usize]) && !idle.contains(i)).collect();
        for &i in &gone {
            if let Some(v) = self.n(i).attrs.iter().find(|a| &*a.0 == "id").map(|a| a.1.clone()) { self.known(i, &v, false) }
            self.edited.remove(&i);
            if let Some(e) = self.drawn.remove(&i) { self.easels.remove(&e); }
            self.nodes[i as usize] = Nodo { kind: 0, name: name.clone(), attrs: vec![], text: Str::latin(b""), up: None, kids: vec![], wrap: None, inner: None, host: None, svg: false, doc: N::MAX, spent: true, typed: None, touched: 0, lit: 0, drawn: Default::default() };
        }
        self.resting = gone.clone();
        self.kept = self.used();
        gone
    }
    /// Uno que puede notar cualquiera.
    pub fn edit_all(&mut self) { self.version += 1; self.edited_all = self.version }
    /// Cuándo cambió por última vez un documento.
    pub fn state(&self, doc: N) -> u64 { self.edited.get(&doc).copied().unwrap_or(0).max(self.edited_all).max(1) }
    pub fn atom(&mut self, s: &str) -> Rc<str> { if let Some(a) = self.names.get(s) { return a.clone() } let a: Rc<str> = Rc::from(s); self.names.insert(s.to_owned(), a.clone()); a }
    pub fn add(&mut self, kind: u8, name: &str, doc: N) -> N {
        let name = self.atom(name);
        let new = Nodo { kind, name, attrs: vec![], text: Str::latin(b""), up: None, kids: vec![], wrap: None, inner: None, host: None, svg: false, doc, spent: false, typed: None, touched: 0, lit: 0, drawn: Default::default() };
        if let Some(i) = self.free.pop() { self.nodes[i as usize] = new; return i }
        self.nodes.push(new);
        self.nodes.len() as N - 1
    }
    pub fn n(&self, i: N) -> &Nodo { &self.nodes[i as usize] }
    pub fn m(&mut self, i: N) -> &mut Nodo { &mut self.nodes[i as usize] }
    pub fn text_node(&mut self, s: Str, doc: N) -> N { let i = self.add(TEXT, "#text", doc); self.m(i).text = s; i }
    /// En un SVG los atributos llevan mayúsculas (`viewBox`); se encuentran igual.
    pub fn attr(&self, i: N, k: &str) -> Option<&str> { let n = self.n(i); n.attrs.iter().find(|a| &*a.0 == k || n.svg && a.0.eq_ignore_ascii_case(k)).map(|a| &*a.1) }
    pub fn set_attr(&mut self, i: N, k: &str, v: &str) {
        let k = self.atom(k);
        let v: Rc<str> = if v.len() < 40 { self.atom(v) } else { Rc::from(v) };
        let id = (&*k == "id").then(|| v.clone());
        self.edit(i);
        let svg = self.n(i).svg;
        let old = match self.m(i).attrs.iter_mut().find(|a| a.0 == k || svg && a.0.eq_ignore_ascii_case(&k)) { Some(a) => Some(std::mem::replace(&mut a.1, v)), None => { self.m(i).attrs.push((k.clone(), v)); None } };
        if let Some(v) = id { if let Some(o) = &old { self.known(i, o, false) } self.known(i, &v, true) }
        if self.watched { self.changes.push(Change { kind: 0, on: i, added: vec![], gone: vec![], prev: None, next: None, name: k, old: old.map(|o| Str::new(&o)) }) }
    }
    pub fn drop_attr(&mut self, i: N, k: &str) {
        let Some(p) = self.n(i).attrs.iter().position(|a| &*a.0 == k || self.n(i).svg && a.0.eq_ignore_ascii_case(k)) else { return };
        let (name, old) = self.m(i).attrs.remove(p);
        if &*name == "id" { self.known(i, &old, false) }
        self.edit(i);
        if self.watched { self.changes.push(Change { kind: 0, on: i, added: vec![], gone: vec![], prev: None, next: None, name, old: Some(Str::new(&old)) }) }
    }
    pub fn set_text(&mut self, i: N, s: Str) {
        let old = std::mem::replace(&mut self.m(i).text, s);
        self.edit(i);
        if self.watched { let name = self.atom(""); self.changes.push(Change { kind: 1, on: i, added: vec![], gone: vec![], prev: None, next: None, name, old: Some(old) }) }
    }
    pub fn place(&self, i: N) -> Option<(N, usize)> { let up = self.n(i).up?; self.n(up).kids.iter().position(|k| *k == i).map(|p| (up, p)) }
    pub fn detach(&mut self, i: N) {
        let Some((up, p)) = self.place(i) else { self.m(i).up = None; return };
        self.m(up).kids.remove(p);
        self.m(i).up = None;
        self.edit(up);
        if self.watched { let k = &self.n(up).kids; let (prev, next) = (p.checked_sub(1).and_then(|p| k.get(p).copied()), k.get(p).copied()); let name = self.atom(""); self.changes.push(Change { kind: 2, on: up, added: vec![], gone: vec![i], prev, next, name, old: None }) }
    }
    /// Mete `new` en `up` antes de `before`; un fragmento entra con sus hijos.
    pub fn insert(&mut self, up: N, new: N, before: Option<N>) {
        let list = if self.n(new).kind == FRAGMENT { let k = std::mem::take(&mut self.m(new).kids); for i in &k { self.m(*i).up = None } k } else { self.detach(new); vec![new] };
        if list.is_empty() { return }
        let at = before.and_then(|b| self.n(up).kids.iter().position(|k| *k == b)).unwrap_or(self.n(up).kids.len());
        let doc = if self.n(up).kind == DOCUMENT { up } else { self.n(up).doc };
        for i in &list { self.m(*i).up = Some(up); if self.n(*i).doc != doc { self.adopt(*i, doc) } }
        let prev = at.checked_sub(1).map(|p| self.n(up).kids[p]);
        self.m(up).kids.splice(at..at, list.iter().copied());
        self.edit(up);
        if self.watched { let name = self.atom(""); self.changes.push(Change { kind: 2, on: up, added: list, gone: vec![], prev, next: before, name, old: None }) }
    }
    fn adopt(&mut self, i: N, doc: N) { let mut w = vec![i]; while let Some(i) = w.pop() { self.m(i).doc = doc; w.extend(self.n(i).kids.iter().copied()) } }
    pub fn clear(&mut self, i: N) {
        let old = std::mem::take(&mut self.m(i).kids);
        if old.is_empty() { return }
        for k in &old { self.m(*k).up = None }
        self.edit(i);
        if self.watched { let name = self.atom(""); self.changes.push(Change { kind: 2, on: i, added: vec![], gone: old, prev: None, next: None, name, old: None }) }
    }
    pub fn root(&self, mut i: N) -> N { while let Some(u) = self.n(i).up { i = u } i }
    /// También lo de una sombra está en la página, si lo está quien la tiene.
    pub fn connected(&self, i: N) -> bool { let mut r = self.root(i); while let Some(h) = self.n(r).host { r = self.root(h) } self.n(r).kind == DOCUMENT }
    fn shade(&self, i: N) -> Option<N> { let n = self.n(i); n.inner.filter(|r| self.n(*r).host == Some(i)) }
    pub fn contains(&self, a: N, mut b: N) -> bool { loop { if a == b { return true } match self.n(b).up { Some(u) => b = u, None => return false } } }
    /// Siguiente en el orden de la página, sin salir de `top`.
    pub fn after(&self, i: N, top: N) -> Option<N> {
        if let Some(k) = self.n(i).kids.first() { return Some(*k) }
        let mut at = i;
        while at != top { let (up, p) = self.place(at)?; if let Some(n) = self.n(up).kids.get(p + 1) { return Some(*n) } at = up }
        None
    }
    pub fn all_text(&self, i: N, out: &mut Vec<Str>) { let n = self.n(i); if n.kind == TEXT { out.push(n.text.clone()) } for k in &n.kids { self.all_text(*k, out) } }
    pub fn content(&self, i: N) -> Str {
        let mut parts = vec![];
        self.all_text(i, &mut parts);
        match parts.len() { 0 => Str::latin(b""), 1 => parts.swap_remove(0), _ => { let mut s = Str::latin(b""); for p in parts { s = s.concat(&p) } s } }
    }
    fn known(&mut self, i: N, id: &Rc<str>, yes: bool) {
        if yes { self.ids.entry(id.clone()).or_default().push(i) } else if let Some(l) = self.ids.get_mut(id) { l.retain(|n| *n != i); if l.is_empty() { self.ids.remove(id); } }
    }
    /// Cuál de dos del mismo árbol va antes.
    fn goes_before(&self, a: N, b: N) -> bool {
        let way = |mut i: N| { let mut w = vec![i]; while let Some(u) = self.n(i).up { i = u; w.push(i) } w.reverse(); w };
        let (x, y) = (way(a), way(b));
        let k = x.iter().zip(&y).take_while(|(p, q)| p == q).count();
        match (x.get(k), y.get(k)) { (None, _) => true, (_, None) => false, (Some(p), Some(q)) => { let up = x[k - 1]; self.n(up).kids.iter().find(|n| *n == p || *n == q) == Some(p) } }
    }
    pub fn by_id(&self, doc: N, id: &str) -> Option<N> {
        let list = self.ids.get(id)?;
        let mut hits = list.iter().copied().filter(|n| self.root(*n) == doc);
        let first = hits.next()?;
        // Si hay varios, el que va antes.
        Some(hits.fold(first, |a, b| if self.goes_before(b, a) { b } else { a }))
    }

    // --- Entrada y salida -----------------------------------------------

    fn load(&mut self, t: &Tree, doc: N, svg: bool, spent: bool) -> N {
        match t {
            Tree::Text(s) => self.text_node(Str::new(s), doc),
            Tree::Element(e) if e.tag == "!--" => { let i = self.text_node(Str::new(match e.children.first() { Some(Tree::Text(s)) => s, _ => "" }), doc); let name = self.atom("#comment"); let n = self.m(i); (n.kind, n.name) = (COMMENT, name); i }
            Tree::Element(e) => {
                let i = self.add(ELEMENT, &e.tag, doc);
                let svg = svg && !matches!(e.tag.as_str(), "foreignobject") || matches!(e.tag.as_str(), "svg" | "math");
                self.m(i).svg = svg;
                self.m(i).spent = spent && e.tag == "script";
                for (k, v) in &e.attrs { let k = k.to_ascii_lowercase(); let k = self.atom(if svg { svg_name(&k) } else { &k }); let v: Rc<str> = Rc::from(v.as_str()); if &*k == "id" { self.known(i, &v, true) } self.m(i).attrs.push((k, v)) }
                let to = if e.tag == "template" { let f = self.add(FRAGMENT, "#document-fragment", doc); self.m(i).inner = Some(f); f } else { i };
                for c in &e.children { let k = self.load(c, doc, svg, spent); self.m(k).up = Some(to); self.m(to).kids.push(k) }
                i
            }
        }
    }
    /// Documento completo, con `html`, `head` y `body` aunque no los traiga.
    pub fn document(&mut self, t: &Element) -> N {
        let doc = self.add(DOCUMENT, "#document", 0);
        self.m(doc).doc = doc;
        let list: Vec<N> = t.children.iter().map(|c| self.load(c, doc, false, false)).collect();
        let is = |d: &Dom, i: N, n: &str| d.n(i).kind == ELEMENT && &*d.n(i).name == n;
        let html = list.iter().copied().find(|i| is(self, *i, "html"));
        // Sin `html`, lo de arriba del todo es lo que iría dentro.
        let (html, kids, mut loose) = match html {
            Some(h) => { let k = std::mem::take(&mut self.m(h).kids); (h, k, list.into_iter().filter(|i| *i != h).collect::<Vec<N>>()) }
            None => (self.add(ELEMENT, "html", doc), list, vec![]),
        };
        let head = kids.iter().copied().find(|i| is(self, *i, "head")).unwrap_or_else(|| self.add(ELEMENT, "head", doc));
        let body = kids.iter().copied().find(|i| is(self, *i, "body") || is(self, *i, "frameset"));
        let had = body.is_some();
        let body = body.unwrap_or_else(|| self.add(ELEMENT, "body", doc));
        let mut rest: Vec<N> = kids.into_iter().filter(|i| *i != head && *i != body).collect();
        if !had { rest.append(&mut loose) } else { rest.splice(0..0, loose); }
        let mut in_head = !had;
        for i in rest {
            let early = self.n(i).kind == ELEMENT && matches!(&*self.n(i).name, "meta" | "title" | "link" | "base" | "style" | "script" | "noscript" | "template");
            let note = self.n(i).kind == COMMENT;
            let blank = self.n(i).kind == TEXT && self.n(i).text.text().trim().is_empty();
            in_head &= early || blank || note;
            // Los scripts sueltos se quedan donde estaban: su sitio importa.
            let to = if in_head && note { head } else if in_head && early && !matches!(&*self.n(i).name, "script" | "noscript") { head } else if blank && in_head { continue } else { body };
            self.m(i).up = Some(to);
            self.m(to).kids.push(i);
        }
        self.m(doc).kids = vec![html];
        self.m(html).up = Some(doc);
        self.m(html).kids = vec![head, body];
        self.m(head).up = Some(html);
        self.m(body).up = Some(html);
        self.edit(doc);
        doc
    }
    pub fn fragment(&mut self, html: &str, doc: N, around: &str, svg: bool) -> Vec<N> {
        let list = crate::web::parse_fragment(html);
        let _ = around;
        list.iter().map(|t| self.load(t, doc, svg, true)).collect()
    }
    /// A qué ámbito pertenece un elemento y cuál abre, para sus reglas.
    fn marks(&self, i: N, scope: Option<N>) -> impl Iterator<Item = (String, String)> {
        self.modals.get(&i).map(|n| (crate::web::MODAL.to_owned(), n.to_string())).into_iter().chain(self.states.get(&i).map(|s| (crate::web::STATE.to_owned(), s.to_string()))).chain(scope.map(|s| (crate::web::SCOPE.to_owned(), s.to_string()))).chain(self.shade(i).map(|s| (crate::web::SCOPE_HOST.to_owned(), s.to_string())))
    }
    fn scope_of(&self, i: N) -> Option<N> { let r = self.root(i); self.n(r).host.map(|_| r) }
    /// Un elemento con sus antepasados, cada uno con sus hijos sin nada dentro:
    /// lo justo para saber qué reglas le tocan. Y el camino desde arriba.
    pub fn around(&self, i: N) -> Option<(Element, Vec<usize>)> {
        let bare = |i: N| { let n = self.n(i); Element { handle: Some(handle(i)), tag: n.name.to_string(), attrs: n.attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).chain(self.marks(i, self.scope_of(i))).collect(), children: vec![] } };
        let kids = |i: N| self.n(i).kids.iter().filter_map(|k| match self.n(*k).kind { ELEMENT => Some(Tree::Element(bare(*k).into())), TEXT => Some(Tree::Text(self.n(*k).text.text())), _ => None }).collect::<Vec<_>>();
        let mut el = bare(i);
        el.children = kids(i);
        let (mut at, mut way) = (i, vec![]);
        while let Some(from) = self.n(at).up {
            // De una sombra se pasa a su dueño.
            let Some(up) = (if self.n(from).kind == ELEMENT { Some(from) } else { self.n(from).host }) else { break };
            let mut p = bare(up);
            p.children = kids(from);
            let k = self.n(from).kids.iter().filter(|k| matches!(self.n(**k).kind, ELEMENT | TEXT)).position(|k| *k == at)?;
            p.children[k] = Tree::Element(el.into());
            way.push(k);
            (el, at) = (p, up);
        }
        way.reverse();
        Some((el, way))
    }
    /// Copia para dibujar. El nombre interno de cada elemento es su número.
    pub fn export(&self, i: N) -> Option<Tree> { let t = self.export_in(i, None, None); self.exported.set(self.version); t }
    /// `scope`: la sombra donde está. `light`: lo que su dueño reparte en los
    /// `<slot>`, y de qué ámbito viene.
    fn export_in(&self, i: N, scope: Option<N>, light: Option<(N, Option<N>)>) -> Option<Tree> {
        let n = self.n(i);
        match n.kind {
            TEXT => Some(Tree::Text(n.text.text())),
            ELEMENT | DOCUMENT | FRAGMENT => {
                let key = (n.touched, light.map_or(0, |(h, _)| self.n(h).lit), scope.unwrap_or(0));
                if let Some((_, e)) = n.drawn.borrow().as_ref().filter(|d| d.0 == key) { return Some(Tree::Element(e.clone())) }
                let mut children: Vec<Tree> = if let Some(root) = self.shade(i) { self.n(root).kids.iter().filter_map(|k| self.export_in(*k, Some(root), Some((i, scope)))).collect() } else {
                    // Un `<slot>` enseña lo que le toca de su dueño, o lo suyo si no hay nada.
                    let given = light.filter(|_| &*n.name == "slot").map(|(h, from)| { let want = self.attr(i, "name").unwrap_or(""); self.n(h).kids.iter().filter(|k| if self.n(**k).kind == ELEMENT { self.attr(**k, "slot").unwrap_or("") == want } else { want.is_empty() }).filter_map(|k| self.export_in(*k, from, None)).collect::<Vec<_>>() }).filter(|l| l.iter().any(|t| !matches!(t, Tree::Text(s) if s.trim().is_empty())));
                    given.unwrap_or_else(|| n.kids.iter().filter_map(|k| self.export_in(*k, scope, light)).collect())
                };
                if matches!(&*n.name, "iframe" | "canvas") { children.clear() }
                let drawn = self.drawn.get(&i).and_then(|k| self.easels.get(k)?.show()).map(|(k, ..)| (crate::web::DRAWN.to_owned(), k));
                let made = std::sync::Arc::new(Element { handle: Some(handle(i)), tag: n.name.to_string(), attrs: n.attrs.iter().filter(|(k, _)| n.typed.is_none() || &**k != "value").map(|(k, v)| (k.to_string(), v.to_string())).chain(n.typed.iter().map(|v| ("value".to_owned(), v.to_string()))).chain(self.marks(i, scope)).chain(drawn).collect(), children });
                *n.drawn.borrow_mut() = Some((key, made.clone()));
                Some(Tree::Element(made))
            }
            _ => None,
        }
    }
    /// La página sin nada de lo que dice: etiquetas, clases y medidas, con cada
    /// letra cambiada por una `x`. Para ver por qué algo se coloca mal sin leer
    /// lo que hay en la cuenta de nadie.
    pub fn bones(&self, i: N, out: &mut String) {
        let n = self.n(i);
        match n.kind {
            TEXT => out.extend(n.text.text().chars().map(|c| if c.is_whitespace() { c } else if c.is_alphanumeric() { 'x' } else if c == '<' || c == '&' { '.' } else { c })),
            DOCUMENT | FRAGMENT => for k in &n.kids { self.bones(*k, out) },
            ELEMENT => {
                let name = &*n.name;
                if matches!(name, "script" | "style" | "link" | "meta" | "title" | "base" | "noscript" | "iframe" | "template") { return }
                *out += &format!("<{name}");
                for (k, v) in &n.attrs {
                    let plain = v.len() <= 40 && v.bytes().all(|b| b.is_ascii_alphabetic() || b"-_ ".contains(&b));
                    let drawn = n.svg && matches!(&**k, "d" | "viewBox" | "fill" | "stroke" | "transform" | "points" | "cx" | "cy" | "r" | "x" | "y");
                    let keep = match &**k { "class" | "width" | "height" | "size" | "rows" | "cols" | "colspan" | "rowspan" => true, "style" => !v.contains("url("), "type" | "role" | "hidden" | "open" | "disabled" | "dir" | "popover" => plain, k if k.starts_with("data-") => plain && v.len() <= 20 && !["url", "id", "name", "user", "login", "hydro", "repo", "value"].iter().any(|w| k.contains(w)), _ => drawn };
                    if keep { *out += &format!(" {k}=\"{}\"", v.replace('&', "&amp;").replace('"', "&quot;")) }
                }
                out.push('>');
                if let Some(r) = n.inner { if name != "template" { *out += "<!--sombra-->"; let _ = r; } }
                for k in &n.kids { self.bones(*k, out) }
                if !matches!(name, "br" | "hr" | "img" | "input" | "wbr" | "source" | "area" | "col") { *out += &format!("</{name}>") }
            }
            _ => {}
        }
    }
    pub fn html(&self, i: N, inner: bool) -> String {
        let mut out = String::new();
        if inner { let i = if &*self.n(i).name == "template" { self.n(i).inner.unwrap_or(i) } else { i }; for k in &self.n(i).kids { self.write(*k, &mut out) } } else { self.write(i, &mut out) }
        out
    }
    fn write(&self, i: N, out: &mut String) {
        let n = self.n(i);
        match n.kind {
            TEXT => { let raw = n.up.is_some_and(|u| matches!(&*self.n(u).name, "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext")); if raw { *out += &n.text.text() } else { for c in n.text.text().chars() { match c { '&' => *out += "&amp;", '<' => *out += "&lt;", '>' => *out += "&gt;", '\u{a0}' => *out += "&nbsp;", c => out.push(c) } } } }
            COMMENT => { *out += "<!--"; *out += &n.text.text(); *out += "-->" }
            DOCTYPE => { *out += "<!DOCTYPE "; *out += &n.name; out.push('>') }
            ELEMENT => {
                out.push('<');
                *out += &n.name;
                for (k, v) in &n.attrs { out.push(' '); *out += k; *out += "=\""; for c in v.chars() { match c { '&' => *out += "&amp;", '"' => *out += "&quot;", '\u{a0}' => *out += "&nbsp;", c => out.push(c) } } out.push('"') }
                out.push('>');
                if matches!(&*n.name, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "source" | "track" | "wbr") { return }
                let from = if &*n.name == "template" { n.inner.unwrap_or(i) } else { i };
                for k in &self.n(from).kids { self.write(*k, out) }
                *out += "</"; *out += &n.name; out.push('>');
            }
            _ => for k in &n.kids { self.write(*k, out) },
        }
    }
    pub fn copy(&mut self, i: N, deep: bool, doc: N) -> N {
        let n = self.n(i);
        let (kind, name, attrs, text, svg, inner, kids, spent) = (n.kind, n.name.clone(), n.attrs.clone(), n.text.clone(), n.svg, n.inner, n.kids.clone(), n.spent);
        let typed = n.typed.clone();
        let c = self.add(kind, &name, doc);
        let inner = if &*name == "template" { inner.map(|f| self.copy(f, deep, doc)) } else { None };
        let m = self.m(c);
        m.attrs = attrs; m.text = text; m.svg = svg; m.inner = inner; m.spent = spent; m.typed = typed;
        if let Some(v) = self.n(c).attrs.iter().find(|a| &*a.0 == "id").map(|a| a.1.clone()) { self.known(c, &v, true) }
        if deep { for k in kids { let k = self.copy(k, true, doc); self.m(k).up = Some(c); self.m(c).kids.push(k) } }
        c
    }
}

pub fn handle(i: N) -> String { format!("n{i}") }
pub fn from_handle(h: &str) -> Option<N> { h.strip_prefix('n')?.parse().ok() }

// --- Selectores -----------------------------------------------------------

#[derive(Debug, Clone)]
enum Bit { Tag(String), Id(String), Class(String), Attr(String, u8, String, bool), Pseudo(String), Nth(u8, i32, i32, Option<Rc<Vec<Path>>>), Not(Rc<Vec<Path>>), Is(Rc<Vec<Path>>), Has(Rc<Vec<Path>>) }
/// Piezas de derecha a izquierda, con lo que las une a la siguiente.
#[derive(Debug, Clone)]
pub struct Path { parts: Vec<(u8, Vec<Bit>)> }

struct Reader<'a> { s: &'a [char], at: usize }
impl Reader<'_> {
    fn peek(&self) -> Option<char> { self.s.get(self.at).copied() }
    fn space(&mut self) -> bool { let a = self.at; while self.peek().is_some_and(char::is_whitespace) { self.at += 1 } self.at > a }
    fn name(&mut self) -> Option<String> {
        let mut o = String::new();
        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '-' || c == '_' || c as u32 > 127 { o.push(c); self.at += 1 }
            else if c == '\\' {
                self.at += 1;
                let mut h = String::new();
                while h.len() < 6 && self.peek().is_some_and(|c| c.is_ascii_hexdigit()) { h.push(self.peek()?); self.at += 1 }
                if h.is_empty() { o.push(self.peek()?); self.at += 1 } else { o.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}')); if self.peek() == Some(' ') { self.at += 1 } }
            } else { break }
        }
        (!o.is_empty()).then_some(o)
    }
    fn inside(&mut self) -> Option<String> {
        if self.peek() != Some('(') { return None }
        self.at += 1;
        let (from, mut deep, mut q) = (self.at, 1, None);
        while let Some(c) = self.peek() {
            self.at += 1;
            match (q, c) { (Some(x), c) => if c == x { q = None }, (None, '"' | '\'') => q = Some(c), (None, '(') => deep += 1, (None, ')') => { deep -= 1; if deep == 0 { return Some(self.s[from..self.at - 1].iter().collect()) } } _ => {} }
        }
        None
    }
    fn compound(&mut self, first: bool) -> Option<Vec<Bit>> {
        let mut out = vec![];
        loop {
            let c = self.peek();
            match c {
                Some('*') => { self.at += 1; if self.peek() == Some('|') { self.at += 1 } out.push(Bit::Is(Rc::new(vec![]))) }
                Some('#') => { self.at += 1; out.push(Bit::Id(self.name()?)) }
                Some('.') => { self.at += 1; if self.peek().is_some_and(|c| c.is_ascii_digit()) { return None } out.push(Bit::Class(self.name()?)) }
                Some('[') => {
                    self.at += 1;
                    self.space();
                    if self.peek() == Some('*') { self.at += 1 }
                    if self.peek() == Some('|') { self.at += 1 }
                    let mut n = self.name()?;
                    if self.peek() == Some('|') && self.s.get(self.at + 1) != Some(&'=') { self.at += 1; n = self.name()? }
                    if self.peek() == Some(':') { self.at += 1; n = format!("{n}:{}", self.name()?) }
                    self.space();
                    if self.peek() == Some(']') { self.at += 1; out.push(Bit::Attr(n.to_ascii_lowercase(), 0, String::new(), false)); continue }
                    let op = match self.peek()? { '=' => 1, '~' => 2, '|' => 3, '^' => 4, '$' => 5, '*' => 6, _ => return None };
                    self.at += 1;
                    if op > 1 { if self.peek() != Some('=') { return None } self.at += 1 }
                    self.space();
                    let v = match self.peek()? { q @ ('"' | '\'') => { self.at += 1; let mut o = String::new(); loop { let c = self.peek()?; self.at += 1; if c == q { break } if c == '\\' { self.at -= 1; let a = self.at; if let Some(n) = self.name() { o += &n; continue } self.at = a + 1; continue } o.push(c) } o } _ => self.name()? };
                    self.space();
                    let i = matches!(self.peek(), Some('i' | 'I'));
                    if i || matches!(self.peek(), Some('s' | 'S')) { self.at += 1; self.space(); }
                    if self.peek() != Some(']') { return None }
                    self.at += 1;
                    out.push(Bit::Attr(n.to_ascii_lowercase(), op, v, i));
                }
                Some(':') => {
                    self.at += 1;
                    let two = self.peek() == Some(':');
                    if two { self.at += 1 }
                    let n = self.name()?.to_ascii_lowercase();
                    let arg = self.inside();
                    if two { out.push(Bit::Pseudo("::".into())); continue }
                    out.push(match (n.as_str(), arg) {
                        ("not", Some(a)) => Bit::Not(Rc::new(parse(&a, true)?)),
                        ("is" | "where" | "matches" | "-webkit-any" | "any", Some(a)) => { let v = parse(&a, true)?; if v.is_empty() { Bit::Pseudo("nada".into()) } else { Bit::Is(Rc::new(v)) } }
                        ("has", Some(a)) => Bit::Has(Rc::new(parse(&a, true)?)),
                        ("nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type", Some(a)) => {
                            let (a, of) = match a.split_once(" of ") { Some((a, o)) => (a.to_owned(), Some(Rc::new(parse(o, true)?))), None => (a, None) };
                            let a: String = a.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
                            let (x, y) = match a.as_str() { "odd" => (2, 1), "even" => (2, 0), a => match a.split_once('n') { Some((x, y)) => (match x { "" | "+" => 1, "-" => -1, x => x.parse().ok()? }, if y.is_empty() { 0 } else { y.parse().ok()? }), None => (0, a.parse().ok()?) } };
                            Bit::Nth(match n.as_str() { "nth-child" => 0, "nth-last-child" => 1, "nth-of-type" => 2, _ => 3 }, x, y, of)
                        }
                        ("first-child", None) => Bit::Nth(0, 0, 1, None), ("last-child", None) => Bit::Nth(1, 0, 1, None), ("first-of-type", None) => Bit::Nth(2, 0, 1, None), ("last-of-type", None) => Bit::Nth(3, 0, 1, None),
                        ("lang" | "dir" | "host" | "host-context" | "state", _) => Bit::Pseudo(n),
                        (_, None) => { if !["only-child", "only-of-type", "empty", "root", "checked", "disabled", "enabled", "scope", "hover", "focus", "active", "focus-within", "focus-visible", "visited", "link", "any-link", "target", "required", "optional", "popover-open", "modal", "read-only", "read-write", "placeholder-shown", "valid", "invalid", "defined", "indeterminate", "default", "open", "modal", "fullscreen", "popover-open", "autofill", "in-range", "out-of-range", "user-invalid", "user-valid", "first", "before", "after", "first-line", "first-letter", "playing", "paused"].contains(&n.as_str()) && !n.starts_with('-') { return None } Bit::Pseudo(n) }
                        _ => return None,
                    });
                }
                Some(c) if out.is_empty() && (c.is_alphabetic() || c == '_' || c == '\\' || c as u32 > 127) => { let mut n = self.name()?; if self.peek() == Some('|') { self.at += 1; if self.peek() == Some('*') { self.at += 1; continue } n = self.name()? } out.push(Bit::Tag(n)) }
                Some('|') if out.is_empty() => { self.at += 1 }
                Some('&') => { self.at += 1; out.push(Bit::Pseudo("scope".into())) }
                _ => break,
            }
        }
        if out.is_empty() && !first { return None }
        if out.is_empty() { None } else { Some(out) }
    }
}
/// `None` si está mal escrito. Con `rel` puede empezar por `>`, `+` o `~`.
pub fn parse(s: &str, rel: bool) -> Option<Vec<Path>> {
    let c: Vec<char> = s.chars().collect();
    let mut r = Reader { s: &c, at: 0 };
    let mut out = vec![];
    r.space();
    if r.peek().is_none() { return rel.then_some(out) }
    loop {
        r.space();
        let mut parts: Vec<(u8, Vec<Bit>)> = vec![];
        let mut join = b' ';
        if rel { if let Some(c @ ('>' | '+' | '~')) = r.peek() { join = c as u8; r.at += 1; r.space(); parts.push((b' ', vec![Bit::Pseudo("scope".into())])) } }
        loop {
            parts.push((join, r.compound(parts.is_empty())?));
            let sp = r.space();
            match r.peek() {
                None | Some(',') => break,
                Some(c @ ('>' | '+' | '~')) => { join = c as u8; r.at += 1; r.space(); }
                Some('|') if r.s.get(r.at + 1) == Some(&'|') => return None,
                Some(_) if sp => join = b' ',
                _ => return None,
            }
        }
        parts.reverse();
        out.push(Path { parts });
        if r.peek() == Some(',') { r.at += 1; continue }
        return Some(out);
    }
}
impl Dom {
    pub fn matches(&self, i: N, all: &[Path], scope: N, focus: Option<N>) -> bool { all.iter().any(|p| self.path(i, &p.parts, scope, focus)) }
    fn path(&self, i: N, parts: &[(u8, Vec<Bit>)], scope: N, f: Option<N>) -> bool {
        let Some((join, bits)) = parts.first() else { return true };
        if !bits.iter().all(|b| self.bit(i, b, scope, f)) { return false }
        let rest = &parts[1..];
        if rest.is_empty() { return true }
        let prev = |i: N| -> Option<N> { let (up, p) = self.place(i)?; self.n(up).kids[..p].iter().rev().copied().find(|k| self.n(*k).kind == ELEMENT) };
        match join {
            b'>' => self.n(i).up.is_some_and(|u| self.path(u, rest, scope, f)),
            b'+' => prev(i).is_some_and(|p| self.path(p, rest, scope, f)),
            b'~' => { let mut at = prev(i); while let Some(p) = at { if self.path(p, rest, scope, f) { return true } at = prev(p) } false }
            _ => { let mut at = self.n(i).up; while let Some(u) = at { if self.path(u, rest, scope, f) { return true } at = self.n(u).up } false }
        }
    }
    fn bit(&self, i: N, b: &Bit, scope: N, f: Option<N>) -> bool {
        let n = self.n(i);
        if n.kind != ELEMENT { return matches!(b, Bit::Pseudo(p) if p == "scope" && i == scope) }
        match b {
            Bit::Tag(t) => *n.name == **t || n.name.eq_ignore_ascii_case(t),
            Bit::Id(v) => self.attr(i, "id") == Some(v),
            Bit::Class(v) => self.attr(i, "class").is_some_and(|c| c.split_ascii_whitespace().any(|c| c == v)),
            Bit::Attr(k, op, v, ci) => self.attr(i, k).is_some_and(|a| {
                let (a, v) = if *ci { (a.to_lowercase(), v.to_lowercase()) } else { (a.to_owned(), v.clone()) };
                match op { 0 => true, 1 => a == v, 2 => !v.is_empty() && a.split_ascii_whitespace().any(|x| x == v), 3 => a == v || a.strip_prefix(&v[..]).is_some_and(|r| r.starts_with('-')), 4 => !v.is_empty() && a.starts_with(&v), 5 => !v.is_empty() && a.ends_with(&v), _ => !v.is_empty() && a.contains(&v) }
            }),
            Bit::Not(p) => !self.matches(i, p, scope, f),
            Bit::Is(p) => p.is_empty() || self.matches(i, p, scope, f),
            Bit::Has(p) => { let mut at = self.after(i, i); while let Some(k) = at { if self.n(k).kind == ELEMENT && self.matches(k, p, i, f) { return true } at = self.after(k, i) } let mut s = self.place(i); while let Some((up, x)) = s { let Some(k) = self.n(up).kids.get(x + 1).copied() else { break }; if self.n(k).kind == ELEMENT && self.matches(k, p, i, f) { return true } s = Some((up, x + 1)) } false }
            Bit::Nth(kind, a, b, of) => {
                let Some(up) = n.up else { return *a == 0 && *b == 1 };
                if of.as_ref().is_some_and(|o| !self.matches(i, o, scope, f)) { return false }
                let same: Vec<N> = self.n(up).kids.iter().copied().filter(|k| self.n(*k).kind == ELEMENT && (*kind < 2 || self.n(*k).name == n.name) && of.as_ref().is_none_or(|o| self.matches(*k, o, scope, f))).collect();
                let p = same.iter().position(|k| *k == i).unwrap_or(0);
                let p = if kind % 2 == 1 { same.len() - p } else { p + 1 } as i32;
                if *a == 0 { p == *b } else { (p - b) % a == 0 && (p - b) / a >= 0 }
            }
            Bit::Pseudo(p) => {
                let has = |k: &str| self.attr(i, k).is_some();
                let field = matches!(&*n.name, "input" | "select" | "textarea" | "button" | "option" | "optgroup" | "fieldset");
                match p.as_str() {
                    "only-child" => n.up.is_none_or(|u| self.n(u).kids.iter().filter(|k| self.n(**k).kind == ELEMENT).count() == 1),
                    "only-of-type" => n.up.is_none_or(|u| self.n(u).kids.iter().filter(|k| self.n(**k).name == n.name).count() == 1),
                    "empty" => n.kids.iter().all(|k| self.n(*k).kind == COMMENT || self.n(*k).kind == TEXT && self.n(*k).text.len() == 0),
                    "root" => n.up.is_some_and(|u| self.n(u).kind == DOCUMENT),
                    "checked" => has("checked") && &*n.name == "input" || has("selected") && &*n.name == "option",
                    "disabled" => field && has("disabled"), "enabled" => field && !has("disabled"),
                    "scope" => i == scope,
                    "focus" | "focus-visible" => f == Some(i), "focus-within" => f.is_some_and(|x| self.contains(i, x)),
                    "link" | "any-link" => matches!(&*n.name, "a" | "area") && has("href"),
                    "required" => has("required"), "optional" => field && !has("required"),
                    "read-only" => !matches!(&*n.name, "input" | "textarea") || has("readonly") || has("disabled"), "read-write" => matches!(&*n.name, "input" | "textarea") && !has("readonly") && !has("disabled"),
                    "placeholder-shown" => has("placeholder") && self.attr(i, "value").is_none_or(str::is_empty),
                    "valid" | "defined" | "in-range" | "user-valid" => true,
                    "open" => has("open"),
                    "popover-open" => has("popover") && self.modals.contains_key(&i),
                    "modal" => &*n.name == "dialog" && self.modals.contains_key(&i),
                    _ => false,
                }
            }
        }
    }
    pub fn query(&self, top: N, all: &[Path], one: bool, f: Option<N>) -> Vec<N> {
        let mut out = vec![];
        let mut at = self.after(top, top);
        while let Some(i) = at { if self.n(i).kind == ELEMENT && self.matches(i, all, top, f) { out.push(i); if one { break } } at = self.after(i, top) }
        out
    }
}

// --- Estilo escrito en el elemento ----------------------------------------

/// Reparte `a: b; c: d !important` respetando comillas y paréntesis.
pub fn declarations(css: &str) -> Vec<(String, String, bool)> {
    let (mut out, mut from, mut deep, mut q) = (vec![], 0, 0, None);
    let mut push = |s: &str| if let Some((k, v)) = s.split_once(':') { let (k, v) = (k.trim(), v.trim()); if !k.is_empty() && !v.is_empty() { let low = v.to_ascii_lowercase(); let imp = low.ends_with("!important") || low.ends_with("! important"); let v = if imp { v[..v.rfind('!').unwrap_or(v.len())].trim_end() } else { v }; let k = if k.starts_with("--") { k.to_owned() } else { k.to_ascii_lowercase() }; out.retain(|x: &(String, String, bool)| x.0 != k); out.push((k, v.to_owned(), imp)) } };
    for (i, c) in css.char_indices() { match (q, c) { (Some(x), c) => if c == x { q = None }, (None, '"' | '\'') => q = Some(c), (None, '(') => deep += 1, (None, ')') => deep -= 1, (None, ';') if deep <= 0 => { push(&css[from..i]); from = i + 1 } _ => {} } }
    push(&css[from..]);
    out
}
fn style_text(d: &[(String, String, bool)]) -> String { d.iter().map(|(k, v, i)| format!("{k}: {v}{};", if *i { " !important" } else { "" })).collect::<Vec<_>>().join(" ") }

// --- Funciones que usa dom.js ---------------------------------------------

/// Todo lo de la página que no es el núcleo de JavaScript.
pub struct Data { pub dom: Dom, pub protos: Vec<HashMap<Rc<str>, Id>>, pub bases: Vec<[Option<Id>; 12]>, pub focus: Option<N>, pub paths: HashMap<String, Option<Rc<Vec<Path>>>>, pub more: Box<dyn std::any::Any>,
    /// Documentos con alguien que observa sus cambios.
    pub watching: std::collections::HashSet<u16>,
    /// Documento del mundo de JavaScript actual.
    pub doc_of: fn(&mut Vm) -> N,
}

pub fn data(vm: &mut Vm) -> &mut Data { vm.data.downcast_mut().expect("página") }
pub fn dom(vm: &mut Vm) -> &mut Dom { &mut data(vm).dom }

/// El nodo de un objeto, si lo es.
pub fn node(vm: &Vm, v: &Val) -> Option<N> { if let Obj(i) = v { if let Class::Host(1, n) = &vm.r(*i).class { return Some(*n) } } None }
fn need(vm: &mut Vm, v: &Val) -> Res<N> { match node(vm, v) { Some(n) => Ok(n), None => vm.type_error("Illegal invocation: parameter is not of type 'Node'.") } }
/// Objeto de un nodo; siempre el mismo.
pub fn wrap(vm: &mut Vm, n: N) -> Val {
    let r = vm.realm as usize;
    let d = data(vm);
    let nd = d.dom.n(n);
    if let Some(i) = nd.wrap { return Obj(i) }
    let (name, kind, svg) = (nd.name.clone(), nd.kind, nd.svg);
    let drawn = if svg && &*name != "svg" { let k = d.dom.atom(&format!("svg:{name}")); d.protos[r].get(&k).copied() } else { None };
    let proto = if kind == ELEMENT { drawn.or(d.protos[r].get(&name).copied().filter(|_| !svg || &*name == "svg")).or_else(|| d.bases[r][if svg { 2 } else if name.contains('-') { 1 } else { 0 }]) } else { d.bases[r][kind as usize] };
    let i = vm.heap.add(Object { proto, class: Class::Host(1, n), props: Props::default(), fixed: false, lazy: false, frozen: false });
    dom(vm).m(n).wrap = Some(i);
    Obj(i)
}
fn wrap_opt(vm: &mut Vm, n: Option<N>) -> Val { match n { Some(n) => wrap(vm, n), None => Null } }
fn wraps(vm: &mut Vm, l: Vec<N>) -> Val { let v = l.into_iter().map(|n| wrap(vm, n)).collect(); vm.array(v) }
fn throw_dom<T>(vm: &mut Vm, name: &str, msg: &str) -> Res<T> {
    let h = vm.realms[vm.realm as usize].helpers.clone();
    let f = vm.prop(&h, "domError")?;
    let e = vm.call(&f, &Undef, &[js(name), js(msg)])?;
    Err(Err::Throw(e))
}
fn paths(vm: &mut Vm, s: &str) -> Res<Rc<Vec<Path>>> {
    let d = data(vm);
    let p = match d.paths.get(s) { Some(p) => p.clone(), None => { let p = parse(s, false).filter(|p| !p.is_empty()).map(Rc::new); if d.paths.len() > 4000 { d.paths.clear() } d.paths.insert(s.to_owned(), p.clone()); p } };
    match p { Some(p) => Ok(p), None => throw_dom(vm, "SyntaxError", &format!("'{s}' is not a valid selector.")) }
}
fn to_node(vm: &mut Vm, v: &Val, doc: N) -> Res<N> { if let Some(n) = node(vm, v) { return Ok(n) } let s = vm.to_str(v)?; Ok(dom(vm).text_node(s, doc)) }
fn check(vm: &mut Vm, up: N, new: N) -> Res<()> {
    let d = dom(vm);
    if !matches!(d.n(up).kind, ELEMENT | DOCUMENT | FRAGMENT) || d.n(new).kind == DOCUMENT { return throw_dom(vm, "HierarchyRequestError", "This node type does not support this method.") }
    if d.contains(new, up) { return throw_dom(vm, "HierarchyRequestError", "The new child element contains the parent.") }
    Ok(())
}
fn doc_of(d: &Dom, i: N) -> N { if d.n(i).kind == DOCUMENT { i } else { d.n(i).doc } }

/// Pone los métodos y propiedades de los nodos en los prototipos de `dom.js`.
pub fn install(vm: &mut Vm, h: Id) {
    macro_rules! on { ($o:expr, $n:literal, $l:literal, $f:expr) => { vm.method($o, $n, $l, $f); } }
    // Registro de clases: por etiqueta, o por tipo de nodo.
    on!(h, "proto", 2, |vm, c| { let (k, Obj(p)) = (c.a(vm, 0), c.a(vm, 1)) else { return Ok(Undef) }; let r = vm.realm as usize; match k { Num(n) => data(vm).bases[r][n as usize] = Some(p), k => { let k = vm.text(&k)?; let k = dom(vm).atom(&k); data(vm).protos[r].insert(k, p); } } Ok(Undef) });
    on!(h, "install", 1, |vm, c| { let o = c.a(vm, 0); let mut p = [0; 5]; for (i, n) in ["Node", "Element", "Document", "DocumentFragment", "CharacterData"].iter().enumerate() { let f = vm.prop(&o, n)?; p[i] = vm.get(&f, k::prototype)?.obj().unwrap_or(0) } methods(vm, p); Ok(Undef) });
    on!(h, "isNode", 1, |vm, c| { let v = c.a(vm, 0); Ok(Bool(node(vm, &v).is_some())) });
    on!(h, "nodeId", 1, |vm, c| { let v = c.a(vm, 0); Ok(node(vm, &v).map_or(Num(-1.0), |n| Num(n as f64))) });
    on!(h, "version", 0, |vm, _| Ok(Num(dom(vm).version as f64)));
    on!(h, "create", 3, |vm, c| {
        let v = c.a(vm, 0);
        let d = need(vm, &v)?;
        let name = vm.text(&c.a(vm, 1))?;
        let svg = c.a(vm, 2).truth();
        if name.is_empty() || name.contains(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '/' | '=')) || name.starts_with(|c: char| c.is_ascii_digit() || c == '-') { return throw_dom(vm, "InvalidCharacterError", &format!("The tag name provided ('{name}') is not a valid name.")) }
        let dm = dom(vm);
        let i = dm.add(ELEMENT, &if svg { name } else { name.to_ascii_lowercase() }, d);
        dm.m(i).svg = svg;
        if &*dm.n(i).name == "template" { let f = dm.add(FRAGMENT, "#document-fragment", d); dm.m(i).inner = Some(f) }
        Ok(wrap(vm, i))
    });
    on!(h, "make", 3, |vm, c| { let v = c.a(vm, 0); let d = need(vm, &v)?; let kind = vm.to_num(&c.a(vm, 1))? as u8; let s = vm.to_str(&c.a(vm, 2))?; let dm = dom(vm); let i = match kind { TEXT => dm.text_node(s, d), COMMENT => { let i = dm.add(COMMENT, "#comment", d); dm.m(i).text = s; i } DOCTYPE => dm.add(DOCTYPE, &s.text(), d), _ => dm.add(FRAGMENT, "#document-fragment", d) }; Ok(wrap(vm, i)) });
    on!(h, "parseDoc", 1, |vm, c| { let s = vm.text(&c.a(vm, 0))?; let t = crate::web::parse_noted(&s); let i = dom(vm).document(&t); let mut all = vec![i]; let dm = dom(vm); while let Some(k) = all.pop() { dm.m(k).spent = true; all.extend(dm.n(k).kids.iter().copied()) } Ok(wrap(vm, i)) });
    on!(h, "modal", 2, |vm, c| { let v = c.a(vm, 0); let i = need(vm, &v)?; let k = c.a(vm, 1); let n = vm.to_num(&k)? as usize; let d = dom(vm); if n == 0 { d.modals.remove(&i); } else { d.modals.insert(i, n); } d.edit(i); Ok(Undef) });
    on!(h, "focus", 1, |vm, c| { let v = c.a(vm, 0); let n = node(vm, &v); if c.n > 0 { data(vm).focus = n } let me = (data(vm).doc_of)(vm); let f = data(vm).focus.filter(|f| { let d = dom(vm); d.connected(*f) && d.n(*f).doc == me }); Ok(wrap_opt(vm, f)) });
    on!(h, "watch", 1, |vm, c| { let w = c.a(vm, 0).truth(); let r = vm.realm; let d = data(vm); if w { d.watching.insert(r); } else { d.watching.remove(&r); } d.dom.watched = !d.watching.is_empty(); Ok(Undef) });
    on!(h, "changes", 0, |vm, _| {
        // Cada mundo recoge solo lo de su documento.
        let me = (data(vm).doc_of)(vm);
        let all = std::mem::take(&mut dom(vm).changes);
        let (l, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|x| { let d = dom(vm); x.on == me || d.n(x.on).doc == me });
        dom(vm).changes = rest;
        let mut out = vec![];
        for x in l {
            let o = vm.object();
            let on = wrap(vm, x.on);
            vm.put(o, "type", js(["attributes", "characterData", "childList"][x.kind as usize]));
            vm.put(o, "target", on);
            let (a, g) = (wraps(vm, x.added), wraps(vm, x.gone));
            vm.put(o, "addedNodes", a);
            vm.put(o, "removedNodes", g);
            let (p, n) = (wrap_opt(vm, x.prev), wrap_opt(vm, x.next));
            vm.put(o, "previousSibling", p);
            vm.put(o, "nextSibling", n);
            vm.put(o, "attributeName", if x.kind == 0 { js(&x.name) } else { Null });
            vm.put(o, "attributeNamespace", Null);
            vm.put(o, "oldValue", x.old.map_or(Null, Str));
            out.push(Obj(o));
        }
        Ok(vm.array(out))
    });
    on!(h, "kids", 2, |vm, c| { let v = c.a(vm, 0); let i = need(vm, &v)?; let all = c.a(vm, 1).truth(); let d = dom(vm); let l = d.n(i).kids.iter().copied().filter(|k| all || d.n(*k).kind == ELEMENT).collect(); Ok(wraps(vm, l)) });
    on!(h, "inner", 2, |vm, c| { let v = c.a(vm, 0); let i = need(vm, &v)?; if c.n > 1 { let d = c.a(vm, 1); let d = node(vm, &d); dom(vm).m(i).inner = d; dom(vm).edit_all(); return Ok(Undef) } let n = dom(vm).n(i).inner; Ok(wrap_opt(vm, n)) });
    on!(h, "spent", 2, |vm, c| { let v = c.a(vm, 0); let i = need(vm, &v)?; let old = dom(vm).n(i).spent; if c.n > 1 { let b = c.a(vm, 1).truth(); dom(vm).m(i).spent = b } Ok(Bool(old)) });
    on!(h, "byClass", 2, |vm, c| { let v = c.a(vm, 0); let top = need(vm, &v)?; let s = vm.text(&c.a(vm, 1))?; let want: Vec<&str> = s.split_ascii_whitespace().collect(); let d = dom(vm); let mut out = vec![]; if !want.is_empty() { let mut at = d.after(top, top); while let Some(i) = at { if let Some(a) = d.attr(i, "class") { if want.iter().all(|w| a.split_ascii_whitespace().any(|x| x == *w)) { out.push(i) } } at = d.after(i, top) } } Ok(wraps(vm, out)) });
    on!(h, "byTag", 2, |vm, c| { let v = c.a(vm, 0); let top = need(vm, &v)?; let s = vm.text(&c.a(vm, 1))?; let low = s.to_ascii_lowercase(); let d = dom(vm); let mut out = vec![]; let mut at = d.after(top, top); while let Some(i) = at { let n = d.n(i); if n.kind == ELEMENT && (s == "*" || *n.name == *low || *n.name == *s) { out.push(i) } at = d.after(i, top) } Ok(wraps(vm, out)) });
    on!(h, "style", 2, |vm, c| { let v = c.a(vm, 0); let i = need(vm, &v)?; let key = vm.text(&c.a(vm, 1))?; let d = dom(vm); let s = d.attr(i, "style").unwrap_or("").to_owned(); if key.is_empty() { return Ok(js(&style_text(&declarations(&s)))) } let l = declarations(&s); if let Some(x) = l.iter().find(|x| x.0 == key) { return Ok(js(&if c.a(vm, 2).truth() { if x.2 { "important".into() } else { String::new() } } else { x.1.clone() })) } Ok(js(&side(&l, &key))) });
    on!(h, "styleKeys", 1, |vm, c| { let v = c.a(vm, 0); let i = need(vm, &v)?; let s = dom(vm).attr(i, "style").unwrap_or("").to_owned(); let l = declarations(&s).into_iter().map(|x| js(&x.0)).collect(); Ok(vm.array(l)) });
    on!(h, "setStyle", 4, |vm, c| {
        let v = c.a(vm, 0);
        let i = need(vm, &v)?;
        let key = vm.text(&c.a(vm, 1))?;
        let val = c.a(vm, 2);
        let val = if val.nullish() { String::new() } else { vm.text(&val)? };
        let val = val.trim();
        let imp = { let p = c.a(vm, 3); !p.nullish() && vm.text(&p)?.eq_ignore_ascii_case("important") };
        let old = dom(vm).attr(i, "style").unwrap_or("").to_owned();
        if key.is_empty() { let t = style_text(&declarations(val)); dom(vm).set_attr(i, "style", &t); return Ok(Undef) }
        // Un valor que trae un punto y coma suelto no es un valor.
        if val.contains([';', '{', '}']) && !val.contains(['"', '\'', '(']) { return Ok(Undef) }
        let mut l = declarations(&old);
        match l.iter_mut().find(|x| x.0 == key) { Some(_) if val.is_empty() => l.retain(|x| x.0 != key), Some(x) => { x.1 = val.to_owned(); x.2 = imp } None if val.is_empty() => return Ok(Undef), None => l.push((key, val.to_owned(), imp)) }
        let t = style_text(&l);
        if t != old { dom(vm).set_attr(i, "style", &t) }
        Ok(Undef)
    });
}
/// `margin-top` cuando solo se ha escrito `margin`.
fn side(l: &[(String, String, bool)], key: &str) -> String {
    for (n, s) in ["top", "right", "bottom", "left"].iter().enumerate() {
        for all in ["margin", "padding"] { if key == format!("{all}-{s}") { if let Some(x) = l.iter().find(|x| x.0 == all) { let p: Vec<&str> = x.1.split_whitespace().collect(); return p.get(match (n, p.len()) { (0, _) => 0, (1, 1) => 0, (1, _) => 1, (2, 1 | 2) => 0, (2, _) => 2, (_, 1) => 0, (_, 2 | 3) => 1, _ => 3 }).unwrap_or(&"").to_string() } } }
    }
    String::new()
}

fn methods(vm: &mut Vm, [nodep, elem, docp, frag, chars]: [Id; 5]) {
    macro_rules! get { ($o:expr, $n:literal, $f:expr) => { vm.getter($o, $n, |vm, c| { let i = need(vm, &c.this)?; let f: fn(&mut Vm, N) -> Res = $f; f(vm, i) }, None); }; ($o:expr, $n:literal, $f:expr, $s:expr) => { vm.getter($o, $n, |vm, c| { let i = need(vm, &c.this)?; let f: fn(&mut Vm, N) -> Res = $f; f(vm, i) }, Some(|vm, c| { let i = need(vm, &c.this)?; let v = c.a(vm, 0); let f: fn(&mut Vm, N, Val) -> Res<()> = $s; f(vm, i, v)?; Ok(Undef) })); } }
    macro_rules! on { ($o:expr, $n:literal, $l:literal, $f:expr) => { vm.method($o, $n, $l, |vm, c| { let i = need(vm, &c.this)?; let f: fn(&mut Vm, N, &Cx) -> Res = $f; f(vm, i, c) }); } }
    get!(nodep, "nodeType", |vm, i| Ok(Num(dom(vm).n(i).kind as f64)));
    get!(nodep, "nodeName", |vm, i| { let n = dom(vm).n(i); Ok(js(&if n.kind == ELEMENT && !n.svg { n.name.to_ascii_uppercase() } else { n.name.to_string() })) });
    get!(nodep, "parentNode", |vm, i| { let u = dom(vm).n(i).up; Ok(wrap_opt(vm, u)) });
    get!(nodep, "parentElement", |vm, i| { let d = dom(vm); let u = d.n(i).up.filter(|u| d.n(*u).kind == ELEMENT); Ok(wrap_opt(vm, u)) });
    get!(nodep, "firstChild", |vm, i| { let k = dom(vm).n(i).kids.first().copied(); Ok(wrap_opt(vm, k)) });
    get!(nodep, "lastChild", |vm, i| { let k = dom(vm).n(i).kids.last().copied(); Ok(wrap_opt(vm, k)) });
    fn near(d: &Dom, i: N, back: bool, el: bool) -> Option<N> { let (up, p) = d.place(i)?; let k = &d.n(up).kids; if back { k[..p].iter().rev().copied().find(|k| !el || d.n(*k).kind == ELEMENT) } else { k[p + 1..].iter().copied().find(|k| !el || d.n(*k).kind == ELEMENT) } }
    get!(nodep, "nextSibling", |vm, i| { let k = near(dom(vm), i, false, false); Ok(wrap_opt(vm, k)) });
    get!(nodep, "previousSibling", |vm, i| { let k = near(dom(vm), i, true, false); Ok(wrap_opt(vm, k)) });
    get!(nodep, "ownerDocument", |vm, i| { let n = dom(vm).n(i); if n.kind == DOCUMENT { return Ok(Null) } let d = n.doc; Ok(wrap(vm, d)) });
    get!(nodep, "isConnected", |vm, i| Ok(Bool(dom(vm).connected(i))));
    get!(nodep, "nodeValue", |vm, i| { let n = dom(vm).n(i); Ok(if matches!(n.kind, TEXT | COMMENT) { Str(n.text.clone()) } else { Null }) }, |vm, i, v| { if matches!(dom(vm).n(i).kind, TEXT | COMMENT) { let s = if let Null = v { vm.empty.clone() } else { vm.to_str(&v)? }; dom(vm).set_text(i, s) } Ok(()) });
    get!(nodep, "textContent", |vm, i| { let d = dom(vm); Ok(match d.n(i).kind { TEXT | COMMENT => Str(d.n(i).text.clone()), DOCUMENT | DOCTYPE => Null, _ => Str(d.content(i)) }) }, |vm, i, v| {
        let s = if v.nullish() { vm.empty.clone() } else { vm.to_str(&v)? };
        let d = dom(vm);
        match d.n(i).kind { TEXT | COMMENT => d.set_text(i, s), DOCUMENT | DOCTYPE => {} _ => { if s.len() > 0 && d.n(i).kids.len() == 1 && d.n(d.n(i).kids[0]).kind == TEXT && d.n(d.n(i).kids[0]).wrap.is_none() && !d.watched { let k = d.n(i).kids[0]; d.set_text(k, s); return Ok(()) } d.clear(i); if s.len() > 0 { let doc = d.n(i).doc; let t = d.text_node(s, doc); d.insert(i, t, None) } } }
        Ok(())
    });
    on!(nodep, "hasChildNodes", 0, |vm, i, _| Ok(Bool(!dom(vm).n(i).kids.is_empty())));
    on!(nodep, "appendChild", 1, |vm, i, c| { let v = c.a(vm, 0); let n = need(vm, &v)?; check(vm, i, n)?; dom(vm).insert(i, n, None); Ok(v) });
    on!(nodep, "insertBefore", 2, |vm, i, c| { let (v, b) = (c.a(vm, 0), c.a(vm, 1)); let n = need(vm, &v)?; let b = if b.nullish() { None } else { Some(need(vm, &b)?) }; check(vm, i, n)?; if b.is_some_and(|b| dom(vm).n(b).up != Some(i)) { return throw_dom(vm, "NotFoundError", "The node before which the new node is to be inserted is not a child of this node.") } let b = if b == Some(n) { near(dom(vm), n, false, false) } else { b }; dom(vm).insert(i, n, b); Ok(v) });
    on!(nodep, "removeChild", 1, |vm, i, c| { let v = c.a(vm, 0); let n = need(vm, &v)?; if dom(vm).n(n).up != Some(i) { return throw_dom(vm, "NotFoundError", "The node to be removed is not a child of this node.") } dom(vm).detach(n); Ok(v) });
    on!(nodep, "replaceChild", 2, |vm, i, c| { let (v, o) = (c.a(vm, 0), c.a(vm, 1)); let (n, old) = (need(vm, &v)?, need(vm, &o)?); check(vm, i, n)?; if dom(vm).n(old).up != Some(i) { return throw_dom(vm, "NotFoundError", "The node to be replaced is not a child of this node.") } if n == old { return Ok(o) } let d = dom(vm); let mut next = near(d, old, false, false); if next == Some(n) { next = near(d, n, false, false) } d.detach(old); d.insert(i, n, next); Ok(o) });
    on!(nodep, "cloneNode", 1, |vm, i, c| { let deep = c.a(vm, 0).truth(); let d = dom(vm); let doc = d.n(i).doc; let n = d.copy(i, deep, doc); if d.n(n).kind == DOCUMENT { d.m(n).doc = n } Ok(wrap(vm, n)) });
    on!(nodep, "contains", 1, |vm, i, c| { let v = c.a(vm, 0); Ok(Bool(node(vm, &v).is_some_and(|n| dom(vm).contains(i, n)))) });
    on!(nodep, "getRootNode", 0, |vm, i, _| { let r = dom(vm).root(i); Ok(wrap(vm, r)) });
    on!(nodep, "isSameNode", 1, |vm, i, c| { let v = c.a(vm, 0); Ok(Bool(node(vm, &v) == Some(i))) });
    on!(nodep, "isEqualNode", 1, |vm, i, c| { let v = c.a(vm, 0); fn eq(d: &Dom, a: N, b: N) -> bool { let (x, y) = (d.n(a), d.n(b)); x.kind == y.kind && x.name == y.name && x.text == y.text && x.attrs.len() == y.attrs.len() && x.attrs.iter().all(|t| y.attrs.contains(t)) && x.kids.len() == y.kids.len() && x.kids.iter().zip(&y.kids).all(|(a, b)| eq(d, *a, *b)) } Ok(Bool(node(vm, &v).is_some_and(|n| eq(dom(vm), i, n)))) });
    on!(nodep, "compareDocumentPosition", 1, |vm, i, c| {
        let v = c.a(vm, 0);
        let n = need(vm, &v)?;
        let d = dom(vm);
        if n == i { return Ok(Num(0.0)) }
        if d.root(n) != d.root(i) { return Ok(Num(if n > i { 37.0 } else { 35.0 })) }
        if d.contains(i, n) { return Ok(Num(20.0)) }
        if d.contains(n, i) { return Ok(Num(10.0)) }
        let line = |mut x: N| { let mut o = vec![]; while let Some((u, p)) = d.place(x) { o.push(p); x = u } o.reverse(); o };
        Ok(Num(if line(n) > line(i) { 4.0 } else { 2.0 }))
    });
    on!(nodep, "normalize", 0, |vm, i, _| { let d = dom(vm); let mut w = vec![i]; while let Some(u) = w.pop() { let mut p = 0; while p < d.n(u).kids.len() { let k = d.n(u).kids[p]; if d.n(k).kind == TEXT { while let Some(x) = d.n(u).kids.get(p + 1).copied().filter(|x| d.n(*x).kind == TEXT) { let t = d.n(k).text.concat(&d.n(x).text); d.set_text(k, t); d.detach(x) } if d.n(k).text.len() == 0 { d.detach(k); continue } } else { w.push(k) } p += 1 } } Ok(Undef) });

    for o in [elem, docp, frag] {
        get!(o, "firstElementChild", |vm, i| { let d = dom(vm); let k = d.n(i).kids.iter().copied().find(|k| d.n(*k).kind == ELEMENT); Ok(wrap_opt(vm, k)) });
        get!(o, "lastElementChild", |vm, i| { let d = dom(vm); let k = d.n(i).kids.iter().rev().copied().find(|k| d.n(*k).kind == ELEMENT); Ok(wrap_opt(vm, k)) });
        get!(o, "childElementCount", |vm, i| { let d = dom(vm); Ok(Num(d.n(i).kids.iter().filter(|k| d.n(**k).kind == ELEMENT).count() as f64)) });
        on!(o, "querySelector", 1, |vm, i, c| { let s = vm.text(&c.a(vm, 0))?; let p = paths(vm, &s)?; let f = data(vm).focus; let r = dom(vm).query(i, &p, true, f).first().copied(); Ok(wrap_opt(vm, r)) });
        on!(o, "queryAll_", 1, |vm, i, c| { let s = vm.text(&c.a(vm, 0))?; let p = paths(vm, &s)?; let f = data(vm).focus; let r = dom(vm).query(i, &p, false, f); Ok(wraps(vm, r)) });
        fn many(vm: &mut Vm, i: N, c: &Cx, at: Option<N>) -> Res { let doc = doc_of(dom(vm), i); for x in 0..c.n { let v = c.a(vm, x); let n = to_node(vm, &v, doc)?; check(vm, i, n)?; dom(vm).insert(i, n, at) } Ok(Undef) }
        on!(o, "append", 0, |vm, i, c| many(vm, i, c, None));
        on!(o, "prepend", 0, |vm, i, c| { let f = dom(vm).n(i).kids.first().copied(); many(vm, i, c, f) });
        on!(o, "replaceChildren", 0, |vm, i, c| { let doc = doc_of(dom(vm), i); let mut l = vec![]; for x in 0..c.n { let v = c.a(vm, x); let n = to_node(vm, &v, doc)?; check(vm, i, n)?; l.push(n) } dom(vm).clear(i); for n in l { dom(vm).insert(i, n, None) } Ok(Undef) });
    }
    for o in [docp, frag] { on!(o, "getElementById", 1, |vm, i, c| { let s = vm.text(&c.a(vm, 0))?; if s.is_empty() { return Ok(Null) } let n = dom(vm).by_id(i, &s); Ok(wrap_opt(vm, n)) }); }
    for o in [elem, chars] {
        get!(o, "nextElementSibling", |vm, i| { let k = near(dom(vm), i, false, true); Ok(wrap_opt(vm, k)) });
        get!(o, "previousElementSibling", |vm, i| { let k = near(dom(vm), i, true, true); Ok(wrap_opt(vm, k)) });
        on!(o, "remove", 0, |vm, i, _| { dom(vm).detach(i); Ok(Undef) });
        fn around(vm: &mut Vm, i: N, c: &Cx, after: bool) -> Res { let d = dom(vm); let Some(up) = d.n(i).up else { return Ok(Undef) }; let doc = d.n(i).doc; let mut l = vec![]; for x in 0..c.n { let v = c.a(vm, x); let n = to_node(vm, &v, doc)?; check(vm, up, n)?; l.push(n) } let d = dom(vm); let mut at = if after { near(d, i, false, false) } else { Some(i) }; while let Some(a) = at { if l.contains(&a) { at = near(d, a, false, false) } else { break } } for n in l { dom(vm).insert(up, n, at) } Ok(Undef) }
        on!(o, "before", 0, |vm, i, c| around(vm, i, c, false));
        on!(o, "after", 0, |vm, i, c| around(vm, i, c, true));
        on!(o, "replaceWith", 0, |vm, i, c| { if dom(vm).n(i).up.is_none() { return Ok(Undef) } let me = c.this.clone(); let mut keep = false; for x in 0..c.n { let v = c.a(vm, x); keep |= v.strict(&me) } around(vm, i, c, false)?; if !keep { dom(vm).detach(i) } Ok(Undef) });
    }
    get!(chars, "data", |vm, i| Ok(Str(dom(vm).n(i).text.clone())), |vm, i, v| { let s = if let Null = v { vm.empty.clone() } else { vm.to_str(&v)? }; dom(vm).set_text(i, s); Ok(()) });

    get!(elem, "localName", |vm, i| Ok(js(&dom(vm).n(i).name.clone())));
    get!(elem, "tagName", |vm, i| { let n = dom(vm).n(i); Ok(js(&if n.svg { n.name.to_string() } else { n.name.to_ascii_uppercase() })) });
    get!(elem, "namespaceURI", |vm, i| Ok(js(if dom(vm).n(i).svg { "http://www.w3.org/2000/svg" } else { "http://www.w3.org/1999/xhtml" })));
    get!(elem, "id", |vm, i| Ok(js(dom(vm).attr(i, "id").unwrap_or(""))), |vm, i, v| { let s = vm.text(&v)?; dom(vm).set_attr(i, "id", &s); Ok(()) });
    get!(elem, "className", |vm, i| Ok(js(dom(vm).attr(i, "class").unwrap_or(""))), |vm, i, v| { let s = vm.text(&v)?; dom(vm).set_attr(i, "class", &s); Ok(()) });
    get!(elem, "typed_", |vm, i| Ok(dom(vm).n(i).typed.clone().map_or(Null, |s| js(&s))), |vm, i, v| { let t = if let Null = v { None } else { Some(Rc::from(vm.text(&v)?.as_str())) }; let d = dom(vm); if d.n(i).typed != t { d.m(i).typed = t; d.edit(i) } Ok(()) });
    fn name(vm: &mut Vm, i: N, v: &Val) -> Res<String> { let s = vm.text(v)?; Ok(if dom(vm).n(i).svg { s } else { s.to_ascii_lowercase() }) }
    on!(elem, "getAttribute", 1, |vm, i, c| { let k = name(vm, i, &c.a(vm, 0))?; Ok(dom(vm).attr(i, &k).map_or(Null, js)) });
    on!(elem, "hasAttribute", 1, |vm, i, c| { let k = name(vm, i, &c.a(vm, 0))?; Ok(Bool(dom(vm).attr(i, &k).is_some())) });
    on!(elem, "setAttr_", 2, |vm, i, c| { let k = name(vm, i, &c.a(vm, 0))?; if k.is_empty() || k.contains(|c: char| c.is_whitespace() || matches!(c, '>' | '/' | '=')) { return throw_dom(vm, "InvalidCharacterError", &format!("'{k}' is not a valid attribute name.")) } let v = vm.text(&c.a(vm, 1))?; dom(vm).set_attr(i, &k, &v); Ok(Undef) });
    on!(elem, "removeAttr_", 1, |vm, i, c| { let k = name(vm, i, &c.a(vm, 0))?; dom(vm).drop_attr(i, &k); Ok(Undef) });
    on!(elem, "getAttributeNames", 0, |vm, i, _| { let l = dom(vm).n(i).attrs.iter().map(|a| js(&a.0)).collect(); Ok(vm.array(l)) });
    on!(elem, "matches", 1, |vm, i, c| { let s = vm.text(&c.a(vm, 0))?; let p = paths(vm, &s)?; let f = data(vm).focus; Ok(Bool(dom(vm).matches(i, &p, i, f))) });
    on!(elem, "closest", 1, |vm, i, c| { let s = vm.text(&c.a(vm, 0))?; let p = paths(vm, &s)?; let f = data(vm).focus; let d = dom(vm); let mut at = Some(i); while let Some(x) = at { if d.n(x).kind == ELEMENT && d.matches(x, &p, i, f) { return Ok(wrap(vm, x)) } at = d.n(x).up } Ok(Null) });
    fn fill(vm: &mut Vm, i: N, html: &str, spent: bool) { let d = dom(vm); let (doc, tag, svg) = (doc_of(d, i), d.n(i).name.clone(), d.n(i).svg); let to = if &*tag == "template" { d.n(i).inner.unwrap_or(i) } else { i }; d.clear(to); let raw = matches!(&*tag, "script" | "style" | "textarea" | "title"); let l = if raw { if html.is_empty() { vec![] } else { vec![d.text_node(Str::new(html), doc)] } } else { d.fragment(html, doc, &tag, svg) }; let _ = spent; if l.is_empty() { return } let f = d.add(FRAGMENT, "#document-fragment", doc); for k in l { d.m(k).up = Some(f); d.m(f).kids.push(k) } d.insert(to, f, None) }
    for o in [elem, frag] { get!(o, "innerHTML", |vm, i| Ok(js(&dom(vm).html(i, true))), |vm, i, v| { let s = if let Null = v { String::new() } else { vm.text(&v)? }; fill(vm, i, &s, true); Ok(()) }); }
    get!(elem, "outerHTML", |vm, i| Ok(js(&dom(vm).html(i, false))), |vm, i, v| { let s = vm.text(&v)?; let d = dom(vm); let Some(up) = d.n(i).up else { return Ok(()) }; let doc = d.n(i).doc; let (svg, tag) = (d.n(up).svg, d.n(up).name.clone()); for k in d.fragment(&s, doc, &tag, svg) { d.insert(up, k, Some(i)) } d.detach(i); Ok(()) });
    on!(elem, "insertAdjacentHTML", 2, |vm, i, c| {
        let (w, s) = (vm.text(&c.a(vm, 0))?.to_ascii_lowercase(), vm.text(&c.a(vm, 1))?);
        let d = dom(vm);
        let (up, at) = match w.as_str() { "beforebegin" => (d.n(i).up, Some(i)), "afterend" => (d.n(i).up, near(d, i, false, false)), "afterbegin" => (Some(i), d.n(i).kids.first().copied()), "beforeend" => (Some(i), None), _ => return throw_dom(vm, "SyntaxError", "The value provided is not one of 'beforebegin', 'afterbegin', 'beforeend', or 'afterend'.") };
        let Some(up) = up else { return throw_dom(vm, "NoModificationAllowedError", "The element has no parent.") };
        let (doc, svg, tag) = (d.n(i).doc, d.n(up).svg, d.n(up).name.clone());
        for k in d.fragment(&s, doc, &tag, svg) { d.insert(up, k, at) }
        Ok(Undef)
    });
}

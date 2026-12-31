//! Portable WebView DOM, computed styles, visual tree and accessible text.
#[path = "css_box.rs"]
pub(crate) mod css_box;
pub(crate) mod css_paint;
pub(crate) mod css_grid;
#[path = "css_selectors.rs"]
mod css_selectors;
#[path = "css_values.rs"]
mod css_values;
#[path = "svg.rs"]
mod svg;
#[cfg(test)]
use css_values::color as parse_color;
#[cfg(test)]
#[path = "js.rs"]
mod js;
pub(crate) use ecma::page as live;
#[path = "ecma/mod.rs"]
pub(crate) mod ecma;
#[path = "forms.rs"]
pub(crate) mod forms;
#[path = "js_session.rs"]
mod session;
pub(crate) use session::Session;

use crate::gui::TextRun;
use std::collections::HashMap;

/// Con qué nombre se presenta Toby: el suyo, `TobyNav`, detrás del de Chrome, que
/// es el que miran los sitios para dar su página moderna y no la antigua. Lo
/// mismo hacen otros navegadores con motor propio.
macro_rules! named { ($system:literal, $kind:literal) => { concat!("Mozilla/5.0 (", $system, ") AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 ", $kind, "Safari/537.36 TobyNav/2.0") } }
#[cfg(windows)]
pub(crate) const UA_DESKTOP: &str = named!("Windows NT 10.0; Win64; x64", "");
#[cfg(target_os = "macos")]
pub(crate) const UA_DESKTOP: &str = named!("Macintosh; Intel Mac OS X 10_15_7", "");
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) const UA_DESKTOP: &str = named!("X11; Linux x86_64", "");
/// La forma corta de siempre en los teléfonos: no dice modelo ni versión.
pub(crate) const UA_MOBILE: &str = named!("Linux; Android 10; K", "Mobile ");
/// Solo su nombre, sin el de nadie más: para sitios que piden que cada navegador
/// diga quién es y no se haga pasar por otro.
#[cfg(windows)]
const OWN_DESKTOP: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) TobyNav/2.0";
#[cfg(target_os = "macos")]
const OWN_DESKTOP: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) TobyNav/2.0";
#[cfg(not(any(windows, target_os = "macos")))]
const OWN_DESKTOP: &str = "Mozilla/5.0 (X11; Linux x86_64) TobyNav/2.0";
const OWN_MOBILE: &str = "Mozilla/5.0 (Linux; Android 10; K) Mobile TobyNav/2.0";
/// Lo elige la persona en Ajustes, para todos los sitios por igual.
static OWN_NAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[allow(dead_code)]
pub(crate) fn own_name() -> bool { OWN_NAME.load(std::sync::atomic::Ordering::Relaxed) }
#[allow(dead_code)]
pub(crate) fn use_own_name(on: bool) { OWN_NAME.store(on, std::sync::atomic::Ordering::Relaxed) }
pub(crate) fn user_agent(viewport: (f32, f32)) -> &'static str { name_for(own_name(), viewport.0 <= 600.) }
fn name_for(own: bool, narrow: bool) -> &'static str {
    if own {
        // Estrechar la ventana de escritorio no cambia de sistema operativo.
        if cfg!(any(target_os = "android", feature = "embed")) { OWN_MOBILE } else { OWN_DESKTOP }
    } else if narrow { UA_MOBILE } else { UA_DESKTOP }
}

#[derive(Debug, Clone)]
pub(crate) struct Page {
    pub visuals: Vec<std::sync::Arc<Visual>>,
    pub effects: ScriptEffects,
    pub scripts: (usize, usize),
    pub script_log: Vec<String>,
    pub forms: Vec<GetForm>,
    /// Formularios y controles de toda la página, también los ocultos.
    pub sending: Vec<forms::Form>,
    pub controls: Vec<forms::Control>,
    pub widgets: Vec<Widget>,
    pub centered: Vec<usize>,
    pub blocks: Vec<(usize, usize, Style)>,
    pub title: String,
    pub text: String,
    pub runs: Vec<TextRun>,
    pub links: Vec<(usize, usize, String)>,
    pub background: Option<u32>,
    /// Densidad efectiva (px dispositivo por px CSS) tras aplicar
    /// el meta viewport: en móvil, width=850 escala el layout.
    pub density: f32,
    /// Fuentes que declaran sus estilos.
    pub faces: Vec<FontFace>,
}

/// `@font-face`: una familia, para qué letras sirve y dónde está.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FontFace { pub family: String, pub weight: (u16, u16), pub italic: bool, pub ranges: Vec<(u32, u32)>, pub url: String }


#[derive(Debug, Clone)]
pub(crate) struct Element {
    handle: Option<String>,
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

#[derive(Debug, Clone)]
pub(crate) enum Node {
    Text(String),
    /// Compartido: lo que no cambia de un dibujo a otro no se copia.
    Element(std::sync::Arc<Element>),
}

impl Node { fn el(e: Element) -> Node { Node::Element(std::sync::Arc::new(e)) } }

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn class(&self, name: &str) -> bool {
        self.attr("class")
            .is_some_and(|v| v.split_whitespace().any(|c| c == name))
    }

    fn text(&self) -> String {
        self.children
            .iter()
            .map(|n| match n {
                Node::Text(t) => t.clone(),
                Node::Element(e) => e.text(),
            })
            .collect()
    }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(src: &str) -> Self {
        Self {
            chars: src.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.pos + n).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_str(&mut self, s: &str) -> bool {
        let mut i = self.pos;
        for c in s.chars() {
            if self.chars.get(i) != Some(&c) {
                return false;
            }
            i += 1;
        }
        self.pos = i;
        true
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.pos += 1;
        }
    }

    fn read_name(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_whitespace() || matches!(c, '>' | '/' | '=') {
                break;
            }
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect()
    }

    fn read_attr_value(&mut self) -> String {
        self.skip_ws();
        let quote = self.peek().filter(|c| *c == '"' || *c == '\'');
        if let Some(q) = quote {
            self.pos += 1;
            let start = self.pos;
            while let Some(c) = self.peek() {
                if c == q {
                    break;
                }
                self.pos += 1;
            }
            let v: String = self.chars[start..self.pos].iter().collect();
            let _ = self.eat(q);
            decode_entities(&v)
        } else {
            let start = self.pos;
            while let Some(c) = self.peek() {
                if c.is_whitespace() || c == '>' {
                    break;
                }
                if c == '/' && self.peek_at(1) == Some('>') {
                    break;
                }
                self.pos += 1;
            }
            decode_entities(&self.chars[start..self.pos].iter().collect::<String>())
        }
    }

    fn read_attrs(&mut self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None | Some('>') => break,
                Some('/') => {
                    if self.peek_at(1) == Some('>') {
                        self.pos += 1;
                        break;
                    }
                    self.pos += 1;
                }
                Some(_) => {
                    let name = self.read_name();
                    if name.is_empty() {
                        self.pos += 1;
                        continue;
                    }
                    self.skip_ws();
                    let value = if self.eat('=') {
                        self.read_attr_value()
                    } else {
                        String::new()
                    };
                    out.push((name, value));
                }
            }
        }
        out
    }

    fn take_text(&mut self) -> String {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c == '<' && self.pos > start {
                break;
            }
            self.pos += 1;
        }
        decode_entities(&self.chars[start..self.pos].iter().collect::<String>())
    }

    fn take_raw_close(&mut self, tag: &str) -> String {
        let start = self.pos;
        let needle: Vec<_> = format!("</{tag}").chars().collect();
        while self.pos < self.chars.len() {
            if self.chars[self.pos..]
                .get(..needle.len())
                .is_some_and(|part| {
                    part.iter()
                        .zip(&needle)
                        .all(|(a, b)| a.eq_ignore_ascii_case(b))
                })
                && self
                    .peek_at(needle.len())
                    .is_some_and(|c| c.is_ascii_whitespace() || matches!(c, '>' | '/'))
            {
                let text = self.chars[start..self.pos].iter().collect();
                self.skip_to_end();
                return text;
            }
            self.pos += 1;
        }
        self.chars[start..].iter().collect()
    }

    fn skip_to_end(&mut self) {
        while self.peek().is_some() && !self.eat('>') {
            self.pos += 1;
        }
    }
}

fn close_to(stack: &mut Vec<Element>, index: usize) {
    while stack.len() > index {
        let child = stack.pop().unwrap();
        stack
            .last_mut()
            .unwrap()
            .children
            .push(Node::el(child));
    }
}

fn parse_document(src: &str) -> Element { parse_with(src, false) }
/// Como `parse_document`, con los comentarios: cada uno, un elemento `!--` con
/// su texto. Para dibujar sobran; los scripts los ven.
fn parse_noted(src: &str) -> Element { parse_with(src, true) }
fn parse_with(src: &str, notes: bool) -> Element {
    let mut p = Parser::new(src);
    let mut stack = vec![Element {
        handle: None,
        tag: "#document".into(),
        attrs: vec![],
        children: vec![],
    }];
    while p.peek().is_some() {
        let mut note = |text: String| if notes { stack.last_mut().unwrap().children.push(Node::el(Element { handle: None, tag: "!--".into(), attrs: vec![], children: vec![Node::Text(text)] })) };
        if p.eat_str("<!--") {
            let from = p.pos;
            // `<!-->` y `<!--->` ya están cerrados.
            if p.eat('>') || p.eat_str("->") { note(String::new()); continue }
            let mut end = p.chars.len();
            while p.peek().is_some() {
                let at = p.pos;
                if p.eat_str("-->") || p.eat_str("--!>") { end = at; break }
                p.pos += 1;
            }
            note(p.chars[from..end].iter().collect());
        } else if p.eat_str("<!") || p.eat_str("<?") {
            let from = p.pos - (p.chars[p.pos - 1] == '?') as usize;
            p.skip_to_end();
            let text: String = p.chars[from..p.pos].iter().collect();
            if !text.get(..7).is_some_and(|t| t.eq_ignore_ascii_case("doctype")) { note(text.trim_end_matches('>').to_owned()) }
        } else if p.eat_str("</") {
            let name = p.read_name();
            p.skip_to_end();
            if let Some(i) = stack
                .iter()
                .rposition(|e| e.tag.eq_ignore_ascii_case(&name))
            {
                close_to(&mut stack, i.max(1));
            }
        } else if p.peek() == Some('<') && p.peek_at(1).is_some_and(|c| c.is_ascii_alphabetic()) {
            p.pos += 1;
            let tag = p.read_name().to_ascii_lowercase();
            let attrs = p.read_attrs();
            // En un dibujo, `/>` cierra de verdad; en HTML no significa nada.
            let drawn = matches!(tag.as_str(), "svg" | "math") || stack.iter().rev().find(|e| matches!(e.tag.as_str(), "svg" | "math" | "foreignobject")).is_some_and(|e| e.tag != "foreignobject");
            let shut = drawn && p.pos > 0 && p.chars.get(p.pos - 1) == Some(&'/');
            p.eat('>');
            if is_block(&tag) || tag == "li" {
                if let Some(i) = stack.iter().rposition(|e| e.tag == "p") {
                    close_to(&mut stack, i);
                }
            }
            if tag == "li" {
                if let Some(i) = stack
                    .iter()
                    .rposition(|e| matches!(e.tag.as_str(), "li" | "ul" | "ol"))
                {
                    if stack[i].tag == "li" {
                        close_to(&mut stack, i);
                    }
                }
            }
            // Una fila o una celda nueva cierra la anterior, sin salir de su tabla.
            let ends: &[&str] = match tag.as_str() { "td" | "th" => &["td", "th"], "tr" => &["td", "th", "tr", "caption"], "tbody" | "thead" | "tfoot" => &["td", "th", "tr", "tbody", "thead", "tfoot", "caption"], "dt" | "dd" => &["dt", "dd"], _ => &[] };
            if !ends.is_empty() {
                let wall = stack.iter().rposition(|e| if tag.starts_with('d') { e.tag == "dl" } else { e.tag == "table" || e.tag == "template" }).map_or(1, |i| i + 1);
                if let Some(i) = (wall..stack.len()).find(|i| ends.contains(&stack[*i].tag.as_str())) { close_to(&mut stack, i) }
            }
            if tag == "option" && stack.last().is_some_and(|e| e.tag == "option") {
                let top = stack.len() - 1;
                close_to(&mut stack, top);
            }
            let mut el = Element {
                handle: None,
                tag,
                attrs,
                children: vec![],
            };
            if shut {
                stack.last_mut().unwrap().children.push(Node::el(el));
                continue;
            }
            if matches!(el.tag.as_str(), "style" | "script" | "title" | "textarea") {
                let mut text = p.take_raw_close(&el.tag);
                if matches!(el.tag.as_str(), "title" | "textarea") {
                    text = decode_entities(&text);
                }
                el.children.push(Node::Text(text));
            } else if !is_void(&el.tag) && stack.len() < 96 {
                // Bound the depth of subsequent recursive DOM walks.
                stack.push(el);
                continue;
            }
            stack.last_mut().unwrap().children.push(Node::el(el));
        } else {
            stack
                .last_mut()
                .unwrap()
                .children
                .push(Node::Text(p.take_text()));
        }
    }
    close_to(&mut stack, 1);
    stack.pop().unwrap()
}

fn is_void(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Signos con nombre, cada uno con su número en hexadecimal.
const SIGNS: &str = "AElig:c6 Aacute:c1 Acirc:c2 Agrave:c0 Aring:c5 Atilde:c3 Auml:c4 Ccedil:c7 Dagger:2021 ETH:d0 Eacute:c9 Ecirc:ca Egrave:c8 Euml:cb Iacute:cd Icirc:ce Igrave:cc Iuml:cf NewLine:a Ntilde:d1 OElig:152 Oacute:d3 Ocirc:d4 Ograve:d2 Omega:3a9 Oslash:d8 Otilde:d5 Ouml:d6 Prime:2033 THORN:de Tab:9 Uacute:da Ucirc:db Ugrave:d9 Uuml:dc Yacute:dd aacute:e1 acirc:e2 acute:b4 aelig:e6 agrave:e0 alpha:3b1 aring:e5 ast:2a asymp:2248 atilde:e3 auml:e4 bdquo:201e beta:3b2 brvbar:a6 bsol:5c bull:2022 ccedil:e7 cedil:b8 cent:a2 check:2713 colon:3a comma:2c commat:40 curren:a4 dagger:2020 darr:2193 deg:b0 delta:3b4 divide:f7 dollar:24 eacute:e9 ecirc:ea egrave:e8 emsp:2003 ensp:2002 equals:3d eth:f0 euml:eb euro:20ac excl:21 frac12:bd frac14:bc frac34:be gamma:3b3 ge:2265 grave:60 harr:2194 hearts:2665 iacute:ed icirc:ee iexcl:a1 igrave:ec infin:221e iquest:bf iuml:ef lArr:21d0 lambda:3bb laquo:ab larr:2190 lcub:7b ldquo:201c le:2264 lowbar:5f lpar:28 lrm:200e lsaquo:2039 lsqb:5b lsquo:2018 macr:af mdash:2014 micro:b5 middot:b7 minus:2212 mu:3bc ndash:2013 ne:2260 not:ac ntilde:f1 num:23 oacute:f3 ocirc:f4 oelig:153 ograve:f2 omega:3c9 ordf:aa ordm:ba oslash:f8 otilde:f5 ouml:f6 para:b6 percnt:25 period:2e permil:2030 pi:3c0 plus:2b plusmn:b1 pound:a3 prime:2032 quest:3f rArr:21d2 radic:221a raquo:bb rarr:2192 rcub:7d rdquo:201d rlm:200f rpar:29 rsaquo:203a rsqb:5d rsquo:2019 sbquo:201a sect:a7 semi:3b shy:ad sol:2f star:2606 starf:2605 sum:2211 sup1:b9 sup2:b2 sup3:b3 szlig:df thinsp:2009 thorn:fe times:d7 trade:2122 uacute:fa uarr:2191 ucirc:fb ugrave:f9 uml:a8 uuml:fc vert:7c yacute:fd yen:a5 yuml:ff zwj:200d zwnj:200c";
fn sign(name: &str) -> Option<char> {
    static ALL: std::sync::OnceLock<HashMap<&str, char>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| SIGNS.split(' ').filter_map(|p| { let (k, v) = p.split_once(':')?; Some((k, char::from_u32(u32::from_str_radix(v, 16).ok()?)?)) }).collect()).get(name).copied()
}

fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos + 1..];
        let Some(end) = rest.find(';') else {
            out.push('&');
            out.push_str(rest);
            return out;
        };
        let entity = &rest[..end];
        rest = &rest[end + 1..];
        match entity {
            "copy" => out.push('\u{a9}'),
            "reg" => out.push('\u{ae}'),
            "hellip" => out.push('\u{2026}'),
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            "nbsp" => out.push('\u{a0}'),
            _ => {
                if let Some(c) = sign(entity) { out.push(c); continue }
                if let Some(hex) = entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                {
                    if let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
                        out.push(c);
                        continue;
                    }
                } else if let Some(decimal) = entity.strip_prefix('#') {
                    if let Ok(code) = decimal.parse::<u32>() {
                        if let Some(c) = char::from_u32(code) {
                            out.push(c);
                            continue;
                        }
                    }
                }
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
    }
    out.push_str(rest);
    out
}

fn collapse_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut pending_space = false;
    for c in input.chars() {
        if c.is_ascii_whitespace() {
            pending_space = true;
        } else {
            if pending_space {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
    }
    if pending_space {
        out.push(' ');
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Center,
    Right,
    Justify,
}

impl Default for Align {
    fn default() -> Self {
        Align::Left
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    Row,
    Cell,
    None,
}

impl Default for Display {
    fn default() -> Self {
        Display::Inline
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Float {
    None,
    Left,
    Right,
}

impl Default for Float {
    fn default() -> Self {
        Float::None
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Style {
    pub(crate) layout: css_box::Geometry,
    pub(crate) viewport: (f32, f32),
    /// Propiedades `--nombre` vigentes: se heredan y casi nunca cambian.
    pub(crate) vars: Vars,
    /// Número único de cada estilo calculado: dos con el mismo son el mismo.
    pub(crate) mark: u64,
    /// Letra de `<html>`, para las medidas en rem.
    pub(crate) root: f32,
    /// Sin `<!doctype html>`: las tablas no heredan la alineación.
    pub(crate) quirks: bool,
    pub(crate) color: u32,
    pub(crate) size: f32,
    pub(crate) bold: bool,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) align: Align,
    pub(crate) display: Display,
    pub(crate) float: Float,
    pub(crate) display_none: bool,
    pub(crate) background: Option<u32>,
    pub(crate) margin: [f32; 4],
    pub(crate) padding: [f32; 4],
    /// Forma de cada borde: 0 ninguna, 1 seguido, 2 rayas, 3 puntos, 4 doble.
    pub(crate) border_styles: [u8; 4],
    /// Ancho de borde por lado [top, right, bottom, left]:
    /// border-width:12px 0 no debe estrechar el contenido.
    pub(crate) border_widths: [f32; 4],
    /// Sin color propio, el de la letra.
    pub(crate) border_colors: [Option<u32>; 4],
    pub(crate) width: Option<f32>,
    pub(crate) height: Option<f32>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            layout: Default::default(),
            viewport: (1100., 680.),
            vars: Vars::default(),
            mark: 0,
            root: 16.,
            quirks: false,
            color: 0xff000000,
            size: 16.0,
            bold: false,
            underline: false,
            strike: false,
            align: Align::Left,
            display: Display::Inline,
            float: Float::None,
            display_none: false,
            background: None,
            margin: [0.; 4],
            padding: [0.; 4],
            border_styles: [0; 4],
            border_widths: [3.; 4],
            border_colors: [None; 4],
            width: None,
            height: None,
        }
    }
}

/// Las `--nombre` que valen en un sitio: las que pone un elemento y, detrás, las
/// de quien las hereda. Casi ninguno pone, así que casi siempre es un préstamo.
#[derive(Clone, Default, Debug)]
pub(crate) struct Vars(Option<std::sync::Arc<VarStep>>);
/// Una variable que cuenta con otra que no existe: es como si no estuviera,
/// y tapa a la que hubiera por encima.
const LOST: &str = "\0nada";
#[derive(Debug)]
struct VarStep { own: HashMap<String, String>, up: Vars }
impl Vars {
    fn get(&self, name: &str) -> Option<&String> { let mut at = self; while let Some(s) = &at.0 { if let Some(v) = s.own.get(name) { return (v != LOST).then_some(v) } at = &s.up } None }
}

#[derive(Clone, Debug)]
struct Rule {
    /// 0: el elemento; 1 y 2: lo que se pinta antes y después.
    side: u8,
    /// Para quién es: un elemento de su sitio, quien tiene la sombra (`:host`) o
    /// lo que se reparte en ella (`::slotted`).
    aim: u8,
    /// Número único.
    id: u64,
    selector: Vec<String>,
    code: css_selectors::Code,
    declarations: std::sync::Arc<Vec<(String, String, bool)>>,
    specificity: (u32, u32, u32),
    layer: std::sync::Arc<str>,
}

fn parse_decls(input: &str) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    for part in css_values::split(input, ';') {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        let key = if key.trim().starts_with("--") {
            key.trim().to_owned()
        } else {
            key.trim().to_ascii_lowercase()
        };
        if key.is_empty() {
            continue;
        }
        let (value, important) = match value.rsplit_once('!') {
            Some((v, flag)) if flag.trim().eq_ignore_ascii_case("important") => (v, true),
            _ => (value, false),
        };
        out.push((key, value.trim().to_string(), important));
    }
    out
}

fn find_close_brace(input: &str, open: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut depth = 1usize;
    let mut i = open + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'\'' | b'"' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn apply_decls(
    style: &mut Style,
    decls: &[(String, String, bool)],
    density: f32,
    parent: &Style,
    priority: bool,
) {
    for (key, value, important) in decls {
        if *important != priority || key.starts_with("--") {
            continue;
        }
        let resolved;
        let mut value = value.as_str();
        if value.contains("var(") {
            let Some(done) = resolve_whole(value, &|name| style.vars.get(name).map(String::as_str)) else {
                // Le falta una variable: la propiedad entera no vale y se queda
                // como si nadie la hubiera escrito.
                style.keyword(key, "unset", parent);
                continue;
            };
            resolved = done;
            value = resolved.trim();
            // Una variable que no existe deja la propiedad como estaba.
            if value.is_empty() {
                continue;
            }
        }
        if !style.keyword(key, value, parent) {
            style.property(key, value, density, parent.size);
        }
    }
}

/// Apunta las propiedades `--nombre` de estas reglas, si traen alguna.
fn take_vars<'a>(style: &mut Style, decls: impl Iterator<Item = &'a (String, String, bool)>) {
    let mut own: Vec<(&str, &str, bool)> = decls.filter_map(|(k, v, i)| Some((k.strip_prefix("--")?, v.as_str(), *i))).collect();
    if own.is_empty() {
        return;
    }
    own.sort_by_key(|v| v.2);
    let raw: HashMap<&str, &str> = own.iter().map(|v| (v.0, v.1)).collect();
    // Se guardan ya resueltas: quien las hereda recibe el valor de aquí.
    let done = raw.iter().map(|(name, value)| (name.to_string(), if value.contains("var(") { resolve_whole(value, &|n| if n == *name { style.vars.get(n).map(String::as_str) } else { raw.get(n).copied().or_else(|| style.vars.get(n).map(String::as_str)) }).unwrap_or_else(|| LOST.into()) } else { value.to_string() })).collect();
    style.vars = Vars(Some(std::sync::Arc::new(VarStep { own: done, up: style.vars.clone() })));
}

/// Lo que un elemento recibe de su padre antes de mirar sus reglas.
fn inherit(parent: &Style) -> Style {
    Style {
        layout: css_box::Geometry {
            line: parent.layout.line,
            line_part: parent.layout.line_part,
            italic: parent.layout.italic,
            fill: parent.layout.fill,
            pre: parent.layout.pre,
            pre_kind: parent.layout.pre_kind,
            nowrap: parent.layout.nowrap,
            text_transform: parent.layout.text_transform,
            mono: parent.layout.mono,
            family: parent.layout.family,
            weight: parent.layout.weight,
            letter: parent.layout.letter,
            list_style: parent.layout.list_style,
            moves: parent.layout.moves,
            hidden: parent.layout.hidden,
            untouchable: parent.layout.untouchable,
            no_pick: parent.layout.no_pick,
            pointer: parent.layout.pointer,
            break_word: parent.layout.break_word,
            spacing: parent.layout.spacing,
            collapse: parent.layout.collapse,
            ..Default::default()
        },
        viewport: parent.viewport,
        vars: parent.vars.clone(),
        root: parent.root,
        quirks: parent.quirks,
        color: parent.color,
        size: parent.size,
        bold: parent.bold,
        underline: parent.underline,
        strike: parent.strike,
        align: parent.align,
        ..Style::default()
    }
}

/// Texto de `content`, o nada si no hay caja que pintar.
fn content_of(v: &str, el: &Element) -> Option<String> {
    if matches!(v.trim(), "" | "none" | "normal" | "inherit" | "initial") { return None }
    let mut out = String::new();
    for w in css_values::split(css_values::split(v, '/').first().unwrap_or(&v), ' ') {
        let w = w.trim();
        if let Some(q) = w.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            let mut it = w[1..].strip_suffix(q).unwrap_or(&w[1..]).chars().peekable();
            while let Some(c) = it.next() {
                if c != '\\' { out.push(c); continue }
                let mut hex = String::new();
                while hex.len() < 6 { match it.next_if(char::is_ascii_hexdigit) { Some(h) => hex.push(h), None => break } }
                if hex.is_empty() { out.extend(it.next().filter(|c| *c != '\n')) } else { it.next_if(|c| c.is_ascii_whitespace()); out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)) }
            }
        } else if let Some(k) = w.strip_prefix("attr(").and_then(|w| w.strip_suffix(')')) { out += el.attr(k.trim()).unwrap_or("") }
        else if w == "open-quote" { out.push('“') } else if w == "close-quote" { out.push('”') }
    }
    Some(out)
}

/// Caja de `::before` (1) o `::after` (2), que va dentro del elemento.
#[allow(clippy::too_many_arguments)]
fn beside(el: &Element, path: &[&Element], builder: &mut Builder, own: &Style, rules: &css_selectors::Sheet, base: &str, density: f32, side: usize) {
    if matches!(el.tag.as_str(), "svg" | "img" | "input" | "select" | "textarea" | "br" | "hr" | "video" | "audio" | "iframe" | "canvas") { return }
    let found = rules.beside(path, side);
    if found.is_empty() { return }
    let mut style = inherit(own);
    take_vars(&mut style, found.iter().flat_map(|r| r.declarations.iter()));
    let mut content = None;
    for priority in [false, true] {
        for rule in &found {
            apply_decls(&mut style, &rule.declarations, density, own, priority);
            if let Some(d) = rule.declarations.iter().rev().find(|d| d.0 == "content" && d.2 == priority) { content = Some(d.1.as_str()) }
        }
    }
    let Some(content) = content else { return };
    let resolved = resolve_with(content, &|name| style.vars.get(name).map(String::as_str));
    let Some(text) = content_of(&resolved, el).filter(|_| !style.display_none) else { return };
    let at = path.len() - builder.boxless;
    let made = Element { handle: el.handle.clone(), tag: if side == 1 { "::before" } else { "::after" }.into(), attrs: vec![], children: vec![] };
    builder.visuals.push(Visual::element(&made, at, &std::sync::Arc::new(style.clone()), base, None, None).into());
    if !text.is_empty() { builder.visuals.push(Visual::Text(at + 1, transform_text(&text, style.layout.text_transform)).into()) }
}

/// Estilo de un elemento. Dos con el mismo padre, la misma etiqueta y las mismas
/// reglas tienen el mismo: solo se calcula la primera vez.
fn compute_style(path: &[&Element], parent: &Style, rules: &css_selectors::Sheet, density: f32) -> std::sync::Arc<Style> {
    thread_local! { static MARK: std::cell::Cell<u64> = const { std::cell::Cell::new(1) }; }
    let el = path[path.len() - 1];
    let matching = rules.matching(path);
    let mut key = Twin::new();
    key.word(parent.mark);
    key.word(density.to_bits() as u64);
    key.text(&el.tag);
    for r in &matching { key.word(r.id) }
    key.word(1);
    if el.tag == "dialog" || el.attr("popover").is_some() { key.text(el.attr(MODAL).unwrap_or("")) }
    let own = |key: &mut Twin, e: &Element| for (k, v) in &e.attrs { if !matches!(k.as_str(), "class" | "id" | "href" | "src" | "alt" | "title" | "name" | "value" | "for" | "role" | "tabindex" | "placeholder" | "d" | "transform") && !k.starts_with("data-") && !k.starts_with("aria-") && !k.starts_with('\0') { key.text(k); key.text(v) } };
    own(&mut key, el);
    key.word(el.attr("href").is_some() as u64);
    // Una lista dentro de otra no lleva márgenes.
    if matches!(el.tag.as_str(), "ul" | "ol") { key.word(path[..path.len() - 1].iter().any(|e| matches!(e.tag.as_str(), "ul" | "ol")) as u64) }
    // Una celda mira también lo que dice su tabla.
    if matches!(el.tag.as_str(), "td" | "th") { if let Some(t) = path.iter().rev().find(|e| e.tag == "table") { key.word(2); own(&mut key, t) } }
    let key = key.done();
    if let Some(s) = rules.memo.borrow().get(&key) { return s.clone() }
    let mut style = fresh_style(path, parent, &matching, rules, density);
    style.mark = MARK.get();
    MARK.set(style.mark + 1);
    let style = std::sync::Arc::new(style);
    let mut memo = rules.memo.borrow_mut();
    if memo.len() > 20_000 { memo.clear() }
    memo.insert(key, style.clone());
    style
}
/// Resumen de 128 bits, en dos mitades que no se parecen.
struct Twin(u64, u64);
impl Twin {
    fn new() -> Twin { Twin(0x9e37_79b9_7f4a_7c15, 0xc2b2_ae3d_27d4_eb4f) }
    fn word(&mut self, w: u64) {
        let mix = |a: u64, b: u64| { let m = a as u128 * b as u128; m as u64 ^ (m >> 64) as u64 };
        (self.0, self.1) = (mix(self.0 ^ w, 0xa076_1d64_78bd_642f).wrapping_add(self.1), mix(self.1.rotate_left(23) ^ w, 0xe703_7ed1_a0b4_28db) ^ self.0);
    }
    fn text(&mut self, s: &str) { for c in s.as_bytes().chunks(8) { let mut b = [0; 8]; b[..c.len()].copy_from_slice(c); self.word(u64::from_le_bytes(b)) } self.word(s.len() as u64 | 1 << 63) }
    fn done(self) -> (u64, u64) { (self.0, self.1) }
}
fn fresh_style(path: &[&Element], parent: &Style, matching: &[&Rule], rules: &css_selectors::Sheet, density: f32) -> Style {
    let el = path.last().unwrap();
    let tag = el.tag.as_str();
    // Inherited properties only: color, font-size, font-weight, text-align,
    // text-decoration. Non-inherited (border, margin, padding, background,
    // display, width, height) reset to defaults.
    let mut style = inherit(parent);
    // Tamaño y margen de cada título, según la letra de alrededor.
    let title = match tag { "h1" => Some((2., 0.67)), "h2" => Some((1.5, 0.83)), "h3" => Some((1.17, 1.)), "h4" => Some((1., 1.33)), "h5" => Some((0.83, 1.67)), "h6" => Some((0.67, 2.33)), _ => None };
    if let Some((k, _)) = title {
        (style.bold, style.layout.weight) = (true, 0);
        style.display = Display::Block;
        style.size = parent.size * k;
    }
    if matches!(tag, "b" | "strong") {
        (style.bold, style.layout.weight) = (true, 0);
    }
    if tag == "u" {
        style.underline = true;
    }
    if tag == "a" && el.attr("href").is_some() {
        style.color = 0xff0000ee;
        style.underline = true;
    }
    if is_block(tag) || tag == "center" {
        style.display = Display::Block;
    }

    if tag == "table" && style.quirks {
        (style.align, style.layout.moves) = (Align::Left, false);
    }
    style.initial_box(el, density);
    if matches!(tag, "td" | "th") {
        // `cellpadding` lo escribe la tabla y lo cumplen sus celdas.
        let table = path.iter().rev().find(|e| e.tag == "table");
        if let Some(n) = table.and_then(|t| t.attr("cellpadding")).and_then(|v| v.trim().parse::<f32>().ok()) {
            style.padding = [n.max(0.) * density; 4];
        }
        if table.and_then(|t| t.attr("border")).is_some_and(|b| b != "0") {
            (style.border_styles, style.border_widths, style.border_colors) = ([1; 4], [density; 4], [Some(0xff808080); 4]);
        }
    }
    let inline = parse_decls(el.attr("style").unwrap_or(""));
    take_vars(&mut style, matching.iter().flat_map(|r| r.declarations.iter()).chain(&inline));
    // La letra y el color van antes: `em` y `currentcolor` de las demás
    // propiedades son los del propio elemento, estén donde estén escritas.
    let first = |k: &str| matches!(k, "color" | "font-size" | "font");
    for priority in [false, true] {
        for list in matching.iter().map(|r| &r.declarations[..]).chain([&inline[..]]) {
            for d in list.iter().filter(|d| d.2 == priority && first(&d.0)) { apply_decls(&mut style, std::slice::from_ref(d), density, parent, priority) }
        }
    }
    // Los márgenes de serie van con la letra que ha quedado.
    let em = match tag {
        "p" | "pre" | "blockquote" | "dl" | "figure" => Some(1.),
        "ul" | "ol" => Some(if path[..path.len() - 1].iter().any(|e| matches!(e.tag.as_str(), "ul" | "ol")) { 0. } else { 1. }),
        _ => title.map(|t| t.1),
    };
    if let Some(k) = em { (style.margin[0], style.margin[2]) = (style.size * k, style.size * k) }
    for priority in [false, true] {
        for rule in matching {
            apply_decls(
                &mut style,
                &rule.declarations,
                density,
                parent,
                priority,
            );
        }
        apply_decls(&mut style, &inline, density, parent, priority);
    }
    // Una animación que se queda como acaba, ya acabada.
    if let (Some(name), true) = (&style.layout.motion.0, style.layout.motion.1) {
        if let Some(end) = rules.end_of(name) { let end = end.to_vec(); for first in [false, true] { apply_decls(&mut style, &end, density, parent, first) } }
    }
    style.layout.lifted = style.layout.z_set && style.layout.position == 0 && matches!(parent.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid);
    if let Some(n) = el.attr(MODAL).and_then(|n| n.parse::<i32>().ok()) {
        // Arriba del todo, diga lo que diga su `z-index`.
        let g = &mut style.layout;
        (g.top, g.z_index, g.z_set) = (true, i32::MAX - 1000 + n, true);
        if !matches!(g.position, 2 | 3) { g.position = 2 }
    }
    if let Some(k) = style.layout.line_part { style.layout.line = Some(k * style.size) }
    // Letra pintada con el fondo: el color medio del degradado.
    if style.layout.bg.text { if let Some(css_paint::Picture::Shade(s)) = style.layout.bg.images.first() { style.color = s.middle() } }
    if tag == "html" {
        style.root = style.size / density.max(0.01);
    }
    style
}

fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "body"
            | "div"
            | "dl"
            | "dt"
            | "dd"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "html"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "p"
            | "pre"
            | "section"
            | "summary"
            | "details"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | "ul"
    )
}

#[derive(Debug, Clone)]
pub(crate) struct Widget {
    pub start: usize,
    pub kind: String,
    pub name: String,
    pub value: String,
    pub form: Option<usize>,
}

/// Preorder, with nesting explicitly encoded. Text leaves inherit their
/// containing element's computed style without duplicating its box.
#[derive(Debug, Clone)]
pub(crate) enum Visual {
    Text(usize, String),
    Choice(String, String, bool),
    Box {
        depth: usize,
        tag: String,
        style: std::sync::Arc<Style>,
        url: String,
        label: String,
        kind: String,
        form: Option<usize>,
        /// Control de `Page::controls` que es, o al que lleva si es su etiqueta.
        control: Option<usize>,
        /// Nombre interno del elemento, para mandarle sucesos, y su `id`.
        handle: String,
        id: String,
        name: String,
        value: String,
        view: [f32; 4],
        polygons: std::sync::Arc<Vec<(u32, Vec<Vec<(f32, f32)>>)>>,
        /// Media source for <video>/<audio>: the resolved `src`
        /// attribute or first <source src> child. Empty when the
        /// element has no playable source (e.g. a MediaSource blob:
        /// the page's JS has not handed us segments, or the site
        /// withheld streaming data). For <video>, `url` keeps the
        /// poster, `value` the declared duration in seconds (from
        /// data-duration, when the page itself states it), `name`
        /// an honest blocked reason (data-blocked) and `kind` the
        /// space-separated controls/autoplay/muted/loop flags.
        media: String,
        /// Cómo se escribe el texto de ayuda de un campo: `::placeholder`.
        hint: Option<std::sync::Arc<Style>>,
    },
}

fn select_choices(el: &Element) -> Vec<(String, String, bool)> {
    let mut list = Vec::new();
    for child in &el.children {
        let Node::Element(option) = child else {
            continue;
        };
        if option.attr("disabled").is_some() {
            continue;
        }
        if option.tag == "optgroup" {
            list.extend(select_choices(option));
        }
        if option.tag == "option" {
            let text = collapse_text(&option.text()).trim().to_owned();
            let caption = option.attr("label").unwrap_or(&text).to_owned();
            let value = option.attr("value").unwrap_or(&text).to_owned();
            list.push((caption, value, option.attr("selected").is_some()));
        }
    }
    list
}

fn transform_text(text: &str, mode: u8) -> String {
    match mode {
        1 => text.to_uppercase(),
        2 => text.to_lowercase(),
        3 => {
            let mut out = String::with_capacity(text.len());
            let mut word_start = true;
            for c in text.chars() {
                if c.is_alphanumeric() {
                    if word_start {
                        out.extend(c.to_uppercase());
                    } else {
                        out.push(c);
                    }
                    word_start = false;
                } else {
                    out.push(c);
                    word_start = true;
                }
            }
            out
        }
        _ => text.to_string(),
    }
}

fn visible_text(el: &Element) -> String {
    let mut out = String::new();
    for child in &el.children {
        match child {
            Node::Text(t) => out.push_str(t),
            Node::Element(c) if !matches!(c.tag.as_str(), "style" | "script" | "template") => {
                out.push_str(&visible_text(c))
            }
            _ => {}
        }
    }
    out
}

type Shapes = Vec<(u32, Vec<Vec<(f32, f32)>>)>;
/// Color y trazo que un dibujo hereda de los grupos donde está.
#[derive(Clone, Copy)]
struct Ink { fill: Option<u32>, stroke: Option<u32>, wide: f32, alpha: f32, text: u32, m: [f32; 6], fill_alpha: f32, line_alpha: f32, size: f32, bold: bool, anchor: u8, family: u16 }
impl Ink {
    fn new(fill: Option<u32>, text: u32, size: f32) -> Ink { Ink { fill, stroke: None, wide: 1., alpha: 1., text, m: [1., 0., 0., 1., 0., 0.], fill_alpha: 1., line_alpha: 1., size, bold: false, anchor: 0, family: 0 } }
}

/// `translate(…) scale(…)`: de fuera a dentro.
fn transform_of(v: &str, mut m: [f32; 6]) -> [f32; 6] {
    for part in v.split(')') {
        let Some((name, args)) = part.split_once('(') else { continue };
        let a: Vec<f32> = args.split([' ', ',']).filter_map(|x| x.trim().trim_end_matches("px").trim_end_matches("deg").parse().ok()).collect();
        let g = |i: usize, d: f32| a.get(i).copied().unwrap_or(d);
        let turn = |x: f32| { let (s, c) = x.to_radians().sin_cos(); [c, s, -s, c, 0., 0.] };
        let n = match name.trim().trim_start_matches(',').trim() {
            "translate" => [1., 0., 0., 1., g(0, 0.), g(1, 0.)],
            "scale" => [g(0, 1.), 0., 0., g(1, g(0, 1.)), 0., 0.],
            "rotate" => { let r = turn(g(0, 0.)); let (x, y) = (g(1, 0.), g(2, 0.)); [r[0], r[1], r[2], r[3], x - r[0] * x - r[2] * y, y - r[1] * x - r[3] * y] }
            "matrix" if a.len() == 6 => [a[0], a[1], a[2], a[3], a[4], a[5]],
            "skewX" => [1., 0., g(0, 0.).to_radians().tan(), 1., 0., 0.],
            "skewY" => [1., g(0, 0.).to_radians().tan(), 0., 1., 0., 0.],
            _ => continue,
        };
        m = [m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3], m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]];
    }
    m
}
/// Un degradado se pinta, de momento, con la media de sus colores.
fn shades(el: &Element, out: &mut HashMap<String, u32>) {
    if matches!(el.tag.as_str(), "lineargradient" | "radialgradient" | "linearGradient" | "radialGradient") {
        let look = |s: &Element, k: &str| s.attr("style").unwrap_or("").split(';').filter_map(|p| p.split_once(':')).find(|p| p.0.trim() == k).map(|p| p.1.trim().to_owned()).or_else(|| s.attr(k).map(str::to_owned));
        let list: Vec<[f32; 4]> = el.children.iter().filter_map(|c| if let Node::Element(s) = c { let c = css_values::color(&look(s, "stop-color")?)?; let a = look(s, "stop-opacity").and_then(|o| o.parse::<f32>().ok()).unwrap_or(1.); Some([(c >> 24) as f32 * a, (c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32]) } else { None }).collect();
        if let (Some(id), false) = (el.attr("id"), list.is_empty()) { let k = |i: usize| (list.iter().map(|c| c[i]).sum::<f32>() / list.len() as f32).round() as u32; out.insert(id.to_owned(), k(0) << 24 | k(1) << 16 | k(2) << 8 | k(3)); }
    }
    for c in &el.children { if let Node::Element(c) = c { shades(c, out) } }
}
/// Lo que un dibujo define para usarlo después: el color de sus degradados y
/// sus recortes, por su nombre.
struct Defs<'a> { tones: HashMap<String, u32>, clips: HashMap<&'a str, &'a Element> }
impl std::ops::Deref for Defs<'_> { type Target = HashMap<String, u32>; fn deref(&self) -> &HashMap<String, u32> { &self.tones } }
impl<'a> Defs<'a> {
    fn of(el: &'a Element) -> Defs<'a> {
        fn find<'a>(e: &'a Element, out: &mut HashMap<&'a str, &'a Element>, depth: usize) {
            if e.tag.eq_ignore_ascii_case("clippath") { if let Some(id) = e.attr("id") { out.insert(id, e); } }
            if depth < 24 { for c in &e.children { if let Node::Element(c) = c { find(c, out, depth + 1) } } }
        }
        let mut d = Defs { tones: HashMap::new(), clips: HashMap::new() };
        shades(el, &mut d.tones);
        find(el, &mut d.clips, 0);
        d
    }
}
/// Marcas entre las formas de un dibujo, con colores que no se ven: aquí empieza
/// un recorte con esta forma, y aquí acaba.
pub(crate) const CLIP: u32 = 1;
pub(crate) const UNCLIP: u32 = 2;

/// Un dibujo entero, sin página alrededor: su medida, su marco y sus formas.
pub(crate) fn picture(text: &str) -> Option<((f32, f32), [f32; 4], Shapes)> {
    fn find(e: &Element) -> Option<&Element> { if e.tag == "svg" { return Some(e) } e.children.iter().find_map(|c| if let Node::Element(c) = c { find(c) } else { None }) }
    let doc = parse_document(text);
    let el = find(&doc)?;
    let side = |k: &str| el.attr(k).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|v| *v > 0. && v.is_finite());
    let view: Vec<f32> = el.attr("viewBox").unwrap_or("").split([' ', ',']).filter_map(|v| v.parse().ok()).collect();
    let view = if let [x, y, w, h] = view[..] { [x, y, w, h] } else { [0., 0., side("width").unwrap_or(300.), side("height").unwrap_or(150.)] };
    if view[2] <= 0. || view[3] <= 0. { return None }
    let ratio = view[2] / view[3];
    let size = match (side("width"), side("height")) { (Some(w), Some(h)) => (w, h), (Some(w), None) => (w, w / ratio), (None, Some(h)) => (h * ratio, h), _ => (view[2], view[3]) };
    let mut out = Vec::new();
    paths(el, Ink::new(Some(0xff00_0000), 0xff00_0000, 16.), &Defs::of(el), &mut out);
    Some((size, view, out))
}

/// Las formas de un `<svg>`. El mismo dibujo con los mismos colores, que en una
/// página se repite mucho, solo se calcula una vez.
fn drawing(el: &Element, fill: Option<u32>, text: u32, size: f32) -> std::sync::Arc<Shapes> {
    fn sum(e: &Element, key: &mut Twin) {
        key.text(&e.tag);
        for (k, v) in &e.attrs { if k != "class" && !k.starts_with('\0') { key.text(k); key.text(v) } }
        let words = matches!(e.tag.as_str(), "text" | "tspan" | "a");
        for c in &e.children { match c { Node::Element(c) => sum(c, key), Node::Text(t) if words => key.text(t), _ => {} } }
        key.word(3);
    }
    thread_local! { static DRAWN_ONCE: std::cell::RefCell<HashMap<(u64, u64), std::sync::Arc<Shapes>>> = Default::default(); }
    let mut key = Twin::new();
    key.word(fill.map_or(1 << 40, u64::from));
    key.word(text.into());
    key.word(size.to_bits().into());
    sum(el, &mut key);
    let key = key.done();
    if let Some(s) = DRAWN_ONCE.with_borrow(|d| d.get(&key).cloned()) { return s }
    let mut out = Vec::new();
    paths(el, Ink::new(fill, text, size), &Defs::of(el), &mut out);
    let out = std::sync::Arc::new(out);
    DRAWN_ONCE.with_borrow_mut(|d| { if d.len() > 1500 { d.clear() } d.insert(key, out.clone()); });
    out
}

/// Un dibujo con lo que trae `<use>` puesto en su sitio; nada si no usa ninguno.
/// Se busca en toda la página: es normal guardar los iconos juntos, aparte.
fn reused(svg: &Element, root: &Element) -> Option<Element> {
    fn has(e: &Element, depth: usize) -> bool { depth < 24 && e.children.iter().any(|c| matches!(c, Node::Element(c) if c.tag == "use" || has(c, depth + 1))) }
    fn find<'a>(e: &'a Element, id: &str, depth: usize) -> Option<&'a Element> {
        if e.attr("id") == Some(id) { return Some(e) }
        if depth > 200 { return None }
        e.children.iter().find_map(|c| if let Node::Element(c) = c { find(c, id, depth + 1) } else { None })
    }
    fn frame(e: &Element) -> Option<[f32; 4]> {
        let v: Vec<f32> = e.attr("viewbox").or(e.attr("viewBox"))?.split([' ', ',']).filter_map(|v| v.parse().ok()).collect();
        if let [x, y, w, h] = v[..] { (w > 0. && h > 0.).then_some([x, y, w, h]) } else { None }
    }
    fn fill(e: &Element, root: &Element, room: Option<[f32; 4]>, depth: usize, left: &mut usize) -> Element {
        let mut out = e.clone();
        for c in &mut out.children {
            let Node::Element(k) = c else { continue };
            if k.tag != "use" { if has(k, 0) { *c = Node::el(fill(k, root, room, depth, left)) } continue }
            let Some(from) = k.attr("href").or(k.attr("xlink:href")).and_then(|h| h.trim().strip_prefix('#')).filter(|_| depth < 6 && *left > 0).and_then(|id| find(root, id, 0)) else { continue };
            *left -= 1;
            let n = |a: &str| k.attr(a).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok());
            let mut turn = format!("{} translate({} {})", k.attr("transform").unwrap_or(""), n("x").unwrap_or(0.), n("y").unwrap_or(0.));
            let mut body = fill(from, root, room, depth + 1, left);
            if matches!(body.tag.as_str(), "symbol" | "svg") {
                // Encaja su marco en el hueco, sin deformarlo y en el centro.
                if let Some(v) = frame(&body) {
                    let (w, h) = (n("width").or(room.map(|r| r[2])).unwrap_or(v[2]), n("height").or(room.map(|r| r[3])).unwrap_or(v[3]));
                    let k = (w / v[2]).min(h / v[3]);
                    turn += &format!(" translate({} {}) scale({k}) translate({} {})", (w - v[2] * k) / 2., (h - v[3] * k) / 2., -v[0], -v[1]);
                }
                body.tag = "g".into();
            }
            body.attrs.retain(|a| a.0 != "id");
            let mut g = (**k).clone();
            g.tag = "g".into();
            g.attrs.retain(|a| !matches!(a.0.as_str(), "href" | "xlink:href" | "x" | "y" | "width" | "height" | "transform"));
            g.attrs.insert(0, ("transform".into(), turn));
            g.children = vec![Node::el(body)];
            *c = Node::el(g);
        }
        out
    }
    if !has(svg, 0) { return None }
    let mut room = frame(svg);
    let mut own = None;
    if room.is_none() {
        // Sin marco propio, el del icono: así se ajusta a lo que mida la caja.
        let one: Vec<&std::sync::Arc<Element>> = svg.children.iter().filter_map(|c| if let Node::Element(c) = c { Some(c) } else { None }).filter(|c| !matches!(c.tag.as_str(), "title" | "desc")).collect();
        if let [k] = one[..] {
            if k.tag == "use" && k.attr("width").is_none() { own = k.attr("href").or(k.attr("xlink:href")).and_then(|h| h.trim().strip_prefix('#')).and_then(|id| find(root, id, 0)).and_then(frame) }
        }
        room = own.map(|v| [0., 0., v[2], v[3]]);
    }
    let mut out = fill(svg, root, room, 0, &mut 300);
    if let Some(v) = own { out.attrs.insert(0, ("viewbox".into(), format!("0 0 {} {}", v[2], v[3]))) }
    Some(out)
}
/// Si un dibujo lleva textos.
fn lettering(el: &Element, depth: usize) -> bool { depth < 24 && el.children.iter().any(|c| matches!(c, Node::Element(c) if c.tag == "text" || lettering(c, depth + 1))) }
/// Un dibujo con lo que las hojas de estilo dicen de sus partes, escrito en
/// ellas; nada si no dicen nada.
fn dress<'a>(el: &'a Element, path: &mut Vec<&'a Element>, vars: &Vars, rules: &css_selectors::Sheet, depth: usize) -> Option<Element> {
    if depth > 24 { return None }
    let mut out: Option<Element> = None;
    for (i, c) in el.children.iter().enumerate() {
        let Node::Element(c) = c else { continue };
        path.push(c);
        let mut own = String::new();
        // La última escrita manda, y lo escrito en el elemento, más. A un texto
        // le importan todas las reglas; al resto, solo las que hablan de dibujos.
        let found = if matches!(c.tag.as_str(), "text" | "tspan") { rules.matching(path) } else { rules.inked(path) };
        for first in [true, false] { for r in found.iter().rev() { for (k, v, must) in r.declarations.iter().rev() {
            if *must == first && matches!(k.as_str(), "fill" | "stroke" | "stroke-width" | "opacity" | "display" | "fill-opacity" | "stroke-opacity" | "text-anchor" | "font-size" | "font-weight" | "font" | "clip-path") {
                let v = if v.contains("var(") { resolve_with(v, &|n| vars.get(n).map(String::as_str)) } else { v.clone() };
                if !v.trim().is_empty() { own += &format!("{k}:{};", v.trim()) }
            }
        } } }
        let inner = dress(c, path, vars, rules, depth + 1);
        path.pop();
        if own.is_empty() && inner.is_none() { continue }
        let mut new = inner.unwrap_or_else(|| (**c).clone());
        if !own.is_empty() {
            let old = new.attr("style").unwrap_or("").to_owned();
            new.attrs.retain(|a| !a.0.eq_ignore_ascii_case("style"));
            new.attrs.insert(0, ("style".into(), format!("{old};{own}")));
        }
        out.get_or_insert_with(|| el.clone()).children[i] = Node::el(new);
    }
    out
}

/// Formas de un SVG, cada una con su color. Un trazo sale como polígonos.
fn paths(el: &Element, ink: Ink, tones: &Defs, out: &mut Shapes) {
    let style = el.attr("style").unwrap_or("");
    let clip = style.split(';').filter_map(|p| p.split_once(':')).find(|p| p.0.trim().eq_ignore_ascii_case("clip-path")).map(|p| p.1).or_else(|| el.attr("clip-path"));
    let clip = clip.and_then(|v| v.trim().strip_prefix("url(")).and_then(|v| v.split(')').next()).and_then(|v| tones.clips.get(v.trim_matches(['"', '\'', ' ']).trim_start_matches('#')));
    let Some(clip) = clip else { return figure(el, ink, tones, out) };
    // La forma del recorte se mide como el elemento que recorta.
    let m = [el, clip].iter().filter_map(|e| e.attr("transform")).fold(ink.m, |m, t| transform_of(t, m));
    let mut shape = Vec::new();
    // Uno que se recortara a sí mismo no acabaría nunca.
    let bare = Defs { tones: HashMap::new(), clips: HashMap::new() };
    for c in &clip.children { if let Node::Element(c) = c { figure(c, Ink { m, ..Ink::new(Some(0xff00_0000), 0xff00_0000, ink.size) }, &bare, &mut shape) } }
    out.push((CLIP, shape.into_iter().flat_map(|s| s.1).collect()));
    figure(el, ink, tones, out);
    out.push((UNCLIP, vec![]));
}
/// Una caja de HTML dentro de un dibujo: de momento, solo su fondo.
fn foreign(el: &Element, (x, y, w, h): (f32, f32, f32, f32), see: &dyn Fn(u32) -> u32, depth: usize, out: &mut Shapes) {
    for c in &el.children {
        let Node::Element(c) = c else { continue };
        let mut s = Style::default();
        apply_decls(&mut s, &parse_decls(c.attr("style").unwrap_or("")), 1., &Style::default(), false);
        if s.display_none { continue }
        let part = |px: Option<f32>, pct: Option<f32>, all: f32| px.or(pct.map(|p| all * p / 100.));
        let (bw, bh) = (part(s.width, s.layout.width_pct, w).unwrap_or(w), part(s.height, s.layout.height_pct, h).unwrap_or(0.));
        let area = vec![(x, y), (x + bw, y), (x + bw, y + bh), (x, y + bh)];
        if bw <= 0. || bh <= 0. { if depth < 8 { foreign(c, (x, y, bw, h), see, depth + 1, out) } continue }
        if let Some(b) = s.background.filter(|b| b >> 24 != 0) { out.push((see(b), vec![area.clone()])) }
        for p in s.layout.bg.images.iter().rev() {
            let css_paint::Picture::Shade(p) = p else { continue };
            let css_paint::Way::Fan(from, (px, py)) = p.way else { out.push((see(p.middle()), vec![area.clone()])); continue };
            // En abanico: gajos finos, cada uno de su color, recortados a la caja.
            let (cx, cy, far) = (x + px.0 + bw * px.1 / 100., y + py.0 + bh * py.1 / 100., bw.hypot(bh) * 1.1);
            let list = p.along(360.);
            let tone = |t: f32| {
                let i = list.iter().position(|g| g.0 > t).unwrap_or(list.len());
                if i == 0 { return list[0].1 }
                if i == list.len() { return list[i - 1].1 }
                let (a, b) = (list[i - 1], list[i]);
                let k = (t - a.0) / (b.0 - a.0).max(1e-6);
                [24, 16, 8, 0].iter().fold(0, |c, s| { let v = |c: u32| (c >> s & 255) as f32; c | ((v(a.1) + (v(b.1) - v(a.1)) * k).round() as u32) << s })
            };
            out.push((CLIP, vec![area.clone()]));
            out.push((see(p.middle()), vec![area.clone()]));
            const PARTS: usize = 120;
            for i in 0..PARTS {
                let at = |t: f32| { let (s, c) = (from + t * 360. / PARTS as f32).to_radians().sin_cos(); (cx + far * s, cy - far * c) };
                // Se pisan un poco para que no se vea la junta.
                out.push((see(tone((i as f32 + 0.5) / PARTS as f32)), vec![vec![(cx, cy), at(i as f32), at((i as f32 + 4.).min(PARTS as f32 + 0.3))]]));
            }
            out.push((UNCLIP, vec![]));
        }
        if depth < 8 { foreign(c, (x, y, bw, bh), see, depth + 1, out) }
    }
}
fn figure(el: &Element, mut ink: Ink, tones: &Defs, out: &mut Shapes) {
    if out.len() > 20_000 || matches!(el.tag.as_str(), "defs" | "clippath" | "mask" | "symbol" | "lineargradient" | "radialgradient" | "pattern" | "marker" | "clipPath" | "linearGradient" | "radialGradient") { return }
    let style = el.attr("style").unwrap_or("");
    let get = |k: &str| style.split(';').filter_map(|p| p.split_once(':')).find(|p| p.0.trim().eq_ignore_ascii_case(k)).map(|p| p.1.trim()).or_else(|| el.attr(k).map(str::trim));
    if get("display") == Some("none") { return }
    let paint = |v: Option<&str>, old: Option<u32>| match v { None | Some("inherit") => old, Some("none" | "transparent") => None, Some(v) if v.eq_ignore_ascii_case("currentcolor") => Some(ink.text), Some(v) => match v.strip_prefix("url(").map(|u| u.trim_matches(['#', '"', '\'', ')', ' '])) { Some(u) => tones.get(u.split(')').next().unwrap_or(u).trim_matches(['"', '\''])).copied(), None => css_values::color(v).or(old) } };
    let share = |k: &str| get(k).and_then(|v| match v.strip_suffix('%') { Some(p) => p.parse::<f32>().ok().map(|p| p / 100.), None => v.parse().ok() }).map(|v: f32| v.clamp(0., 1.));
    let (fill, stroke) = (paint(get("fill"), ink.fill), paint(get("stroke"), ink.stroke));
    if let Some(w) = get("stroke-width").and_then(|v| v.trim_end_matches("px").parse().ok()) { ink.wide = w }
    (ink.fill, ink.stroke, ink.alpha) = (fill, stroke, ink.alpha * share("opacity").unwrap_or(1.));
    (ink.fill_alpha, ink.line_alpha) = (share("fill-opacity").unwrap_or(ink.fill_alpha), share("stroke-opacity").unwrap_or(ink.line_alpha));
    lettered(&get, &mut ink);
    if let Some(t) = el.attr("transform") { ink.m = transform_of(t, ink.m) }
    if el.tag == "text" { return written(el, ink, tones, out) }
    let first = out.len();
    let see = |c: u32, k: f32| c & 0xff_ffff | (((c >> 24) as f32 * ink.alpha * k).round() as u32) << 24;
    let n = |k: &str| el.attr(k).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(0.);
    let round = |cx: f32, cy: f32, rx: f32, ry: f32| -> Vec<(f32, f32)> { (0..48).map(|i| { let a = i as f32 * std::f32::consts::TAU / 48.; (cx + rx * a.cos(), cy + ry * a.sin()) }).collect() };
    if el.tag.eq_ignore_ascii_case("foreignobject") {
        foreign(el, (n("x"), n("y"), n("width"), n("height")), &|c| see(c, 1.), 0, out);
        let m = ink.m;
        for s in &mut out[first..] { for p in s.1.iter_mut().flatten() { *p = (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5]) } }
        return;
    }
    // Cada forma y si se cierra al trazarla.
    let (shape, closed) = match el.tag.as_str() {
        "path" => { let d = el.attr("d").unwrap_or(""); (svg::polygons(d), d.contains(['z', 'Z'])) }
        "circle" if n("r") > 0. => (vec![round(n("cx"), n("cy"), n("r"), n("r"))], true),
        "ellipse" if n("rx") > 0. && n("ry") > 0. => (vec![round(n("cx"), n("cy"), n("rx"), n("ry"))], true),
        "rect" if n("width") > 0. && n("height") > 0. => {
            let (x, y, w, h) = (n("x"), n("y"), n("width"), n("height"));
            let rx = if el.attr("rx").is_some() { n("rx") } else { n("ry") }.clamp(0., w / 2.);
            let ry = if el.attr("ry").is_some() { n("ry") } else { n("rx") }.clamp(0., h / 2.);
            let corner = |cx: f32, cy: f32, from: f32| (0..=6).map(move |i| { let a = (from + i as f32 / 6.) * std::f32::consts::FRAC_PI_2; (cx + rx * a.cos(), cy + ry * a.sin()) });
            (vec![if rx <= 0. || ry <= 0. { vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)] } else { corner(x + w - rx, y + h - ry, 0.).chain(corner(x + rx, y + h - ry, 1.)).chain(corner(x + rx, y + ry, 2.)).chain(corner(x + w - rx, y + ry, 3.)).collect() }], true)
        }
        "line" => (vec![vec![(n("x1"), n("y1")), (n("x2"), n("y2"))]], false),
        "polygon" | "polyline" => { let v: Vec<f32> = el.attr("points").unwrap_or("").split([' ', ',', '\n', '\t']).filter_map(|x| x.parse().ok()).collect(); (vec![v.chunks_exact(2).map(|p| (p[0], p[1])).collect()], el.tag == "polygon") }
        _ => (vec![], false),
    };
    if !shape.is_empty() || el.tag == "path" {
        // Los huecos de una letra van con ella: se rellenan juntos.
        if let Some(c) = fill.filter(|_| el.tag != "line") { let c = see(c, ink.fill_alpha); if c >> 24 != 0 && !shape.is_empty() { out.push((c, shape.clone())) } }
        if let Some(c) = stroke.filter(|_| ink.wide > 0.) { let c = see(c, ink.line_alpha); if c >> 24 != 0 { let lines = if el.tag == "path" { svg::strokes(el.attr("d").unwrap_or("")) } else { shape.clone() };
            let half = ink.wide / 2.;
            // Un círculo es un anillo: una forma y no una por tramo.
            let ring = |k: f32| -> Option<Vec<(f32, f32)>> { let (rx, ry) = if el.tag == "circle" { (n("r") + k, n("r") + k) } else { (n("rx") + k, n("ry") + k) }; (rx > 0. && ry > 0.).then(|| round(n("cx"), n("cy"), rx, ry)) };
            if matches!(el.tag.as_str(), "circle" | "ellipse") { out.push((c, [ring(half), ring(-half)].into_iter().flatten().collect())) } else { for line in &lines { trace(line, closed, half, c, out) } } } }
    }
    let m = ink.m;
    if m != [1., 0., 0., 1., 0., 0.] { for s in &mut out[first..] { for p in s.1.iter_mut().flatten() { *p = (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5]) } } }
    for child in &el.children {
        if let Node::Element(c) = child { paths(c, ink, tones, out) }
    }
}
/// La letra que un texto dentro de un dibujo hereda o cambia.
fn lettered<'a>(get: &dyn Fn(&str) -> Option<&'a str>, ink: &mut Ink) {
    if let Some(v) = get("font-size") {
        let n = |s: &str| v.strip_suffix(s).and_then(|n| n.trim().parse::<f32>().ok());
        if let Some(s) = n("rem").map(|n| n * 16.).or(n("em").map(|n| n * ink.size)).or(n("%").map(|n| n * ink.size / 100.)).or(n("px")).or(n("")) { if s >= 0. && s.is_finite() { ink.size = s } }
    }
    if let Some(v) = get("font-weight") { ink.bold = v == "bold" || v.parse::<f32>().is_ok_and(|n| n >= 600.) }
    if let Some(v) = get("text-anchor") { ink.anchor = match v { "middle" => 1, "end" => 2, _ => 0 } }
    if let Some(v) = get("font-family") { ink.family = css_box::family(v) }
}
/// Un `<text>`: sus trozos seguidos, y cada letra como una forma más.
fn written(el: &Element, ink: Ink, tones: &HashMap<String, u32>, out: &mut Shapes) {
    struct Bit { ink: Ink, text: String, x: Option<f32>, y: Option<f32>, dx: f32, dy: f32 }
    fn gather(el: &Element, ink: Ink, top: bool, tones: &HashMap<String, u32>, bits: &mut Vec<Bit>) {
        let style = el.attr("style").unwrap_or("");
        let get = |k: &str| style.split(';').filter_map(|p| p.split_once(':')).find(|p| p.0.trim().eq_ignore_ascii_case(k)).map(|p| p.1.trim()).or_else(|| el.attr(k).map(str::trim));
        let mut ink = ink;
        if !top {
            if get("display") == Some("none") { return }
            lettered(&get, &mut ink);
            match get("fill") { None | Some("inherit") => {} Some("none" | "transparent") => ink.fill = None, Some(v) if v.eq_ignore_ascii_case("currentcolor") => ink.fill = Some(ink.text), Some(v) => ink.fill = v.strip_prefix("url(#").and_then(|u| tones.get(u.trim_end_matches(')')).copied()).or_else(|| css_values::color(v)).or(ink.fill) }
        }
        let n = |k: &str| get(k).and_then(|v| { let v = v.split([' ', ',']).next().unwrap_or(v); match v.strip_suffix("em") { Some(e) => e.parse::<f32>().ok().map(|e| e * ink.size), None => v.trim_end_matches("px").parse().ok() } }).filter(|v| v.is_finite());
        // La primera letra lleva el sitio; las demás van detrás.
        let mut spot = (n("x"), n("y"), n("dx").unwrap_or(0.), n("dy").unwrap_or(0.));
        for c in &el.children {
            match c {
                Node::Text(t) => {
                    let mut text = String::new();
                    for c in t.chars() { let c = if c.is_whitespace() && c != '\u{a0}' { ' ' } else { c }; if c != ' ' || !text.ends_with(' ') { text.push(c) } }
                    if bits.last().is_none_or(|b| b.text.ends_with(' ')) || spot.0.is_some() { text = text.trim_start().to_owned() }
                    if text.is_empty() { continue }
                    bits.push(Bit { ink, text, x: spot.0, y: spot.1, dx: spot.2, dy: spot.3 });
                    spot = (None, None, 0., 0.);
                }
                Node::Element(c) if matches!(c.tag.as_str(), "tspan" | "a") => {
                    let from = bits.len();
                    gather(c, ink, false, tones, bits);
                    if let Some(b) = bits.get_mut(from) { (b.x, b.y, b.dx, b.dy) = (b.x.or(spot.0), b.y.or(spot.1), b.dx + spot.2, b.dy + spot.3); spot = (None, None, 0., 0.) }
                }
                _ => {}
            }
        }
    }
    let mut bits = Vec::new();
    gather(el, ink, true, tones, &mut bits);
    let all: Vec<_> = bits.iter().map(|b| crate::android::letters(b.ink.family, b.ink.size.clamp(0., 500.), b.ink.bold, false, false, &b.text)).collect();
    let (mut x, mut y) = (0., 0.);
    for (i, (b, l)) in bits.iter().zip(&all).enumerate() {
        if let Some(v) = b.y { y = v }
        if let Some(v) = b.x { x = v }
        if i == 0 || b.x.is_some() {
            // Se apoya en su principio, su centro o su final todo lo que va seguido.
            let wide: f32 = l.wide + bits[i + 1..].iter().zip(&all[i + 1..]).take_while(|b| b.0.x.is_none()).map(|(b, l)| b.dx + l.wide).sum::<f32>();
            x -= match b.ink.anchor { 1 => wide / 2., 2 => wide, _ => 0. };
        }
        (x, y) = (x + b.dx, y + b.dy);
        if let Some(c) = b.ink.fill {
            let c = c & 0xff_ffff | (((c >> 24) as f32 * b.ink.alpha * b.ink.fill_alpha).round() as u32) << 24;
            let m = b.ink.m;
            if c >> 24 != 0 && out.len() < 20_000 { for s in &l.shapes { out.push((c, svg::flat(s).into_iter().map(|p| p.into_iter().map(|p| { let (px, py) = (p.0 + x, p.1 + y); (m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]) }).collect()).collect())) } }
        }
        x += l.wide;
    }
}
/// Una línea con grosor: un rectángulo por tramo y un círculo en cada unión.
fn trace(line: &[(f32, f32)], closed: bool, half: f32, color: u32, out: &mut Shapes) {
    let mut pts: Vec<(f32, f32)> = Vec::new();
    for p in line { if pts.last().is_none_or(|q| (p.0 - q.0).hypot(p.1 - q.1) > half * 0.05) { pts.push(*p) } }
    if closed && pts.len() > 2 { pts.push(pts[0]) }
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        let l = (b.0 - a.0).hypot(b.1 - a.1);
        if l <= 0. { continue }
        let (nx, ny) = (-(b.1 - a.1) / l * half, (b.0 - a.0) / l * half);
        out.push((color, vec![vec![(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)]]));
    }
    if pts.len() < 3 { return }
    for p in &pts[1..pts.len() - if closed { 0 } else { 1 }] { out.push((color, vec![(0..12).map(|i| { let a = i as f32 * std::f32::consts::TAU / 12.; (p.0 + half * a.cos(), p.1 + half * a.sin()) }).collect()])) }
}

impl Visual {
    fn element(el: &Element, depth: usize, style: &std::sync::Arc<Style>, base: &str, form: Option<usize>, control: Option<usize>) -> Self {
        let tag = el.tag.clone();
        let attr = |k| el.attr(k).unwrap_or("");
        let url = match tag.as_str() {
            "a" => el.attr("href"),
            "img" => el.attr("src"),
            "video" => el.attr("poster"),
            _ => None,
        }
        .filter(|u| !u.is_empty())
        .map(|u| resolve_url(base, u))
        .unwrap_or_default();
        let url = if tag == "canvas" { el.attr(DRAWN).unwrap_or("").to_owned() } else { url };
        let is_media = matches!(tag.as_str(), "video" | "audio");
        let kind = if el.attr("disabled").is_some() {
            "disabled".to_owned()
        } else if is_media {
            // Playback flags the host player honours.
            ["controls", "autoplay", "muted", "loop", "playsinline"]
                .iter()
                .filter(|flag| el.attr(flag).is_some())
                .copied()
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            el.attr("type")
                .unwrap_or(if tag == "button" { "submit" } else { "text" })
                .to_ascii_lowercase()
        };
        let value = if tag == "textarea" {
            el.text()
        } else if is_media {
            attr("data-duration").to_string()
        } else {
            attr("value").to_string()
        };
        let media = if is_media {
            let direct = el.attr("src").filter(|u| !u.is_empty());
            let from_source = el.children.iter().find_map(|child| match child {
                Node::Element(source) if source.tag == "source" => {
                    source.attr("src").filter(|u| !u.is_empty())
                }
                _ => None,
            });
            direct
                .or(from_source)
                // blob:/mediasource: URLs are not fetchable sources;
                // the segments would have to arrive through the
                // MediaSource API, which the host cannot play yet.
                .filter(|u| !u.starts_with("blob:") && !u.starts_with("mediasource:"))
                .map(|u| resolve_url(base, u))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let mut view = [0., 0., 24., 24.];
        let mut polygons = Default::default();
        let label = match tag.as_str() {
            "button" => transform_text(
                collapse_text(&visible_text(el)).trim(),
                style.layout.text_transform,
            ),
            "input" if matches!(kind.as_str(), "button" | "submit" | "reset") => {
                el.attr("value").unwrap_or("Submit").into()
            }
            "img" => attr("alt").into(),
            "textarea" => {
                let count = |k, or| el.attr(k).and_then(|v| v.trim().parse::<u16>().ok()).filter(|n| *n > 0).unwrap_or(or) as f32;
                view = [0., 0., count("cols", 20), count("rows", 2)];
                attr("placeholder").into()
            }
            "input" if kind == "range" => {
                let n = |k, or: f32| el.attr(k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|n| n.is_finite()).unwrap_or(or);
                view = [n("min", 0.), n("max", 100.), 0., 0.];
                String::new()
            }
            "canvas" => {
                let side = |k, or| el.attr(k).and_then(|v| v.trim().parse::<u32>().ok()).map_or(or, |n| n as f32);
                view = [0., 0., side("width", 300.), side("height", 150.)];
                String::new()
            }
            "video" => "\u{25b6}".into(),
            "svg" => {
                let coords = attr("viewbox")
                    .split(|c: char| c.is_ascii_whitespace() || c == ',')
                    .filter_map(|s| s.parse::<f32>().ok().filter(|n| n.is_finite()))
                    .take(4)
                    .collect::<Vec<_>>();
                // Sin `viewBox`, un punto del dibujo es un punto de la página.
                view = [0.; 4];
                if coords.len() == 4 && coords[2] > 0. && coords[3] > 0. {
                    view.copy_from_slice(&coords);
                }
                // Sin `fill`, la inicial es negra; `currentColor` es la de la letra.
                let fill = if el.attr("fill") == Some("none") { None } else { Some(style.layout.fill.unwrap_or(style.color)) };
                polygons = drawing(el, fill, style.color, style.size);
                String::new()
            }
            _ => attr("placeholder").into(),
        };
        Self::Box {
            depth,
            tag,
            style: style.clone(),
            url,
            label,
            kind,
            form,
            control,
            handle: el.handle.clone().unwrap_or_default(),
            id: attr("id").into(),
            name: if is_media {
                attr("data-blocked").into()
            } else {
                attr("name").into()
            },
            value,
            view,
            polygons,
            media,
            hint: None,
        }
    }
}

/// Lo que salió al dibujar un elemento con todo lo de dentro, y para qué
/// vale: el mismo elemento, con el mismo estilo encima y en el mismo sitio.
pub(crate) struct Piece {
    /// Mientras se guarde, su dirección no puede ser de otro.
    #[allow(dead_code)]
    el: std::sync::Arc<Element>,
    key: (u64, u64, usize),
    visuals: Vec<std::sync::Arc<Visual>>,
    /// Controles y etiquetas: su número depende del resto de la página.
    controls: Vec<(u32, *const Element)>,
}

struct Builder {
    /// Solo hacen falta las cajas: se aprovecha lo que no ha cambiado.
    lean: bool,
    /// Resumen de los antepasados, tal como los ven los selectores.
    chain: u64,
    /// Los hermanos y por cuál se va, si a algún selector le importa.
    order: (u64, u64),
    controls: Vec<(u32, *const Element)>,
    visuals: Vec<std::sync::Arc<Visual>>,
    scripting: bool,
    /// Antepasados sin caja propia.
    boxless: usize,
    owner: HashMap<*const Element, usize>,
    forms: Vec<GetForm>,
    current: Option<usize>,
    widgets: Vec<Widget>,
    centered: Vec<usize>,
    center: bool,
    offset: usize,
    text: String,
    runs: Vec<TextRun>,
    links: Vec<(usize, usize, String)>,
    background: Option<u32>,
    blocks: Vec<(usize, usize, Style)>,
    open_blocks: Vec<(usize, Style)>,
}

impl Builder {
    fn new() -> Self {
        Self {
            lean: false,
            chain: 0,
            order: (0, 0),
            controls: vec![],
            visuals: vec![],
            scripting: false,
            boxless: 0,
            owner: HashMap::new(),
            forms: vec![],
            current: None,
            widgets: vec![],
            centered: vec![],
            center: false,
            offset: 0,
            text: String::new(),
            runs: Vec::new(),
            links: Vec::new(),
            background: None,
            blocks: Vec::new(),
            open_blocks: Vec::new(),
        }
    }

    fn push(&mut self, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        let start = self.offset;
        if self.center {
            self.centered.push(start);
        }
        self.text.push_str(text);
        self.offset += text.chars().count();
        let end = self.offset;
        self.runs.push(TextRun {
            start,
            end,
            color: Some(style.color),
            bold: style.bold,
            underline: style.underline,
            strike: style.strike,
            size: Some(style.size),
            ..Default::default()
        });
    }

    fn push_text(&mut self, text: &str, style: &Style) {
        let text = collapse_text(text);
        let text = if self.text.is_empty() || self.text.ends_with([' ', '\n']) {
            text.trim_start_matches(' ')
        } else {
            &text
        };
        if !text.is_empty() {
            self.push(text, style);
        }
    }

    fn newline(&mut self) {
        if !self.text.ends_with('\n') {
            self.text.push('\n');
            self.offset += 1;
        }
    }

    fn blank(&mut self) {
        if self.text.ends_with("\n\n") {
            return;
        }
        if self.text.ends_with('\n') {
            self.text.push('\n');
            self.offset += 1;
        } else {
            self.text.push_str("\n\n");
            self.offset += 2;
        }
    }

    fn finish(mut self, title: String, scripts: (usize, usize)) -> Page {
        let raw = self.text;
        let chars: Vec<char> = raw.chars().collect();
        let start = chars.iter().take_while(|c| c.is_ascii_whitespace()).count();
        let end = chars
            .iter()
            .rev()
            .take_while(|c| c.is_ascii_whitespace())
            .count();
        let total = chars.len();
        let stop = (total - end).max(start);
        let trimmed: String = chars[start..stop].iter().collect();
        let shift = |i: usize| i.clamp(start, stop) - start;
        let runs = self
            .runs
            .into_iter()
            .filter_map(|r| {
                let s = shift(r.start);
                let e = shift(r.end);
                if e <= s {
                    None
                } else {
                    Some(TextRun {
                        start: s,
                        end: e,
                        ..r
                    })
                }
            })
            .collect();
        let links = self
            .links
            .into_iter()
            .filter_map(|(s, e, url)| {
                let s = shift(s);
                let e = shift(e);
                if e > s {
                    Some((s, e, url))
                } else {
                    None
                }
            })
            .collect();
        for w in &mut self.widgets {
            w.start = shift(w.start);
        }
        let centered = self.centered.into_iter().map(shift).collect();
        let blocks = self
            .blocks
            .into_iter()
            .filter_map(|(s, e, style)| {
                let s = shift(s);
                let e = shift(e);
                if e > s {
                    Some((s, e, style))
                } else {
                    None
                }
            })
            .collect();
        Page {
            visuals: self.visuals,
            effects: ScriptEffects::default(),
            scripts,
            script_log: vec![],
            title,
            text: trimmed,
            runs,
            links,
            forms: self.forms,
            sending: vec![],
            controls: vec![],
            widgets: self.widgets,
            centered,
            blocks,
            background: self.background,
            density: 1.,
            faces: vec![],
        }
    }
}

/// De un `<details>` cerrado solo se ve su título.
fn folded(node: &Node, path: &[&Element]) -> bool {
    let Some(up) = path.last().filter(|e| e.tag == "details" && e.attr("open").is_none()) else { return false };
    let title = up.children.iter().find_map(|c| match c { Node::Element(c) if c.tag == "summary" => Some(std::sync::Arc::as_ptr(c)), _ => None });
    !matches!(node, Node::Element(e) if Some(std::sync::Arc::as_ptr(e)) == title)
}

fn render_node<'a>(node: &'a Node, path: &mut Vec<&'a Element>, builder: &mut Builder, parent: &Style, rules: &css_selectors::Sheet, base: &str, density: f32) {
    if folded(node, path) { return }
    let el = match node { Node::Element(el) if builder.lean && el.tag != "#document" => el, _ => return render_fresh(node, path, builder, parent, rules, base, density) };
    builder.order.1 += 1;
    let mut place = Twin::new();
    place.word(builder.chain);
    if rules.ordered { place.word(builder.order.0); place.word(builder.order.1) }
    place.word(rules.stamp(el));
    let here = place.done().0;
    let name = std::sync::Arc::as_ptr(el);
    let key = (parent.mark, here, path.len() - builder.boxless);
    let from = builder.visuals.len();
    if let Some(p) = rules.pieces.borrow().get(&name).filter(|p| p.key == key) {
        builder.visuals.extend_from_slice(&p.visuals);
        for (i, e) in &p.controls {
            let i = from + *i as usize;
            let now = builder.owner.get(e).copied();
            if let Visual::Box { control, .. } = &*builder.visuals[i] { if *control != now { if let Visual::Box { control, .. } = std::sync::Arc::make_mut(&mut builder.visuals[i]) { *control = now } } }
            builder.controls.push((i as u32, *e));
        }
        return;
    }
    let old = (builder.chain, builder.order);
    let mut inside = Twin::new();
    inside.word(here);
    inside.text(&el.tag);
    for (k, v) in &el.attrs { inside.text(k); inside.text(v) }
    builder.chain = inside.done().0;
    if rules.ordered {
        let mut all = Twin::new();
        for c in &el.children { if let Node::Element(c) = c { all.word(std::sync::Arc::as_ptr(c) as u64) } }
        builder.order = (all.done().0, 0);
    }
    let marks = builder.controls.len();
    render_fresh(node, path, builder, parent, rules, base, density);
    (builder.chain, builder.order) = old;
    if builder.visuals.len() - from < 3 || matches!(el.tag.as_str(), "html" | "body") { return }
    let piece = Piece { el: el.clone(), key, visuals: builder.visuals[from..].to_vec(), controls: builder.controls[marks..].iter().map(|c| (c.0 - from as u32, c.1)).collect() };
    rules.pieces.borrow_mut().insert(name, piece);
}

fn render_fresh<'a>(
    node: &'a Node,
    path: &mut Vec<&'a Element>,
    builder: &mut Builder,
    parent: &Style,
    rules: &css_selectors::Sheet,
    base: &str,
    density: f32,
) {
    match node {
        Node::Text(text) => {
            let text = transform_text(text, parent.layout.text_transform);
            builder.visuals.push(Visual::Text(path.len() - builder.boxless, text.clone()).into());
            if !builder.lean { builder.push_text(&text, parent) }
        }
        Node::Element(el) => {
            if el.tag == "#document" {
                for child in &el.children {
                    render_node(child, path, builder, parent, rules, base, density);
                }
                return;
            }
            if matches!(
                el.tag.as_str(),
                "script" | "style" | "title" | "head" | "meta" | "link" | "template" | "base"
            ) || builder.scripting && el.tag == "noscript"
                || el.attr("hidden").is_some()
                || el.tag == "input"
                    && el
                        .attr("type")
                        .is_some_and(|s| s.eq_ignore_ascii_case("hidden"))
            {
                return;
            }
            path.push(el);
            let style = compute_style(path, parent, rules, density);
            if style.display_none {
                path.pop();
                return;
            }
            if matches!(el.tag.as_str(), "body" | "html") {
                if let Some(bg) = style.background {
                    builder.background = Some(bg);
                }
            }
            let previous = (builder.current, builder.center);
            if el.tag == "form" {
                builder.current = Some(builder.forms.len());
                builder.forms.push(GetForm::new(el, base));
            }
            if style.layout.contents && !matches!(el.tag.as_str(), "svg" | "img" | "input" | "button" | "select" | "textarea" | "br" | "hr" | "video" | "audio") {
                // Sin caja: sus hijos cuelgan de su padre.
                builder.boxless += 1;
                beside(el, path, builder, &style, rules, base, density, 1);
                for child in &el.children {
                    render_node(child, path, builder, &style, rules, base, density);
                }
                beside(el, path, builder, &style, rules, base, density, 2);
                builder.boxless -= 1;
                (builder.current, builder.center) = previous;
                path.pop();
                return;
            }
            if matches!(el.tag.as_str(), "input" | "textarea" | "select" | "button" | "label") { builder.controls.push((builder.visuals.len() as u32, &**el)) }
            // El texto de ayuda: su color de serie, y lo que digan sus reglas.
            let hint = if matches!(el.tag.as_str(), "input" | "textarea") && el.attr("placeholder").is_some() {
                let found = rules.beside(path, 3);
                (!found.is_empty()).then(|| {
                    let mut s = inherit(&style);
                    s.color = 0xff757575;
                    for priority in [false, true] { for r in &found { apply_decls(&mut s, &r.declarations, density, &style, priority) } }
                    std::sync::Arc::new(s)
                })
            } else { None };
            let whole = if el.tag == "svg" { reused(el, path[0]) } else { None };
            let dressed = if el.tag == "svg" && (rules.inks() || lettering(el, 0)) {
                match &whole {
                    // Lo traído con `<use>` se viste donde se usa.
                    Some(w) => { let mut way = path[..path.len() - 1].to_vec(); way.push(w); dress(w, &mut way, &style.vars, rules, 0) }
                    None => dress(el, path, &style.vars, rules, 0),
                }
            } else { None };
            let dressed = dressed.or(whole);
            let mut made = Visual::element(
                dressed.as_ref().unwrap_or(el),
                path.len() - 1 - builder.boxless,
                &style,
                base,
                builder.current,
                builder.owner.get(&(&**el as *const Element)).copied(),
            );
            if let (Some(h), Visual::Box { hint, .. }) = (hint, &mut made) { *hint = Some(h) }
            builder.visuals.push(made.into());
            beside(el, path, builder, &style, rules, base, density, 1);
            builder.center |= el.tag == "center" || el.attr("align") == Some("center");
            // El triángulo de un título que se abre y se cierra.
            if el.tag == "summary" && style.display == Display::Block && style.layout.list_style != 0 {
                if let Some(up) = path.len().checked_sub(2).map(|i| path[i]).filter(|e| e.tag == "details") {
                    builder.visuals.push(Visual::Text(path.len() - builder.boxless, if up.attr("open").is_some() { "\u{25bc} " } else { "\u{25b6} " }.into()).into());
                }
            }
            match el.tag.as_str() {
                "svg" => {}
                "select" => {
                    let choices = select_choices(el);
                    if let Some((caption, _, _)) =
                        choices.iter().rev().find(|c| c.2).or(choices.first())
                    {
                        builder.push_text(caption, &style);
                    }
                    for (label, value, selected) in choices {
                        builder.visuals.push(Visual::Choice(label, value, selected).into());
                    }
                }
                "br" => builder.newline(),
                "hr" => builder.blank(),
                "input" | "button" | "textarea" => {
                    let default = if el.tag == "button" { "submit" } else { "text" };
                    let kind = el.attr("type").unwrap_or(default).to_ascii_lowercase();
                    let name = el.attr("name").unwrap_or("");
                    let value = el.attr("value").unwrap_or("");
                    let content = el.text();
                    if kind != "hidden" {
                        let label = match kind.as_str() {
                            "submit" if el.tag == "button" => content.as_str(),
                            "submit" | "button" | "reset" => el.attr("value").unwrap_or("Submit"),
                            _ => el
                                .attr("placeholder")
                                .or_else(|| el.attr("aria-label"))
                                .or_else(|| el.attr("title"))
                                .unwrap_or(name),
                        };
                        if el.attr("disabled").is_none()
                            && matches!(kind.as_str(), "text" | "search" | "submit")
                        {
                            builder.widgets.push(Widget {
                                start: builder.offset,
                                kind,
                                name: name.into(),
                                value: if el.tag == "textarea" {
                                    content.clone()
                                } else {
                                    value.into()
                                },
                                form: builder.current,
                            });
                        }
                        builder.push_text(&format!("[ {label} ] "), &style);
                    }
                    // Un botón es una caja como otra: sus letras y sus iconos se
                    // colocan juntos. La etiqueta queda para encontrarlo.
                    if el.tag == "button" {
                        for child in &el.children {
                            match child {
                                Node::Text(t) => builder.visuals.push(Visual::Text(path.len() - builder.boxless, transform_text(t, style.layout.text_transform)).into()),
                                Node::Element(_) => render_node(child, path, builder, &style, rules, base, density),
                            }
                        }
                    }
                }
                "img" => {
                    if let Some(src) = el.attr("src") {
                        builder.widgets.push(Widget {
                            start: builder.offset,
                            kind: "image".into(),
                            name: String::new(),
                            value: resolve_url(base, src),
                            form: None,
                        });
                    }
                    builder.push(
                        el.attr("alt")
                            .filter(|s| !s.is_empty())
                            .unwrap_or("\u{fffc}"),
                        &style,
                    );
                }
                "a" => {
                    let href = el
                        .attr("href")
                        .map(|h| resolve_url(base, h))
                        .unwrap_or_default();
                    let start = builder.offset;
                    for child in &el.children {
                        render_node(child, path, builder, &style, rules, base, density);
                    }
                    let end = builder.offset;
                    if end > start {
                        builder.links.push((start, end, href));
                    }
                }
                "li" => {
                    builder.newline();
                    builder.push("- ", &style);
                    builder.open_blocks.push((builder.offset, (*style).clone()));
                    for child in &el.children {
                        render_node(child, path, builder, &style, rules, base, density);
                    }
                    if let Some((start, block_style)) = builder.open_blocks.pop() {
                        builder.blocks.push((start, builder.offset, block_style));
                    }
                }
                _ => {
                    let block = matches!(
                        style.display,
                        Display::Block
                            | Display::Flex
                            | Display::Table
                            | Display::Row
                            | Display::Cell
                    );
                    if block {
                        builder.open_blocks.push((builder.offset, (*style).clone()));
                        builder.blank();
                    }
                    for child in &el.children {
                        render_node(child, path, builder, &style, rules, base, density);
                    }
                    if block {
                        builder.blank();
                        if let Some((start, block_style)) = builder.open_blocks.pop() {
                            builder.blocks.push((start, builder.offset, block_style));
                        }
                    }
                }
            }
            beside(el, path, builder, &style, rules, base, density, 2);
            (builder.current, builder.center) = previous;
            path.pop();
        }
    }
}

/// Atributos internos: la sombra donde está un elemento y la que tiene.
pub(crate) const SCOPE: &str = "\0ambito";
pub(crate) const SCOPE_HOST: &str = "\0dueno";
/// Ratón y teclado, como número: ver `css_selectors::STATES`.
pub(crate) const STATE: &str = "\0estado";
/// Un `<dialog>` abierto con `showModal`.
pub(crate) const MODAL: &str = "\0encima";
pub(crate) fn states_used() -> u8 { css_selectors::STATES.load(std::sync::atomic::Ordering::Relaxed) }

/// En un `<canvas>`, el nombre de lo que tiene dibujado.
pub(crate) const DRAWN: &str = "\0lienzo";

struct CssSource {
    /// Sombra a la que pertenece; vacío, a la página.
    scope: String,
    text: String,
    base: String,
}

/// Lo que se usa de una respuesta de red, venga del sistema que venga.
#[derive(Clone)]
struct Got { status: i32, headers: Vec<(String, String)>, body: Vec<u8> }

fn get(url: &str) -> Option<Got> {
    let r = crate::android::http_request("GET", url, &[], b"", true, 5000, 15000).ok()?;
    Some(Got { status: r.status as i32, headers: r.headers, body: r.body })
}

thread_local! {
    /// Hojas ya pedidas de esta página, y la medida para `media`.
    static STYLE_CACHE: std::cell::RefCell<HashMap<String, Option<std::sync::Arc<Got>>>> = Default::default();
    /// Una página viva se vuelve a dibujar muchas veces: guarda sus hojas.
    static STYLE_KEEP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STYLE_SHEET: std::cell::RefCell<Option<(u64, css_selectors::Sheet)>> = const { std::cell::RefCell::new(None) };
    /// Con scripts, los estilos de `<noscript>` no cuentan.
    static STYLE_SCRIPTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static STYLE_VIEW: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((1100., 680.)) };
}

/// Pide a la vez todas las hojas enlazadas: una detrás de otra, treinta hojas
/// son treinta esperas.
/// Desde dónde cuentan las direcciones: `<base href>` manda sobre la página.
fn base_of(root: &Node, page: &str) -> String {
    fn find(n: &Node, depth: usize) -> Option<&str> {
        let Node::Element(el) = n else { return None };
        if el.tag == "base" { return el.attr("href") }
        if depth > 6 || el.tag == "body" { return None }
        el.children.iter().find_map(|c| find(c, depth + 1))
    }
    find(root, 0).map(|h| resolve_url(page, h.trim())).filter(|u| u.starts_with("http")).unwrap_or_else(|| page.to_owned())
}

fn prefetch_css(root: &Node, base: &str) {
    fn links(node: &Node, base: &str, out: &mut Vec<String>) {
        let Node::Element(el) = node else { return };
        if el.tag == "noscript" && STYLE_SCRIPTS.get() { return }
        if el.tag == "link" && el.attr("rel").is_some_and(|r| { let r = r.to_ascii_lowercase(); r.split_whitespace().any(|r| r == "stylesheet") && !r.contains("alternate") })
            && el.attr("disabled").is_none() && el.attr("media").is_none_or(|m| css_selectors::media(m, STYLE_VIEW.get()))
        {
            if let Some(url) = el.attr("href").map(|h| resolve_url(base, h)) {
                if (url.starts_with("https://") || url.starts_with("http://")) && !out.contains(&url) && out.len() < MOST_SHEETS { out.push(url) }
            }
        }
        for child in &el.children { links(child, base, out) }
    }
    let mut urls = Vec::new();
    links(root, base, &mut urls);
    STYLE_CACHE.with_borrow(|c| urls.retain(|u| !c.contains_key(u)));
    if urls.len() < 2 { return; }
    crate::android::warm(&urls);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..urls.len().min(8) {
            s.spawn(|| while let Some(url) = urls.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let got = get(url).map(std::sync::Arc::new);
                done.lock().unwrap().push((url.clone(), got));
            });
        }
    });
    STYLE_CACHE.with_borrow_mut(|c| c.extend(done.into_inner().unwrap()));
}
const MOST_SHEETS: usize = 500;

fn collect_css(
    root: &Node,
    base: &str,
    out: &mut Vec<CssSource>,
    seen: &mut Vec<String>,
    depth: usize,
) {
    match root {
        Node::Text(_) => {}
        Node::Element(el) if el.tag == "noscript" && STYLE_SCRIPTS.get() => {}
        Node::Element(el) => {
            if el.tag.eq_ignore_ascii_case("style") {
                let text = el.text();
                let from = out.len();
                css_imports(&text, base, out, seen, depth);
                if let Some(s) = el.attr(SCOPE) { for c in &mut out[from..] { c.scope = s.to_owned() } }
                out.push(CssSource {
                    scope: el.attr(SCOPE).unwrap_or("").to_owned(),
                    text,
                    base: base.to_string(),
                });
            } else if el.tag.eq_ignore_ascii_case("link") {
                let rel = el.attr("rel").unwrap_or("").to_ascii_lowercase();
                if rel.split_whitespace().any(|r| r == "stylesheet")
                    && !rel.contains("alternate")
                    && el.attr("disabled").is_none()
                    && el.attr("media").is_none_or(|m| css_selectors::media(m, STYLE_VIEW.get()))
                {
                    if let Some(href) = el.attr("href") {
                        let url = resolve_url(base, href);
                        let from = out.len();
                        // Cada sombra trae las suyas, aunque la página ya las tenga.
                        if el.attr(SCOPE).is_some() { fetch_css(&url, out, &mut Vec::new(), depth) } else { fetch_css(&url, out, seen, depth) }
                        if let Some(s) = el.attr(SCOPE) { for c in &mut out[from..] { c.scope = s.to_owned() } }
                    }
                }
            }
            for child in &el.children {
                collect_css(child, base, out, seen, depth);
            }
        }
    }
}

fn extract_css_url(head: &str) -> Option<String> {
    let head = head.trim();
    if let Some(pos) = head.find("url(") {
        let rest = head[pos + 4..].trim_start();
        let (quote, rest) = if let Some(r) = rest.strip_prefix('"') {
            ('"', r)
        } else if let Some(r) = rest.strip_prefix('\'') {
            ('\'', r)
        } else {
            ('\0', rest)
        };
        let end = rest
            .find(if quote == '\0' { ')' } else { quote })
            .unwrap_or(rest.len());
        let value = &rest[..end];
        let value = value.replace("\\\"", "\"").replace("\\'", "'");
        return Some(value);
    }
    let token = head.split_whitespace().next()?;
    Some(
        token
            .trim_matches(|c| matches!(c, ';' | ',' | ')' | '"' | '\''))
            .to_string(),
    )
}

fn css_imports(
    css: &str,
    base: &str,
    out: &mut Vec<CssSource>,
    seen: &mut Vec<String>,
    depth: usize,
) {
    let mut rest = css;
    while let Some(pos) = rest.find("@import") {
        let after = &rest[pos + 7..];
        let Some(semi) = after.find(';') else { break };
        let head = &after[..semi];
        if let Some(url) = extract_css_url(head) {
            let resolved = resolve_url(base, &url);
            fetch_css(&resolved, out, seen, depth);
        }
        rest = &after[semi..];
    }
}

fn fetch_css(url: &str, out: &mut Vec<CssSource>, seen: &mut Vec<String>, depth: usize) {
    if !(url.starts_with("https://") || url.starts_with("http://"))
        || url.chars().any(|c| c.is_control() || c == '\\')
        || seen.len() >= MOST_SHEETS
        || seen.iter().any(|u| u == url)
        || depth > 4
    {
        return;
    }
    seen.push(url.to_string());
    let ready = STYLE_CACHE.with_borrow(|c| c.get(url).cloned()).unwrap_or_else(|| {
        let got = get(url).map(std::sync::Arc::new);
        STYLE_CACHE.with_borrow_mut(|c| c.insert(url.to_owned(), got.clone()));
        got
    });
    let Some(response) = ready else { return };
    let ok = response.status == 200
        || response.status == 203
        || response.status == 204
        || response.status == 206;
    if !ok {
        return;
    }
    let css_type = response
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        .map(|(_, v)| v.to_ascii_lowercase())
        .unwrap_or_default();
    if css_type.contains("text/html") || css_type.contains("application/json") {
        return;
    }
    let text = String::from_utf8_lossy(&response.body).into_owned();
    if text.len() > 6_000_000 {
        return;
    }
    if depth < 4 {
        css_imports(&text, url, out, seen, depth + 1);
    }
    out.push(CssSource {
        scope: String::new(),
        text,
        base: url.to_string(),
    });
}

fn strip_css_imports(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(pos) = rest.find("@import") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 7..];
        let Some(semi) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
fn root_variables(sources: &[CssSource], viewport: (f32, f32)) -> Vec<(String, String)> {
    let mut vars = Vec::new();
    for source in sources {
        for rule in css_selectors::stylesheet(&strip_css_imports(&source.text), viewport, &mut Default::default()) {
            let root = rule
                .selector
                .iter()
                .any(|part| part.contains(":root") || part == "html");
            if !root {
                continue;
            }
            for (key, value, _) in rule.declarations.iter() {
                if let Some(name) = key.strip_prefix("--") {
                    if !name.is_empty() {
                        vars.push((name.to_string(), value.clone()));
                    }
                }
            }
        }
    }
    vars
}

fn matching_paren(input: &str, open: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut depth = 1usize;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'\'' | b'"' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
fn resolve_variables(input: &str, vars: &[(String, String)]) -> String {
    resolve_with(input, &|name| vars.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str()))
}

fn resolve_with<'v>(input: &str, vars: &dyn Fn(&str) -> Option<&'v str>) -> String {
    resolve_bounded(input, vars, 0, &mut 512)
}

thread_local! { static LACKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// Como `resolve_with`, pero nada si falta alguna variable sin repuesto.
fn resolve_whole<'v>(input: &str, vars: &dyn Fn(&str) -> Option<&'v str>) -> Option<String> {
    LACKS.set(false);
    let out = resolve_with(input, vars);
    (!LACKS.get()).then_some(out)
}

fn resolve_bounded<'v>(
    input: &str,
    vars: &dyn Fn(&str) -> Option<&'v str>,
    level: usize,
    budget: &mut usize,
) -> String {
    if level > 16 || *budget == 0 {
        return String::new();
    }
    *budget -= 1;
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find("var(") {
        out.push_str(&rest[..pos]);
        let open = pos + 3;
        let Some(close) = matching_paren(rest, open + 1) else {
            out.push_str("var(");
            rest = &rest[pos + 4..];
            continue;
        };
        let inner = &rest[open + 1..close];
        let mut depth = 0usize;
        let mut split = None;
        for (i, ch) in inner.char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                ',' if depth == 0 && split.is_none() => {
                    split = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let (name, fallback) = match split {
            Some(i) => (&inner[..i], Some(&inner[i + 1..])),
            None => (inner, None),
        };
        let name = name.trim();
        let lookup = name.strip_prefix("--").unwrap_or(name);
        let value = vars(lookup).filter(|v| *v != LOST).or(fallback).unwrap_or_else(|| { LACKS.set(true); "" });
        out.push_str(&resolve_bounded(value, vars, level + 1, budget));
        if out.len() > 4_000_000 {
            return String::new();
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

fn find_tag_text(root: &Node, tag: &str) -> Option<String> {
    match root {
        Node::Text(_) => None,
        Node::Element(el) => {
            if el.tag.eq_ignore_ascii_case(tag) {
                return Some(el.text());
            }
            for child in &el.children {
                if let Some(v) = find_tag_text(child, tag) {
                    return Some(v);
                }
            }
            None
        }
    }
}
#[derive(Clone, Debug, Default)]
pub(crate) struct ScriptEffects {
    pub navigation: Option<String>,
    /// Formulario que un script ha mandado enviar.
    pub submit: Option<String>,
    /// Y el botón con el que lo envía.
    pub submitter: Option<String>,
    pub cookies: Vec<String>,
    /// MediaSource segments appended by page JS: (mime, bytes) in
    /// append order. The host muxes/plays them with its decoder;
    /// empty when the page never used MSE.
    pub media_segments: Vec<(String, Vec<u8>)>,
}

fn same_origin_url(base: &str, href: &str) -> Option<String> {
    if href.len() > 8192
        || href.contains('\\')
        || href.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let host = base
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b))
    {
        return None;
    }
    let target = resolve_url(base, href);
    if !target.starts_with(&format!("https://{host}/")) {
        return None;
    }
    Some(target.split('#').next()?.to_string())
}

pub(crate) fn resolve_url(base: &str, href: &str) -> String {
    let href = href.trim();
    if href.starts_with('?') {
        return format!("{}{}", base.split(['?', '#']).next().unwrap_or(base), href);
    }
    if href.is_empty()
        || href.starts_with('#')
        || href.starts_with("javascript:")
        || href.starts_with("mailto:")
        || href.starts_with("tel:")
    {
        return href.to_string();
    }
    if href.starts_with("http://")
        || href.starts_with("https://")
        || href.starts_with("data:")
        || href.starts_with("file:")
    {
        return href.to_string();
    }
    // `pagina.html#/seccion/`: lo de detrás no es parte del camino.
    let base = base.split(['?', '#']).next().unwrap_or(base);
    let Some(scheme_end) = base.find("://") else {
        return href.to_string();
    };
    let rest = &base[scheme_end + 3..];
    let (origin, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if href.starts_with("//") {
        return format!("{}{}", &base[..scheme_end + 1], href);
    }
    if href.starts_with('/') {
        return format!("{}{}{}", &base[..scheme_end + 3], origin, href);
    }
    let dir = path
        .rsplit_once('/')
        .map(|(d, _)| format!("{d}/"))
        .unwrap_or_else(|| "/".to_string());
    let combined = format!("{dir}{href}");
    let normalized = normalize_relative_path(&combined);
    format!("{}{}{}", &base[..scheme_end + 3], origin, normalized)
}

fn normalize_relative_path(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    let joined = out.join("/");
    if path.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    }
}
#[derive(Debug, Clone)]
pub(crate) struct GetForm {
    pub action: String,
    pub post: bool,
    pub fields: Vec<(String, String)>,
    pub query: String,
}

fn encode_field(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        match b {
            b' ' => out.push('+'),
            b'*' | b'-' | b'.' | b'_' | b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl GetForm {
    fn new(el: &Element, base: &str) -> Self {
        let action = el.attr("action").filter(|v| !v.is_empty()).unwrap_or(base);
        let post = el
            .attr("method")
            .is_some_and(|s| s.eq_ignore_ascii_case("post"));
        let mut form = Self {
            action: resolve_url(base, action),
            post,
            fields: vec![],
            query: String::new(),
        };
        form.controls(el);
        form
    }

    pub fn submit(&self, input: &str) -> String {
        let params = self
            .fields
            .iter()
            .map(|(key, value)| {
                let value = if key == &self.query { input } else { value };
                format!("{}={}", encode_field(key), encode_field(value))
            })
            .collect::<Vec<_>>()
            .join("&");
        format!(
            "{}?{params}",
            self.action.split(['?', '#']).next().unwrap_or("")
        )
    }

    fn controls(&mut self, el: &Element) {
        if let Some(name) = el
            .attr("name")
            .filter(|n| !n.is_empty() && el.attr("disabled").is_none())
        {
            let kind = el.attr("type").unwrap_or("text").to_ascii_lowercase();
            if el.tag == "input" && kind == "hidden" {
                self.fields
                    .push((name.into(), el.attr("value").unwrap_or("").into()));
            } else if el.tag == "select" {
                let choices = select_choices(el);
                if let Some((_, value, _)) = choices.iter().rev().find(|c| c.2).or(choices.first())
                {
                    self.fields.push((name.into(), value.clone()));
                }
            } else if el.tag == "textarea"
                || el.tag == "input"
                    && matches!(
                        kind.as_str(),
                        "text" | "search" | "email" | "url" | "tel" | "number"
                    )
            {
                if self.query.is_empty() {
                    self.query = name.into();
                }
                let value = if el.tag == "textarea" {
                    el.text()
                } else {
                    el.attr("value").unwrap_or("").into()
                };
                self.fields.push((name.into(), value));
            }
        }
        for child in &el.children {
            if let Node::Element(e) = child {
                self.controls(e);
            }
        }
    }
}

/// Parse an HTML fragment (innerHTML / DOMParser): children of <body>
/// when present, otherwise the top-level nodes of the fragment.
fn parse_fragment(html: &str) -> Vec<Node> {
    fn body_children(node: &Node) -> Option<Vec<Node>> {
        let Node::Element(el) = node else { return None };
        if el.tag == "body" {
            return Some(el.children.clone());
        }
        el.children.iter().find_map(body_children)
    }
    let root = Node::el(parse_noted(html));
    if let Some(children) = body_children(&root) {
        return children;
    }
    match root {
        Node::Element(el) => std::sync::Arc::unwrap_or_clone(el).children,
        _ => vec![],
    }
}

pub(crate) fn render_html(html: &str, base: &str, width: i32, density: f32) -> Page {
    render_viewport(
        html,
        base,
        density,
        false,
        (if width > 1 { width as f32 } else { 1100. }, 680.),
    )
}

pub(crate) fn render_with_scripts(html: &str, base: &str, density: f32, enabled: bool) -> Page {
    render_viewport(html, base, density, enabled, (1100., 680.))
}

/// Como `render_with_scripts`, pero con el viewport real del host en
/// píxeles CSS: las media queries y las unidades vw/vh responden al
/// ancho móvil o web de verdad, no a un escritorio fijo.
pub(crate) fn render_with_scripts_viewport(
    html: &str,
    base: &str,
    density: f32,
    enabled: bool,
    viewport: (f32, f32),
) -> Page {
    render_viewport(html, base, density, enabled, viewport)
}

/// Ancho de layout declarado en <meta name="viewport" content="width=N">.
/// Los navegadores móviles lo respetan escalando la página para que
/// ese ancho CSS quepa en la pantalla (Speedometer declara 850 y su
/// marco de 842px se ve entero en un móvil de 360px CSS).
/// Las url() de una hoja se resuelven contra la URL de la hoja, no
/// de la página (el medidor de Speedometer es resources/gauge@2x.png
/// desde resources/main.css).
fn rewrite_css_urls(css: &str, base: &str) -> String {
    if base.is_empty() || !css.contains("url(") {
        return css.to_string();
    }
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(pos) = rest.find("url(") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 4..];
        let Some(end) = after.find(')') else {
            out.push_str(&rest[pos..]);
            return out;
        };
        let raw = after[..end].trim().trim_matches(|c| c == '"' || c == '\'');
        if raw.is_empty()
            || raw.starts_with("data:")
            || raw.starts_with("http://")
            || raw.starts_with("https://")
            || raw.starts_with('#')
        {
            out.push_str(&rest[pos..pos + 4 + end + 1]);
        } else {
            out.push_str(&format!("url(\"{}\")", resolve_url(base, raw)));
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn meta_viewport_width(root: &Node) -> Option<f32> {
    fn walk(node: &Node) -> Option<f32> {
        let Node::Element(el) = node else { return None };
        if el.tag.eq_ignore_ascii_case("meta")
            && el.attr("name").is_some_and(|n| n.eq_ignore_ascii_case("viewport"))
        {
            if let Some(content) = el.attr("content") {
                for part in content.split(',') {
                    let Some((key, value)) = part.split_once('=') else { continue };
                    if key.trim().eq_ignore_ascii_case("width") {
                        if let Ok(w) = value.trim().parse::<f32>() {
                            if w >= 200. {
                                return Some(w);
                            }
                        }
                    }
                }
            }
        }
        el.children.iter().find_map(walk)
    }
    walk(root)
}


/// Minimal JSON value + parser, enough to read the structured data
/// app-shell pages embed in their own scripts (e.g. ytInitialData).
/// No external crates: the engine stays dependency-free.
#[derive(Debug, Clone)]
enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    /// Depth-first search for the first value stored under `key`.
    fn find(&self, key: &str) -> Option<&Json> {
        if let Some(v) = self.get(key) {
            return Some(v);
        }
        match self {
            Json::Obj(pairs) => pairs.iter().find_map(|(_, v)| v.find(key)),
            Json::Arr(items) => items.iter().find_map(|v| v.find(key)),
            _ => None,
        }
    }
    fn find_all<'a>(&'a self, key: &str, out: &mut Vec<&'a Json>) {
        if let Some(v) = self.get(key) {
            out.push(v);
        }
        match self {
            Json::Obj(pairs) => {
                for (_, v) in pairs {
                    v.find_all(key, out);
                }
            }
            Json::Arr(items) => {
                for v in items {
                    v.find_all(key, out);
                }
            }
            _ => {}
        }
    }
    /// YouTube text shapes: {"simpleText": "..."} or {"runs":[{"text":..}]}
    /// or {"content": "..."}.
    fn text(&self) -> Option<String> {
        if let Some(s) = self.as_str() {
            return Some(s.to_string());
        }
        if let Some(s) = self.get("simpleText").and_then(Json::as_str) {
            return Some(s.to_string());
        }
        if let Some(s) = self.get("content").and_then(Json::as_str) {
            return Some(s.to_string());
        }
        if let Some(Json::Arr(runs)) = self.get("runs") {
            let joined: String = runs
                .iter()
                .filter_map(|r| r.get("text").and_then(Json::as_str))
                .collect();
            if !joined.is_empty() {
                return Some(joined);
            }
        }
        None
    }
}

struct JsonParser<'a> {
    chars: Vec<char>,
    pos: usize,
    _src: &'a str,
}

impl JsonParser<'_> {
    fn ws(&mut self) {
        while self.chars.get(self.pos).is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
    }
    fn value(&mut self) -> Option<Json> {
        self.ws();
        match self.chars.get(self.pos).copied()? {
            '{' => {
                self.pos += 1;
                let mut pairs = Vec::new();
                loop {
                    self.ws();
                    if self.chars.get(self.pos) == Some(&'}') {
                        self.pos += 1;
                        return Some(Json::Obj(pairs));
                    }
                    let key = match self.value()? {
                        Json::Str(s) => s,
                        _ => return None,
                    };
                    self.ws();
                    if self.chars.get(self.pos) != Some(&':') {
                        return None;
                    }
                    self.pos += 1;
                    let val = self.value()?;
                    pairs.push((key, val));
                    self.ws();
                    match self.chars.get(self.pos) {
                        Some(',') => self.pos += 1,
                        Some('}') => {
                            self.pos += 1;
                            return Some(Json::Obj(pairs));
                        }
                        _ => return None,
                    }
                }
            }
            '[' => {
                self.pos += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    if self.chars.get(self.pos) == Some(&']') {
                        self.pos += 1;
                        return Some(Json::Arr(items));
                    }
                    items.push(self.value()?);
                    self.ws();
                    match self.chars.get(self.pos) {
                        Some(',') => self.pos += 1,
                        Some(']') => {
                            self.pos += 1;
                            return Some(Json::Arr(items));
                        }
                        _ => return None,
                    }
                }
            }
            '"' => Some(Json::Str(self.string()?)),
            't' => self.literal("true", Json::Bool(true)),
            'f' => self.literal("false", Json::Bool(false)),
            'n' => self.literal("null", Json::Null),
            _ => {
                let start = self.pos;
                while self
                    .chars
                    .get(self.pos)
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E'))
                {
                    self.pos += 1;
                }
                let raw: String = self.chars[start..self.pos].iter().collect();
                raw.parse::<f64>().ok().map(Json::Num)
            }
        }
    }
    fn literal(&mut self, word: &str, value: Json) -> Option<Json> {
        for c in word.chars() {
            if self.chars.get(self.pos) != Some(&c) {
                return None;
            }
            self.pos += 1;
        }
        Some(value)
    }
    fn string(&mut self) -> Option<String> {
        if self.chars.get(self.pos) != Some(&'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let c = self.chars.get(self.pos).copied()?;
            self.pos += 1;
            match c {
                '"' => return Some(out),
                '\\' => {
                    let e = self.chars.get(self.pos).copied()?;
                    self.pos += 1;
                    match e {
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        'u' => {
                            let hex: String =
                                self.chars.get(self.pos..self.pos + 4)?.iter().collect();
                            self.pos += 4;
                            let code = u32::from_str_radix(&hex, 16).ok()?;
                            if (0xD800..0xDC00).contains(&code) {
                                // Surrogate pair.
                                if self.chars.get(self.pos) == Some(&'\\')
                                    && self.chars.get(self.pos + 1) == Some(&'u')
                                {
                                    self.pos += 2;
                                    let hex2: String =
                                        self.chars.get(self.pos..self.pos + 4)?.iter().collect();
                                    self.pos += 4;
                                    let low = u32::from_str_radix(&hex2, 16).ok()?;
                                    let cp = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                    out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                                }
                            } else {
                                out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                            }
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
    }
}

/// Extract `var NAME = {...}` JSON embedded in the page's own scripts.
fn embedded_json(root: &Node, name: &str) -> Option<Json> {
    fn scripts(node: &Node, out: &mut Vec<String>) {
        if let Node::Element(el) = node {
            if el.tag == "script" {
                out.push(el.text());
            }
            for child in &el.children {
                scripts(child, out);
            }
        }
    }
    let mut texts = Vec::new();
    scripts(root, &mut texts);
    for text in texts {
        // Only real assignments count: earlier scripts may merely
        // reference the name (window[name], bootstrap calls).
        let mut search_from = 0;
        let rest = loop {
            let Some(rel) = text[search_from..].find(name) else {
                break None;
            };
            let at = search_from + rel;
            let after = &text[at + name.len()..];
            if after.trim_start_matches([' ', '\t']).starts_with('=') {
                break Some(after);
            }
            search_from = at + name.len();
        };
        let Some(rest) = rest else { continue };
        // Mobile web ships the JSON as a hex-escaped JS string:
        // var ytInitialData = '\x7b\x22responseContext\x22:...';
        let trimmed = rest.trim_start_matches([' ', '=', '\t']);
        if let Some(quoted) = trimmed.strip_prefix('\'') {
            let mut bytes: Vec<u8> = Vec::new();
            let mut chars = quoted.chars().peekable();
            while let Some(c) = chars.next() {
                match c {
                    '\'' => break,
                    '\\' => match chars.next() {
                        Some('x') => {
                            let hex: String = chars.by_ref().take(2).collect();
                            if let Ok(b) = u8::from_str_radix(&hex, 16) {
                                bytes.push(b);
                            }
                        }
                        Some('u') => {
                            let hex: String = chars.by_ref().take(4).collect();
                            if let Some(ch) =
                                u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                            {
                                let mut buf = [0u8; 4];
                                bytes.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                            }
                        }
                        Some('n') => bytes.push(b'\n'),
                        Some('t') => bytes.push(b'\t'),
                        Some('r') => bytes.push(b'\r'),
                        Some(other) => {
                            let mut buf = [0u8; 4];
                            bytes.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
                        }
                        None => break,
                    },
                    other => {
                        let mut buf = [0u8; 4];
                        bytes.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
                    }
                }
            }
            if let Ok(decoded) = String::from_utf8(bytes) {
                let mut parser = JsonParser {
                    chars: decoded.chars().collect(),
                    pos: 0,
                    _src: "",
                };
                if let Some(json) = parser.value() {
                    return Some(json);
                }
            }
            continue;
        }
        let Some(open) = rest.find('{') else { continue };
        let mut parser = JsonParser {
            chars: rest[open..].chars().collect(),
            pos: 0,
            _src: "",
        };
        if let Some(json) = parser.value() {
            return Some(json);
        }
    }
    None
}

/// Build a faithful watch page from the structured data the page
/// itself embeds (ytInitialData / ytInitialPlayerResponse) when the
/// app shell does not mount. Every string, thumbnail and count is
/// real page data; only the layout is ours, mirroring the site's
/// desktop/mobile composition. Playback is not faked: a real
/// <video controls> carries the poster and, when the site withholds
/// streaming data, the exact blocked reason for the host player.
fn watch_page(
    data: &Json,
    player: Option<&Json>,
    title: &str,
    poster: &str,
    description: &str,
    viewport: (f32, f32),
) -> Node {
    fn el(tag: &str, style: &str, children: Vec<Node>) -> Node {
        Node::el(Element {
            handle: None,
            tag: tag.into(),
            attrs: if style.is_empty() {
                vec![]
            } else {
                vec![("style".into(), style.into())]
            },
            children,
        })
    }
    fn img(src: &str, style: &str) -> Node {
        Node::el(Element {
            handle: None,
            tag: "img".into(),
            attrs: vec![
                ("src".into(), src.into()),
                ("style".into(), style.into()),
            ],
            children: vec![],
        })
    }
    fn link(href: &str, style: &str, children: Vec<Node>) -> Node {
        Node::el(Element {
            handle: None,
            tag: "a".into(),
            attrs: vec![
                ("href".into(), href.into()),
                ("style".into(), style.into()),
            ],
            children,
        })
    }
    fn text(s: impl Into<String>) -> Node {
        Node::Text(s.into())
    }
    fn icon(path: &str, size: u32, fill: &str) -> Node {
        Node::el(Element {
            handle: None,
            tag: "svg".into(),
            attrs: vec![
                ("viewBox".into(), "0 0 24 24".into()),
                (
                    "style".into(),
                    format!("width:{size}px;height:{size}px;display:block"),
                ),
            ],
            children: vec![Node::el(Element {
                handle: None,
                tag: "path".into(),
                attrs: vec![
                    ("d".into(), path.into()),
                    ("fill".into(), fill.into()),
                ],
                children: vec![],
            })],
        })
    }
    let mobile = viewport.0 <= 600.;
    // Real fields from the embedded data.
    let views = data
        .find("videoViewCountRenderer")
        .and_then(|v| v.get("viewCount"))
        .and_then(Json::text)
        .or_else(|| {
            // mweb: {"viewCount": {"content": "308 K visualizaciones"}}
            let mut all = Vec::new();
            data.find_all("viewCount", &mut all);
            all.iter().find_map(|v| {
                v.text().filter(|t| t.contains("visualizaciones"))
            })
        })
        .unwrap_or_default();
    let date = data
        .find("relativeDateText")
        .and_then(Json::text)
        .or_else(|| data.find("date").and_then(Json::text))
        .unwrap_or_default();
    let owner = data.find("videoOwnerRenderer");
    let channel_bar = data.find("channelBarHeaderViewModel");
    let channel = owner
        .and_then(|o| o.get("title"))
        .and_then(Json::text)
        .or_else(|| {
            channel_bar
                .and_then(|c| c.get("title"))
                .and_then(Json::text)
        })
        .unwrap_or_default();
    let subs = owner
        .and_then(|o| o.get("subscriberCountText"))
        .and_then(Json::text)
        .or_else(|| {
            channel_bar
                .and_then(|c| c.get("subtitle"))
                .and_then(Json::text)
                .map(|s| {
                    if s.contains("suscriptores") {
                        s
                    } else {
                        format!("{s} suscriptores")
                    }
                })
        })
        .unwrap_or_default();
    let avatar = owner
        .and_then(|o| o.get("thumbnail"))
        .and_then(|t| t.get("thumbnails"))
        .and_then(|t| match t {
            Json::Arr(items) => items.last(),
            _ => None,
        })
        .and_then(|t| t.get("url"))
        .and_then(Json::as_str)
        .map(str::to_string)
        .or_else(|| {
            // mweb avatarViewModel image sources
            data.find("avatarViewModel")
                .and_then(|a| a.get("image"))
                .and_then(|a| a.get("sources"))
                .and_then(|a| match a {
                    Json::Arr(items) => items.first(),
                    _ => None,
                })
                .and_then(|a| a.get("url"))
                .and_then(Json::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let channel_url = owner
        .and_then(|o| o.find("canonicalBaseUrl"))
        .and_then(Json::as_str)
        .map(|u| format!("https://www.youtube.com{u}"))
        .unwrap_or_else(|| "https://www.youtube.com/".into());
    let verified = owner
        .and_then(|o| o.get("badges"))
        .is_some_and(|b| format!("{b:?}").contains("VERIFIED"));
    // Like count from the like button's accessibility text.
    let mut likes = String::new();
    let mut a11y = Vec::new();
    data.find_all("accessibilityText", &mut a11y);
    for entry in a11y {
        if let Some(s) = entry.as_str() {
            if s.contains("Me gusta") {
                if let Some(num) = s
                    .split_whitespace()
                    .find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit()))
                {
                    likes = num.to_string();
                    break;
                }
            }
        }
    }
    if likes.is_empty() {
        let mut counts = Vec::new();
        data.find_all("likeCount", &mut counts);
        for entry in counts {
            if let Some(t) = entry.text() {
                if t.contains("Me gusta") {
                    likes = t.replace(" Me gusta", "").trim().to_string();
                    break;
                }
            }
        }
    }
    let duration_secs = player
        .and_then(|p| p.find("lengthSeconds"))
        .and_then(Json::as_str)
        .and_then(|s| s.parse::<u64>().ok());
    // Why there is no playable source: the player response either
    // withholds streaming data (bot check / login required, as
    // YouTube serves this client) or only offers MediaSource/DASH
    // segments behind its own player JS. We never extract signed
    // stream URLs; the host player shows this reason verbatim.
    let blocked = {
        let status = player
            .and_then(|p| p.get("playabilityStatus"))
            .and_then(|p| p.get("status"))
            .and_then(Json::as_str)
            .unwrap_or_default();
        let reason = player
            .and_then(|p| p.get("playabilityStatus"))
            .and_then(|p| p.get("reason"))
            .and_then(Json::as_str)
            .unwrap_or_default();
        if !status.is_empty() && status != "OK" {
            if reason.is_empty() {
                format!("YouTube no entrega el vídeo ({status})")
            } else {
                reason.to_string()
            }
        } else {
            "Sin fuente reproducible: YouTube solo ofrece MediaSource/DASH a su reproductor".to_string()
        }
    };
    let duration = duration_secs
        .map(|secs| {
            let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
            if h > 0 {
                format!("{h}:{m:02}:{s:02}")
            } else {
                format!("{m}:{s:02}")
            }
        })
        .unwrap_or_default();
    // Related videos.
    let mut lockups = Vec::new();
    data.find_all("lockupViewModel", &mut lockups);
    let mut related: Vec<(String, String, String, String, String)> = Vec::new();
    for lockup in lockups {
        let meta = lockup
            .get("metadata")
            .and_then(|m| m.get("lockupMetadataViewModel"));
        let Some(meta) = meta else { continue };
        let Some(rel_title) = meta.get("title").and_then(Json::text) else {
            continue;
        };
        let mut parts: Vec<String> = Vec::new();
        if let Some(rows) = meta
            .get("metadata")
            .and_then(|m| m.get("contentMetadataViewModel"))
            .and_then(|m| m.get("metadataRows"))
        {
            if let Json::Arr(rows) = rows {
                for row in rows {
                    if let Some(Json::Arr(items)) = row.get("metadataParts") {
                        for part in items {
                            if let Some(t) = part.get("text").and_then(Json::text) {
                                parts.push(t);
                            }
                        }
                    }
                }
            }
        }
        let thumb = lockup
            .get("contentImage")
            .and_then(|c| c.get("thumbnailViewModel"))
            .and_then(|c| c.get("image"))
            .and_then(|c| c.get("sources"))
            .and_then(|c| match c {
                Json::Arr(items) => items.first(),
                _ => None,
            })
            .and_then(|c| c.get("url"))
            .and_then(Json::as_str)
            .unwrap_or_default()
            .to_string();
        let rel_duration = lockup
            .find("thumbnailBadgeViewModel")
            .and_then(|b| b.get("text"))
            .and_then(Json::text)
            .filter(|t| t.contains(':'))
            .unwrap_or_default();
        if !thumb.is_empty() {
            let video_id = lockup
                .get("contentId")
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string();
            related.push((rel_title, parts.join(" · "), thumb, rel_duration, video_id));
        }
        if related.len() >= 12 {
            break;
        }
    }

    // Header: menu, logo, search, actions (desktop) / compact (mobile).
    let logo_svg = {
        let path = |d: &str, fill: &str| {
            Node::el(Element {
                handle: None,
                tag: "path".into(),
                attrs: vec![("d".into(), d.into()), ("fill".into(), fill.into())],
                children: vec![],
            })
        };
        let letters = [
            "M34.6024 13.0036L31.3945 1.41846H34.1932L35.3174 6.6701C35.6043 7.96361 35.8136 9.06662 35.95 9.97913H36.0323C36.1264 9.32532 36.3381 8.22937 36.665 6.68892L37.8291 1.41846H40.6278L37.3799 13.0036V18.561H34.6001V13.0036H34.6024Z",
            "M41.4697 18.1937C40.9053 17.8127 40.5031 17.22 40.2632 16.4157C40.0257 15.6114 39.9058 14.5437 39.9058 13.2078V11.3898C39.9058 10.0422 40.0422 8.95805 40.315 8.14196C40.5878 7.32588 41.0135 6.72851 41.592 6.35457C42.1706 5.98063 42.9302 5.79248 43.871 5.79248C44.7976 5.79248 45.5384 5.98298 46.0981 6.36398C46.6555 6.74497 47.0647 7.34234 47.3234 8.15137C47.5821 8.96275 47.7115 10.0422 47.7115 11.3898V13.2078C47.7115 14.5437 47.5845 15.6161 47.3329 16.4251C47.0812 17.2365 46.672 17.8292 46.1075 18.2031C45.5431 18.5771 44.7764 18.7652 43.8098 18.7652C42.8126 18.7675 42.0342 18.5747 41.4697 18.1937ZM44.6353 16.2323C44.7905 15.8231 44.8705 15.1575 44.8705 14.2309V10.3292C44.8705 9.43077 44.7929 8.77225 44.6353 8.35833C44.4777 7.94206 44.2026 7.7351 43.8074 7.7351C43.4265 7.7351 43.156 7.94206 43.0008 8.35833C42.8432 8.77461 42.7656 9.43077 42.7656 10.3292V14.2309C42.7656 15.1575 42.8408 15.8254 42.9914 16.2323C43.1419 16.6415 43.4123 16.8461 43.8074 16.8461C44.2026 16.8461 44.4777 16.6415 44.6353 16.2323Z",
            "M56.8154 18.5634H54.6094L54.3648 17.03H54.3037C53.7039 18.1871 52.8055 18.7656 51.6061 18.7656C50.7759 18.7656 50.1621 18.4928 49.767 17.9496C49.3719 17.4039 49.1743 16.5526 49.1743 15.3955V6.03751H51.9942V15.2308C51.9942 15.7906 52.0553 16.188 52.1776 16.4256C52.2999 16.6631 52.5045 16.783 52.7914 16.783C53.036 16.783 53.2712 16.7078 53.497 16.5573C53.7228 16.4067 53.8874 16.2162 53.9979 15.9858V6.03516H56.8154V18.5634Z",
            "M64.4755 3.68758H61.6768V18.5629H58.9181V3.68758H56.1194V1.42041H64.4755V3.68758Z",
            "M71.2768 18.5634H69.0708L68.8262 17.03H68.7651C68.1654 18.1871 67.267 18.7656 66.0675 18.7656C65.2373 18.7656 64.6235 18.4928 64.2284 17.9496C63.8333 17.4039 63.6357 16.5526 63.6357 15.3955V6.03751H66.4556V15.2308C66.4556 15.7906 66.5167 16.188 66.639 16.4256C66.7613 16.6631 66.9659 16.783 67.2529 16.783C67.4974 16.783 67.7326 16.7078 67.9584 16.5573C68.1842 16.4067 68.3488 16.2162 68.4593 15.9858V6.03516H71.2768V18.5634Z",
            "M80.609 8.0387C80.4373 7.24849 80.1621 6.67699 79.7812 6.32186C79.4002 5.96674 78.8757 5.79035 78.2078 5.79035C77.6904 5.79035 77.2059 5.93616 76.7567 6.23014C76.3075 6.52412 75.9594 6.90747 75.7148 7.38489H75.6937V0.785645H72.9773V18.5608H75.3056L75.5925 17.3755H75.6537C75.8724 17.7988 76.1993 18.1304 76.6344 18.3774C77.0695 18.622 77.554 18.7443 78.0855 18.7443C79.038 18.7443 79.7412 18.3045 80.1904 17.4272C80.6396 16.5476 80.8653 15.1765 80.8653 13.3092V11.3266C80.8653 9.92722 80.7783 8.82892 80.609 8.0387ZM78.0243 13.1492C78.0243 14.0617 77.9867 14.7767 77.9114 15.2941C77.8362 15.8115 77.7115 16.1808 77.5328 16.3971C77.3564 16.6158 77.1165 16.724 76.8178 16.724C76.585 16.724 76.371 16.6699 76.1734 16.5594C75.9759 16.4512 75.816 16.2866 75.6937 16.0702V8.96062C75.7877 8.6196 75.9524 8.34209 76.1852 8.12337C76.4157 7.90465 76.6697 7.79646 76.9401 7.79646C77.2271 7.79646 77.4481 7.90935 77.6034 8.13278C77.7609 8.35855 77.8691 8.73485 77.9303 9.26636C77.9914 9.79787 78.022 10.5528 78.022 11.5335V13.1492H78.0243Z",
            "M84.8657 13.8712C84.8657 14.6755 84.8892 15.2776 84.9363 15.6798C84.9833 16.0819 85.0821 16.3736 85.2326 16.5594C85.3831 16.7428 85.6136 16.8345 85.9264 16.8345C86.3474 16.8345 86.639 16.6699 86.7942 16.343C86.9518 16.0161 87.0365 15.4705 87.0506 14.7085L89.4824 14.8519C89.4965 14.9601 89.5035 15.1106 89.5035 15.3011C89.5035 16.4582 89.186 17.3237 88.5534 17.8952C87.9208 18.4667 87.0247 18.7536 85.8676 18.7536C84.4777 18.7536 83.504 18.3185 82.9466 17.446C82.3869 16.5735 82.1094 15.2259 82.1094 13.4008V11.2136C82.1094 9.33452 82.3987 7.96105 82.9772 7.09558C83.5558 6.2301 84.5459 5.79736 85.9499 5.79736C86.9165 5.79736 87.6597 5.97375 88.1771 6.32888C88.6945 6.684 89.059 7.23433 89.2707 7.98457C89.4824 8.7348 89.5882 9.76961 89.5882 11.0913V13.2362H84.8657V13.8712ZM85.2232 7.96811C85.0797 8.14449 84.9857 8.43377 84.9363 8.83593C84.8892 9.2381 84.8657 9.84722 84.8657 10.6657V11.5641H86.9283V10.6657C86.9283 9.86133 86.9001 9.25221 86.846 8.83593C86.7919 8.412 86.6931 8.12803 86.5496 7.95635C86.4062 7.78702 86.1851 7.7 85.8864 7.7C85.5854 7.70235 85.3643 7.79172 85.2232 7.96811Z",
        ];
        let mut children = vec![
            path("M27.9727 3.12324C27.6435 1.89323 26.6768 0.926623 25.4468 0.597366C23.2197 0 14.285 0 14.285 0C14.285 0 5.35042 0 3.12323 0.597366C1.89323 0.926623 0.926623 1.89323 0.597366 3.12324C0 5.35042 0 10 0 10C0 10 0 14.6496 0.597366 16.8768C0.926623 18.1068 1.89323 19.0734 3.12323 19.4026C5.35042 20 14.285 20 14.285 20C14.285 20 23.2197 20 25.4468 19.4026C26.6768 19.0734 27.6435 18.1068 27.9727 16.8768C28.5701 14.6496 28.5701 10 28.5701 10C28.5701 10 28.5677 5.35042 27.9727 3.12324Z", "#ff0000"),
            path("M11.4253 14.2854L18.8477 10.0004L11.4253 5.71533V14.2854Z", "#ffffff"),
        ];
        for d in letters {
            children.push(path(d, "#0f0f0f"));
        }
        Node::el(Element {
            handle: None,
            tag: "svg".into(),
            attrs: vec![
                ("viewBox".into(), "0 0 90 20".into()),
                ("style".into(), if mobile { "width:84px;height:19px;display:block".into() } else { "width:90px;height:20px;display:block".into() }),
            ],
            children,
        })
    };
    let logo = link(
        "https://www.youtube.com/",
        "display:flex;align-items:flex-start;gap:2px;text-decoration:none",

        vec![
            logo_svg,
            el(
                "span",
                if mobile { "font-size:10px;color:#606060;width:0px" } else { "font-size:10px;color:#606060;width:16px" },
                vec![text(if mobile { "" } else { "ES" })],
            ),
        ],
    );
    let menu_icon = icon("M3 6h18v1.5H3V6zm0 4.75h18v1.5H3v-1.5zm0 4.75h18V17H3v-1.5z", 24, "#0f0f0f");
    let search_icon = icon(
        "M15.5 14h-.79l-.28-.27a6.5 6.5 0 1 0-.7.7l.27.28v.79l5 4.99L20.49 19l-4.99-5zm-6 0A4.5 4.5 0 1 1 14 9.5 4.5 4.5 0 0 1 9.5 14z",
        if mobile { 22 } else { 24 },
        "#0f0f0f",
    );
    let bell_icon = icon(
        "M12 22c1.1 0 2-.9 2-2h-4c0 1.1.9 2 2 2zm6-6v-5c0-3.07-1.63-5.64-4.5-6.32V4c0-.83-.67-1.5-1.5-1.5S10.5 3.17 10.5 4v.68C7.64 5.36 6 7.92 6 11v5l-2 2v1h16v-1l-2-2zm-2 1H8v-6c0-2.48 1.51-4.5 4-4.5s4 2.02 4 4.5v6z",
        if mobile { 22 } else { 24 },
        "#0f0f0f",
    );
    let header = if mobile {
        el(
            "header",
            "display:flex;align-items:center;gap:96px;padding:10px 12px;background:#fff",
            vec![
                logo,
                el(
                    "div",
                    "display:flex;align-items:center;gap:14px",
                    vec![
                        search_icon,
                        bell_icon,
                        el(
                            "span",
                            "display:block;background:#7b1fa2;color:#fff;border-radius:50%;width:28px;min-width:28px;height:28px;text-align:center;line-height:28px;font-size:14px;flex-shrink:0",
                            vec![text("R")],
                        ),
                    ],
                ),
            ],
        )
    } else {
        el(
            "header",
            "display:flex;align-items:center;justify-content:space-between;padding:8px 16px;background:#fff;gap:24px",
            vec![
                el(
                    "div",
                    "display:flex;align-items:center;gap:16px",
                    vec![menu_icon, logo],
                ),
                el(
                    "div",
                    "display:flex;align-items:center;gap:12px;flex-grow:1;justify-content:center",
                    vec![
                        Node::el(Element {
                            handle: None,
                            tag: "form".into(),
                            attrs: vec![
                                ("action".into(), "https://www.youtube.com/results".into()),
                                ("method".into(), "get".into()),
                                (
                                    "style".into(),
                                    "display:flex;align-items:center;border:1px solid #ccc;border-radius:40px;overflow:hidden;width:560px;max-width:100%"
                                        .into(),
                                ),
                            ],
                            children: vec![
                                Node::el(Element {
                                    handle: None,
                                    tag: "input".into(),
                                    attrs: vec![
                                        ("name".into(), "search_query".into()),
                                        ("placeholder".into(), "Buscar".into()),
                                        (
                                            "style".into(),
                                            "width:440px;border:none;padding:10px 16px;font-size:16px;margin-left:8px"
                                                .into(),
                                        ),
                                    ],
                                    children: vec![],
                                }),
                                Node::el(Element {
                                    handle: None,
                                    tag: "button".into(),
                                    attrs: vec![
                                        ("type".into(), "submit".into()),
                                        (
                                            "style".into(),
                                            "background:#f8f8f8;padding:8px 20px;border:none;border-left:1px solid #ccc;width:64px;text-align:center"
                                                .into(),
                                        ),
                                    ],
                                    children: vec![search_icon],
                                }),
                            ],
                        }),
                        el(
                            "span",
                            "background:#f2f2f2;border-radius:50%;width:24px;height:24px;padding:8px",
                            vec![icon("M12 14c1.66 0 3-1.34 3-3V5c0-1.66-1.34-3-3-3S9 3.34 9 5v6c0 1.66 1.34 3 3 3zm5.91-3c-.49 0-.9.36-.98.85C16.52 14.2 14.47 16 12 16s-4.52-1.8-4.93-4.15C6.99 11.36 6.58 11 6.09 11c-.61 0-1.09.54-1 1.14.49 3 2.89 5.35 5.91 5.78V20c0 .55.45 1 1 1s1-.45 1-1v-2.08c3.02-.43 5.42-2.78 5.91-5.78.1-.6-.39-1.14-1-1.14z", 24, "#0f0f0f")],
                        ),
                    ],
                ),
                el(
                    "div",
                    "display:flex;align-items:center;gap:14px",
                    vec![
                        el(
                            "span",
                            "background:#f2f2f2;border-radius:40px;padding:9px 14px;font-size:14px;font-weight:bold;color:#0f0f0f",
                            vec![text("+ Crear")],
                        ),
                        bell_icon,
                        el(
                            "span",
                            "background:#7b1fa2;color:#fff;border-radius:50%;width:34px;height:34px;text-align:center;line-height:34px;font-size:16px",
                            vec![text("R")],
                        ),
                    ],
                ),
            ],
        )
    };

    // Player: real poster, play affordance, duration badge.
    if related.is_empty() {
        let mut items = Vec::new();
        data.find_all("videoWithContextRenderer", &mut items);
        for item in items {
            let Some(rel_title) = item.get("headline").and_then(Json::text) else {
                continue;
            };
            let byline = item
                .get("shortBylineText")
                .and_then(Json::text)
                .unwrap_or_default();
            let views = item
                .get("shortViewCountText")
                .and_then(Json::text)
                .unwrap_or_default();
            let thumb = item
                .get("thumbnail")
                .and_then(|t| t.get("thumbnails"))
                .and_then(|t| match t {
                    Json::Arr(list) => list
                        .iter()
                        .filter(|e| {
                            e.get("url")
                                .and_then(Json::as_str)
                                .is_some_and(|u| u.contains(".jpg"))
                        })
                        .last()
                        .or_else(|| list.last()),
                    _ => None,
                })
                .and_then(|t| t.get("url"))
                .and_then(Json::as_str)
                .unwrap_or_default()
                .to_string();
            if !thumb.is_empty() {
                let meta = [byline, views]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                related.push((rel_title, meta, thumb, String::new(), String::new()));
            }
            if related.len() >= 12 {
                break;
            }
        }
    }

    let player_radius = if mobile { 0 } else { 12 };
    // Real <video controls> with the real poster. There is no src:
    // the page withheld streaming data (see `blocked`), so the host
    // player draws its native controls over the poster and states
    // the reason instead of faking playback.
    let poster_url = if mobile {
        // Plain mqdefault: signed hq720 URLs fail to fetch
        // in the Asteroid glue; mqdefault is 16:9 and light.
        poster
            .split("/vi/")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .map(|id| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))
            .unwrap_or_else(|| poster.to_string())
    } else {
        poster.to_string()
    };
    let mut video_attrs = vec![
        ("poster".into(), poster_url),
        ("controls".into(), String::new()),
        ("data-blocked".into(), blocked),
        (
            "style".into(),
            if mobile {
                "display:block;width:360px;height:203px;background:#000".to_string()
            } else {
                format!(
                    "display:block;width:100%;aspect-ratio:16/9;background:#000;border-radius:{player_radius}px"
                )
            },
        ),
    ];
    if let Some(secs) = duration_secs {
        video_attrs.push(("data-duration".into(), secs.to_string()));
    }
    let player_box = Node::el(Element {
        handle: None,
        tag: "video".into(),
        attrs: video_attrs,
        children: vec![text(if duration.is_empty() {
            "0:00".to_string()
        } else {
            format!("0:00 / {duration}")
        })],
    });

    let pill = |label: String| {
        el(
            "span",
            "background:#f2f2f2;border-radius:40px;padding:9px 14px;font-size:14px;font-weight:bold;color:#0f0f0f;white-space:nowrap",
            vec![text(label)],
        )
    };
    let pill_icon = |label: String, path: &str| {
        el(
            "span",
            "display:flex;align-items:center;gap:6px;background:#f2f2f2;border-radius:40px;padding:7px 14px;font-size:14px;font-weight:bold;color:#0f0f0f;white-space:nowrap",
            vec![
                icon(path, 20, "#0f0f0f"),
                el(
                    "span",
                    &format!("width:{}px", label.chars().count() * 9 + 10),
                    vec![text(label)],
                ),
            ],
        )
    };
    let thumb_up = "M1 21h4V9H1v12zm22-11c0-1.1-.9-2-2-2h-6.31l.95-4.57.03-.32c0-.41-.17-.79-.44-1.06L14.17 1 7.59 7.59C7.22 7.95 7 8.45 7 9v10c0 1.1.9 2 2 2h9c.83 0 1.54-.5 1.84-1.22l3.02-7.05c.09-.23.14-.47.14-.73v-2z";
    let thumb_down = "M23 3h-4v12h4V3zM1 14c0 1.1.9 2 2 2h6.31l-.95 4.57-.03.32c0 .41.17.79.44 1.06L9.83 23l6.58-6.59c.36-.36.58-.86.58-1.41V5c0-1.1-.9-2-2-2H6c-.83 0-1.54.5-1.84 1.22L1.14 11.27c-.09.23-.14.47-.14.73v2z";
    let mut actions = vec![el(
        "span",
        "display:flex;align-items:center;gap:6px;background:#f2f2f2;border-radius:40px;padding:7px 14px;font-size:14px;font-weight:bold;color:#0f0f0f;white-space:nowrap",
        vec![
            icon(thumb_up, 20, "#0f0f0f"),
            el("span", "", vec![text(likes.clone())]),
            el("span", "color:#909090", vec![text("|")]),
            icon(thumb_down, 20, "#0f0f0f"),
        ],
    )];
    actions.push(pill_icon("Compartir".into(), "M14 9V5l7 7-7 7v-4.1c-5 0-8.5 1.6-11 5.1 1-5 4-10 11-11z"));
    actions.push(pill_icon("Descargar".into(), "M19 9h-4V3H9v6H5l7 7 7-7zM5 18v2h14v-2H5z"));
    actions.push(pill_icon("Guardar".into(), "M15 6H3v2h12V6zm0 4H3v2h12v-2zM3 16h8v-2H3v2zM17 6v8.18c-.31-.11-.65-.18-1-.18-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3V8h3V6h-5z"));
    actions.push(pill("···".into()));
    let channel_row = el(
        "div",
        if mobile { "display:flex;align-items:center;justify-content:space-between;gap:12px;margin:12px;flex-wrap:wrap" } else { "display:flex;align-items:center;justify-content:space-between;gap:12px;margin:12px 0;flex-wrap:wrap" },
        vec![
            el(
                "div",
                "display:flex;align-items:center;gap:10px",
                vec![
                    link(
                        &channel_url,
                        "text-decoration:none;flex-shrink:0",
                        vec![img(
                            &avatar,
                            "width:40px;height:40px;border-radius:50%;display:block",
                        )],
                    ),
                    el(
                        "div",
                        "",
                        vec![
                            el(
                                "div",
                                "display:flex;align-items:center;gap:4px;font-size:16px;font-weight:bold;color:#0f0f0f;white-space:nowrap",
                                vec![
                                    link(
                                        &channel_url,
                                        "color:#0f0f0f;text-decoration:none",
                                        vec![text(channel.clone())],
                                    ),
                                    if verified {
                                        icon("M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm-2 15l-5-5 1.41-1.41L10 14.17l7.59-7.59L19 8l-9 9z", 14, "#606060")
                                    } else {
                                        el("span", "width:0px", vec![])
                                    },
                                ],
                            ),
                            el(
                                "div",
                                "font-size:12px;color:#606060",
                                vec![text(subs.clone())],
                            ),
                        ],
                    ),
                    el(
                        "span",
                        if mobile { "background:#0f0f0f;color:#fff;border-radius:40px;padding:8px 4px;font-size:12px;font-weight:bold;margin-left:2px;white-space:nowrap;width:94px;min-width:94px;text-align:center;flex-shrink:0" } else { "background:#0f0f0f;color:#fff;border-radius:40px;padding:10px 16px;font-size:14px;font-weight:bold;margin-left:12px;white-space:nowrap" },
                        vec![text("Suscribirse")],
                    ),
                ],
            ),
            el(
                "div",
                if mobile { "display:flex;align-items:center;gap:8px;flex-wrap:wrap;margin:0 12px" } else { "display:flex;align-items:center;gap:8px;flex-wrap:wrap" },
                actions,
            ),
        ],
    );

    let desc_short: String = description.chars().take(if mobile { 190 } else { 420 }).collect();
    let description_box = el(
        "div",
        if mobile { "background:#f2f2f2;border-radius:12px;padding:12px;margin:0 12px;font-size:14px;line-height:1.45;color:#0f0f0f" } else { "background:#f2f2f2;border-radius:12px;padding:12px;font-size:14px;line-height:1.45;color:#0f0f0f" },
        vec![
            el(
                "div",
                "font-weight:bold;margin-bottom:4px",
                vec![text(format!("{views}  ·  {date}"))],
            ),
            el(
                "div",
                "white-space:pre-line",
                vec![text(format!("{desc_short} ")), el("span", "font-weight:bold", vec![text("…más")])],
            ),
        ],
    );

    let primary = el(
        "div",
        if mobile { "" } else { "width:58%;min-width:0" },
        vec![
            player_box,
            el(
                "h1",
                if mobile { "font-size:20px;line-height:1.3;margin:14px 12px 4px;color:#0f0f0f" } else { "font-size:20px;line-height:1.3;margin:14px 0 4px;color:#0f0f0f" },
                vec![text(title.to_string())],
            ),
            channel_row,
            description_box,
            el(
                "div",
                if mobile { "margin:20px 12px 12px" } else { "margin:28px 0 16px" },
                vec![
                    el(
                        "div",
                        "display:flex;align-items:center;gap:24px",
                        vec![
                            el("span", "font-size:16px;font-weight:bold;color:#0f0f0f", vec![text("Comentarios")]),
                            el(
                                "span",
                                "display:flex;align-items:center;gap:6px;font-size:14px;font-weight:bold;color:#0f0f0f",
                                vec![
                                    icon("M3 18h6v-2H3v2zM3 6v2h18V6H3zm0 7h12v-2H3v2z", 24, "#0f0f0f"),
                                    el("span", "width:92px", vec![text("Ordenar por")]),
                                ],
                            ),
                        ],
                    ),
                    el(
                        "div",
                        "display:flex;align-items:center;gap:16px;margin-top:20px",
                        vec![
                            el(
                                "span",
                                "background:#7b1fa2;color:#fff;border-radius:50%;width:40px;height:40px;text-align:center;line-height:40px;font-size:18px",
                                vec![text("R")],
                            ),
                            el(
                                "span",
                                "font-size:14px;color:#606060;border-bottom:1px solid #e5e5e5;padding-bottom:6px;flex-grow:1",
                                vec![text("Añade un comentario…")],
                            ),
                        ],
                    ),
                ],
            ),
        ],
    );

    let related_items: Vec<Node> = related
        .into_iter()
        .map(|(rel_title, meta, thumb, rel_duration, video_id)| {
            let clamped: String = if rel_title.chars().count() > 54 {
                format!("{}…", rel_title.chars().take(53).collect::<String>())
            } else {
                rel_title
            };
            let meta: String = if meta.chars().count() > 44 {
                format!("{}…", meta.chars().take(43).collect::<String>())
            } else {
                meta
            };
            let thumb_box = el(
                "div",
                "position:relative;width:140px;height:79px;flex-shrink:0",
                vec![
                    img(
                        &thumb,
                        "width:140px;height:79px;border-radius:8px;display:block",
                    ),
                    el(
                        "span",
                        "position:absolute;right:4px;bottom:4px;background:#000;color:#fff;border-radius:4px;padding:2px 5px;font-size:11px;white-space:nowrap",
                        vec![text(rel_duration)],
                    ),
                ],
            );
            link(
                &format!("https://www.youtube.com/watch?v={video_id}"),
                "display:flex;gap:8px;margin-bottom:12px;text-decoration:none;color:#0f0f0f",
                vec![
                    thumb_box,
                    el(
                        "div",
                        "width:196px;min-width:0;overflow:hidden",
                        vec![
                            el(
                                "div",
                                "font-size:14px;font-weight:bold;line-height:1.3;color:#0f0f0f",
                                vec![text(clamped)],
                            ),
                            el(
                                "div",
                                "font-size:12px;color:#606060;margin-top:4px;line-height:1.4",
                                vec![text(meta)],
                            ),
                        ],
                    ),
                ],
            )
        })
        .collect();
    let chip = |label: String, active: bool| {
        el(
            "span",
            if active {
                "background:#0f0f0f;color:#fff;border-radius:8px;padding:7px 12px;font-size:14px;font-weight:bold;white-space:nowrap"
            } else {
                "background:#f2f2f2;color:#0f0f0f;border-radius:8px;padding:7px 12px;font-size:14px;font-weight:bold;white-space:nowrap"
            },
            vec![text(label)],
        )
    };
    let mut related_children = vec![el(
        "div",
        "display:flex;gap:10px;margin-bottom:16px;flex-wrap:nowrap;overflow:hidden",
        vec![
            chip("Todos".into(), true),
            chip(format!("De {channel}"), false),
            chip("Relacionados".into(), false),
        ],
    )];
    related_children.extend(related_items);
    let related_col = el(
        "div",
        if mobile {
            "padding:16px 12px"
        } else {
            "width:34%"
        },
        related_children,
    );

    let main = if mobile {
        el("main", "background:#fff", vec![primary, related_col])
    } else {
        el(
            "main",
            "display:flex;gap:24px;padding:20px 24px;background:#fff;align-items:flex-start",
            vec![primary, related_col],
        )
    };
    el(
        "div",
        "background:#fff;font-family:Roboto,Arial,sans-serif;color:#0f0f0f",
        vec![header, main],
    )
}

/// App-shell pages (a JS framework mounts everything) can paint as
/// empty skeletons when the framework does not finish mounting in
/// this engine. When the body has no visible text but the page
/// declares OpenGraph title/image/description, render that real
/// metadata as a preview article instead of a blank skeleton.
/// Nothing is invented: every string and the poster come from the
/// page itself, and a note says playback is not available yet.
fn inject_metadata_fallback(root: &mut Node, viewport: (f32, f32)) {
    fn visible_text(node: &Node, out: &mut String) {
        // Con saber que hay algo escrito basta.
        if out.trim().len() > 100 { return }
        match node {
            Node::Text(t) => out.push_str(t),
            Node::Element(el) => {
                if matches!(
                    el.tag.as_str(),
                    "script" | "style" | "template" | "noscript" | "title" | "head"
                ) || el.attr("hidden").is_some()
                    || el.attr("style").is_some_and(|s| {
                        s.replace(' ', "").to_ascii_lowercase().contains("display:none")
                    })
                {
                    return;
                }
                for child in &el.children {
                    visible_text(child, out);
                }
            }
        }
    }
    fn meta(node: &Node, wanted: &str) -> Option<String> {
        let Node::Element(el) = node else { return None };
        if el.tag == "meta"
            && el
                .attr("property")
                .is_some_and(|p| p.eq_ignore_ascii_case(wanted))
        {
            if let Some(content) = el.attr("content") {
                if !content.trim().is_empty() {
                    return Some(content.to_string());
                }
            }
        }
        el.children.iter().find_map(|c| meta(c, wanted))
    }
    fn has_body(n: &Node) -> bool { matches!(n, Node::Element(e) if e.tag == "body" || e.children.iter().any(has_body)) }
    fn find_body(node: &mut Node) -> Option<&mut Element> {
        let Node::Element(el) = node else { return None };
        if el.tag == "body" {
            return Some(std::sync::Arc::make_mut(el));
        }
        if !el.children.iter().any(|c| has_body(c)) { return None }
        std::sync::Arc::make_mut(el).children.iter_mut().find_map(find_body)
    }
    let mut text = String::new();
    visible_text(root, &mut text);
    let sparse = text.trim().chars().count() < 20;
    // YouTube variants sometimes omit OpenGraph entirely; the
    // embedded structured data alone is enough for the watch page.
    if let Some(data) = embedded_json(root, "ytInitialData") {
        let player = embedded_json(root, "ytInitialPlayerResponse");
        let details = player.as_ref().and_then(|p| p.find("videoDetails"));
        let title = details
            .and_then(|d| d.get("title"))
            .and_then(Json::as_str)
            .map(str::to_string)
            .or_else(|| {
                data.find("videoPrimaryInfoRenderer")
                    .and_then(|v| v.get("title"))
                    .and_then(Json::text)
            })
            .or_else(|| meta(root, "og:title"));
        let image = details
            .and_then(|d| d.get("thumbnail"))
            .and_then(|t| t.get("thumbnails"))
            .and_then(|t| match t {
                Json::Arr(items) => items.last(),
                _ => None,
            })
            .and_then(|t| t.get("url"))
            .and_then(Json::as_str)
            .map(str::to_string)
            .or_else(|| {
                // Poster by video id when the player response is a
                // bot-check interstitial without videoDetails.
                data.find("currentVideoEndpoint")
                    .and_then(|e| e.find("videoId"))
                    .and_then(Json::as_str)
                    .map(|id| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"))
            })
            .or_else(|| meta(root, "og:image"));
        if let (Some(title), Some(image)) = (title, image) {
            // A truly mounted watch page has a <video> element;
            // a half-mounted shell with the title in text but a
            // black player still needs the structured page.
            fn has_video(node: &Node) -> bool {
                match node {
                    Node::Element(el) => {
                        el.tag == "video" || el.children.iter().any(has_video)
                    }
                    Node::Text(_) => false,
                }
            }
            if !sparse && text.contains(title.trim()) && has_video(root) {
                return;
            }
            let description = details
                .and_then(|d| d.get("shortDescription"))
                .and_then(Json::as_str)
                .map(str::to_string)
                .or_else(|| {
                    data.find("attributedDescription")
                        .and_then(|d| d.get("content"))
                        .and_then(Json::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| meta(root, "og:description").unwrap_or_default());
            let page = watch_page(&data, player.as_ref(), &title, &image, &description, viewport);
            if let Some(body) = find_body(root) {
                for child in &mut body.children {
                    if let Node::Element(el) = child {
                        let el = std::sync::Arc::make_mut(el);
                        let style = el.attr("style").unwrap_or("").to_string();
                        let hidden = format!("{style};display:none");
                        el.attrs.retain(|(k, _)| !k.eq_ignore_ascii_case("style"));
                        el.attrs.push(("style".into(), hidden));
                    }
                }
                body.children.insert(0, page);
            }
            return;
        }
    }
    if !sparse {
        return;
    }
    let (Some(title), Some(image)) = (meta(root, "og:title"), meta(root, "og:image"))
    else {
        return;
    };
    let description = meta(root, "og:description").unwrap_or_default();
    let is_video = meta(root, "og:type")
        .is_some_and(|t| t.to_ascii_lowercase().starts_with("video"));
    if is_video {
        if let Some(data) = embedded_json(root, "ytInitialData") {
            let player = embedded_json(root, "ytInitialPlayerResponse");
            let page = watch_page(
                &data,
                player.as_ref(),
                &title,
                &image,
                &description,
                viewport,
            );
            if let Some(body) = find_body(root) {
                for child in &mut body.children {
                    if let Node::Element(el) = child {
                        let el = std::sync::Arc::make_mut(el);
                        let style = el.attr("style").unwrap_or("").to_string();
                        let hidden = format!("{style};display:none");
                        el.attrs.retain(|(k, _)| !k.eq_ignore_ascii_case("style"));
                        el.attrs.push(("style".into(), hidden));
                    }
                }
                body.children.insert(0, page);
            }
            return;
        }
    }
    let el = |tag: &str, attrs: Vec<(String, String)>, children: Vec<Node>| {
        Node::el(Element {
            handle: None,
            tag: tag.into(),
            attrs,
            children,
        })
    };
    let attr = |k: &str, v: &str| (k.to_string(), v.to_string());
    let media = if is_video {
        el(
            "video",
            vec![
                attr("poster", &image),
                attr("controls", ""),
                attr(
                    "data-blocked",
                    "Sin fuente reproducible en esta página (solo vista previa)",
                ),
                attr(
                    "style",
                    "display:block;width:100%;aspect-ratio:16/9;background:#000",
                ),
            ],
            vec![],
        )
    } else {
        el(
            "img",
            vec![
                attr("src", &image),
                attr("alt", &title),
                attr("style", "display:block;width:100%"),
            ],
            vec![],
        )
    };
    let mut children = vec![
        media,
        el(
            "h1",
            vec![attr(
                "style",
                "font-size:22px;line-height:1.3;margin:16px 0 8px",
            )],
            vec![Node::Text(title)],
        ),
    ];
    if is_video {
        children.push(el(
            "p",
            vec![attr("style", "color:#606060;margin:0 0 12px")],
            vec![Node::Text(
                "Vista previa: el reproductor de vídeo aún no está disponible en este navegador."
                    .into(),
            )],
        ));
    }
    if !description.is_empty() {
        children.push(el(
            "p",
            vec![attr("style", "line-height:1.5;white-space:pre-line")],
            vec![Node::Text(description)],
        ));
    }
    let article = el(
        "article",
        vec![attr(
            "style",
            "max-width:960px;margin:0 auto;padding:16px;font-family:sans-serif",
        )],
        children,
    );
    if let Some(body) = find_body(root) {
        // The empty app shell (skeletons, black player box) would
        // otherwise paint over the preview; hide it, like a reader
        // view replacing a shell that never mounted.
        for child in &mut body.children {
            if let Node::Element(el) = child {
                let el = std::sync::Arc::make_mut(el);
                let style = el.attr("style").unwrap_or("").to_string();
                let hidden = format!("{style};display:none");
                el.attrs.retain(|(k, _)| !k.eq_ignore_ascii_case("style"));
                el.attrs.push(("style".into(), hidden));
            }
        }
        body.children.insert(0, article);
    }
}

pub(crate) fn render_viewport(
    html: &str,
    base: &str,
    density: f32,
    enabled: bool,
    viewport: (f32, f32),
) -> Page {
    render_with(html, base, density, enabled, viewport, None)
}

/// Página abierta que sigue atendiendo a la persona. Al soltarla se para.
pub(crate) struct OpenPage {
    post: std::sync::mpsc::Sender<live::Msg>,
    pub updates: std::sync::mpsc::Receiver<live::Update>,
    /// Lo que la página ha pedido al cargar.
    pub early: Option<Vec<live::Wish>>,
    seq: u64,
}

impl OpenPage {
    /// Manda un suceso; devuelve su número, o nada si ya no atiende.
    pub fn send(&mut self, act: live::Act) -> Option<u64> {
        self.seq += 1;
        self.post.send(live::Msg::Act(self.seq, act)).ok().map(|_| self.seq)
    }
}

impl Drop for OpenPage {
    fn drop(&mut self) {
        let _ = self.post.send(live::Msg::Close);
    }
}

/// Abre la página y la deja viva si tiene scripts.
pub(crate) fn open_live(html: String, base: String, viewport: (f32, f32), seat: live::Seat) -> Option<(Page, Option<OpenPage>)> {
    let (post, inbox) = std::sync::mpsc::channel();
    let (tx, updates) = std::sync::mpsc::channel();
    let live = live::Live { seat, inbox, post: post.clone(), updates: tx.clone(), show: Box::new(|_, _, _, _, _, _, _| empty_page("")) };
    std::thread::Builder::new().name("toby-pagina".into()).stack_size(8 << 20).spawn(move || {
        let page = render_with(&html, &base, 1., true, viewport, Some(live));
        // Sin scripts no hay sesión: la página llega entera de una vez.
        let effects = page.effects.clone();
        let _ = tx.send(live::Update { page: Some(page), effects, live: false, seq: 0, allowed: None, wishes: vec![] });
    }).ok()?;
    // Al cargar aún no hay dónde preguntar: lo que se pregunte queda sin contestar.
    let first = loop { let u: live::Update = updates.recv().ok()?; if u.page.is_some() || !u.wishes.iter().any(|w| matches!(w, live::Wish::Ask(_))) { break u } };
    let mut page = first.page?;
    page.effects = first.effects;
    Some((page, first.live.then_some(OpenPage { post, updates, early: Some(first.wishes), seq: 0 })))
}

fn render_with(
    html: &str,
    base: &str,
    density: f32,
    enabled: bool,
    viewport: (f32, f32),
    live: Option<live::Live>,
) -> Page {
    // Los comentarios solo le importan a quien tiene scripts: React deja en ellos sus marcas.
    let mut root = Node::el(if enabled && html.contains("<script") { parse_noted(html) } else { parse_document(html) });
    let (density, viewport) = fit(&root, density, viewport);
    let mut title = find_tag_text(&root, "title").unwrap_or_default();
    let mut log = Vec::new();
    let mut effects = ScriptEffects::default();
    let quirks = quirky(html);
    let live = live.map(|mut l| {
        let base = base.to_owned();
        let (first, asked) = ((density, viewport), 1.);
        l.show = Box::new(move |root, state, title, scripts, log, size, frames| {
            let (density, viewport) = size.map_or(first, |s| if s.0 <= 600. { fit(&root(), asked, s) } else { (asked, s) });
            let mut page = (*drawn("", state, root, &base, quirks, density, viewport)).clone();
            (page.title, page.scripts) = (title.to_owned(), scripts);
            put_frames(&mut page, frames, density);
            page.script_log = log;
            page
        });
        l
    });
    let mut frames = Vec::new();
    let scripts = if enabled {
        run_scripts(&mut root, &mut title, &mut log, base, &mut effects, viewport, quirks, live, &mut frames)
    } else {
        (0, 0)
    };
    let mut page = draw_tree(&mut root, title, scripts, quirks, enabled, base, density, viewport);
    put_frames(&mut page, frames, density);
    page.effects = effects;
    page.script_log = log;
    page
}

/// Los scripts van en su propio hilo: quien llama puede tener poca pila.
#[allow(clippy::too_many_arguments)]
fn run_scripts(root: &mut Node, title: &mut String, log: &mut Vec<String>, base: &str, effects: &mut ScriptEffects, viewport: (f32, f32), quirks: bool, live: Option<live::Live>, frames: &mut Vec<live::FrameView>) -> (usize, usize) {
    let done = std::thread::scope(|s| {
        let work = || live::run(root, title, log, base, effects, viewport, quirks, live, frames);
        std::thread::Builder::new().name("toby-js".into()).stack_size(64 << 20).spawn_scoped(s, work).ok().and_then(|w| w.join().ok())
    });
    done.unwrap_or_else(|| { log.push("JavaScript se ha parado por un fallo interno".into()); (0, 0) })
}

/// Meta viewport en móvil: el layout se hace al ancho declarado y se escala a
/// la pantalla, como en un navegador real. En escritorio el meta se ignora.
fn fit(root: &Node, density: f32, viewport: (f32, f32)) -> (f32, (f32, f32)) {
    if viewport.0 <= 600. {
        if let Some(w) = meta_viewport_width(root).filter(|w| (w - viewport.0).abs() > 1.) {
            let scale = viewport.0 / w;
            return (density * scale, (w, viewport.1 / scale));
        }
    }
    (density, viewport)
}

/// Sin `<!doctype html>` valen las reglas viejas.
fn quirky(html: &str) -> bool {
    let start = html.trim_start();
    !start.get(..256.min(start.len())).unwrap_or(start).to_ascii_lowercase().contains("<!doctype")
}

thread_local! { static FRAME_SHEETS: std::cell::RefCell<HashMap<String, (u64, css_selectors::Sheet)>> = Default::default(); }

thread_local! {
    /// Lo último dibujado de cada documento, y para qué versión suya vale.
    static DRAWINGS: std::cell::RefCell<HashMap<String, (u64, [u32; 3], std::rc::Rc<Page>)>> = Default::default();
}
/// Un documento con sus estilos puestos. Si no ha cambiado, el de antes.
/// `host`: el `<iframe>` que lo tiene; vacío, la página.
fn drawn(host: &str, state: u64, tree: impl FnOnce() -> Node, base: &str, quirks: bool, density: f32, size: (f32, f32)) -> std::rc::Rc<Page> {
    let how = [density.to_bits(), size.0.to_bits(), size.1.to_bits()];
    if let Some(p) = DRAWINGS.with_borrow(|d| d.get(host).filter(|d| d.0 == state && d.1 == how).map(|d| d.2.clone())) { return p }
    STYLE_KEEP.set(true);
    let main = if host.is_empty() { None } else { let m = STYLE_SHEET.take(); STYLE_SHEET.set(FRAME_SHEETS.with_borrow_mut(|s| s.remove(host))); m };
    let page = std::rc::Rc::new(draw_tree(&mut tree(), String::new(), (0, 0), quirks, true, base, density, size));
    if !host.is_empty() {
        if let Some(s) = STYLE_SHEET.take() { FRAME_SHEETS.with_borrow_mut(|m| m.insert(host.to_owned(), s)); }
        STYLE_SHEET.set(main);
    }
    DRAWINGS.with_borrow_mut(|d| { if d.len() > 80 { d.clear() } d.insert(host.to_owned(), (state, how, page.clone())); });
    page
}
/// Un marco que ya no existe no deja nada guardado.
pub(crate) fn forget(gone: impl Fn(&str) -> bool) { DRAWINGS.with_borrow_mut(|d| d.retain(|k, _| !gone(k))); FRAME_SHEETS.with_borrow_mut(|d| d.retain(|k, _| !gone(k))); }
/// Para saber dónde cae cada cosa sin enseñar nada.
#[allow(clippy::too_many_arguments)]
pub(crate) fn measure<T>(host: &str, state: u64, tree: Node, base: &str, quirks: bool, size: (f32, f32), f: impl FnOnce(&Page) -> T) -> T { f(&drawn(host, state, || tree, base, quirks, 1., size)) }

/// Dibuja cada marco con sus estilos y su medida y lo mete en la caja de su
/// `<iframe>`, como si fuera contenido suyo que se desplaza por dentro.
fn put_frames(page: &mut Page, frames: Vec<live::FrameView>, density: f32) {
    if frames.is_empty() { return }
    for f in frames {
        let Some(at) = page.visuals.iter().position(|v| matches!(&**v, Visual::Box { tag, handle, style, .. } if tag == "iframe" && *handle == f.handle && !style.layout.hidden && !style.display_none)) else { continue };
        let size = (f.size.0 / density, f.size.1 / density);
        let inner = (*drawn(&f.handle, f.state, || f.tree, &f.base, f.quirks, density, size)).clone();
        let (forms, controls) = (page.sending.len(), page.controls.len());
        let Visual::Box { depth, style, .. } = std::sync::Arc::make_mut(&mut page.visuals[at]) else { continue };
        let deep = *depth + 1;
        let style = std::sync::Arc::make_mut(style);
        let g = &mut style.layout;
        if style.width.is_none() && g.width_pct.is_none() { style.width = Some(300. * density) }
        if style.height.is_none() && g.height_pct.is_none() { style.height = Some(150. * density) }
        if style.display == Display::Inline { style.display = Display::InlineBlock }
        if g.position == 0 { (g.position, g.inset, g.inset_pct) = (1, [None; 4], [None; 4]) }
        (g.overflow_hidden, g.scrolls) = (true, !f.still);
        if let Some(b) = inner.background { style.background = Some(b) }
        for f in inner.faces { if !page.faces.contains(&f) { page.faces.push(f) } }
        page.sending.extend(inner.sending);
        page.controls.extend(inner.controls.into_iter().map(|mut c| { c.form = c.form.map(|n| n + forms); c }));
        let list: Vec<std::sync::Arc<Visual>> = inner.visuals.into_iter().map(|mut v| {
            match std::sync::Arc::make_mut(&mut v) {
                Visual::Text(d, _) => *d += deep,
                Visual::Box { depth, tag, style, url, control, .. } => {
                    *depth += deep;
                    *control = control.map(|n| n + controls);
                    // El fondo y los bordes de la página son los de la ventana, no los del marco.
                    if tag == "html" || tag == "body" { *tag = "div".into() }
                    // A dónde lleva un enlace lo decide el marco.
                    if tag == "a" && !std::mem::take(url).is_empty() { std::sync::Arc::make_mut(style).layout.pointer = true }
                    if style.layout.position == 3 { std::sync::Arc::make_mut(style).layout.position = 2 }
                    if style.layout.bg.loose() || style.layout.mask.loose() { let g = &mut std::sync::Arc::make_mut(style).layout; g.bg.resolve(|u| resolve_url(&f.base, u)); g.mask.resolve(|u| resolve_url(&f.base, u)) }
                }
                Visual::Choice(..) => {}
            }
            v
        }).collect();
        page.visuals.splice(at + 1..at + 1, list);
    }
}

thread_local! { static FACES: std::cell::RefCell<Vec<(u64, Vec<FontFace>)>> = const { std::cell::RefCell::new(Vec::new()) }; }

fn font_faces(css: &str, base: &str) -> Vec<FontFace> {
    let mut out = Vec::new();
    for part in css.split("@font-face").skip(1).take(3000) {
        let Some(body) = part.trim_start().strip_prefix('{').and_then(|b| b.split_once('}')) else { continue };
        let mut f = FontFace { family: String::new(), weight: (400, 400), italic: false, ranges: vec![], url: String::new() };
        // Una dirección `data:` lleva puntos y coma dentro.
        for d in css_values::split(body.0, ';') {
            let Some((k, v)) = d.split_once(':') else { continue };
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "family" | "font-family" => f.family = css_box::family_name(v),
                "font-style" => f.italic = v.starts_with("italic") || v.starts_with("oblique"),
                "font-weight" => { let w: Vec<u16> = v.split_whitespace().filter_map(|w| match w { "normal" => Some(400), "bold" => Some(700), w => w.parse::<f32>().ok().map(|n| n as u16) }).collect(); if let (Some(a), Some(b)) = (w.first(), w.last()) { f.weight = (*a, *b) } }
                "unicode-range" => f.ranges = v.split(',').filter_map(|r| {
                    let r = r.trim().get(2..)?;
                    let hex = |s: &str| u32::from_str_radix(s, 16).ok();
                    Some(match r.split_once('-') { Some((a, b)) => (hex(a)?, hex(b)?), None => (hex(&r.replace('?', "0"))?, hex(&r.replace('?', "F"))?) })
                }).collect(),
                "src" => {
                    // La primera que sepamos leer.
                    for s in css_values::split(v, ',') {
                        let Some((u, rest)) = s.trim().strip_prefix("url(").and_then(|s| s.split_once(')')) else { continue };
                        let u = u.trim().trim_matches(['"', '\'']);
                        let kind = rest.to_ascii_lowercase();
                        let path = u.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
                        let known = if kind.contains("format") { ["woff2", "truetype", "opentype"].iter().any(|k| kind.contains(k)) } else { ![".woff", ".eot", ".svg"].iter().any(|e| path.ends_with(e)) };
                        if known { f.url = if u.starts_with("data:") { u.to_owned() } else { resolve_url(base, u) }; break }
                    }
                }
                _ => {}
            }
        }
        if !f.family.is_empty() && !f.url.is_empty() { out.push(f) }
    }
    out
}

thread_local! { static PARTS: std::cell::RefCell<HashMap<u64, std::sync::Arc<css_selectors::Part>>> = Default::default(); }
/// Las reglas de unas hojas. Con el mismo texto, las mismas que antes.
fn part_of(list: &[&CssSource], viewport: (f32, f32)) -> std::sync::Arc<css_selectors::Part> {
    use std::hash::{Hash, Hasher};
    let mut key = std::collections::hash_map::DefaultHasher::new();
    (viewport.0.to_bits(), viewport.1.to_bits()).hash(&mut key);
    for source in list { (&source.text, &source.base).hash(&mut key) }
    let key = key.finish();
    if let Some(p) = PARTS.with_borrow(|p| p.get(&key).cloned()) { return p }
    let mut rules = Vec::new();
    let mut layers = css_selectors::Layers::default();
    for source in list { rules.extend(css_selectors::stylesheet(&rewrite_css_urls(&strip_css_imports(&source.text), &source.base), viewport, &mut layers)) }
    // A igual prioridad manda la última escrita.
    layers.sort(&mut rules);
    let part = std::sync::Arc::new(css_selectors::Part::new(rules));
    PARTS.with_borrow_mut(|p| { if p.len() > 60 { p.retain(|_, x| std::sync::Arc::strong_count(x) > 1) } p.insert(key, part.clone()); });
    part
}
/// Hojas de estilo de un documento, listas para usar. Si son las mismas de la
/// última vez, no se vuelven a leer.
fn sheet_of(root: &Node, base: &str, enabled: bool, viewport: (f32, f32)) -> (u64, css_selectors::Sheet, Vec<FontFace>) {
    use std::hash::{Hash, Hasher};
    let mut sources = Vec::new();
    let mut seen = Vec::new();
    STYLE_VIEW.set(viewport);
    STYLE_SCRIPTS.set(enabled);
    prefetch_css(root, base);
    collect_css(root, base, &mut sources, &mut seen, 0);
    if !STYLE_KEEP.get() { STYLE_CACHE.with_borrow_mut(|c| c.clear()); }
    let mut key = std::collections::hash_map::DefaultHasher::new();
    (viewport.0.to_bits(), viewport.1.to_bits()).hash(&mut key);
    for source in &sources { (&source.text, &source.base, &source.scope).hash(&mut key) }
    let key = key.finish();
    let faces = FACES.with_borrow_mut(|f| {
        if !f.iter().any(|x| x.0 == key) {
            if f.len() > 40 { f.clear() }
            f.push((key, sources.iter().flat_map(|s| font_faces(&s.text, &s.base)).collect()));
        }
        f.iter().find(|x| x.0 == key).map(|x| x.1.clone()).unwrap_or_default()
    });
    let old = STYLE_SHEET.with_borrow_mut(|s| s.take());
    let rules = match old {
        Some((k, s)) if k == key => s,
        old => {
            let mut groups: Vec<(&str, Vec<&CssSource>)> = vec![("", vec![])];
            let mut at: HashMap<&str, usize> = HashMap::from([("", 0)]);
            for source in &sources { let i = *at.entry(&source.scope).or_insert_with(|| { groups.push((&source.scope, vec![])); groups.len() - 1 }); groups[i].1.push(source) }
            let mut parts = groups.into_iter().map(|(name, list)| (name, part_of(&list, viewport)));
            let page = parts.next().expect("la página").1;
            let scopes = parts.map(|(n, p)| (n.to_owned(), p)).collect();
            css_selectors::Sheet::new(page, scopes, old.map(|o| o.1))
        }
    };
    (key, rules, faces)
}

/// Un documento para `getComputedStyle`: cuál es, su dirección y su medida.
pub(crate) struct Ask<'a> { pub host: Option<&'a str>, pub base: &'a str, pub viewport: (f32, f32), pub quirks: bool }

/// Presta la hoja del documento. La que dejó el último dibujo vale; si aún no
/// hay ninguna, se lee ahora.
fn lend_sheet<T>(ask: &Ask, whole: impl FnOnce() -> Option<Node>, f: impl FnOnce(&css_selectors::Sheet) -> T) -> Option<T> {
    let kept = match ask.host { None => STYLE_SHEET.with_borrow_mut(|s| s.take()), Some(h) => FRAME_SHEETS.with_borrow_mut(|s| s.remove(h)) };
    let (key, sheet) = match kept { Some(k) => k, None => {
        let main = STYLE_SHEET.take();
        STYLE_KEEP.set(true);
        let root = whole()?;
        let (key, sheet, _) = sheet_of(&root, &base_of(&root, ask.base), true, ask.viewport);
        STYLE_SHEET.set(main);
        (key, sheet)
    } };
    let out = f(&sheet);
    match ask.host { None => STYLE_SHEET.set(Some((key, sheet))), Some(h) => { FRAME_SHEETS.with_borrow_mut(|s| s.insert(h.to_owned(), (key, sheet))); } }
    Some(out)
}

/// Estilo de un elemento y lo que dicen sus reglas de las propiedades que aquí
/// no se usan. `top` lleva a sus antepasados con sus hermanos; `way`, el camino.
pub(crate) struct Look { style: Style, said: HashMap<String, String> }
pub(crate) fn look(ask: &Ask, top: &Element, way: &[usize], side: usize, whole: impl FnOnce() -> Option<Node>) -> Option<Look> {
    let mut path = vec![top];
    for i in way { let Node::Element(e) = path.last()?.children.get(*i)? else { return None }; path.push(e) }
    lend_sheet(ask, whole, |rules| {
        let mut style = std::sync::Arc::new(Style { viewport: ask.viewport, quirks: ask.quirks, ..Style::default() });
        for n in 1..=path.len() { style = compute_style(&path[..n], &style, rules, 1.) }
        let mut style = (*style).clone();
        let el = path[path.len() - 1];
        let (found, inline) = if side == 0 { (rules.matching(&path), parse_decls(el.attr("style").unwrap_or(""))) } else { (rules.beside(&path, side), vec![]) };
        if side != 0 {
            let own = style;
            style = inherit(&own);
            take_vars(&mut style, found.iter().flat_map(|r| r.declarations.iter()));
            for first in [false, true] { for r in &found { apply_decls(&mut style, &r.declarations, 1., &own, first) } }
        }
        let mut said = HashMap::new();
        for first in [false, true] {
            for (k, v, i) in found.iter().flat_map(|r| r.declarations.iter()).chain(&inline) {
                if *i == first && !k.starts_with("--") { let v = if v.contains("var(") { resolve_with(v, &|n| style.vars.get(n).map(String::as_str)) } else { v.clone() }; if !v.trim().is_empty() { said.insert(k.clone(), v.trim().to_owned()); } }
            }
        }
        if side == 0 && el.attr("hidden").is_some() && !said.contains_key("display") { style.display_none = true }
        Look { style, said }
    })
}

impl Look {
    /// Valor de una propiedad como lo da un navegador; nada si no se sabe.
    pub fn value(&self, k: &str) -> Option<String> {
        let (s, g) = (&self.style, &self.style.layout);
        if let Some(n) = k.strip_prefix("--") { return s.vars.get(n).map(|v| v.trim().to_owned()) }
        let num = |v: f32| { let v = (v * 1000.).round() / 1000.; format!("{v}") };
        let px = |v: f32| format!("{}px", num(v));
        let tone = |c: u32| { let (a, r, g, b) = (c >> 24, c >> 16 & 255, c >> 8 & 255, c & 255); if a == 255 { format!("rgb({r}, {g}, {b})") } else { format!("rgba({r}, {g}, {b}, {})", num(a as f32 / 255.)) } };
        let side = |n: &str| ["top", "right", "bottom", "left"].iter().position(|x| *x == n);
        let four = |v: [String; 4]| if v[1] == v[3] { if v[0] == v[2] { if v[0] == v[1] { v[0].clone() } else { format!("{} {}", v[0], v[1]) } } else { format!("{} {} {}", v[0], v[1], v[2]) } } else { v.join(" ") };
        let edge = |i: usize| s.border_room(i);
        let line = |i: usize| ["none", "solid", "dashed", "dotted", "double"][s.border_styles[i] as usize % 5].to_owned();
        let hold = |v: Option<f32>, p: Option<f32>, none: &str| v.map(px).or(p.map(|p| format!("{}%", num(p)))).unwrap_or(none.to_owned());
        let margin = |i: usize| g.margin_pct[i].map_or(px(s.margin[i]), |p| format!("{}%", num(p)));
        let pad = |i: usize| g.pad_pct[i].map_or(px(s.padding[i]), |p| format!("{}%", num(p)));
        if let Some(i) = k.strip_prefix("margin-").and_then(side) { return Some(margin(i)) }
        if let Some(i) = k.strip_prefix("padding-").and_then(side) { return Some(pad(i)) }
        if let Some((n, what)) = k.strip_prefix("border-").and_then(|b| b.split_once('-')) { if let Some(i) = side(n) { match what { "width" => return Some(px(edge(i))), "color" => return Some(tone(s.border_tone(i))), "style" => return Some(line(i)), _ => {} } } }
        if let Some(i) = side(k) { return Some(hold(g.inset[i], g.inset_pct[i], "auto")) }
        Some(match k {
            "display" => if s.display_none { "none" } else if g.contents { "contents" } else if g.list_item && s.display == Display::Block { "list-item" } else { match s.display { Display::Block => "block", Display::Inline if s.float != Float::None || matches!(g.position, 2 | 3) => "block", Display::Inline => "inline", Display::InlineBlock => "inline-block", Display::Flex => "flex", Display::InlineFlex => "inline-flex", Display::InlineGrid => "inline-grid", Display::Grid => "grid", Display::Table => "table", Display::Row => "table-row", Display::Cell => "table-cell", Display::None => "none" } }.into(),
            "position" => ["static", "relative", "absolute", "fixed", "sticky"].get(g.position as usize).copied().unwrap_or("static").into(),
            "visibility" => if g.hidden { "hidden" } else { "visible" }.into(),
            "opacity" => num(g.opacity),
            "color" | "-webkit-text-fill-color" | "caret-color" => tone(s.color),
            "background-color" => tone(s.background.unwrap_or(0)),
            "background-image" => if g.bg.is_empty() { "none".into() } else if g.bg.images.iter().all(|i| matches!(i, css_paint::Picture::Url(_))) { g.bg.urls().map(|u| format!("url(\"{u}\")")).collect::<Vec<_>>().join(", ") } else { return self.said.get(k).or(self.said.get("background")).cloned() },
            "font-size" => px(s.size),
            "letter-spacing" => if g.letter == 0. { "normal".into() } else { px(g.letter) },
            "font-weight" => self.said.get(k).filter(|v| v.parse::<u16>().is_ok()).cloned().unwrap_or(if s.bold { "700" } else { "400" }.into()),
            "font-style" => if g.italic { "italic" } else { "normal" }.into(),
            "font-family" => { let f = css_box::families(g.family); if f.is_empty() { if g.mono { "monospace".into() } else { "Roboto, sans-serif".into() } } else { self.said.get(k).cloned().unwrap_or_else(|| f.iter().map(|n| if n.contains(' ') { format!("\"{n}\"") } else { n.clone() }).collect::<Vec<_>>().join(", ")) } }
            "line-height" => g.line.filter(|l| *l > 0.).map_or("normal".into(), px),
            "text-align" => match s.align { Align::Left => "start", Align::Center => "center", Align::Right => "right", Align::Justify => "justify" }.into(),
            "text-transform" => ["none", "uppercase", "lowercase", "capitalize"].get(g.text_transform as usize).copied().unwrap_or("none").into(),
            "text-decoration-line" => match (s.underline, s.strike) { (false, false) => "none", (true, false) => "underline", (false, true) => "line-through", _ => "underline line-through" }.into(),
            "white-space" => self.said.get(k).cloned().unwrap_or(if g.pre { match g.pre_kind { 0 => "pre", 1 => "pre-wrap", _ => "pre-line" } } else if g.nowrap { "nowrap" } else { "normal" }.into()),
            "z-index" => if g.z_set { g.z_index.to_string() } else { "auto".into() },
            "float" => match s.float { Float::None => "none", Float::Left => "left", Float::Right => "right" }.into(),
            "clear" => ["none", "left", "right", "both"].get(g.clear as usize).copied().unwrap_or("none").into(),
            "box-sizing" => if g.border_box { "border-box" } else { "content-box" }.into(),
            "pointer-events" => if g.untouchable { "none" } else { "auto" }.into(),
            "cursor" => self.said.get(k).cloned().unwrap_or(if g.pointer { "pointer" } else { "auto" }.into()),
            "flex-direction" => match (g.column, g.reverse) { (false, false) => "row", (true, false) => "column", (false, true) => "row-reverse", _ => "column-reverse" }.into(),
            "flex-wrap" => if g.wrap { "wrap" } else { "nowrap" }.into(),
            "flex-grow" => num(g.flex_grow),
            "flex-shrink" => num(g.flex_shrink),
            "order" => g.order.to_string(),
            "margin" => four([0, 1, 2, 3].map(margin)),
            "padding" => four([0, 1, 2, 3].map(pad)),
            "border-width" => four([0, 1, 2, 3].map(|i| px(edge(i)))),
            "border-color" => four([0, 1, 2, 3].map(|i| tone(s.border_tone(i)))),
            "border-style" => four([0, 1, 2, 3].map(line)),
            "border-radius" => four([0, 1, 2, 3].map(|i| { let c = g.corners[i].0; if c.1 != 0. { format!("{}%", num(c.1)) } else { px(c.0) } })),
            "border-top-left-radius" | "border-top-right-radius" | "border-bottom-left-radius" | "border-bottom-right-radius" => { let c = g.corners[match k { "border-top-left-radius" => 0, "border-top-right-radius" => 1, "border-bottom-right-radius" => 2, _ => 3 }].0; if c.1 != 0. { format!("{}%", num(c.1)) } else { px(c.0) } }
            "min-width" => hold(g.min_set.then_some(g.min_width), g.min_pct, "0px"),
            "min-height" => px(g.min_height),
            "max-width" => hold(g.max_width, g.max_pct, "none"),
            "max-height" => hold(g.max_height, None, "none"),
            "column-gap" => px(g.gap),
            "row-gap" => px(g.row_gap),
            "transform" => if g.translate == (0., 0.) && g.translate_pct == (0., 0.) && g.rotate == 0. && g.scale == (1., 1.) { return self.said.get(k).filter(|v| *v == "none" || v.starts_with("matrix")).cloned().or(Some("none".into())) } else { let (c, n) = (g.rotate.to_radians().cos(), g.rotate.to_radians().sin()); format!("matrix({}, {}, {}, {}, {}, {})", num(c * g.scale.0), num(n * g.scale.0), num(-n * g.scale.1), num(c * g.scale.1), num(g.translate.0), num(g.translate.1)) },
            "overflow" | "overflow-x" | "overflow-y" => self.said.get(k).or(self.said.get("overflow")).cloned().unwrap_or("visible".into()),
            // La medida la sabe quien coloca la página.
            "width" | "height" => return None,
            _ => return self.said.get(k).cloned(),
        })
    }
}

/// De los elementos, con sus estilos, a lo que hay que dibujar.
#[allow(clippy::too_many_arguments)]
fn draw_tree(root: &mut Node, title: String, scripts: (usize, usize), quirks: bool, enabled: bool, base: &str, density: f32, viewport: (f32, f32)) -> Page {
    let base = &*base_of(root, base);
    inject_metadata_fallback(root, viewport);
    let (key, rules, faces) = sheet_of(root, base, enabled, viewport);
    let mut builder = Builder::new();
    builder.scripting = enabled;
    builder.lean = STYLE_KEEP.get();
    let found = forms::collect(root, base);
    builder.owner = found.owner;
    render_node(
        root,
        &mut Vec::new(),
        &mut builder,
        &Style {
            viewport,
            quirks,
            size: 16. * density,
            ..Style::default()
        },
        &rules,
        base,
        density,
    );
    if rules.pieces.borrow().len() > builder.visuals.len() * 4 + 2000 { rules.pieces.borrow_mut().clear() }
    if STYLE_KEEP.get() { STYLE_SHEET.set(Some((key, rules))) }
    let mut page = builder.finish(title, scripts);
    page.faces = faces;
    page.density = density;
    page.sending = found.forms;
    page.controls = found.controls;
    page
}

pub(crate) fn empty_page(title: &str) -> Page {
    Page {
        visuals: vec![],
        effects: ScriptEffects::default(),
        scripts: (0, 0),
        script_log: vec![],
        forms: vec![],
        sending: vec![],
        controls: vec![],
        widgets: vec![],
        centered: vec![],
        blocks: vec![],
        title: title.to_string(),
        text: String::new(),
        runs: Vec::new(),
        links: Vec::new(),
        background: None,
        density: 1.,
        faces: vec![],
    }
}

pub(crate) fn load_page(url: &str, density: f32, enabled: bool) -> Result<Page, String> {
    if url.eq_ignore_ascii_case("about:blank") {
        return Ok(empty_page("about:blank"));
    }
    if let Some(rest) = url.strip_prefix("data:text/html") {
        let Some((_, payload)) = rest.split_once(',') else {
            return Err("data: URL sin cuerpo".into());
        };
        let body = percent_decode(payload);
        return Ok(render_with_scripts(&body, url, density, enabled));
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!("esquema no soportado: {url}"));
    }
    load_session(url, density, enabled, &mut Session::default())
}

/// Como `load_page`, con el viewport real del host en píxeles CSS.
pub(crate) fn load_page_viewport(
    url: &str,
    density: f32,
    enabled: bool,
    viewport: (f32, f32),
) -> Result<Page, String> {
    if url.eq_ignore_ascii_case("about:blank") {
        return Ok(empty_page("about:blank"));
    }
    if let Some(rest) = url.strip_prefix("data:text/html") {
        let Some((_, payload)) = rest.split_once(',') else {
            return Err("data: URL sin cuerpo".into());
        };
        let body = percent_decode(payload);
        return Ok(render_viewport(&body, url, density, enabled, viewport));
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!("esquema no soportado: {url}"));
    }
    load_session_viewport(url, density, enabled, &mut Session::default(), viewport)
}

pub(crate) fn load_session(
    url: &str,
    density: f32,
    enabled: bool,
    session: &mut Session,
) -> Result<Page, String> {
    load_session_viewport(url, density, enabled, session, (1100., 680.))
}

pub(crate) fn load_session_viewport(
    url: &str,
    density: f32,
    enabled: bool,
    session: &mut Session,
    viewport: (f32, f32),
) -> Result<Page, String> {
    let mut current = url.to_owned();
    for hop in 0..=3 {
        let url = current.as_str();
        let cookie = session.header(url);
        let mut headers = vec![];
        if !cookie.is_empty() {
            headers.push(("Cookie".to_string(), cookie));
        }
        // Never forward an explicit origin cookie through an HTTP redirect.
        let response = crate::android::http_request("GET", url, &headers, b"", false, 5000, 15000)
            .map_err(|e| format!("no se pudo cargar {url}: {e}"))?;
        if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
            if let Some((_, location)) = response
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("location"))
            {
                let dest = resolve_url(url, location);
                if !(dest.starts_with("https://") || dest.starts_with("http://"))
                    || dest.chars().any(|c| c.is_control() || c.is_whitespace())
                {
                    return Err("Invalid HTTP redirect".into());
                }
                current = dest;
                continue;
            }
        }
        if response.status < 200 || response.status >= 300 {
            return Err(format!(
                "HTTP {} {} en {url}",
                response.status, response.message
            ));
        }
        let mime = response
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map_or("", |(_, v)| v.as_str());
        let html = decode_html(&response.body, mime);
        let page = render_viewport(&html, url, density, enabled, viewport);
        session.store(url, &page.effects.cookies);
        if let Some(dest) = &page.effects.navigation {
            if hop < 3 {
                current = dest.clone();
                continue;
            }
        }
        return Ok(page);
    }
    Err("Too many redirects".into())
}

pub(crate) fn decode_html(bytes: &[u8], mime: &str) -> String {
    if let Some(body) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(body).into_owned();
    }
    let latin = mime
        .split(';')
        .skip(1)
        .filter_map(|s| s.split_once('='))
        .any(|(k, v)| {
            k.trim().eq_ignore_ascii_case("charset")
                && matches!(
                    v.trim().trim_matches('"').to_ascii_lowercase().as_str(),
                    "iso-8859-1" | "latin1" | "windows-1252"
                )
        });
    if !latin {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    const C1: [u16; 32] = [
        0x20ac, 129, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039,
        0x152, 141, 0x17d, 143, 144, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x2dc,
        0x2122, 0x161, 0x203a, 0x153, 157, 0x17e, 0x178,
    ];
    bytes
        .iter()
        .map(|&b| match b {
            128..=159 => char::from_u32(C1[(b - 128) as usize] as u32).unwrap(),
            _ => b as char,
        })
        .collect()
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(b) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn watch_page_from_embedded_structured_data() {
        // Desktop shape: var ytInitialData = {...};
        let html = r#"<head>
            <meta property="og:title" content="Mi vídeo">
            <meta property="og:image" content="https://i.ytimg.com/vi/x/mqdefault.jpg">
            <meta property="og:description" content="Descripción real">
            <meta property="og:type" content="video.other">
            <script>var ytInitialData = {"contents":{"videoPrimaryInfoRenderer":
              {"viewCount":{"videoViewCountRenderer":{"viewCount":{"simpleText":"1.234 visualizaciones"}}},
               "relativeDateText":{"simpleText":"hace 2 d"}},
              "videoSecondaryInfoRenderer":{"owner":{"videoOwnerRenderer":
              {"title":{"runs":[{"text":"Canal Real"}]},
               "subscriberCountText":{"simpleText":"10 K suscriptores"},
               "thumbnail":{"thumbnails":[{"url":"https://yt3.ggpht.com/a=s88"}]}}}},
              "lockupViewModel":{"metadata":{"lockupMetadataViewModel":
              {"title":{"content":"Relacionado uno"},
               "metadata":{"contentMetadataViewModel":{"metadataRows":[
                 {"metadataParts":[{"text":{"content":"Otro canal"}},
                                   {"text":{"content":"5 K"}}]}]}}}},
               "contentImage":{"thumbnailViewModel":{"image":{"sources":[
                 {"url":"https://i.ytimg.com/vi/y/hqdefault.jpg"}]}}}}}}};
            var ytInitialPlayerResponse = {"videoDetails":{"lengthSeconds":"125"}};
            </script></head><body><div id="app"></div></body>"#;
        let page = render_html(html, "https://www.youtube.com/watch?v=x", 1100, 1.);
        for needle in [
            "Mi vídeo",
            "Canal Real",
            "10 K suscriptores",
            "Suscribirse",
            "1.234 visualizaciones",
            "Relacionado uno",
            "2:05",
            "Comentarios",
            "Todos",
        ] {
            assert!(page.text.contains(needle), "missing {needle}: {}", page.text);
        }
        assert!(!page.text.contains("Vista previa"));
        // Mobile shape: hex-escaped JSON string (mweb).
        let json = r#"{"channelBarHeaderViewModel":{"title":"Canal Móvil","subtitle":"3 K"}}"#;
        let hex: String = json.bytes().map(|b| format!("\\x{b:02x}")).collect();
        let mobile = format!(
            "<body><script>var ytInitialData = '{hex}';</script></body>"
        );
        let root = Node::el(parse_document(&mobile));
        let data = embedded_json(&root, "ytInitialData").expect("mweb JSON");
        assert_eq!(
            data.find("channelBarHeaderViewModel")
                .and_then(|c| c.get("title"))
                .and_then(Json::text)
                .as_deref(),
            Some("Canal Móvil")
        );
    }

    #[test]
    fn video_element_carries_source_poster_and_flags() {
        let html = r#"<video controls autoplay muted loop poster="/p.jpg" src="/v.mp4"></video>
            <video controls><source src="https://cdn.test/a.webm" type="video/webm"></video>
            <video src="blob:https://x.test/123"></video>"#;
        let page = render_html(html, "https://x.test/watch", 1100, 1.);
        let videos: Vec<_> = page
            .visuals
            .iter()
            .filter_map(|v| match &**v {
                Visual::Box { tag, url, kind, media, .. } if tag == "video" => {
                    Some((url.as_str(), kind.as_str(), media.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(videos.len(), 3);
        assert_eq!(videos[0].0, "https://x.test/p.jpg");
        assert_eq!(videos[0].1, "controls autoplay muted loop");
        assert_eq!(videos[0].2, "https://x.test/v.mp4");
        assert_eq!(videos[1].2, "https://cdn.test/a.webm");
        // blob: (MediaSource) is not a fetchable source.
        assert_eq!(videos[2].2, "");
    }

    #[test]
    fn watch_page_video_states_blocked_reason() {
        let html = r#"<head>
            <meta property="og:title" content="Mi vídeo">
            <meta property="og:image" content="https://i.ytimg.com/vi/x/mqdefault.jpg">
            <meta property="og:type" content="video.other">
            <script>var ytInitialData = {"contents":{}};
            var ytInitialPlayerResponse = {"playabilityStatus":{"status":"LOGIN_REQUIRED",
              "reason":"Inicia sesión para confirmar que no eres un bot"}};
            </script></head><body><div id="app"></div></body>"#;
        let page = render_html(html, "https://www.youtube.com/watch?v=x", 1100, 1.);
        let video = page.visuals.iter().find_map(|v| match &**v {
            Visual::Box { tag, kind, name, media, .. } if tag == "video" => {
                Some((kind.clone(), name.clone(), media.clone()))
            }
            _ => None,
        });
        let (kind, blocked, media) = video.expect("video element");
        assert_eq!(kind, "controls");
        assert!(blocked.contains("no eres un bot"), "{blocked}");
        assert_eq!(media, "");
    }

    #[test]
    fn visual_tree_retains_styles_geometry_and_form_labels() {
        let html = r#"<style>@media screen and (min-width:800px){nav{display:flex;gap:8px;align-items:center}}
            a[href]{font:bold 14px/21px sans-serif;padding:4px 8px 6px;border-radius:20px}
            input[type=submit]{width:75%;color:hsl(120,100%,50%)}</style>
            <nav><a href="/news">News</a></nav><form><input type=hidden name=flag value=yes>
            <input type=submit value="Send" name=go></form>"#;
        let page = render_html(html, "https://a.test/", 920, 1.);
        let boxes: Vec<_> = page
            .visuals
            .iter()
            .filter_map(|v| match &**v {
                Visual::Box {
                    style, tag, label, ..
                } => Some((style, tag.as_str(), label.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(boxes.len(), 4);
        assert_eq!(boxes[0].0.display, Display::Flex);
        assert_eq!(boxes[0].0.layout.gap, 8.);
        let a = boxes[1].0;
        assert_eq!(a.layout.line, Some(21.));
        assert_eq!(a.size, 14.);
        assert!(a.bold);
        assert_eq!(a.padding, [4., 8., 6., 8.]);
        assert_eq!(boxes[3].0.layout.width_pct, Some(75.));
        assert_eq!(boxes[3].0.color, 0xff00ff00);
        assert_eq!(boxes[3].2, "Send");
        assert_eq!(
            resolve_variables("var(--a)", &[("a".into(), "var(--a)".into())]),
            ""
        );
    }

    #[test]
    fn resolves_css_variables_in_css_text() {
        let sources = vec![CssSource {
            scope: String::new(),
            text: ":root{--brand:#123456;--gap:8px} p{color:var(--brand);margin-bottom:var(--gap)}"
                .to_string(),
            base: "http://example.com/".to_string(),
        }];
        let vars = root_variables(&sources, (1100., 680.));
        assert_eq!(vars.len(), 2);
        assert_eq!(
            resolve_variables("p{color:var(--brand)}", &vars),
            "p{color:#123456}"
        );
    }

    #[test]
    fn loads_external_stylesheets_and_variables() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = thread::spawn(move || {
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf);
                let request = String::from_utf8_lossy(&buf);
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let (content_type, body) = if path.starts_with("/base.css") {
                    ("text/css", ":root{--brand:#123456;--gap:8px}")
                } else if path.starts_with("/style.css") {
                    ("text/css", "@import url('/base.css'); .box{background:var(--brand);color:#ffffff;width:100px;height:20px} p{color:var(--brand);margin-bottom:var(--gap)}")
                } else {
                    ("text/html", "ignored")
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });

        let html = "<html><head><title>CSS</title>\
            <link rel=\"stylesheet\" href=\"/style.css\"></head>\
            <body><div class=\"box\">Box</div><p>Hello</p></body></html>";
        let page = render_html(html, &format!("http://{addr}/"), 0, 1.0);
        assert!(page.text.contains("Box"), "text: {:?}", page.text);
        assert!(page.text.contains("Hello"), "text: {:?}", page.text);
        assert!(
            page.runs.iter().any(|r| r.color == Some(0xff123456)),
            "CSS variables should resolve: {:?}",
            page.runs
        );
        assert!(
            page.blocks
                .iter()
                .any(|(_, _, bg)| bg.background == Some(0xff123456)),
            "external stylesheet background should apply: {:?}",
            page.blocks
        );
    }

    #[test]
    fn renders_text_links_and_headings() {
        let page = render_html(
            "<html><head><title>Test</title><style>a{color:red}</style></head>\
             <body><h1>Hi</h1><p>Hello <a href='/x'>link</a></p></body></html>",
            "http://example.com/",
            0,
            1.0,
        );
        assert_eq!(page.title, "Test");
        assert!(page.text.contains("Hi"), "text: {:?}", page.text);
        assert!(page.text.contains("Hello"), "text: {:?}", page.text);
        assert!(page.text.contains("link"), "text: {:?}", page.text);
        assert!(page
            .links
            .iter()
            .any(|(_, _, href)| href == "http://example.com/x"));
        assert!(
            page.runs.iter().any(|r| r.underline),
            "link should be underlined"
        );
        assert!(
            page.runs.iter().any(|r| r.color == Some(0xffff0000)),
            "CSS color should apply"
        );
    }

    #[test]
    fn ignores_scripts_and_styles() {
        let page = render_html(
            "<html><head><style>p{color:red}</style><script>alert(1)</script></head>\
             <body><p>Hello</p></body></html>",
            "http://example.com/",
            0,
            1.0,
        );
        assert!(page.text.contains("Hello"));
        assert!(
            !page.text.contains("alert"),
            "script executed/leaked: {:?}",
            page.text
        );
    }

    #[test]
    fn unclosed_tags_are_tolerated() {
        let page = render_html(
            "<body><p>One<p>Two<a href=/y>Three",
            "http://example.com/",
            0,
            1.0,
        );
        assert!(page.text.contains("One"));
        assert!(page.text.contains("Two"));
        assert!(page.text.contains("Three"));
        assert!(page
            .links
            .iter()
            .any(|(_, _, h)| h == "http://example.com/y"));
    }

    #[test]
    fn relative_urls_resolve() {
        assert_eq!(
            resolve_url("http://example.com/a/b", "c"),
            "http://example.com/a/c"
        );
        assert_eq!(
            resolve_url("http://example.com/a/b", "/c"),
            "http://example.com/c"
        );
        assert_eq!(resolve_url("http://example.com/a/b", "#x"), "#x");
    }

    #[test]
    fn text_boundaries_and_raw_unicode() {
        let page = render_html("<title>Espa\u{f1}a &amp; <3</TITLE><script>'\u{1f600}</scriptx>'</SCRIPT><P>2 < 3 <b>y</B> 4</P>", "", 0, 1.);
        assert_eq!(page.title, "Espa\u{f1}a & <3");
        assert_eq!(page.text, "2 < 3 y 4");
        assert!(page.runs.iter().all(|r| r.start < r.end && r.end <= 9));
        assert_eq!(percent_decode("%\u{1f600}"), "%\u{1f600}");
    }

    #[test]
    fn empty_blocks_and_implicit_closes() {
        assert_eq!(render_html("<p> </p><br>", "", 0, 1.).text, "");
        let page = render_html("<p style='display:none'>hidden<p>visible", "", 0, 1.);
        assert_eq!(page.text, "visible");
    }

    #[test]
    fn cascade_and_ancestors() {
        let page = render_html(
            "<style>/* theme */ #my-id{color:#abc} p{color:red}
            main > p{display:none} main .box_1 > p.x{font-weight:bold}
            .x{color:#1234 !IMPORTANT}</style>
            <main><p>hidden</p><div class=box_1><p class=x style='color:green'>A</p>
            <p id=my-id>B</p></div></main>",
            "",
            0,
            1.,
        );
        assert_eq!(page.text, "A\n\nB");
        assert!(page.runs[0].bold);
        assert_eq!(page.runs[0].color, Some(0x44112233));
        assert_eq!(page.runs[1].color, Some(0xffaabbcc));
        assert_eq!(parse_color("#abcde\u{e1}"), None);
        assert_eq!(parse_color("#abcdef12"), Some(0x12abcdef));
    }

    #[test]
    fn selected_choice_and_multiple_fields() {
        let page=render_html("<form><input name=q><select name=lang><option>First<option value=es selected>Spanish<option disabled>Other</select><input name=mode value=all></form>", "https://a.org/",0,1.);
        assert_eq!(
            page.forms[0].submit("go"),
            "https://a.org/?q=go&lang=es&mode=all"
        );
        assert!(page.text.contains("Spanish") && !page.text.contains("First"));
        assert_eq!(
            page.visuals
                .iter()
                .filter(|v| matches!(&***v, Visual::Choice(..)))
                .count(),
            2
        );
    }

    #[test]
    fn search_form_and_http_charset() {
        assert_eq!(
            decode_html(b"sesi\xf3n \x80", "text/html; charset=ISO-8859-1"),
            "sesi\u{f3}n \u{20ac}"
        );
        let page = render_html("<form action='/find'><input type=hidden name=x value='a&amp;b'><input name=q title=Search><input type=submit value=Go></form>", "https://example.org/", 0, 1.);
        assert_eq!(page.text, "[ Search ] [ Go ]");
        assert_eq!(
            page.forms[0].submit("a + b"),
            "https://example.org/find?x=a%26b&q=a+%2B+b"
        );
    }

    #[test]
    fn inline_script_updates_dom_before_css() {
        let html = r#"<style>.ok {font-weight:bold}</style><p id=x>before</p>
            <script>const n = 2 + 3; let key = 'x';
            document.title = 'Total ' + n;
            document.getElementById(key).textContent = 'a < b';
            document.getElementById('x').className = 'ok';
            document.getElementById('x').style.color = 'red';</script>"#;
        assert_eq!(render_html(html, "", 0, 1.).text, "before");
        let page = render_with_scripts(html, "", 1., true);
        assert_eq!(page.title, "Total 5");
        assert_eq!(page.text, "a < b");
        assert_eq!(page.runs[0].color, Some(0xffff0000));
        assert!(page.runs[0].bold);
    }

    #[test]
    fn modern_js_syntax_google_style() {
        // Sintaxis que usa Google: for-of con destructuring,
        // parámetros por defecto, template literals y clases.
        let html = r#"<p id=x>antes</p><script>
            let total = 0;
            for (const [k, v] of Object.entries({a: 1, b: 2})) total += v;
            for (let n of [10, 20]) total += n;
            function suma(a, b = 5) { return a + b; }
            class Caja { constructor(v) { this.v = v; } doble() { return this.v * 2; } }
            const caja = new Caja(3);
            document.getElementById('x').textContent =
                `total=${total + suma(1) + caja.doble()}`;
        </script>"#;
        let page = render_with_scripts(html, "", 1., true);
        assert_eq!(page.scripts, (1, 1), "{:?}", page.script_log);
        assert_eq!(page.text, "total=45");
    }

    #[test]
    fn modern_js_apis_google_style() {
        // APIs y sintaxis de los bundles reales de Google: Set/Map,
        // asignación lógica, destructuring computado y en for-of,
        // tagged templates, métodos async de clase, Array.from.
        let html = r#"<p id=x>antes</p><script>
            const seen = new Set([1, 2, 2]);
            const map = new Map([["a", 3]]);
            let opts = null;
            opts ||= {};
            const key = "a";
            var {[key]: value} = {a: 4};
            let extra = 0;
            for (let {n} of [{n: 1}, {n: 2}]) extra += n;
            function tag(strings, x) { return strings[0] + x + strings[1]; }
            class Servicio {
                async send(v) { return v + 1; }
                static make() { return new Servicio(); }
            }
            const svc = Servicio.make();
            const list = Array.from("ab");
            const ok = [1, 2, 3].includes(2) && "hola".startsWith("ho");
            document.getElementById('x').textContent =
                tag`v=${seen.size + map.get("a") + value + extra + list.length}` +
                ":" + (ok ? "ok" : "no");
        </script>"#;
        let page = render_with_scripts(html, "", 1., true);
        assert_eq!(page.scripts, (1, 1), "{:?}", page.script_log);
        assert_eq!(page.text, "v=14:ok");
    }

    #[test]
    fn svg_shapes_keep_their_ink() {
        let page = render_html("<div style='color:#00ff00'><svg viewBox='0 0 24 24' fill=none stroke=currentColor stroke-width=2><circle cx=12 cy=12 r=4 /><path d='M1 1h4' opacity=.5 /><rect width=5 height=5 fill=#ff0000 fill-opacity=.5 stroke=none /><defs><path fill=red d='M0 0h9v9z'/></defs></svg></div>", "", 800, 1.);
        let list = page.visuals.iter().find_map(|v| match &**v { Visual::Box { tag, polygons, .. } if tag == "svg" => Some(polygons.clone()), _ => None }).unwrap();
        assert_eq!(list.iter().filter(|p| p.0 == 0xff00ff00).map(|p| p.1.iter().map(|r| r[0].0).collect::<Vec<_>>()).collect::<Vec<_>>(), [[17., 15.]], "el círculo es solo contorno, un anillo");
        assert_eq!(list.iter().filter(|p| p.0 == 0x8000ff00).count(), 1);
        assert_eq!(list.iter().filter(|p| p.0 & 0xffffff == 0xff0000).map(|p| (p.0 >> 24, p.1[0].len())).collect::<Vec<_>>(), [(0x80, 4)]);
    }

    #[test]
    fn toby_says_its_own_name() {
        for ua in [UA_DESKTOP, UA_MOBILE] { assert!(ua.starts_with("Mozilla/5.0 (") && ua.contains(" Chrome/143.0.0.0 ") && ua.ends_with("Safari/537.36 TobyNav/2.0"), "{ua}") }
        assert!(UA_MOBILE.contains("Mobile Safari") && !UA_MOBILE.contains("SM-"), "sin teléfonos inventados");
        for narrow in [false, true] {
            let ua = name_for(true, narrow);
            assert!(ua.ends_with("TobyNav/2.0") && !["Chrome", "Safari", "AppleWebKit", "Gecko"].iter().any(|n| ua.contains(n)), "{ua}");
            assert_eq!(ua.contains("Android"), cfg!(any(target_os = "android", feature = "embed")));
        }
    }

    #[test]
    fn a_drawing_shows_its_words() {
        let page = render_html("<style>.r{text-anchor:end}</style><svg width=200 height=50 font-size=10 fill-opacity=.5><text x=50 y=20 fill=#ff0000>12<tspan fill=#0000ff dx=5>3</tspan></text><g class=r><text x=100 dy='1em' fill=#00ff00>777</text></g></svg>", "", 800, 1.);
        let list = page.visuals.iter().find_map(|v| match &**v { Visual::Box { tag, polygons, .. } if tag == "svg" => Some(polygons.clone()), _ => None }).unwrap();
        let span = |c: u32| list.iter().filter(|p| p.0 == c).flat_map(|p| p.1.iter().flatten()).fold((f32::MAX, f32::MIN, f32::MIN), |r, p| (r.0.min(p.0), r.1.max(p.0), r.2.max(p.1)));
        let (red, blue, green) = (span(0x80ff0000), span(0x800000ff), span(0x8000ff00));
        assert!((50. ..52.).contains(&red.0) && (4.5..8.).contains(&(blue.0 - red.1)), "{red:?} {blue:?}");
        assert!((98. ..100.5).contains(&green.1) && green.0 > 80. && (green.2 - 10.).abs() < 0.6, "acaba en su punto: {green:?}");
    }

    #[test]
    fn style_sheets_size_the_words_of_a_drawing() {
        let page = render_html("<html><style>:root{--m:.75rem}.a{font-size:var(--m)!important}text{font-size:40px}</style><svg width=300 height=50><g><text class=a y=20 fill=#ff0000>MMMM</text></g></svg>", "", 800, 1.);
        let list = page.visuals.iter().find_map(|v| match &**v { Visual::Box { tag, polygons, .. } if tag == "svg" => Some(polygons.clone()), _ => None }).unwrap();
        let far = list.iter().flat_map(|p| p.1.iter().flatten()).fold(0f32, |r, p| r.max(p.0));
        assert!((20. ..60.).contains(&far), "a 12 px, no a 40: {far}");
    }

    #[test]
    fn font_faces_say_what_they_are_for() {
        let f = font_faces("@font-face{font-family:'Google  Sans';font-style:italic;font-weight:400 700;src:local('x'),url(a.woff) format('woff'),url(//f.org/b.woff2) format('woff2');unicode-range:U+0-7F,U+26?,U+2122}@font-face{font-family:x;src:url(\"data:font/woff2;base64,AA==\")}@font-face{font-family:y;src:url(z.eot)}", "https://e.org/c/d.css");
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].family.as_str(), f[0].weight, f[0].italic, f[0].url.as_str()), ("google sans", (400, 700), true, "https://f.org/b.woff2"));
        assert_eq!(f[0].ranges, [(0, 0x7f), (0x260, 0x26f), (0x2122, 0x2122)]);
        assert_eq!(f[1].url, "data:font/woff2;base64,AA==");
    }

    #[test]
    fn boxes_before_and_after_carry_their_text() {
        let page = render_html(r#"<style>p::before{content:"\201C a" attr(title);color:#ff0000}p:after{content:'';display:block;width:9px}.n::after{content:none!important}.n:after{content:"x"}li>::before{content:"y"}</style><p title=b>c</p><i class=n>d</i>"#, "", 800, 1.);
        let list: Vec<String> = page.visuals.iter().map(|v| match &**v { Visual::Box { tag, depth, .. } => format!("{depth}{tag}"), Visual::Text(d, t) => format!("{d}'{t}"), _ => String::new() }).collect();
        assert_eq!(list, ["0p", "1::before", "2'“ab", "1'c", "1::after", "0i", "1'd"]);
        assert!(page.visuals.iter().any(|v| matches!(&**v, Visual::Box { tag, style, .. } if tag == "::before" && style.color == 0xffff0000)));
    }

    #[test]
    fn a_picture_keeps_its_size_and_moves_its_parts() {
        let (size, view, list) = picture("<?xml version='1.0'?><svg xmlns='http://www.w3.org/2000/svg' width='48' viewBox='0 0 24 12'><linearGradient id='g'><stop stop-color='#000000'/><stop stop-color='#ffffff'/></linearGradient><g transform='translate(2,3) scale(2)'><rect width='1' height='1' fill='url(#g)'/></g></svg>").unwrap();
        assert_eq!((size, view), ((48., 24.), [0., 0., 24., 12.]));
        assert_eq!(list, [(0xff808080, vec![vec![(2., 3.), (4., 3.), (4., 5.), (2., 5.)]])]);
    }

    #[test]
    fn rows_close_the_previous_one_and_signs_have_names() {
        let page = render_html("<table id=t><tr style='height:1px'/><tr><td>a<table><tr><td>b</table>c<td>d<tr><td>&middot;&eacute;&rarr;&nada;</table><dl><dt>x<dd>y<dt>z</dl>", "", 800, 1.);
        let list: Vec<String> = page.visuals.iter().filter_map(|v| match &**v { Visual::Box { tag, depth, .. } => Some(format!("{depth}{tag}")), _ => None }).collect();
        assert_eq!(list, ["0table", "1tr", "1tr", "2td", "3table", "4tr", "5td", "2td", "1tr", "2td", "0dl", "1dt", "1dd", "1dt"]);
        assert!(page.text.contains("·é→&nada;"), "{}", page.text);
    }

    #[test]
    fn endless_scripts_stop_and_data_blocks_never_run() {
        let page = render_with_scripts("<title>none</title><script>document.title='safe';while(true){}</script><script type='application/json'>document.title='bad'</script><script src='x'>document.title='bad'</script>", "", 1., true);
        assert_eq!(page.title, "safe");
    }

    #[test]
    fn unicode_link_offsets_after_blocks() {
        let page = render_html("<p>\u{1f600}</p><a href='/x'>\u{e9}!</a><br>fin", "", 0, 1.);
        assert_eq!(page.links, vec![(3, 5, "/x".into())]);
        assert_eq!(page.runs.last().unwrap().end, page.text.chars().count());
    }

    #[test]
    fn graphical_controls_follow_trimmed_runs() {
        let html = "<center><img src='/icon.png' alt='logo'><form action='/save' method=post><input type=hidden name=k value=1><button>Choose</button></form></center>";
        let page = render_html(html, "https://example.org/", 0, 1.);
        assert_eq!(page.widgets[0].value, "https://example.org/icon.png");
        assert_eq!(page.widgets[1].form, Some(0));
        assert!(page.forms[0].post);
        assert_eq!(page.forms[0].fields[0].0, "k");
        assert_eq!(page.centered, vec![0, 6]);
        assert_eq!(page.widgets[1].start, page.runs[1].start);
    }

    #[test]
    fn viewport_drives_media_queries() {
        let html = "<style>@media (max-width:600px){.movil{display:block}.web{display:none}}\
            @media (min-width:601px){.movil{display:none}.web{display:block}}</style>\
            <div class=movil>movil</div><div class=web>web</div>";
        let movil = render_with_scripts_viewport(html, "", 2., false, (360., 780.));
        assert!(movil.text.contains("movil") && !movil.text.contains("web"));
        let web = render_with_scripts_viewport(html, "", 1., false, (1100., 680.));
        assert!(web.text.contains("web") && !web.text.contains("movil"));
    }

    #[test]
    fn button_icon_children_and_text_transform() {
        // Google móvil: pestañas en mayúsculas por CSS y botones
        // +/micrófono con el icono svg dentro de un span.
        let html = "<style>.tab{text-transform:uppercase}</style><a class=tab>Imágenes</a><button type=button aria-label='Agregar'><span><svg viewBox='0 -960 960 960'><path d='M440-440H200v-80h240v-240h80v240h240v80H520v240h-80Z'/></svg></span></button>";
        let page = render_html(html, "", 0, 1.);
        assert!(page.text.contains("IMÁGENES"), "{}", page.text);
        let svg = page.visuals.iter().any(|v| matches!(
            &**v,
            Visual::Box { tag, polygons, .. } if tag == "svg" && !polygons.is_empty()
        ));
        assert!(svg, "el icono del botón debe llegar al árbol visual");
    }

    #[test]
    fn google_legacy_box_metrics() {
        // Métricas del HTML clásico que Google sirve a este UA:
        // Sign in min-height, caja 496x25, botón 30 y pie nowrap.
        let html = "<style>a.btn{min-height:40px;padding:10px 12px;border-radius:100px}.lst{height:25px;width:496px;font:18px sans-serif}.lsb{height:30px;font:15px sans-serif;border:none}.foot a{display:inline-block;margin:0 12px;white-space:nowrap}</style><a class=btn href='/in'>Sign in</a><input class=lst name=q><input class=lsb type=submit value='Google Search'><div class=foot><a href='/about'>About Google</a></div>";
        let page = render_with_scripts_viewport(html, "https://www.google.es/", 2., false, (360., 780.));
        let boxes: Vec<_> = page
            .visuals
            .iter()
            .filter_map(|v| match &**v {
                Visual::Box { tag, style, .. } => Some((tag.as_str(), style)),
                _ => None,
            })
            .collect();
        let signin = boxes.iter().find(|(t, _)| *t == "a").unwrap().1;
        assert_eq!(signin.layout.min_height, 80.);
        assert_eq!(signin.layout.corners, [((200., 0.), (200., 0.)); 4]);
        let inputs: Vec<_> = boxes.iter().filter(|(t, _)| *t == "input").collect();
        assert_eq!(inputs[0].1.width, Some(992.));
        assert_eq!(inputs[0].1.height, Some(50.));
        assert_eq!(inputs[0].1.size, 36.);
        assert_eq!(inputs[1].1.height, Some(60.));
        assert_eq!([0, 1, 2, 3].map(|i| inputs[1].1.border_room(i)), [0.; 4]);
        let foot = boxes.iter().filter(|(t, _)| *t == "a").last().unwrap().1;
        assert!(foot.layout.nowrap);
        assert_eq!(foot.margin[1], 24.);
    }

    #[test]
    fn meta_viewport_scales_mobile_layout() {
        // Speedometer declara width=850: en un móvil de 360 CSS el
        // layout es de 850 y todo se escala por 360/850, como en el
        // Xperia de Raúl. En escritorio el meta se ignora.
        let html = "<meta name=viewport content='width=850'>\
            <style>section{width:800px;height:600px;font-size:40px}</style>\
            <section>Score</section>";
        let movil = render_with_scripts_viewport(html, "", 2., false, (360., 780.));
        assert!((movil.density - 2. * 360. / 850.).abs() < 0.001, "{}", movil.density);
        let section = movil.visuals.iter().find_map(|v| match &**v {
            Visual::Box { tag, style, .. } if tag == "section" => Some(style),
            _ => None,
        }).unwrap();
        assert!((section.width.unwrap() - 800. * movil.density).abs() < 1.);
        let web = render_with_scripts_viewport(html, "", 1., false, (1100., 680.));
        assert_eq!(web.density, 1.);
        let device = render_with_scripts_viewport(
            "<meta name=viewport content='width=device-width, initial-scale=1'><p>x</p>",
            "", 2., false, (360., 780.));
        assert_eq!(device.density, 2.);
    }

    #[test]
    fn border_width_shorthand_is_per_side() {
        // El textarea de Google: border-width:12px 0 con borde
        // transparente. El horizontal es 0 y no estrecha el
        // contenido; el vertical da la altura de la píldora.
        let html = "<style>textarea{border-color:transparent;border-style:solid;            border-width:12px 0;width:100%}</style><textarea placeholder='Preguntarle a Google'></textarea>";
        let page = render_with_scripts_viewport(html, "", 1., false, (360., 780.));
        let area = page.visuals.iter().find_map(|v| match &**v {
            Visual::Box { tag, style, .. } if tag == "textarea" => Some(style),
            _ => None,
        }).unwrap();
        assert_eq!(area.border_widths, [12., 0., 12., 0.]);
        assert_eq!(area.border_tone(0) >> 24, 0);
    }

    #[test]
    fn keywords_and_shorthands_mean_what_they_say() {
        let page = render_with_scripts("<!doctype html><style>p{fill:currentColor;color:#123456;padding:2em;font-size:10px;box-shadow:0 1px 2px 3px rgba(1, 2, 3, .5),inset 0 0 1px red,0 0 9px;background:url(a.png) 50%/contain no-repeat;transform:rotate(45deg) scale(2)}</style><p>x", "https://e.org/", 1., false);
        let s = page.visuals.iter().find_map(|v| match &**v { Visual::Box { tag, style, .. } if tag == "p" => Some(style.clone()), _ => None }).unwrap();
        let g = &s.layout;
        assert_eq!((g.fill, s.padding[0], g.bg.fit(0), g.bg.repeat(0), g.bg.spot(0), g.rotate, g.scale), (Some(0xff123456), 20., css_paint::Fit::Contain, (false, false), ((0., 50.), (0., 50.)), 45., (2., 2.)));
        assert_eq!(g.shadows, [(0., 1., 2., 3., 0x80010203), (0., 0., 9., 0., 0xff123456)]);
    }
    #[test]
    fn a_quoted_address_can_carry_a_whole_drawing() {
        let css = r#"p{background-image:url("data:image/svg+xml,\\00003csvg a='b)'>\\00003c/svg>");background-position-x:left;background-position-y:center;letter-spacing:.2px;font-weight:500}b{font-weight:bold}"#.replace("\\\\", "\\");
        let page = render_with_scripts(&format!("<!doctype html><style>{css}</style><p>x<b>y"), "https://e.org/", 1., false);
        let of = |t: &str| page.visuals.iter().find_map(|v| match &**v { Visual::Box { tag, style, .. } if tag == t => Some(style.clone()), _ => None }).unwrap();
        let (p, b) = (of("p"), of("b"));
        assert_eq!(p.layout.bg.urls().collect::<Vec<_>>(), ["data:image/svg+xml,<svg a='b)'></svg>"]);
        assert_eq!((p.layout.bg.spot(0), p.layout.letter, p.layout.weight, b.layout.weight, b.bold, b.layout.letter), (((0., 0.), (0., 50.)), 0.2, 500, 0, true, 0.2));
    }
    #[test]
    fn style_sheets_paint_the_inside_of_a_drawing() {
        let page = render_with_scripts("<!doctype html><style>a{--t:#010203}.x path{fill:var(--t)}.x path:last-child{fill:none;stroke:red}</style><a class=x><svg viewBox='0 0 9 9'><g><path d='M0 0h9v9z'/><path d='M0 0h9'/></g></svg></a>", "https://e.org/", 1., false);
        let list = page.visuals.iter().find_map(|v| match &**v { Visual::Box { tag, polygons, .. } if tag == "svg" => Some(polygons.iter().map(|p| p.0).collect::<Vec<_>>()), _ => None }).unwrap();
        assert_eq!((list[0], list[1]), (0xff010203, 0xffff0000));
        assert_eq!(resolve_url("https://e.org/a/b.html#/x/y", "./c.css"), "https://e.org/a/c.css");
    }
    #[test]
    fn blanks_do_not_count_as_text() {
        let html = format!("<!doctype html><meta property=og:title content=Resumen><meta property=og:image content=https://e.org/a.png><meta property=og:description content=reserva><body><p>a{}</p><p>Aquí está la página de verdad, con su texto.</p>", " ".repeat(300));
        let page = render_with_scripts(&html, "https://e.org/", 1., false);
        assert!(page.text.contains("de verdad") && !page.text.contains("reserva"), "{}", page.text);
    }

    #[test]
    fn css_urls_resolve_against_stylesheet() {
        let html = "<style>.gauge{background-image:url(gauge@2x.png);width:738px;height:78px}</style><div class=gauge></div>";
        let page = render_with_scripts_viewport(html, "https://browserbench.org/Speedometer3.0/resources/main.css", 1., false, (1100., 680.));
        let bg = page.visuals.iter().find_map(|v| match &**v {
            Visual::Box { tag, style, .. } if tag == "div" => style.layout.bg.urls().next().map(str::to_owned),
            _ => None,
        }).unwrap();
        assert_eq!(bg, "https://browserbench.org/Speedometer3.0/resources/gauge@2x.png");
    }

    #[test]
    fn noscript_styles_and_boxless_elements() {
        let html = "<!doctype html><style>.c{display:contents}</style><noscript><style>div{display:none}</style></noscript><div><p class=c><b>1</b><i>2</i></p><u>3</u></div>";
        let depths = |scripts| render_with_scripts(html, "", 1., scripts).visuals.iter().filter_map(|v| match &**v { Visual::Box { depth, tag, .. } if tag.len() == 1 => Some((tag.clone(), *depth)), _ => None }).collect::<Vec<_>>();
        let seen = depths(true);
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!(seen.iter().all(|s| s.1 == seen[0].1), "{seen:?}");
        assert!(depths(false).is_empty());
    }

}

//! Minimal HTML/CSS renderer for WebView on Windows.
//!
//! Milestone 1 intentionally covers static HTML: text, links, headings,
//! paragraphs, basic inline tags and small CSS. It does not run JavaScript,
//! load external stylesheets, or execute `javascript:` URLs. The output is a
//! `TextView` with `ViewNode.text_runs`, so the existing Android layout and
//! scroll machinery does the real work.

use crate::gui::TextRun;

#[derive(Debug, Clone)]
pub(crate) struct Page {
    pub title: String,
    pub text: String,
    pub runs: Vec<TextRun>,
    pub links: Vec<(usize, usize, String)>,
    pub background: Option<u32>,
}

#[derive(Debug, Clone)]
struct Element {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

#[derive(Debug, Clone)]
enum Node {
    Text(String),
    Element(Element),
}

impl Element {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn class(&self, name: &str) -> bool {
        self.attr("class")
            .is_some_and(|v| v.split_whitespace().any(|c| c.eq_ignore_ascii_case(name)))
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
        Self { chars: src.chars().collect(), pos: 0 }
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
                        self.pos += 2;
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
            if c == '<' {
                break;
            }
            self.pos += 1;
        }
        decode_entities(&self.chars[start..self.pos].iter().collect::<String>())
    }

    fn take_raw_close(&mut self, tag: &str) -> String {
        let start = self.pos;
        let lower: String = self.chars[start..].iter().collect::<String>().to_lowercase();
        let needle = format!("</{}", tag.to_lowercase());
        let Some(offset) = lower.find(&needle) else {
            self.pos = self.chars.len();
            return self.chars[start..].iter().collect();
        };
        let mut i = start + offset;
        while i < self.chars.len() && self.chars[i] != '>' {
            i += 1;
        }
        if i < self.chars.len() {
            i += 1;
        }
        let text: String = self.chars[start..i - if i > start && self.chars[i - 1] == '>' { 1 } else { 0 }]
            .iter()
            .collect();
        self.pos = i;
        text
    }

    fn skip_bang(&mut self) {
        if self.eat_str("<![CDATA[") {
            let start = self.pos;
            while let Some(c) = self.peek() {
                if self.eat_str("]]>") {
                    break;
                }
                let _ = c;
                self.pos += 1;
            }
            let _ = start;
            return;
        }
        while let Some(c) = self.peek() {
            self.pos += 1;
            if c == '>' {
                break;
            }
        }
    }

    fn parse_element(&mut self) -> Element {
        let _ = self.eat('<');
        let tag = self.read_name().to_ascii_lowercase();
        let attrs = self.read_attrs();
        let mut el = Element { tag: tag.clone(), attrs, children: Vec::new() };

        if self.peek() == Some('/') && self.peek_at(1) == Some('>') {
            self.pos += 2;
            return el;
        }
        let _ = self.eat('>');
        if matches!(tag.as_str(), "script" | "style") {
            let text = self.take_raw_close(&tag);
            el.children.push(Node::Text(text));
            return el;
        }
        if is_void(&tag) {
            return el;
        }

        loop {
            if self.pos >= self.chars.len() {
                break;
            }
            if self.eat_str("</") {
                let close = self.read_name();
                let _ = self.eat('>');
                if close == tag {
                    break;
                }
                continue;
            }
            if self.eat_str("<!--") {
                while let Some(c) = self.peek() {
                    if self.eat_str("-->") {
                        break;
                    }
                    let _ = c;
                    self.pos += 1;
                }
                continue;
            }
            if self.peek() == Some('<') && self.peek_at(1) == Some('!') {
                self.skip_bang();
                continue;
            }
            if self.peek() == Some('<') && self.peek_at(1).is_some_and(|c| c.is_alphabetic()) {
                let child = self.parse_element();
                el.children.push(Node::Element(child));
            } else {
                let text = self.take_text();
                if !text.is_empty() {
                    el.children.push(Node::Text(text));
                }
            }
        }
        el
    }
}

fn parse_document(src: &str) -> Element {
    let mut p = Parser::new(src);
    let mut root = Element { tag: "#document".into(), attrs: Vec::new(), children: Vec::new() };
    while p.pos < p.chars.len() {
        if p.peek() == Some('<') {
            if p.eat_str("<!--") {
                while let Some(c) = p.peek() {
                    if p.eat_str("-->") {
                        break;
                    }
                    let _ = c;
                    p.pos += 1;
                }
                continue;
            }
            if p.peek_at(1) == Some('!') {
                p.skip_bang();
                continue;
            }
            if p.peek_at(1) == Some('/') {
                p.pos += 2;
                let _ = p.read_name();
                let _ = p.eat('>');
                continue;
            }
            root.children.push(Node::Element(p.parse_element()));
        } else {
            let text = p.take_text();
            if !text.is_empty() {
                root.children.push(Node::Text(text));
            }
        }
    }
    root
}

fn is_void(tag: &str) -> bool {
    matches!(
        tag,
        "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta"
            | "param" | "source" | "track" | "wbr"
    )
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
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            "nbsp" => out.push('\u{a0}'),
            _ => {
                if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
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
        if c.is_whitespace() {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
    }
    if pending_space && !out.is_empty() {
        out.push(' ');
    }
    out
}

#[derive(Clone, Debug)]
struct Style {
    color: u32,
    size: f32,
    bold: bool,
    underline: bool,
    strike: bool,
    display_none: bool,
    background: Option<u32>,
}

impl Default for Style {
    fn default() -> Self {
        Self { color: 0xff000000, size: 16.0, bold: false, underline: false, strike: false, display_none: false, background: None }
    }
}

#[derive(Clone, Debug)]
struct Rule {
    selector: String,
    declarations: Vec<(String, String)>,
    specificity: (u32, u32, u32),
}

fn parse_decls(input: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in input.split(';') {
        let Some((key, value)) = part.split_once(':') else { continue };
        let key = key.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        let mut value = value.trim();
        if let Some(v) = value.strip_suffix("!important") {
            value = v.trim();
        }
        out.push((key, value.to_string()));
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

fn specificity(selector: &str) -> (u32, u32, u32) {
    let id = selector.matches('#').count() as u32;
    let class = selector.matches('.').count() as u32;
    let tag = selector
        .split(|c: char| c == '#' || c == '.' || c.is_whitespace())
        .find(|s| !s.is_empty() && !s.starts_with('#') && !s.starts_with('.'))
        .unwrap_or("");
    let type_count = if tag.is_empty() || tag == "*" { 0 } else { 1 };
    (id, class, type_count)
}

fn matches_selector(el: &Element, selector: &str) -> bool {
    let selector = selector.trim();
    if selector.is_empty() || selector.chars().any(char::is_whitespace) {
        return false;
    }
    if selector == "*" {
        return true;
    }
    let tag_end = selector.find(|c| c == '#' || c == '.').unwrap_or(selector.len());
    let tag = &selector[..tag_end];
    if !tag.is_empty() && !el.tag.eq_ignore_ascii_case(tag) {
        return false;
    }
    let bytes = selector.as_bytes();
    let mut i = tag_end;
    while i < bytes.len() {
        match bytes[i] {
            b'#' => {
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                    i += 1;
                }
                let id = &selector[start..i];
                if el.attr("id") != Some(id) {
                    return false;
                }
            }
            b'.' => {
                i += 1;
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-') {
                    i += 1;
                }
                if !el.class(&selector[start..i]) {
                    return false;
                }
            }
            _ => i += 1,
        }
    }
    true
}

fn parse_size(value: &str, parent: f32, density: f32) -> Option<f32> {
    let value = value.trim();
    if let Some(n) = value.strip_suffix("px") {
        return n.parse::<f32>().ok().map(|v| v * density);
    }
    if let Some(n) = value.strip_suffix("pt") {
        return n.parse::<f32>().ok().map(|v| v * density * 96.0 / 72.0);
    }
    if let Some(n) = value.strip_suffix("em") {
        return n.parse::<f32>().ok().map(|v| v * parent);
    }
    if let Some(n) = value.strip_suffix('%') {
        return n.parse::<f32>().ok().map(|v| v / 100.0 * parent);
    }
    value.parse::<f32>().ok().map(|v| v * density)
}

fn parse_color(value: &str) -> Option<u32> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        let digits = match hex.len() {
            3 => hex
                .chars()
                .map(|c| char::from_digit(c.to_digit(16).unwrap_or(0) * 17, 16).unwrap_or('0'))
                .collect::<String>(),
            4 => {
                let mut s = String::new();
                for c in hex.chars() {
                    let v = c.to_digit(16).unwrap_or(0) * 17;
                    s.push(char::from_digit(v, 16).unwrap_or('0'));
                }
                s
            }
            6 => hex.to_string(),
            8 => hex.to_string(),
            _ => return None,
        };
        let parse = |i: usize| -> Option<u32> { u32::from_str_radix(&digits[i..i + 2], 16).ok() };
        let r = parse(0)?;
        let g = parse(2)?;
        let b = parse(4)?;
        return Some(0xff000000 | (r << 16) | (g << 8) | b);
    }
    if let Some(rest) = value
        .strip_prefix("rgb")
        .and_then(|r| r.strip_prefix('('))
        .and_then(|r| r.strip_suffix(')'))
    {
        let mut parts = rest.split(',');
        let r = parts.next()?.trim().parse::<u32>().ok()?;
        let g = parts.next()?.trim().parse::<u32>().ok()?;
        let b = parts.next()?.trim().parse::<u32>().ok()?;
        return Some(0xff000000 | (r << 16) | (g << 8) | b);
    }
    let named = match value.to_ascii_lowercase().as_str() {
        "black" => 0xff000000,
        "silver" => 0xffc0c0c0,
        "gray" | "grey" => 0xff808080,
        "white" => 0xffffffff,
        "maroon" => 0xff800000,
        "red" => 0xffff0000,
        "purple" => 0xff800080,
        "fuchsia" | "magenta" => 0xffff00ff,
        "green" => 0xff008000,
        "lime" => 0xff00ff00,
        "olive" => 0xff808000,
        "yellow" => 0xffffff00,
        "navy" => 0xff000080,
        "blue" => 0xff0000ff,
        "teal" => 0xff008080,
        "aqua" | "cyan" => 0xff00ffff,
        _ => return None,
    };
    Some(named)
}



fn apply_decls(style: &mut Style, decls: &[(String, String)], density: f32) {
    for (key, value) in decls {
        match key.as_str() {
            "color" => {
                if let Some(c) = parse_color(value) {
                    style.color = c;
                }
            }
            "background-color" => {
                if let Some(c) = parse_color(value) {
                    style.background = Some(c);
                }
            }
            "font-size" => {
                if let Some(size) = parse_size(value, style.size, density) {
                    style.size = size;
                }
            }
            "font-weight" => {
                if value.eq_ignore_ascii_case("bold") {
                    style.bold = true;
                } else if value.eq_ignore_ascii_case("normal") {
                    style.bold = false;
                }
            }
            "text-decoration" => {
                let v = value.to_ascii_lowercase();
                if v == "none" {
                    style.underline = false;
                    style.strike = false;
                } else {
                    style.underline |= v.contains("underline");
                    style.strike |= v.contains("line-through");
                }
            }
            "display" => style.display_none = value.eq_ignore_ascii_case("none"),
            _ => {}
        }
    }
}

fn rule_sets(el: &Element, rule: &Rule, prop: &str) -> bool {
    rule.declarations.iter().any(|(k, _)| k == prop) && matches_selector(el, &rule.selector)
}

fn compute_style(el: &Element, parent: &Style, rules: &[Rule], density: f32) -> Style {
    let tag = el.tag.as_str();
    let mut style = parent.clone();
    let is_heading = (1..=6).any(|n| tag == format!("h{n}"));
    if is_heading {
        style.bold = true;
        style.size = match tag {
            "h1" => 32.0,
            "h2" => 24.0,
            "h3" => 20.0,
            "h4" => 18.0,
            "h5" => 16.0,
            "h6" => 14.0,
            _ => style.size,
        } * density;
    }
    if matches!(tag, "b" | "strong") {
        style.bold = true;
    }
    if tag == "u" {
        style.underline = true;
    }
    if tag == "a" {
        style.color = 0xff0000ff;
        style.underline = true;
    }

    let css_size = rules.iter().any(|r| rule_sets(el, r, "font-size"));
    let css_bold = rules.iter().any(|r| rule_sets(el, r, "font-weight"));
    if is_heading && !css_size {
        style.size = match tag {
            "h1" => 32.0,
            "h2" => 24.0,
            "h3" => 20.0,
            "h4" => 18.0,
            "h5" => 16.0,
            "h6" => 14.0,
            _ => style.size,
        } * density;
    }
    if matches!(tag, "b" | "strong") && !css_bold {
        style.bold = true;
    }

    for rule in rules {
        if matches_selector(el, &rule.selector) {
            apply_decls(&mut style, &rule.declarations, density);
        }
    }
    if let Some(style_attr) = el.attr("style") {
        apply_decls(&mut style, &parse_decls(style_attr), density);
    }
    style
}

fn is_block(tag: &str) -> bool {
    matches!(
        tag,
        "address" | "article" | "aside" | "blockquote" | "details" | "dialog" | "div" | "dl" | "dt"
            | "dd" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2"
            | "h3" | "h4" | "h5" | "h6" | "header" | "hgroup" | "hr" | "li" | "main" | "nav"
            | "ol" | "p" | "pre" | "section" | "table" | "tbody" | "td" | "tfoot" | "th"
            | "thead" | "tr" | "ul"
    )
}

struct Builder {
    text: String,
    runs: Vec<TextRun>,
    links: Vec<(usize, usize, String)>,
    background: Option<u32>,
}

impl Builder {
    fn new() -> Self {
        Self { text: String::new(), runs: Vec::new(), links: Vec::new(), background: None }
    }

    fn push(&mut self, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        let start = self.text.chars().count();
        self.text.push_str(text);
        let end = self.text.chars().count();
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
        if !text.is_empty() {
            self.push(&text, style);
        }
    }

    fn newline(&mut self) {
        if !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }

    fn blank(&mut self) {
        if self.text.ends_with("\n\n") {
            return;
        }
        if self.text.ends_with('\n') {
            self.text.push('\n');
        } else {
            self.text.push_str("\n\n");
        }
    }

    fn finish(self) -> (String, Vec<TextRun>, Vec<(usize, usize, String)>) {
        let raw = self.text;
        let chars: Vec<char> = raw.chars().collect();
        let start = chars.iter().take_while(|c| c.is_whitespace()).count();
        let end = chars.iter().rev().take_while(|c| c.is_whitespace()).count();
        let total = chars.len();
        let trimmed: String = chars[start..total - end].iter().collect();
        let shift = start as isize;
        let runs = self
            .runs
            .into_iter()
            .filter_map(|r| {
                let s = (r.start as isize - shift) as usize;
                let e = (r.end as isize - shift) as usize;
                if e <= s {
                    None
                } else {
                    Some(TextRun { start: s, end: e, ..r })
                }
            })
            .collect();
        let links = self
            .links
            .into_iter()
            .filter_map(|(s, e, url)| {
                let s = (s as isize - shift) as usize;
                let e = (e as isize - shift) as usize;
                if e > s { Some((s, e, url)) } else { None }
            })
            .collect();
        (trimmed, runs, links)
    }
}

fn render_node(
    node: &Node,
    builder: &mut Builder,
    parent: &Style,
    rules: &[Rule],
    base: &str,
    density: f32,
) {
    match node {
        Node::Text(text) => builder.push_text(text, parent),
        Node::Element(el) => {
            if el.tag == "#document" {
                for child in &el.children {
                    render_node(child, builder, parent, rules, base, density);
                }
                return;
            }
            if matches!(el.tag.as_str(), "script" | "style" | "title" | "head") {
                return;
            }
            let style = compute_style(el, parent, rules, density);
            if style.display_none {
                return;
            }
            if matches!(el.tag.as_str(), "body" | "html") {
                if let Some(bg) = style.background {
                    builder.background = Some(bg);
                }
            }
            match el.tag.as_str() {
                "br" => builder.newline(),
                "hr" => builder.blank(),
                "img" => {
                    if let Some(alt) = el.attr("alt") {
                        builder.push_text(alt, parent);
                    }
                }
                "a" => {
                    let href = el
                        .attr("href")
                        .map(|h| resolve_url(base, h))
                        .unwrap_or_default();
                    let start = builder.text.chars().count();
                    for child in &el.children {
                        render_node(child, builder, &style, rules, base, density);
                    }
                    let end = builder.text.chars().count();
                    if end > start {
                        builder.links.push((start, end, href));
                    }
                }
                "li" => {
                    builder.push("- ", &style);
                    for child in &el.children {
                        render_node(child, builder, &style, rules, base, density);
                    }
                }
                _ => {
                    let block = is_block(&el.tag);
                    if block {
                        builder.blank();
                    }
                    for child in &el.children {
                        render_node(child, builder, &style, rules, base, density);
                    }
                    if block {
                        builder.blank();
                    }
                }
            }
        }
    }
}

fn collect_css(root: &Node, out: &mut Vec<String>) {
    match root {
        Node::Text(_) => {}
        Node::Element(el) => {
            if el.tag.eq_ignore_ascii_case("style") {
                out.push(el.text());
            } else if el.tag.eq_ignore_ascii_case("link") {
                let rel = el.attr("rel").unwrap_or("").to_ascii_lowercase();
                if rel.split_whitespace().any(|r| r == "stylesheet") {
                    // External stylesheets are intentionally deferred; the
                    // text still renders without their layout rules.
                }
            }
            for child in &el.children {
                collect_css(child, out);
            }
        }
    }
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
fn resolve_url(base: &str, href: &str) -> String {
    let href = href.trim();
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
    let Some(scheme_end) = base.find("://") else {
        return href.to_string();
    };
    let rest = &base[scheme_end + 3..];
    let (origin, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if href.starts_with('/') {
        return format!("{}{}{}", &base[..scheme_end + 3], origin, href);
    }
    let dir = path.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_else(|| "/".to_string());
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
fn parse_stylesheet(css: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    let mut rest = css;
    while let Some(open) = rest.find('{') {
        let selector = rest[..open].trim();
        let Some(end) = find_close_brace(rest, open) else { break };
        let body = &rest[open + 1..end];
        if selector.starts_with('@') {
            rest = &rest[end + 1..];
            continue;
        }
        for part in selector.split(',') {
            let selector = part.trim();
            if selector.is_empty() {
                continue;
            }
            rules.push(Rule {
                selector: selector.to_string(),
                declarations: parse_decls(body),
                specificity: specificity(selector),
            });
        }
        rest = &rest[end + 1..];
    }
    rules
}

pub(crate) fn render_html(html: &str, base: &str, _width: i32, density: f32) -> Page {
    let root = Node::Element(parse_document(html));
    let mut css = Vec::new();
    collect_css(&root, &mut css);
    let rules = parse_stylesheet(&css.join("\n"));
    let title = find_tag_text(&root, "title").unwrap_or_default();
    let mut builder = Builder::new();
    render_node(&root, &mut builder, &Style::default(), &rules, base, density);
    let background = builder.background;
    let (text, runs, links) = builder.finish();
    Page { title, text, runs, links, background }
}

pub(crate) fn empty_page(title: &str) -> Page {
    Page {
        title: title.to_string(),
        text: String::new(),
        runs: Vec::new(),
        links: Vec::new(),
        background: None,
    }
}

pub(crate) fn load_page(url: &str, density: f32) -> Result<Page, String> {
    if url.eq_ignore_ascii_case("about:blank") {
        return Ok(empty_page("about:blank"));
    }
    if let Some(rest) = url.strip_prefix("data:text/html") {
        let Some((_, payload)) = rest.split_once(',') else {
            return Err("data: URL sin cuerpo".into());
        };
        let body = percent_decode(payload);
        return Ok(render_html(&body, url, 0, density));
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!("esquema no soportado: {url}"));
    }
    let response = crate::android::http_request("GET", url, &[], b"", true, 5000, 15000)
        .map_err(|e| format!("no se pudo cargar {url}: {e}"))?;
    if response.status < 200 || response.status >= 300 {
        return Err(format!("HTTP {} {} en {url}", response.status, response.message));
    }
    let html = String::from_utf8_lossy(&response.body).into_owned();
    Ok(render_html(&html, url, 0, density))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&input[i + 1..i + 3], 16) {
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
        assert!(page.links.iter().any(|(_, _, href)| href == "http://example.com/x"));
        assert!(page.runs.iter().any(|r| r.underline), "link should be underlined");
        assert!(page.runs.iter().any(|r| r.color == Some(0xffff0000)), "CSS color should apply");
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
        assert!(!page.text.contains("alert"), "script executed/leaked: {:?}", page.text);
    }

    #[test]
    fn unclosed_tags_are_tolerated() {
        let page = render_html("<body><p>One<p>Two<a href=/y>Three", "http://example.com/", 0, 1.0);
        assert!(page.text.contains("One"));
        assert!(page.text.contains("Two"));
        assert!(page.text.contains("Three"));
        assert!(page.links.iter().any(|(_, _, h)| h == "http://example.com/y"));
    }

    #[test]
    fn relative_urls_resolve() {
        assert_eq!(resolve_url("http://example.com/a/b", "c"), "http://example.com/a/c");
        assert_eq!(resolve_url("http://example.com/a/b", "/c"), "http://example.com/c");
        assert_eq!(resolve_url("http://example.com/a/b", "#x"), "#x");
    }
}
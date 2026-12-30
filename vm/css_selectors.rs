//! Match CSS against the existing DOM path. The path ends at the candidate.
use super::{css_values, find_close_brace, parse_decls, Element, Node, Rule};

type Weight = (u32, u32, u32);
type Viewport = (f32, f32);

/// Locate punctuation outside strings, functional pseudo-classes and attributes.
fn boundary(input: &str, stop: impl Fn(char) -> bool) -> usize {
    let (mut quote, mut depth, mut escaped) = (None, 0usize, false);
    for (i, c) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if q == c {
                quote = None;
            }
        } else if depth == 0 && stop(c) {
            return i;
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '(' | '[' => depth += 1,
                ')' | ']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    input.len()
}

fn tokens(mut s: &str) -> Option<Vec<String>> {
    let mut out = vec![];
    let mut need_compound = true;
    loop {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        if out.len() >= 64 {
            return None;
        }
        if s.starts_with(['>', '+', '~']) {
            if need_compound {
                return None;
            }
            out.push(s[..1].to_owned());
            s = &s[1..];
            need_compound = true;
        } else {
            let end = boundary(s, |c| {
                c.is_ascii_whitespace() || matches!(c, '>' | '+' | '~')
            });
            if end == 0 {
                return None;
            }
            out.push(s[..end].to_owned());
            s = &s[end..];
            need_compound = false;
        }
    }
    (!need_compound).then_some(out)
}

fn ident(s: &mut &str) -> Option<String> {
    let mut out = String::new();
    let mut escaped = false;
    for c in s.chars() {
        if escaped {
            out.push(c);
            escaped = false
        } else if c == '\\' {
            escaped = true
        } else if c.is_alphanumeric() || matches!(c, '_' | '-') || !c.is_ascii() {
            out.push(c)
        } else {
            break;
        }
        *s = &s[c.len_utf8()..];
    }
    (!escaped && !out.is_empty()).then_some(out)
}

fn group<'a>(s: &mut &'a str, close: char) -> Option<&'a str> {
    let end = boundary(s, |c| c == close);
    let value = &s[..end];
    *s = s.get(end + 1..)?;
    Some(value)
}

/// Un selector ya leído, de derecha a izquierda: qué pide cada parte y cómo se
/// une con la de su izquierda.
#[derive(Clone, Debug, Default)]
pub(super) struct Code(Vec<(Vec<Bit>, u8)>);

/// Qué estados del ratón y del teclado le importan a alguna regla.
pub(super) static STATES: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

#[derive(Clone, Debug)]
enum Bit {
    Tag(String), Class(String), Id(String),
    /// Nombre, cómo se compara, con qué, y si da igual la mayúscula.
    Attr(String, u8, String, bool),
    /// `:is`, `:where` y `:not`.
    Any(Vec<Code>, bool),
    Host(Vec<Bit>), Slotted(Vec<Bit>),
    /// De qué lado se cuenta, solo entre los de su etiqueta, y `an+b`.
    Nth(bool, bool, i64, i64),
    /// `:has(…)`: cómo se llega (dentro, hijo, o detrás) y qué se busca.
    Has(Vec<(u8, Code)>),
    /// Con el ratón encima (1), con el teclado (2), apretado (4) o con quien tiene
    /// el teclado dentro (8).
    State(u8),
    Lang(String), Rtl(bool), Hint, Must(bool), Edit(bool), Always,
    Only(bool), Root, Link, Empty, Checked, Able(bool),
    /// En la capa de encima: un `popover` (cierto) o un diálogo.
    Aloft(bool),
    Never,
}

impl Code { fn ordered(&self) -> bool { fn bit(b: &Bit) -> bool { match b { Bit::Nth(..) | Bit::Only(_) | Bit::Has(_) => true, Bit::Any(l, _) => l.iter().any(Code::ordered), Bit::Host(l) | Bit::Slotted(l) => l.iter().any(bit), _ => false } } self.0.iter().any(|(l, join)| matches!(join, b'+' | b'~') || l.iter().any(bit)) } }

fn attribute(mut input: &str) -> Option<Bit> {
    input = input.trim();
    let name = ident(&mut input)?;
    input = input.trim_start();
    if input.is_empty() { return Some(Bit::Attr(name, 0, String::new(), false)) }
    let (op, how) = [("~=", 1), ("|=", 2), ("^=", 3), ("$=", 4), ("*=", 5), ("=", 6)].into_iter().find(|op| input.starts_with(op.0))?;
    input = input[op.len()..].trim_start();
    let mut expected = if let Some(q @ ('"' | '\'')) = input.chars().next() {
        input = &input[1..];
        let mut out = String::new();
        loop {
            let c = input.chars().next()?;
            input = &input[c.len_utf8()..];
            if c == q { break }
            if c == '\\' {
                let c = input.chars().next()?;
                input = &input[c.len_utf8()..];
                out.push(c)
            } else { out.push(c) }
        }
        out
    } else { ident(&mut input)? };
    let any_case = match input.trim().to_ascii_lowercase().as_str() {
        "i" => true,
        "s" => false,
        "" => matches!(name.to_ascii_lowercase().as_str(), "type" | "rel" | "lang" | "dir" | "method"),
        _ => return None,
    };
    if any_case { expected.make_ascii_lowercase() }
    Some(Bit::Attr(name, how, expected, any_case))
}

/// `an+b`; nada si no se entiende.
fn nth(rule: &str) -> Option<(i64, i64)> {
    let expr = rule.split_ascii_whitespace().collect::<String>().to_ascii_lowercase();
    match expr.as_str() { "odd" => return Some((2, 1)), "even" => return Some((2, 0)), _ => {} }
    let Some((a, b)) = expr.split_once('n') else { return expr.parse::<u32>().ok().map(|n| (0, n as i64)) };
    let step = match a { "-" => -1, "" | "+" => 1, _ => a.parse::<i32>().ok()? as i64 };
    Some((step, if b.is_empty() { 0 } else { b.parse::<i32>().ok()? as i64 }))
}

fn pseudo(name: &str, arg: Option<&str>) -> Bit {
    let (last, kind) = (name.contains("last"), name.ends_with("of-type"));
    if matches!(name, "nth-child" | "nth-of-type" | "nth-last-child" | "nth-last-of-type") { return arg.and_then(nth).map_or(Bit::Never, |(a, b)| Bit::Nth(last, kind, a, b)) }
    match (name, arg) { ("lang", Some(l)) => return Bit::Lang(l.trim().trim_matches(['"', '\'']).to_ascii_lowercase()), ("dir", Some(d)) => return Bit::Rtl(d.trim() == "rtl"), (_, Some(_)) => return Bit::Never, _ => {} }
    match name {
        "hover" | "focus" | "focus-visible" | "active" | "focus-within" => { let n = match name { "hover" => 1, "active" => 4, "focus-within" => 8, _ => 2 }; STATES.fetch_or(n, std::sync::atomic::Ordering::Relaxed); Bit::State(n) }
        "placeholder-shown" => Bit::Hint,
        "required" | "optional" => Bit::Must(name == "required"),
        "read-write" | "read-only" => Bit::Edit(name == "read-write"),
        "defined" | "valid" | "in-range" => Bit::Always,
        "open" => Bit::Attr("open".into(), 0, String::new(), false),
        "root" | "scope" => Bit::Root,
        "link" | "any-link" => Bit::Link,
        "empty" => Bit::Empty,
        "popover-open" => Bit::Aloft(true),
        "modal" => Bit::Aloft(false),
        "checked" => Bit::Checked,
        "enabled" | "disabled" => Bit::Able(name == "enabled"),
        "first-child" | "first-of-type" | "last-child" | "last-of-type" => Bit::Nth(last, kind, 0, 1),
        "only-child" | "only-of-type" => Bit::Only(kind),
        _ => Bit::Never,
    }
}

/// Lee una parte sin espacios, como `a.b[c]:not(d)`, y cuánto pesa.
fn compound(mut s: &str, depth: u8, budget: &mut usize) -> Option<(Vec<Bit>, Weight)> {
    if s.is_empty() || depth > 10 { return None }
    let mut bits = vec![];
    let mut weight = (0, 0, 0);
    if let Some(rest) = s.strip_prefix('*') { s = rest }
    else if !s.starts_with(['.', '#', '[', ':']) { weight.2 = 1; bits.push(Bit::Tag(ident(&mut s)?.to_ascii_lowercase())) }
    while !s.is_empty() {
        let marker = s.chars().next()?;
        s = &s[marker.len_utf8()..];
        match marker {
            '.' => { weight.1 += 1; bits.push(Bit::Class(ident(&mut s)?)) }
            '#' => { weight.0 += 1; bits.push(Bit::Id(ident(&mut s)?)) }
            '[' => { weight.1 += 1; bits.push(attribute(group(&mut s, ']')?)?) }
            ':' => {
                let name = ident(&mut s)?.to_ascii_lowercase();
                let arg = if let Some(rest) = s.strip_prefix('(') { s = rest; Some(group(&mut s, ')')?) } else { None };
                match name.as_str() {
                    "host" | "slotted" => {
                        // Quien tiene la sombra, o lo que se reparte en un `<slot>`.
                        weight.1 += (name == "host") as u32;
                        let inner = match arg {
                            Some(arg) => { let parts = tokens(arg.trim())?; if parts.len() != 1 { return None } let (b, w) = compound(&parts[0], depth + 1, budget)?; weight = (weight.0 + w.0, weight.1 + w.1, weight.2 + w.2); b }
                            None if name == "slotted" => return None,
                            None => vec![],
                        };
                        bits.push(if name == "host" { Bit::Host(inner) } else { Bit::Slotted(inner) });
                    }
                    "has" => {
                        let (mut list, mut most) = (vec![], (0, 0, 0));
                        for choice in css_values::split(arg?, ',') {
                            let c = choice.trim();
                            let join = c.bytes().next().filter(|b| matches!(b, b'>' | b'+' | b'~')).unwrap_or(b' ');
                            let (code, w) = compile(&tokens(c.trim_start_matches(['>', '+', '~']).trim())?, depth + 1, budget)?;
                            list.push((join, code));
                            most = most.max(w);
                        }
                        weight = (weight.0 + most.0, weight.1 + most.1, weight.2 + most.2);
                        bits.push(Bit::Has(list));
                    }
                    "is" | "not" | "where" | "matches" | "-webkit-any" | "-moz-any" => {
                        let (mut list, mut most) = (vec![], (0, 0, 0));
                        for choice in css_values::split(arg?, ',') {
                            let (code, w) = compile(&tokens(choice)?, depth + 1, budget)?;
                            list.push(code);
                            if name != "where" { most = most.max(w) }
                        }
                        weight = (weight.0 + most.0, weight.1 + most.1, weight.2 + most.2);
                        bits.push(Bit::Any(list, name == "not"));
                    }
                    _ => { weight.1 += 1; bits.push(pseudo(&name, arg)) }
                }
            }
            _ => return None,
        }
    }
    Some((bits, weight))
}

fn compile(parts: &[String], depth: u8, budget: &mut usize) -> Option<(Code, Weight)> {
    let mut sum = (0, 0, 0);
    let mut out: Vec<(Vec<Bit>, u8)> = vec![];
    let mut join = 0;
    for s in parts {
        if let ">" | "+" | "~" = s.as_str() { join = s.as_bytes()[0]; continue }
        *budget = budget.checked_sub(1)?;
        let (bits, w) = compound(s, depth, budget)?;
        sum = (sum.0 + w.0, sum.1 + w.1, sum.2 + w.2);
        out.push((bits, if out.is_empty() { 0 } else if join == 0 { b' ' } else { join }));
        join = 0;
    }
    out.reverse();
    Some((Code(out), sum))
}

fn bit(b: &Bit, el: &Element, path: &[&Element], budget: &mut usize) -> bool {
    let parent = || path.len().checked_sub(2).map(|i| path[i]);
    match b {
        Bit::Tag(t) => t.eq_ignore_ascii_case(&el.tag),
        Bit::Class(c) => el.class(c),
        Bit::Id(i) => el.attr("id") == Some(i),
        Bit::Attr(name, how, want, any_case) => {
            let Some(value) = el.attr(name) else { return false };
            let lower;
            let value = if *any_case { lower = value.to_ascii_lowercase(); lower.as_str() } else { value };
            match how {
                0 => true,
                6 => value == want,
                2 => value == want || value.strip_prefix(want.as_str()).is_some_and(|s| s.starts_with('-')),
                _ if want.is_empty() => false,
                1 => value.split_ascii_whitespace().any(|part| part == want),
                3 => value.starts_with(want.as_str()),
                4 => value.ends_with(want.as_str()),
                _ => value.contains(want.as_str()),
            }
        }
        Bit::Any(list, not) => list.iter().any(|c| test(path, &c.0, budget)) != *not,
        Bit::Host(inner) => el.attr(super::SCOPE_HOST).is_some() && inner.iter().all(|b| bit(b, el, path, budget)),
        Bit::Slotted(inner) => inner.iter().all(|b| bit(b, el, path, budget)),
        Bit::Root => el.tag == "html" && parent().is_none_or(|p| p.tag == "#document"),
        Bit::Link => matches!(el.tag.as_str(), "a" | "area") && el.attr("href").is_some(),
        Bit::Empty => el.children.is_empty(),
        Bit::Aloft(pop) => el.attr(super::MODAL).is_some() && if *pop { el.attr("popover").is_some() } else { el.tag == "dialog" },
        Bit::Checked => el.attr("checked").is_some() || el.attr("selected").is_some(),
        Bit::Has(list) => list.iter().any(|(join, code)| has(path, el, *join, code)),
        Bit::State(n) => el.attr(super::STATE).is_some_and(|s| s.parse::<u8>().is_ok_and(|s| s & n != 0)),
        Bit::Lang(l) => path.iter().rev().find_map(|e| e.attr("lang")).is_some_and(|v| { let v = v.to_ascii_lowercase(); v == *l || v.strip_prefix(l.as_str()).is_some_and(|r| r.starts_with('-')) }),
        Bit::Rtl(yes) => path.iter().rev().find_map(|e| e.attr("dir")).is_some_and(|d| d.eq_ignore_ascii_case("rtl")) == *yes,
        Bit::Hint => matches!(el.tag.as_str(), "input" | "textarea") && el.attr("placeholder").is_some() && el.attr("value").unwrap_or("").is_empty() && el.children.is_empty(),
        Bit::Must(yes) => matches!(el.tag.as_str(), "input" | "textarea" | "select") && el.attr("required").is_some() == *yes,
        Bit::Edit(yes) => (matches!(el.tag.as_str(), "input" | "textarea") && el.attr("readonly").is_none() && el.attr("disabled").is_none() || el.attr("contenteditable").is_some_and(|v| v != "false")) == *yes,
        Bit::Always => true,
        Bit::Able(yes) => matches!(el.tag.as_str(), "input" | "textarea" | "select" | "button" | "option" | "fieldset") && el.attr("disabled").is_none() == *yes,
        Bit::Nth(last, kind, a, b) => {
            let Some(parent) = parent() else { return false };
            let like = |n: &Node| matches!(n, Node::Element(e) if !*kind || e.tag == el.tag);
            let me = |n: &Node| matches!(n, Node::Element(e) if std::ptr::eq(&**e, el));
            // Los más corrientes, sin contarlos todos.
            let count = if *last { count_to(parent.children.iter().rev(), like, me, *a, *b) } else { count_to(parent.children.iter(), like, me, *a, *b) };
            let Some(n) = count else { return false };
            let d = n - b;
            d == 0 || (*a != 0 && d % a == 0 && d / a >= 0)
        }
        Bit::Only(kind) => parent().is_some_and(|p| p.children.iter().all(|n| !matches!(n, Node::Element(e) if !std::ptr::eq(&**e, el) && (!*kind || e.tag == el.tag)))),
        Bit::Never => false,
    }
}
/// Qué número hace; nada si no está, o si ya no puede ser el que se busca.
fn count_to<'a>(list: impl Iterator<Item = &'a Node>, like: impl Fn(&Node) -> bool, me: impl Fn(&Node) -> bool, a: i64, b: i64) -> Option<i64> {
    let mut n = 0;
    for x in list { if like(x) { n += 1; if me(x) { return Some(n) } if a == 0 && n >= b { return None } } }
    None
}

/// Hay algo dentro, o detrás, que cumple. Con un tope, por si la página es enorme.
fn has(path: &[&Element], el: &Element, join: u8, code: &Code) -> bool {
    fn dig<'a>(way: &mut Vec<&'a Element>, el: &'a Element, deep: bool, code: &Code, left: &mut usize) -> bool {
        for c in &el.children {
            let Node::Element(c) = c else { continue };
            if *left == 0 { return false }
            *left -= 1;
            way.push(c);
            let yes = test(way, &code.0, &mut 512) || deep && dig(way, c, deep, code, left);
            way.pop();
            if yes { return true }
        }
        false
    }
    if matches!(join, b' ' | b'>') { return dig(&mut path.to_vec(), el, join == b' ', code, &mut 5000) }
    let Some(up) = path.len().checked_sub(2).map(|i| path[i]) else { return false };
    let mut way = path.to_vec();
    let last = way.len() - 1;
    let after = up.children.iter().filter_map(|c| if let Node::Element(c) = c { Some(&**c) } else { None }).skip_while(|c| !std::ptr::eq(*c, el)).skip(1);
    after.take(if join == b'+' { 1 } else { usize::MAX }).any(|c| { way[last] = c; test(&way, &code.0, &mut 512) })
}

fn test(path: &[&Element], parts: &[(Vec<Bit>, u8)], budget: &mut usize) -> bool {
    let (Some(el), Some((bits, join))) = (path.last(), parts.first()) else { return false };
    if *budget == 0 { return false }
    *budget -= 1;
    if !bits.iter().all(|b| bit(b, el, path, budget)) { return false }
    let rest = &parts[1..];
    match join {
        0 => true,
        b'>' => test(&path[..path.len() - 1], rest, budget),
        b'+' | b'~' => {
            // Los hermanos anteriores, del más cercano al más lejano.
            let [.., parent, el] = path else { return false };
            let mut before: Vec<&Element> = Vec::new();
            for child in &parent.children { if let Node::Element(e) = child { if std::ptr::eq(&**e, *el) { break } before.push(e) } }
            let mut beside = path.to_vec();
            let last = beside.len() - 1;
            before.into_iter().rev().take(if *join == b'+' { 1 } else { usize::MAX }).any(|e| { beside[last] = e; test(&beside, rest, budget) })
        }
        _ => (1..path.len()).rev().any(|end| test(&path[..end], rest, budget)),
    }
}

/// Reglas de un sitio (la página o una sombra), a mano por lo que exige su
/// última parte: para cada elemento solo se prueban las que podrían ser suyas.
/// Dos sombras con el mismo texto comparten las mismas.
pub(super) struct Part {
    rules: Vec<Rule>,
    by: std::collections::HashMap<(char, String), Vec<u32>>,
    any: Vec<u32>,
    /// Lo que se pinta antes y después de cada elemento.
    sides: Vec<Part>,
    /// A algún selector le importa quién va al lado.
    ordered: bool,
    /// Las reglas que dicen con qué se pinta un dibujo, aparte: son pocas.
    inks: Option<Box<Part>>,
    /// Cómo acaba cada animación.
    ends: std::collections::HashMap<String, std::sync::Arc<Vec<(String, String, bool)>>>,
    /// Número único: la dirección de una hoja que se va la puede tener otra.
    id: u64,
}
fn number() -> u64 { static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1); NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
impl Part {
    /// `rules`, ya en orden de prioridad.
    pub(super) fn new(rules: Vec<Rule>) -> Part {
        let (frames, rules): (Vec<Rule>, Vec<Rule>) = rules.into_iter().partition(|r| r.side == FRAMES);
        let ends = frames.into_iter().map(|r| (r.selector[0].clone(), r.declarations)).collect();
        let ordered = rules.iter().any(|r| r.code.ordered());
        let ink: Vec<Rule> = rules.iter().filter(|r| r.side == 0 && r.declarations.iter().any(|d| matches!(d.0.as_str(), "fill" | "stroke" | "stroke-width" | "fill-opacity" | "stroke-opacity" | "text-anchor") || d.0 == "display" && d.1 == "none")).cloned().collect();
        let inks = (!ink.is_empty()).then(|| Box::new(Part::indexed(ink)));
        let (own, rest): (Vec<Rule>, Vec<Rule>) = rules.into_iter().partition(|r| r.side == 0);
        let mut sides: [Vec<Rule>; 3] = Default::default();
        for r in rest { sides[r.side as usize - 1].push(r) }
        Part { sides: sides.into_iter().map(Part::indexed).collect(), ordered, inks, ends, ..Part::indexed(own) }
    }
    fn indexed(mut rules: Vec<Rule>) -> Part {
        for r in &mut rules { r.id = number() }
        let mut part = Part { rules: Vec::new(), by: Default::default(), any: Vec::new(), sides: Vec::new(), ordered: false, inks: None, ends: Default::default(), id: number() };
        for (i, rule) in rules.iter().enumerate() {
            match rule.selector.last().and_then(|part| key(part)) {
                Some(k) => part.by.entry(k).or_default().push(i as u32),
                None => part.any.push(i as u32),
            }
        }
        part.rules = rules;
        part
    }
    /// Las que valen. `aim`: 0, para un elemento suyo; 1, para quien tiene la
    /// sombra; 2, para lo que se reparte en ella.
    fn find<'a>(&'a self, side: usize, path: &[&Element], aim: u8, out: &mut Vec<&'a Rule>) {
        let part = match side { 0 => self, 9 => match &self.inks { Some(p) => p, None => return }, n => &self.sides[n - 1] };
        if part.rules.is_empty() { return }
        let Some(el) = path.last() else { return };
        let mut found = part.any.clone();
        let mut add = |kind: char, name: &str| if let Some(list) = part.by.get(&(kind, name.to_owned())) { found.extend(list) };
        if aim == 0 {
            add('t', &el.tag);
            if let Some(id) = el.attr("id") { add('#', id) }
            for class in el.attr("class").unwrap_or("").split_whitespace() { add('.', class) }
        }
        found.sort_unstable();
        found.dedup();
        out.extend(found.into_iter().map(|i| &part.rules[i as usize]).filter(|r| r.aim == aim && test(path, &r.code.0, &mut 2048)));
    }
}

/// Las hojas de un documento, y lo ya calculado con ellas.
pub(super) struct Sheet {
    page: std::sync::Arc<Part>,
    scopes: std::collections::HashMap<String, std::sync::Arc<Part>>,
    /// Estilos ya calculados: por el de su padre y lo que le toca.
    pub(super) memo: std::cell::RefCell<std::collections::HashMap<(u64, u64), std::sync::Arc<super::Style>>>,
    pub(super) ordered: bool,
    pub(super) pieces: std::cell::RefCell<std::collections::HashMap<*const Element, super::Piece>>,
}
impl Sheet {
    /// `old`: la de antes. Si la página no ha cambiado de reglas, lo que sabía
    /// sigue valiendo; lo de cada sombra depende de las suyas (ver `stamp`).
    pub(super) fn new(page: std::sync::Arc<Part>, scopes: std::collections::HashMap<String, std::sync::Arc<Part>>, old: Option<Sheet>) -> Sheet {
        let ordered = page.ordered || scopes.values().any(|p| p.ordered);
        match old.filter(|o| std::sync::Arc::ptr_eq(&o.page, &page) && o.ordered == ordered) {
            Some(o) => Sheet { page, scopes, ordered, ..o },
            None => Sheet { page, scopes, ordered, memo: Default::default(), pieces: Default::default() },
        }
    }
    /// Las reglas de las sombras que tocan a un elemento, como un número.
    pub(super) fn stamp(&self, el: &Element) -> u64 {
        if self.scopes.is_empty() { return 0 }
        let of = |k: &str| el.attr(k).and_then(|s| self.scopes.get(s)).map_or(0, |p| p.id);
        of(super::SCOPE).wrapping_mul(31).wrapping_add(of(super::SCOPE_HOST))
    }
    pub(super) fn inks(&self) -> bool { self.page.inks.is_some() || self.scopes.values().any(|p| p.inks.is_some()) }
    /// Solo las que dicen con qué se pinta un dibujo.
    pub(super) fn inked(&self, path: &[&Element]) -> Vec<&Rule> { self.all(path, 9) }
    /// Lo que deja puesto una animación al acabar.
    pub(super) fn end_of(&self, name: &str) -> Option<&[(String, String, bool)]> { self.page.ends.get(name).or_else(|| self.scopes.values().find_map(|p| p.ends.get(name))).map(|d| &d[..]) }
    pub(super) fn matching(&self, path: &[&Element]) -> Vec<&Rule> { self.all(path, 0) }
    /// 1: `::before`, 2: `::after`, 3: `::placeholder`.
    pub(super) fn beside(&self, path: &[&Element], side: usize) -> Vec<&Rule> { self.all(path, side) }
    fn all(&self, path: &[&Element], side: usize) -> Vec<&Rule> {
        let mut out = Vec::new();
        let Some(el) = path.last() else { return out };
        // Lo interno va siempre al final de los atributos.
        if !path.iter().any(|e| e.attrs.last().is_some_and(|a| a.0.starts_with('\0')) && e.attr(super::SCOPE_HOST).is_some()) { self.page.find(side, path, 0, &mut out); return out }
        // El camino de cada ámbito: solo lo suyo y, en una sombra, su dueño.
        let last = path.len() - 1;
        let way = |scope: Option<&str>| -> Vec<&Element> { path.iter().enumerate().filter(|(i, e)| *i == last || e.attr(super::SCOPE) == scope || scope.is_some() && e.attr(super::SCOPE_HOST) == scope).map(|(_, e)| *e).collect() };
        // Lo que dice quien usa el elemento manda sobre lo que dice su sombra.
        if let Some((s, p)) = el.attr(super::SCOPE_HOST).and_then(|s| self.scopes.get_key_value(s)) { p.find(side, &way(Some(s)), 1, &mut out) }
        if let Some((s, p)) = path[..last].last().filter(|p| p.tag == "slot").and_then(|p| p.attr(super::SCOPE)).and_then(|s| self.scopes.get_key_value(s)) { p.find(side, &way(Some(s)), 2, &mut out) }
        match el.attr(super::SCOPE) {
            None => self.page.find(side, &way(None), 0, &mut out),
            Some(s) => if let Some(p) = self.scopes.get(s) { p.find(side, &way(Some(s)), 0, &mut out) },
        }
        out
    }
}

fn key(part: &str) -> Option<(char, String)> {
    let mut s = part;
    let mut best: Option<(char, String)> = None;
    if !s.starts_with(['*', '.', '#', '[', ':']) { best = Some(('t', ident(&mut s)?.to_ascii_lowercase())) }
    while let Some(c) = s.chars().next() {
        s = &s[c.len_utf8()..];
        match c {
            '#' => return Some(('#', ident(&mut s)?)),
            '.' => { let name = ident(&mut s)?; if best.as_ref().is_none_or(|b| b.0 == 't') { best = Some(('.', name)) } }
            '[' => { group(&mut s, ']')?; }
            '(' => { group(&mut s, ')')?; }
            _ => {}
        }
    }
    best
}

#[cfg(test)]
fn matches(path: &[&Element], selector: &[String]) -> bool { compile(selector, 0, &mut 2048).is_some_and(|c| test(path, &c.0.0, &mut 2048)) }

fn feature(query: &str, vp: Viewport) -> bool {
    let query = query.trim();
    let (key, op, value) = if let Some((key, value)) = query.split_once(':') {
        let key = key.trim();
        let value = value.trim();
        match (key, value) {
            ("orientation", "landscape") => return vp.0 > vp.1,
            ("orientation", "portrait") => return vp.1 >= vp.0,
            ("prefers-color-scheme", "light")
            | ("prefers-reduced-motion", "no-preference")
            | ("hover" | "any-hover", "hover")
            | ("pointer" | "any-pointer", "fine") => return true,
            _ => {}
        }
        if let Some(key) = key.strip_prefix("min-") {
            (key, ">=", value)
        } else if let Some(key) = key.strip_prefix("max-") {
            (key, "<=", value)
        } else {
            (key, "=", value)
        }
    } else if let Some((a, op, b)) = [">=", "<=", ">", "<", "="]
        .into_iter()
        .find_map(|op| query.split_once(op).map(|(a, b)| (a.trim(), op, b.trim())))
    {
        (a, op, b)
    } else {
        return matches!(
            query,
            "color" | "hover" | "any-hover" | "pointer" | "any-pointer" | "width" | "height"
        );
    };
    let actual = match key {
        "width" | "device-width" => vp.0,
        "height" | "device-height" => vp.1,
        _ => return false,
    };
    let Some(limit) = css_values::length(value, 16., 16., actual, vp) else {
        return false;
    };
    match op {
        ">=" => actual >= limit,
        "<=" => actual <= limit,
        ">" => actual > limit,
        "<" => actual < limit,
        _ => actual == limit,
    }
}

pub(super) fn media(query: &str, vp: Viewport) -> bool {
    css_values::split(query, ',').iter().any(|q| {
        let mut q = q.trim();
        let negate = q.starts_with("not ");
        q = q
            .strip_prefix("only ")
            .or_else(|| q.strip_prefix("not "))
            .unwrap_or(q)
            .trim_start();
        let mut matched = true;
        let mut first = true;
        while !q.is_empty() {
            if !first {
                let Some(rest) = q.strip_prefix("and") else {
                    return false;
                };
                q = rest.trim_start();
            }
            if let Some(rest) = q.strip_prefix('(') {
                q = rest;
                let Some(expr) = group(&mut q, ')') else {
                    return false;
                };
                matched &= feature(expr, vp);
            } else if first {
                let Some(name) = ident(&mut q) else {
                    return false;
                };
                matched &= matches!(name.as_str(), "screen" | "all");
            } else {
                return false;
            }
            q = q.trim_start();
            first = false;
        }
        !first && matched != negate
    })
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut quote = None;
    let mut chars = css.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            out.push(c);
            if let Some(escaped) = chars.next() {
                out.push(escaped)
            }
            continue;
        }
        if let Some(q) = quote {
            if q == c {
                quote = None
            }
        } else if matches!(c, '"' | '\'') {
            quote = Some(c);
        } else if c == '/' && chars.next_if_eq(&'*').is_some() {
            while let Some(c) = chars.next() {
                if c == '*' && chars.next_if_eq(&'/').is_some() {
                    break;
                }
            }
            continue;
        }
        out.push(c)
    }
    out
}

/// Las capas (`@layer`) en el orden en que se nombran, en todas las hojas.
#[derive(Default)]
pub(super) struct Layers { names: Vec<String>, loose: usize }
impl Layers {
    /// Número de una capa; las de fuera se apuntan antes que las de dentro.
    fn id(&mut self, up: &str, name: &str) -> String {
        let name = if name.is_empty() { self.loose += 1; format!("#{}", self.loose) } else { name.to_owned() };
        let full = if up.is_empty() { name } else { format!("{up}.{name}") };
        let mut part = String::new();
        for w in full.split('.') {
            if !part.is_empty() { part.push('.') }
            part += w;
            if !self.names.contains(&part) { self.names.push(part.clone()) }
        }
        full
    }
    /// Lugar de cada capa: la última manda más, y lo que va fuera de todas, más aún.
    fn place(&self, name: &str) -> Vec<usize> {
        // Los valores de partida, antes que nada.
        if name == FIRST { return vec![] }
        let mut out = Vec::new();
        let mut end = 0;
        while end < name.len() {
            end = name[end..].find('.').map_or(name.len(), |i| end + i);
            out.push(self.names.iter().position(|n| *n == name[..end]).unwrap_or(0));
            end += 1;
        }
        out.push(usize::MAX);
        out
    }
    /// Ordena reglas de una o varias hojas: por capa y por lo que concretan.
    pub(super) fn sort(&self, rules: &mut [Rule]) {
        if self.names.is_empty() { return rules.sort_by_key(|r| r.specificity) }
        let known: std::collections::HashMap<&str, Vec<usize>> = self.names.iter().map(|n| (n.as_str(), self.place(n))).chain([("", vec![usize::MAX])]).collect();
        rules.sort_by(|a, b| known.get(&*a.layer).cmp(&known.get(&*b.layer)).then(a.specificity.cmp(&b.specificity)));
    }
}

/// `@supports`: lo que aquí no se hace dice que no, y la página usa su otro plan.
fn supports(q: &str) -> bool {
    let q = q.trim();
    if let Some(r) = q.strip_prefix("not").filter(|r| r.starts_with([' ', '('])) { return !supports(r) }
    let (mut parts, mut any, mut from) = (Vec::new(), false, 0);
    let mut at = 0;
    while at < q.len() {
        at += boundary(&q[at..], |c| c == ' ');
        if at >= q.len() { break }
        if let Some(n) = [" and ", " or "].iter().find(|w| q[at..].starts_with(**w)) {
            any |= n.trim() == "or";
            parts.push(&q[from..at]);
            from = at + n.len();
            at = from;
        } else { at += 1 }
    }
    parts.push(&q[from..]);
    if parts.len() > 1 { return if any { parts.into_iter().any(supports) } else { parts.into_iter().all(supports) } }
    if let Some(s) = q.strip_prefix("selector(") { return !s.contains("::-moz") && !s.contains("::-ms") }
    let Some(inner) = q.strip_prefix('(').and_then(|q| q.strip_suffix(')')) else { return q.starts_with("font-") };
    let inner = inner.trim();
    if inner.starts_with('(') || inner.starts_with("not") || inner.starts_with("selector(") { return supports(inner) }
    let (k, v) = inner.split_once(':').unwrap_or((inner, ""));
    let k = k.trim();
    !(["-moz-", "-ms-", "-webkit-touch", "-webkit-hyphens", "-webkit-overflow", "animation-timeline", "animation-range", "view-timeline", "scroll-timeline", "anchor", "position-a", "position-t", "hanging-punctuation", "offset-", "corner-shape", "text-box", "field-sizing", "interpolate-size", "backdrop-filter", "-webkit-backdrop-filter", "initial-letter"].iter().any(|p| k.starts_with(p))
        || ["masonry", "subgrid", "-apple-system-body", "anchor(", "paint(", "sibling-"].iter().any(|p| v.contains(p)))
}

/// Dónde se está leyendo: la medida, la capa y, si van unas reglas dentro de
/// otras, los selectores de la de fuera.
const FRAMES: u8 = 9;
const FIRST: &str = "#de serie";
struct Place<'a> { vp: Viewport, layer: &'a str, up: &'a [String] }

fn rules(mut rest: &str, here: &Place, depth: u8, out: &mut Vec<Rule>, layers: &mut Layers, budget: &mut usize) {
    if depth > 16 {
        return;
    }
    let nested = !here.up.is_empty();
    // Lo que se dice sin abrir otra regla es de la de fuera.
    let mut loose = String::new();
    while !rest.is_empty() {
        let open = boundary(rest, |c| matches!(c, '{' | ';'));
        if open == rest.len() {
            loose += rest;
            break;
        }
        if rest.as_bytes()[open] == b';' {
            let said = rest[..open].trim();
            if let Some(names) = said.strip_prefix("@layer") { for n in names.split(',') { if !n.trim().is_empty() { layers.id(here.layer, n.trim()); } } }
            else if nested && !said.starts_with('@') { loose += said; loose.push(';') }
            rest = &rest[open + 1..];
            continue;
        }
        let Some(close) = find_close_brace(rest, open) else {
            break;
        };
        let head = rest[..open].trim();
        let body = &rest[open + 1..close];
        rest = &rest[close + 1..];
        if nested && !loose.trim().is_empty() { add(here.up, &std::mem::take(&mut loose), here, out, budget) }
        if head.starts_with('@') {
            let header = head.to_ascii_lowercase();
            if header.starts_with("@layer") {
                let name = layers.id(here.layer, head[6..].trim());
                rules(body, &Place { layer: &name, ..*here }, depth + 1, out, layers, budget)
            } else if let Some(name) = header.starts_with("@property").then(|| head[9..].trim()).filter(|n| n.starts_with("--")) {
                // Su valor de partida: lo que vale si nadie dice otra cosa.
                if let Some(v) = parse_decls(body).into_iter().find(|d| d.0 == "initial-value") { let first = layers.id("", FIRST); add(&[":root".into()], &format!("{name}:{}", v.1), &Place { layer: &first, ..*here }, out, budget) }
            } else if let Some(name) = header.contains("keyframes").then(|| head.split_whitespace().nth(1)).flatten() {
                let mut at = 0;
                while let Some(open) = body[at..].find('{').map(|i| i + at) {
                    let Some(close) = find_close_brace(body, open) else { break };
                    if body[at..open].split(',').any(|s| matches!(s.trim(), "to" | "100%")) {
                        out.push(Rule { aim: 0, id: 0, selector: vec![name.trim_matches(['"', '\'']).to_owned()], code: Code(vec![]), side: FRAMES, declarations: std::sync::Arc::new(parse_decls(&body[open + 1..close])), specificity: (0, 0, 0), layer: here.layer.into() });
                    }
                    at = close + 1;
                }
            } else if header.strip_prefix("@supports").is_some_and(supports)
                || header.strip_prefix("@media").is_some_and(|q| media(q, here.vp))
                // Sin saber aún lo que mide la caja, se toma lo que mide la ventana.
                || header.strip_prefix("@container").and_then(|q| q.find('(').map(|i| &q[i..])).is_some_and(|q| !q.contains("style(") && media(&q.replace("inline-size", "width").replace("block-size", "height"), here.vp))
            {
                rules(body, here, depth + 1, out, layers, budget)
            }
            continue;
        }
        let parts: Vec<String> = css_values::split(head, ',').into_iter().map(str::trim).filter(|p| !p.is_empty() && p.len() <= 8192).flat_map(|p| {
            if !nested { return vec![p.to_owned()] }
            here.up.iter().map(|up| if p.contains('&') { p.replace('&', up) } else { format!("{up} {p}") }).collect()
        }).take(2000).collect();
        if body.contains('{') { rules(body, &Place { up: &parts, ..*here }, depth + 1, out, layers, budget) } else { add(&parts, body, here, out, budget) }
    }
    if nested && !loose.trim().is_empty() { add(here.up, &loose, here, out, budget) }
}

fn add(parts: &[String], body: &str, here: &Place, out: &mut Vec<Rule>, budget: &mut usize) {
    let declarations = std::sync::Arc::new(parse_decls(body));
    if declarations.is_empty() { return }
    let layer: std::sync::Arc<str> = here.layer.into();
        for part in parts {
            // Lo que se pinta antes o después de un elemento no es el elemento.
            let mut part = part.trim();
            let mut side = 0;
            for (end, n) in [("::before", 1), (":before", 1), ("::after", 2), (":after", 2), ("::placeholder", 3), ("::-webkit-input-placeholder", 3)] { if let Some(p) = part.strip_suffix(end) { (part, side) = (p, n); break } }
            // `slot::slotted(a)`: un hijo del `<slot>`, aunque venga de fuera.
            let inside;
            if let Some((slot, given)) = part.split_once("::slotted(") {
                inside = format!("{slot}{} > :slotted({given}", if slot.is_empty() || slot.ends_with([' ', '>', '+', '~']) { "slot" } else { "" });
                part = &inside;
            }
            if part.contains("::") || part.contains(":before") || part.contains(":after") { continue; }
            // `a > ::before` es de cualquier hijo.
            let any = format!("{part}*");
            if side != 0 && (part.is_empty() || part.ends_with([' ', '>', '+', '~'])) { part = &any }
            let Some(selector) = tokens(part) else {
                continue;
            };
            let Some((code, specificity)) = compile(&selector, 0, &mut 2048) else {
                continue;
            };
            let cost = part.len() + 64;
            if cost > *budget || out.len() >= 200_000 {
                return;
            }
            *budget -= cost;
            out.push(Rule {
                aim: { let l = selector.last().map_or("", String::as_str); if l.starts_with(":host") { 1 } else if l.starts_with(":slotted") { 2 } else { 0 } },
                id: 0,
                selector,
                code,
                side,
                declarations: declarations.clone(),
                specificity,
                layer: layer.clone(),
            });
        }
}

/// Las reglas de una hoja, tal como vienen: las ordena `Layers::sort`.
pub(super) fn stylesheet(css: &str, viewport: Viewport, layers: &mut Layers) -> Vec<Rule> {
    let mut out = Vec::new();
    rules(&strip_comments(css), &Place { vp: viewport, layer: "", up: &[] }, 0, &mut out, layers, &mut (32 * 1024 * 1024));
    out
}
#[cfg(test)]
fn sorted(css: &str, viewport: Viewport) -> Vec<Rule> { let mut l = Layers::default(); let mut r = stylesheet(css, viewport, &mut l); l.sort(&mut r); r }

#[cfg(test)]
mod tests {
    use super::*;

    fn node(tag: &str, attrs: &[(&str, &str)]) -> Element {
        Element {
            tag: tag.to_owned(),
            attrs: attrs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            handle: None,
            children: vec![],
        }
    }

    #[test]
    fn selector_path_and_attributes() {
        let html = node("html", &[]);
        let body = node("body", &[("class", "home")]);
        let link = node(
            "a",
            &[
                ("id", "logo"),
                ("class", "icon active"),
                ("href", "/Search?q=1"),
                ("aria-label", "A > B, C"),
                ("lang", "en-US"),
            ],
        );
        let path = [&html, &body, &link];
        for s in [
            ":root .home>a:link:not(.off, #other)",
            r#"body [aria-label="A > B, C"][lang|=en]"#,
            r#"[href^="/search" i][class~=icon][href$="1"][href*="q="]"#,
            "a#logo.active:is(.icon,.off)",
        ] {
            assert!(matches(&path, &tokens(s).unwrap()), "{s}");
        }
        for s in [
            "html>a",
            ":not(body a)",
            ":root",
            "a:hover",
            "[href^='/search' s]",
            "[missing]",
            "[class*= '']",
        ] {
            assert!(!matches(&path, &tokens(s).unwrap()), "{s}");
        }
    }

    #[test]
    fn siblings_and_index() {
        let mut parent = node("div", &[]);
        parent.children = vec![
            Node::el(node("h2", &[])),
            Node::Text(" ".into()),
            Node::el(node("p", &[("class", "uno")])),
            Node::el(node("p", &[("class", "dos md:x")])),
        ];
        let at = |i: usize| match &parent.children[i] { Node::Element(e) => &**e, _ => unreachable!() };
        let hit = |i: usize, s: &str| matches(&[&parent, at(i)], &tokens(s).unwrap());
        assert!(hit(2, "h2 + p") && !hit(3, "h2 + p") && hit(3, "h2 ~ p") && hit(3, "div > .uno + .dos") && !hit(0, "p ~ h2"));
        let sheet = Sheet::new(Part::new(sorted("p{a:1} .dos{b:2} .uno.dos{c:3} .md\\:x{d:4} *{e:5} h2~p:not(.uno){f:6}", (100., 100.))).into(), Default::default(), None);
        let mut got: Vec<String> = sheet.matching(&[&parent, at(3)]).iter().map(|r| r.declarations[0].0.clone()).collect();
        got.sort();
        assert_eq!(got, ["a", "b", "d", "e", "f"]);
    }

    #[test]
    fn positional_pseudos_use_element_indices() {
        let mut parent = node("div", &[]);
        parent.children = vec![
            Node::el(node("i", &[])),
            Node::Text(" ".into()),
            Node::el(node("b", &[])),
        ];
        let Node::Element(b) = &parent.children[2] else {
            unreachable!()
        };
        assert!(matches(
            &[&parent, b],
            &tokens("b:nth-child(2n):first-of-type:last-child").unwrap()
        ));
        assert!(!matches(
            &[&parent, b],
            &tokens("b:nth-child(odd)").unwrap()
        ));
    }

    #[test]
    fn stable_cascade_and_media_queries() {
        let css = r#"@charset "UTF-8"; /* comment */ #main{color:red}
            @media print {p{display:none}}
            @media only screen and (min-width:40em) and (orientation:landscape) {
                @layer foo { p:is(#id,.x), [title='.#,'] {color:green} }
            }
            @media (width < 640px), print { .small {color:yellow} }
            :where(#id){color:black}
            .last {content:"/*literal*/"}"#;
        let wide = sorted(css, (1024., 768.));
        assert_eq!(
            wide.iter().map(|r| r.specificity).collect::<Vec<_>>(),
            vec![(0, 1, 0), (1, 0, 1), (0, 0, 0), (0, 1, 0), (1, 0, 0)],
            "lo de una capa va antes que lo de fuera"
        );
        assert_eq!(wide[0].declarations[0].1, "green");
        assert_eq!(wide[3].declarations[0].1, r#""/*literal*/""#);
        let narrow = sorted(css, (410., 850.));
        assert_eq!(narrow.len(), 4);
        assert_eq!(narrow[1].declarations[0].1, "yellow");
    }

    #[test]
    fn rules_inside_rules_layers_and_support() {
        let css = "@layer base,top;@layer top{p{a:4}}@layer base{#x.y p{a:3} @layer in{p{a:2}}}@property --k{syntax:'*';inherits:false;initial-value:7px}\
            .c,.d{a:1;&:hover{a:9}.e &{a:5}> b{a:6}@media (min-width:9px){a:7}@media (max-width:9px){a:8} i,&.z{a:0}}\
            @supports (display:grid) and (not (-moz-appearance:none)){q{a:1}}@supports (backdrop-filter:blur(1px)) or (animation-timeline:view()){q{a:2}}@container box (min-width:50px){q{a:3}}";
        let list: Vec<String> = sorted(css, (100., 100.)).iter().map(|r| format!("{}={}", r.selector.join(""), r.declarations.iter().map(|d| d.1.as_str()).collect::<Vec<_>>().join(","))).collect();
        let at = |s: &str| list.iter().position(|x| x == s).unwrap_or_else(|| panic!("falta {s} en {list:?}"));
        assert!(at("p=2") < at("#x.yp=3") && at("#x.yp=3") < at("p=4") && at("p=4") < at("q=1"), "{list:?}");
        assert!(at(".c=1") < at(".c=7") && list.contains(&".e.d=5".into()) && list.contains(&".d>b=6".into()) && list.contains(&".ci=0".into()) && list.contains(&".d.z=0".into()));
        assert!(!list.iter().any(|x| x.ends_with("=8") || x == "q=2") && at("q=3") > 0 && at(":root=7px") < at("p=2"));
    }

    #[test]
    fn what_it_has_inside_or_after() {
        let page = super::super::render_with_scripts("<!doctype html><style>i{color:#000}div:has(> b.x) i{color:#f00}div:has(b + u) i{letter-spacing:3px}p:not(:has(b)) i{color:#00f}i:lang(es){font-size:33px}</style><div><b class=x></b><u></u><i>1</i></div><div><p lang=es-ES><i>2</i></p></div>", "https://e.org/", 1., false);
        let list: Vec<_> = page.visuals.iter().filter_map(|v| match &**v { super::super::Visual::Box { tag, style, .. } if tag == "i" => Some((style.color, style.layout.letter, style.size)), _ => None }).collect();
        assert_eq!(list, [(0xffff0000, 3., 16.), (0xff0000ff, 0., 33.)]);
    }
}

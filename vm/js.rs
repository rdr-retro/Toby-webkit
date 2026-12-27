//! Deliberately small inline script interpreter. Parse the entire script before
//! applying mutations, so unsupported control flow cannot run unconditionally.
#[path = "js_syntax.rs"]
mod syntax;
use super::{Element, Node};
use std::collections::HashMap;

#[derive(Clone)]
enum Value {
    Text(String),
    Number(f64),
    Object(usize),
    Undefined,
}

impl Value {
    fn string(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Object(_) => "[object Object]".into(),
            Self::Undefined => "undefined".into(),
            Self::Number(n) => n.to_string(),
        }
    }
}

enum Target {
    Variable(String),
    Property(usize, String),
    Title,
    Element(String, String),
}

struct Parser<'a> {
    rest: &'a str,
    budget: usize,
    depth: usize,
    functions: HashMap<String, (Vec<String>, &'a str)>,
    calls: usize,
    objects: Vec<HashMap<String, Value>>,
}

impl<'a> Parser<'a> {
    fn require(&mut self, token: &str) -> Option<()> {
        self.eat(token).then_some(())
    }

    // Only flat statement blocks are supported. Braces inside strings are data.
    fn block(&mut self) -> Option<&'a str> {
        self.require("{")?;
        let mut quote = None;
        let mut escaped = false;
        for (i, c) in self.rest.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if let Some(q) = quote {
                if c == '\\' {
                    escaped = true;
                }
                if c == q {
                    quote = None;
                }
            } else {
                match c {
                    '\'' | '"' => quote = Some(c),
                    '{' | '`' => return None,
                    '/' if self.rest[i..].starts_with("//") || self.rest[i..].starts_with("/*") => {
                        return None
                    }
                    '}' => {
                        let body = &self.rest[..i];
                        self.rest = &self.rest[i + 1..];
                        return Some(body);
                    }
                    _ => {}
                }
            }
        }
        None
    }

    fn declare(&mut self) -> Option<()> {
        let name = self.word()?;
        self.require("(")?;
        let mut params = vec![];
        if !self.eat(")") {
            loop {
                params.push(self.word()?);
                if self.eat(")") {
                    break;
                }
                self.require(",")?;
            }
        }
        let body = self.block()?;
        self.functions.insert(name, (params, body));
        Some(())
    }

    fn call(&mut self, name: &str, vars: &HashMap<String, Value>) -> Option<Value> {
        if self.depth >= 16 {
            return None;
        }
        self.calls = self.calls.checked_sub(1)?;
        self.depth += 1;
        let (params, body) = self.functions.get(name)?.clone();
        let mut local = vars.clone();
        for (i, key) in params.iter().enumerate() {
            if i > 0 {
                self.require(",")?;
            }
            local.insert(key.clone(), self.expression(vars)?);
        }
        self.require(")")?;
        let tail = self.rest;
        self.rest = body;
        self.require("return")?;
        let result = self.expression(&local)?;
        self.eat(";");
        if !self.rest.trim().is_empty() {
            return None;
        }
        self.rest = tail;
        self.depth -= 1;
        Some(result)
    }

    fn eat(&mut self, token: &str) -> bool {
        self.rest = self.rest.trim_start();
        if let Some(tail) = self.rest.strip_prefix(token) {
            self.rest = tail;
            true
        } else {
            false
        }
    }

    fn word(&mut self) -> Option<String> {
        let s = self.rest.trim_start();
        let n = s
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '$'))
            .unwrap_or(s.len());
        if n == 0 {
            return None;
        }
        self.rest = &s[n..];
        Some(s[..n].into())
    }

    fn literal(&mut self, vars: &HashMap<String, Value>) -> Option<Value> {
        if self.depth >= 16 || self.objects.len() >= 1024 {
            return None;
        }
        self.depth += 1;
        let mut fields = HashMap::new();
        while !self.eat("}") {
            let name = if self.rest.starts_with(['\'', '"']) {
                self.atom(vars)?.string()
            } else {
                self.word()?
            };
            self.require(":")?;
            fields.insert(name, self.expression(vars)?);
            if self.eat("}") {
                break;
            }
            self.require(",")?;
        }
        self.depth -= 1;
        let index = self.objects.len();
        self.objects.push(fields);
        Some(Value::Object(index))
    }

    fn atom(&mut self, vars: &HashMap<String, Value>) -> Option<Value> {
        self.rest = self.rest.trim_start();
        if self.eat("(") {
            if self.depth >= 24 {
                return None;
            }
            self.depth += 1;
            let v = self.expression(vars)?;
            self.depth -= 1;
            return self.eat(")").then_some(v);
        }
        if self.eat("{") {
            return self.literal(vars);
        }
        let first = self.rest.chars().next()?;
        if first.is_ascii_digit() || matches!(first, '-' | '.') {
            let start = usize::from(first == '-');
            let n = start
                + self.rest[start..]
                    .find(|c: char| !c.is_ascii_digit() && c != '.')
                    .unwrap_or(self.rest.len() - start);
            let number = self.rest[..n].parse().ok()?;
            self.rest = &self.rest[n..];
            return Some(Value::Number(number));
        }
        if matches!(first, '\'' | '"') {
            let mut chars = self.rest[1..].chars();
            let mut s = String::new();
            while let Some(c) = chars.next() {
                match c {
                    c if c == first => {
                        self.rest = chars.as_str();
                        return Some(Value::Text(s));
                    }
                    '\\' => s.push(match chars.next()? {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        c @ ('\'' | '"' | '\\') => c,
                        _ => return None,
                    }),
                    '\n' | '\r' => return None,
                    _ => s.push(c),
                }
            }
            return None;
        }
        let name = self.word()?;
        if self.eat("(") {
            return self.call(&name, vars);
        }
        let mut value = vars.get(&name)?.clone();
        while self.eat(".") {
            let Value::Object(id) = value else {
                return None;
            };
            let key = self.word()?;
            value = self.objects[id]
                .get(&key)
                .cloned()
                .unwrap_or(Value::Undefined);
        }
        Some(value)
    }

    fn product(&mut self, vars: &HashMap<String, Value>) -> Option<Value> {
        let mut v = self.atom(vars)?;
        loop {
            let op = if self.eat("*") {
                '*'
            } else if self.eat("/") {
                '/'
            } else if self.eat("%") {
                '%'
            } else {
                break;
            };
            let (Value::Number(a), Value::Number(b)) = (v, self.atom(vars)?) else {
                return None;
            };
            v = Value::Number(match op {
                '*' => a * b,
                '/' => a / b,
                _ => a % b,
            });
        }
        Some(v)
    }

    fn expression(&mut self, vars: &HashMap<String, Value>) -> Option<Value> {
        let mut value = self.product(vars)?;
        loop {
            let minus = self.eat("-");
            if !minus && !self.eat("+") {
                break;
            }
            let rhs = self.product(vars)?;
            if minus {
                let (Value::Number(a), Value::Number(b)) = (value, rhs) else {
                    return None;
                };
                value = Value::Number(a - b);
                continue;
            }
            value = match (value, rhs) {
                (Value::Number(a), Value::Number(b)) => Value::Number(a + b),
                (a, b) => {
                    let mut s = a.string();
                    s.push_str(&b.string());
                    self.budget = self.budget.checked_sub(s.len())?;
                    Value::Text(s)
                }
            }
        }
        while self.eat("||") {
            let fallback = self.product(vars)?;
            let empty = match &value {
                Value::Undefined => true,
                Value::Number(n) => *n == 0. || n.is_nan(),
                Value::Text(s) => s.is_empty(),
                Value::Object(_) => false,
            };
            if empty {
                value = fallback;
            }
        }
        self.budget = self.budget.checked_sub(value.clone().string().len())?;
        Some(value)
    }

    fn target(&mut self, vars: &HashMap<String, Value>) -> Option<Target> {
        let first = self.word()?;
        if matches!(first.as_str(), "let" | "const" | "var") {
            return Some(Target::Variable(self.word()?));
        }
        if let Some(value) = vars.get(&first) {
            if !self.eat(".") {
                return Some(Target::Variable(first));
            }
            let Value::Object(mut id) = *value else {
                return None;
            };
            loop {
                let key = self.word()?;
                if id == 0 && key == "document" {
                    self.require(".")?;
                    break;
                }
                if !self.eat(".") {
                    return Some(Target::Property(id, key));
                }
                let Value::Object(next) = self.objects[id].get(&key)? else {
                    return None;
                };
                id = *next;
            }
        } else if first != "document" || !self.eat(".") {
            return None;
        }
        match self.word()?.as_str() {
            "title" => Some(Target::Title),
            method @ ("getElementById" | "querySelector") if self.eat("(") => {
                let mut id = self.expression(vars)?.string();
                if method == "querySelector" {
                    id = id.strip_prefix('#')?.to_owned();
                    if !id
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
                    {
                        return None;
                    }
                }
                if !self.eat(")") || !self.eat(".") {
                    return None;
                }
                let mut prop = self.word()?;
                if prop == "style" && self.eat(".") {
                    prop = match self.word()?.as_str() {
                        "color" => "color".into(),
                        "display" => "display".into(),
                        "fontWeight" => "font-weight".into(),
                        _ => return None,
                    };
                } else if !matches!(prop.as_str(), "textContent" | "innerText" | "className") {
                    return None;
                }
                Some(Target::Element(id, prop))
            }
            _ => None,
        }
    }

    fn program(&mut self) -> Option<Vec<(Target, String)>> {
        let mut vars = HashMap::from([("window".into(), Value::Object(0))]);
        let mut writes = Vec::new();
        let mut listeners = Vec::new();
        let mut constants = std::collections::HashSet::new();
        while !self.rest.trim().is_empty() {
            if self.eat("//") {
                self.rest = self.rest.split_once('\n').map_or("", |(_, tail)| tail);
                continue;
            }
            if self.eat(";") {
                continue;
            }
            if self.eat("/*") {
                self.rest = self.rest.split_once("*/")?.1;
                continue;
            }
            if self.rest.starts_with("function ") {
                self.require("function")?;
                self.declare()?;
                continue;
            }
            if self.eat("document.addEventListener") {
                self.require("(")?;
                if self.atom(&vars)?.string() != "DOMContentLoaded" {
                    return None;
                }
                self.require(",")?;
                let classic = self.eat("function");
                self.require("(")?;
                self.require(")")?;
                if !classic {
                    self.require("=>")?;
                }
                listeners.push(self.block()?);
                self.require(")")?;
                self.eat(";");
                continue;
            }
            let is_const = self
                .rest
                .strip_prefix("const")
                .is_some_and(|s| s.starts_with(char::is_whitespace));
            let target = self.target(&vars)?;
            if !self.eat("=") {
                return None;
            }
            let value = self.expression(&vars)?;
            if !self.eat(";") && !self.rest.is_empty() {
                return None;
            }
            match target {
                Target::Variable(name) => {
                    if name == "window" || constants.contains(&name) {
                        return None;
                    }
                    if is_const {
                        constants.insert(name.clone());
                    }
                    vars.insert(name, value);
                }
                Target::Property(id, key) => {
                    self.objects[id].insert(key, value);
                }
                _ => writes.push((target, value.string())),
            }
            if writes.len() > 128 {
                return None;
            }
        }
        // Resolve deferred expressions after top-level assignments.
        for body in listeners {
            self.rest = body;
            while !self.rest.trim().is_empty() {
                let target = self.target(&vars)?;
                if matches!(target, Target::Variable(_) | Target::Property(..))
                    || writes.len() >= 128
                {
                    return None;
                }
                self.require("=")?;
                let value = self.expression(&vars)?;
                if !self.eat(";") && !self.rest.is_empty() {
                    return None;
                }
                writes.push((target, value.string()));
            }
        }
        Some(writes)
    }
}

fn collect(node: &Node, scripts: &mut Vec<(usize, String)>, budget: &mut usize, total: &mut usize) {
    let Node::Element(el) = node else { return };
    if matches!(el.tag.as_str(), "template" | "noscript") {
        return;
    }
    if el.tag == "script"
        && el.attr("src").is_none()
        && matches!(
            el.attr("type")
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "" | "text/javascript" | "application/javascript"
        )
    {
        if let [Node::Text(src)] = &el.children[..] {
            *total += 1;
            if scripts.len() < 32 && src.len() <= 131072 && src.len() <= *budget {
                *budget -= src.len();
                scripts.push((*total, src.clone()));
            }
        }
    }
    for child in &el.children {
        collect(child, scripts, budget, total);
    }
}

fn find<'a>(node: &'a mut Node, id: &str) -> Option<&'a mut Element> {
    let Node::Element(el) = node else { return None };
    if el.attr("id") == Some(id) {
        return Some(el);
    }
    el.children.iter_mut().find_map(|child| find(child, id))
}

pub(super) fn run(root: &mut Node, title: &mut String, log: &mut Vec<String>) -> (usize, usize) {
    let mut scripts = Vec::new();
    let (mut parsed, mut total, mut budget) = (0, 0, 524288);
    collect(root, &mut scripts, &mut budget, &mut total);
    let mut remaining = 128;
    let mut objects = vec![HashMap::new()];
    for (number, src) in scripts {
        if let Err(at) = syntax::parse(&src) {
            log.push(format!("#{number} syntax at byte {at}"));
            continue;
        }
        let mut parser = Parser {
            rest: &src,
            budget: 65536,
            depth: 0,
            functions: HashMap::new(),
            calls: 128,
            objects: objects.clone(),
        };
        let Some(writes) = parser.program() else {
            log.push(format!(
                "#{number} unsupported at byte {}",
                src.len() - parser.rest.len()
            ));
            continue;
        };
        if writes.len() > remaining {
            break;
        }
        objects = parser.objects;
        let mut complete = true;
        for (target, value) in writes {
            remaining -= 1;
            match target {
                Target::Title => *title = value,
                Target::Element(id, prop) => {
                    let Some(el) = find(root, &id) else {
                        complete = false;
                        break;
                    };
                    match prop.as_str() {
                        "textContent" | "innerText" => el.children = vec![Node::Text(value)],
                        "className" => {
                            el.attrs.retain(|(k, _)| !k.eq_ignore_ascii_case("class"));
                            el.attrs.push(("class".into(), value));
                        }
                        _ if !value.contains(';') => {
                            let style =
                                format!("{};{}:{}", el.attr("style").unwrap_or(""), prop, value);
                            el.attrs.retain(|(k, _)| !k.eq_ignore_ascii_case("style"));
                            el.attrs.push(("style".into(), style));
                        }
                        _ => {}
                    }
                }
                Target::Variable(_) | Target::Property(..) => unreachable!(),
            }
        }
        if complete {
            parsed += 1;
            log.push(format!("#{number} completed"));
        } else {
            log.push(format!("#{number} missing DOM target"));
        }
    }
    (parsed, total)
}

#[test]
fn arithmetic_and_selector() {
    let html = r#"<b id="total"></b><script>
    /* subtotal */ let n = 3 + 2 * 4; n = (n - 1) / 2;
    window.document.querySelector('#total').innerText = 'Total ' + n;
    document.title = 'IVA ' + (n * 0.2);</script>"#;
    let page = super::render_with_scripts(html, "", 1., true);
    assert_eq!(page.text, "Total 5");
    assert_eq!(page.title, "IVA 1");
    let html = "<script>const a = 1; a = 2; document.title = a;</script>";
    assert!(super::render_with_scripts(html, "", 1., true)
        .title
        .is_empty());
}

#[test]
fn deferred_functions_and_budget() {
    let html = r#"<p id=x>old</p><script>
    function sum(x,y) {return x+y;}
    function twice(x) {return sum(x,x);}
    let n=1;
    document.addEventListener('DOMContentLoaded', () => {
        document.querySelector('#x').textContent = 'Value } ' + twice(n);
    });
    document.addEventListener("DOMContentLoaded", function(){document.title='ready';});
    n=21;
    </script>"#;
    let page = super::render_with_scripts(html, "", 1., true);
    assert_eq!(page.title, "ready");
    assert_eq!(page.text, "Value } 42");
    let recursive = "<script>function f(x){return f(x);} document.title=f(2);</script>";
    assert!(super::render_with_scripts(recursive, "", 1., true)
        .title
        .is_empty());
}

#[test]
fn script_budget_counts_skipped_programs() {
    let source = format!(
        "<script>/*{}*/document.title='large';</script>",
        "a".repeat(90000)
    );
    let page = super::render_with_scripts(&source.repeat(7), "", 1., true);
    assert_eq!(page.title, "large");
    assert_eq!(page.scripts, (5, 7));
}

#[test]
fn shared_window_and_objects() {
    let source = r#"<script>
      window.app=window.app||{};
      window.app.settings=window.app.settings||{count:4};
      const alias=window.app.settings;
      alias.count=alias.count+1;
    </script><script>window.app.settings.count=99; if(true){}</script>
    <script>document.title='Items '+window.app.settings.count;</script>"#;
    let page = super::render_with_scripts(source, "", 1., true);
    assert_eq!(page.title, "Items 5");
    assert_eq!(page.scripts, (2, 3));
}

#[test]
fn execution_requires_a_valid_dom_target() {
    let html="<script>document.getElementById('missing').textContent='x';</script><script>document.title='continued'</script>";
    let p = super::render_with_scripts(html, "", 1., true);
    assert_eq!(p.scripts, (1, 2));
    assert_eq!(p.title, "continued");
    assert!(p.script_log[0].contains("missing DOM"));
}

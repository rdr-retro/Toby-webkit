//! Deliberately small inline script interpreter. Parse the entire script before
//! applying mutations, so unsupported control flow cannot run unconditionally.
use super::{Element, Node};
use std::collections::HashMap;

#[derive(Clone)]
enum Value {
    Text(String),
    Number(f64),
}

impl Value {
    fn string(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Number(n) => n.to_string(),
        }
    }
}

enum Target {
    Variable(String),
    Title,
    Element(String, String),
}

struct Parser<'a> {
    rest: &'a str,
    budget: usize,
}

impl Parser<'_> {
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

    fn atom(&mut self, vars: &HashMap<String, Value>) -> Option<Value> {
        self.rest = self.rest.trim_start();
        let first = self.rest.chars().next()?;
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
        if first.is_ascii_digit() {
            Some(Value::Number(name.parse().ok()?))
        } else {
            vars.get(&name).cloned()
        }
    }

    fn expression(&mut self, vars: &HashMap<String, Value>) -> Option<Value> {
        let mut value = self.atom(vars)?;
        while self.eat("+") {
            let rhs = self.atom(vars)?;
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
        self.budget = self.budget.checked_sub(value.clone().string().len())?;
        Some(value)
    }

    fn target(&mut self, vars: &HashMap<String, Value>) -> Option<Target> {
        let first = self.word()?;
        if matches!(first.as_str(), "let" | "const" | "var") {
            return Some(Target::Variable(self.word()?));
        }
        if first != "document" || !self.eat(".") {
            return None;
        }
        match self.word()?.as_str() {
            "title" => Some(Target::Title),
            "getElementById" if self.eat("(") => {
                let id = self.expression(vars)?.string();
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
        let mut vars = HashMap::new();
        let mut writes = Vec::new();
        while !self.rest.trim().is_empty() {
            if self.eat("//") {
                self.rest = self.rest.split_once('\n').map_or("", |(_, tail)| tail);
                continue;
            }
            if self.eat(";") {
                continue;
            }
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
                    vars.insert(name, value);
                }
                _ => writes.push((target, value.string())),
            }
            if writes.len() > 128 {
                return None;
            }
        }
        Some(writes)
    }
}

fn collect(node: &Node, scripts: &mut Vec<String>) {
    let Node::Element(el) = node else { return };
    if matches!(el.tag.as_str(), "template" | "noscript") {
        return;
    }
    if el.tag == "script"
        && el.attr("src").is_none()
        && scripts.len() < 32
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
            if src.len() <= 32768 {
                scripts.push(src.clone());
            }
        }
    }
    for child in &el.children {
        collect(child, scripts);
    }
}

fn find<'a>(node: &'a mut Node, id: &str) -> Option<&'a mut Element> {
    let Node::Element(el) = node else { return None };
    if el.attr("id") == Some(id) {
        return Some(el);
    }
    el.children.iter_mut().find_map(|child| find(child, id))
}

pub(super) fn run(root: &mut Node, title: &mut String) {
    let mut scripts = Vec::new();
    collect(root, &mut scripts);
    let mut remaining = 128;
    for src in scripts {
        let mut parser = Parser {
            rest: &src,
            budget: 65536,
        };
        let Some(writes) = parser.program() else {
            continue;
        };
        for (target, value) in writes {
            if remaining == 0 {
                return;
            }
            remaining -= 1;
            match target {
                Target::Title => *title = value,
                Target::Element(id, prop) => {
                    let Some(el) = find(root, &id) else { break };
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
                Target::Variable(_) => unreachable!(),
            }
        }
    }
}

//! Lee un programa. A la vez apunta qué nombres declara y usa cada bloque, para
//! saber al cerrarlo cuáles necesita una función de dentro.
use super::ast::*;
use super::lex::{Bad, Lexer, Tok, P};
use super::value::{k, Key, Names, QuickMap, Str};
use std::rc::Rc;

type Res<T> = Result<T, Bad>;

#[path = "module.rs"]
mod module;
pub use module::{module, Module};

macro_rules! words { ($($w:ident $t:literal)*) => {
    #[derive(Clone, Copy)]
    struct Words { $($w: Key),* }
    impl Words { fn new(n: &mut Names) -> Self { Words { $($w: n.of($t)),* } } }
} }
words! { var "var" let_ "let" const_ "const" function "function" class "class" extends "extends" return_ "return" if_ "if" else_ "else" for_ "for" while_ "while" do_ "do" break_ "break" continue_ "continue"
    throw "throw" try_ "try" catch "catch" finally "finally" switch "switch" case "case" default "default" new "new" delete "delete" typeof_ "typeof" void "void" in_ "in" instanceof "instanceof" this "this" super_ "super"
    null "null" true_ "true" false_ "false" async_ "async" await_ "await" yield_ "yield" of "of" get "get" set "set" static_ "static" with "with" debugger "debugger" import "import" export "export" enum_ "enum" target "target" meta "meta" constructor "constructor" proto "__proto__" as_ "as" from "from" arguments "arguments" }

#[derive(Default)]
struct Sc { func: bool, arrow: bool, decls: Vec<Decl>, by: QuickMap<Key, usize>, refs: Vec<(Key, bool)>, eval: bool, args: bool, grows: bool }

pub struct Parser<'a> {
    lx: Lexer<'a>,
    names: &'a mut Names,
    w: Words,
    t: Tok,
    /// Principio de la palabra actual y final de la anterior.
    pos: usize,
    end: usize,
    nl: bool,
    scopes: Vec<Sc>,
    in_async: bool,
    in_gen: bool,
    strict: bool,
    no_in: bool,
    depth: u32,
    /// Constructor de una clase con `extends`: ahí `this` empieza sin valor.
    pub derived: bool,
    /// Solo al leer un módulo: lo que hay que cambiar en su texto.
    notes: Option<Box<module::Notes>>,
    target: bool,
}

pub struct Program { pub body: Vec<Stmt>, pub scope: Scope, pub strict: bool, /** Usa `new.target` fuera de sus funciones. */ pub target: bool }

pub fn program(src: &str, names: &mut Names, strict: bool) -> Res<Program> {
    let mut p = Parser::new(src, names)?;
    p.strict = strict;
    p.scopes.push(Sc { func: true, arrow: true, ..Sc::default() });
    p.directives();
    let mut body = vec![];
    while p.t != Tok::End { body.push(p.stmt()?) }
    let (strict, target) = (p.strict, p.target);
    Ok(Program { body, scope: p.close(None).0, strict, target })
}

/// `new Function(a, b, cuerpo)`.
pub fn function(params: &str, body: &str, prefix: &str, names: &mut Names) -> Res<(String, Rc<Func>)> {
    let src = format!("({prefix} anonymous({params}\n) {{\n{body}\n}})");
    // El cuerpo tiene que ser correcto por sí mismo, sin cerrar la llave de fuera.
    let func = {
        let mut p = Parser::new(&src, names)?;
        p.scopes.push(Sc { func: true, arrow: true, ..Sc::default() });
        let e = p.expr()?;
        if p.t != Tok::End { return p.bad() }
        match e { Expr::Paren(e) => match *e { Expr::Fn(f) => f, _ => return p.bad() }, _ => return p.bad() }
    };
    Ok((src, func))
}

const DEEPEST: u32 = 1500;

impl<'a> Parser<'a> {
    fn new(src: &'a str, names: &'a mut Names) -> Res<Self> {
        let w = Words::new(names);
        let mut p = Parser { lx: Lexer::new(src), names, w, t: Tok::End, pos: 0, end: 0, nl: false, scopes: vec![], in_async: false, in_gen: false, strict: false, no_in: false, depth: 0, derived: false, notes: None, target: false };
        p.next()?;
        Ok(p)
    }

    // --- Palabras -------------------------------------------------------

    fn next(&mut self) -> Res<Tok> {
        self.end = self.lx.at;
        self.nl = self.lx.space()?;
        self.pos = self.lx.at;
        let t = self.lx.token(self.names, false)?;
        Ok(std::mem::replace(&mut self.t, t))
    }
    fn peek(&mut self) -> Res<(Tok, bool)> {
        let at = self.lx.at;
        let nl = self.lx.space()?;
        let t = self.lx.token(self.names, false);
        self.lx.at = at;
        Ok((t?, nl))
    }
    fn is(&self, p: P) -> bool { self.t == Tok::Punct(p) }
    fn eat(&mut self, p: P) -> Res<bool> { if self.is(p) { self.next()?; Ok(true) } else { Ok(false) } }
    fn need(&mut self, p: P) -> Res<()> { if self.eat(p)? { Ok(()) } else { self.bad() } }
    fn kw(&self, w: Key) -> bool { self.t == Tok::Word(w, false) }
    fn eat_kw(&mut self, w: Key) -> Res<bool> { if self.kw(w) { self.next()?; Ok(true) } else { Ok(false) } }
    fn bad<T>(&self) -> Res<T> {
        let what = match &self.t { Tok::End => "Unexpected end of input".into(), Tok::Punct(p) => format!("Unexpected token '{}'", p.text()), Tok::Word(k, _) => if self.reserved(*k) { format!("Unexpected token '{}'", self.names.text(*k)) } else { format!("Unexpected identifier '{}'", self.names.text(*k)) }, Tok::Num(_) | Tok::Big(_) => "Unexpected number".into(), Tok::Str(..) => "Unexpected string".into(), _ => "Invalid or unexpected token".into() };
        Err((self.pos as u32, what))
    }
    fn fail<T>(&self, m: &str) -> Res<T> { Err((self.pos as u32, m.into())) }
    /// Fin de sentencia: punto y coma, llave, final o salto de línea.
    fn semi(&mut self) -> Res<()> { if self.eat(P::Semi)? || self.is(P::RBrace) || self.t == Tok::End || self.nl { Ok(()) } else { self.bad() } }
    fn reserved(&self, k: Key) -> bool {
        let w = self.w;
        [w.var, w.const_, w.function, w.class, w.extends, w.return_, w.if_, w.else_, w.for_, w.while_, w.do_, w.break_, w.continue_, w.throw, w.try_, w.catch, w.finally, w.switch, w.case, w.default, w.new, w.delete, w.typeof_, w.void, w.in_, w.instanceof, w.this, w.super_, w.null, w.true_, w.false_, w.with, w.debugger, w.import, w.export, w.enum_].contains(&k)
            || k == w.await_ && self.in_async || k == w.yield_ && (self.in_gen || self.strict) || self.strict && (k == w.let_ || k == w.static_)
    }
    fn ident(&mut self) -> Res<Key> {
        match self.t { Tok::Word(k, _) if !self.reserved(k) => { self.next()?; Ok(k) } _ => self.bad() }
    }

    // --- Nombres --------------------------------------------------------

    fn open(&mut self, func: bool, arrow: bool) { self.scopes.push(Sc { func, arrow, ..Sc::default() }) }
    /// Aquí se llama a `eval`: ve todos los nombres y, si no es código estricto,
    /// lo que declare con `var` se queda en la función que lo llama.
    fn has_eval(&mut self) {
        if let Some(s) = self.scopes.last_mut() { s.eval = true }
        if !self.strict { if let Some(s) = self.scopes.iter_mut().rev().find(|s| s.func) { s.grows = true } }
    }
    fn uses(&mut self, k: Key) { if let Some(s) = self.scopes.last_mut() { s.refs.push((k, false)) } }
    fn put(s: &mut Sc, name: Key, how: How) {
        if let Some(i) = s.by.get(&name) { if matches!(how, How::Fn) && s.decls[*i].how == How::Var { s.decls[*i].how = How::Fn } return }
        s.by.insert(name, s.decls.len());
        s.decls.push(Decl { name, how, caught: false });
    }
    fn declare(&mut self, name: Key, how: How) -> Res<()> {
        let top = self.scopes.len() - 1;
        if how == How::Var {
            for i in (0..=top).rev() {
                let s = &mut self.scopes[i];
                if s.func { Self::put(s, name, how); break }
                if s.by.get(&name).is_some_and(|d| matches!(s.decls[*d].how, How::Let | How::Const | How::Class)) { return self.twice(name) }
            }
            return Ok(());
        }
        let s = &self.scopes[top];
        if let Some(d) = s.by.get(&name) {
            let old = s.decls[*d].how;
            let hard = |h| matches!(h, How::Let | How::Const | How::Class);
            if (hard(how) || hard(old)) && old != How::Hidden { return self.twice(name) }
        }
        Self::put(&mut self.scopes[top], name, how);
        Ok(())
    }
    fn twice<T>(&self, name: Key) -> Res<T> { self.fail(&format!("Identifier '{}' has already been declared", self.names.text(name))) }

    /// Cierra un bloque: reparte sus usos entre lo suyo y lo de fuera.
    fn close(&mut self, own: Option<Key>) -> (Scope, bool, bool) {
        let mut s = self.scopes.pop().unwrap_or_default();
        let mut named = false;
        let mut seen: QuickMap<Key, bool> = Default::default();
        for (k, c) in &s.refs { *seen.entry(*k).or_default() |= *c }
        if s.func && !s.arrow {
            if s.eval { s.args = true }
            if (seen.contains_key(&k::arguments) || s.eval) && !s.by.contains_key(&k::arguments) { s.args = true; Self::put(&mut s, k::arguments, How::Hidden) }
        }
        if let Some(n) = own { if (seen.contains_key(&n) || s.eval) && !s.by.contains_key(&n) { named = true; Self::put(&mut s, n, How::Hidden) } }
        let up = self.scopes.last_mut();
        let mut rest = vec![];
        for (k, crossed) in seen {
            if let Some(i) = s.by.get(&k) { s.decls[*i].caught |= crossed } else { rest.push((k, crossed || s.func)) }
        }
        if s.eval { for d in &mut s.decls { d.caught = true } }
        if let Some(up) = up { up.refs.extend(rest); up.eval |= s.eval }
        (Scope { decls: s.decls, eval: s.eval, grows: s.grows }, s.args, named)
    }

    // --- Sentencias -----------------------------------------------------

    fn directives(&mut self) {
        // Solo se mira: el texto se lee después como cualquier sentencia.
        let (at, t, pos, end, nl) = (self.lx.at, self.t.clone(), self.pos, self.end, self.nl);
        while let Tok::Str(s, false) = &self.t {
            if s.is("use strict") { self.strict = true }
            if self.next().is_err() || self.eat(P::Semi).is_err() { break }
        }
        (self.lx.at, self.t, self.pos, self.end, self.nl) = (at, t, pos, end, nl);
    }
    fn deeper(&mut self) -> Res<()> { self.depth += 1; if self.depth > DEEPEST { self.fail("Maximum call stack size exceeded") } else { Ok(()) } }

    fn stmt(&mut self) -> Res<Stmt> {
        self.deeper()?;
        let r = self.stmt_in();
        self.depth -= 1;
        r
    }
    fn stmt_in(&mut self) -> Res<Stmt> {
        let word = match &self.t {
            Tok::Punct(P::LBrace) => { self.open(false, false); let b = self.block()?; return Ok(Stmt::Block(b, self.close(None).0)) }
            Tok::Punct(P::Semi) => { self.next()?; return Ok(Stmt::Empty) }
            Tok::Word(k, false) => *k,
            _ => { let e = self.expr()?; self.semi()?; return Ok(Stmt::Expr(e)) }
        };
        let w = self.w;
        if word == w.var || word == w.const_ || word == w.let_ && self.let_next()? {
            let how = if word == w.var { How::Var } else if word == w.const_ { How::Const } else { How::Let };
            self.next()?;
            let d = self.decls(how)?;
            self.semi()?;
            return Ok(d);
        }
        if word == w.function { return self.fn_stmt(false) }
        if word == w.async_ { if let (Tok::Word(k, false), false) = self.peek()? { if k == self.w.function { return self.fn_stmt(true) } } }
        let w = self.w;
        if word == w.class {
            let from = self.pos;
            self.next()?;
            let name = self.ident()?;
            self.declare(name, How::Class)?;
            return Ok(Stmt::Class(name, Box::new(self.class(Some(name), from)?)));
        }
        if word == w.return_ {
            self.next()?;
            let e = if self.is(P::Semi) || self.is(P::RBrace) || self.t == Tok::End || self.nl { None } else { Some(self.expr()?) };
            self.semi()?;
            return Ok(Stmt::Return(e));
        }
        if word == w.if_ {
            self.next()?;
            let test = self.paren()?;
            let yes = self.inner()?;
            let no = if self.eat_kw(self.w.else_)? { Some(Box::new(self.inner()?)) } else { None };
            return Ok(Stmt::If(test, Box::new(yes), no));
        }
        if word == w.for_ { return self.for_stmt() }
        if word == w.while_ { self.next()?; let test = self.paren()?; return Ok(Stmt::While(test, Box::new(self.inner()?))) }
        if word == w.do_ {
            self.next()?;
            let body = self.inner()?;
            if !self.eat_kw(self.w.while_)? { return self.bad() }
            let test = self.paren()?;
            self.eat(P::Semi)?;
            return Ok(Stmt::Do(Box::new(body), test));
        }
        if word == w.break_ || word == w.continue_ {
            let go = word == w.continue_;
            self.next()?;
            let label = match self.t { Tok::Word(k, _) if !self.nl && !self.reserved(k) => { self.next()?; Some(k) } _ => None };
            self.semi()?;
            return Ok(if go { Stmt::Continue(label) } else { Stmt::Break(label) });
        }
        if word == w.throw {
            let at = self.pos as u32;
            self.next()?;
            if self.nl { return self.fail("Illegal newline after throw") }
            let e = self.expr()?;
            self.semi()?;
            return Ok(Stmt::Throw(e, at));
        }
        if word == w.try_ {
            self.next()?;
            let body = self.braces()?;
            let mut catch = None;
            if self.eat_kw(self.w.catch)? {
                self.open(false, false);
                let to = if self.eat(P::LParen)? { let how = if matches!(self.t, Tok::Word(..)) { How::Catch } else { How::Let }; let p = self.binding(how)?; self.need(P::RParen)?; Some(p) } else { None };
                let b = self.braces()?;
                catch = Some((to, Box::new(b), self.close(None).0));
            }
            let last = if self.eat_kw(self.w.finally)? { Some(Box::new(self.braces()?)) } else { None };
            if catch.is_none() && last.is_none() { return self.fail("Missing catch or finally after try") }
            return Ok(Stmt::Try(Box::new(body), catch, last));
        }
        if word == w.switch {
            self.next()?;
            let on = self.paren()?;
            self.need(P::LBrace)?;
            self.open(false, false);
            let mut cases = vec![];
            while !self.eat(P::RBrace)? {
                let test = if self.eat_kw(self.w.default)? { None } else if self.eat_kw(self.w.case)? { Some(self.expr()?) } else { return self.bad() };
                self.need(P::Colon)?;
                let mut body = vec![];
                while !self.is(P::RBrace) && !self.kw(self.w.case) && !self.kw(self.w.default) { body.push(self.stmt()?) }
                cases.push((test, body));
            }
            return Ok(Stmt::Switch(on, cases, self.close(None).0));
        }
        if word == w.with && !self.strict {
            self.next()?;
            let obj = self.paren()?;
            self.open(false, false);
            self.declare(k::with_, How::Hidden)?;
            let body = self.inner()?;
            let mut s = self.close(None).0;
            s.decls[0].caught = true;
            return Ok(Stmt::With(obj, Box::new(body), s));
        }
        if word == w.debugger { self.next()?; self.semi()?; return Ok(Stmt::Empty) }
        if word == w.import && !matches!(self.peek()?.0, Tok::Punct(P::LParen | P::Dot)) || word == self.w.export { return self.fail("Cannot use import statement outside a module") }
        if !self.reserved(word) && matches!(self.peek()?.0, Tok::Punct(P::Colon)) {
            self.next()?;
            self.next()?;
            return Ok(Stmt::Label(word, Box::new(self.inner()?)));
        }
        let e = self.expr()?;
        self.semi()?;
        Ok(Stmt::Expr(e))
    }
    /// Cuerpo de un `if` o un bucle: `if (a) function f(){}` tiene su bloque.
    fn inner(&mut self) -> Res<Stmt> {
        if self.kw(self.w.function) {
            self.open(false, false);
            let s = self.stmt()?;
            return Ok(Stmt::Block(vec![s], self.close(None).0));
        }
        self.stmt()
    }
    fn let_next(&mut self) -> Res<bool> { Ok(match self.peek()?.0 { Tok::Word(k, _) => k != self.w.in_ && k != self.w.instanceof && k != self.w.of || self.strict, Tok::Punct(P::LBracket | P::LBrace) => true, _ => false }) }
    fn paren(&mut self) -> Res<Expr> { self.need(P::LParen)?; let e = self.expr()?; self.need(P::RParen)?; Ok(e) }
    fn block(&mut self) -> Res<Vec<Stmt>> {
        self.need(P::LBrace)?;
        let mut out = vec![];
        while !self.is(P::RBrace) { if self.t == Tok::End { return self.bad() } out.push(self.stmt()?) }
        self.next()?;
        Ok(out)
    }
    fn braces(&mut self) -> Res<Stmt> { self.open(false, false); let b = self.block()?; Ok(Stmt::Block(b, self.close(None).0)) }

    fn decls(&mut self, how: How) -> Res<Stmt> {
        let mut out = vec![];
        loop {
            let to = self.binding(how)?;
            let v = if self.eat(P::Eq)? { let mut e = self.assign()?; if let Pat::To(Expr::Name(n, _)) = &to { self.named(&mut e, *n) } Some(e) } else { None };
            if v.is_none() && !self.no_in && (how == How::Const || !matches!(to, Pat::To(_))) { return self.fail("Missing initializer in const declaration") }
            out.push((to, v));
            if !self.eat(P::Comma)? { break }
        }
        Ok(Stmt::Decl(how, out))
    }
    /// `x = function(){}` da nombre a la función.
    fn named(&mut self, e: &mut Expr, n: Key) {
        match e {
            Expr::Fn(f) if f.name == k::empty => if let Some(f) = Rc::get_mut(f) { f.name = n },
            Expr::Class(c) if c.name.is_none() => c.name = Some(n),
            Expr::Paren(e) => self.named(e, n),
            _ => {}
        }
    }
    fn binding(&mut self, how: How) -> Res<Pat> {
        match self.t {
            Tok::Punct(P::LBracket) => {
                self.next()?;
                let (mut items, mut rest) = (vec![], None);
                while !self.is(P::RBracket) {
                    if self.eat(P::Comma)? { items.push(None); continue }
                    if self.eat(P::Dots)? { rest = Some(Box::new(self.binding(how)?)); break }
                    items.push(Some(self.binding_default(how)?));
                    if !self.is(P::RBracket) { self.need(P::Comma)? }
                }
                self.need(P::RBracket)?;
                Ok(Pat::Array(items, rest))
            }
            Tok::Punct(P::LBrace) => {
                self.next()?;
                let (mut items, mut rest) = (vec![], None);
                while !self.is(P::RBrace) {
                    if self.eat(P::Dots)? { rest = Some(Box::new(self.binding(how)?)); break }
                    let short = match self.t { Tok::Word(k, _) if !self.reserved(k) => Some(k), _ => None };
                    let at = self.pos as u32;
                    let key = self.prop_name()?;
                    if self.eat(P::Colon)? {
                        let (p, d) = self.binding_default(how)?;
                        items.push((key, p, d));
                    } else {
                        let Some(n) = short else { return self.bad() };
                        self.declare(n, how)?;
                        let d = self.default_of(n)?;
                        items.push((key, Pat::To(Expr::Name(n, at)), d));
                    }
                    if !self.is(P::RBrace) { self.need(P::Comma)? }
                }
                self.need(P::RBrace)?;
                Ok(Pat::Object(items, rest))
            }
            _ => {
                let at = self.pos as u32;
                let n = self.ident()?;
                self.declare(n, how)?;
                Ok(Pat::To(Expr::Name(n, at)))
            }
        }
    }
    fn default_of(&mut self, n: Key) -> Res<Option<Expr>> {
        if !self.eat(P::Eq)? { return Ok(None) }
        let old = std::mem::replace(&mut self.no_in, false);
        let mut e = self.assign()?;
        self.no_in = old;
        self.named(&mut e, n);
        Ok(Some(e))
    }
    fn binding_default(&mut self, how: How) -> Res<(Pat, Option<Expr>)> {
        let p = self.binding(how)?;
        let n = if let Pat::To(Expr::Name(n, _)) = &p { *n } else { k::empty };
        let d = self.default_of(n)?;
        Ok((p, d))
    }

    fn for_stmt(&mut self) -> Res<Stmt> {
        self.next()?;
        let wait = self.in_async && self.eat_kw(self.w.await_)?;
        if wait { self.top_wait() }
        self.need(P::LParen)?;
        self.open(false, false);
        let mut init = None;
        let w = self.w;
        let how = if self.kw(w.var) { Some(How::Var) } else if self.kw(w.const_) { Some(How::Const) } else if self.kw(w.let_) && self.let_next()? { Some(How::Let) } else { None };
        if !self.is(P::Semi) {
            self.no_in = true;
            if let Some(how) = how {
                self.next()?;
                let d = self.decls(how)?;
                self.no_in = false;
                let of = self.kw(self.w.of);
                if of || self.kw(self.w.in_) {
                    let Stmt::Decl(_, mut one) = d else { return self.bad() };
                    if one.len() != 1 { return self.bad() }
                    let Some((to, _)) = one.pop() else { return self.bad() };
                    return self.for_each(Some(how), to, of, wait);
                }
                if let Stmt::Decl(h, list) = &d { if list.iter().any(|(p, v)| v.is_none() && (*h == How::Const || !matches!(p, Pat::To(_)))) { return self.fail("Missing initializer in const declaration") } }
                init = Some(Box::new(d));
            } else {
                let start = self.kw(self.w.async_);
                let e = self.expr()?;
                self.no_in = false;
                let of = self.kw(self.w.of) && !(start && matches!(e, Expr::Name(..)) && !wait);
                if of || self.kw(self.w.in_) { let to = self.pattern(e)?; return self.for_each(None, to, of, wait) }
                init = Some(Box::new(Stmt::Expr(e)));
            }
        }
        self.need(P::Semi)?;
        let test = if self.is(P::Semi) { None } else { Some(self.expr()?) };
        self.need(P::Semi)?;
        let step = if self.is(P::RParen) { None } else { Some(self.expr()?) };
        self.need(P::RParen)?;
        let body = Box::new(self.inner()?);
        Ok(Stmt::For { init, test, step, body, scope: self.close(None).0 })
    }
    fn for_each(&mut self, how: Option<How>, to: Pat, of: bool, wait: bool) -> Res<Stmt> {
        self.next()?;
        let from = if of { self.assign()? } else { self.expr()? };
        self.need(P::RParen)?;
        let body = Box::new(self.inner()?);
        let scope = self.close(None).0;
        Ok(if of { Stmt::ForOf { how, to, from, body, scope, wait } } else { Stmt::ForIn { how, to, from, body, scope } })
    }

    // --- Funciones y clases ---------------------------------------------

    fn fn_stmt(&mut self, is_async: bool) -> Res<Stmt> {
        let from = self.pos;
        if is_async { self.next()?; }
        self.next()?;
        let gen = self.eat(P::Mul)?;
        let name = self.ident()?;
        let top = self.scopes.len() - 1;
        let block = !self.scopes[top].func;
        self.declare(name, How::Fn)?;
        let mut out = block && !self.strict && !gen && !is_async;
        if out {
            // Fuera del bloque también se ve, si no choca con otra cosa.
            for i in (0..top).rev() {
                let s = &mut self.scopes[i];
                if s.by.get(&name).is_some_and(|d| matches!(s.decls[*d].how, How::Let | How::Const | How::Class)) { out = false; break }
                if s.func { Self::put(s, name, How::Var); break }
            }
        }
        let f = self.func(name, is_async, gen, from, false, None)?;
        Ok(Stmt::Fn(name, f, out))
    }

    /// Desde el paréntesis de los parámetros.
    fn func(&mut self, name: Key, is_async: bool, gen: bool, from: usize, method: bool, own: Option<Key>) -> Res<Rc<Func>> {
        let old = (self.in_async, self.in_gen, self.strict, self.no_in);
        (self.in_async, self.in_gen, self.no_in) = (is_async, gen, false);
        self.open(true, false);
        if self.derived { self.declare(k::this, How::Hidden)? }
        self.need(P::LParen)?;
        let (mut params, mut rest) = (vec![], None);
        while !self.is(P::RParen) {
            if self.eat(P::Dots)? { rest = Some(self.binding(How::Param)?); break }
            params.push(self.binding_default(How::Param)?);
            if !self.is(P::RParen) { self.need(P::Comma)? }
        }
        self.need(P::RParen)?;
        let body = self.fn_body()?;
        let f = self.fn_done(name, params, rest, body, is_async, gen, false, from, method, own);
        (self.in_async, self.in_gen, self.strict, self.no_in) = old;
        Ok(f)
    }
    fn fn_body(&mut self) -> Res<Vec<Stmt>> {
        let derived = std::mem::replace(&mut self.derived, false);
        if !self.is(P::LBrace) { return self.bad() }
        self.next()?;
        self.directives();
        let mut out = vec![];
        // La llave que cierra puede venir seguida de una división: se lee después.
        while !self.is(P::RBrace) { if self.t == Tok::End { return self.bad() } out.push(self.stmt()?) }
        self.next()?;
        self.derived = derived;
        Ok(out)
    }
    #[allow(clippy::too_many_arguments)]
    fn fn_done(&mut self, name: Key, params: Vec<(Pat, Option<Expr>)>, rest: Option<Pat>, body: Vec<Stmt>, is_async: bool, gen: bool, arrow: bool, from: usize, method: bool, own: Option<Key>) -> Rc<Func> {
        let strict = self.strict;
        let (scope, uses_args, own_name) = self.close(own);
        Rc::new(Func { name, params, rest, body, scope, arrow, is_async, gen, strict, method, ctor: None, uses_args, uses_this: false, own_name, span: (from as u32, self.end as u32) })
    }
    /// Desde la flecha: lo leído como paréntesis pasa a ser los parámetros.
    fn arrow(&mut self, items: Vec<Expr>, rest: Option<Pat>, mark: usize, is_async: bool, from: usize) -> Res<Expr> {
        self.need(P::Arrow)?;
        let moved = self.scopes.last_mut().map(|s| s.refs.split_off(mark)).unwrap_or_default();
        self.open(true, true);
        let evals = moved.iter().any(|r| r.0 == k::eval);
        if let Some(s) = self.scopes.last_mut() { s.refs = moved }
        if evals { self.has_eval() }
        let mut params = vec![];
        for e in items {
            let (p, d) = match e { Expr::Assign(p, d, _) => (*p, Some(*d)), e => (self.pattern(e)?, None) };
            self.declare_pat(&p)?;
            params.push((p, d));
        }
        if let Some(p) = &rest { self.declare_pat(p)? }
        let old = (self.in_async, self.in_gen, self.strict, self.no_in);
        (self.in_async, self.in_gen) = (is_async, false);
        let body = if self.is(P::LBrace) { self.no_in = false; self.fn_body()? } else {
            let e = self.assign()?;
            vec![Stmt::Return(Some(e))]
        };
        let f = self.fn_done(k::empty, params, rest, body, is_async, false, true, from, false, None);
        (self.in_async, self.in_gen, self.strict, self.no_in) = old;
        Ok(Expr::Fn(f))
    }
    fn declare_pat(&mut self, p: &Pat) -> Res<()> {
        match p {
            Pat::To(Expr::Name(n, _)) => { let n = *n; let top = self.scopes.len() - 1; Self::put(&mut self.scopes[top], n, How::Param); Ok(()) }
            Pat::To(_) => self.fail("Invalid destructuring assignment target"),
            Pat::Array(items, rest) => { for (p, _) in items.iter().flatten() { self.declare_pat(p)? } if let Some(r) = rest { self.declare_pat(r)? } Ok(()) }
            Pat::Object(items, rest) => { for (_, p, _) in items { self.declare_pat(p)? } if let Some(r) = rest { self.declare_pat(r)? } Ok(()) }
        }
    }

    fn class(&mut self, name: Option<Key>, from: usize) -> Res<Class> {
        let old = std::mem::replace(&mut self.strict, true);
        let derived = std::mem::replace(&mut self.derived, false);
        self.open(false, false);
        if let Some(n) = name { self.declare(n, How::Const)? }
        self.declare(k::fields, How::Hidden)?;
        let base = if self.eat_kw(self.w.extends)? { Some(self.unary_left()?) } else { None };
        self.need(P::LBrace)?;
        let (mut ctor, mut items) = (None, vec![]);
        while !self.eat(P::RBrace)? {
            if self.eat(P::Semi)? { continue }
            let at = self.pos;
            let ends = |t: &Tok| matches!(t, Tok::Punct(P::LParen | P::Eq | P::Semi | P::RBrace)) || *t == Tok::End;
            let mut fixed = false;
            if self.kw(self.w.static_) && !ends(&self.peek()?.0) {
                self.next()?;
                fixed = true;
                if self.is(P::LBrace) {
                    let f = self.field_fn(|p| { p.next()?; let mut b = vec![]; while !p.is(P::RBrace) { b.push(p.stmt()?) } p.next()?; Ok(b) }, at)?;
                    items.push((true, Item::Block(f)));
                    continue;
                }
            }
            let (mut is_async, mut kind) = (false, 0);
            if self.kw(self.w.async_) { let (t, nl) = self.peek()?; if !ends(&t) && !nl { self.next()?; is_async = true } }
            let gen = self.eat(P::Mul)?;
            if !is_async && !gen && (self.kw(self.w.get) || self.kw(self.w.set)) && !ends(&self.peek()?.0) { kind = if self.kw(self.w.get) { 1 } else { 2 }; self.next()?; }
            let is_ctor = !fixed && (self.kw(self.w.constructor) || matches!(&self.t, Tok::Str(s, _) if s.is("constructor")));
            let key = self.prop_name()?;
            if let Prop::Private(n) = &key { let n = *n; let top = self.scopes.len() - 1; Self::put(&mut self.scopes[top], n, How::Hidden) }
            if self.is(P::LParen) {
                let n = if let Prop::Key(n) | Prop::Private(n) = &key { *n } else { k::empty };
                if is_ctor && kind == 0 {
                    self.derived = base.is_some();
                    let mut f = self.func(name.unwrap_or(k::empty), false, false, at, false, None)?;
                    self.derived = false;
                    if let Some(f) = Rc::get_mut(&mut f) { f.ctor = Some(base.is_some()) }
                    ctor = Some(f);
                    continue;
                }
                let f = self.func(n, is_async, gen, at, true, None)?;
                items.push((fixed, match kind { 1 => Item::Get(key, f), 2 => Item::Set(key, f), _ => Item::Method(key, f) }));
            } else {
                let n = if let Prop::Key(n) | Prop::Private(n) = &key { *n } else { k::empty };
                let v = if self.is(P::Eq) {
                    Some(self.field_fn(|p| { p.next()?; let mut e = p.assign()?; p.named(&mut e, n); Ok(vec![Stmt::Return(Some(e))]) }, at)?)
                } else { None };
                self.semi()?;
                items.push((fixed, Item::Field(key, v)));
            }
        }
        // El constructor que se pone solo también mira los campos.
        if base.is_some() && ctor.is_none() { if let Some(s) = self.scopes.last_mut() { s.refs.push((k::fields, true)) } }
        let scope = self.close(None).0;
        self.strict = old;
        self.derived = derived;
        Ok(Class { name, base, ctor, items, scope, span: (from as u32, self.end as u32) })
    }
    /// El valor de un campo se calcula como un método sin parámetros.
    fn field_fn(&mut self, body: impl FnOnce(&mut Self) -> Res<Vec<Stmt>>, at: usize) -> Res<Rc<Func>> {
        let old = (self.in_async, self.in_gen, self.no_in);
        (self.in_async, self.in_gen, self.no_in) = (false, false, false);
        self.open(true, false);
        let b = body(self)?;
        let f = self.fn_done(k::empty, vec![], None, b, false, false, false, at, true, None);
        (self.in_async, self.in_gen, self.no_in) = old;
        Ok(f)
    }

    fn prop_name(&mut self) -> Res<Prop> {
        Ok(match self.next()? {
            Tok::Word(k, _) => Prop::Key(k),
            Tok::Str(s, _) => Prop::Key(self.names.key(&s)),
            Tok::Num(n) => { let s = Str::new(&super::value::num_text(n)); Prop::Key(self.names.key(&s)) }
            Tok::Big(b) => { let s = super::big::Big::parse(&b).map(|b| b.text(10)).unwrap_or_default(); Prop::Key(self.names.of(&s)) }
            Tok::Private(k) => Prop::Private(k),
            Tok::Punct(P::LBracket) => {
                let old = std::mem::replace(&mut self.no_in, false);
                let e = self.assign()?;
                self.no_in = old;
                self.need(P::RBracket)?;
                Prop::Computed(e)
            }
            _ => return Err((self.end as u32, "Unexpected token".into())),
        })
    }

    // --- Expresiones ----------------------------------------------------

    pub fn expr(&mut self) -> Res<Expr> {
        let e = self.assign()?;
        if !self.is(P::Comma) { return Ok(e) }
        let mut all = vec![e];
        while self.eat(P::Comma)? { all.push(self.assign()?) }
        Ok(Expr::Seq(all))
    }
    fn assign(&mut self) -> Res<Expr> {
        self.deeper()?;
        let r = self.assign_in();
        self.depth -= 1;
        r
    }
    fn mark(&self) -> usize { self.scopes.last().map_or(0, |s| s.refs.len()) }
    fn assign_in(&mut self) -> Res<Expr> {
        let (from, mark) = (self.pos, self.mark());
        if let Tok::Word(w, false) = self.t {
            if w == self.w.yield_ && self.in_gen {
                self.next()?;
                if self.nl || matches!(self.t, Tok::End | Tok::Punct(P::RParen | P::RBracket | P::RBrace | P::Comma | P::Semi | P::Colon)) || self.kw(self.w.in_) { return Ok(Expr::Yield(None, false)) }
                let all = self.eat(P::Mul)?;
                return Ok(Expr::Yield(Some(Box::new(self.assign()?)), all));
            }
            if w == self.w.async_ {
                if let (Tok::Word(n, _), false) = self.peek()? {
                    if n != self.w.function && !self.reserved(n) && n != self.w.of {
                        // async x => …
                        self.next()?;
                        let at = self.pos as u32;
                        self.next()?;
                        if !self.is(P::Arrow) { return self.bad() }
                        return self.arrow(vec![Expr::Name(n, at)], None, mark, true, from);
                    }
                }
            }
        }
        let left = self.cond()?;
        let at = self.pos as u32;
        if let (Expr::Name(..), true, false) = (&left, self.is(P::Arrow), self.nl) { return self.arrow(vec![left], None, mark, false, from) }
        let Tok::Punct(p) = self.t else { return Ok(left) };
        let op = match p {
            P::Eq => {
                let n = if let Expr::Name(n, _) = &left { *n } else { k::empty };
                let to = self.pattern(left)?;
                self.next()?;
                let mut v = self.assign()?;
                if n != k::empty { self.named(&mut v, n) }
                return Ok(Expr::Assign(Box::new(to), Box::new(v), at));
            }
            P::AndAndEq | P::OrOrEq | P::NullEq => {
                let op = match p { P::AndAndEq => Logic::And, P::OrOrEq => Logic::Or, _ => Logic::Nullish };
                let left = self.simple(left)?;
                self.next()?;
                let mut v = self.assign()?;
                if let Expr::Name(n, _) = &left { self.named(&mut v, *n) }
                return Ok(Expr::AssignLogic(Box::new(left), op, Box::new(v)));
            }
            P::AddEq => Bin::Add, P::SubEq => Bin::Sub, P::MulEq => Bin::Mul, P::DivEq => Bin::Div, P::ModEq => Bin::Mod, P::ExpEq => Bin::Exp, P::AndEq => Bin::And, P::OrEq => Bin::Or, P::XorEq => Bin::Xor, P::ShlEq => Bin::Shl, P::ShrEq => Bin::Shr, P::UshrEq => Bin::Ushr,
            _ => return Ok(left),
        };
        let left = self.simple(left)?;
        self.next()?;
        let v = self.assign()?;
        Ok(Expr::AssignOp(Box::new(left), op, Box::new(v), at))
    }
    /// Sitio donde se puede guardar un valor.
    fn simple(&self, e: Expr) -> Res<Expr> {
        match e { Expr::Name(..) | Expr::Get(_, _, false, _) | Expr::SuperGet(..) => Ok(e), Expr::Paren(e) => self.simple(*e), _ => self.fail("Invalid left-hand side in assignment") }
    }
    /// Lo leído como valor resulta ser un reparto: `[a, b] = …`.
    fn pattern(&mut self, e: Expr) -> Res<Pat> {
        Ok(match e {
            Expr::Array(items) => {
                let (mut out, mut rest) = (vec![], None);
                let n = items.len();
                for (i, e) in items.into_iter().enumerate() {
                    out.push(match e {
                        None => None,
                        Some(Expr::Spread(e)) if i + 1 == n => { rest = Some(Box::new(self.pattern(*e)?)); break }
                        Some(Expr::Assign(p, d, _)) => Some((*p, Some(*d))),
                        Some(e) => Some((self.pattern(e)?, None)),
                    });
                }
                Pat::Array(out, rest)
            }
            Expr::Object(items) => {
                let (mut out, mut rest) = (vec![], None);
                for m in items {
                    match m {
                        Member::Spread(e) => rest = Some(Box::new(self.pattern(e)?)),
                        Member::Value(key, Expr::Assign(p, d, _)) => out.push((key, *p, Some(*d))),
                        Member::Value(key, Expr::Cover(n, d, at)) => out.push((key, Pat::To(Expr::Name(n, at)), Some(*d))),
                        Member::Value(key, e) => out.push((key, self.pattern(e)?, None)),
                        Member::Proto(e) => out.push((Prop::Key(k::proto), self.pattern(e)?, None)),
                        _ => return self.fail("Invalid destructuring assignment target"),
                    }
                }
                Pat::Object(out, rest)
            }
            e => Pat::To(self.simple(e)?),
        })
    }
    fn cond(&mut self) -> Res<Expr> {
        let test = self.binary(0)?;
        if !self.eat(P::Quest)? { return Ok(test) }
        let old = std::mem::replace(&mut self.no_in, false);
        let a = self.assign()?;
        self.no_in = old;
        self.need(P::Colon)?;
        let b = self.assign()?;
        Ok(Expr::Cond(Box::new(test), Box::new(a), Box::new(b)))
    }
    fn binary(&mut self, min: u8) -> Res<Expr> {
        let mut left = if let (Tok::Private(n), 0..=8) = (&self.t, min) {
            let n = *n;
            self.next()?;
            if !self.kw(self.w.in_) { return self.bad() }
            self.next()?;
            self.uses(n);
            let r = self.binary(9)?;
            Expr::HasPrivate(n, Box::new(r))
        } else { self.unary()? };
        loop {
            enum Op { B(Bin), L(Logic) }
            use Op::*;
            let (level, op) = match &self.t {
                Tok::Punct(p) => match p {
                    P::Null => (1, L(Logic::Nullish)), P::OrOr => (2, L(Logic::Or)), P::AndAnd => (3, L(Logic::And)),
                    P::Or => (4, B(Bin::Or)), P::Xor => (5, B(Bin::Xor)), P::And => (6, B(Bin::And)),
                    P::EqEq => (7, B(Bin::Eq)), P::Ne => (7, B(Bin::Ne)), P::SeqEq => (7, B(Bin::Seq)), P::SneEq => (7, B(Bin::Sne)),
                    P::Lt => (8, B(Bin::Lt)), P::Gt => (8, B(Bin::Gt)), P::Le => (8, B(Bin::Le)), P::Ge => (8, B(Bin::Ge)),
                    P::Shl => (9, B(Bin::Shl)), P::Shr => (9, B(Bin::Shr)), P::Ushr => (9, B(Bin::Ushr)),
                    P::Add => (10, B(Bin::Add)), P::Sub => (10, B(Bin::Sub)),
                    P::Mul => (11, B(Bin::Mul)), P::Div => (11, B(Bin::Div)), P::Mod => (11, B(Bin::Mod)), P::Exp => (12, B(Bin::Exp)),
                    _ => return Ok(left),
                },
                Tok::Word(w, false) if *w == self.w.in_ && !self.no_in => (8, B(Bin::In)),
                Tok::Word(w, false) if *w == self.w.instanceof => (8, B(Bin::InstanceOf)),
                _ => return Ok(left),
            };
            if level < min || level == min && min != 0 && level != 12 { return Ok(left) }
            let at = self.pos as u32;
            self.next()?;
            // `**` se agrupa por la derecha.
            let right = self.binary(if level == 12 { 11 } else { level })?;
            left = match op { B(b) => Expr::Bin(b, Box::new(left), Box::new(right), at), L(l) => Expr::Logic(l, Box::new(left), Box::new(right)) };
        }
    }
    fn unary(&mut self) -> Res<Expr> {
        self.deeper()?;
        let r = self.unary_in();
        self.depth -= 1;
        r
    }
    fn unary_in(&mut self) -> Res<Expr> {
        let op = match &self.t {
            Tok::Punct(p) => match p {
                P::Not => Un::Not, P::BitNot => Un::BitNot, P::Add => Un::Plus, P::Sub => Un::Neg,
                P::Inc | P::Dec => {
                    let inc = *p == P::Inc;
                    self.next()?;
                    let e = self.unary()?;
                    return Ok(Expr::Update { inc, prefix: true, to: Box::new(self.simple(e)?) });
                }
                _ => return self.postfix(),
            },
            Tok::Word(w, false) => {
                let w = *w;
                if w == self.w.typeof_ { Un::TypeOf } else if w == self.w.void { Un::Void } else if w == self.w.delete { Un::Delete }
                else if w == self.w.await_ && self.in_async { self.top_wait(); self.next()?; return Ok(Expr::Await(Box::new(self.unary()?))) }
                else { return self.postfix() }
            }
            _ => return self.postfix(),
        };
        self.next()?;
        let e = self.unary()?;
        Ok(match (op, &e) { (Un::Neg, Expr::Num(n)) => Expr::Num(-n), _ => Expr::Un(op, Box::new(e)) })
    }
    fn postfix(&mut self) -> Res<Expr> {
        let e = self.unary_left()?;
        if self.nl { return Ok(e) }
        let inc = self.is(P::Inc);
        if inc || self.is(P::Dec) { let to = Box::new(self.simple(e)?); self.next()?; return Ok(Expr::Update { inc, prefix: false, to }) }
        Ok(e)
    }
    /// Valor con sus llamadas y propiedades detrás.
    fn unary_left(&mut self) -> Res<Expr> {
        let (from, mark) = (self.pos, self.mark());
        let mut e = if self.kw(self.w.new) { self.new_expr()? } else { self.primary()? };
        if matches!(&e, Expr::Fn(f) if f.arrow) { return Ok(e) }
        let is_async = matches!(&e, Expr::Name(n, _) if *n == self.w.async_) && !self.nl;
        let mut chain = false;
        loop {
            let at = self.pos as u32;
            e = match &self.t {
                Tok::Punct(P::Dot) => { self.next()?; let p = self.dotted()?; Expr::Get(Box::new(e), Box::new(p), false, at) }
                Tok::Punct(P::OptDot) => {
                    chain = true;
                    self.next()?;
                    if self.is(P::LParen) { let a = self.args()?; Expr::Call(Box::new(e), a, true, at) }
                    else if self.is(P::LBracket) { let p = self.bracket()?; Expr::Get(Box::new(e), Box::new(p), true, at) }
                    else { let p = self.dotted()?; Expr::Get(Box::new(e), Box::new(p), true, at) }
                }
                Tok::Punct(P::LBracket) => { let p = self.bracket()?; Expr::Get(Box::new(e), Box::new(p), false, at) }
                Tok::Punct(P::LParen) => {
                    if is_async && matches!(e, Expr::Name(..)) {
                        let (items, rest) = self.list()?;
                        if self.is(P::Arrow) && !self.nl { return self.arrow(items, rest, mark, true, from) }
                        if rest.is_some() { return self.bad() }
                        e = Expr::Call(Box::new(e), items, false, at);
                        continue;
                    }
                    let a = self.args()?;
                    if let Expr::Name(k::eval, _) = &e { self.has_eval() }
                    Expr::Call(Box::new(e), a, false, at)
                }
                Tok::Tmpl(..) => self.tagged(e, from)?,
                _ => return Ok(if chain { Expr::Chain(Box::new(e)) } else { e }),
            }
        }
    }
    fn dotted(&mut self) -> Res<Prop> {
        match self.next()? { Tok::Word(k, _) => Ok(Prop::Key(k)), Tok::Private(k) => { self.uses(k); Ok(Prop::Private(k)) } _ => Err((self.end as u32, "Unexpected token".into())) }
    }
    fn bracket(&mut self) -> Res<Prop> {
        self.next()?;
        let old = std::mem::replace(&mut self.no_in, false);
        let e = self.expr()?;
        self.no_in = old;
        self.need(P::RBracket)?;
        Ok(match e { Expr::Str(s) => Prop::Key(self.names.key(&s)), e => Prop::Computed(e) })
    }
    fn args(&mut self) -> Res<Vec<Expr>> {
        self.need(P::LParen)?;
        let old = std::mem::replace(&mut self.no_in, false);
        let mut out = vec![];
        while !self.is(P::RParen) {
            out.push(if self.eat(P::Dots)? { Expr::Spread(Box::new(self.assign()?)) } else { self.assign()? });
            if !self.is(P::RParen) { self.need(P::Comma)? }
        }
        self.next()?;
        self.no_in = old;
        Ok(out)
    }
    /// Paréntesis que pueden ser los parámetros de una flecha.
    fn list(&mut self) -> Res<(Vec<Expr>, Option<Pat>)> {
        self.need(P::LParen)?;
        let old = std::mem::replace(&mut self.no_in, false);
        let (mut out, mut rest) = (vec![], None);
        while !self.is(P::RParen) {
            if self.eat(P::Dots)? {
                let e = self.assign()?;
                if self.is(P::RParen) {
                    // `...x` al final: resto de parámetros, o lista extendida en una llamada.
                    if matches!(self.peek()?.0, Tok::Punct(P::Arrow)) { rest = Some(self.pattern(e)?); break }
                }
                out.push(Expr::Spread(Box::new(e)));
            } else { out.push(self.assign()?) }
            if !self.is(P::RParen) { self.need(P::Comma)? }
        }
        self.next()?;
        self.no_in = old;
        Ok((out, rest))
    }
    fn new_expr(&mut self) -> Res<Expr> {
        let at = self.pos as u32;
        self.next()?;
        if self.eat(P::Dot)? { return if self.eat_kw(self.w.target)? { if !self.scopes.iter().any(|s| s.func && !s.arrow) { self.target = true } Ok(Expr::NewTarget) } else { self.bad() } }
        let mut e = if self.kw(self.w.new) { self.new_expr()? } else { self.primary()? };
        loop {
            let p = self.pos as u32;
            e = match &self.t {
                Tok::Punct(P::Dot) => { self.next()?; let k = self.dotted()?; Expr::Get(Box::new(e), Box::new(k), false, p) }
                Tok::Punct(P::LBracket) => { let k = self.bracket()?; Expr::Get(Box::new(e), Box::new(k), false, p) }
                Tok::Tmpl(..) => self.tagged(e, at as usize)?,
                _ => break,
            }
        }
        let a = if self.is(P::LParen) { self.args()? } else { vec![] };
        Ok(Expr::New(Box::new(e), a, at))
    }
    fn tagged(&mut self, tag: Expr, from: usize) -> Res<Expr> {
        let (mut parts, mut vals) = (vec![], vec![]);
        self.pieces(&mut |c, r| parts.push((c, r)), &mut vals)?;
        Ok(Expr::Tagged(Box::new(tag), parts, vals, from as u32))
    }
    fn pieces(&mut self, put: &mut dyn FnMut(Option<Str>, Str), vals: &mut Vec<Expr>) -> Res<()> {
        let old = std::mem::replace(&mut self.no_in, false);
        loop {
            let Tok::Tmpl(cooked, raw, last) = self.t.clone() else { return self.bad() };
            put(cooked, raw);
            self.next()?;
            if last { break }
            vals.push(self.expr()?);
            if !self.is(P::RBrace) { return self.bad() }
            // Tras la llave sigue el texto, no palabras.
            self.lx.at = self.pos + 1;
            self.t = self.lx.template()?;
        }
        self.no_in = old;
        Ok(())
    }

    fn primary(&mut self) -> Res<Expr> {
        let at = self.pos;
        match self.t.clone() {
            Tok::Num(n) => { self.next()?; Ok(Expr::Num(n)) }
            Tok::Str(s, _) => { self.next()?; Ok(Expr::Str(s)) }
            Tok::Big(b) => { self.next()?; Ok(Expr::Big(b)) }
            Tok::Tmpl(..) => {
                let (mut parts, mut vals) = (vec![], vec![]);
                let mut good = true;
                self.pieces(&mut |c, _| { good &= c.is_some(); parts.push(c.unwrap_or(Str::latin(b""))) }, &mut vals)?;
                if !good { return self.fail("Invalid escape sequence in template") }
                Ok(Expr::Template(parts, vals))
            }
            Tok::Regex(a, b) => { self.next()?; Ok(Expr::Regex(a, b)) }
            Tok::Punct(p) => match p {
                P::LParen => {
                    let mark = self.mark();
                    let (mut items, rest) = self.list()?;
                    if self.is(P::Arrow) && !self.nl { return self.arrow(items, rest, mark, false, at) }
                    if rest.is_some() || items.is_empty() || items.iter().any(|e| matches!(e, Expr::Spread(_))) { return self.bad() }
                    Ok(Expr::Paren(Box::new(if items.len() == 1 { items.remove(0) } else { Expr::Seq(items) })))
                }
                P::LBracket => {
                    self.next()?;
                    let old = std::mem::replace(&mut self.no_in, false);
                    let mut out = vec![];
                    while !self.is(P::RBracket) {
                        if self.eat(P::Comma)? { out.push(None); continue }
                        out.push(Some(if self.eat(P::Dots)? { Expr::Spread(Box::new(self.assign()?)) } else { self.assign()? }));
                        if !self.is(P::RBracket) { self.need(P::Comma)? }
                    }
                    self.next()?;
                    self.no_in = old;
                    Ok(Expr::Array(out))
                }
                P::LBrace => self.object(),
                P::Div | P::DivEq => {
                    self.lx.at = self.pos;
                    self.t = self.lx.token(self.names, true)?;
                    self.primary()
                }
                _ => self.bad(),
            },
            Tok::Word(w, esc) => {
                let ws = self.w;
                if !esc {
                    if w == ws.function { return self.fn_expr(false) }
                    if w == ws.async_ { if let (Tok::Word(n, false), false) = self.peek()? { if n == self.w.function { return self.fn_expr(true) } } }
                    let ws = self.w;
                    if w == ws.this { self.next()?; self.uses(k::this); return Ok(Expr::This) }
                    if w == ws.null { self.next()?; return Ok(Expr::Null) }
                    if w == ws.true_ || w == ws.false_ { let v = w == ws.true_; self.next()?; return Ok(Expr::Bool(v)) }
                    if w == ws.class {
                        self.next()?;
                        let name = match self.t { Tok::Word(n, _) if !self.reserved(n) => { self.next()?; Some(n) } _ => None };
                        return Ok(Expr::Class(Box::new(self.class(name, at)?)));
                    }
                    if w == ws.super_ {
                        self.next()?;
                        self.uses(k::this);
                        let p = self.pos as u32;
                        if self.is(P::LParen) { self.uses(k::fields); return Ok(Expr::SuperCall(self.args()?, p)) }
                        if self.eat(P::Dot)? { let n = self.dotted()?; return Ok(Expr::SuperGet(Box::new(n), p)) }
                        if self.is(P::LBracket) { let n = self.bracket()?; return Ok(Expr::SuperGet(Box::new(n), p)) }
                        return self.fail("'super' keyword unexpected here");
                    }
                    if w == ws.import {
                        let from = self.pos;
                        self.next()?;
                        let end = self.end;
                        if self.eat(P::Dot)? { return if self.eat_kw(self.w.meta)? { let end = self.end; self.edit(from, end, "__toby_m.meta"); Ok(Expr::ImportMeta) } else { self.bad() } }
                        self.edit(from, end, "__toby_m.load");
                        let mut a = self.args()?;
                        if a.is_empty() { return self.bad() }
                        return Ok(Expr::Import(Box::new(a.swap_remove(0))));
                    }
                }
                if self.reserved(w) { return self.bad() }
                self.next()?;
                self.uses(w);
                Ok(Expr::Name(w, at as u32))
            }
            _ => self.bad(),
        }
    }
    fn fn_expr(&mut self, is_async: bool) -> Res<Expr> {
        let from = self.pos;
        if is_async { self.next()?; }
        self.next()?;
        let gen = self.eat(P::Mul)?;
        let name = match self.t { Tok::Word(n, _) if !self.is(P::LParen) => { self.next()?; Some(n) } _ => None };
        let derived = std::mem::replace(&mut self.derived, false);
        let f = self.func(name.unwrap_or(k::empty), is_async, gen, from, false, name)?;
        self.derived = derived;
        Ok(Expr::Fn(f))
    }
    fn object(&mut self) -> Res<Expr> {
        self.next()?;
        let old = std::mem::replace(&mut self.no_in, false);
        let derived = std::mem::replace(&mut self.derived, false);
        let mut out = vec![];
        while !self.is(P::RBrace) {
            if self.eat(P::Dots)? { out.push(Member::Spread(self.assign()?)); if !self.is(P::RBrace) { self.need(P::Comma)? } continue }
            let at = self.pos;
            let ends = |t: &Tok| matches!(t, Tok::Punct(P::LParen | P::Comma | P::Colon | P::RBrace | P::Eq)) || *t == Tok::End;
            let (mut is_async, mut kind) = (false, 0);
            if self.kw(self.w.async_) && !ends(&self.peek()?.0) { self.next()?; is_async = true }
            let gen = self.eat(P::Mul)?;
            if !is_async && !gen && (self.kw(self.w.get) || self.kw(self.w.set)) && !ends(&self.peek()?.0) { kind = if self.kw(self.w.get) { 1 } else { 2 }; self.next()?; }
            let short = match self.t { Tok::Word(n, _) if !self.reserved(n) => Some(n), _ => None };
            let key = self.prop_name()?;
            let n = if let Prop::Key(n) = &key { *n } else { k::empty };
            out.push(if self.is(P::LParen) {
                let f = self.func(n, is_async, gen, at, true, None)?;
                match kind { 1 => Member::Get(key, f), 2 => Member::Set(key, f), _ => Member::Method(key, f) }
            } else if self.eat(P::Colon)? {
                let mut v = self.assign()?;
                if n == k::proto && matches!(key, Prop::Key(_)) { Member::Proto(v) } else { self.named(&mut v, n); Member::Value(key, v) }
            } else {
                let Some(n) = short else { return self.bad() };
                self.uses(n);
                if self.eat(P::Eq)? { let mut d = self.assign()?; self.named(&mut d, n); Member::Value(key, Expr::Cover(n, Box::new(d), at as u32)) }
                else { Member::Value(key, Expr::Name(n, at as u32)) }
            });
            if !self.is(P::RBrace) { self.need(P::Comma)? }
        }
        self.next()?;
        self.no_in = old;
        self.derived = derived;
        Ok(Expr::Object(out))
    }
}

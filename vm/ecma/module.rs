//! Módulos: se leen enteros, se apuntan sus `import` y `export` y se vuelven a
//! escribir como una función normal que mira lo ajeno en `__toby_m`.
use super::*;
use std::collections::BTreeMap;

/// Un módulo listo para compilar. No guarda nada de la máquina: se puede
/// preparar en otro hilo.
#[derive(Debug, Default, Clone)]
pub struct Module {
    pub code: String,
    /// Tiene `await` fuera de toda función.
    pub waits: bool,
    /// Lo que pide, y si lo pide como JSON.
    pub deps: Vec<(String, bool)>,
    /// De qué dependencia, con qué nombre (`*`: entera) y cómo se llama aquí.
    pub imports: Vec<(usize, String, String)>,
    /// Lo que vuelve a dar de otro; con el nombre vacío, todo.
    pub again: Vec<(usize, String, String)>,
    pub exports: Vec<String>,
}

#[derive(Default)]
pub(super) struct Notes { edits: BTreeMap<usize, (usize, String)>, own: Vec<(String, String)>, out: Module }

const DEFAULT: &str = "__toby_default";

pub fn module(src: &str, names: &mut Names) -> super::Res<Module> {
    let mut p = Parser::new(src, names)?;
    (p.strict, p.in_async) = (true, true);
    p.notes = Some(Box::default());
    p.scopes.push(Sc { func: true, arrow: true, ..Sc::default() });
    while p.t != Tok::End {
        let import = p.kw(p.w.import) && !matches!(p.peek()?.0, Tok::Punct(P::LParen | P::Dot));
        if import { p.import_item()? } else if p.kw(p.w.export) { p.export_item()? } else { p.stmt()?; }
    }
    let Notes { edits, own, mut out } = *p.notes.take().unwrap_or_default();
    let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"));
    let list: Vec<String> = own.iter().map(|(name, local)| format!("{}:()=>{local}", quoted(name))).collect();
    let mut code = format!("(function(__toby_m){{with(__toby_m.env)return({}function(){{\"use strict\";__toby_m.expose({{__proto__:null,{}}});", if out.waits { "async " } else { "" }, list.join(","));
    let mut at = 0;
    for (from, (to, text)) in edits {
        if from < at { continue }
        code += &src[at..from];
        code += &text;
        at = to;
    }
    code += &src[at..];
    code += "\n}).call()})";
    out.code = code;
    out.exports = own.into_iter().map(|o| o.0).collect();
    Ok(out)
}

impl Parser<'_> {
    pub(super) fn edit(&mut self, from: usize, to: usize, text: &str) { if let Some(n) = &mut self.notes { n.edits.insert(from, (to, text.to_owned())); } }
    /// Un `await` que no está dentro de ninguna función.
    pub(super) fn top_wait(&mut self) { if self.scopes.iter().filter(|s| s.func).count() == 1 { if let Some(n) = &mut self.notes { n.out.waits = true } } }
    fn m(&mut self) -> &mut Notes { self.notes.get_or_insert_default() }

    /// Nombre de algo que se da o se pide: vale cualquier palabra, o un texto.
    fn outer_name(&mut self) -> super::Res<String> {
        let s = match &self.t { Tok::Word(k, _) => self.names.text(*k).to_string(), Tok::Str(s, _) => s.text(), _ => return self.bad() };
        self.next()?;
        Ok(s)
    }
    fn local_name(&mut self) -> super::Res<String> { let k = self.ident()?; Ok(self.names.text(k).to_string()) }
    /// `"sitio"`, quizá con `with { type: "json" }`.
    fn source(&mut self) -> super::Res<usize> {
        let Tok::Str(s, _) = &self.t else { return self.bad() };
        let spec = s.text();
        self.next()?;
        let mut json = false;
        if self.kw(self.w.with) {
            self.next()?;
            self.need(P::LBrace)?;
            while !self.eat(P::RBrace)? {
                let k = self.outer_name()?;
                self.need(P::Colon)?;
                json |= self.outer_name()? == "json" && k == "type";
                if !self.is(P::RBrace) { self.need(P::Comma)? }
            }
        }
        let deps = &mut self.m().out.deps;
        if let Some(i) = deps.iter().position(|d| d.0 == spec && d.1 == json) { return Ok(i) }
        deps.push((spec, json));
        Ok(deps.len() - 1)
    }
    fn from(&mut self) -> super::Res<usize> { if !self.eat_kw(self.w.from)? { return self.bad() } self.source() }
    /// `{ a, b as c }`: pares de lo de la izquierda y lo de la derecha.
    fn pairs(&mut self) -> super::Res<Vec<(String, String)>> {
        self.need(P::LBrace)?;
        let mut out = vec![];
        while !self.eat(P::RBrace)? {
            let a = self.outer_name()?;
            let b = if self.eat_kw(self.w.as_)? { self.outer_name()? } else { a.clone() };
            out.push((a, b));
            if !self.is(P::RBrace) { self.need(P::Comma)? }
        }
        Ok(out)
    }

    fn import_item(&mut self) -> super::Res<()> {
        let at = self.pos;
        self.next()?;
        if let Tok::Str(..) = self.t { self.source()?; }
        else {
            let mut list = vec![];
            if let Tok::Word(..) = self.t { list.push(("default".to_owned(), self.local_name()?)); if !self.kw(self.w.from) { self.need(P::Comma)? } }
            if self.eat(P::Mul)? { if !self.eat_kw(self.w.as_)? { return self.bad() } list.push(("*".to_owned(), self.local_name()?)) }
            else if self.is(P::LBrace) { list.extend(self.pairs()?) }
            let d = self.from()?;
            self.m().out.imports.extend(list.into_iter().map(|(a, b)| (d, a, b)));
        }
        self.semi()?;
        self.edit(at, self.end, ";");
        Ok(())
    }

    fn export_item(&mut self) -> super::Res<()> {
        let at = self.pos;
        self.next()?;
        if self.eat(P::Mul)? {
            let name = if self.eat_kw(self.w.as_)? { self.outer_name()? } else { String::new() };
            let d = self.from()?;
            self.m().out.again.push((d, "*".into(), name));
            self.semi()?;
            self.edit(at, self.end, ";");
            return Ok(());
        }
        if self.is(P::LBrace) {
            let list = self.pairs()?;
            if self.kw(self.w.from) { let d = self.from()?; self.m().out.again.extend(list.into_iter().map(|(a, b)| (d, a, b))) }
            else { self.m().own.extend(list.into_iter().map(|(local, name)| (name, local))) }
            self.semi()?;
            self.edit(at, self.end, ";");
            return Ok(());
        }
        if self.eat_kw(self.w.default)? { return self.default_item(at) }
        let from = self.pos;
        let had = self.scopes.last().map_or(0, |s| s.decls.len());
        if !matches!(self.stmt()?, Stmt::Decl(..) | Stmt::Fn(..) | Stmt::Class(..)) { return self.bad() }
        let new: Vec<Key> = self.scopes.last().map_or(vec![], |s| s.decls[had..].iter().map(|d| d.name).collect());
        for k in new { let n = self.names.text(k).to_string(); self.m().own.push((n.clone(), n)) }
        self.edit(at, from, "");
        Ok(())
    }

    fn default_item(&mut self, at: usize) -> super::Res<()> {
        let from = self.pos;
        let is_async = self.kw(self.w.async_) && matches!(self.peek()?, (Tok::Word(k, _), false) if k == self.w.function);
        let (func, class) = (is_async || self.kw(self.w.function), self.kw(self.w.class));
        let mut local = DEFAULT.to_owned();
        if func || class {
            // Se mira si trae nombre, y dónde iría.
            let (back, t, pos, end, nl) = (self.lx.at, self.t.clone(), self.pos, self.end, self.nl);
            if is_async { self.next()?; }
            self.next()?;
            if func { self.eat(P::Mul)?; }
            let (named, spot) = (matches!(self.t, Tok::Word(k, _) if k != self.w.extends), self.pos);
            if named { local = self.outer_name()? }
            (self.lx.at, self.t, self.pos, self.end, self.nl) = (back, t, pos, end, nl);
            if named { self.stmt()?; self.edit(at, from, ""); }
            else if func { self.fn_expr(is_async)?; self.edit(at, from, ""); self.edit(spot, spot, &format!(" {DEFAULT}")); }
            else { self.assign()?; self.edit(at, from, &format!("const {DEFAULT}=")); self.edit(self.end, self.end, ";"); }
        } else {
            self.assign()?;
            self.semi()?;
            self.edit(at, from, &format!("const {DEFAULT}="));
        }
        self.m().own.push(("default".into(), local));
        Ok(())
    }
}

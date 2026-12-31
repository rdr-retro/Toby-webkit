//! Biblioteca de serie: `Object`, `Array`, `String`… Lo que se puede escribir en
//! JavaScript sin perder velocidad está en `core.js`.
use super::ast::Bin;
use super::big::Big;
use super::compile::Mode;
use super::object::*;
use super::regex::Regex;
use super::value::*;
use super::vm::{p, thrown, Realm, Res, Vm};
use std::rc::Rc;

impl Cx {
    pub fn a(&self, vm: &Vm, i: usize) -> Val { if i < self.n { vm.stack[self.base + i].clone() } else { Undef } }
    pub fn all(&self, vm: &Vm) -> Vec<Val> { vm.stack[self.base..self.base + self.n].to_vec() }
}

pub fn new_fn(vm: &mut Vm, g: Id, name: &str, len: u8, proto: Option<Id>, f: Native) -> Id {
    let key = vm.names.of(name);
    let i = vm.native(key, len, f);
    if let Class::Native(_, _, _, c, _) = &mut vm.o(i).class { *c = true }
    if let Some(pr) = proto { vm.wake(i); vm.o(i).props.put(k::prototype, Obj(pr), 0); vm.hide(pr, k::constructor, Obj(i)) }
    vm.o(g).props.put(key, Obj(i), WC);
    i
}
fn tag(vm: &mut Vm, i: Id, t: &str) { vm.o(i).props.put(k::toStringTag, js(t), C) }

/// Prepara un mundo nuevo: su objeto global y todos sus tipos.
pub fn realm(vm: &mut Vm) -> u16 {
    let plain = |vm: &mut Vm, up: Option<Id>, class: Class| vm.heap.add(Object { proto: up, class, props: Props::default(), fixed: false, lazy: false, frozen: false });
    let op = plain(vm, None, Class::Plain);
    let mut protos = vec![op; p::COUNT];
    fn nothing(_: &mut Vm, _: &Cx) -> Res { Ok(Undef) }
    let place = vm.vacant.pop();
    let r = place.unwrap_or(vm.realms.len() as u16);
    protos[p::Function] = plain(vm, Some(op), Class::Native(nothing, k::empty, 0, false, r));
    for i in 2..p::COUNT { protos[i] = plain(vm, Some(op), Class::Plain) }
    vm.o(protos[p::Array]).class = Class::Array(vec![]);
    vm.o(protos[p::String]).class = Class::Prim(js(""));
    vm.o(protos[p::Number]).class = Class::Prim(Num(0.0));
    vm.o(protos[p::Boolean]).class = Class::Prim(Bool(false));
    for i in p::TypeError..=p::AggregateError { vm.o(protos[i]).proto = Some(protos[p::Error]) }
    for i in [p::Walk, p::Generator] { vm.o(protos[i]).proto = Some(protos[p::Iterator]) }
    vm.o(protos[p::AsyncGenerator]).proto = Some(protos[p::AsyncIterator]);
    for i in 0..12 { vm.o(protos[p::Typed0 + i]).proto = Some(protos[p::Typed]) }
    for i in [p::GenFunction, p::AsyncFunction, p::AsyncGenFunction] { vm.o(protos[i]).proto = Some(protos[p::Function]) }
    let global = plain(vm, Some(op), Class::Plain);
    let new = Realm { global, lex: Default::default(), protos, walk_next: Undef, array_iter: Undef, eval: 0, helpers: Undef, tags: Default::default() };
    if place.is_some() { vm.realms[r as usize] = new } else { vm.realms.push(new) }
    let old = std::mem::replace(&mut vm.realm, r);
    vm.nest += 1;
    vm.hide(global, k::globalThis, Obj(global));
    for (n, v) in [("undefined", Undef), ("NaN", Num(f64::NAN)), ("Infinity", Num(f64::INFINITY))] { let key = vm.names.of(n); vm.o(global).props.put(key, v, 0) }
    objects(vm, global);
    functions(vm, global);
    errors(vm, global);
    arrays(vm, global);
    strings(vm, global);
    numbers(vm, global);
    symbols(vm, global);
    maths(vm, global);
    json(vm, global);
    dates(vm, global);
    regexps(vm, global);
    maps(vm, global);
    promises(vm, global);
    generators(vm, global);
    proxies(vm, global);
    buffers(vm, global);
    globals(vm, global);
    // Lo escrito en JavaScript recibe las piezas que no son públicas.
    let h = vm.object();
    vm.method(h, "walk", 2, |vm, c| { let (v, kind) = (c.a(vm, 0), vm.to_num(&c.a(vm, 1))? as u8); let pr = vm.proto(p::Walk); Ok(Obj(vm.alloc(Some(pr), Class::Walk(v, 0, kind)))) });
    vm.method(h, "isPromise", 1, |vm, c| Ok(Bool(matches!(c.a(vm, 0), Obj(i) if matches!(vm.r(i).class, Class::Promise(_))))));
    // Una propiedad normal, nueva o encima de la que hubiera.
    vm.method(h, "put", 3, |vm, c| {
        let (Obj(o), k, v) = (c.a(vm, 0), c.a(vm, 1), c.a(vm, 2)) else { return Ok(Undef) };
        if let Num(n) = &k { let n = *n as usize; if !vm.r(o).frozen && !vm.r(o).fixed { if let Class::Array(a) = &mut vm.o(o).class { if n < a.len() { a[n] = v; return Ok(Undef) } if n == a.len() { a.push(v); return Ok(Undef) } } } }
        let key = vm.to_key(&k)?;
        if !vm.define(o, Prop { key, flags: WEC, val: v }, 15)? { return vm.type_error("Cannot define property") }
        Ok(Undef)
    });
    vm.method(h, "isCtor", 1, |vm, c| { let v = c.a(vm, 0); Ok(Bool(vm.is_ctor(&v))) });
    vm.method(h, "class", 1, |vm, c| { let Obj(i) = c.a(vm, 0) else { return Ok(js("")) }; Ok(js(match &vm.r(i).class { Class::Array(_) => "Array", Class::Closure(_) | Class::Native(..) | Class::Bound(_) | Class::Settle(..) => "Function", Class::Error => "Error", Class::Date(_) => "Date", Class::RegExp(_) => "RegExp", Class::Map(t) => if t.weak { "WeakMap" } else { "Map" }, Class::Set(t) => if t.weak { "WeakSet" } else { "Set" }, Class::Promise(_) => "Promise", Class::Proxy(..) => "Proxy", Class::Buffer(_) => "ArrayBuffer", Class::Typed(_, kind, ..) => kind.name(), Class::View(..) => "DataView", Class::Prim(_) => "Prim", Class::Host(..) => "Host", _ => "Object" })) });
    vm.method(h, "zone", 1, |vm, c| { let t = vm.to_num(&c.a(vm, 0))?; Ok(Num((vm.zone)(t) as f64)) });
    let zn = js(vm.zone_name);
    vm.put(h, "zoneName", zn);
    let names = [("GeneratorFunction", p::GenFunction), ("AsyncFunction", p::AsyncFunction), ("AsyncGeneratorFunction", p::AsyncGenFunction), ("ArrayIterator", p::Walk), ("Iterator", p::Iterator), ("AsyncIterator", p::AsyncIterator), ("TypedArray", p::Typed)];
    for (n, i) in names { let v = Obj(vm.proto(i)); vm.put(h, n, v) }
    vm.realms[r as usize].helpers = Obj(h);
    let run = vm.load(include_str!("core.js"), "core", Mode::Lib).and_then(|code| { let f = vm.run_code(code, None, None)?; vm.call(&f, &Undef, &[Obj(h)]) });
    if let Err(Err::Throw(e)) = run { let t = vm.describe(&e); eprintln!("Toby nav: biblioteca de JavaScript: {t}") }
    vm.nest -= 1;
    if vm.nest == 0 { vm.held.clear() }
    vm.realm = old;
    r
}

// --- Object ---------------------------------------------------------------

fn need_obj(vm: &mut Vm, v: &Val, what: &str) -> Res<Id> { match v { Obj(i) => Ok(*i), _ => { let t = vm.quick_text(v); vm.type_error(&format!("{what} called on non-object: {t}")) } } }
fn freeze(vm: &mut Vm, i: Id, writable: bool) -> Res<()> {
    if let Class::Proxy(..) = vm.r(i).class { for key in vm.keys(i)? { vm.define(i, Prop { key, flags: 0, val: Undef }, if writable { C } else { C | W })?; } return Ok(()) }
    vm.wake(i);
    let o = vm.o(i);
    o.fixed = true;
    if !writable { o.frozen = true }
    for pr in o.props.iter_mut() { pr.flags &= if writable || matches!(pr.val, Pair(_)) { !C } else { !(C | W) } }
    Ok(())
}
fn define_all(vm: &mut Vm, o: Id, d: &Val) -> Res<()> {
    let d = vm.to_object(d)?;
    let mut list = vec![];
    for key in vm.keys(d)? { if vm.own(d, key)?.is_some_and(|x| x.flags & E != 0) { let v = vm.get(&Obj(d), key)?; let v = need_obj(vm, &v, "Property description")?; let (mut pr, has) = vm.descriptor(v)?; pr.key = key; list.push((pr, has)) } }
    for (pr, has) in list { let t = vm.key_text(pr.key); if !vm.define(o, pr, has)? { return vm.type_error(&format!("Cannot redefine property: {t}")) } }
    Ok(())
}
/// Etiqueta de `Object.prototype.toString`.
fn kind_text(vm: &mut Vm, v: &Val) -> Res {
    let o = match v { Undef | Empty => return Ok(js("[object Undefined]")), Null => return Ok(js("[object Null]")), v => vm.to_object(v)? };
    let base = if vm.is_array(v) { "Array" } else { match &vm.r(o).class { Class::Closure(_) | Class::Native(..) | Class::Bound(_) | Class::Settle(..) | Class::Proxy(_, _, true, _) => "Function", Class::Error => "Error", Class::Prim(Bool(_)) => "Boolean", Class::Prim(Num(_)) => "Number", Class::Prim(Str(_)) => "String", Class::Date(_) => "Date", Class::RegExp(_) => "RegExp", Class::Arguments => "Arguments", _ => "Object" } };
    let t = vm.get(v, k::toStringTag)?;
    let t = if let Str(s) = t { s.text() } else { base.to_owned() };
    Ok(js(&format!("[object {t}]")))
}

fn objects(vm: &mut Vm, g: Id) {
    let pr = vm.proto(p::Object);
    let o = new_fn(vm, g, "Object", 1, Some(pr), |vm, c| {
        if !matches!(c.newt, Undef) && !matches!(c.newt, Obj(i) if i == c.me) { let p = vm.proto_for(Some(&c.newt), p::Object)?; return Ok(Obj(vm.alloc(Some(p), Class::Plain))) }
        let v = c.a(vm, 0);
        if v.nullish() { Ok(Obj(vm.object())) } else { Ok(Obj(vm.to_object(&v)?)) }
    });
    vm.method(o, "keys", 1, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; let ks = vm.listed(o)?; let v = ks.iter().map(|x| Str(vm.names.str(*x))).collect(); Ok(vm.array(v)) });
    vm.method(o, "values", 1, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; let mut out = vec![]; for x in vm.listed(o)? { out.push(vm.get(&Obj(o), x)?) } Ok(vm.array(out)) });
    vm.method(o, "entries", 1, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; let mut out = vec![]; for x in vm.listed(o)? { let v = vm.get(&Obj(o), x)?; let n = Str(vm.names.str(x)); out.push(vm.array(vec![n, v])) } Ok(vm.array(out)) });
    vm.method(o, "assign", 2, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; for i in 1..c.n { let s = c.a(vm, i); if s.nullish() { continue } let s = vm.to_object(&s)?; for x in vm.keys(s)? { if vm.own(s, x)?.is_some_and(|d| d.flags & E != 0) { let v = vm.get(&Obj(s), x)?; vm.set(&Obj(o), x, v, true)? } } } Ok(Obj(o)) });
    vm.method(o, "create", 2, |vm, c| {
        let up = match c.a(vm, 0) { Obj(i) => Some(i), Null => None, v => { let t = vm.quick_text(&v); return vm.type_error(&format!("Object prototype may only be an Object or null: {t}")) } };
        let o = vm.alloc(up, Class::Plain);
        let d = c.a(vm, 1);
        if !matches!(d, Undef) { define_all(vm, o, &d)? }
        Ok(Obj(o))
    });
    vm.method(o, "defineProperty", 3, |vm, c| {
        let v = c.a(vm, 0);
        let o = need_obj(vm, &v, "Object.defineProperty")?;
        let key = vm.to_key(&c.a(vm, 1))?;
        let d = c.a(vm, 2);
        let d = match d { Obj(d) => d, d => { let t = vm.quick_text(&d); return vm.type_error(&format!("Property description must be an object: {t}")) } };
        let (mut pr, has) = vm.descriptor(d)?;
        pr.key = key;
        if !vm.define(o, pr, has)? { let t = vm.key_text(key); return vm.type_error(&format!("Cannot redefine property: {t}")) }
        Ok(v)
    });
    vm.method(o, "defineProperties", 2, |vm, c| { let v = c.a(vm, 0); let o = need_obj(vm, &v, "Object.defineProperties")?; define_all(vm, o, &c.a(vm, 1))?; Ok(v) });
    vm.method(o, "getOwnPropertyDescriptor", 2, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; let key = vm.to_key(&c.a(vm, 1))?; Ok(match vm.own(o, key)? { Some(d) => vm.from_descriptor(&d, 15), None => Undef }) });
    vm.method(o, "getOwnPropertyDescriptors", 1, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; let out = vm.object(); for x in vm.keys(o)? { if let Some(d) = vm.own(o, x)? { let d = vm.from_descriptor(&d, 15); vm.init(out, x, d) } } Ok(Obj(out)) });
    vm.method(o, "getOwnPropertyNames", 1, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; let ks = vm.keys(o)?; let v = ks.iter().filter(|x| !vm.names.is_symbol(**x)).map(|x| Str(vm.names.str(*x))).collect(); Ok(vm.array(v)) });
    vm.method(o, "getOwnPropertySymbols", 1, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; let ks = vm.keys(o)?; let v = ks.iter().filter(|x| vm.names.is_symbol(**x)).map(|x| Sym(*x)).collect(); Ok(vm.array(v)) });
    vm.method(o, "getPrototypeOf", 1, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; Ok(vm.proto_of(o)?.map_or(Null, Obj)) });
    vm.method(o, "setPrototypeOf", 2, |vm, c| {
        let v = c.a(vm, 0);
        let up = match c.a(vm, 1) { Obj(i) => Some(i), Null => None, _ => return vm.type_error("Object prototype may only be an Object or null") };
        if v.nullish() { return vm.type_error("Object.setPrototypeOf called on null or undefined") }
        if let Obj(i) = v { if !vm.set_proto(i, up)? { return vm.type_error("Cyclic __proto__ value or object is not extensible") } }
        Ok(v)
    });
    vm.method(o, "is", 2, |vm, c| Ok(Bool(c.a(vm, 0).same(&c.a(vm, 1), false))));
    vm.method(o, "freeze", 1, |vm, c| { let v = c.a(vm, 0); if let Obj(i) = v { freeze(vm, i, false)? } Ok(v) });
    vm.method(o, "seal", 1, |vm, c| { let v = c.a(vm, 0); if let Obj(i) = v { freeze(vm, i, true)? } Ok(v) });
    vm.method(o, "preventExtensions", 1, |vm, c| { let v = c.a(vm, 0); if let Obj(i) = v { vm.wake(i); vm.o(i).fixed = true } Ok(v) });
    fn is_fixed(vm: &mut Vm, i: Id) -> Res<bool> { if let Class::Proxy(t, ..) = &vm.r(i).class { if let Obj(t) = t { let t = *t; return is_fixed(vm, t) } } Ok(vm.r(i).fixed) }
    vm.method(o, "isExtensible", 1, |vm, c| Ok(Bool(match c.a(vm, 0) { Obj(i) => !is_fixed(vm, i)?, _ => false })));
    vm.method(o, "isFrozen", 1, |vm, c| Ok(Bool(match c.a(vm, 0) { Obj(i) => { if !is_fixed(vm, i)? { return Ok(Bool(false)) } for x in vm.keys(i)? { if vm.own(i, x)?.is_some_and(|d| d.flags & C != 0 || d.flags & W != 0 && !matches!(d.val, Pair(_))) { return Ok(Bool(false)) } } true } _ => true })));
    vm.method(o, "isSealed", 1, |vm, c| Ok(Bool(match c.a(vm, 0) { Obj(i) => { if !is_fixed(vm, i)? { return Ok(Bool(false)) } for x in vm.keys(i)? { if vm.own(i, x)?.is_some_and(|d| d.flags & C != 0) { return Ok(Bool(false)) } } true } _ => true })));
    vm.method(o, "hasOwn", 2, |vm, c| { let o = vm.to_object(&c.a(vm, 0))?; let key = vm.to_key(&c.a(vm, 1))?; Ok(Bool(vm.own(o, key)?.is_some())) });
    vm.method(pr, "hasOwnProperty", 1, |vm, c| { let key = vm.to_key(&c.a(vm, 0))?; let o = vm.to_object(&c.this)?; Ok(Bool(vm.own(o, key)?.is_some())) });
    vm.method(pr, "propertyIsEnumerable", 1, |vm, c| { let key = vm.to_key(&c.a(vm, 0))?; let o = vm.to_object(&c.this)?; Ok(Bool(vm.own(o, key)?.is_some_and(|d| d.flags & E != 0))) });
    vm.method(pr, "isPrototypeOf", 1, |vm, c| { let Obj(mut at) = c.a(vm, 0) else { return Ok(Bool(false)) }; let me = vm.to_object(&c.this)?; while let Some(u) = vm.proto_of(at)? { if u == me { return Ok(Bool(true)) } at = u } Ok(Bool(false)) });
    vm.method(pr, "toString", 0, |vm, c| kind_text(vm, &c.this));
    vm.method(pr, "toLocaleString", 0, |vm, c| { let f = vm.get(&c.this, k::toString)?; vm.call(&f, &c.this, &[]) });
    vm.method(pr, "valueOf", 0, |vm, c| Ok(Obj(vm.to_object(&c.this)?)));
    vm.getter(pr, "__proto__", |vm, c| { let o = vm.to_object(&c.this)?; Ok(vm.proto_of(o)?.map_or(Null, Obj)) }, Some(|vm, c| { if let Obj(i) = c.this { let up = match c.a(vm, 0) { Obj(p) => Some(p), Null => None, _ => return Ok(Undef) }; if !vm.set_proto(i, up)? { return vm.type_error("Cyclic __proto__ value") } } Ok(Undef) }));
    vm.method(pr, "__defineGetter__", 2, |vm, c| { let o = vm.to_object(&c.this)?; let key = vm.to_key(&c.a(vm, 0))?; let f = c.a(vm, 1); vm.define(o, Prop { key, flags: E | C, val: Pair(Rc::new((f, Empty))) }, 8 | E | C)?; Ok(Undef) });
    vm.method(pr, "__defineSetter__", 2, |vm, c| { let o = vm.to_object(&c.this)?; let key = vm.to_key(&c.a(vm, 0))?; let f = c.a(vm, 1); vm.define(o, Prop { key, flags: E | C, val: Pair(Rc::new((Empty, f))) }, 8 | E | C)?; Ok(Undef) });
    fn lookup(vm: &mut Vm, c: &Cx, get: bool) -> Res { let mut at = Some(vm.to_object(&c.this)?); let key = vm.to_key(&c.a(vm, 0))?; while let Some(i) = at { if let Some(d) = vm.own(i, key)? { return Ok(if let Pair(x) = d.val { if get { x.0.clone() } else { x.1.clone() } } else { Undef }) } at = vm.proto_of(i)? } Ok(Undef) }
    vm.method(pr, "__lookupGetter__", 1, |vm, c| lookup(vm, c, true));
    vm.method(pr, "__lookupSetter__", 1, |vm, c| lookup(vm, c, false));
}

// --- Function y errores ---------------------------------------------------

fn make_fn(vm: &mut Vm, c: &Cx, prefix: &str) -> Res {
    let mut parts = vec![];
    for i in 0..c.n { parts.push(vm.text(&c.a(vm, i))?) }
    let body = parts.pop().unwrap_or_default();
    let (src, f) = match super::parse::function(&parts.join(","), &body, prefix, &mut vm.names) { Ok(x) => x, Err(e) => return Err(vm.syntax(e, "")) };
    let code = super::compile::compile_fn(&f, Rc::from(src), &mut vm.names);
    Ok(Obj(vm.closure(code, None)))
}
// La máquina las reconoce y salta directamente a la función.
#[inline(never)]
pub fn fn_call(vm: &mut Vm, c: &Cx) -> Res { let a = if c.n > 1 { c.all(vm)[1..].to_vec() } else { vec![] }; let t = c.a(vm, 0); vm.call(&c.this, &t, &a) }
#[inline(never)]
pub fn fn_apply(vm: &mut Vm, c: &Cx) -> Res { let l = c.a(vm, 1); let a = vm.list(&l)?; let t = c.a(vm, 0); vm.call(&c.this, &t, &a) }
fn functions(vm: &mut Vm, g: Id) {
    let pr = vm.proto(p::Function);
    new_fn(vm, g, "Function", 1, Some(pr), |vm, c| make_fn(vm, c, "function"));
    vm.o(pr).props.put(k::length, Num(0.0), C);
    vm.o(pr).props.put(k::name, js(""), C);
    vm.method(pr, "call", 1, fn_call);
    vm.method(pr, "apply", 2, fn_apply);
    vm.method(pr, "bind", 1, |vm, c| {
        if !vm.callable(&c.this) { return vm.type_error("Bind must be called on a function") }
        let Obj(f) = c.this else { return Ok(Undef) };
        let rest = if c.n > 1 { c.all(vm)[1..].to_vec() } else { vec![] };
        let up = vm.proto_of(f)?;
        let (len, name) = (vm.get(&c.this, k::length)?, vm.get(&c.this, k::name)?);
        let len = if let Num(n) = len { (n - rest.len() as f64).max(0.0) } else { 0.0 };
        let name = if let Str(s) = name { format!("bound {}", s.text()) } else { "bound ".into() };
        let t = c.a(vm, 0);
        let b = vm.alloc(up, Class::Bound(Box::new((c.this.clone(), t, rest))));
        vm.o(b).props.put(k::length, Num(len), C);
        vm.o(b).props.put(k::name, js(&name), C);
        Ok(Obj(b))
    });
    vm.method(pr, "toString", 0, |vm, c| {
        let Obj(i) = c.this else { return vm.type_error("Function.prototype.toString requires that 'this' be a Function") };
        let name = match &vm.r(i).class {
            Class::Closure(x) => { if !x.code.hidden { return Ok(js(&x.code.src[x.code.span.0 as usize..x.code.span.1 as usize])) } x.code.name }
            Class::Native(_, n, ..) => *n,
            _ => { if vm.callable(&c.this) { k::empty } else { return vm.type_error("Function.prototype.toString requires that 'this' be a Function") } }
        };
        let n = if vm.names.is_symbol(name) { format!("[{}]", vm.names.text(name)) } else { vm.names.text(name) };
        Ok(js(&format!("function {n}() {{ [native code] }}")))
    });
    let f = vm.native(k::hasInstance, 1, |vm, c| { let v = c.a(vm, 0); if !vm.callable(&c.this) { return Ok(Bool(false)) } Ok(Bool(vm.chain_has(&v, &c.this)?)) });
    vm.o(pr).props.put(k::hasInstance, Obj(f), 0);
    for (i, n, pre) in [(p::GenFunction, "GeneratorFunction", "function*"), (p::AsyncFunction, "AsyncFunction", "async function"), (p::AsyncGenFunction, "AsyncGeneratorFunction", "async function*")] {
        let pr = vm.proto(i);
        let hidden = vm.object();
        let f: Native = match pre { "function*" => |vm, c| make_fn(vm, c, "function*"), "async function" => |vm, c| make_fn(vm, c, "async function"), _ => |vm, c| make_fn(vm, c, "async function*") };
        new_fn(vm, hidden, n, 1, Some(pr), f);
        tag(vm, pr, n);
    }
}
fn errors(vm: &mut Vm, g: Id) {
    fn make(vm: &mut Vm, c: &Cx, kind: usize) -> Res {
        let newt = if let Undef = c.newt { Obj(c.me) } else { c.newt.clone() };
        let pr = vm.proto_for(Some(&newt), kind)?;
        let i = vm.alloc(Some(pr), Class::Error);
        let skip = (kind == p::AggregateError) as usize;
        let m = c.a(vm, skip);
        if !matches!(m, Undef) { let s = vm.to_str(&m)?; vm.hide(i, k::message, Str(s)) }
        if let o @ Obj(oi) = c.a(vm, skip + 1) { if vm.has(oi, k::cause)? { let v = vm.get(&o, k::cause)?; vm.hide(i, k::cause, v) } }
        if skip == 1 { let l = vm.iterate(&c.a(vm, 0))?; let l = vm.array(l); vm.hide(i, k::errors, l) }
        vm.trace(i);
        Ok(Obj(i))
    }
    let list: [(usize, &str, Native); 8] = [(p::Error, "Error", |vm, c| make(vm, c, p::Error)), (p::TypeError, "TypeError", |vm, c| make(vm, c, p::TypeError)), (p::RangeError, "RangeError", |vm, c| make(vm, c, p::RangeError)), (p::SyntaxError, "SyntaxError", |vm, c| make(vm, c, p::SyntaxError)), (p::ReferenceError, "ReferenceError", |vm, c| make(vm, c, p::ReferenceError)), (p::EvalError, "EvalError", |vm, c| make(vm, c, p::EvalError)), (p::URIError, "URIError", |vm, c| make(vm, c, p::URIError)), (p::AggregateError, "AggregateError", |vm, c| make(vm, c, p::AggregateError))];
    let mut base = 0;
    for (i, n, f) in list {
        let pr = vm.proto(i);
        let e = new_fn(vm, g, n, if i == p::AggregateError { 2 } else { 1 }, Some(pr), f);
        if i == p::Error { base = e } else { vm.o(e).proto = Some(base) }
        vm.hide(pr, k::name, js(n));
        vm.hide(pr, k::message, js(""));
    }
    vm.put(base, "stackTraceLimit", Num(10.0));
    vm.method(base, "captureStackTrace", 2, |vm, c| { if let Obj(i) = c.a(vm, 0) { vm.trace(i) } Ok(Undef) });
    let pr = vm.proto(p::Error);
    vm.method(pr, "toString", 0, |vm, c| {
        let (n, m) = (vm.get(&c.this, k::name)?, vm.get(&c.this, k::message)?);
        let n = if let Undef = n { "Error".into() } else { vm.text(&n)? };
        let m = if let Undef = m { String::new() } else { vm.text(&m)? };
        Ok(js(&if n.is_empty() { m } else if m.is_empty() { n } else { format!("{n}: {m}") }))
    });
}

// --- Array ----------------------------------------------------------------

fn len_of(vm: &mut Vm, v: &Val) -> Res<usize> { if let Obj(i) = v { if let Class::Array(a) = &vm.r(*i).class { return Ok(a.len()) } } let n = vm.get(v, k::length)?; vm.to_len(&n) }
/// Posición relativa: negativa cuenta desde el final.
fn rel(vm: &mut Vm, v: &Val, len: usize, default: usize) -> Res<usize> {
    if let Undef = v { return Ok(default) }
    let n = vm.to_int(v)?;
    Ok(if n < 0.0 { (len as f64 + n).max(0.0) as usize } else { n.min(len as f64) as usize })
}
fn dense(vm: &mut Vm, v: &Val) -> Option<Id> { if let Obj(i) = v { let o = vm.r(*i); if let (Class::Array(a), false, false) = (&o.class, o.fixed, o.frozen) { if !a.iter().any(|v| matches!(v, Empty)) && o.props.is_empty() { return Some(*i) } } } None }
fn items(vm: &mut Vm, i: Id) -> &mut Vec<Val> { match &mut vm.o(i).class { Class::Array(a) => a, _ => unreachable!("lista") } }

pub fn sort(vm: &mut Vm, mut v: Vec<Val>, f: &Val) -> Res<Vec<Val>> {
    let less = |vm: &mut Vm, a: &Val, b: &Val| -> Res<bool> {
        // Cierto si `b` va antes que `a`.
        if let Obj(_) = f { let r = vm.call(f, &Undef, &[a.clone(), b.clone()])?; let n = if let Num(n) = r { n } else { vm.to_num(&r)? }; return Ok(n > 0.0) }
        Ok(false)
    };
    if !matches!(f, Obj(_)) {
        let mut keyed = Vec::with_capacity(v.len());
        for x in v { let s = vm.to_str(&x)?; keyed.push((s, x)) }
        keyed.sort_by(|a, b| a.0.cmp(&b.0));
        return Ok(keyed.into_iter().map(|x| x.1).collect());
    }
    vm.held.extend(v.iter().filter(|v| matches!(v, Obj(_))).cloned());
    let n = v.len();
    // Trozos pequeños por inserción y luego se mezclan.
    for s in (0..n).step_by(8) { for i in s + 1..(s + 8).min(n) { let mut j = i; while j > s && less(vm, &v[j - 1], &v[j])? { v.swap(j - 1, j); j -= 1 } } }
    let mut w = 8;
    while w < n {
        let mut out = Vec::with_capacity(n);
        for s in (0..n).step_by(w * 2) {
            let (m, e) = ((s + w).min(n), (s + w * 2).min(n));
            let (mut i, mut j) = (s, m);
            if m < e && !less(vm, &v[m - 1], &v[m])? { out.extend_from_slice(&v[s..e]); continue }
            while i < m && j < e { if less(vm, &v[i], &v[j])? { out.push(v[j].clone()); j += 1 } else { out.push(v[i].clone()); i += 1 } }
            out.extend_from_slice(&v[i..m]);
            out.extend_from_slice(&v[j..e]);
        }
        v = out;
        w *= 2;
    }
    Ok(v)
}
fn join(vm: &mut Vm, v: &Val, sep: &Str, local: bool) -> Res<Str> {
    thread_local! { static OPEN: std::cell::RefCell<Vec<Id>> = const { std::cell::RefCell::new(vec![]) }; }
    let id = v.obj().unwrap_or(0);
    // Una lista que se contiene a sí misma sale vacía.
    if OPEN.with_borrow(|o| o.contains(&id)) { return Ok(vm.empty.clone()) }
    OPEN.with_borrow_mut(|o| o.push(id));
    let r = (|| {
        let n = len_of(vm, v)?;
        let (mut out, mut bytes) = (vm.empty.clone(), Vec::new());
        for i in 0..n {
            if i > 0 { match sep.as_latin() { Some(b) => bytes.extend_from_slice(b), None => { out = out.concat(&Str::latin(&bytes)).concat(sep); bytes.clear() } } }
            let x = vm.at(v, i)?;
            if x.nullish() { continue }
            let s = if local { let f = vm.prop(&x, "toLocaleString")?; let r = vm.call(&f, &x, &[])?; vm.to_str(&r)? } else { vm.to_str(&x)? };
            match s.as_latin() { Some(b) => bytes.extend_from_slice(b), None => { out = out.concat(&Str::latin(&bytes)).concat(&s); bytes.clear() } }
            if bytes.len() + out.len() > 1 << 29 { return vm.range_error("Invalid string length") }
        }
        Ok(out.concat(&Str::latin(&bytes)))
    })();
    OPEN.with_borrow_mut(|o| o.pop());
    r
}
fn arrays(vm: &mut Vm, g: Id) {
    let pr = vm.proto(p::Array);
    let a = new_fn(vm, g, "Array", 1, Some(pr), |vm, c| {
        let up = vm.proto_for(Some(&c.newt), p::Array)?;
        let v = if let (1, Num(n)) = (c.n, c.a(vm, 0)) { if n < 0.0 || n.fract() != 0.0 || n > 4294967295.0 { return vm.range_error("Invalid array length") } if n > 5e7 { return vm.range_error("Array buffer allocation failed") } vec![Empty; n as usize] } else { c.all(vm) };
        Ok(Obj(vm.alloc(Some(up), Class::Array(v))))
    });
    vm.method(a, "isArray", 1, |vm, c| { let v = c.a(vm, 0); Ok(Bool(vm.is_array(&v))) });
    vm.method(a, "of", 0, |vm, c| { let v = c.all(vm); Ok(vm.array(v)) });
    vm.method(pr, "push", 1, |vm, c| {
        if let Obj(i) = c.this { let o = &mut vm.heap.objs[i as usize]; if let (Class::Array(a), false) = (&mut o.class, o.fixed) { a.extend_from_slice(&vm.stack[c.base..c.base + c.n]); return Ok(Num(a.len() as f64)) } }
        let mut n = len_of(vm, &c.this)?;
        for i in 0..c.n { let v = c.a(vm, i); let key = vm.to_key(&Num(n as f64))?; vm.set(&c.this, key, v, true)?; n += 1 }
        vm.set(&c.this, k::length, Num(n as f64), true)?;
        Ok(Num(n as f64))
    });
    vm.method(pr, "pop", 0, |vm, c| {
        if let Some(i) = dense(vm, &c.this) { return Ok(items(vm, i).pop().unwrap_or_default()) }
        let n = len_of(vm, &c.this)?;
        if n == 0 { vm.set(&c.this, k::length, Num(0.0), true)?; return Ok(Undef) }
        let v = vm.at(&c.this, n - 1)?;
        let o = vm.to_object(&c.this)?;
        vm.delete(o, Key::at(n as u32 - 1))?;
        vm.set(&c.this, k::length, Num(n as f64 - 1.0), true)?;
        Ok(v)
    });
    vm.method(pr, "shift", 0, |vm, c| {
        if let Some(i) = dense(vm, &c.this) { let a = items(vm, i); return Ok(if a.is_empty() { Undef } else { a.remove(0) }) }
        let mut v = vm.list(&c.this)?;
        if v.is_empty() { vm.set(&c.this, k::length, Num(0.0), true)?; return Ok(Undef) }
        let f = v.remove(0);
        refill(vm, &c.this, v)?;
        Ok(f)
    });
    fn refill(vm: &mut Vm, on: &Val, v: Vec<Val>) -> Res<()> {
        let o = vm.to_object(on)?;
        if let (Class::Array(_), false) = (&vm.r(o).class, vm.r(o).frozen) { *items(vm, o) = v; return Ok(()) }
        let old = len_of(vm, on)?;
        let n = v.len();
        for (i, x) in v.into_iter().enumerate() { vm.set(on, Key::at(i as u32), x, true)? }
        for i in n..old { vm.delete(o, Key::at(i as u32))?; }
        vm.set(on, k::length, Num(n as f64), true)
    }
    vm.method(pr, "unshift", 1, |vm, c| {
        let new = c.all(vm);
        if let Some(i) = dense(vm, &c.this) { let a = items(vm, i); a.splice(0..0, new); return Ok(Num(a.len() as f64)) }
        let mut v = new;
        v.extend(vm.list(&c.this)?);
        let n = v.len();
        refill(vm, &c.this, v)?;
        Ok(Num(n as f64))
    });
    fn species(vm: &mut Vm, on: &Val, v: Vec<Val>) -> Res {
        // Una clase que hereda de Array devuelve de las suyas.
        if let Obj(i) = on { if vm.is_array(on) && vm.r(*i).proto != Some(vm.proto(p::Array)) {
            let ct = vm.get(on, k::constructor)?;
            if let Obj(_) = ct { let s = vm.get(&ct, k::species)?; if vm.is_ctor(&s) { let r = vm.construct(&s, &[Num(0.0)], &s)?; if let Obj(o) = r { if let Class::Array(_) = vm.r(o).class { *items(vm, o) = v; return Ok(r) } } for (i, x) in v.into_iter().enumerate() { vm.set(&r, Key::at(i as u32), x, true)? } return Ok(r) } }
        } }
        Ok(vm.array(v))
    }
    vm.method(pr, "slice", 2, |vm, c| {
        let n = len_of(vm, &c.this)?;
        let (a, b) = (rel(vm, &c.a(vm, 0), n, 0)?, rel(vm, &c.a(vm, 1), n, n)?);
        let v = if let Obj(i) = c.this { if let Class::Array(x) = &vm.r(i).class { let b = b.min(x.len()); Some(if a < b { x[a..b].to_vec() } else { vec![] }) } else { None } } else { None };
        let v = match v { Some(v) => v, None => { let mut o = vec![]; let src = vm.to_object(&c.this)?; for i in a..b.max(a) { o.push(if vm.has(src, Key::at(i as u32))? { vm.at(&c.this, i)? } else { Empty }) } o } };
        species(vm, &c.this, v)
    });
    vm.method(pr, "splice", 2, |vm, c| {
        let n = len_of(vm, &c.this)?;
        let a = rel(vm, &c.a(vm, 0), n, 0)?;
        let del = if c.n == 0 { 0 } else if c.n == 1 { n - a } else { vm.to_int(&c.a(vm, 1))?.clamp(0.0, (n - a) as f64) as usize };
        let new = if c.n > 2 { c.all(vm)[2..].to_vec() } else { vec![] };
        if let Obj(i) = c.this { let o = vm.r(i); if let (Class::Array(x), false, false) = (&o.class, o.frozen, o.fixed) { if a + del <= x.len() { let out: Vec<Val> = items(vm, i).splice(a..a + del, new).collect(); return species(vm, &c.this, out) } } }
        let mut v = vm.list(&c.this)?;
        let out: Vec<Val> = v.splice(a..a + del, new).collect();
        refill(vm, &c.this, v)?;
        species(vm, &c.this, out)
    });
    vm.method(pr, "concat", 1, |vm, c| {
        let mut out = vec![];
        let this = Obj(vm.to_object(&c.this)?);
        for x in std::iter::once(this).chain(c.all(vm)) {
            let flat = if let Obj(_) = x { let f = vm.get(&x, k::isConcatSpreadable)?; if let Undef = f { vm.is_array(&x) } else { f.truth() } } else { false };
            if !flat { out.push(x); continue }
            if let Obj(i) = &x { if let Class::Array(a) = &vm.r(*i).class { out.extend_from_slice(a); continue } }
            let n = len_of(vm, &x)?;
            let o = vm.to_object(&x)?;
            for i in 0..n { let v = if vm.has(o, Key::at(i as u32))? { vm.at(&x, i)? } else { Empty }; out.push(v) }
        }
        species(vm, &c.this, out)
    });
    vm.method(pr, "join", 1, |vm, c| { let s = c.a(vm, 0); let s = if let Undef = s { Str::latin(b",") } else { vm.to_str(&s)? }; let o = Obj(vm.to_object(&c.this)?); Ok(Str(join(vm, &o, &s, false)?)) });
    vm.method(pr, "toString", 0, |vm, c| { let f = vm.prop(&c.this, "join")?; if vm.callable(&f) { vm.call(&f, &c.this, &[]) } else { kind_text(vm, &c.this) } });
    vm.method(pr, "toLocaleString", 0, |vm, c| { let s = Str::latin(b","); Ok(Str(join(vm, &c.this, &s, true)?)) });
    vm.method(pr, "reverse", 0, |vm, c| {
        if let Obj(i) = c.this { if let (Class::Array(_), false) = (&vm.r(i).class, vm.r(i).frozen) { items(vm, i).reverse(); return Ok(c.this.clone()) } }
        let mut v = vm.list(&c.this)?;
        v.reverse();
        for (i, x) in v.into_iter().enumerate() { vm.set(&c.this, Key::at(i as u32), x, true)? }
        Ok(c.this.clone())
    });
    fn find(vm: &mut Vm, c: &Cx, same: bool) -> Res<Option<usize>> {
        let n = len_of(vm, &c.this)?;
        let from = rel(vm, &c.a(vm, 1), n, 0)?;
        let want = c.a(vm, 0);
        let eq = |v: &Val| if same { let v = if let Empty = v { &Undef } else { v }; v.same(&want, true) } else { v.strict(&want) };
        if let Obj(i) = c.this { if let Class::Array(a) = &vm.r(i).class { return Ok(a.iter().skip(from).position(eq).map(|x| x + from)) } }
        for i in from..n { let v = vm.at(&c.this, i)?; if eq(&v) { return Ok(Some(i)) } }
        Ok(None)
    }
    vm.method(pr, "indexOf", 1, |vm, c| Ok(Num(find(vm, c, false)?.map_or(-1.0, |i| i as f64))));
    vm.method(pr, "includes", 1, |vm, c| Ok(Bool(find(vm, c, true)?.is_some())));
    vm.method(pr, "lastIndexOf", 1, |vm, c| {
        let n = len_of(vm, &c.this)?;
        let from = if c.n > 1 { let f = vm.to_int(&c.a(vm, 1))?; if f < 0.0 { n as f64 + f } else { f.min(n as f64 - 1.0) } } else { n as f64 - 1.0 };
        let want = c.a(vm, 0);
        let mut i = from;
        while i >= 0.0 { if vm.at(&c.this, i as usize)?.strict(&want) { return Ok(Num(i)) } i -= 1.0 }
        Ok(Num(-1.0))
    });
    vm.method(pr, "fill", 1, |vm, c| {
        let n = len_of(vm, &c.this)?;
        let (a, b, v) = (rel(vm, &c.a(vm, 1), n, 0)?, rel(vm, &c.a(vm, 2), n, n)?, c.a(vm, 0));
        if let Obj(i) = c.this { if let (Class::Array(_), false) = (&vm.r(i).class, vm.r(i).frozen) { let x = items(vm, i); for s in x.iter_mut().take(b).skip(a) { *s = v.clone() } return Ok(c.this.clone()) } }
        for i in a..b { vm.set(&c.this, Key::at(i as u32), v.clone(), true)? }
        Ok(c.this.clone())
    });
    vm.method(pr, "sort", 1, |vm, c| {
        let f = c.a(vm, 0);
        if !matches!(f, Undef) && !vm.callable(&f) { return vm.type_error("The comparison function must be either a function or undefined") }
        let n = len_of(vm, &c.this)?;
        let o = vm.to_object(&c.this)?;
        let mut v = vec![];
        let mut gone = 0;
        for i in 0..n { if vm.has(o, Key::at(i as u32))? { v.push(vm.at(&c.this, i)?) } else { gone += 1 } }
        let all = v.len();
        v.retain(|x| !matches!(x, Undef));
        let undef = all - v.len();
        let mut v = sort(vm, v, &f)?;
        v.extend(std::iter::repeat_n(Undef, undef));
        if let (Class::Array(_), false) = (&vm.r(o).class, vm.r(o).frozen) { v.extend(std::iter::repeat_n(Empty, gone)); *items(vm, o) = v; return Ok(c.this.clone()) }
        for (i, x) in v.into_iter().enumerate() { vm.set(&c.this, Key::at(i as u32), x, true)? }
        Ok(c.this.clone())
    });
    fn walk_new(vm: &mut Vm, c: &Cx, kind: u8) -> Res { let o = Obj(vm.to_object(&c.this)?); let pr = vm.proto(p::Walk); Ok(Obj(vm.alloc(Some(pr), Class::Walk(o, 0, kind)))) }
    vm.method(pr, "keys", 0, |vm, c| walk_new(vm, c, 0));
    vm.method(pr, "entries", 0, |vm, c| walk_new(vm, c, 2));
    let v = Obj(vm.method(pr, "values", 0, |vm, c| walk_new(vm, c, 1)));
    vm.hide(pr, k::iterator, v.clone());
    let r = vm.realm as usize;
    vm.realms[r].array_iter = v;
    let w = vm.proto(p::Walk);
    let next = Obj(vm.method(w, "next", 0, |vm, c| { let Obj(i) = c.this else { return vm.type_error("next method called on incompatible receiver") }; if !matches!(vm.r(i).class, Class::Walk(..)) { return vm.type_error("next method called on incompatible receiver") } Ok(match walk(vm, i)? { Some(v) => vm.result(v, false), None => vm.result(Undef, true) }) }));
    vm.realms[r].walk_next = next;
    tag(vm, w, "Array Iterator");
}
/// Un paso de un recorrido del motor: 0 claves, 1 valores, 2 pares; 3-5 lo mismo
/// en mapas y conjuntos, 6 letras de un texto.
pub fn walk(vm: &mut Vm, i: Id) -> Res<Option<Val>> {
    let Class::Walk(on, at, kind) = &vm.r(i).class else { return Ok(None) };
    let (on, at, kind) = (on.clone(), *at, *kind);
    let set = |vm: &mut Vm, n: usize, end: bool| if let Class::Walk(o, a, _) = &mut vm.o(i).class { *a = n; if end { *o = Undef } };
    let Obj(o) = on else {
        if let Str(s) = &on {
            let Some(c) = s.at(at) else { set(vm, 0, true); return Ok(None) };
            let n = if (0xd800..0xdc00).contains(&c) && s.at(at + 1).is_some_and(|c| (0xdc00..0xe000).contains(&c)) { 2 } else { 1 };
            set(vm, at + n, false);
            return Ok(Some(Str(s.slice(at, at + n))));
        }
        return Ok(None);
    };
    if kind >= 3 {
        let (mut n, mut got) = (at, None);
        if let Class::Map(t) | Class::Set(t) = &vm.r(o).class { while n < t.list.len() { n += 1; if let Some(e) = &t.list[n - 1] { got = Some(e.clone()); break } } }
        let Some((a, b)) = got else { set(vm, n, true); return Ok(None) };
        set(vm, n, false);
        return Ok(Some(match kind { 3 => a, 4 => b, _ => vm.array(vec![a, b]) }));
    }
    let len = if let Class::Typed(..) = vm.r(o).class { vm.typed_len(o) } else { len_of(vm, &on)? };
    if at >= len { set(vm, at, true); return Ok(None) }
    set(vm, at + 1, false);
    Ok(Some(match kind { 0 => Num(at as f64), 1 => vm.at(&on, at)?, _ => { let v = vm.at(&on, at)?; vm.array(vec![Num(at as f64), v]) } }))
}

// --- String ---------------------------------------------------------------

fn this_str(vm: &mut Vm, c: &Cx) -> Res<Str> { if let Str(s) = &c.this { return Ok(s.clone()) } if c.this.nullish() { return vm.type_error("String.prototype method called on null or undefined") } vm.to_str(&c.this) }
fn case(s: &Str, up: bool) -> Str {
    if let Some(b) = s.as_latin() { if b.is_ascii() { return Str::latin(&if up { b.to_ascii_uppercase() } else { b.to_ascii_lowercase() }) } }
    let u = s.to_units();
    let mut out: Vec<u16> = Vec::with_capacity(u.len());
    for c in char::decode_utf16(u) { match c { Ok(c) => { let mut b = [0; 2]; if up { for c in c.to_uppercase() { out.extend_from_slice(c.encode_utf16(&mut b)) } } else { for c in c.to_lowercase() { out.extend_from_slice(c.encode_utf16(&mut b)) } } } Err(e) => out.push(e.unpaired_surrogate()) } }
    Str::units(&out)
}
fn trim(s: &Str, a: bool, b: bool) -> Str {
    let (mut i, mut j) = (0, s.len());
    if a { while i < j && s.at(i).is_some_and(blank) { i += 1 } }
    if b { while j > i && s.at(j - 1).is_some_and(blank) { j -= 1 } }
    s.slice(i, j)
}
/// Texto de sustitución con `$1`, `$&`, `$<nombre>`…
fn expand(vm: &mut Vm, tpl: &Str, s: &Str, at: usize, len: usize, caps: &[Val], groups: &Val) -> Res<Str> {
    if tpl.find(&Str::latin(b"$"), 0).is_none() { return Ok(tpl.clone()) }
    let t = tpl.to_units();
    let mut out: Vec<u16> = vec![];
    let mut i = 0;
    while i < t.len() {
        if t[i] != 36 || i + 1 >= t.len() { out.push(t[i]); i += 1; continue }
        let c = t[i + 1];
        i += 2;
        match c {
            36 => out.push(36), 38 => out.extend(s.slice(at, at + len).to_units()), 96 => out.extend(s.slice(0, at).to_units()), 39 => out.extend(s.slice(at + len, s.len()).to_units()),
            48..=57 => {
                let mut n = (c - 48) as usize;
                if let Some(d) = t.get(i).filter(|d| (48..58).contains(*d)) { let m = n * 10 + (*d - 48) as usize; if m > 0 && m <= caps.len() { n = m; i += 1 } }
                if n > 0 && n <= caps.len() { if !matches!(caps[n - 1], Undef) { let x = vm.to_str(&caps[n - 1])?; out.extend(x.to_units()) } } else { out.push(36); out.push(c) }
            }
            60 if !matches!(groups, Undef) => match t[i..].iter().position(|c| *c == 62) { Some(e) => { let n = Str::units(&t[i..i + e]); i += e + 1; let key = vm.names.key(&n); let v = vm.get(groups, key)?; if !matches!(v, Undef) { out.extend(vm.to_str(&v)?.to_units()) } } None => { out.push(36); out.push(60) } },
            c => { out.push(36); out.push(c) }
        }
    }
    Ok(Str::units(&out))
}
fn strings(vm: &mut Vm, g: Id) {
    let pr = vm.proto(p::String);
    let s = new_fn(vm, g, "String", 1, Some(pr), |vm, c| {
        let v = c.a(vm, 0);
        let s = if c.n == 0 { vm.empty.clone() } else if let (Sym(x), Undef) = (&v, &c.newt) { Str::new(&format!("Symbol({})", vm.names.text(*x))) } else { vm.to_str(&v)? };
        if let Undef = c.newt { return Ok(Str(s)) }
        let up = vm.proto_for(Some(&c.newt), p::String)?;
        Ok(Obj(vm.alloc(Some(up), Class::Prim(Str(s)))))
    });
    vm.method(s, "fromCharCode", 1, |vm, c| { let mut u = vec![]; for i in 0..c.n { u.push(to_i32(vm.to_num(&c.a(vm, i))?) as u16) } Ok(Str(Str::units(&u))) });
    vm.method(s, "fromCodePoint", 1, |vm, c| { let mut u = vec![]; for i in 0..c.n { let n = vm.to_num(&c.a(vm, i))?; if n.fract() != 0.0 || !(0.0..=1114111.0).contains(&n) { return vm.range_error(&format!("Invalid code point {}", num_text(n))) } let n = n as u32; if n > 0xffff { u.push((0xd800 + ((n - 0x10000) >> 10)) as u16); u.push((0xdc00 + ((n - 0x10000) & 1023)) as u16) } else { u.push(n as u16) } } Ok(Str(Str::units(&u))) });
    fn own(vm: &mut Vm, c: &Cx) -> Res { match &c.this { Str(_) => return Ok(c.this.clone()), Obj(i) => if let Class::Prim(v @ Str(_)) = &vm.r(*i).class { return Ok(v.clone()) }, _ => {} } vm.type_error("String.prototype.toString requires that 'this' be a String") }
    vm.method(pr, "toString", 0, own);
    vm.method(pr, "valueOf", 0, own);
    vm.method(pr, "charAt", 1, |vm, c| { let s = this_str(vm, c)?; let n = vm.to_int(&c.a(vm, 0))?; Ok(Str(if n >= 0.0 { s.at(n as usize).map_or(vm.empty.clone(), Str::unit) } else { vm.empty.clone() })) });
    vm.method(pr, "charCodeAt", 1, |vm, c| { let s = this_str(vm, c)?; let n = if let Num(n) = c.a(vm, 0) { n } else { vm.to_int(&c.a(vm, 0))? }; Ok(Num(if n >= 0.0 || n.is_nan() || n > -1.0 { s.at(n as usize).map_or(f64::NAN, |c| c as f64) } else { f64::NAN })) });
    vm.method(pr, "codePointAt", 1, |vm, c| { let s = this_str(vm, c)?; let n = vm.to_int(&c.a(vm, 0))?; if n < 0.0 { return Ok(Undef) } let i = n as usize; Ok(match (s.at(i), s.at(i + 1)) { (Some(a @ 0xd800..=0xdbff), Some(b @ 0xdc00..=0xdfff)) => Num((0x10000 + ((a as u32 - 0xd800) << 10) + (b as u32 - 0xdc00)) as f64), (Some(a), _) => Num(a as f64), _ => Undef }) });
    vm.method(pr, "at", 1, |vm, c| { let s = this_str(vm, c)?; let n = vm.to_int(&c.a(vm, 0))?; let i = if n < 0.0 { n + s.len() as f64 } else { n }; Ok(if i < 0.0 { Undef } else { s.at(i as usize).map_or(Undef, |u| Str(Str::unit(u))) }) });
    vm.method(pr, "indexOf", 1, |vm, c| { let s = this_str(vm, c)?; let w = vm.to_str(&c.a(vm, 0))?; let f = vm.to_int(&c.a(vm, 1))?.max(0.0) as usize; Ok(Num(s.find(&w, f.min(s.len())).map_or(-1.0, |i| i as f64))) });
    vm.method(pr, "lastIndexOf", 1, |vm, c| { let s = this_str(vm, c)?; let w = vm.to_str(&c.a(vm, 0))?; let f = vm.to_num(&c.a(vm, 1))?; let f = if f.is_nan() { usize::MAX } else { f.max(0.0) as usize }; Ok(Num(s.rfind(&w, f).map_or(-1.0, |i| i as f64))) });
    fn no_regex(vm: &mut Vm, v: &Val) -> Res<Str> { if let Obj(i) = v { if matches!(vm.r(*i).class, Class::RegExp(_)) { return vm.type_error("First argument must not be a regular expression") } } vm.to_str(v) }
    vm.method(pr, "includes", 1, |vm, c| { let s = this_str(vm, c)?; let w = no_regex(vm, &c.a(vm, 0))?; let f = vm.to_int(&c.a(vm, 1))?.max(0.0) as usize; Ok(Bool(s.find(&w, f.min(s.len())).is_some())) });
    vm.method(pr, "startsWith", 1, |vm, c| { let s = this_str(vm, c)?; let w = no_regex(vm, &c.a(vm, 0))?; let f = (vm.to_int(&c.a(vm, 1))?.max(0.0) as usize).min(s.len()); Ok(Bool(f + w.len() <= s.len() && s.slice(f, f + w.len()) == w)) });
    vm.method(pr, "endsWith", 1, |vm, c| { let s = this_str(vm, c)?; let w = no_regex(vm, &c.a(vm, 0))?; let e = c.a(vm, 1); let e = if let Undef = e { s.len() } else { (vm.to_int(&e)?.max(0.0) as usize).min(s.len()) }; Ok(Bool(w.len() <= e && s.slice(e - w.len(), e) == w)) });
    vm.method(pr, "slice", 2, |vm, c| { let s = this_str(vm, c)?; let n = s.len(); let (a, b) = (rel(vm, &c.a(vm, 0), n, 0)?, rel(vm, &c.a(vm, 1), n, n)?); Ok(Str(s.slice(a, b))) });
    vm.method(pr, "substring", 2, |vm, c| { let s = this_str(vm, c)?; let n = s.len() as f64; let a = vm.to_int(&c.a(vm, 0))?.clamp(0.0, n) as usize; let b = c.a(vm, 1); let b = if let Undef = b { s.len() } else { vm.to_int(&b)?.clamp(0.0, n) as usize }; Ok(Str(s.slice(a.min(b), a.max(b)))) });
    vm.method(pr, "substr", 2, |vm, c| { let s = this_str(vm, c)?; let n = s.len(); let a = rel(vm, &c.a(vm, 0), n, 0)?; let l = c.a(vm, 1); let l = if let Undef = l { n - a } else { vm.to_int(&l)?.clamp(0.0, (n - a) as f64) as usize }; Ok(Str(s.slice(a, a + l))) });
    for (n, up) in [("toUpperCase", true), ("toLocaleUpperCase", true), ("toLowerCase", false), ("toLocaleLowerCase", false)] { let f: Native = if up { |vm, c| Ok(Str(case(&this_str(vm, c)?, true))) } else { |vm, c| Ok(Str(case(&this_str(vm, c)?, false))) }; vm.method(pr, n, 0, f); }
    vm.method(pr, "trim", 0, |vm, c| Ok(Str(trim(&this_str(vm, c)?, true, true))));
    for n in ["trimStart", "trimLeft"] { vm.method(pr, n, 0, |vm, c| Ok(Str(trim(&this_str(vm, c)?, true, false)))); }
    for n in ["trimEnd", "trimRight"] { vm.method(pr, n, 0, |vm, c| Ok(Str(trim(&this_str(vm, c)?, false, true)))); }
    fn pad(vm: &mut Vm, c: &Cx, start: bool) -> Res {
        let s = this_str(vm, c)?;
        let n = vm.to_len(&c.a(vm, 0))?;
        let f = c.a(vm, 1);
        let f = if let Undef = f { Str::latin(b" ") } else { vm.to_str(&f)? };
        if n <= s.len() || f.len() == 0 { return Ok(Str(s)) }
        if n > 1 << 28 { return vm.range_error("Invalid string length") }
        let need = n - s.len();
        let u = f.to_units();
        let fill = Str::units(&u.iter().cycle().take(need).copied().collect::<Vec<_>>());
        Ok(Str(if start { fill.concat(&s) } else { s.concat(&fill) }))
    }
    vm.method(pr, "padStart", 1, |vm, c| pad(vm, c, true));
    vm.method(pr, "padEnd", 1, |vm, c| pad(vm, c, false));
    vm.method(pr, "repeat", 1, |vm, c| { let s = this_str(vm, c)?; let n = vm.to_int(&c.a(vm, 0))?; if n < 0.0 || n.is_infinite() { return vm.range_error(&format!("Invalid count value: {}", num_text(n))) } if n * s.len() as f64 > (1 << 28) as f64 { return vm.range_error("Invalid string length") } Ok(Str(match s.as_latin() { Some(b) => Str::latin(&b.repeat(n as usize)), None => Str::units(&s.to_units().repeat(n as usize)) })) });
    vm.method(pr, "concat", 1, |vm, c| { let mut s = this_str(vm, c)?; for i in 0..c.n { let x = vm.to_str(&c.a(vm, i))?; s = s.concat(&x) } Ok(Str(s)) });
    vm.method(pr, "localeCompare", 1, |vm, c| {
        let (a, b) = (this_str(vm, c)?.text(), vm.text(&c.a(vm, 0))?);
        // Sin tildes ni mayúsculas primero; si empatan, deciden ellas.
        let plain = |s: &str| -> Vec<char> { s.chars().flat_map(|c| c.to_lowercase()).map(|c| match c { 'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' => 'a', 'é' | 'è' | 'ë' | 'ê' => 'e', 'í' | 'ì' | 'ï' | 'î' => 'i', 'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o', 'ú' | 'ù' | 'ü' | 'û' => 'u', 'ç' => 'c', 'ñ' => 'n', c => c }).collect() };
        let o = plain(&a).cmp(&plain(&b)).then_with(|| b.cmp(&a).reverse().then(std::cmp::Ordering::Equal)).then_with(|| a.cmp(&b));
        Ok(Num(o as i8 as f64))
    });
    vm.method(pr, "normalize", 0, |vm, c| { let s = this_str(vm, c)?; let f = c.a(vm, 0); let f = if let Undef = f { "NFC".into() } else { vm.text(&f)? }; if !matches!(&f[..], "NFC" | "NFD" | "NFKC" | "NFKD") { return vm.range_error("The normalization form should be one of NFC, NFD, NFKC, NFKD.") } Ok(Str(normalize(&s, f.ends_with('D')))) });
    vm.method(pr, "isWellFormed", 0, |vm, c| { let s = this_str(vm, c)?; Ok(Bool(char::decode_utf16(s.to_units()).all(|c| c.is_ok()))) });
    vm.method(pr, "toWellFormed", 0, |vm, c| { let s = this_str(vm, c)?; Ok(js(&s.text())) });
    fn by_symbol(vm: &mut Vm, c: &Cx, key: Key) -> Res<Option<Val>> {
        if c.this.nullish() { return vm.type_error("String.prototype method called on null or undefined") }
        let r = c.a(vm, 0);
        if !matches!(r, Obj(_)) { return Ok(None) }
        let f = vm.get(&r, key)?;
        if f.nullish() { return Ok(None) }
        let mut a = vec![c.this.clone()];
        a.extend(c.all(vm).into_iter().skip(1));
        Ok(Some(vm.call(&f, &r, &a)?))
    }
    vm.method(pr, "split", 2, |vm, c| {
        if let Some(v) = by_symbol(vm, c, k::split)? { return Ok(v) }
        let s = this_str(vm, c)?;
        let sep = c.a(vm, 0);
        let lim = c.a(vm, 1);
        let lim = if let Undef = lim { u32::MAX as usize } else { to_i32(vm.to_num(&lim)?) as u32 as usize };
        if lim == 0 { return Ok(vm.array(vec![])) }
        if let Undef = sep { return Ok(vm.array(vec![Str(s)])) }
        let sep = vm.to_str(&sep)?;
        let mut out = vec![];
        if sep.len() == 0 { for i in 0..s.len().min(lim) { out.push(Str(Str::unit(s.at(i).unwrap_or(0)))) } return Ok(vm.array(out)) }
        let mut at = 0;
        while let Some(i) = s.find(&sep, at) { out.push(Str(s.slice(at, i))); if out.len() >= lim { return Ok(vm.array(out)) } at = i + sep.len() }
        out.push(Str(s.slice(at, s.len())));
        Ok(vm.array(out))
    });
    fn replace(vm: &mut Vm, c: &Cx, all: bool) -> Res {
        if all { if let Obj(i) = c.a(vm, 0) { if let Class::RegExp(r) = &vm.r(i).class { if !r.global { return vm.type_error("replaceAll must be called with a global RegExp") } } } }
        if let Some(v) = by_symbol(vm, c, k::replace)? { return Ok(v) }
        let s = this_str(vm, c)?;
        let w = vm.to_str(&c.a(vm, 0))?;
        let to = c.a(vm, 1);
        let f = vm.callable(&to);
        let tpl = if f { vm.empty.clone() } else { vm.to_str(&to)? };
        let (mut out, mut at, mut from) = (vm.empty.clone(), 0, 0);
        while let Some(i) = s.find(&w, from) {
            if i < at { break }
            let r = if f { let r = vm.call(&to, &Undef, &[Str(w.clone()), Num(i as f64), Str(s.clone())])?; vm.to_str(&r)? } else { expand(vm, &tpl, &s, i, w.len(), &[], &Undef)? };
            out = out.concat(&s.slice(at, i)).concat(&r);
            at = i + w.len();
            from = at.max(i + 1);
            if !all || from > s.len() { break }
        }
        Ok(Str(out.concat(&s.slice(at, s.len()))))
    }
    vm.method(pr, "replace", 2, |vm, c| replace(vm, c, false));
    vm.method(pr, "replaceAll", 2, |vm, c| replace(vm, c, true));
    fn with_regex(vm: &mut Vm, c: &Cx, key: Key, flags: &str) -> Res {
        if let Some(v) = by_symbol(vm, c, key)? { return Ok(v) }
        let s = this_str(vm, c)?;
        let src = c.a(vm, 0);
        let src = if let Undef = src { js("(?:)") } else { Str(vm.to_str(&src)?) };
        let r = regexp(vm, &src, &js(flags))?;
        let f = vm.get(&r, key)?;
        vm.call(&f, &r, &[Str(s)])
    }
    vm.method(pr, "match", 1, |vm, c| with_regex(vm, c, k::match_, ""));
    vm.method(pr, "matchAll", 1, |vm, c| { if let Obj(i) = c.a(vm, 0) { if let Class::RegExp(r) = &vm.r(i).class { if !r.global { return vm.type_error("String.prototype.matchAll called with a non-global RegExp argument") } } } with_regex(vm, c, k::matchAll, "g") });
    vm.method(pr, "search", 1, |vm, c| with_regex(vm, c, k::search, ""));
    let it = vm.native(k::iterator, 0, |vm, c| { let s = this_str(vm, c)?; let w = vm.proto(p::Walk); Ok(Obj(vm.alloc(Some(w), Class::Walk(Str(s), 0, 6)))) });
    vm.hide(pr, k::iterator, Obj(it));
}
/// Tildes juntas o separadas de su letra, para las letras latinas.
fn normalize(s: &Str, apart: bool) -> Str {
    const PAIRS: &str = "ÀA\u{300}ÁA\u{301}ÂA\u{302}ÃA\u{303}ÄA\u{308}ÅA\u{30a}ÇC\u{327}ÈE\u{300}ÉE\u{301}ÊE\u{302}ËE\u{308}ÌI\u{300}ÍI\u{301}ÎI\u{302}ÏI\u{308}ÑN\u{303}ÒO\u{300}ÓO\u{301}ÔO\u{302}ÕO\u{303}ÖO\u{308}ÙU\u{300}ÚU\u{301}ÛU\u{302}ÜU\u{308}ÝY\u{301}àa\u{300}áa\u{301}âa\u{302}ãa\u{303}äa\u{308}åa\u{30a}çc\u{327}èe\u{300}ée\u{301}êe\u{302}ëe\u{308}ìi\u{300}íi\u{301}îi\u{302}ïi\u{308}ñn\u{303}òo\u{300}óo\u{301}ôo\u{302}õo\u{303}öo\u{308}ùu\u{300}úu\u{301}ûu\u{302}üu\u{308}ýy\u{301}ÿy\u{308}ŠS\u{30c}šs\u{30c}ŽZ\u{30c}žz\u{30c}ČC\u{30c}čc\u{30c}ĆC\u{301}ćc\u{301}ŃN\u{301}ńn\u{301}ŚS\u{301}śs\u{301}ŹZ\u{301}źz\u{301}ŻZ\u{307}żz\u{307}ĞG\u{306}ğg\u{306}İI\u{307}ŞS\u{327}şs\u{327}";
    if s.as_latin().is_some_and(|b| b.is_ascii()) { return s.clone() }
    let table: Vec<char> = PAIRS.chars().collect();
    let t: Vec<char> = s.text().chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < t.len() {
        if apart { if let Some(x) = table.chunks(3).find(|x| x[0] == t[i]) { out.push(x[1]); out.push(x[2]); i += 1; continue } }
        else if let Some(n) = t.get(i + 1) { if let Some(x) = table.chunks(3).find(|x| x[1] == t[i] && x[2] == *n) { out.push(x[0]); i += 2; continue } }
        out.push(t[i]);
        i += 1;
    }
    Str::new(&out)
}

// --- Números, símbolos, matemáticas ---------------------------------------

fn this_num(vm: &mut Vm, c: &Cx) -> Res<f64> { match &c.this { Num(n) => return Ok(*n), Obj(i) => if let Class::Prim(Num(n)) = &vm.r(*i).class { return Ok(*n) }, _ => {} } vm.type_error("Number.prototype method requires that 'this' be a Number") }
/// Cifras exactas de un número con `d` decimales, redondeando hacia arriba el medio.
pub fn fixed(n: f64, d: usize) -> String {
    let s = format!("{:.*}", d, n.abs());
    // Rust redondea el medio exacto al par; aquí va hacia arriba.
    let long = format!("{:.*}", d + 30, n.abs());
    let cut = long.len() - 30;
    let (head, tail) = long.split_at(cut);
    let s = if tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0') {
        let mut b: Vec<u8> = head.bytes().collect();
        let mut i = b.len();
        loop { if i == 0 { b.insert(0, b'1'); break } i -= 1; if b[i] == b'.' { continue } if b[i] == b'9' { b[i] = b'0' } else { b[i] += 1; break } }
        String::from_utf8(b).unwrap_or(s).trim_end_matches('.').to_owned()
    } else { s };
    if n < 0.0 && s.bytes().any(|b| (b'1'..=b'9').contains(&b)) { format!("-{s}") } else { s }
}
fn radix(mut n: f64, r: u32) -> String {
    if n.is_nan() { return "NaN".into() }
    if n.is_infinite() { return if n > 0.0 { "Infinity" } else { "-Infinity" }.into() }
    let neg = n < 0.0;
    n = n.abs();
    let (mut int, mut frac) = (n.trunc(), n.fract());
    let mut out = vec![];
    while int > 0.0 { let d = int % r as f64; out.push(std::char::from_digit(d as u32, r).unwrap_or('0')); int = ((int - d) / r as f64).trunc() }
    if out.is_empty() { out.push('0') }
    if neg { out.push('-') }
    let mut s: String = out.iter().rev().collect();
    if frac > 0.0 {
        s.push('.');
        let mut delta = (n.to_bits() + 1).max(1);
        delta = (f64::from_bits(delta) - n).to_bits();
        let mut delta = (f64::from_bits(delta) * 0.5).max(f64::MIN_POSITIVE);
        for _ in 0..1100 {
            frac *= r as f64;
            delta *= r as f64;
            let d = frac.trunc();
            frac -= d;
            let up = frac > 0.5 || frac == 0.5 && d as u32 & 1 == 1;
            if up && frac + delta > 1.0 { s.push(std::char::from_digit((d as u32 + 1).min(r - 1), r).unwrap_or('0')); break }
            s.push(std::char::from_digit(d as u32, r).unwrap_or('0'));
            if frac < delta { break }
        }
    }
    s
}
fn parse_float(s: &Str) -> f64 {
    let t = s.text();
    let t = t.trim_start_matches(|c: char| (c as u32) < 65536 && blank(c as u16));
    let b = t.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) { i = 1 }
    if t[i..].starts_with("Infinity") { return if b[0] == b'-' { f64::NEG_INFINITY } else { f64::INFINITY } }
    let digits = |mut i: usize| { while b.get(i).is_some_and(u8::is_ascii_digit) { i += 1 } i };
    let a = digits(i);
    let mut e = a;
    let mut any = a > i;
    if b.get(e) == Some(&b'.') { let f = digits(e + 1); if f > e + 1 || any { any |= f > e + 1; e = f } }
    if !any { return f64::NAN }
    if matches!(b.get(e), Some(b'e' | b'E')) { let mut x = e + 1; if matches!(b.get(x), Some(b'+' | b'-')) { x += 1 } let f = digits(x); if f > x { e = f } }
    t[..e].parse().or_else(|_| t[..e].trim_end_matches('.').parse()).unwrap_or(f64::NAN)
}
fn numbers(vm: &mut Vm, g: Id) {
    let pr = vm.proto(p::Number);
    let n = new_fn(vm, g, "Number", 1, Some(pr), |vm, c| {
        let v = if c.n == 0 { 0.0 } else { match vm.numeric(&c.a(vm, 0))? { Big(b) => b.to_f64(), Num(n) => n, _ => f64::NAN } };
        if let Undef = c.newt { return Ok(Num(v)) }
        let up = vm.proto_for(Some(&c.newt), p::Number)?;
        Ok(Obj(vm.alloc(Some(up), Class::Prim(Num(v)))))
    });
    for (x, v) in [("MAX_SAFE_INTEGER", 9007199254740991.0), ("MIN_SAFE_INTEGER", -9007199254740991.0), ("MAX_VALUE", f64::MAX), ("MIN_VALUE", 5e-324), ("EPSILON", f64::EPSILON), ("POSITIVE_INFINITY", f64::INFINITY), ("NEGATIVE_INFINITY", f64::NEG_INFINITY), ("NaN", f64::NAN)] { let key = vm.names.of(x); vm.o(n).props.put(key, Num(v), 0) }
    vm.method(n, "isInteger", 1, |vm, c| Ok(Bool(matches!(c.a(vm, 0), Num(n) if n.is_finite() && n.fract() == 0.0))));
    vm.method(n, "isSafeInteger", 1, |vm, c| Ok(Bool(matches!(c.a(vm, 0), Num(n) if n.fract() == 0.0 && n.abs() <= 9007199254740991.0))));
    vm.method(n, "isFinite", 1, |vm, c| Ok(Bool(matches!(c.a(vm, 0), Num(n) if n.is_finite()))));
    vm.method(n, "isNaN", 1, |vm, c| Ok(Bool(matches!(c.a(vm, 0), Num(n) if n.is_nan()))));
    vm.method(g, "isNaN", 1, |vm, c| Ok(Bool(vm.to_num(&c.a(vm, 0))?.is_nan())));
    vm.method(g, "isFinite", 1, |vm, c| Ok(Bool(vm.to_num(&c.a(vm, 0))?.is_finite())));
    let f = vm.method(g, "parseFloat", 1, |vm, c| { let v = c.a(vm, 0); if let Num(n) = v { return Ok(Num(n + 0.0)) } let s = vm.to_str(&v)?; Ok(Num(parse_float(&s))) });
    let i = vm.method(g, "parseInt", 2, |vm, c| {
        let v = c.a(vm, 0);
        let mut r = to_i32(vm.to_num(&c.a(vm, 1))?);
        if let (Num(n), 0 | 10) = (&v, r) { if n.abs() < 1e15 && (n.abs() >= 1e-6 || *n == 0.0) { return Ok(Num(n.trunc() + 0.0)) } }
        let t = vm.text(&v)?;
        let t = t.trim_start_matches(|c: char| (c as u32) < 65536 && blank(c as u16));
        let (neg, mut t) = match t.strip_prefix('-') { Some(t) => (true, t), None => (false, t.strip_prefix('+').unwrap_or(t)) };
        if r == 0 || r == 16 { if let Some(x) = t.strip_prefix("0x").or(t.strip_prefix("0X")) { t = x; r = 16 } }
        if r == 0 { r = 10 }
        if !(2..=36).contains(&r) { return Ok(Num(f64::NAN)) }
        let end = t.find(|c: char| !c.is_digit(r as u32)).unwrap_or(t.len());
        if end == 0 { return Ok(Num(f64::NAN)) }
        let v = if r == 10 { t[..end].parse().unwrap_or(f64::NAN) } else { radix_num(&t[..end], r as u32).unwrap_or(f64::NAN) };
        Ok(Num(if neg { -v } else { v }))
    });
    { let key = vm.names.of("parseFloat"); vm.o(n).props.put(key, Obj(f), W | C) }
    { let key = vm.names.of("parseInt"); vm.o(n).props.put(key, Obj(i), W | C) }
    vm.method(pr, "valueOf", 0, |vm, c| Ok(Num(this_num(vm, c)?)));
    vm.method(pr, "toString", 1, |vm, c| { let n = this_num(vm, c)?; let r = c.a(vm, 0); let r = if let Undef = r { 10.0 } else { vm.to_int(&r)? }; if !(2.0..=36.0).contains(&r) { return vm.range_error("toString() radix must be between 2 and 36") } Ok(js(&if r == 10.0 { num_text(n) } else { radix(n, r as u32) })) });
    vm.method(pr, "toFixed", 1, |vm, c| { let n = this_num(vm, c)?; let d = vm.to_int(&c.a(vm, 0))?; if !(0.0..=100.0).contains(&d) { return vm.range_error("toFixed() digits argument must be between 0 and 100") } Ok(js(&if n.abs() >= 1e21 || !n.is_finite() { num_text(n) } else { fixed(n, d as usize) })) });
    vm.method(pr, "toPrecision", 1, |vm, c| {
        let n = this_num(vm, c)?;
        let v = c.a(vm, 0);
        if matches!(v, Undef) || !n.is_finite() { return Ok(js(&num_text(n))) }
        let p = vm.to_int(&v)?;
        if !(1.0..=100.0).contains(&p) { return vm.range_error("toPrecision() argument must be between 1 and 100") }
        let p = p as usize;
        if n == 0.0 { return Ok(js(&fixed(0.0, p - 1))) }
        let s = format!("{:.*e}", p - 1, n.abs());
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        let e: i32 = e.parse().unwrap_or(0);
        let sign = if n < 0.0 { "-" } else { "" };
        Ok(js(&if e < -6 || e >= p as i32 { format!("{sign}{m}e{}{}", if e < 0 { '-' } else { '+' }, e.abs()) } else { let d = m.replace('.', ""); if e < 0 { format!("{sign}0.{}{d}", "0".repeat((-e - 1) as usize)) } else if e as usize + 1 == p { format!("{sign}{d}") } else { format!("{sign}{}.{}", &d[..e as usize + 1], &d[e as usize + 1..]) } }))
    });
    vm.method(pr, "toExponential", 1, |vm, c| {
        let n = this_num(vm, c)?;
        if !n.is_finite() { return Ok(js(&num_text(n))) }
        let v = c.a(vm, 0);
        let s = if let Undef = v { format!("{n:e}") } else { let d = vm.to_int(&v)?; if !(0.0..=100.0).contains(&d) { return vm.range_error("toExponential() argument must be between 0 and 100") } format!("{n:.*e}", d as usize) };
        let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
        Ok(js(&format!("{m}e{}{}", if e.starts_with('-') { "" } else { "+" }, e)))
    });
    let bp = vm.proto(p::Boolean);
    new_fn(vm, g, "Boolean", 1, Some(bp), |vm, c| { let v = c.a(vm, 0).truth(); if let Undef = c.newt { return Ok(Bool(v)) } let up = vm.proto_for(Some(&c.newt), p::Boolean)?; Ok(Obj(vm.alloc(Some(up), Class::Prim(Bool(v))))) });
    fn b(vm: &mut Vm, c: &Cx) -> Res<bool> { match &c.this { Bool(b) => return Ok(*b), Obj(i) => if let Class::Prim(Bool(b)) = &vm.r(*i).class { return Ok(*b) }, _ => {} } vm.type_error("Boolean.prototype method requires that 'this' be a Boolean") }
    vm.method(bp, "valueOf", 0, |vm, c| Ok(Bool(b(vm, c)?)));
    vm.method(bp, "toString", 0, |vm, c| Ok(js(if b(vm, c)? { "true" } else { "false" })));
    let ip = vm.proto(p::BigInt);
    let bi = new_fn(vm, g, "BigInt", 1, Some(ip), |vm, c| {
        if !matches!(c.newt, Undef) { return vm.type_error("BigInt is not a constructor") }
        match vm.primitive(&c.a(vm, 0), 2)? { Num(n) => match Big::from_f64(n) { Some(b) => Ok(Big(Rc::new(b))), None => vm.range_error(&format!("The number {} cannot be converted to a BigInt because it is not an integer", num_text(n))) }, v => Ok(Big(vm.to_big(&v)?)) }
    });
    fn bigv(vm: &mut Vm, c: &Cx) -> Res<Rc<Big>> { match &c.this { Val::Big(b) => return Ok(b.clone()), Obj(i) => if let Class::Prim(Val::Big(b)) = &vm.r(*i).class { return Ok(b.clone()) }, _ => {} } vm.type_error("BigInt.prototype method requires that 'this' be a BigInt") }
    vm.method(ip, "toString", 0, |vm, c| { let b = bigv(vm, c)?; let r = c.a(vm, 0); let r = if let Undef = r { 10.0 } else { vm.to_int(&r)? }; if !(2.0..=36.0).contains(&r) { return vm.range_error("toString() radix must be between 2 and 36") } Ok(js(&b.text(r as u32))) });
    vm.method(ip, "toLocaleString", 0, |vm, c| Ok(js(&bigv(vm, c)?.text(10))));
    vm.method(ip, "valueOf", 0, |vm, c| Ok(Val::Big(bigv(vm, c)?)));
    vm.method(bi, "asIntN", 2, |vm, c| { let n = vm.to_len(&c.a(vm, 0))?; let b = vm.to_big(&c.a(vm, 1))?; Ok(Val::Big(Rc::new(b.wrap(n, true)))) });
    vm.method(bi, "asUintN", 2, |vm, c| { let n = vm.to_len(&c.a(vm, 0))?; let b = vm.to_big(&c.a(vm, 1))?; Ok(Val::Big(Rc::new(b.wrap(n, false)))) });
    tag(vm, ip, "BigInt");
}
fn symbols(vm: &mut Vm, g: Id) {
    let pr = vm.proto(p::Symbol);
    let s = new_fn(vm, g, "Symbol", 0, Some(pr), |vm, c| { if !matches!(c.newt, Undef) { return vm.type_error("Symbol is not a constructor") } let d = c.a(vm, 0); let none = matches!(d, Undef); let d = if none { vm.empty.clone() } else { vm.to_str(&d)? }; Ok(Sym(vm.names.symbol(d))) });
    for (n, key) in [("iterator", k::iterator), ("asyncIterator", k::asyncIterator), ("hasInstance", k::hasInstance), ("toPrimitive", k::toPrimitive), ("toStringTag", k::toStringTag), ("species", k::species), ("isConcatSpreadable", k::isConcatSpreadable), ("unscopables", k::unscopables), ("match", k::match_), ("matchAll", k::matchAll), ("replace", k::replace), ("search", k::search), ("split", k::split), ("dispose", k::dispose), ("asyncDispose", k::asyncDispose)] { let n = vm.names.of(n); vm.o(s).props.put(n, Sym(key), 0) }
    vm.method(s, "for", 1, |vm, c| { let t = vm.to_str(&c.a(vm, 0))?; Ok(Sym(vm.names.shared(&t))) });
    vm.method(s, "keyFor", 1, |vm, c| { let Sym(x) = c.a(vm, 0) else { return vm.type_error("argument is not a symbol") }; Ok(vm.names.shared_name(x).map_or(Undef, Str)) });
    fn own(vm: &mut Vm, c: &Cx) -> Res<Key> { match &c.this { Sym(x) => return Ok(*x), Obj(i) => if let Class::Prim(Sym(x)) = &vm.r(*i).class { return Ok(*x) }, _ => {} } vm.type_error("Symbol.prototype method requires that 'this' be a Symbol") }
    vm.method(pr, "toString", 0, |vm, c| { let x = own(vm, c)?; Ok(js(&format!("Symbol({})", vm.names.text(x)))) });
    vm.method(pr, "valueOf", 0, |vm, c| Ok(Sym(own(vm, c)?)));
    vm.getter(pr, "description", |vm, c| { let x = own(vm, c)?; Ok(Str(vm.names.str(x))) }, None);
    let f = vm.native(k::toPrimitive, 1, |vm, c| Ok(Sym(own(vm, c)?)));
    vm.o(pr).props.put(k::toPrimitive, Obj(f), C);
    tag(vm, pr, "Symbol");
}
fn maths(vm: &mut Vm, g: Id) {
    let m = vm.object();
    let key = vm.names.of("Math");
    vm.hide(g, key, Obj(m));
    tag(vm, m, "Math");
    use std::f64::consts as x;
    for (n, v) in [("PI", x::PI), ("E", x::E), ("LN2", x::LN_2), ("LN10", x::LN_10), ("LOG2E", x::LOG2_E), ("LOG10E", x::LOG10_E), ("SQRT2", x::SQRT_2), ("SQRT1_2", x::FRAC_1_SQRT_2)] { let key = vm.names.of(n); vm.o(m).props.put(key, Num(v), 0) }
    macro_rules! one { ($($n:literal $f:expr),* $(,)?) => { $(vm.method(m, $n, 1, |vm, c| { let v = c.a(vm, 0); let x = if let Num(n) = v { n } else { vm.to_num(&v)? }; let f: fn(f64) -> f64 = $f; Ok(Num(f(x))) });)* } }
    one!("abs" f64::abs, "acos" f64::acos, "acosh" f64::acosh, "asin" f64::asin, "asinh" |x| if x == 0.0 || x.is_infinite() { x } else { x.asinh() }, "atan" f64::atan, "atanh" f64::atanh, "cbrt" f64::cbrt, "ceil" f64::ceil, "cos" f64::cos, "cosh" f64::cosh, "exp" f64::exp, "expm1" f64::exp_m1, "floor" f64::floor, "fround" |x| x as f32 as f64, "log" f64::ln, "log10" f64::log10, "log1p" f64::ln_1p, "log2" f64::log2,
        "sign" |x| if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { x }, "sin" f64::sin, "sinh" f64::sinh, "sqrt" f64::sqrt, "tan" f64::tan, "tanh" f64::tanh, "trunc" f64::trunc, "round" |x| if x.fract() == 0.0 || !x.is_finite() { x } else if (-0.5..0.0).contains(&x) { -0.0 } else { (x + 0.5).floor() - if (x + 0.5).floor() - x > 0.5 { 1.0 } else { 0.0 } });
    vm.method(m, "atan2", 2, |vm, c| { let (a, b) = (vm.to_num(&c.a(vm, 0))?, vm.to_num(&c.a(vm, 1))?); Ok(Num(a.atan2(b))) });
    vm.method(m, "pow", 2, |vm, c| { let (a, b) = (vm.to_num(&c.a(vm, 0))?, vm.to_num(&c.a(vm, 1))?); Ok(Num(super::vm::power(a, b))) });
    vm.method(m, "imul", 2, |vm, c| { let (a, b) = (vm.to_num(&c.a(vm, 0))?, vm.to_num(&c.a(vm, 1))?); Ok(Num(to_i32(a).wrapping_mul(to_i32(b)) as f64)) });
    vm.method(m, "clz32", 1, |vm, c| { let a = vm.to_num(&c.a(vm, 0))?; Ok(Num((to_i32(a) as u32).leading_zeros() as f64)) });
    vm.method(m, "max", 2, |vm, c| { let mut r = f64::NEG_INFINITY; for i in 0..c.n { let x = vm.to_num(&c.a(vm, i))?; if x.is_nan() || r.is_nan() { r = f64::NAN } else if x > r || x == 0.0 && r == 0.0 && !x.is_sign_negative() { r = x } } Ok(Num(r)) });
    vm.method(m, "min", 2, |vm, c| { let mut r = f64::INFINITY; for i in 0..c.n { let x = vm.to_num(&c.a(vm, i))?; if x.is_nan() || r.is_nan() { r = f64::NAN } else if x < r || x == 0.0 && r == 0.0 && x.is_sign_negative() { r = x } } Ok(Num(r)) });
    vm.method(m, "hypot", 2, |vm, c| { let mut s = 0.0f64; let mut inf = false; for i in 0..c.n { let x = vm.to_num(&c.a(vm, i))?; inf |= x.is_infinite(); s = s.hypot(x) } Ok(Num(if inf { f64::INFINITY } else { s })) });
    vm.method(m, "random", 0, |vm, _| Ok(Num(vm.random())));
}

// --- JSON -----------------------------------------------------------------

struct Json<'a> { s: &'a [u16], at: usize, depth: usize }
impl Json<'_> {
    fn bad<T>(&self, vm: &mut Vm) -> Res<T> { let m = match self.s.get(self.at) { Some(c) => format!("Unexpected token '{}', at position {} of JSON", String::from_utf16_lossy(&[*c]), self.at), None => "Unexpected end of JSON input".into() }; let e = vm.error(p::SyntaxError, &m); thrown(e) }
    fn space(&mut self) { while matches!(self.s.get(self.at), Some(32 | 9 | 10 | 13)) { self.at += 1 } }
    fn string(&mut self, vm: &mut Vm) -> Res<Str> {
        self.at += 1;
        let from = self.at;
        while self.s.get(self.at).is_some_and(|c| *c != 34 && *c != 92 && *c >= 32) { self.at += 1 }
        if self.s.get(self.at) == Some(&34) { self.at += 1; return Ok(Str::units(&self.s[from..self.at - 1])) }
        let mut out = self.s[from..self.at].to_vec();
        loop {
            let Some(&c) = self.s.get(self.at) else { return self.bad(vm) };
            if c < 32 { return self.bad(vm) }
            self.at += 1;
            if c == 34 { return Ok(Str::units(&out)) }
            if c != 92 { out.push(c); continue }
            let e = self.s.get(self.at).copied().unwrap_or(0);
            self.at += 1;
            out.push(match e as u8 { b'"' => 34, b'\\' => 92, b'/' => 47, b'b' => 8, b'f' => 12, b'n' => 10, b'r' => 13, b't' => 9, b'u' if e < 256 => { let mut v = 0u32; for _ in 0..4 { let Some(d) = self.s.get(self.at).and_then(|c| char::from_u32(*c as u32)).and_then(|c| c.to_digit(16)) else { return self.bad(vm) }; v = v * 16 + d; self.at += 1 } v as u16 } _ => { self.at -= 1; return self.bad(vm) } });
        }
    }
    fn value(&mut self, vm: &mut Vm) -> Res {
        self.space();
        self.depth += 1;
        if self.depth > 2000 { return vm.range_error("Maximum call stack size exceeded") }
        let Some(&c) = self.s.get(self.at) else { return self.bad(vm) };
        let r = match c as u8 {
            b'"' => Str(self.string(vm)?),
            b'{' => {
                self.at += 1;
                let o = vm.object();
                self.space();
                if self.s.get(self.at) == Some(&125) { self.at += 1 } else { loop {
                    self.space();
                    if self.s.get(self.at) != Some(&34) { return self.bad(vm) }
                    let n = self.string(vm)?;
                    self.space();
                    if self.s.get(self.at) != Some(&58) { return self.bad(vm) }
                    self.at += 1;
                    let v = self.value(vm)?;
                    let key = vm.names.key(&n);
                    vm.o(o).props.put(key, v, WEC);
                    self.space();
                    match self.s.get(self.at) { Some(44) => self.at += 1, Some(125) => { self.at += 1; break } _ => return self.bad(vm) }
                } }
                Obj(o)
            }
            b'[' => {
                self.at += 1;
                let mut v = vec![];
                self.space();
                if self.s.get(self.at) == Some(&93) { self.at += 1 } else { loop { v.push(self.value(vm)?); self.space(); match self.s.get(self.at) { Some(44) => self.at += 1, Some(93) => { self.at += 1; break } _ => return self.bad(vm) } } }
                vm.array(v)
            }
            b'-' | b'0'..=b'9' => {
                let from = self.at;
                let digit = |s: &Self| s.s.get(s.at).is_some_and(|c| (48..58).contains(c));
                if c == 45 { self.at += 1 }
                if self.s.get(self.at) == Some(&48) { self.at += 1 } else if digit(self) { while digit(self) { self.at += 1 } } else { return self.bad(vm) }
                if self.s.get(self.at) == Some(&46) { self.at += 1; if !digit(self) { return self.bad(vm) } while digit(self) { self.at += 1 } }
                if matches!(self.s.get(self.at), Some(101 | 69)) { self.at += 1; if matches!(self.s.get(self.at), Some(43 | 45)) { self.at += 1 } if !digit(self) { return self.bad(vm) } while digit(self) { self.at += 1 } }
                let t: String = self.s[from..self.at].iter().map(|c| *c as u8 as char).collect();
                Num(t.parse().unwrap_or(f64::NAN))
            }
            _ => { let rest = &self.s[self.at..]; let is = |w: &str| rest.len() >= w.len() && w.bytes().zip(rest).all(|(a, b)| a as u16 == *b); if is("true") { self.at += 4; Bool(true) } else if is("false") { self.at += 5; Bool(false) } else if is("null") { self.at += 4; Null } else { return self.bad(vm) } }
        };
        self.depth -= 1;
        Ok(r)
    }
}
pub fn json_parse(vm: &mut Vm, s: &Str) -> Res {
    let u = s.to_units();
    let mut j = Json { s: &u, at: 0, depth: 0 };
    let v = j.value(vm)?;
    j.space();
    if j.at < u.len() { return j.bad(vm) }
    Ok(v)
}
fn quote(s: &Str, out: &mut Vec<u16>) {
    out.push(34);
    let u = s.to_units();
    for (i, &c) in u.iter().enumerate() {
        let short = match c { 34 => 34, 92 => 92, 8 => 98, 12 => 102, 10 => 110, 13 => 114, 9 => 116, _ => 0 };
        let alone = (0xd800..0xe000).contains(&c) && !(c < 0xdc00 && u.get(i + 1).is_some_and(|n| (0xdc00..0xe000).contains(n)) || c >= 0xdc00 && i > 0 && (0xd800..0xdc00).contains(&u[i - 1]));
        if short > 0 { out.extend([92, short]) } else if c < 32 || alone { out.extend(format!("\\u{c:04x}").encode_utf16()) } else { out.push(c) }
    }
    out.push(34);
}
struct Writer { out: Vec<u16>, gap: Vec<u16>, pad: Vec<u16>, open: Vec<Id>, only: Option<Vec<Key>>, f: Val }
impl Writer {
    fn value(&mut self, vm: &mut Vm, on: &Val, key: Key, v: Val) -> Res<bool> {
        let mut v = v;
        if matches!(v, Obj(_) | Val::Big(_)) { let t = vm.get(&v, k::toJSON)?; if vm.callable(&t) { let n = Str(vm.names.str(key)); v = vm.call(&t, &v, &[n])? } }
        if let Obj(_) = self.f { let (f, n) = (self.f.clone(), Str(vm.names.str(key))); v = vm.call(&f, on, &[n, v])? }
        if let Obj(i) = v { if let Class::Prim(x) = &vm.r(i).class { v = match x { Num(_) => Num(vm.to_num(&v)?), Str(_) => Str(vm.to_str(&v)?), x => x.clone() } } }
        match &v {
            Null => self.out.extend("null".encode_utf16()), Bool(b) => self.out.extend(if *b { "true" } else { "false" }.encode_utf16()),
            Num(n) => self.out.extend(if n.is_finite() { num_text(*n) } else { "null".into() }.encode_utf16()),
            Str(s) => quote(s, &mut self.out),
            Val::Big(_) => return vm.type_error("Do not know how to serialize a BigInt"),
            Obj(i) if !vm.callable(&v) => {
                if self.open.contains(i) { return vm.type_error("Converting circular structure to JSON") }
                if self.open.len() > 2000 { return vm.range_error("Maximum call stack size exceeded") }
                self.open.push(*i);
                let old = self.pad.len();
                self.pad.extend_from_slice(&self.gap.clone());
                let list = vm.is_array(&v);
                self.out.push(if list { 91 } else { 123 });
                let mut any = false;
                let line = |w: &mut Self, any: bool| { if any { w.out.push(44) } if !w.gap.is_empty() { w.out.push(10); w.out.extend_from_slice(&w.pad.clone()) } };
                if list {
                    let n = len_of(vm, &v)?;
                    for x in 0..n { line(self, any); any = true; let e = vm.at(&v, x)?; if !self.value(vm, &v, Key::at(x as u32), e)? { self.out.extend("null".encode_utf16()) } }
                } else {
                    let keys = match &self.only { Some(l) => l.clone(), None => vm.listed(*i)? };
                    for key in keys {
                        let mark = self.out.len();
                        line(self, any);
                        quote(&vm.names.str(key), &mut self.out);
                        self.out.push(58);
                        if !self.gap.is_empty() { self.out.push(32) }
                        let e = vm.get(&v, key)?;
                        if self.value(vm, &v, key, e)? { any = true } else { self.out.truncate(mark) }
                    }
                }
                self.pad.truncate(old);
                if any && !self.gap.is_empty() { self.out.push(10); self.out.extend_from_slice(&self.pad.clone()) }
                self.out.push(if list { 93 } else { 125 });
                self.open.pop();
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
fn json(vm: &mut Vm, g: Id) {
    let j = vm.object();
    let key = vm.names.of("JSON");
    vm.hide(g, key, Obj(j));
    tag(vm, j, "JSON");
    vm.method(j, "parse", 2, |vm, c| {
        let s = vm.to_str(&c.a(vm, 0))?;
        let v = json_parse(vm, &s)?;
        let f = c.a(vm, 1);
        if !vm.callable(&f) { return Ok(v) }
        fn revive(vm: &mut Vm, on: &Val, key: Key, f: &Val) -> Res {
            let v = vm.get(on, key)?;
            if let Obj(i) = v { for x in vm.listed(i)? { let n = revive(vm, &v, x, f)?; if let Undef = n { vm.delete(i, x)?; } else { vm.init(i, x, n) } } }
            let n = Str(vm.names.str(key));
            vm.call(f, on, &[n, v])
        }
        let root = vm.object();
        vm.init(root, k::empty, v);
        revive(vm, &Obj(root), k::empty, &f)
    });
    vm.method(j, "stringify", 3, |vm, c| {
        let (v, f, s) = (c.a(vm, 0), c.a(vm, 1), c.a(vm, 2));
        let only = if vm.is_array(&f) { let mut o = vec![]; for x in vm.list(&f)? { let key = vm.to_key(&x)?; if !o.contains(&key) { o.push(key) } } Some(o) } else { None };
        let s = if let Obj(i) = s { if let Class::Prim(p) = &vm.r(i).class { p.clone() } else { Undef } } else { s };
        let gap = match &s { Num(n) => vec![32u16; n.clamp(0.0, 10.0) as usize], Str(s) => s.slice(0, 10).to_units(), _ => vec![] };
        let f = if vm.callable(&f) { f } else { Undef };
        let mut w = Writer { out: vec![], gap, pad: vec![], open: vec![], only, f };
        let on = vm.object();
        vm.init(on, k::empty, v.clone());
        Ok(if w.value(vm, &Obj(on), k::empty, v)? { Str(Str::units(&w.out)) } else { Undef })
    });
}

// --- Date -----------------------------------------------------------------

/// España peninsular, con sus cambios de hora.
pub fn madrid(ms: f64) -> i32 {
    if !ms.is_finite() { return 60 }
    let (y, ..) = civil((ms / 864e5).floor() as i64);
    let last_sunday = |m: i64| { let d = days(y, m, 31); d - (d + 4).rem_euclid(7) };
    let (a, b) = (last_sunday(2) as f64 * 864e5 + 36e5, last_sunday(9) as f64 * 864e5 + 36e5);
    if ms >= a && ms < b { 120 } else { 60 }
}
/// Días desde 1970 de una fecha; el mes puede salirse de 0 a 11.
pub fn days(y: i64, m: i64, d: i64) -> i64 {
    let (y, m) = (y + m.div_euclid(12), m.rem_euclid(12) + 1);
    let y = if m <= 2 { y - 1 } else { y };
    let e = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    e * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}
pub fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let e = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 2 } else { mp - 10 };
    (yoe + e * 400 + (m <= 1) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}
fn clip(t: f64) -> f64 { if t.is_finite() && t.abs() <= 8.64e15 { t.trunc() + 0.0 } else { f64::NAN } }
fn make(f: &[f64]) -> f64 {
    if f.iter().any(|x| !x.is_finite()) { return f64::NAN }
    let g = |i: usize, d: f64| f.get(i).map_or(d, |x| x.trunc());
    if g(0, 0.0).abs() > 4e5 || g(1, 0.0).abs() > 1e7 { return f64::NAN }
    (days(g(0, 1970.0) as i64, g(1, 0.0) as i64, 1) as f64 + g(2, 1.0) - 1.0) * 864e5 + g(3, 0.0) * 36e5 + g(4, 0.0) * 6e4 + g(5, 0.0) * 1e3 + g(6, 0.0)
}
fn to_utc(vm: &Vm, local: f64) -> f64 { if !local.is_finite() { return local } let g = local - (vm.zone)(local) as f64 * 6e4; local - (vm.zone)(g) as f64 * 6e4 }
fn to_local(vm: &Vm, t: f64) -> f64 { t + (vm.zone)(t) as f64 * 6e4 }
/// Año, mes, día, hora, minuto, segundo, milésimas y día de la semana.
fn fields(t: f64) -> [f64; 8] {
    let d = (t / 864e5).floor();
    let ms = t - d * 864e5;
    let (y, m, dd) = civil(d as i64);
    [y as f64, m as f64, dd as f64, (ms / 36e5).floor(), (ms / 6e4).floor() % 60.0, (ms / 1e3).floor() % 60.0, ms % 1e3, (d as i64 + 4).rem_euclid(7) as f64]
}
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const WEEK: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
fn date_parse(vm: &Vm, s: &str) -> f64 {
    let s = s.trim();
    let iso = || -> Option<f64> {
        let (sign, rest) = match s.as_bytes().first()? { b'+' => (1.0, &s[1..]), b'-' => (-1.0, &s[1..]), _ => (1.0, s) };
        let (date, time) = match rest.find(['T', 't', ' ']) { Some(i) => (&rest[..i], Some(&rest[i + 1..])), None => (rest, None) };
        let mut d = vec![];
        for x in date.split('-') { if x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit()) { return None } d.push(x.parse::<f64>().ok()?) }
        if d.len() > 3 || date.split('-').next()?.len() < 4 || d.get(1).is_some_and(|m| !(1.0..=12.0).contains(m)) || d.get(2).is_some_and(|m| !(1.0..=31.0).contains(m)) { return None }
        d[0] *= sign;
        let mut f = vec![d[0], d.get(1).map_or(0.0, |m| m - 1.0), d.get(2).copied().unwrap_or(1.0)];
        let Some(time) = time else { return Some(make(&f)) };
        let (clock, zone) = match time.find(['Z', 'z', '+', '-']) { Some(i) => (time[..i].trim(), Some(&time[i..])), None => (time.trim(), None) };
        let p: Vec<&str> = clock.split(':').collect();
        if p.len() < 2 || p.len() > 3 { return None }
        f.push(p[0].parse().ok()?);
        f.push(p[1].parse().ok()?);
        let sec: f64 = p.get(2).map_or(Ok(0.0), |x| x.parse()).ok()?;
        if f[3] > 24.0 || f[4] > 59.0 || sec >= 60.0 { return None }
        f.push(sec.trunc());
        f.push((sec.fract() * 1000.0 + 1e-6).floor());
        let t = make(&f);
        Some(match zone { None => to_utc(vm, t), Some("Z" | "z") => t, Some(z) => { let d: String = z[1..].chars().filter(char::is_ascii_digit).collect(); let n: f64 = d.parse().ok()?; let m = if d.len() > 2 { (n / 100.0).floor() * 60.0 + n % 100.0 } else { n * 60.0 }; t - if z.starts_with('-') { -m } else { m } * 6e4 } })
    };
    if let Some(t) = iso() { return clip(t) }
    // Formas sueltas: «Dec 28, 2026 10:00», «Mon, 28 Dec 2026 10:00:00 GMT+0100», «12/28/2026».
    let (mut y, mut m, mut d, mut clock, mut zone, mut pm) = (None, None, None, vec![], None, None);
    let clean = s.replace(',', " ");
    let clean = match clean.find('(') { Some(i) => clean[..i].to_owned(), None => clean };
    for w in clean.split_whitespace() {
        let l = w.to_ascii_lowercase();
        if w.contains(':') { for x in w.split(':') { clock.push(x.trim_end_matches(|c: char| c.is_ascii_alphabetic()).parse::<f64>().unwrap_or(f64::NAN)) } if l.ends_with("pm") { pm = Some(true) } if l.ends_with("am") { pm = Some(false) } continue }
        if l == "am" || l == "pm" { pm = Some(l == "pm"); continue }
        if l == "gmt" || l == "utc" || l == "z" { zone = Some(0.0); continue }
        let z = l.trim_start_matches("gmt").trim_start_matches("utc");
        if !clock.is_empty() && z.len() >= 5 && (z.starts_with('+') || z.starts_with('-')) { let n: f64 = z[1..].replace(':', "").parse().unwrap_or(f64::NAN); let v = (n / 100.0).floor() * 60.0 + n % 100.0; zone = Some(if z.starts_with('-') { -v } else { v }); continue }
        if let Some(i) = MONTHS.iter().position(|n| l.len() >= 3 && l.starts_with(&n.to_ascii_lowercase())) { m = Some(i as f64); continue }
        if w.contains('/') || w.contains('-') && w.as_bytes()[0].is_ascii_digit() { let p: Vec<f64> = w.split(['/', '-']).map(|x| x.parse().unwrap_or(f64::NAN)).collect(); if p.len() == 3 { if p[0] > 31.0 { y = Some(p[0]); m = Some(p[1] - 1.0); d = Some(p[2]) } else { m = Some(p[0] - 1.0); d = Some(p[1]); y = Some(p[2]) } } continue }
        if let Ok(n) = w.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.').parse::<f64>() { if d.is_none() && n <= 31.0 { d = Some(n) } else { y = Some(n) } } else if !WEEK.iter().any(|n| l.starts_with(&n.to_ascii_lowercase())) { return f64::NAN }
    }
    let (Some(mut y), Some(m)) = (y, m) else { return f64::NAN };
    if y < 50.0 { y += 2000.0 } else if y < 100.0 { y += 1900.0 }
    let g = |i: usize| clock.get(i).copied().unwrap_or(0.0);
    let h = match pm { Some(true) if g(0) < 12.0 => g(0) + 12.0, Some(false) if g(0) == 12.0 => 0.0, _ => g(0) };
    let t = make(&[y, m, d.unwrap_or(1.0), h, g(1), g(2)]);
    clip(match zone { Some(z) => t - z * 6e4, None => to_utc(vm, t) })
}
fn this_date(vm: &mut Vm, c: &Cx) -> Res<f64> { if let Obj(i) = c.this { if let Class::Date(t) = vm.r(i).class { return Ok(t) } } vm.type_error("this is not a Date object.") }
fn date_text(vm: &Vm, t: f64, what: u8) -> String {
    if t.is_nan() { return "Invalid Date".into() }
    let z = (vm.zone)(t);
    let f = fields(to_local(vm, t));
    let date = format!("{} {} {:02} {:04}", WEEK[f[7] as usize], MONTHS[f[1] as usize], f[2], f[0]);
    let time = format!("{:02}:{:02}:{:02} GMT{}{:02}{:02} ({})", f[3], f[4], f[5], if z < 0 { '-' } else { '+' }, z.abs() / 60, z.abs() % 60, match (vm.zone_name, z) { ("Europe/Madrid", 60) => "Central European Standard Time", ("Europe/Madrid", _) => "Central European Summer Time", (n, _) => n });
    match what { 0 => format!("{date} {time}"), 1 => date, _ => time }
}
fn dates(vm: &mut Vm, g: Id) {
    fn now() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64) }
    let pr = vm.proto(p::Date);
    let d = new_fn(vm, g, "Date", 7, Some(pr), |vm, c| {
        if let Undef = c.newt { return Ok(js(&date_text(vm, now(), 0))) }
        let t = match c.n {
            0 => now(),
            1 => { let v = c.a(vm, 0); let old = if let Obj(i) = v { if let Class::Date(t) = vm.r(i).class { Some(t) } else { None } } else { None }; match old { Some(t) => t, None => match vm.primitive(&v, 0)? { Str(s) => date_parse(vm, &s.text()), v => clip(vm.to_num(&v)?) } } }
            n => { let mut f = vec![]; for i in 0..n.min(7) { f.push(vm.to_num(&c.a(vm, i))?) } if (0.0..100.0).contains(&f[0].trunc()) { f[0] = 1900.0 + f[0].trunc() } clip(to_utc(vm, make(&f))) }
        };
        let up = vm.proto_for(Some(&c.newt), p::Date)?;
        Ok(Obj(vm.alloc(Some(up), Class::Date(t))))
    });
    vm.method(d, "now", 0, |_, _| Ok(Num(now())));
    vm.method(d, "parse", 1, |vm, c| { let s = vm.text(&c.a(vm, 0))?; Ok(Num(date_parse(vm, &s))) });
    vm.method(d, "UTC", 7, |vm, c| { let mut f = vec![]; for i in 0..c.n.min(7) { f.push(vm.to_num(&c.a(vm, i))?) } if f.is_empty() { return Ok(Num(f64::NAN)) } if (0.0..100.0).contains(&f[0].trunc()) { f[0] = 1900.0 + f[0].trunc() } Ok(Num(clip(make(&f)))) });
    for n in ["getTime", "valueOf"] { vm.method(pr, n, 0, |vm, c| Ok(Num(this_date(vm, c)?))); }
    macro_rules! part { ($($a:literal $b:literal $i:literal),*) => { $(
        vm.method(pr, $a, 0, |vm, c| { let t = this_date(vm, c)?; Ok(Num(if t.is_nan() { t } else { fields(to_local(vm, t))[$i] })) });
        vm.method(pr, $b, 0, |vm, c| { let t = this_date(vm, c)?; Ok(Num(if t.is_nan() { t } else { fields(t)[$i] })) });
    )* } }
    part!("getFullYear" "getUTCFullYear" 0, "getMonth" "getUTCMonth" 1, "getDate" "getUTCDate" 2, "getHours" "getUTCHours" 3, "getMinutes" "getUTCMinutes" 4, "getSeconds" "getUTCSeconds" 5, "getMilliseconds" "getUTCMilliseconds" 6, "getDay" "getUTCDay" 7);
    vm.method(pr, "getYear", 0, |vm, c| { let t = this_date(vm, c)?; Ok(Num(fields(to_local(vm, t))[0] - 1900.0)) });
    vm.method(pr, "getTimezoneOffset", 0, |vm, c| { let t = this_date(vm, c)?; Ok(Num(if t.is_nan() { t } else { -(vm.zone)(t) as f64 })) });
    fn change(vm: &mut Vm, c: &Cx, first: usize, most: usize, local: bool) -> Res {
        let t = this_date(vm, c)?;
        let mut new = vec![];
        for i in 0..c.n.min(most).max(1) { new.push(vm.to_num(&c.a(vm, i))?) }
        let base = if t.is_nan() { if first == 0 { 0.0 } else { return Ok(Num(t)) } } else if local { to_local(vm, t) } else { t };
        let mut f = fields(base);
        for (i, v) in new.into_iter().enumerate() { f[first + i] = v }
        let t = make(&f[..7]);
        let t = clip(if local { to_utc(vm, t) } else { t });
        if let Obj(i) = c.this { vm.o(i).class = Class::Date(t) }
        Ok(Num(t))
    }
    macro_rules! put { ($($a:literal $b:literal $i:literal $n:literal),*) => { $( vm.method(pr, $a, $n, |vm, c| change(vm, c, $i, $n, true)); vm.method(pr, $b, $n, |vm, c| change(vm, c, $i, $n, false)); )* } }
    put!("setFullYear" "setUTCFullYear" 0 3, "setMonth" "setUTCMonth" 1 2, "setDate" "setUTCDate" 2 1, "setHours" "setUTCHours" 3 4, "setMinutes" "setUTCMinutes" 4 3, "setSeconds" "setUTCSeconds" 5 2, "setMilliseconds" "setUTCMilliseconds" 6 1);
    vm.method(pr, "setTime", 1, |vm, c| { this_date(vm, c)?; let t = clip(vm.to_num(&c.a(vm, 0))?); if let Obj(i) = c.this { vm.o(i).class = Class::Date(t) } Ok(Num(t)) });
    vm.method(pr, "toISOString", 0, |vm, c| { let t = this_date(vm, c)?; if t.is_nan() { return vm.range_error("Invalid time value") } let f = fields(t); let y = if (0.0..=9999.0).contains(&f[0]) { format!("{:04}", f[0]) } else { format!("{}{:06}", if f[0] < 0.0 { '-' } else { '+' }, f[0].abs()) }; Ok(js(&format!("{y}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", f[1] + 1.0, f[2], f[3], f[4], f[5], f[6]))) });
    vm.method(pr, "toJSON", 1, |vm, c| { let v = vm.primitive(&c.this, 2)?; if matches!(v, Num(n) if !n.is_finite()) { return Ok(Null) } let f = vm.prop(&c.this, "toISOString")?; vm.call(&f, &c.this, &[]) });
    vm.method(pr, "toString", 0, |vm, c| { let t = this_date(vm, c)?; Ok(js(&date_text(vm, t, 0))) });
    vm.method(pr, "toDateString", 0, |vm, c| { let t = this_date(vm, c)?; Ok(js(&date_text(vm, t, 1))) });
    vm.method(pr, "toTimeString", 0, |vm, c| { let t = this_date(vm, c)?; Ok(js(&date_text(vm, t, 2))) });
    for n in ["toUTCString", "toGMTString"] { vm.method(pr, n, 0, |vm, c| { let t = this_date(vm, c)?; if t.is_nan() { return Ok(js("Invalid Date")) } let f = fields(t); Ok(js(&format!("{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT", WEEK[f[7] as usize], f[2], MONTHS[f[1] as usize], f[0], f[3], f[4], f[5]))) }); }
    let f = vm.native(k::toPrimitive, 1, |vm, c| { let h = c.a(vm, 0); let hint = if matches!(&h, Str(s) if s.is("number")) { [k::valueOf, k::toString] } else { [k::toString, k::valueOf] }; for x in hint { let f = vm.get(&c.this, x)?; if vm.callable(&f) { let r = vm.call(&f, &c.this, &[])?; if !matches!(r, Obj(_)) { return Ok(r) } } } vm.type_error("Cannot convert object to primitive value") });
    vm.o(pr).props.put(k::toPrimitive, Obj(f), C);
}

// --- RegExp ---------------------------------------------------------------

pub fn regexp(vm: &mut Vm, src: &Val, flags: &Val) -> Res {
    let (Str(s), Str(f)) = (src, flags) else { return vm.type_error("Invalid regular expression") };
    let r = match Regex::new(s, f) { Ok(r) => r, Err(m) => { let e = vm.error(p::SyntaxError, &format!("Invalid regular expression: /{}/{}: {m}", s.text(), f.text())); return thrown(e) } };
    let pr = vm.proto(p::RegExp);
    let i = vm.alloc(Some(pr), Class::RegExp(Rc::new(r)));
    vm.o(i).props.put(k::lastIndex, Num(0.0), W);
    Ok(Obj(i))
}
fn this_regex(vm: &mut Vm, v: &Val) -> Res<(Id, Rc<Regex>)> { if let Obj(i) = v { if let Class::RegExp(r) = &vm.r(*i).class { return Ok((*i, r.clone())) } } vm.type_error("Receiver is not a RegExp") }
fn run(vm: &mut Vm, i: Id, r: &Regex, s: &Str) -> Res<Option<Vec<i32>>> {
    let keep = r.global || r.sticky;
    let from = if keep { let v = vm.r(i).props.get(k::lastIndex).map_or(Num(0.0), |p| p.val.clone()); vm.to_len(&v)? } else { 0 };
    let got = if from > s.len() { None } else { r.exec(s, from, r.sticky).map_err(Err::Stop)? };
    if let Some(g) = &got { vm.last_match = Some((s.clone(), g.clone())) }
    if keep { let n = got.as_ref().map_or(0, |g| g[1]); vm.set(&Obj(i), k::lastIndex, Num(n as f64), true)? }
    Ok(got)
}
fn piece(s: &Str, m: &[i32], n: usize) -> Val { if m[n * 2] < 0 || m[n * 2 + 1] < 0 { Undef } else { Str(s.slice(m[n * 2] as usize, m[n * 2 + 1] as usize)) } }
fn groups(vm: &mut Vm, r: &Regex, s: &Str, m: &[i32]) -> Val {
    if r.names.is_empty() { return Undef }
    let o = vm.alloc(None, Class::Plain);
    for (n, i) in &r.names { let key = vm.names.of(n); let v = piece(s, m, *i); if !matches!(v, Undef) || vm.r(o).props.get(key).is_none() { vm.init(o, key, v) } }
    Obj(o)
}
fn hit(vm: &mut Vm, r: &Regex, s: &Str, m: &[i32]) -> Val {
    let v = vm.array((0..r.caps).map(|n| piece(s, m, n)).collect());
    let gr = groups(vm, r, s, m);
    let Obj(i) = v else { return Undef };
    vm.o(i).props.put(k::index, Num(m[0] as f64), WEC);
    vm.o(i).props.put(k::input, Str(s.clone()), WEC);
    vm.o(i).props.put(k::groups, gr, WEC);
    if r.indices {
        let mut l = vec![];
        for n in 0..r.caps { l.push(if m[n * 2] < 0 { Undef } else { vm.array(vec![Num(m[n * 2] as f64), Num(m[n * 2 + 1] as f64)]) }) }
        let l = vm.array(l);
        vm.o(i).props.put(k::indices, l, WEC);
    }
    v
}
/// `exec` cambiado por la página: hay que llamarlo.
fn custom(vm: &mut Vm, v: &Val) -> Res<Option<Val>> { let f = vm.get(v, k::exec)?; Ok(if matches!(&f, Obj(i) if matches!(vm.r(*i).class, Class::Native(_, n, ..) if n == k::exec)) { None } else { Some(f) }) }
fn exec_any(vm: &mut Vm, v: &Val, s: &Str) -> Res {
    if let Some(f) = custom(vm, v)? { if vm.callable(&f) { return vm.call(&f, v, &[Str(s.clone())]) } }
    let (i, r) = this_regex(vm, v)?;
    Ok(match run(vm, i, &r, s)? { Some(m) => hit(vm, &r, s, &m), None => Null })
}
fn step(s: &Str, i: usize, u: bool) -> usize { if u && matches!(s.at(i), Some(0xd800..=0xdbff)) && matches!(s.at(i + 1), Some(0xdc00..=0xdfff)) { i + 2 } else { i + 1 } }
fn regexps(vm: &mut Vm, g: Id) {
    let pr = vm.proto(p::RegExp);
    let ctor = new_fn(vm, g, "RegExp", 2, Some(pr), |vm, c| {
        let (a, f) = (c.a(vm, 0), c.a(vm, 1));
        let old = if let Obj(i) = a { if let Class::RegExp(r) = &vm.r(i).class { Some(r.clone()) } else { None } } else { None };
        if let (Undef, Some(_), Undef) = (&c.newt, &old, &f) { return Ok(a) }
        let src = match &old { Some(r) => r.source.clone(), None => if let Undef = a { Str::latin(b"") } else { vm.to_str(&a)? } };
        let src = if src.len() == 0 { Str::latin(b"(?:)") } else { src };
        let fl = if let Undef = f { old.map_or(vm.empty.clone(), |r| r.flags.clone()) } else { vm.to_str(&f)? };
        let r = regexp(vm, &Str(src), &Str(fl))?;
        if let (Obj(_), Obj(i)) = (&c.newt, &r) { let up = vm.proto_for(Some(&c.newt), p::RegExp)?; vm.o(*i).proto = Some(up) }
        Ok(r)
    });
    vm.getter(ctor, "[Symbol.species]", |_, c| Ok(c.this.clone()), None);
    // Restos de los primeros navegadores que aún se usan.
    fn part<const N: usize>(vm: &mut Vm, _: &Cx) -> Res { Ok(vm.last_match.clone().map_or(Str(vm.empty.clone()), |(s, m)| if N * 2 < m.len() && m[N * 2] >= 0 { piece(&s, &m, N) } else { Str(Str::latin(b"")) })) }
    fn side(vm: &mut Vm, after: bool) -> Res { Ok(vm.last_match.clone().map_or(Str(vm.empty.clone()), |(s, m)| Str(if after { s.slice(m[1] as usize, s.len()) } else { s.slice(0, m[0] as usize) }))) }
    let kept: [(&str, Native); 15] = [("$1", part::<1>), ("$2", part::<2>), ("$3", part::<3>), ("$4", part::<4>), ("$5", part::<5>), ("$6", part::<6>), ("$7", part::<7>), ("$8", part::<8>), ("$9", part::<9>), ("lastMatch", part::<0>), ("$&", part::<0>), ("leftContext", |vm, _| side(vm, false)), ("$`", |vm, _| side(vm, false)), ("rightContext", |vm, _| side(vm, true)), ("$'", |vm, _| side(vm, true))];
    for (n, f) in kept { vm.getter(ctor, n, f, None) }
    let e = vm.method(pr, "exec", 1, |vm, c| { let (i, r) = this_regex(vm, &c.this)?; let s = vm.to_str(&c.a(vm, 0))?; Ok(match run(vm, i, &r, &s)? { Some(m) => hit(vm, &r, &s, &m), None => Null }) });
    let _ = e;
    vm.method(pr, "test", 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; if custom(vm, &c.this)?.is_some() { let r = exec_any(vm, &c.this, &s)?; return Ok(Bool(!matches!(r, Null))) } let (i, r) = this_regex(vm, &c.this)?; Ok(Bool(run(vm, i, &r, &s)?.is_some())) });
    vm.method(pr, "toString", 0, |vm, c| { let (a, b) = (vm.get(&c.this, k::source)?, vm.get(&c.this, k::flags)?); let (a, b) = (vm.text(&a)?, vm.text(&b)?); Ok(js(&format!("/{a}/{b}"))) });
    vm.method(pr, "compile", 2, |vm, c| { let (a, b) = (vm.to_str(&c.a(vm, 0))?, c.a(vm, 1)); let b = if let Undef = b { vm.empty.clone() } else { vm.to_str(&b)? }; let n = regexp(vm, &Str(a), &Str(b))?; if let (Obj(me), Obj(n)) = (&c.this, n) { let Class::RegExp(r) = &vm.r(n).class else { return Ok(Undef) }; let r = r.clone(); vm.o(*me).class = Class::RegExp(r); vm.o(*me).props.put(k::lastIndex, Num(0.0), W) } Ok(c.this.clone()) });
    vm.getter(pr, "source", |vm, c| { if matches!(c.this, Obj(i) if i == vm.proto(p::RegExp)) { return Ok(js("(?:)")) } let (_, r) = this_regex(vm, &c.this)?; let t = r.source.text(); let mut o = String::new(); let (mut esc, mut cl) = (false, false); for ch in t.chars() { if !esc { match ch { '[' => cl = true, ']' => cl = false, '/' if !cl => o.push('\\'), _ => {} } } if ch == '\n' { if !esc { o.push('\\') } o.push('n'); esc = false; continue } esc = ch == '\\' && !esc; o.push(ch) } Ok(js(&o)) }, None);
    vm.getter(pr, "flags", |vm, c| { if let Obj(i) = c.this { if let Class::RegExp(r) = &vm.r(i).class { let mut f: Vec<char> = r.flags.text().chars().collect(); f.sort(); return Ok(js(&f.iter().collect::<String>())) } } Ok(js("")) }, None);
    macro_rules! flag { ($($n:literal $c:literal),*) => { $( vm.getter(pr, $n, |vm, c| { if matches!(c.this, Obj(i) if i == vm.proto(p::RegExp)) { return Ok(Undef) } let (_, r) = this_regex(vm, &c.this)?; Ok(Bool(r.flags.text().contains($c))) }, None); )* } }
    flag!("global" 'g', "ignoreCase" 'i', "multiline" 'm', "dotAll" 's', "unicode" 'u', "sticky" 'y', "hasIndices" 'd', "unicodeSets" 'v');
    let sym = |vm: &mut Vm, key: Key, len: u8, f: Native| { let i = vm.native(key, len, f); vm.o(pr).props.put(key, Obj(i), WC) };
    sym(vm, k::match_, 1, |vm, c| {
        let s = vm.to_str(&c.a(vm, 0))?;
        let fl = vm.get(&c.this, k::flags)?;
        let fl = vm.text(&fl)?;
        if !fl.contains('g') { return exec_any(vm, &c.this, &s) }
        vm.set(&c.this, k::lastIndex, Num(0.0), true)?;
        let mut out = vec![];
        let own = custom(vm, &c.this)?.is_some();
        loop {
            let (t, end) = if own { let r = exec_any(vm, &c.this, &s)?; if let Null = r { break } let t = vm.at(&r, 0)?; (vm.to_str(&t)?, None) } else { let (i, r) = this_regex(vm, &c.this)?; let Some(m) = run(vm, i, &r, &s)? else { break }; (s.slice(m[0] as usize, m[1] as usize), Some(m[1] as usize)) };
            if t.len() == 0 { let at = match end { Some(e) => e, None => { let l = vm.get(&c.this, k::lastIndex)?; vm.to_len(&l)? } }; let n = step(&s, at, fl.contains(['u', 'v'])); vm.set(&c.this, k::lastIndex, Num(n as f64), true)? }
            out.push(Str(t));
        }
        Ok(if out.is_empty() { Null } else { vm.array(out) })
    });
    sym(vm, k::search, 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; let old = vm.get(&c.this, k::lastIndex)?; vm.set(&c.this, k::lastIndex, Num(0.0), true)?; let r = exec_any(vm, &c.this, &s)?; vm.set(&c.this, k::lastIndex, old, true)?; if let Null = r { Ok(Num(-1.0)) } else { vm.get(&r, k::index) } });
    sym(vm, k::replace, 2, |vm, c| {
        let s = vm.to_str(&c.a(vm, 0))?;
        let to = c.a(vm, 1);
        let f = vm.callable(&to);
        let tpl = if f { vm.empty.clone() } else { vm.to_str(&to)? };
        let fl = vm.get(&c.this, k::flags)?;
        let fl = vm.text(&fl)?;
        let all = fl.contains('g');
        if all { vm.set(&c.this, k::lastIndex, Num(0.0), true)? }
        let own = custom(vm, &c.this)?.is_some();
        // Cada acierto: dónde, cuánto, grupos y nombres.
        let mut hits: Vec<(usize, usize, Vec<Val>, Val)> = vec![];
        loop {
            let (at, len, caps, gr);
            if own {
                let r = exec_any(vm, &c.this, &s)?;
                if let Null = r { break }
                let n = len_of(vm, &r)?;
                let mut l = vec![];
                for i in 1..n { l.push(vm.at(&r, i)?) }
                let (t, x) = (vm.at(&r, 0)?, vm.get(&r, k::index)?);
                (at, len, caps, gr) = ((vm.to_len(&x)?).min(s.len()), vm.to_str(&t)?.len(), l, vm.get(&r, k::groups)?);
            } else {
                let (i, r) = this_regex(vm, &c.this)?;
                let Some(m) = run(vm, i, &r, &s)? else { break };
                (at, len, caps, gr) = (m[0] as usize, (m[1] - m[0]) as usize, (1..r.caps).map(|n| piece(&s, &m, n)).collect(), groups(vm, &r, &s, &m));
            }
            hits.push((at, len, caps, gr));
            if !all { break }
            if len == 0 { let l = vm.get(&c.this, k::lastIndex)?; let l = vm.to_len(&l)?; let n = step(&s, l, fl.contains(['u', 'v'])); vm.set(&c.this, k::lastIndex, Num(n as f64), true)? }
        }
        let (mut out, mut last) = (vm.empty.clone(), 0);
        for (at, len, caps, gr) in hits {
            let r = if f {
                let mut a = vec![Str(s.slice(at, at + len))];
                a.extend(caps);
                a.push(Num(at as f64));
                a.push(Str(s.clone()));
                if !matches!(gr, Undef) { a.push(gr) }
                let r = vm.call(&to, &Undef, &a)?;
                vm.to_str(&r)?
            } else { expand(vm, &tpl, &s, at, len, &caps, &gr)? };
            if at >= last { out = out.concat(&s.slice(last, at)).concat(&r); last = at + len }
        }
        Ok(Str(out.concat(&s.slice(last, s.len()))))
    });
    sym(vm, k::split, 2, |vm, c| {
        let s = vm.to_str(&c.a(vm, 0))?;
        let lim = c.a(vm, 1);
        let lim = if let Undef = lim { usize::MAX } else { to_i32(vm.to_num(&lim)?) as u32 as usize };
        let (_, r) = this_regex(vm, &c.this)?;
        let mut out = vec![];
        if lim == 0 { return Ok(vm.array(out)) }
        if s.len() == 0 { return Ok(if r.exec(&s, 0, true).map_err(Err::Stop)?.is_some() { vm.array(vec![]) } else { vm.array(vec![Str(s)]) }) }
        let (mut last, mut at) = (0, 0);
        while at < s.len() {
            let Some(m) = r.exec(&s, at, false).map_err(Err::Stop)? else { break };
            let (a, b) = (m[0] as usize, m[1] as usize);
            if b == a && (a >= s.len() || a == last) { if a >= s.len() { break } at = step(&s, at.max(a), r.flags.text().contains('u')); if a == last && b == last { if a < at && a > last { } continue } }
            if a >= s.len() { break }
            out.push(Str(s.slice(last, a)));
            if out.len() >= lim { return Ok(vm.array(out)) }
            for n in 1..r.caps { out.push(piece(&s, &m, n)); if out.len() >= lim { return Ok(vm.array(out)) } }
            last = b;
            at = if b == a { step(&s, b, false) } else { b };
        }
        out.push(Str(s.slice(last, s.len())));
        Ok(vm.array(out))
    });
}

// --- Map, Set y sus versiones débiles -------------------------------------

fn maps(vm: &mut Vm, g: Id) {
    fn table<'a>(vm: &'a mut Vm, c: &Cx, map: bool, weak: bool) -> Option<&'a mut Table> { let Obj(i) = c.this else { return None }; match &mut vm.o(i).class { Class::Map(t) if map && t.weak == weak => Some(t), Class::Set(t) if !map && t.weak == weak => Some(t), _ => None } }
    macro_rules! t { ($vm:expr, $c:expr, $m:literal, $w:literal) => { match table($vm, $c, $m, $w) { Some(t) => t, None => return $vm.type_error("Method called on incompatible receiver") } } }
    fn build(vm: &mut Vm, c: &Cx, kind: usize, map: bool, weak: bool) -> Res {
        if let Undef = c.newt { return vm.type_error("Constructor requires 'new'") }
        let up = vm.proto_for(Some(&c.newt), kind)?;
        let t = Box::new(Table { weak, ..Table::default() });
        let o = Obj(vm.alloc(Some(up), if map { Class::Map(t) } else { Class::Set(t) }));
        let from = c.a(vm, 0);
        if !from.nullish() {
            let add = vm.prop(&o, if map { "set" } else { "add" })?;
            let easy = matches!(&add, Obj(i) if matches!(vm.r(*i).class, Class::Native(..)));
            if !vm.callable(&add) { return vm.type_error("The method that adds values is not a function") }
            vm.each(&from, &mut |vm, x| {
                let a = if map { if !matches!(x, Obj(_)) { return vm.type_error("Iterator value is not an entry object") } vec![vm.at(&x, 0)?, vm.at(&x, 1)?] } else { vec![x] };
                if let (true, false, Obj(i)) = (easy, weak, &o) { let (key, v) = (a[0].clone(), a.get(1).cloned().unwrap_or(a[0].clone())); if let Class::Map(t) | Class::Set(t) = &mut vm.o(*i).class { t.set(key, v) } } else { vm.call(&add, &o, &a)?; }
                Ok(())
            })?;
        }
        Ok(o)
    }
    fn walks(vm: &mut Vm, c: &Cx, kind: u8) -> Res { let w = vm.proto(p::Walk); Ok(Obj(vm.alloc(Some(w), Class::Walk(c.this.clone(), 0, kind)))) }
    let (m, s, wm, ws) = (vm.proto(p::Map), vm.proto(p::Set), vm.proto(p::WeakMap), vm.proto(p::WeakSet));
    new_fn(vm, g, "Map", 0, Some(m), |vm, c| build(vm, c, p::Map, true, false));
    new_fn(vm, g, "Set", 0, Some(s), |vm, c| build(vm, c, p::Set, false, false));
    new_fn(vm, g, "WeakMap", 0, Some(wm), |vm, c| build(vm, c, p::WeakMap, true, true));
    new_fn(vm, g, "WeakSet", 0, Some(ws), |vm, c| build(vm, c, p::WeakSet, false, true));
    vm.method(m, "get", 1, |vm, c| { let key = c.a(vm, 0); Ok(t!(vm, c, true, false).get(&key).cloned().unwrap_or(Undef)) });
    vm.method(m, "set", 2, |vm, c| { let (a, b) = (c.a(vm, 0), c.a(vm, 1)); t!(vm, c, true, false).set(a, b); Ok(c.this.clone()) });
    vm.method(m, "has", 1, |vm, c| { let key = c.a(vm, 0); Ok(Bool(t!(vm, c, true, false).get(&key).is_some())) });
    vm.method(m, "delete", 1, |vm, c| { let key = c.a(vm, 0); Ok(Bool(t!(vm, c, true, false).delete(&key))) });
    vm.method(m, "clear", 0, |vm, c| { t!(vm, c, true, false).clear(); Ok(Undef) });
    vm.getter(m, "size", |vm, c| Ok(Num(t!(vm, c, true, false).by.len() as f64)), None);
    vm.method(m, "keys", 0, |vm, c| walks(vm, c, 3));
    vm.method(m, "values", 0, |vm, c| walks(vm, c, 4));
    let e = vm.method(m, "entries", 0, |vm, c| walks(vm, c, 5));
    vm.hide(m, k::iterator, Obj(e));
    vm.method(s, "add", 1, |vm, c| { let a = c.a(vm, 0); t!(vm, c, false, false).set(a.clone(), a); Ok(c.this.clone()) });
    vm.method(s, "has", 1, |vm, c| { let key = c.a(vm, 0); Ok(Bool(t!(vm, c, false, false).get(&key).is_some())) });
    vm.method(s, "delete", 1, |vm, c| { let key = c.a(vm, 0); Ok(Bool(t!(vm, c, false, false).delete(&key))) });
    vm.method(s, "clear", 0, |vm, c| { t!(vm, c, false, false).clear(); Ok(Undef) });
    vm.getter(s, "size", |vm, c| Ok(Num(t!(vm, c, false, false).by.len() as f64)), None);
    let v = vm.method(s, "values", 0, |vm, c| walks(vm, c, 3));
    let keys = vm.names.of("keys");
    vm.hide(s, keys, Obj(v));
    vm.hide(s, k::iterator, Obj(v));
    vm.method(s, "entries", 0, |vm, c| walks(vm, c, 5));
    fn weak_key(vm: &mut Vm, v: &Val) -> Res<()> { if matches!(v, Obj(_) | Sym(_)) { Ok(()) } else { vm.type_error("Invalid value used as weak map key") } }
    vm.method(wm, "get", 1, |vm, c| { let key = c.a(vm, 0); Ok(t!(vm, c, true, true).get(&key).cloned().unwrap_or(Undef)) });
    vm.method(wm, "set", 2, |vm, c| { let (a, b) = (c.a(vm, 0), c.a(vm, 1)); weak_key(vm, &a)?; t!(vm, c, true, true).set(a, b); Ok(c.this.clone()) });
    vm.method(wm, "has", 1, |vm, c| { let key = c.a(vm, 0); Ok(Bool(t!(vm, c, true, true).get(&key).is_some())) });
    vm.method(wm, "delete", 1, |vm, c| { let key = c.a(vm, 0); Ok(Bool(t!(vm, c, true, true).delete(&key))) });
    vm.method(ws, "add", 1, |vm, c| { let a = c.a(vm, 0); weak_key(vm, &a)?; t!(vm, c, false, true).set(a, Undef); Ok(c.this.clone()) });
    vm.method(ws, "has", 1, |vm, c| { let key = c.a(vm, 0); Ok(Bool(t!(vm, c, false, true).get(&key).is_some())) });
    vm.method(ws, "delete", 1, |vm, c| { let key = c.a(vm, 0); Ok(Bool(t!(vm, c, false, true).delete(&key))) });
    for (i, n) in [(m, "Map"), (s, "Set"), (wm, "WeakMap"), (ws, "WeakSet")] { tag(vm, i, n) }
    let r = vm.proto(p::WeakRef);
    new_fn(vm, g, "WeakRef", 1, Some(r), |vm, c| { let up = vm.proto_for(Some(&c.newt), p::WeakRef)?; let v = c.a(vm, 0); Ok(Obj(vm.alloc(Some(up), Class::WeakRef(v)))) });
    vm.method(r, "deref", 0, |vm, c| { let Obj(i) = c.this else { return Ok(Undef) }; if let Class::WeakRef(v) = &vm.r(i).class { let v = v.clone(); vm.held.push(v.clone()); return Ok(v) } vm.type_error("not a WeakRef") });
    tag(vm, r, "WeakRef");
}

// --- Promise, generadores, Proxy ------------------------------------------

fn promises(vm: &mut Vm, g: Id) {
    let pr = vm.proto(p::Promise);
    let f = new_fn(vm, g, "Promise", 1, Some(pr), |vm, c| {
        if let Undef = c.newt { return vm.type_error("Promise constructor cannot be invoked without 'new'") }
        let f = c.a(vm, 0);
        if !vm.callable(&f) { let t = vm.quick_text(&f); return vm.type_error(&format!("Promise resolver {t} is not a function")) }
        let up = vm.proto_for(Some(&c.newt), p::Promise)?;
        let i = vm.promise();
        vm.o(i).proto = Some(up);
        let (a, b) = vm.settlers(i);
        match vm.call(&f, &Undef, &[a, b.clone()]) { Err(Err::Throw(e)) => { vm.call(&b, &Undef, &[e])?; } r => { r?; } }
        Ok(Obj(i))
    });
    vm.method(f, "resolve", 1, |vm, c| {
        let v = c.a(vm, 0);
        let pp = Obj(vm.proto(p::Promise));
        let mine = vm.get(&pp, k::constructor)?;
        if c.this.strict(&mine) || !matches!(c.this, Obj(_)) { return Ok(Obj(vm.promise_of(&v)?)) }
        let i = vm.promise();
        let up = vm.proto_for(Some(&c.this), p::Promise)?;
        vm.o(i).proto = Some(up);
        vm.resolve(i, v);
        Ok(Obj(i))
    });
    vm.method(f, "reject", 1, |vm, c| { let v = c.a(vm, 0); let i = vm.promise(); if let Obj(_) = c.this { let up = vm.proto_for(Some(&c.this), p::Promise)?; vm.o(i).proto = Some(up) } vm.settle(i, false, v); Ok(Obj(i)) });
    vm.method(pr, "then", 2, |vm, c| {
        let Obj(i) = c.this else { return vm.type_error("Method Promise.prototype.then called on incompatible receiver") };
        if !matches!(vm.r(i).class, Class::Promise(_)) { return vm.type_error("Method Promise.prototype.then called on incompatible receiver") }
        let n = vm.promise();
        let up = vm.r(i).proto;
        vm.o(n).proto = up;
        let (good, bad) = (c.a(vm, 0), c.a(vm, 1));
        vm.react(i, React::Call { good, bad, next: Some(n) });
        Ok(Obj(n))
    });
    tag(vm, pr, "Promise");
}
fn generators(vm: &mut Vm, _: Id) {
    let g = vm.proto(p::Generator);
    fn step(vm: &mut Vm, c: &Cx, mode: u8) -> Res {
        let Obj(i) = c.this else { return vm.type_error("next method called on incompatible receiver") };
        if !matches!(&vm.r(i).class, Class::Paused(p) if p.kind == 0) { return vm.type_error("next method called on incompatible receiver") }
        let v = c.a(vm, 0);
        vm.raw = false;
        let v = vm.resume(i, mode, v)?;
        if std::mem::take(&mut vm.raw) { return Ok(v) }
        let done = matches!(&vm.r(i).class, Class::Paused(p) if p.done);
        Ok(vm.result(v, done))
    }
    vm.method(g, "next", 1, |vm, c| step(vm, c, 0));
    vm.method(g, "throw", 1, |vm, c| step(vm, c, 1));
    vm.method(g, "return", 1, |vm, c| step(vm, c, 2));
    tag(vm, g, "Generator");
    let a = vm.proto(p::AsyncGenerator);
    fn ask(vm: &mut Vm, c: &Cx, mode: u8) -> Res { let Obj(i) = c.this else { return vm.type_error("next method called on incompatible receiver") }; let v = c.a(vm, 0); vm.agen_ask(i, mode, v) }
    vm.method(a, "next", 1, |vm, c| ask(vm, c, 0));
    vm.method(a, "throw", 1, |vm, c| ask(vm, c, 1));
    vm.method(a, "return", 1, |vm, c| ask(vm, c, 2));
    tag(vm, a, "AsyncGenerator");
    let it = vm.proto(p::Iterator);
    let f = vm.native(k::iterator, 0, |_, c| Ok(c.this.clone()));
    vm.hide(it, k::iterator, Obj(f));
    let ai = vm.proto(p::AsyncIterator);
    let f = vm.native(k::asyncIterator, 0, |_, c| Ok(c.this.clone()));
    vm.hide(ai, k::asyncIterator, Obj(f));
    let (gf, af) = (vm.proto(p::GenFunction), vm.proto(p::AsyncGenFunction));
    vm.o(gf).props.put(k::prototype, Obj(g), C);
    vm.o(af).props.put(k::prototype, Obj(a), C);
}
fn proxies(vm: &mut Vm, g: Id) {
    fn make(vm: &mut Vm, c: &Cx) -> Res {
        let (t, h) = (c.a(vm, 0), c.a(vm, 1));
        if !matches!((&t, &h), (Obj(_), Obj(_))) { return vm.type_error("Cannot create proxy with a non-object as target or handler") }
        let (f, n) = (vm.callable(&t), vm.is_ctor(&t));
        Ok(Obj(vm.alloc(None, Class::Proxy(t, h, f, n))))
    }
    let f = new_fn(vm, g, "Proxy", 2, None, |vm, c| { if let Undef = c.newt { return vm.type_error("Constructor Proxy requires 'new'") } make(vm, c) });
    vm.method(f, "revocable", 2, |vm, c| {
        let px = make(vm, c)?;
        let r = vm.native(k::empty, 0, |vm, c| { if let Some(Obj(i)) = vm.r(c.me).props.get(k::value).map(|p| p.val.clone()) { if let Class::Proxy(t, h, ..) = &mut vm.o(i).class { *t = Null; *h = Null } } Ok(Undef) });
        vm.o(r).props.put(k::value, px.clone(), 0);
        let o = vm.object();
        vm.put(o, "proxy", px);
        vm.put(o, "revoke", Obj(r));
        Ok(Obj(o))
    });
    let r = vm.object();
    let key = vm.names.of("Reflect");
    vm.hide(g, key, Obj(r));
    tag(vm, r, "Reflect");
    fn on(vm: &mut Vm, c: &Cx) -> Res<Id> { let v = c.a(vm, 0); need_obj(vm, &v, "Reflect method") }
    vm.method(r, "get", 2, |vm, c| { let o = on(vm, c)?; let key = vm.to_key(&c.a(vm, 1))?; let this = if c.n > 2 { c.a(vm, 2) } else { Obj(o) }; vm.get_from(o, key, &this) });
    vm.method(r, "set", 3, |vm, c| { let o = on(vm, c)?; let key = vm.to_key(&c.a(vm, 1))?; let this = if c.n > 3 { c.a(vm, 3) } else { Obj(o) }; let v = c.a(vm, 2); Ok(Bool(vm.set_on(o, key, v, &this)?)) });
    vm.method(r, "has", 2, |vm, c| { let o = on(vm, c)?; let key = vm.to_key(&c.a(vm, 1))?; Ok(Bool(vm.has(o, key)?)) });
    vm.method(r, "deleteProperty", 2, |vm, c| { let o = on(vm, c)?; let key = vm.to_key(&c.a(vm, 1))?; Ok(Bool(vm.delete(o, key)?)) });
    vm.method(r, "ownKeys", 1, |vm, c| { let o = on(vm, c)?; let ks = vm.keys(o)?; let v = ks.iter().map(|x| vm.names.val(*x)).collect(); Ok(vm.array(v)) });
    vm.method(r, "getPrototypeOf", 1, |vm, c| { let o = on(vm, c)?; Ok(vm.proto_of(o)?.map_or(Null, Obj)) });
    vm.method(r, "setPrototypeOf", 2, |vm, c| { let o = on(vm, c)?; let up = c.a(vm, 1).obj(); Ok(Bool(vm.set_proto(o, up)?)) });
    vm.method(r, "isExtensible", 1, |vm, c| { let o = on(vm, c)?; Ok(Bool(!vm.r(o).fixed)) });
    vm.method(r, "preventExtensions", 1, |vm, c| { let o = on(vm, c)?; vm.wake(o); vm.o(o).fixed = true; Ok(Bool(true)) });
    vm.method(r, "getOwnPropertyDescriptor", 2, |vm, c| { let o = on(vm, c)?; let key = vm.to_key(&c.a(vm, 1))?; Ok(match vm.own(o, key)? { Some(d) => vm.from_descriptor(&d, 15), None => Undef }) });
    vm.method(r, "defineProperty", 3, |vm, c| { let o = on(vm, c)?; let key = vm.to_key(&c.a(vm, 1))?; let d = c.a(vm, 2); let d = need_obj(vm, &d, "Reflect.defineProperty")?; let (mut pr, has) = vm.descriptor(d)?; pr.key = key; Ok(Bool(vm.define(o, pr, has)?)) });
    vm.method(r, "apply", 3, |vm, c| { let (f, t, l) = (c.a(vm, 0), c.a(vm, 1), c.a(vm, 2)); let a = vm.list(&l)?; vm.call(&f, &t, &a) });
    vm.method(r, "construct", 2, |vm, c| { let (f, l) = (c.a(vm, 0), c.a(vm, 1)); let a = vm.list(&l)?; let t = if c.n > 2 { c.a(vm, 2) } else { f.clone() }; if !vm.is_ctor(&t) { return vm.type_error("newTarget is not a constructor") } vm.construct(&f, &a, &t) });
}

// --- Búferes --------------------------------------------------------------

fn buffers(vm: &mut Vm, g: Id) {
    let bp = vm.proto(p::Buffer);
    let b = new_fn(vm, g, "ArrayBuffer", 1, Some(bp), |vm, c| {
        if let Undef = c.newt { return vm.type_error("Constructor ArrayBuffer requires 'new'") }
        let n = vm.to_int(&c.a(vm, 0))?;
        if !(0.0..=5e8).contains(&n) { return vm.range_error("Array buffer allocation failed") }
        let up = vm.proto_for(Some(&c.newt), p::Buffer)?;
        Ok(Obj(vm.alloc(Some(up), Class::Buffer(Rc::new(std::cell::RefCell::new(vec![0; n as usize]))))))
    });
    vm.method(b, "isView", 1, |vm, c| Ok(Bool(matches!(c.a(vm, 0), Obj(i) if matches!(vm.r(i).class, Class::Typed(..) | Class::View(..))))));
    fn bytes(vm: &mut Vm, v: &Val) -> Res<Rc<std::cell::RefCell<Vec<u8>>>> { if let Obj(i) = v { if let Some(b) = vm.buffer(*i) { return Ok(b) } } vm.type_error("Receiver is not an ArrayBuffer") }
    vm.getter(bp, "byteLength", |vm, c| Ok(Num(bytes(vm, &c.this)?.borrow().len() as f64)), None);
    vm.method(bp, "slice", 2, |vm, c| { let b = bytes(vm, &c.this)?; let n = b.borrow().len(); let (x, y) = (rel(vm, &c.a(vm, 0), n, 0)?, rel(vm, &c.a(vm, 1), n, n)?); let v = b.borrow()[x..y.max(x)].to_vec(); let up = vm.proto(p::Buffer); Ok(Obj(vm.alloc(Some(up), Class::Buffer(Rc::new(std::cell::RefCell::new(v)))))) });
    vm.method(bp, "resize", 1, |vm, c| { let b = bytes(vm, &c.this)?; let n = vm.to_len(&c.a(vm, 0))?; if n > 500_000_000 { return vm.range_error("Invalid length") } b.borrow_mut().resize(n, 0); Ok(Undef) });
    tag(vm, bp, "ArrayBuffer");
    // Tipo general, del que cuelgan los once.
    let tp = vm.proto(p::Typed);
    let hidden = vm.object();
    let base = new_fn(vm, hidden, "TypedArray", 0, Some(tp), |vm, _| vm.type_error("Abstract class TypedArray not directly constructable"));
    fn typed(vm: &mut Vm, v: &Val) -> Res<(Id, Id, Kind, usize, usize)> { if let Obj(i) = v { if let Class::Typed(b, kind, off, _) = vm.r(*i).class { return Ok((*i, b, kind, off, vm.typed_len(*i))) } } vm.type_error("this is not a typed array.") }
    vm.getter(tp, "buffer", |vm, c| Ok(Obj(typed(vm, &c.this)?.1)), None);
    vm.getter(tp, "byteOffset", |vm, c| Ok(Num(typed(vm, &c.this)?.3 as f64)), None);
    vm.getter(tp, "byteLength", |vm, c| { let t = typed(vm, &c.this)?; Ok(Num((t.4 * t.2.size()) as f64)) }, None);
    vm.getter(tp, "length", |vm, c| Ok(Num(typed(vm, &c.this)?.4 as f64)), None);
    let key = Rc::new((Obj(vm.native(k::toStringTag, 0, |vm, c| Ok(match &c.this { Obj(i) => match vm.r(*i).class { Class::Typed(_, kind, ..) => js(kind.name()), _ => Undef }, _ => Undef }))), Undef));
    vm.o(tp).props.put(k::toStringTag, Pair(key), C);
    pub fn new_typed(vm: &mut Vm, kind: Kind, n: usize) -> Id { let bp = vm.proto(p::Buffer); let b = vm.alloc(Some(bp), Class::Buffer(Rc::new(std::cell::RefCell::new(vec![0; n * kind.size()])))); let up = vm.proto(p::Typed0 + Kind::ALL.iter().position(|x| *x == kind).unwrap_or(0)); vm.alloc(Some(up), Class::Typed(b, kind, 0, Some(n))) }
    vm.method(tp, "subarray", 2, |vm, c| { let (_, b, kind, off, n) = typed(vm, &c.this)?; let (x, y) = (rel(vm, &c.a(vm, 0), n, 0)?, rel(vm, &c.a(vm, 1), n, n)?); let up = vm.r(c.this.obj().unwrap_or(0)).proto; Ok(Obj(vm.alloc(up, Class::Typed(b, kind, off + x * kind.size(), Some(y.max(x) - x))))) });
    vm.method(tp, "slice", 2, |vm, c| { let (_, b, kind, off, n) = typed(vm, &c.this)?; let (x, y) = (rel(vm, &c.a(vm, 0), n, 0)?, rel(vm, &c.a(vm, 1), n, n)?); let y = y.max(x); let o = new_typed(vm, kind, y - x); if let (Some(src), Class::Typed(d, ..)) = (vm.buffer(b), &vm.r(o).class) { if let Some(d) = vm.buffer(*d) { let s = src.borrow()[off + x * kind.size()..off + y * kind.size()].to_vec(); d.borrow_mut().copy_from_slice(&s) } } Ok(Obj(o)) });
    vm.method(tp, "set", 1, |vm, c| {
        let (i, b, kind, off, n) = typed(vm, &c.this)?;
        let v = c.a(vm, 0);
        let at = vm.to_int(&c.a(vm, 1))?;
        if at < 0.0 { return vm.range_error("offset is out of bounds") }
        let at = at as usize;
        if let Obj(s) = v { if let Class::Typed(sb, sk, so, _) = vm.r(s).class { let m = vm.typed_len(s); if at + m > n { return vm.range_error("offset is out of bounds") } if sk == kind { let data = vm.buffer(sb).map(|b| b.borrow()[so..so + m * sk.size()].to_vec()).unwrap_or_default(); if let Some(d) = vm.buffer(b) { d.borrow_mut()[off + at * kind.size()..off + (at + m) * kind.size()].copy_from_slice(&data) } return Ok(Undef) } } }
        let l = if let Obj(s) = v { if let Class::Typed(..) = vm.r(s).class { (0..vm.typed_len(s)).filter_map(|x| vm.typed_get(s, x)).collect() } else { vm.list(&v)? } } else { vec![] };
        if at + l.len() > n { return vm.range_error("offset is out of bounds") }
        for (x, v) in l.iter().enumerate() { vm.typed_set(i, at + x, v)? }
        Ok(Undef)
    });
    vm.method(tp, "fill", 1, |vm, c| { let (i, b, kind, off, n) = typed(vm, &c.this)?; let (x, y) = (rel(vm, &c.a(vm, 1), n, 0)?, rel(vm, &c.a(vm, 2), n, n)?); let v = c.a(vm, 0); if x < y { vm.typed_set(i, x, &v)?; if let Some(b) = vm.buffer(b) { let s = kind.size(); let one = b.borrow()[off + x * s..off + (x + 1) * s].to_vec(); for chunk in b.borrow_mut()[off + x * s..off + y * s].chunks_exact_mut(s) { chunk.copy_from_slice(&one) } } } Ok(c.this.clone()) });
    fn walks(vm: &mut Vm, c: &Cx, kind: u8) -> Res { typed(vm, &c.this)?; let w = vm.proto(p::Walk); Ok(Obj(vm.alloc(Some(w), Class::Walk(c.this.clone(), 0, kind)))) }
    vm.method(tp, "keys", 0, |vm, c| walks(vm, c, 0));
    vm.method(tp, "entries", 0, |vm, c| walks(vm, c, 2));
    let v = vm.method(tp, "values", 0, |vm, c| walks(vm, c, 1));
    vm.hide(tp, k::iterator, Obj(v));
    vm.method(tp, "sort", 1, |vm, c| { let (i, _, _, _, n) = typed(vm, &c.this)?; let mut l: Vec<Val> = (0..n).filter_map(|x| vm.typed_get(i, x)).collect(); let f = c.a(vm, 0); if let Undef = f { l.sort_by(|a, b| match (a, b) { (Num(a), Num(b)) => a.partial_cmp(b).unwrap_or_else(|| a.is_nan().cmp(&b.is_nan())), (Val::Big(a), Val::Big(b)) => a.order(b), _ => std::cmp::Ordering::Equal }) } else { l = sort(vm, l, &f)? } for (x, v) in l.iter().enumerate() { vm.typed_set(i, x, v)? } Ok(c.this.clone()) });
    fn build(vm: &mut Vm, c: &Cx, kind: Kind) -> Res {
        if let Undef = c.newt { return vm.type_error(&format!("Constructor {} requires 'new'", kind.name())) }
        let at = Kind::ALL.iter().position(|x| *x == kind).unwrap_or(0);
        let up = vm.proto_for(Some(&c.newt), p::Typed0 + at)?;
        let v = c.a(vm, 0);
        let size = kind.size();
        if let Obj(b) = v {
            if let Some(bytes) = vm.buffer(b) {
                let off = vm.to_int(&c.a(vm, 1))?;
                let total = bytes.borrow().len();
                if off < 0.0 || off as usize % size != 0 { return vm.range_error(&format!("start offset of {} should be a multiple of {size}", kind.name())) }
                let off = off as usize;
                let n = c.a(vm, 2);
                let n = if let Undef = n { if total % size != 0 { return vm.range_error(&format!("byte length of {} should be a multiple of {size}", kind.name())) } if off > total { return vm.range_error("Start offset is outside the bounds of the buffer") } (total - off) / size } else { vm.to_len(&n)? };
                if off + n * size > total { return vm.range_error(&format!("Invalid typed array length: {n}")) }
                return Ok(Obj(vm.alloc(Some(up), Class::Typed(b, kind, off, Some(n)))));
            }
            let l = if let Class::Typed(..) = vm.r(b).class { (0..vm.typed_len(b)).filter_map(|x| vm.typed_get(b, x)).collect() } else { let f = vm.get(&v, k::iterator)?; if f.nullish() { vm.list(&v)? } else { vm.iterate(&v)? } };
            let o = new_typed(vm, kind, l.len());
            vm.o(o).proto = Some(up);
            for (x, v) in l.iter().enumerate() { vm.typed_set(o, x, v)? }
            return Ok(Obj(o));
        }
        let n = vm.to_int(&v)?;
        if !(0.0..=2e8).contains(&n) { return vm.range_error(&format!("Invalid typed array length: {}", num_text(n))) }
        let o = new_typed(vm, kind, n as usize);
        vm.o(o).proto = Some(up);
        Ok(Obj(o))
    }
    let makers: [Native; 12] = [|v, c| build(v, c, Kind::I8), |v, c| build(v, c, Kind::U8), |v, c| build(v, c, Kind::U8C), |v, c| build(v, c, Kind::I16), |v, c| build(v, c, Kind::U16), |v, c| build(v, c, Kind::I32), |v, c| build(v, c, Kind::U32), |v, c| build(v, c, Kind::F16), |v, c| build(v, c, Kind::F32), |v, c| build(v, c, Kind::F64), |v, c| build(v, c, Kind::I64), |v, c| build(v, c, Kind::U64)];
    for (i, kind) in Kind::ALL.iter().enumerate() {
        let pr = vm.proto(p::Typed0 + i);
        let f = new_fn(vm, g, kind.name(), 3, Some(pr), makers[i]);
        vm.o(f).proto = Some(base);
        let key = vm.names.of("BYTES_PER_ELEMENT");
        for o in [f, pr] { vm.o(o).props.put(key, Num(kind.size() as f64), 0) }
    }
    let vp = vm.proto(p::View);
    new_fn(vm, g, "DataView", 1, Some(vp), |vm, c| { let v = c.a(vm, 0); let total = bytes(vm, &v)?.borrow().len(); let off = vm.to_len(&c.a(vm, 1))?; if off > total { return vm.range_error("Start offset is outside the bounds of the buffer") } let n = c.a(vm, 2); let n = if let Undef = n { None } else { Some(vm.to_len(&n)?) }; if n.is_some_and(|n| off + n > total) { return vm.range_error("Invalid DataView length") } let up = vm.proto_for(Some(&c.newt), p::View)?; Ok(Obj(vm.alloc(Some(up), Class::View(v.obj().unwrap_or(0), off, n)))) });
    fn view(vm: &mut Vm, c: &Cx) -> Res<(Id, usize, usize)> { if let Obj(i) = c.this { if let Class::View(b, off, n) = vm.r(i).class { let total = vm.buffer(b).map_or(0, |b| b.borrow().len()); return Ok((b, off, n.unwrap_or(total.saturating_sub(off)))) } } vm.type_error("Receiver is not a DataView") }
    vm.getter(vp, "buffer", |vm, c| Ok(Obj(view(vm, c)?.0)), None);
    vm.getter(vp, "byteOffset", |vm, c| Ok(Num(view(vm, c)?.1 as f64)), None);
    vm.getter(vp, "byteLength", |vm, c| Ok(Num(view(vm, c)?.2 as f64)), None);
    fn get(vm: &mut Vm, c: &Cx, kind: Kind) -> Res { let (b, off, n) = view(vm, c)?; let at = vm.to_int(&c.a(vm, 0))?; if at < 0.0 || at as usize + kind.size() > n { return vm.range_error("Offset is outside the bounds of the DataView") } let little = c.a(vm, 1).truth(); let Some(b) = vm.buffer(b) else { return Ok(Undef) }; let v = super::vm::read(&b.borrow(), off + at as usize, kind, little); Ok(v) }
    fn set(vm: &mut Vm, c: &Cx, kind: Kind) -> Res { let (b, off, n) = view(vm, c)?; let at = vm.to_int(&c.a(vm, 0))?; let v = if matches!(kind, Kind::I64 | Kind::U64) { Val::Big(vm.to_big(&c.a(vm, 1))?) } else { Num(vm.to_num(&c.a(vm, 1))?) }; if at < 0.0 || at as usize + kind.size() > n { return vm.range_error("Offset is outside the bounds of the DataView") } let little = c.a(vm, 2).truth(); if let Some(b) = vm.buffer(b) { super::vm::write(&mut b.borrow_mut(), off + at as usize, kind, &v, little) } Ok(Undef) }
    macro_rules! dv { ($($g:literal $s:literal $k:expr),*) => { $( vm.method(vp, $g, 1, |vm, c| get(vm, c, $k)); vm.method(vp, $s, 2, |vm, c| set(vm, c, $k)); )* } }
    dv!("getInt8" "setInt8" Kind::I8, "getUint8" "setUint8" Kind::U8, "getInt16" "setInt16" Kind::I16, "getUint16" "setUint16" Kind::U16, "getInt32" "setInt32" Kind::I32, "getUint32" "setUint32" Kind::U32, "getFloat16" "setFloat16" Kind::F16, "getFloat32" "setFloat32" Kind::F32, "getFloat64" "setFloat64" Kind::F64, "getBigInt64" "setBigInt64" Kind::I64, "getBigUint64" "setBigUint64" Kind::U64);
    tag(vm, vp, "DataView");
}

// --- Globales -------------------------------------------------------------

fn uri_out(vm: &mut Vm, s: &Str, keep: &str) -> Res {
    let mut o = String::new();
    for c in char::decode_utf16(s.to_units()) {
        let Ok(c) = c else { let e = vm.error(p::URIError, "URI malformed"); return thrown(e) };
        if c.is_ascii_alphanumeric() || keep.contains(c) { o.push(c) } else { let mut b = [0; 4]; for x in c.encode_utf8(&mut b).bytes() { o += &format!("%{x:02X}") } }
    }
    Ok(js(&o))
}
fn uri_in(vm: &mut Vm, s: &Str, keep: &str) -> Res {
    if s.find(&Str::latin(b"%"), 0).is_none() { return Ok(Str(s.clone())) }
    let u = s.to_units();
    let (mut out, mut i) = (vec![], 0);
    let hex = |i: usize| -> Option<u8> { if u.get(i) != Some(&37) { return None } let d = |c: u16| char::from_u32(c as u32).and_then(|c| c.to_digit(16)); Some((d(*u.get(i + 1)?)? * 16 + d(*u.get(i + 2)?)?) as u8) };
    while i < u.len() {
        if u[i] != 37 { out.push(u[i]); i += 1; continue }
        let bad = |vm: &mut Vm| { let e = vm.error(p::URIError, "URI malformed"); thrown(e) };
        let Some(a) = hex(i) else { return bad(vm) };
        let n = match a { 0..=127 => 1, 0xc2..=0xdf => 2, 0xe0..=0xef => 3, 0xf0..=0xf4 => 4, _ => return bad(vm) };
        let mut b = vec![a];
        for j in 1..n { match hex(i + j * 3) { Some(x) => b.push(x), None => return bad(vm) } }
        let Ok(t) = std::str::from_utf8(&b) else { return bad(vm) };
        if n == 1 && keep.contains(a as char) { out.extend_from_slice(&u[i..i + 3]) } else { out.extend(t.encode_utf16()) }
        i += n * 3;
    }
    Ok(Str(Str::units(&out)))
}
fn globals(vm: &mut Vm, g: Id) {
    let e = vm.method(g, "eval", 1, |vm, c| { let v = c.a(vm, 0); if let Str(s) = &v { let t = s.text(); let code = vm.load(&t, "eval", Mode::Eval(Rc::new(vec![])))?; return vm.run_code(code, None, None) } Ok(v) });
    let r = vm.realm as usize;
    vm.realms[r].eval = e;
    vm.method(g, "encodeURIComponent", 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; uri_out(vm, &s, "-_.!~*'()") });
    vm.method(g, "encodeURI", 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; uri_out(vm, &s, "-_.!~*'();/?:@&=+$,#") });
    vm.method(g, "decodeURIComponent", 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; uri_in(vm, &s, "") });
    vm.method(g, "decodeURI", 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; uri_in(vm, &s, ";/?:@&=+$,#") });
    vm.method(g, "escape", 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; let mut o = String::new(); for u in s.to_units() { if u < 128 && ((u as u8).is_ascii_alphanumeric() || b"@*_+-./".contains(&(u as u8))) { o.push(u as u8 as char) } else if u < 256 { o += &format!("%{u:02X}") } else { o += &format!("%u{u:04X}") } } Ok(js(&o)) });
    vm.method(g, "unescape", 1, |vm, c| { let u = vm.to_str(&c.a(vm, 0))?.to_units(); let (mut o, mut i) = (vec![], 0); let hex = |a: usize, n: usize| -> Option<u16> { let mut v = 0u32; for x in u.get(a..a + n)? { v = v * 16 + char::from_u32(*x as u32)?.to_digit(16)? } Some(v as u16) }; while i < u.len() { if u[i] == 37 { if u.get(i + 1) == Some(&117) { if let Some(v) = hex(i + 2, 4) { o.push(v); i += 6; continue } } else if let Some(v) = hex(i + 1, 2) { o.push(v); i += 3; continue } } o.push(u[i]); i += 1 } Ok(Str(Str::units(&o))) });
    let _ = Bin::Add;
}

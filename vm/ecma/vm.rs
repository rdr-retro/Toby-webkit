//! La máquina: propiedades, conversiones y ejecución de instrucciones.
use super::ast::Bin;
use super::big::Big;
use super::compile::{Code, Mode, Op, View};
use super::object::*;
use super::value::*;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub type Res<T = Val> = Result<T, Err>;

pub struct Handler { pc: u32, height: usize, scope: Option<Id>, last: bool }

/// El código de un marco. Lo tiene la función que se ejecuta (`me`), que no se
/// puede soltar mientras el marco exista: no hace falta contarlo otra vez.
#[derive(Clone, Copy)]
pub struct CodeRef(*const Code);
impl std::ops::Deref for CodeRef {
    type Target = Code;
    // Seguro: `me` está entre las raíces del marco y su código no cambia.
    #[inline(always)]
    fn deref(&self) -> &Code { unsafe { &*self.0 } }
}
impl CodeRef { fn shared(self) -> Rc<Code> { unsafe { Rc::increment_strong_count(self.0); Rc::from_raw(self.0) } } }

pub struct Frame {
    /// Abierto por el camino corto: se cierra igual.
    pub plain: bool,
    pub code: CodeRef, pub pc: usize, pub base: usize, pub scope: Option<Id>, pub this: Val, pub me: Id, pub newt: Val,
    pub extra: Option<Box<Extra>>, pub ctor: bool, pub stop: bool, pub paused: Option<Id>, pub home: Option<Id>, pub realm: u16,
}
/// Lo que casi ninguna llamada necesita: todos sus argumentos y sus `try`.
#[derive(Default)]
pub struct Extra { pub args: Option<Vec<Val>>, pub handlers: Vec<Handler> }
impl Frame {
    fn extra(&mut self) -> &mut Extra { self.extra.get_or_insert_default() }
    pub fn roots(&self, add: &mut dyn FnMut(&Val), scopes: &mut Vec<Id>) {
        add(&self.this); add(&self.newt); add(&Obj(self.me));
        if let Some(h) = self.home { add(&Obj(h)) }
        if let Some(p) = self.paused { add(&Obj(p)) }
        if let Some(x) = &self.extra { x.args.iter().flatten().for_each(add); scopes.extend(x.handlers.iter().filter_map(|h| h.scope)) }
        scopes.extend(self.scope);
    }
}

/// Prototipos de cada tipo, por número.
#[allow(non_upper_case_globals)]
pub mod p {
    pub const Object: usize = 0; pub const Function: usize = 1; pub const Array: usize = 2; pub const String: usize = 3; pub const Number: usize = 4; pub const Boolean: usize = 5; pub const Symbol: usize = 6; pub const BigInt: usize = 7;
    pub const Error: usize = 8; pub const TypeError: usize = 9; pub const RangeError: usize = 10; pub const SyntaxError: usize = 11; pub const ReferenceError: usize = 12; pub const EvalError: usize = 13; pub const URIError: usize = 14; pub const AggregateError: usize = 15;
    pub const Iterator: usize = 16; pub const Walk: usize = 17; pub const Generator: usize = 18; pub const AsyncIterator: usize = 19; pub const AsyncGenerator: usize = 20; pub const Promise: usize = 21; pub const RegExp: usize = 22; pub const Date: usize = 23;
    pub const Map: usize = 24; pub const Set: usize = 25; pub const WeakMap: usize = 26; pub const WeakSet: usize = 27; pub const WeakRef: usize = 28; pub const Buffer: usize = 29; pub const View: usize = 30; pub const Typed: usize = 31;
    pub const Typed0: usize = 32; pub const GenFunction: usize = 44; pub const AsyncFunction: usize = 45; pub const AsyncGenFunction: usize = 46; pub const COUNT: usize = 47;
}

pub struct Realm { pub global: Id, pub lex: QuickMap<Key, (Val, bool)>, pub protos: Vec<Id>, pub walk_next: Val, pub array_iter: Val, pub eval: Id, pub helpers: Val, /** Lo que recibe cada plantilla con etiqueta: siempre el mismo objeto, mientras viva su documento. */ pub tags: QuickMap<(usize, u32), (Rc<Code>, Id)> }

pub enum Job { React(React, bool, Val), Then(Id, Val, Val), Call(Val, Vec<Val>) }

pub struct Vm {
    pub heap: Heap, pub names: Names, pub stack: Vec<Val>, pub frames: Vec<Frame>, pub realms: Vec<Realm>, pub realm: u16, pub jobs: VecDeque<Job>,
    pub steps: u64, pub until: Instant,
    /// Lo que tienen entre manos las funciones del motor: no se puede limpiar.
    pub held: Vec<Val>, pub nest: usize,
    /// Lo último que encontró una expresión regular: `RegExp.$1` y compañía.
    pub last_match: Option<(Str, Vec<i32>)>,
    pub data: Box<dyn std::any::Any>, pub extra_roots: Option<fn(&Vm, &mut Vec<Val>)>,
    /// Lo que da `typeof`, ya hecho.
    pub kind_names: Vec<(&'static str, Val)>,
    /// Sitios de mundos que ya no existen.
    pub vacant: Vec<u16>,
    /// Promesas rechazadas sin que nadie las atienda.
    pub lost: Vec<Id>,
    pub files: QuickMap<usize, (String, Vec<u32>)>,
    pub importer: Option<fn(&mut Vm, Val) -> Res>,
    /// Lo que vale un nombre que no existe en el mundo: un elemento con ese `id`.
    pub named: Option<fn(&mut Vm, Key) -> Option<Val>>,
    pub empty: Str,
    /// Lo último que ha dado un `yield*` ya es un resultado entero.
    pub raw: bool,
    /// Minutos al este de Greenwich en un instante, y nombre de la zona.
    pub zone: fn(f64) -> i32, pub zone_name: &'static str,
    seed: u64,
    /// Con `TOBY_REGISTRO=faltas`: lo que se ha buscado en la ventana, el
    /// documento o el navegador y no existe.
    pub missing: Option<std::collections::BTreeSet<String>>,
}

static MISSING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

pub fn thrown<T>(v: Val) -> Res<T> { Err(Err::Throw(v)) }

impl Vm {
    /// Con un mundo de JavaScript ya preparado.
    pub fn new() -> Self { let mut vm = Self::new_bare(); super::lib::realm(&mut vm); vm }
    /// Sin ninguno: los pone quien lo use.
    pub fn new_bare() -> Self {
        let mut heap = Heap::default();
        (heap.limit, heap.least) = (60_000, 200_000);
        Vm { heap, names: Names::new(), stack: Vec::with_capacity(4096), frames: Vec::with_capacity(1024), realms: vec![], vacant: vec![], kind_names: ["undefined", "object", "boolean", "number", "string", "symbol", "bigint", "function"].map(|k| (k, js(k))).to_vec(), realm: 0, jobs: VecDeque::new(), steps: u64::MAX, until: Instant::now() + Duration::from_secs(3600), held: vec![], nest: 0, last_match: None, data: Box::new(()), extra_roots: None, lost: vec![], files: Default::default(), importer: None, named: None, empty: Str::latin(b""), raw: false, zone: super::lib::madrid, zone_name: "Europe/Madrid", missing: MISSING.get_or_init(|| std::env::var_os("TOBY_REGISTRO").is_some_and(|v| v == "faltas") || super::page::watching()).then(Default::default), seed: 0 }
    }

    /// Número al azar entre 0 y 1.
    pub fn random(&mut self) -> f64 {
        use std::hash::{BuildHasher, Hasher};
        if self.seed == 0 { self.seed = std::collections::hash_map::RandomState::new().build_hasher().finish() | 1 }
        self.seed ^= self.seed << 13; self.seed ^= self.seed >> 7; self.seed ^= self.seed << 17;
        (self.seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    // --- Crear objetos ---------------------------------------------------

    pub fn proto(&self, i: usize) -> Id { self.realms[self.realm as usize].protos[i] }
    pub fn alloc(&mut self, proto: Option<Id>, class: Class) -> Id {
        let i = self.heap.add(Object { proto, class, props: Props::default(), fixed: false, lazy: false, frozen: false });
        if self.nest > 0 { self.held.push(Obj(i)) }
        i
    }
    pub fn object(&mut self) -> Id { let p = self.proto(p::Object); self.alloc(Some(p), Class::Plain) }
    pub fn array(&mut self, v: Vec<Val>) -> Val { let p = self.proto(p::Array); Obj(self.alloc(Some(p), Class::Array(v))) }
    pub fn native(&mut self, name: Key, len: u8, f: Native) -> Id {
        let p = self.proto(p::Function);
        let r = self.realm;
        let i = self.alloc(Some(p), Class::Native(f, name, len, false, r));
        self.heap.objs[i as usize].lazy = true;
        i
    }
    pub fn method(&mut self, on: Id, name: &str, len: u8, f: Native) -> Id {
        let key = self.names.of(name);
        let i = self.native(key, len, f);
        self.o(on).props.put(key, Obj(i), WC);
        i
    }
    pub fn getter(&mut self, on: Id, name: &str, get: Native, set: Option<Native>) {
        let key = self.names.of(name);
        let g = self.names.of(&format!("get {name}"));
        let g = Obj(self.native(g, 0, get));
        let s = match set { Some(f) => { let n = self.names.of(&format!("set {name}")); Obj(self.native(n, 1, f)) } None => Undef };
        self.o(on).props.put(key, Pair(Rc::new((g, s))), C);
    }
    #[inline]
    pub fn o(&mut self, i: Id) -> &mut Object { &mut self.heap.objs[i as usize] }
    #[inline]
    pub fn r(&self, i: Id) -> &Object { &self.heap.objs[i as usize] }
    pub fn put(&mut self, i: Id, name: &str, v: Val) { let k = self.names.of(name); self.o(i).props.put(k, v, WEC) }
    pub fn hide(&mut self, i: Id, k: Key, v: Val) { self.o(i).props.put(k, v, WC) }

    // --- Errores ----------------------------------------------------------

    pub fn error(&mut self, kind: usize, text: &str) -> Val {
        let proto = self.proto(kind);
        let i = self.alloc(Some(proto), Class::Error);
        self.hide(i, k::message, js(text));
        self.trace(i);
        Obj(i)
    }
    /// Pone en `stack` por dónde iba la ejecución.
    pub fn trace(&mut self, i: Id) {
        let name = self.get(&Obj(i), k::name).ok().map(|n| self.quick_text(&n)).unwrap_or_default();
        let msg = self.r(i).props.get(k::message).map(|p| p.val.clone()).map(|m| self.quick_text(&m)).unwrap_or_default();
        let mut out = if msg.is_empty() { name } else { format!("{name}: {msg}") };
        let list: Vec<(Rc<Code>, usize)> = self.frames.iter().rev().filter(|f| !f.code.hidden).take(10).map(|f| (f.code.shared(), f.pc)).collect();
        for (code, pc) in list {
            let at = match code.at.partition_point(|(p, _)| (*p as usize) < pc.max(1)) { 0 => code.span.0, n => code.at[n - 1].1 };
            let file = self.files.entry(code.src.as_ptr() as usize).or_insert_with(|| (String::from("<anonymous>"), vec![]));
            if file.1.is_empty() { file.1 = std::iter::once(0).chain(code.src.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i as u32 + 1)).collect() }
            let line = file.1.partition_point(|l| *l <= at);
            let place = format!("{}:{line}:{}", file.0, at - file.1[line.max(1) - 1] + 1);
            let name = self.names.text(code.name);
            out += &if name.is_empty() { format!("\n    at {place}") } else { format!("\n    at {name} ({place})") };
        }
        // También los que la página atrapa y se calla.
        if self.missing.is_some() { self.remark("atrapado", &out.replace('\n', " | ")) }
        self.hide(i, k::stack, js(&out));
    }
    pub fn type_error<T>(&mut self, m: &str) -> Res<T> { let e = self.error(p::TypeError, m); thrown(e) }
    pub fn range_error<T>(&mut self, m: &str) -> Res<T> { let e = self.error(p::RangeError, m); thrown(e) }
    pub fn quick_text(&self, v: &Val) -> String { match v { Str(s) => s.text(), Num(n) => num_text(*n), Sym(k) => format!("Symbol({})", self.names.text(*k)), Obj(i) => match &self.r(*i).class { Class::Closure(_) | Class::Native(..) => "function".into(), Class::Array(_) => "[object Array]".into(), _ => "#<Object>".into() }, v => format!("{v:?}") } }
    /// El texto de un fallo, para el registro.
    pub fn describe(&mut self, v: &Val) -> String {
        if let Obj(i) = v {
            if let Ok(Str(s)) = self.get(&Obj(*i), k::stack) { if s.len() > 0 { return s.text() } }
            let n = self.get(v, k::name).ok().map(|n| self.quick_text(&n)).unwrap_or_default();
            let m = self.get(v, k::message).ok().map(|n| self.quick_text(&n)).unwrap_or_default();
            return format!("{n}: {m}");
        }
        self.quick_text(v)
    }

    // --- Conversiones -----------------------------------------------------

    pub fn to_str(&mut self, v: &Val) -> Res<Str> {
        Ok(match v {
            Str(s) => s.clone(),
            Num(n) => { let i = *n as i32; if i as f64 == *n && (0..10).contains(&i) && !n.is_sign_negative() { Str::latin(&[b'0' + i as u8]) } else { Str::latin(num_text(*n).as_bytes()) } }
            Undef | Empty => Str::latin(b"undefined"), Null => Str::latin(b"null"), Bool(b) => Str::new(if *b { "true" } else { "false" }),
            Big(b) => Str::new(&b.text(10)),
            Sym(_) => return self.type_error("Cannot convert a Symbol value to a string"),
            v => { let p = self.primitive(v, 1)?; return self.to_str(&p) }
        })
    }
    pub fn text(&mut self, v: &Val) -> Res<String> { Ok(self.to_str(v)?.text()) }
    pub fn to_num(&mut self, v: &Val) -> Res<f64> {
        Ok(match v {
            Num(n) => *n, Undef | Empty => f64::NAN, Null => 0.0, Bool(b) => *b as u8 as f64, Str(s) => parse_num(s),
            Sym(_) => return self.type_error("Cannot convert a Symbol value to a number"),
            Big(_) => return self.type_error("Cannot convert a BigInt value to a number"),
            v => { let p = self.primitive(v, 2)?; return self.to_num(&p) }
        })
    }
    pub fn numeric(&mut self, v: &Val) -> Res { if let Num(_) | Big(_) = v { return Ok(v.clone()) } let p = self.primitive(v, 2)?; if let Big(_) = p { return Ok(p) } Ok(Num(self.to_num(&p)?)) }
    /// Entero, con NaN como 0.
    pub fn to_int(&mut self, v: &Val) -> Res<f64> { let n = self.to_num(v)?; Ok(if n.is_nan() { 0.0 } else { n.trunc() + 0.0 }) }
    pub fn to_len(&mut self, v: &Val) -> Res<usize> { Ok(self.to_int(v)?.clamp(0.0, 9007199254740991.0) as usize) }
    /// 0 sin preferencia, 1 texto, 2 número.
    pub fn primitive(&mut self, v: &Val, hint: u8) -> Res {
        let Obj(i) = v else { return Ok(v.clone()) };
        let own = self.get(v, k::toPrimitive)?;
        if !own.nullish() {
            let r = self.call(&own, v, &[js(["default", "string", "number"][hint as usize])])?;
            return if let Obj(_) = r { self.type_error("Cannot convert object to primitive value") } else { Ok(r) };
        }
        let _ = i;
        for key in if hint == 1 { [k::toString, k::valueOf] } else { [k::valueOf, k::toString] } {
            let f = self.get(v, key)?;
            if self.callable(&f) { let r = self.call(&f, v, &[])?; if !matches!(r, Obj(_)) { return Ok(r) } }
        }
        self.type_error("Cannot convert object to primitive value")
    }
    pub fn to_key(&mut self, v: &Val) -> Res<Key> {
        match v {
            Num(n) => { let i = *n as u32; if i as f64 == *n && i < Key::MOST && !(i == 0 && n.is_sign_negative()) { return Ok(Key::at(i)) } let s = self.to_str(v)?; Ok(self.names.key(&s)) }
            Str(s) => Ok(self.names.key(s)),
            Sym(k) => Ok(*k),
            Obj(_) => { let p = self.primitive(v, 1)?; self.to_key(&p) }
            v => { let s = self.to_str(v)?; Ok(self.names.key(&s)) }
        }
    }
    pub fn to_object(&mut self, v: &Val) -> Res<Id> {
        let kind = match v { Obj(i) => return Ok(*i), Str(_) => p::String, Num(_) => p::Number, Bool(_) => p::Boolean, Sym(_) => p::Symbol, Big(_) => p::BigInt, _ => return self.type_error("Cannot convert undefined or null to object") };
        let proto = self.proto(kind);
        Ok(self.alloc(Some(proto), Class::Prim(v.clone())))
    }
    pub fn callable(&self, v: &Val) -> bool { matches!(v, Obj(i) if matches!(self.r(*i).class, Class::Closure(_) | Class::Native(..) | Class::Bound(_) | Class::Settle(..) | Class::Proxy(_, _, true, _))) }
    pub fn is_ctor(&self, v: &Val) -> bool {
        let Obj(i) = v else { return false };
        match &self.r(*i).class { Class::Closure(c) => c.code.ctor.is_some() || !(c.code.arrow || c.code.method || c.code.is_async || c.code.gen), Class::Native(_, _, _, c, _) => *c, Class::Bound(b) => self.is_ctor(&b.0), Class::Proxy(_, _, _, c) => *c, _ => false }
    }
    pub fn is_array(&self, v: &Val) -> bool { match v { Obj(i) => match &self.r(*i).class { Class::Array(_) => true, Class::Proxy(t, ..) => self.is_array(t), _ => false }, _ => false } }
    pub fn type_of(&self, v: &Val) -> &'static str {
        match v { Undef | Empty => "undefined", Null => "object", Bool(_) => "boolean", Num(_) => "number", Str(_) => "string", Sym(_) => "symbol", Big(_) => "bigint", v => if self.callable(v) { "function" } else { "object" } }
    }

    // --- Propiedades ------------------------------------------------------

    /// Crea lo que las funciones llevan de serie, la primera vez que se mira.
    pub fn wake(&mut self, i: Id) {
        if !std::mem::take(&mut self.o(i).lazy) { return }
        let (name, len, proto) = match &self.r(i).class {
            Class::Closure(c) => (c.code.name, c.code.length as f64, if c.code.gen { 2 } else if c.code.ctor.is_some() || !(c.code.arrow || c.code.method || c.code.is_async) { 1 } else { 0 }),
            Class::Native(_, n, l, ..) => (*n, *l as f64, 0),
            _ => return,
        };
        let text = if self.names.is_symbol(name) { Str::new(&format!("[{}]", self.names.text(name))) } else { self.names.str(name) };
        let had = std::mem::take(&mut self.o(i).props);
        let p = &mut self.o(i).props;
        p.put(k::length, Num(len), C);
        p.put(k::name, Str(text), C);
        for x in had.iter() { p.put(x.key, x.val.clone(), x.flags) }
        if proto > 0 && had.get(k::prototype).is_none() {
            let up = self.proto(if proto == 1 { p::Object } else if matches!(&self.r(i).class, Class::Closure(c) if c.code.is_async) { p::AsyncGenerator } else { p::Generator });
            let n = self.alloc(Some(up), Class::Plain);
            if proto == 1 { self.hide(n, k::constructor, Obj(i)) }
            let fixed = matches!(&self.r(i).class, Class::Closure(c) if c.code.ctor.is_some());
            self.o(i).props.put(k::prototype, Obj(n), if fixed { 0 } else { W });
        }
    }
    /// Propiedad propia de un objeto que no sea un `Proxy`.
    fn own_plain(&mut self, i: Id, key: Key) -> Option<Prop> {
        if self.r(i).lazy { self.wake(i) }
        let o = &self.heap.objs[i as usize];
        match &o.class {
            Class::Array(a) => {
                if let Some(n) = key.index() { if let Some(v) = a.get(n as usize) { if !matches!(v, Empty) { return Some(Prop { key, flags: if o.frozen { E } else { WEC }, val: v.clone() }) } } }
                else if key == k::length { return Some(Prop { key, flags: if o.frozen { 0 } else { W }, val: Num(a.len() as f64) }) }
            }
            Class::Prim(Str(s)) => {
                if let Some(n) = key.index() { if let Some(c) = s.at(n as usize) { return Some(Prop { key, flags: E, val: Str(Str::unit(c)) }) } }
                else if key == k::length { return Some(Prop { key, flags: 0, val: Num(s.len() as f64) }) }
            }
            Class::Typed(..) => if let Some(n) = key.index() { return self.typed_get(i, n as usize).map(|val| Prop { key, flags: WEC, val }) },
            _ => {}
        }
        o.props.get(key).cloned()
    }
    pub fn own(&mut self, i: Id, key: Key) -> Res<Option<Prop>> {
        if let Class::Proxy(t, h, ..) = &self.r(i).class {
            let (t, h) = (t.clone(), h.clone());
            let Some(f) = self.trap(&h, k::getOwnPropertyDescriptor)? else { let t = self.target(&t)?; return self.own(t, key) };
            let kv = self.names.val(key);
            let d = self.call(&f, &h, &[t, kv])?;
            let Obj(d) = d else { return Ok(None) };
            let (mut prop, has) = self.descriptor(d)?;
            if has & (W | 8) == 0 && !matches!(prop.val, Pair(_)) { prop.val = Undef }
            prop.key = key;
            return Ok(Some(prop));
        }
        Ok(self.own_plain(i, key))
    }
    fn target(&mut self, t: &Val) -> Res<Id> { match t { Obj(i) => Ok(*i), _ => self.type_error("Cannot perform operation on a revoked proxy") } }
    fn trap(&mut self, h: &Val, name: Key) -> Res<Option<Val>> {
        if !matches!(h, Obj(_)) { return self.type_error("Cannot perform operation on a proxy that has been revoked") }
        let f = self.get(h, name)?;
        if f.nullish() { return Ok(None) }
        if !self.callable(&f) { return self.type_error("proxy trap is not a function") }
        Ok(Some(f))
    }
    pub fn proto_of(&mut self, i: Id) -> Res<Option<Id>> {
        if let Class::Proxy(t, h, ..) = &self.r(i).class {
            let (t, h) = (t.clone(), h.clone());
            return match self.trap(&h, k::getPrototypeOf)? { Some(f) => Ok(self.call(&f, &h, &[t])?.obj()), None => { let t = self.target(&t)?; self.proto_of(t) } };
        }
        Ok(self.r(i).proto)
    }
    pub fn set_proto(&mut self, i: Id, to: Option<Id>) -> Res<bool> {
        if let Class::Proxy(t, h, ..) = &self.r(i).class {
            let (t, h) = (t.clone(), h.clone());
            return match self.trap(&h, k::setPrototypeOf)? { Some(f) => Ok(self.call(&f, &h, &[t, to.map_or(Null, Obj)])?.truth()), None => { let t = self.target(&t)?; self.set_proto(t, to) } };
        }
        if self.r(i).proto == to { return Ok(true) }
        if self.r(i).fixed { return Ok(false) }
        let mut at = to;
        while let Some(n) = at { if n == i { return Ok(false) } at = self.r(n).proto }
        self.o(i).proto = to;
        Ok(true)
    }

    #[inline]
    pub fn get(&mut self, v: &Val, key: Key) -> Res {
        let r = match v {
            Obj(i) => self.get_from(*i, key, v)?,
            Str(s) => {
                if let Some(n) = key.index() { if let Some(c) = s.at(n as usize) { return Ok(Str(Str::unit(c))) } }
                if key == k::length { return Ok(Num(s.len() as f64)) }
                let p = self.proto(p::String); self.get_from(p, key, v)?
            }
            Num(_) => { let p = self.proto(p::Number); self.get_from(p, key, v)? }
            Bool(_) => { let p = self.proto(p::Boolean); self.get_from(p, key, v)? }
            Sym(_) => { let p = self.proto(p::Symbol); self.get_from(p, key, v)? }
            Big(_) => { let p = self.proto(p::BigInt); self.get_from(p, key, v)? }
            _ => { let (a, b) = (if matches!(v, Null) { "null" } else { "undefined" }, self.key_text(key)); return self.type_error(&format!("Cannot read properties of {a} (reading '{b}')")) }
        };
        if self.nest > 0 { if let Obj(_) = r { self.held.push(r.clone()) } }
        Ok(r)
    }
    /// Apunta una falta. Solo cuenta lo que es de la página, no sus objetos.
    /// Apunta algo una sola vez. Al iniciar sesión, por el registro que no
    /// enseña nada de la persona.
    pub fn remark(&mut self, kind: &str, text: &str) {
        if !super::page::watching() { return eprintln!("  [{kind}] {text}") }
        let Some(m) = &mut self.missing else { return };
        // Un mensaje escrito por la página podría llevar algo de la persona: de
        // esos solo se dice de qué clase es y dónde.
        const OURS: [&str; 9] = ["Cannot ", " is not a function", " is not defined", " is not a constructor", " is not iterable", "Failed to ", "before initialization", "Unexpected ", "Maximum call stack"];
        let own = kind == "falta" || OURS.iter().any(|k| text.split(" | ").next().unwrap_or("").contains(k));
        let hidden = format!("{} (mensaje de la página) {}", text.split(':').next().unwrap_or("").chars().filter(|c| c.is_ascii_alphabetic()).take(24).collect::<String>(), text.split_once(" | ").map_or("", |t| t.1));
        let text = if own { text } else { &hidden };
        if m.len() < 3000 && m.insert(format!("{kind}: {text}")) { super::page::diary(kind, text) }
    }
    fn miss(&mut self, start: Id, key: Key) {
        if self.missing.is_none() || self.names.is_symbol(key) || key.index().is_some() { return }
        let Some(kind) = self.host_kind(start) else { return };
        let t = format!("{kind}.{}", self.names.text(key));
        if let Some(m) = &mut self.missing { if t.len() < 60 && m.len() < 3000 && m.insert(t.clone()) { self.remark("falta", &t) } }
    }
    fn host_kind(&self, i: Id) -> Option<String> {
        if self.realms.iter().any(|r| r.global == i) { return Some("window".into()) }
        let o = self.r(i);
        let host = matches!(o.class, Class::Host(..));
        let tag = k::constructor;
        let mut at = o.proto;
        while let Some(p) = at { let q = self.r(p); if let Some(Obj(c)) = q.props.get(tag).map(|p| &p.val) { let n = match &self.r(*c).class { Class::Closure(c) => self.names.text(c.code.name), _ => String::new() }; return (host || matches!(n.as_str(), "Navigator" | "Performance" | "Screen" | "Location" | "History" | "Crypto")).then_some(n) } at = q.proto }
        None
    }
    pub fn key_text(&self, k: Key) -> String { if self.names.is_symbol(k) { format!("Symbol({})", self.names.text(k)) } else { self.names.text(k) } }
    pub fn get_from(&mut self, start: Id, key: Key, this: &Val) -> Res {
        let mut at = start;
        loop {
            let o = &self.heap.objs[at as usize];
            let special = o.lazy || matches!(o.class, Class::Array(_) | Class::Prim(_) | Class::Typed(..) | Class::Proxy(..));
            if special {
                if let Class::Proxy(t, h, ..) = &o.class {
                    let (t, h) = (t.clone(), h.clone());
                    let Some(f) = self.trap(&h, k::get)? else { at = self.target(&t)?; let me = if let (Obj(a), true) = (this, at != start) { if *a == start { this.clone() } else { this.clone() } } else { this.clone() }; return self.get_from(at, key, &me) };
                    let kv = self.names.val(key);
                    return self.call(&f, &h, &[t, kv, this.clone()]);
                }
                if let (Class::Typed(..), Some(_)) = (&o.class, key.index()) { return Ok(self.own_plain(at, key).map_or(Undef, |p| p.val)) }
                if let Some(p) = self.own_plain(at, key) { return self.read(p.val, this) }
            } else if let Some(p) = o.props.get(key) { let v = p.val.clone(); return self.read(v, this) }
            match self.heap.objs[at as usize].proto { Some(p) => at = p, None => { if let Some(f) = self.named { if self.realms.iter().any(|r| r.global == start) { if let Some(v) = f(self, key) { return Ok(v) } } } if self.missing.is_some() { self.miss(start, key) } return Ok(Undef) } }
        }
    }
    #[inline]
    fn read(&mut self, v: Val, this: &Val) -> Res {
        if let Pair(p) = &v { return if let Undef = p.0 { Ok(Undef) } else { let f = p.0.clone(); self.call(&f, this, &[]) } }
        Ok(v)
    }
    pub fn prop(&mut self, v: &Val, name: &str) -> Res { let k = self.names.of(name); self.get(v, k) }
    pub fn at(&mut self, v: &Val, i: usize) -> Res { let k = if i < Key::MOST as usize { Key::at(i as u32) } else { self.names.of(&i.to_string()) }; self.get(v, k) }

    pub fn has(&mut self, i: Id, key: Key) -> Res<bool> {
        let mut at = i;
        loop {
            if let Class::Proxy(t, h, ..) = &self.r(at).class {
                let (t, h) = (t.clone(), h.clone());
                let Some(f) = self.trap(&h, k::has)? else { at = self.target(&t)?; continue };
                let kv = self.names.val(key);
                return Ok(self.call(&f, &h, &[t, kv])?.truth());
            }
            if self.own_plain(at, key).is_some() { return Ok(true) }
            match self.r(at).proto { Some(p) => at = p, None => { if self.missing.is_some() { self.miss(i, key) } return Ok(false) } }
        }
    }

    /// Guarda; con `strict`, avisa si no se puede.
    pub fn set(&mut self, on: &Val, key: Key, v: Val, strict: bool) -> Res<()> {
        let ok = match on {
            Obj(i) => self.set_on(*i, key, v, on)?,
            Undef | Null | Empty => { let (a, b) = (if matches!(on, Null) { "null" } else { "undefined" }, self.key_text(key)); return self.type_error(&format!("Cannot set properties of {a} (setting '{b}')")) }
            prim => { let o = self.to_object(prim)?; let p = self.r(o).proto.unwrap_or(o); self.set_on(p, key, v, on)? }
        };
        if !ok && strict { let t = self.key_text(key); return self.type_error(&format!("Cannot assign to read only property '{t}' of object")) }
        Ok(())
    }
    pub fn set_on(&mut self, start: Id, key: Key, v: Val, this: &Val) -> Res<bool> {
        let mut at = start;
        loop {
            let o = &mut self.heap.objs[at as usize];
            if o.lazy { self.wake(at); continue }
            // Lo normal: ya existe y es suya.
            match &mut o.class {
                Class::Array(a) => {
                    if let (Some(n), true) = (key.index(), !o.frozen) {
                        if let Some(slot) = a.get_mut(n as usize) { if !matches!(slot, Empty) { if matches!(this, Obj(t) if *t == at) { *slot = v; return Ok(true) } break } }
                    }
                    if key == k::length { if !matches!(this, Obj(t) if *t == at) { break } if o.frozen { return Ok(false) } let n = self.to_num(&v)?; return self.set_length(at, n) }
                    if o.frozen && key.index().is_some_and(|n| (n as usize) < a.len()) { return Ok(false) }
                }
                Class::Proxy(t, h, ..) => {
                    let (t, h) = (t.clone(), h.clone());
                    let Some(f) = self.trap(&h, k::set)? else { at = self.target(&t)?; let me = if matches!(this, Obj(s) if *s == start) && at != start { this.clone() } else { this.clone() }; return self.set_on(at, key, v, &me) };
                    let kv = self.names.val(key);
                    return Ok(self.call(&f, &h, &[t, kv, v, this.clone()])?.truth());
                }
                Class::Typed(..) => if let Some(n) = key.index() { self.typed_set(at, n as usize, &v)?; return Ok(true) },
                Class::Prim(Str(s)) => if key == k::length || key.index().is_some_and(|n| (n as usize) < s.len()) { return Ok(false) },
                _ => {}
            }
            let o = &mut self.heap.objs[at as usize];
            if let Some(x) = o.props.find(key) {
                let p = o.props.at_mut(x);
                if let Pair(pair) = &p.val { let f = pair.1.clone(); if let Undef = f { return Ok(false) } self.call(&f, this, &[v])?; return Ok(true) }
                if p.flags & W == 0 { return Ok(false) }
                if matches!(this, Obj(t) if *t == at) { p.val = v; return Ok(true) }
                break;
            }
            match o.proto { Some(p) => at = p, None => break }
        }
        let Obj(me) = this else { return Ok(false) };
        if let Class::Proxy(..) = &self.r(*me).class {
            // El propio Proxy decide cómo se define.
            if let Some(old) = self.own(*me, key)? { if old.flags & W == 0 || matches!(old.val, Pair(_)) { return Ok(false) } return self.define(*me, Prop { val: v, ..old }, 8) }
            return self.define(*me, Prop { key, flags: WEC, val: v }, 15);
        }
        if at != *me || start != *me { if let Some(old) = self.own_plain(*me, key) { if old.flags & W == 0 || matches!(old.val, Pair(_)) { return Ok(false) } } }
        self.add(*me, key, v)
    }
    fn set_length(&mut self, i: Id, n: f64) -> Res<bool> {
        if n < 0.0 || n.fract() != 0.0 || n > 4294967295.0 || n.is_nan() { return self.range_error("Invalid array length") }
        if let Class::Array(a) = &mut self.o(i).class {
            if n > a.len() as f64 + 5e7 { return self.range_error("Invalid array length") }
            a.resize(n as usize, Empty);
        }
        Ok(true)
    }
    /// Añade una propiedad normal que no estaba.
    fn add(&mut self, i: Id, key: Key, v: Val) -> Res<bool> {
        let o = &mut self.heap.objs[i as usize];
        if o.fixed { return Ok(false) }
        if let (Class::Array(a), Some(n)) = (&mut o.class, key.index()) {
            let n = n as usize;
            if n == a.len() { a.push(v); return Ok(true) }
            if n < a.len() { a[n] = v; return Ok(true) }
            if n > a.len() + 50_000_000 { return self.range_error("Invalid array length") }
            a.resize(n, Empty);
            a.push(v);
            return Ok(true);
        }
        o.props.put(key, v, WEC);
        Ok(true)
    }
    /// Propiedad normal en un objeto recién hecho o que se controla.
    pub fn init(&mut self, i: Id, key: Key, v: Val) { if key.index().is_some() && matches!(self.r(i).class, Class::Array(_)) { let _ = self.add(i, key, v); } else { if self.r(i).lazy { self.wake(i) } self.o(i).props.put(key, v, WEC) } }

    /// `defineProperty`. `has` dice qué partes se han dado: W, E, C y 8 para el valor.
    pub fn define(&mut self, i: Id, new: Prop, has: u8) -> Res<bool> {
        if let Class::Proxy(t, h, ..) = &self.r(i).class {
            let (t, h) = (t.clone(), h.clone());
            let Some(f) = self.trap(&h, k::defineProperty)? else { let t = self.target(&t)?; return self.define(t, new, has) };
            let kv = self.names.val(new.key);
            let d = self.from_descriptor(&new, has);
            return Ok(self.call(&f, &h, &[t, kv, d])?.truth());
        }
        let key = new.key;
        if let (Class::Typed(..), Some(n)) = (&self.r(i).class, key.index()) { if has & 8 != 0 { self.typed_set(i, n as usize, &new.val)? } return Ok(true) }
        let old = self.own_plain(i, key);
        let pair = matches!(new.val, Pair(_));
        let merged = match old {
            None => { if self.r(i).fixed { return Ok(false) } Prop { key, flags: new.flags & has, val: if has & 8 != 0 { new.val } else { Undef } } }
            Some(old) => {
                let was = matches!(old.val, Pair(_));
                if old.flags & C == 0 {
                    if has & C != 0 && new.flags & C != 0 || has & E != 0 && (new.flags ^ old.flags) & E != 0 { return Ok(false) }
                    if has & 8 != 0 && pair != was { return Ok(false) }
                    if let (Pair(a), Pair(b)) = (&old.val, &new.val) { if !matches!(b.0, Empty) && !a.0.same(&b.0, false) || !matches!(b.1, Empty) && !a.1.same(&b.1, false) { return Ok(false) } }
                    else if old.flags & W == 0 { if has & W != 0 && new.flags & W != 0 || has & 8 != 0 && !old.val.same(&new.val, false) { return Ok(false) } }
                }
                let mut flags = old.flags & !has | new.flags & has & 7;
                let val = if has & 8 != 0 {
                    if let (Pair(a), Pair(b)) = (&old.val, &new.val) { let pick = |n: &Val, o: &Val| if let Empty = n { o.clone() } else { n.clone() }; Pair(Rc::new((pick(&b.0, &a.0), pick(&b.1, &a.1)))) } else { new.val }
                } else if was && has & W != 0 { Undef } else { old.val };
                if matches!(val, Pair(_)) { flags &= !W } else if was && has & W == 0 { flags &= !W }
                Prop { key, flags, val }
            }
        };
        let merged = if let Pair(p) = &merged.val { let f = |v: &Val| if let Empty = v { Undef } else { v.clone() }; Prop { val: Pair(Rc::new((f(&p.0), f(&p.1)))), ..merged } } else { merged };
        if let Class::Array(a) = &mut self.o(i).class {
            if key == k::length { if has & 8 != 0 { let n = self.to_num(&merged.val)?; self.set_length(i, n)?; } if merged.flags & W == 0 { self.o(i).frozen = true } return Ok(true) }
            if let Some(n) = key.index() {
                let n = n as usize;
                if merged.flags == WEC && !matches!(merged.val, Pair(_)) { self.o(i).props.remove(key); if let Class::Array(a) = &mut self.o(i).class { if n < a.len() { a[n] = merged.val; return Ok(true) } } return self.add(i, key, merged.val) }
                // Con atributos raros sale de la lista y va aparte.
                if n >= a.len() { a.resize(n + 1, Empty) } else { a[n] = Empty }
            }
        }
        self.o(i).props.put(key, merged.val, merged.flags);
        Ok(true)
    }
    pub fn descriptor(&mut self, d: Id) -> Res<(Prop, u8)> {
        let v = Obj(d);
        let (mut flags, mut has) = (0, 0);
        for (key, bit) in [(k::enumerable, E), (k::configurable, C), (k::writable, W)] { if self.has(d, key)? { has |= bit; if self.get(&v, key)?.truth() { flags |= bit } } }
        let mut val = Undef;
        if self.has(d, k::value)? { has |= 8; val = self.get(&v, k::value)? }
        let (g, s) = (self.has(d, k::get)?, self.has(d, k::set)?);
        if g || s {
            if has & (8 | W) != 0 { return self.type_error("Invalid property descriptor. Cannot both specify accessors and a value or writable attribute") }
            let part = |vm: &mut Vm, on: bool, key: Key| -> Res { if !on { return Ok(Empty) } let f = vm.get(&v, key)?; if !matches!(f, Undef) && !vm.callable(&f) { return vm.type_error("Getter must be a function") } Ok(f) };
            let (a, b) = (part(self, g, k::get)?, part(self, s, k::set)?);
            val = Pair(Rc::new((a, b)));
            has |= 8;
        }
        Ok((Prop { key: k::empty, flags, val }, has))
    }
    pub fn from_descriptor(&mut self, p: &Prop, has: u8) -> Val {
        let o = self.object();
        if let Pair(x) = &p.val {
            if !matches!(x.0, Empty) { self.init(o, k::get, x.0.clone()) }
            if !matches!(x.1, Empty) { self.init(o, k::set, x.1.clone()) }
        } else {
            if has & 8 != 0 { self.init(o, k::value, p.val.clone()) }
            if has & W != 0 { self.init(o, k::writable, Bool(p.flags & W != 0)) }
        }
        if has & E != 0 { self.init(o, k::enumerable, Bool(p.flags & E != 0)) }
        if has & C != 0 { self.init(o, k::configurable, Bool(p.flags & C != 0)) }
        Obj(o)
    }
    pub fn delete(&mut self, i: Id, key: Key) -> Res<bool> {
        if let Class::Proxy(t, h, ..) = &self.r(i).class {
            let (t, h) = (t.clone(), h.clone());
            let Some(f) = self.trap(&h, k::deleteProperty)? else { let t = self.target(&t)?; return self.delete(t, key) };
            let kv = self.names.val(key);
            return Ok(self.call(&f, &h, &[t, kv])?.truth());
        }
        let Some(p) = self.own_plain(i, key) else { return Ok(true) };
        if p.flags & C == 0 { return Ok(false) }
        let o = self.o(i);
        if let (Class::Array(a), Some(n)) = (&mut o.class, key.index()) { if let Some(v) = a.get_mut(n as usize) { *v = Empty } }
        o.props.remove(key);
        Ok(true)
    }
    /// Claves propias: índices en orden, nombres y símbolos como se crearon.
    pub fn keys(&mut self, i: Id) -> Res<Vec<Key>> {
        if let Class::Proxy(t, h, ..) = &self.r(i).class {
            let (t, h) = (t.clone(), h.clone());
            let Some(f) = self.trap(&h, k::ownKeys)? else { let t = self.target(&t)?; return self.keys(t) };
            let list = self.call(&f, &h, &[t])?;
            let list = self.list(&list)?;
            return list.iter().map(|v| self.to_key(v)).collect();
        }
        if self.r(i).lazy { self.wake(i) }
        let o = self.r(i);
        let mut out: Vec<Key> = match &o.class {
            Class::Array(a) => a.iter().enumerate().filter(|(_, v)| !matches!(v, Empty)).map(|(n, _)| Key::at(n as u32)).collect(),
            Class::Prim(Str(s)) => (0..s.len() as u32).map(Key::at).collect(),
            Class::Typed(..) => (0..self.typed_len(i) as u32).map(Key::at).collect(),
            _ => vec![],
        };
        let n = out.len();
        out.extend(o.props.iter().filter(|p| p.key.index().is_some()).map(|p| p.key));
        if out.len() > n { out.sort_by_key(|k| k.0); }
        if matches!(o.class, Class::Array(_) | Class::Prim(Str(_))) { out.push(k::length) }
        let (mut names, mut syms) = (vec![], vec![]);
        for p in o.props.iter().filter(|p| p.key.index().is_none()) { if self.names.is_symbol(p.key) { if !self.names.is_private(p.key) { syms.push(p.key) } } else { names.push(p.key) } }
        out.extend(names);
        out.extend(syms);
        Ok(out)
    }
    /// Claves que salen al listar (`Object.keys`).
    pub fn listed(&mut self, i: Id) -> Res<Vec<Key>> {
        let proxy = matches!(self.r(i).class, Class::Proxy(..));
        let all = self.keys(i)?;
        let mut out = Vec::with_capacity(all.len());
        for key in all { if self.names.is_symbol(key) { continue } if proxy { if self.own(i, key)?.is_some_and(|p| p.flags & E != 0) { out.push(key) } } else if self.own_plain(i, key).is_some_and(|p| p.flags & E != 0) { out.push(key) } }
        Ok(out)
    }
    /// Los valores de una lista o de algo que se le parece.
    pub fn list(&mut self, v: &Val) -> Res<Vec<Val>> {
        let Obj(i) = v else { return if v.nullish() { Ok(vec![]) } else { self.type_error("CreateListFromArrayLike called on non-object") } };
        if let Class::Array(a) = &self.r(*i).class { if !a.iter().any(|v| matches!(v, Empty)) { return Ok(a.clone()) } }
        let n = self.get(v, k::length)?;
        let n = self.to_len(&n)?;
        if n > 5_000_000 { return self.range_error("Invalid array length") }
        (0..n).map(|x| self.at(v, x)).collect()
    }
    /// Recorre cualquier cosa que se pueda recorrer.
    pub fn iterate(&mut self, v: &Val) -> Res<Vec<Val>> {
        if let Obj(i) = v { if matches!(self.r(*i).class, Class::Array(_)) && self.easy(*i)? { if let Class::Array(a) = &self.r(*i).class { return Ok(a.iter().map(|v| if let Empty = v { Undef } else { v.clone() }).collect()) } } }
        let f = self.get(v, k::iterator)?;
        if !self.callable(&f) { let t = self.quick_text(v); return self.type_error(&format!("{t} is not iterable")) }
        let it = self.call(&f, v, &[])?;
        let next = self.get(&it, k::next)?;
        let mut out = vec![];
        loop {
            let r = self.call(&next, &it, &[])?;
            if !matches!(r, Obj(_)) { return self.type_error("Iterator result is not an object") }
            if self.get(&r, k::done)?.truth() { return Ok(out) }
            let v = self.get(&r, k::value)?;
            self.held.push(v.clone());
            out.push(v);
        }
    }
    /// Como `iterate`, pero atiende a cada uno según sale. Si algo falla, avisa a
    /// la lista de que no se va a seguir.
    pub fn each(&mut self, v: &Val, f: &mut dyn FnMut(&mut Vm, Val) -> Res<()>) -> Res<()> {
        if let Obj(i) = v { if matches!(self.r(*i).class, Class::Array(_)) && self.easy(*i)? { for x in self.iterate(v)? { f(self, x)? } return Ok(()) } }
        let how = self.get(v, k::iterator)?;
        if !self.callable(&how) { let t = self.quick_text(v); return self.type_error(&format!("{t} is not iterable")) }
        let it = self.call(&how, v, &[])?;
        if !matches!(it, Obj(_)) { return self.type_error("Result of the Symbol.iterator method is not an object") }
        let next = self.get(&it, k::next)?;
        let deep = self.held.len();
        self.held.extend([it.clone(), next.clone()]);
        loop {
            let r = self.call(&next, &it, &[])?;
            if !matches!(r, Obj(_)) { return self.type_error("Iterator result is not an object") }
            if self.get(&r, k::done)?.truth() { self.held.truncate(deep); return Ok(()) }
            let x = self.get(&r, k::value)?;
            self.held.push(x.clone());
            if let Err(e) = f(self, x) {
                if let Err::Throw(why) = &e {
                    self.held.push(why.clone());
                    // Lo que falle al cerrar no tapa el primer fallo.
                    let end = self.names.of("return");
                    if let Ok(end) = self.get(&it, end) { if self.callable(&end) { if let Err(Err::Stop(s)) = self.call(&end, &it, &[]) { return Err(Err::Stop(s)) } } }
                }
                self.held.truncate(deep);
                return Err(e);
            }
            self.held.truncate(deep + 2);
        }
    }
    /// Una lista a la que nadie ha cambiado la forma de recorrerse.
    pub fn easy(&mut self, i: Id) -> Res<bool> {
        let r = &self.realms[self.realm as usize];
        let (ap, wp) = (r.protos[p::Array], r.protos[p::Walk]);
        if self.r(i).proto != Some(ap) || !self.r(i).props.is_empty() { return Ok(false) }
        Ok(self.r(ap).props.get(k::iterator).is_some_and(|p| p.val.strict(&r.array_iter)) && self.r(wp).props.get(k::next).is_some_and(|p| p.val.strict(&r.walk_next)))
    }

    // --- Búferes ----------------------------------------------------------

    pub fn buffer(&self, i: Id) -> Option<Rc<std::cell::RefCell<Vec<u8>>>> { if let Class::Buffer(b) = &self.r(i).class { Some(b.clone()) } else { None } }
    pub fn typed_len(&self, i: Id) -> usize {
        let Class::Typed(b, kind, off, len) = &self.r(i).class else { return 0 };
        let total = self.buffer(*b).map_or(0, |b| b.borrow().len());
        match len { Some(n) => if off + n * kind.size() <= total { *n } else { 0 }, None => total.saturating_sub(*off) / kind.size() }
    }
    pub fn typed_get(&self, i: Id, n: usize) -> Option<Val> {
        let Class::Typed(b, kind, off, _) = &self.r(i).class else { return None };
        if n >= self.typed_len(i) { return None }
        let Class::Buffer(b) = &self.r(*b).class else { return None };
        let b = b.borrow();
        Some(read(&b, off + n * kind.size(), *kind, true))
    }
    pub fn typed_set(&mut self, i: Id, n: usize, v: &Val) -> Res<()> {
        let Class::Typed(b, kind, off, _) = self.r(i).class else { return Ok(()) };
        let v = match (kind, v) { (Kind::I64 | Kind::U64, v) => Val::Big(self.to_big(v)?), (_, Num(_)) => v.clone(), (_, v) => Num(self.to_num(v)?) };
        if n < self.typed_len(i) { if let Some(b) = self.buffer(b) { write(&mut b.borrow_mut(), off + n * kind.size(), kind, &v, true) } }
        Ok(())
    }
    pub fn to_big(&mut self, v: &Val) -> Res<Rc<Big>> {
        match self.primitive(v, 2)? {
            Val::Big(b) => Ok(b),
            Bool(b) => Ok(Rc::new(Big::small(b as i64))),
            Str(s) => match Big::parse(&s.text()) { Some(b) => Ok(Rc::new(b)), None => { let e = self.error(p::SyntaxError, &format!("Cannot convert {} to a BigInt", s.text())); thrown(e) } },
            v => { let t = self.quick_text(&v); self.type_error(&format!("Cannot convert {t} to a BigInt")) }
        }
    }

    // --- Llamadas ---------------------------------------------------------

    pub fn call(&mut self, f: &Val, this: &Val, args: &[Val]) -> Res {
        self.stack.push(f.clone());
        self.stack.push(this.clone());
        self.stack.extend_from_slice(args);
        self.enter(args.len(), None)
    }
    pub fn construct(&mut self, f: &Val, args: &[Val], newt: &Val) -> Res {
        if !self.is_ctor(f) { let t = self.quick_text(f); return self.type_error(&format!("{t} is not a constructor")) }
        self.stack.push(f.clone());
        self.stack.push(Empty);
        self.stack.extend_from_slice(args);
        self.enter(args.len(), Some(newt.clone()))
    }
    /// Llama con todo ya en la pila y espera al resultado. El mundo queda como
    /// estaba, aunque la función sea de otro.
    fn enter(&mut self, n: usize, newt: Option<Val>) -> Res { let realm = self.realm; let r = self.enter_in(n, newt); self.realm = realm; r }
    fn enter_in(&mut self, n: usize, newt: Option<Val>) -> Res {
        let bottom = self.stack.len() - n - 2;
        if self.nest > 220 { self.stack.truncate(bottom); return self.range_error("Maximum call stack size exceeded") }
        let held = self.held.len();
        self.nest += 1;
        let r = match self.begin(n, newt, true) { Ok(true) => self.run(), Ok(false) => Ok(self.stack.pop().unwrap_or_default()), Err(e) => Err(e) };
        self.nest -= 1;
        self.stack.truncate(bottom);
        self.held.truncate(held);
        if self.nest > 0 { if let Ok(v @ Obj(_)) | Err(Err::Throw(v @ Obj(_))) = &r { self.held.push(v.clone()) } }
        r
    }
    /// Empieza una llamada: cierto si ha abierto un marco, falso si ya ha
    /// terminado y su resultado está en la pila.
    fn begin(&mut self, n: usize, newt: Option<Val>, stop: bool) -> Res<bool> {
        let bottom = self.stack.len() - n - 2;
        let Obj(me) = self.stack[bottom] else { let t = self.quick_text(&self.stack[bottom].clone()); return self.type_error(&format!("{t} is not a function")) };
        match &self.heap.objs[me as usize].class {
            Class::Closure(c) => {
                let code = CodeRef(Rc::as_ptr(&c.code));
                if code.ctor.is_some() && newt.is_none() { let t = self.names.text(code.name); return self.type_error(&format!("Class constructor {t} cannot be invoked without 'new'")) }
                if self.frames.len() > 9000 { return self.range_error("Maximum call stack size exceeded") }
                let (scope, home, realm) = (c.scope, c.home, c.realm);
                let ctor = newt.is_some();
                let fields = if ctor { c.fields.clone() } else { Undef };
                let (cthis, cnewt) = if code.arrow { (c.this.clone(), c.newt.clone()) } else { (Undef, Undef) };
                let mut this = if code.arrow { cthis } else { std::mem::take(&mut self.stack[bottom + 1]) };
                if ctor {
                    this = if code.ctor == Some(true) { Empty } else { let proto = self.proto_for(newt.as_ref(), p::Object)?; let o = Obj(self.alloc(Some(proto), Class::Plain)); self.stack[bottom + 1] = o.clone(); if let Obj(_) = fields { self.call(&fields, &o, &[])?; } o };
                } else if !code.strict && !code.arrow {
                    this = match this { Undef | Null | Empty => Obj(self.realms[realm as usize].global), v @ Obj(_) => v, v => Obj(self.to_object(&v)?) };
                }
                let newt = if code.arrow { cnewt } else { newt.unwrap_or(Undef) };
                let base = bottom + 2;
                let extra = code.keep_args.then(|| Box::new(Extra { args: Some(self.stack[base..].to_vec()), handlers: vec![] }));
                self.stack.truncate(base + code.params as usize);
                self.stack.resize(base + code.locals as usize, Undef);
                self.frames.push(Frame { plain: false, pc: 0, base, scope, this, me, newt, extra, ctor, stop, paused: None, home, realm, code });
                self.realm = realm;
                Ok(true)
            }
            Class::Native(f, _, _, ctor, realm) => {
                let (f, realm) = (*f, *realm);
                // `f.call(…)` y `f.apply(…)` no merecen una llamada aparte.
                if newt.is_none() && f as usize == super::lib::fn_call as *const () as usize {
                    self.stack.remove(bottom);
                    if n == 0 { self.stack.push(Undef) }
                    return self.begin(n.max(1) - 1, None, stop);
                }
                if newt.is_none() && f as usize == super::lib::fn_apply as *const () as usize {
                    let list = if n > 1 { self.stack[bottom + 3].clone() } else { Undef };
                    let args = self.list(&list)?;
                    let this = if n > 0 { self.stack[bottom + 2].clone() } else { Undef };
                    self.stack.truncate(bottom + 2);
                    self.stack[bottom] = std::mem::take(&mut self.stack[bottom + 1]);
                    self.stack[bottom + 1] = this;
                    let n = args.len();
                    self.stack.extend(args);
                    return self.begin(n, None, stop);
                }
                if newt.is_some() && !ctor { return self.type_error("not a constructor") }
                let old = std::mem::replace(&mut self.realm, realm);
                let held = self.held.len();
                self.nest += 1;
                let cx = Cx { this: std::mem::take(&mut self.stack[bottom + 1]), base: bottom + 2, n, newt: newt.unwrap_or(Undef), me };
                let r = if self.nest > 260 { self.range_error("Maximum call stack size exceeded") } else { f(self, &cx) };
                self.nest -= 1;
                self.held.truncate(held);
                self.realm = old;
                self.stack.truncate(bottom);
                self.stack.push(r?);
                Ok(false)
            }
            Class::Bound(b) => {
                let (f, this, args) = (b.0.clone(), b.1.clone(), b.2.clone());
                let newt = newt.map(|t| if matches!(t, Obj(x) if x == me) { f.clone() } else { t });
                self.stack[bottom] = f;
                self.stack[bottom + 1] = this;
                let k = args.len();
                self.stack.splice(bottom + 2..bottom + 2, args);
                self.begin(n + k, newt, stop)
            }
            Class::Settle(p, good, used) => {
                let (p, good, used) = (*p, *good, used.clone());
                let v = if n > 0 { self.stack[bottom + 2].clone() } else { Undef };
                self.stack.truncate(bottom);
                if !used.replace(true) { self.nest += 1; let h = self.held.len(); self.held.push(v.clone()); if good { self.resolve(p, v) } else { self.settle(p, false, v) } self.held.truncate(h); self.nest -= 1 }
                self.stack.push(Undef);
                Ok(false)
            }
            Class::Proxy(t, h, true, _) => {
                let (t, h) = (t.clone(), h.clone());
                let args: Vec<Val> = self.stack[bottom + 2..].to_vec();
                match self.trap(&h, if newt.is_some() { k::construct } else { k::apply })? {
                    None => {
                        let newt = newt.map(|x| if matches!(x, Obj(i) if i == me) { t.clone() } else { x });
                        self.stack[bottom] = t;
                        self.begin(n, newt, stop)
                    }
                    Some(f) => {
                        let list = self.array(args);
                        self.held.push(list.clone());
                        let this = self.stack[bottom + 1].clone();
                        let r = match newt { Some(nt) => { let r = self.call(&f, &h, &[t, list, nt])?; if !matches!(r, Obj(_)) { return self.type_error("proxy [[Construct]] must return an object") } r } None => self.call(&f, &h, &[t, this, list])? };
                        self.stack.truncate(bottom);
                        self.stack.push(r);
                        Ok(false)
                    }
                }
            }
            _ => { let v = self.stack[bottom].clone(); let t = self.quick_text(&v); self.type_error(&format!("{t} is not a function")) }
        }
    }
    /// Prototipo del objeto que crea `new`.
    pub fn proto_for(&mut self, newt: Option<&Val>, default: usize) -> Res<Id> {
        if let Some(t @ Obj(_)) = newt { if let Obj(i) = self.get(t, k::prototype)? { return Ok(i) } }
        Ok(self.proto(default))
    }
    pub fn closure(&mut self, code: Rc<Code>, scope: Option<Id>) -> Id {
        let (this, newt, home) = if code.arrow { self.frames.last().map_or((Undef, Undef, None), |f| (f.this.clone(), f.newt.clone(), f.home)) } else { (Undef, Undef, None) };
        let realm = self.realm;
        let proto = self.proto(match (code.is_async, code.gen) { (false, false) => p::Function, (false, true) => p::GenFunction, (true, false) => p::AsyncFunction, _ => p::AsyncGenFunction });
        let i = self.alloc(Some(proto), Class::Closure(Box::new(Closure { code, scope, this, newt, home, fields: Undef, realm })));
        self.o(i).lazy = true;
        i
    }

    // --- Programas --------------------------------------------------------

    pub fn syntax(&mut self, (at, m): (u32, String), src: &str) -> Err {
        let line = src[..(at as usize).min(src.len())].matches('\n').count() + 1;
        let e = self.error(p::SyntaxError, &m);
        if let (Obj(i), false) = (&e, src.is_empty()) { let near: String = src.get(at as usize..).unwrap_or("").chars().take(60).collect(); let s = js(&format!("SyntaxError: {m}\n    at <anonymous>:{line} ({near})")); self.hide(*i, k::stack, s) }
        Err::Throw(e)
    }
    pub fn load(&mut self, src: &str, file: &str, mode: Mode) -> Res<Rc<Code>> {
        let text: Rc<str> = Rc::from(src);
        let prog = match super::parse::program(&text, &mut self.names, false) { Ok(p) => p, Err(e) => return Err(self.syntax(e, src)) };
        self.files.insert(text.as_ptr() as usize, (file.to_owned(), vec![]));
        Ok(super::compile::compile(&prog, text, &mut self.names, mode))
    }
    pub fn eval_script(&mut self, src: &str, file: &str) -> Res {
        let code = self.load(src, file, Mode::Script)?;
        self.run_code(code, None, None)
    }
    pub fn run_code(&mut self, code: Rc<Code>, scope: Option<Id>, this: Option<Val>) -> Res {
        let f = self.closure(code, scope);
        if let Class::Closure(c) = &mut self.o(f).class { if let Some(t) = &this { c.this = t.clone() } }
        let g = Obj(self.realms[self.realm as usize].global);
        self.held.push(Obj(f));
        let r = self.call(&Obj(f), &this.unwrap_or(g), &[]);
        self.held.pop();
        r
    }
    fn twice(&mut self, n: Key) -> Err { let t = self.names.text(n); Err::Throw(self.error(p::SyntaxError, &format!("Identifier '{t}' has already been declared"))) }
    fn direct_eval(&mut self, src: &Val, view: Rc<Vec<View>>) -> Res {
        let Str(s) = src else { return Ok(src.clone()) };
        let src = s.text();
        let text: Rc<str> = Rc::from(&src[..]);
        let (strict, scope, this, newt, home) = self.frames.last().map(|f| (f.code.strict, f.scope, f.this.clone(), f.newt.clone(), f.home)).unwrap_or((false, None, Undef, Undef, None));
        let prog = match super::parse::program(&text, &mut self.names, strict) { Ok(p) => p, Err(e) => return Err(self.syntax(e, &src)) };
        if prog.target && !view.iter().any(|v| v.is_function()) { return Err(self.syntax((0, "new.target expression is not allowed here".into()), &src)) }
        let mut code = super::compile::compile(&prog, text, &mut self.names, Mode::Eval(view));
        if let Some(c) = Rc::get_mut(&mut code) { c.arrow = true }
        let f = self.closure(code, scope);
        if let Class::Closure(c) = &mut self.o(f).class { c.this = this; c.newt = newt; c.home = home }
        self.held.push(Obj(f));
        let r = self.call(&Obj(f), &Undef, &[]);
        self.held.pop();
        r
    }

    /// De dónde cuelga todo lo que se usa. `gone`: mundos que no cuentan.
    fn roots(&self, gone: &[u16]) -> (Vec<Val>, Vec<Id>) {
        let mut roots = self.stack.clone();
        roots.extend(self.held.iter().cloned());
        let mut scopes = vec![];
        for f in &self.frames { f.roots(&mut |v| roots.push(v.clone()), &mut scopes) }
        for (_, r) in self.realms.iter().enumerate().filter(|(i, _)| !gone.contains(&(*i as u16))) {
            roots.push(Obj(r.global));
            roots.extend(r.lex.values().map(|v| v.0.clone()));
            roots.extend(r.protos.iter().map(|i| Obj(*i)));
            roots.extend(r.tags.values().map(|t| Obj(t.1)));
            roots.extend([r.walk_next.clone(), r.array_iter.clone(), Obj(r.eval), r.helpers.clone()]);
        }
        for j in &self.jobs { match j { Job::React(r, _, v) => { roots.push(v.clone()); match r { React::Call { good, bad, next } => { roots.push(good.clone()); roots.push(bad.clone()); roots.extend(next.map(Obj)) } React::Resume(i) | React::Pipe(i) => roots.push(Obj(*i)) } } Job::Then(i, a, b) => { roots.push(Obj(*i)); roots.push(a.clone()); roots.push(b.clone()) } Job::Call(f, a) => { roots.push(f.clone()); roots.extend(a.iter().cloned()) } } }
        roots.extend(self.lost.iter().map(|i| Obj(*i)));
        (roots, scopes)
    }
    pub fn clean(&mut self) {
        let (mut roots, scopes) = self.roots(&[]);
        if let Some(f) = self.extra_roots { f(self, &mut roots) }
        self.heap.collect(roots, scopes, &mut |_, _| false);
    }
    /// Como `clean`, para quien sabe más: `also` añade lo que vive porque vive
    /// otra cosa. Solo entre sucesos, cuando nadie tiene nada entre manos.
    pub fn clean_with(&mut self, gone: &[u16], more: Vec<Val>, also: impl Fn(&dyn std::any::Any, &[Realm], &dyn Fn(Id) -> bool, &mut Vec<Val>) -> bool) {
        let (mut roots, scopes) = self.roots(gone);
        roots.extend(more);
        let (data, realms) = (&*self.data, &self.realms[..]);
        self.heap.collect(roots, scopes, &mut |marked, work| also(data, realms, marked, work));
    }
    /// Todo lo de un mundo, para que viva entero o no viva.
    pub fn whole(r: &Realm) -> Vec<Val> {
        let mut l: Vec<Val> = r.lex.values().map(|v| v.0.clone()).collect();
        l.extend(r.protos.iter().map(|i| Obj(*i)));
        l.extend(r.tags.values().map(|t| Obj(t.1)));
        l.extend([Obj(r.global), r.walk_next.clone(), r.array_iter.clone(), Obj(r.eval), r.helpers.clone()]);
        l
    }

    // --- Operaciones ------------------------------------------------------

    pub fn loose(&mut self, a: &Val, b: &Val) -> Res<bool> {
        Ok(match (a, b) {
            (Undef | Null, Undef | Null) => true,
            (Undef | Null, _) | (_, Undef | Null) => false,
            (Num(_), Num(_)) | (Str(_), Str(_)) | (Bool(_), Bool(_)) | (Obj(_), Obj(_)) | (Sym(_), Sym(_)) | (Val::Big(_), Val::Big(_)) => a.strict(b),
            (Obj(_), _) => { let a = self.primitive(a, 0)?; self.loose(&a, b)? }
            (_, Obj(_)) => { let b = self.primitive(b, 0)?; self.loose(a, &b)? }
            (Sym(_), _) | (_, Sym(_)) => false,
            (Val::Big(x), Str(s)) | (Str(s), Val::Big(x)) => Big::parse(&s.text()).is_some_and(|y| **x == y),
            (Val::Big(x), o) | (o, Val::Big(x)) => { let n = self.to_num(o)?; Big::from_f64(n).is_some_and(|y| **x == y) }
            _ => { let (x, y) = (self.to_num(a)?, self.to_num(b)?); x == y }
        })
    }
    fn less(&mut self, op: Bin, a: &Val, b: &Val) -> Res<bool> {
        let (a, b) = (self.primitive(a, 2)?, self.primitive(b, 2)?);
        use std::cmp::Ordering::*;
        if let (Str(x), Str(y)) = (&a, &b) { let o = x.cmp(y); return Ok(match op { Bin::Lt => o == Less, Bin::Le => o != Greater, Bin::Gt => o == Greater, _ => o != Less }) }
        let ord = match (&a, &b) {
            (Val::Big(x), Val::Big(y)) => Some(x.order(y)),
            (Val::Big(x), Str(s)) => Big::parse(&s.text()).map(|y| x.order(&y)),
            (Str(s), Val::Big(y)) => Big::parse(&s.text()).map(|x| x.order(y)),
            (Val::Big(x), o) => { let n = self.to_num(o)?; x.to_f64().partial_cmp(&n) }
            (o, Val::Big(y)) => { let n = self.to_num(o)?; n.partial_cmp(&y.to_f64()) }
            _ => { let (x, y) = (self.to_num(&a)?, self.to_num(&b)?); x.partial_cmp(&y) }
        };
        Ok(ord.is_some_and(|o| match op { Bin::Lt => o == Less, Bin::Le => o != Greater, Bin::Gt => o == Greater, _ => o != Less }))
    }
    pub fn binary(&mut self, op: Bin, a: &Val, b: &Val) -> Res {
        use Bin::*;
        if let (Num(x), Num(y)) = (a, b) {
            let (x, y) = (*x, *y);
            return Ok(match op {
                Add => Num(x + y), Sub => Num(x - y), Mul => Num(x * y), Div => Num(x / y), Mod => Num(x % y), Exp => Num(power(x, y)),
                And => Num((to_i32(x) & to_i32(y)) as f64), Or => Num((to_i32(x) | to_i32(y)) as f64), Xor => Num((to_i32(x) ^ to_i32(y)) as f64),
                Shl => Num(to_i32(x).wrapping_shl(to_i32(y) as u32 & 31) as f64), Shr => Num((to_i32(x) >> (to_i32(y) as u32 & 31)) as f64), Ushr => Num((to_i32(x) as u32 >> (to_i32(y) as u32 & 31)) as f64),
                Eq | Seq => Bool(x == y), Ne | Sne => Bool(x != y), Lt => Bool(x < y), Le => Bool(x <= y), Gt => Bool(x > y), Ge => Bool(x >= y),
                In | InstanceOf => return self.type_error("Right-hand side is not an object"),
            });
        }
        match op {
            Add => {
                if let (Str(x), Str(y)) = (a, b) { return self.join(x, y) }
                let (a, b) = (self.primitive(a, 0)?, self.primitive(b, 0)?);
                if matches!(a, Str(_)) || matches!(b, Str(_)) { let (x, y) = (self.to_str(&a)?, self.to_str(&b)?); return self.join(&x, &y) }
                self.arith(op, &a, &b)
            }
            Seq => Ok(Bool(a.strict(b))), Sne => Ok(Bool(!a.strict(b))),
            Eq => Ok(Bool(self.loose(a, b)?)), Ne => Ok(Bool(!self.loose(a, b)?)),
            Lt | Le | Gt | Ge => Ok(Bool(self.less(op, a, b)?)),
            In if matches!((a, b), (Num(x), Obj(o)) if *x >= 0.0 && matches!(&self.r(*o).class, Class::Array(l) if l.get(*x as usize).is_some_and(|v| x.fract() == 0.0 && !matches!(v, Empty)))) => Ok(Bool(true)),
            In => { let Obj(o) = b else { return self.type_error("Cannot use 'in' operator to search for a key in a non-object") }; let key = self.to_key(a)?; Ok(Bool(self.has(*o, key)?)) }
            InstanceOf => Ok(Bool(self.instance_of(a, b)?)),
            _ => self.arith(op, a, b),
        }
    }
    fn join(&mut self, a: &Str, b: &Str) -> Res { if a.len() + b.len() > 1 << 29 { return self.range_error("Invalid string length") } Ok(Str(a.concat(b))) }
    fn arith(&mut self, op: Bin, a: &Val, b: &Val) -> Res {
        let (a, b) = (self.numeric(a)?, self.numeric(b)?);
        let (Val::Big(x), Val::Big(y)) = (&a, &b) else {
            if matches!(a, Val::Big(_)) || matches!(b, Val::Big(_)) { return self.type_error("Cannot mix BigInt and other types, use explicit conversions") }
            return self.binary(op, &a, &b);
        };
        use Bin::*;
        let r = match op {
            Add => Some(x.add(y)), Sub => Some(x.sub(y)), Mul => Some(x.mul(y)),
            Div | Mod => { let r = if op == Div { x.div(y) } else { x.rem(y) }; if r.is_none() { return self.range_error("Division by zero") } r }
            Exp => x.pow(y), Shl => x.shift(y, true), Shr => x.shift(y, false),
            And => Some(x.bits_op(y, |a, b| a & b)), Or => Some(x.bits_op(y, |a, b| a | b)), Xor => Some(x.bits_op(y, |a, b| a ^ b)),
            _ => return self.type_error("BigInts have no unsigned right shift, use >> instead"),
        };
        match r { Some(r) => Ok(Val::Big(Rc::new(r))), None => self.range_error("Maximum BigInt size exceeded") }
    }
    pub fn instance_of(&mut self, v: &Val, f: &Val) -> Res<bool> {
        if !matches!(f, Obj(_)) { return self.type_error("Right-hand side of 'instanceof' is not callable") }
        let own = self.get(f, k::hasInstance)?;
        if !own.nullish() && !matches!(&own, Obj(i) if matches!(self.r(*i).class, Class::Native(_, n, ..) if n == k::hasInstance)) { return Ok(self.call(&own, f, &[v.clone()])?.truth()) }
        if !self.callable(f) { return self.type_error("Right-hand side of 'instanceof' is not callable") }
        self.chain_has(v, f)
    }
    pub fn chain_has(&mut self, v: &Val, f: &Val) -> Res<bool> {
        if let Obj(i) = f { if let Class::Bound(b) = &self.r(*i).class { let f = b.0.clone(); return self.instance_of(v, &f) } }
        let Obj(mut at) = v else { return Ok(false) };
        let Obj(want) = self.get(f, k::prototype)? else { return self.type_error("Function has non-object prototype in instanceof check") };
        while let Some(p) = self.proto_of(at)? { if p == want { return Ok(true) } at = p }
        Ok(false)
    }

    // --- Promesas ---------------------------------------------------------

    pub fn promise(&mut self) -> Id { let p = self.proto(p::Promise); self.alloc(Some(p), Class::Promise(Box::new(Promise { state: State::Wait, waiting: vec![], handled: false }))) }
    pub fn settle(&mut self, i: Id, good: bool, v: Val) {
        let Class::Promise(p) = &mut self.o(i).class else { return };
        if !matches!(p.state, State::Wait) { return }
        p.state = if good { State::Good(v.clone()) } else { State::Bad(v.clone()) };
        let waiting = std::mem::take(&mut p.waiting);
        if !good && !p.handled { self.lost.push(i) }
        for r in waiting { self.jobs.push_back(Job::React(r, good, v.clone())) }
    }
    /// Cumple una promesa; si el valor es otra, espera a esa.
    pub fn resolve(&mut self, i: Id, v: Val) {
        let Obj(o) = v else { return self.settle(i, true, v) };
        if o == i { let e = self.error(p::TypeError, "Chaining cycle detected for promise #<Promise>"); return self.settle(i, false, e) }
        match self.get(&v, k::then) {
            Err(Err::Throw(e)) => self.settle(i, false, e),
            Err(_) => {}
            Ok(then) => if self.callable(&then) { self.jobs.push_back(Job::Then(i, v, then)) } else { self.settle(i, true, v) },
        }
    }
    pub fn settlers(&mut self, i: Id) -> (Val, Val) {
        let used = Rc::new(std::cell::Cell::new(false));
        let f = self.proto(p::Function);
        (Obj(self.alloc(Some(f), Class::Settle(i, true, used.clone()))), Obj(self.alloc(Some(f), Class::Settle(i, false, used))))
    }
    pub fn react(&mut self, i: Id, r: React) {
        let Class::Promise(p) = &mut self.o(i).class else { return };
        p.handled = true;
        let (good, v) = match &p.state { State::Wait => { p.waiting.push(r); return } State::Good(v) => (true, v.clone()), State::Bad(v) => (false, v.clone()) };
        if !good { self.lost.retain(|l| *l != i) }
        self.jobs.push_back(Job::React(r, good, v));
    }
    /// La promesa de un valor: él mismo si ya lo es.
    pub fn promise_of(&mut self, v: &Val) -> Res<Id> {
        if let Obj(i) = v { if matches!(self.r(*i).class, Class::Promise(_)) { let c = self.get(v, k::constructor)?; let pp = Obj(self.proto(p::Promise)); let mine = self.get(&pp, k::constructor)?; if c.strict(&mine) { return Ok(*i) } } }
        let i = self.promise();
        self.held.push(Obj(i));
        self.resolve(i, v.clone());
        self.held.pop();
        Ok(i)
    }
    /// Un trabajo pendiente. Falso si no queda ninguno.
    pub fn job(&mut self) -> Res<bool> {
        let Some(j) = self.jobs.pop_front() else { return Ok(false) };
        let held = self.held.len();
        self.nest += 1;
        let r = self.do_job(j);
        self.nest -= 1;
        self.held.truncate(held);
        r.map(|_| true)
    }
    fn do_job(&mut self, j: Job) -> Res<()> {
        match j {
            Job::Call(f, a) => { self.held.push(f.clone()); self.call(&f, &Undef, &a)?; }
            Job::Then(i, v, then) => {
                self.held.extend([Obj(i), v.clone(), then.clone()]);
                let (a, b) = self.settlers(i);
                match self.call(&then, &v, &[a, b.clone()]) { Err(Err::Throw(e)) => { self.call(&b, &Undef, &[e])?; } r => { r?; } }
            }
            Job::React(r, good, v) => {
                self.held.push(v.clone());
                match r {
                    React::Pipe(i) => { self.held.push(Obj(i)); if good { self.resolve(i, v) } else { self.settle(i, false, v) } }
                    React::Resume(i) => { self.held.push(Obj(i)); self.wake_up(i, if good { 0 } else { 1 }, v)? }
                    React::Call { good: a, bad: b, next } => {
                        self.held.extend([a.clone(), b.clone()]);
                        self.held.extend(next.map(Obj));
                        let f = if good { a } else { b };
                        let r = if self.callable(&f) { self.call(&f, &Undef, &[v]) } else if good { Ok(v) } else { thrown(v) };
                        match (r, next) { (Ok(v), Some(n)) => self.resolve(n, v), (Err(Err::Throw(e)), Some(n)) => self.settle(n, false, e), (Err(e @ Err::Stop(_)), _) => return Err(e), (Err(Err::Throw(e)), None) => return thrown(e), _ => {} }
                    }
                }
            }
        }
        Ok(())
    }

    // --- Funciones que se paran -------------------------------------------

    /// Guarda el marco actual y lo saca de la pila.
    fn pause(&mut self, kind: u8) -> Id {
        let f = self.frames.pop().expect("marco");
        let at = f.base;
        let stack = self.stack.split_off(at);
        self.stack.truncate(at - 2);
        let id = match f.paused {
            Some(i) => i,
            None => {
                let proto = match kind { 1 => self.proto(p::Object), k => { let me = Obj(f.me); let h = self.nest; self.nest += 1; let g = self.get(&me, k::prototype).ok().and_then(|v| v.obj()); self.nest = h; g.unwrap_or_else(|| self.proto(if k == 0 { p::Generator } else { p::AsyncGenerator })) } };
                self.alloc(Some(proto), Class::Paused(Box::new(Paused { frame: None, stack: vec![], running: false, promise: None, queue: VecDeque::new(), kind, done: false })))
            }
        };
        if let Class::Paused(p) = &mut self.o(id).class { let mut f = f; f.paused = Some(id); p.frame = Some(Box::new(f)); p.stack = stack; p.running = false }
        self.realm = self.frames.last().map_or(self.realm, |f| f.realm);
        id
    }
    /// Sigue una función parada: 0 con un valor, 1 con un fallo, 2 para acabar.
    pub fn resume(&mut self, id: Id, mode: u8, v: Val) -> Res {
        let Class::Paused(p) = &mut self.o(id).class else { return self.type_error("next method called on incompatible receiver") };
        if p.running { return self.type_error("Generator is already running") }
        let Some(mut f) = p.frame.take() else { return match mode { 1 => thrown(v), 2 => Ok(v), _ => Ok(Undef) } };
        let stack = std::mem::take(&mut p.stack);
        let fresh = f.pc > 0 && matches!(f.code.ops.get(f.pc - 1), Some(Op::Start));
        if fresh && mode > 0 { p.done = true; return if mode == 1 { thrown(v) } else { Ok(v) } }
        p.running = true;
        if self.nest > 220 { return self.range_error("Maximum call stack size exceeded") }
        self.stack.push(Obj(id));
        self.stack.push(Undef);
        f.base = self.stack.len();
        f.stop = true;
        let raw = matches!(f.code.ops.get(f.pc - 1), Some(Op::YieldRaw));
        self.realm = f.realm;
        let bottom = f.base - 2;
        self.stack.extend(stack);
        self.frames.push(*f);
        let held = self.held.len();
        self.nest += 1;
        let r = if raw { self.stack.push(v); self.stack.push(Num(mode as f64)); self.run() }
            else if mode == 0 { if !fresh { self.stack.push(v) } self.run() }
            else { match self.unwind(if mode == 1 { Err::Throw(v) } else { Err::Return(v) }) { Ok(Some(v)) => Ok(v), Ok(None) => self.run(), Err(e) => Err(e) } };
        self.nest -= 1;
        self.held.truncate(held);
        self.stack.truncate(bottom);
        if self.nest > 0 { if let Ok(v @ Obj(_)) | Err(Err::Throw(v @ Obj(_))) = &r { self.held.push(v.clone()) } }
        if let Class::Paused(p) = &mut self.o(id).class { p.running = false; if p.frame.is_none() { p.done = true } }
        r
    }
    /// Sigue una función `async` cuando llega lo que esperaba.
    fn wake_up(&mut self, id: Id, mode: u8, v: Val) -> Res<()> {
        let r = self.resume(id, mode, v);
        let Class::Paused(p) = &self.r(id).class else { return Ok(()) };
        let (kind, done, promise) = (p.kind, p.done, p.promise);
        if let Err(e @ Err::Stop(_)) = r { return Err(e) }
        if kind == 1 {
            if done { if let Some(i) = promise { match r { Ok(v) => self.resolve(i, v), Err(Err::Throw(e)) => self.settle(i, false, e), _ => {} } } }
            return Ok(());
        }
        self.agen_after(id, r)
    }
    pub fn result(&mut self, v: Val, done: bool) -> Val { let o = self.object(); self.init(o, k::value, v); self.init(o, k::done, Bool(done)); Obj(o) }
    /// Petición a un generador `async`: se atienden de una en una.
    pub fn agen_ask(&mut self, id: Id, mode: u8, v: Val) -> Res {
        let pr = self.promise();
        self.held.push(Obj(pr));
        let Class::Paused(p) = &mut self.o(id).class else { return self.type_error("next method called on incompatible receiver") };
        p.queue.push_back((mode, v, pr));
        if p.queue.len() == 1 { self.agen_step(id)? }
        Ok(Obj(pr))
    }
    fn agen_step(&mut self, id: Id) -> Res<()> {
        loop {
            let Class::Paused(p) = &mut self.o(id).class else { return Ok(()) };
            let Some((mode, v, pr)) = p.queue.front().cloned() else { return Ok(()) };
            if p.done || mode > 0 && p.frame.as_ref().is_some_and(|f| matches!(f.code.ops.get(f.pc.wrapping_sub(1)), Some(Op::Start))) {
                p.done = true;
                p.frame = None;
                p.queue.pop_front();
                match mode { 1 => self.settle(pr, false, v), m => { let r = self.result(if m == 0 { Undef } else { v }, true); self.resolve(pr, r) } }
                continue;
            }
            let r = self.resume(id, mode, v);
            return self.agen_after(id, r);
        }
    }
    fn agen_after(&mut self, id: Id, r: Res) -> Res<()> {
        let Class::Paused(p) = &mut self.o(id).class else { return Ok(()) };
        // Parado en un `await`: nadie recibe nada todavía.
        if !p.done && p.frame.as_ref().is_some_and(|f| matches!(f.code.ops.get(f.pc - 1), Some(Op::Await))) { return Ok(()) }
        let done = p.done;
        let Some((_, _, pr)) = p.queue.pop_front() else { return Ok(()) };
        match r { Ok(v) => { let r = self.result(v, done); self.resolve(pr, r) } Err(Err::Throw(e)) => self.settle(pr, false, e), Err(e) => return Err(e) }
        self.agen_step(id)
    }

    // --- Ejecución --------------------------------------------------------

    /// Busca quién atiende un fallo. `Some` si con eso termina la ejecución.
    fn unwind(&mut self, mut e: Err) -> Res<Option<Val>> {
        loop {
            let Some(f) = self.frames.last_mut() else { return Err(e) };
            let base = f.base;
            while let Some(h) = f.extra.as_mut().and_then(|x| x.handlers.pop()) {
                if matches!(e, Err::Stop(_)) || !h.last && matches!(e, Err::Return(_)) { continue }
                f.scope = h.scope;
                f.pc = h.pc as usize;
                self.realm = f.realm;
                self.stack.truncate(base + h.height);
                match e { Err::Throw(v) => { self.stack.push(v); if h.last { self.stack.push(Bool(false)) } } Err::Return(v) => { self.stack.push(v); self.stack.push(Bool(true)) } _ => {} }
                return Ok(None);
            }
            let stop = f.stop;
            if let Err::Return(v) = e { return match self.leave(v)? { Some(v) => Ok(Some(v)), None => Ok(None) } }
            let f = self.frames.pop().expect("marco");
            self.stack.truncate(base - 2);
            self.realm = self.frames.last().map_or(self.realm, |f| f.realm);
            // El fallo de una función `async` va a su promesa.
            if f.code.is_async && !f.code.gen && f.paused.is_none() {
                if let Err::Throw(v) = e {
                    let p = self.promise();
                    self.settle(p, false, v);
                    if stop { return Ok(Some(Obj(p))) }
                    self.stack.push(Obj(p));
                    return Ok(None);
                }
            }
            if stop { return Err(e) }
            if let Err::Return(_) = e { e = Err::Stop("retorno perdido") }
        }
    }
    /// Termina el marco actual con un valor. `Some` si hay que devolverlo fuera.
    fn leave(&mut self, v: Val) -> Res<Option<Val>> {
        let f = self.frames.pop().expect("marco");
        let mut v = v;
        if f.ctor && !matches!(v, Obj(_)) { v = f.this }
        self.stack.truncate(f.base - 2);
        self.realm = self.frames.last().map_or(self.realm, |f| f.realm);
        if f.code.is_async && !f.code.gen && f.paused.is_none() { let p = self.promise(); self.held.push(Obj(p)); self.resolve(p, v); self.held.pop(); v = Obj(p) }
        if f.stop { return Ok(Some(v)) }
        self.stack.push(v);
        Ok(None)
    }
    fn tick(&mut self, floor: usize) -> Res<()> {
        self.held.truncate(floor);
        self.steps = self.steps.saturating_sub(1024);
        if self.steps == 0 { return Err(Err::Stop("step budget")) }
        if Instant::now() > self.until { return Err(Err::Stop("time budget")) }
        if self.heap.fresh > self.heap.limit { self.clean(); if self.heap.count > 12_000_000 { return Err(Err::Stop("memory budget")) } }
        Ok(())
    }

    // La pila, sin comprobaciones de más: quien compila no saca lo que no ha metido.
    #[inline(always)]
    fn drop_in(&mut self, v: Val) {
        let n = self.stack.len();
        if n == self.stack.capacity() { self.more() }
        // Seguro: hay sitio para uno, y lo de ahí no tiene dueño.
        unsafe { v.write_to(self.stack.as_mut_ptr().add(n)); self.stack.set_len(n + 1) }
    }
    #[cold]
    #[inline(never)]
    fn more(&mut self) { let n = self.stack.len().max(4096); self.stack.reserve(n) }
    #[inline(always)]
    fn take(&mut self) -> Val {
        let n = self.stack.len();
        if n == 0 { return Undef }
        // Seguro: el último existe, y al acortar deja de ser de la pila.
        unsafe { self.stack.set_len(n - 1); Val::read_from(self.stack.as_ptr().add(n - 1)) }
    }
    /// Cambia un valor de la pila por otro.
    #[inline(always)]
    fn fit(&mut self, i: usize, v: Val) {
        let slot = &mut self.stack[i] as *mut Val;
        // Seguro: lo viejo se saca antes de escribir encima, y se suelta después.
        unsafe { let old = Val::read_from(slot); v.write_to(slot); drop(old) }
    }
    /// Una propiedad que es un dato, propia o heredada, con ayuda de dónde
    /// estaba la última vez. Nada si hay que buscarla con más cuidado.
    #[inline]
    fn quick(&self, start: Id, key: Key, hint: &std::cell::Cell<u16>) -> Option<Val> {
        let mut at = start;
        loop {
            let o = &self.heap.objs[at as usize];
            if o.lazy { return None }
            match o.class { Class::Plain | Class::Closure(_) | Class::Native(..) | Class::Host(..) | Class::Promise(_) | Class::Map(_) | Class::Set(_) | Class::RegExp(_) | Class::Date(_) => {} Class::Array(_) if key.index().is_none() && key != k::length => {} Class::Prim(_) if key.index().is_none() && key != k::length => {} _ => return None }
            let h = hint.get() as usize;
            let x = if o.props.hint(h, key) { h } else { match o.props.find(key) { Some(x) => { hint.set(x as u16); x } None => { at = o.proto?; continue } } };
            let v = &o.props.at(x).val;
            return if let Pair(_) = v { None } else { Some(v.clone()) };
        }
    }

    /// Llama a una función corriente sin pasar por `begin`. Falso, sin haber
    /// tocado nada, si no lo es.
    #[inline(always)]
    fn dash(&mut self, n: usize, pc: usize) -> bool {
        let bottom = self.stack.len() - n - 2;
        let Obj(me) = self.stack[bottom] else { return false };
        let Class::Closure(c) = &self.heap.objs[me as usize].class else { return false };
        let code = CodeRef(Rc::as_ptr(&c.code));
        let depth = self.frames.len();
        if !code.simple || depth > 8999 { return false }
        let (scope, home, realm) = (c.scope, c.home, c.realm);
        let (this, newt) = if code.arrow { (c.this.clone(), c.newt.clone()) } else {
            let t = &mut self.stack[bottom + 1];
            (match t { Obj(_) => Val::clone(t), _ if code.strict => std::mem::take(t), Undef | Null | Empty => Obj(self.realms[realm as usize].global), _ => return false }, Undef)
        };
        let base = bottom + 2;
        let (params, end) = (code.params as usize, base + code.locals as usize);
        if n > params { self.cut(base + params) }
        if end > self.stack.capacity() { let more = end - self.stack.len() + 4096; self.stack.reserve(more) }
        // Seguro: cabe, y de `len` a `end` no hay nada que soltar.
        unsafe {
            let p = self.stack.as_mut_ptr();
            for i in self.stack.len()..end { Undef.write_to(p.add(i)) }
            if end > self.stack.len() { self.stack.set_len(end) }
        }
        if let Some(f) = self.frames.last_mut() { f.pc = pc }
        self.frames.push(Frame { plain: true, code, pc: 0, base, scope, this, me, newt, extra: None, ctor: false, stop: false, paused: None, home, realm });
        self.realm = realm;
        true
    }
    /// Acorta la pila hasta `to`.
    #[inline(always)]
    fn cut(&mut self, to: usize) {
        let n = self.stack.len();
        if to >= n { return }
        // Seguro: primero dejan de ser de la pila y luego se suelta cada uno.
        unsafe { self.stack.set_len(to); let p = self.stack.as_mut_ptr(); for i in to..n { drop(Val::read_from(p.add(i))) } }
    }

    /// Dos números con una cuenta que no falla.
    #[inline(always)]
    fn sum(b: Bin, x: f64, y: f64) -> Val {
        match b {
            Bin::Add => Num(x + y), Bin::Sub => Num(x - y), Bin::Mul => Num(x * y), Bin::Div => Num(x / y), Bin::Lt => Bool(x < y), Bin::Gt => Bool(x > y), Bin::Le => Bool(x <= y), Bin::Ge => Bool(x >= y), Bin::Seq | Bin::Eq => Bool(x == y), Bin::Sne | Bin::Ne => Bool(x != y),
            Bin::And => Num((to_i32(x) & to_i32(y)) as f64), Bin::Or => Num((to_i32(x) | to_i32(y)) as f64), Bin::Xor => Num((to_i32(x) ^ to_i32(y)) as f64),
            Bin::Shl => Num((to_i32(x) << (to_i32(y) & 31)) as f64), Bin::Shr => Num((to_i32(x) >> (to_i32(y) & 31)) as f64), Bin::Ushr => Num((to_i32(x) as u32 >> (to_i32(y) & 31)) as f64), Bin::Mod => Num(x % y),
            _ => Undef,
        }
    }
    #[inline(always)]
    fn cmp(b: Bin, x: f64, y: f64) -> bool { match b { Bin::Lt => x < y, Bin::Gt => x > y, Bin::Le => x <= y, Bin::Ge => x >= y, Bin::Seq | Bin::Eq => x == y, _ => x != y } }
    /// `o[n]` con una lista o unos números, si no hay nada raro.
    #[inline(always)]
    fn pick(&mut self, o: &Val, k: &Val) -> Option<Val> {
        let (Obj(i), Num(x)) = (o, k) else { return None };
        let at = *x as usize;
        if at as f64 != *x { return None }
        match &self.heap.objs[*i as usize].class { Class::Array(a) => a.get(at).filter(|v| !matches!(v, Empty)).cloned(), Class::Typed(..) => self.typed_get(*i, at), _ => None }
    }

    fn run(&mut self) -> Res {
        // Cada cuánto se mira el reloj y la memoria.
        let tank = if self.heap.least < 200_000 { 1u32 } else { 1024 };
        let mut fuel = tank;
        // Lo que sujetan quienes han llamado aquí. Lo que se sujete después es de
        // instrucciones ya acabadas: en la próxima pausa se puede soltar.
        let floor = self.held.len();
        'frame: loop {
            let f = self.frames.last().expect("marco");
            // Seguro: el marco tiene su código, y mientras se ejecuta nadie lo suelta:
            // al quitarlo o al parar se vuelve a empezar por aquí.
            let code: &Code = unsafe { &*f.code.0 };
            let mut here = f.scope;
            let ops = &code.ops[..];
            let (mut pc, base) = (f.pc, f.base);
            macro_rules! save { () => { if let Some(f) = self.frames.last_mut() { f.pc = pc } } }
            macro_rules! fail { ($e:expr) => {{ save!(); match self.unwind($e) { Ok(None) => continue 'frame, Ok(Some(v)) => return Ok(v), Err(e) => return Err(e) } }} }
            // El marco nuevo ya está puesto y el viejo, guardado.
            macro_rules! fail_new { ($e:expr) => {{ match self.unwind($e) { Ok(None) => continue 'frame, Ok(Some(v)) => return Ok(v), Err(e) => return Err(e) } }} }
            macro_rules! ok { ($e:expr) => { match $e { Ok(v) => v, Err(e) => fail!(e) } } }
            macro_rules! pop { () => { self.take() } }
            macro_rules! push { ($v:expr) => {{ let v = $v; self.drop_in(v) }} }
            macro_rules! scope { ($h:expr) => {{ let mut s = here.unwrap_or(0); for _ in 0..$h { s = self.heap.scopes[s as usize].up.unwrap_or(0) } s as usize }} }
            macro_rules! call { ($n:expr, $newt:expr) => {{ save!(); match self.begin($n, $newt, false) { Ok(true) => { fuel = fuel.saturating_sub(4); if fuel == 0 { fuel = tank; if let Err(e) = self.tick(floor) { fail!(e) } } continue 'frame } Ok(false) => {} Err(e) => fail!(e) } }} }
            loop {
                let op = &ops[pc];
                pc += 1;
                match op {
                    Op::Nop => {}
                    Op::Const(i) => push!(code.consts[*i as usize].clone()),
                    Op::Int(n) => push!(Num(*n as f64)),
                    Op::Undef => push!(Undef), Op::Null => push!(Null), Op::True => push!(Bool(true)), Op::False => push!(Bool(false)), Op::Hole => push!(Empty),
                    Op::Pop => { let _ = pop!(); }
                    Op::Dup => { let v = self.stack[self.stack.len() - 1].clone(); push!(v) }
                    Op::Dup2 => { let n = self.stack.len(); let (a, b) = (self.stack[n - 2].clone(), self.stack[n - 1].clone()); push!(a); push!(b) }
                    Op::Swap => { let n = self.stack.len(); self.stack.swap(n - 1, n - 2) }
                    Op::RotL => { let n = self.stack.len(); self.stack[n - 3..].rotate_left(1) }
                    Op::RotR => { let n = self.stack.len(); self.stack[n - 3..].rotate_right(1) }
                    Op::GetLoc(i) => { let v = self.stack[base + *i as usize].clone(); push!(v) }
                    Op::LocLoc(a, b) => { let v = self.stack[base + *a as usize].clone(); push!(v); let v = self.stack[base + *b as usize].clone(); push!(v); pc += 1 }
                    Op::LocProp(_) | Op::ThisProp => {
                        let v = if let Op::LocProp(i) = op { &self.stack[base + *i as usize] } else { &self.frames[self.frames.len() - 1].this };
                        if let (Obj(o), Op::GetProp(n, hint)) = (v, &ops[pc]) { if let Some(v) = self.quick(*o, *n, hint) { push!(v); pc += 1; continue } }
                        let v = v.clone();
                        push!(v)
                    }
                    Op::LocIdx(i) => {
                        let (top, k) = (self.stack.len() - 1, base + *i as usize);
                        let (o, n) = (self.stack[top].clone(), self.stack[k].clone());
                        if let Some(v) = self.pick(&o, &n) { self.fit(top, v); pc += 1; continue }
                        push!(n)
                    }
                    Op::LocLocIdx(a, b) => {
                        let (o, n) = (self.stack[base + *a as usize].clone(), self.stack[base + *b as usize].clone());
                        if let Some(v) = self.pick(&o, &n) { push!(v); pc += 2; continue }
                        push!(o)
                    }
                    Op::LocBin(i) => {
                        let top = self.stack.len() - 1;
                        if let (Num(x), Num(y), Op::Bin(b)) = (&self.stack[top], &self.stack[base + *i as usize], &ops[pc]) { let v = Self::sum(*b, *x, *y); self.fit(top, v); pc += 1; continue }
                        let v = self.stack[base + *i as usize].clone();
                        push!(v)
                    }
                    Op::IntBin(n) => {
                        let top = self.stack.len() - 1;
                        if let (Num(x), Op::Bin(b)) = (&self.stack[top], &ops[pc]) { let v = Self::sum(*b, *x, *n as f64); self.fit(top, v); pc += 1; continue }
                        push!(Num(*n as f64))
                    }
                    Op::LocCmp(i) => {
                        let top = self.stack.len() - 1;
                        if let (Num(x), Num(y), Op::CmpJmpF(b, to)) = (&self.stack[top], &self.stack[base + *i as usize], &ops[pc]) { let r = Self::cmp(*b, *x, *y); let _ = pop!(); if r { pc += 1 } else { pc = *to as usize } continue }
                        let v = self.stack[base + *i as usize].clone();
                        push!(v)
                    }
                    Op::Tee(i) => { let v = self.stack[self.stack.len() - 1].clone(); self.fit(base + *i as usize, v); pc += 1 }
                    Op::KeepPopT(t) => if self.stack[self.stack.len() - 1].truth() { pc = *t as usize } else { let _ = pop!(); pc += 1 },
                    Op::KeepPopF(t) => if !self.stack[self.stack.len() - 1].truth() { pc = *t as usize } else { let _ = pop!(); pc += 1 },
                    Op::SetLoc(i) => { let v = pop!(); self.fit(base + *i as usize, v) }
                    Op::EmptyLoc(i) => self.stack[base + *i as usize] = Empty,
                    Op::GetLocT(i, n) => { let v = self.stack[base + *i as usize].clone(); if let Empty = v { save!(); let e = self.early(*n); fail!(e) } push!(v) }
                    Op::CheckLoc(i, n) => if let Empty = self.stack[base + *i as usize] { save!(); let e = self.early(*n); fail!(e) },
                    Op::GetVar(h, i) => { let s = scope!(*h); let v = self.heap.scopes[s].vars[*i as usize].clone(); push!(v) }
                    Op::SetVar(h, i) => { let s = scope!(*h); let v = pop!(); self.heap.scopes[s].vars[*i as usize] = v }
                    Op::GetVarT(h, i, n) => { let s = scope!(*h); let v = self.heap.scopes[s].vars[*i as usize].clone(); if let Empty = v { save!(); let e = self.early(*n); fail!(e) } push!(v) }
                    Op::CheckVar(h, i, n) => { let s = scope!(*h); if let Empty = self.heap.scopes[s].vars[*i as usize] { save!(); let e = self.early(*n); fail!(e) } }
                    Op::GetGlob(n, hint) if { let r = &self.realms[self.realm as usize]; let o = &self.heap.objs[r.global as usize]; let h = hint.get() as usize; h > 0 && o.props.hint(h - 1, *n) && !matches!(o.props.at(h - 1).val, Pair(_)) } => { let v = self.heap.objs[self.realms[self.realm as usize].global as usize].props.at(hint.get() as usize - 1).val.clone(); push!(v) }
                    Op::GetGlob(n, _) | Op::TypeGlob(n) => {
                        save!();
                        let r = &self.realms[self.realm as usize];
                        let g = r.global;
                        // Los `let` de fuera mandan; lo demás se apunta para la próxima.
                        if let (Op::GetGlob(_, hint), false) = (op, r.lex.contains_key(n)) { if let Some(x) = self.heap.objs[g as usize].props.find(*n) { hint.set(x as u32 + 1) } }
                        if let Some((v, _)) = r.lex.get(n) { let v = v.clone(); if let Empty = v { let e = self.early(*n); fail!(e) } push!(v) }
                        else if let Some(p) = self.heap.objs[g as usize].props.get(*n).filter(|p| !matches!(p.val, Pair(_))) { let v = p.val.clone(); push!(v) }
                        else if ok!(self.has(g, *n)) { let v = ok!(self.get(&Obj(g), *n)); push!(v) }
                        else if let Some(v) = self.named.and_then(|f| f(self, *n)) { push!(v) }
                        else if matches!(op, Op::TypeGlob(_)) { push!(Undef) }
                        else { let t = self.names.text(*n); let e = self.error(p::ReferenceError, &format!("{t} is not defined")); fail!(Err::Throw(e)) }
                    }
                    Op::SetGlob(n, hint) if { let r = &self.realms[self.realm as usize]; let o = &self.heap.objs[r.global as usize]; let h = hint.get() as usize; h > 0 && o.props.hint(h - 1, *n) && { let p = o.props.at(h - 1); p.flags & W != 0 && !matches!(p.val, Pair(_)) } } => { let v = pop!(); let g = self.realms[self.realm as usize].global; self.o(g).props.at_mut(hint.get() as usize - 1).val = v }
                    Op::SetGlob(n, hint) => {
                        if !self.realms[self.realm as usize].lex.contains_key(n) { let g = self.realms[self.realm as usize].global; if let Some(x) = self.r(g).props.find(*n) { hint.set(x as u32 + 1) } }
                        save!();
                        let v = pop!();
                        let r = self.realm as usize;
                        if let Some(slot) = self.realms[r].lex.get_mut(n) {
                            if let Empty = slot.0 { let e = self.early(*n); fail!(e) }
                            if slot.1 { let e = self.error(p::TypeError, "Assignment to constant variable."); fail!(Err::Throw(e)) }
                            slot.0 = v;
                        } else {
                            let g = self.realms[r].global;
                            if code.strict && !ok!(self.has(g, *n)) { let t = self.names.text(*n); let e = self.error(p::ReferenceError, &format!("{t} is not defined")); fail!(Err::Throw(e)) }
                            ok!(self.set(&Obj(g), *n, v, code.strict));
                        }
                    }
                    Op::InitGlob(n) => { let v = pop!(); if let Some(s) = self.realms[self.realm as usize].lex.get_mut(n) { s.0 = v } else { let g = self.realms[self.realm as usize].global; self.o(g).props.put(*n, v, WEC) } }
                    Op::DeclVar(n) => { save!(); let g = self.realms[self.realm as usize].global; if !ok!(self.has(g, *n)) { self.o(g).props.put(*n, Undef, W | E) } }
                    Op::DeclFn(n) => { save!(); let v = pop!(); let g = self.realms[self.realm as usize].global; let old = self.r(g).props.get(*n).map(|p| p.flags); if old.is_some_and(|f| f & C == 0) { ok!(self.set(&Obj(g), *n, v, false)) } else { self.o(g).props.put(*n, v, W | E) } }
                    Op::EvalVar(n) => {
                        save!();
                        let r = &self.realms[self.realm as usize];
                        let g = r.global;
                        if r.lex.contains_key(n) { let e = self.twice(*n); fail!(e) }
                        if self.r(g).props.get(*n).is_none() {
                            if self.r(g).fixed { let t = self.names.text(*n); let e = self.error(p::TypeError, &format!("Cannot declare global variable '{t}'")); fail!(Err::Throw(e)) }
                            self.o(g).props.put(*n, Undef, WEC)
                        }
                    }
                    Op::EvalFn(n) => {
                        save!();
                        let v = pop!();
                        let r = &self.realms[self.realm as usize];
                        let g = r.global;
                        if r.lex.contains_key(n) { let e = self.twice(*n); fail!(e) }
                        let old = self.r(g).props.get(*n).map(|p| (p.flags, matches!(p.val, Pair(_))));
                        let bad = match old { None => self.r(g).fixed, Some((f, pair)) => f & C == 0 && (pair || f & (W | E) != W | E) };
                        if bad { let t = self.names.text(*n); let e = self.error(p::TypeError, &format!("Cannot declare global function '{t}'")); fail!(Err::Throw(e)) }
                        if old.is_some_and(|f| f.0 & C == 0) { ok!(self.set(&Obj(g), *n, v, false)) } else { self.o(g).props.put(*n, v, WEC) }
                    }
                    Op::EvalLoc(h, n) => {
                        let s = scope!(*h);
                        let o = match self.heap.scopes[s].vars[0] { Obj(o) => o, _ => { save!(); let o = self.alloc(None, Class::Plain); self.heap.scopes[s].vars[0] = Obj(o); o } };
                        if self.r(o).props.get(*n).is_none() { self.o(o).props.put(*n, Undef, WEC) }
                    }
                    Op::Twice(n) => { save!(); let e = self.twice(*n); fail!(e) }
                    Op::DeclLex(n, c) => {
                        let r = &mut self.realms[self.realm as usize];
                        if r.lex.contains_key(n) { save!(); let t = self.names.text(*n); let e = self.error(p::SyntaxError, &format!("Identifier '{t}' has already been declared")); fail!(Err::Throw(e)) }
                        r.lex.insert(*n, (Empty, *c));
                    }
                    Op::PushScope(n) => { let up = here; let s = self.heap.scope(*n as usize, up); here = Some(s); if let Some(f) = self.frames.last_mut() { f.scope = here } }
                    Op::PopScope => { here = here.and_then(|s| self.heap.scopes[s as usize].up); if let Some(f) = self.frames.last_mut() { f.scope = here } }
                    Op::CopyScope => {
                        let s = scope!(0);
                        let (vars, up) = (self.heap.scopes[s].vars.clone(), self.heap.scopes[s].up);
                        let n = self.heap.scope(vars.len(), up);
                        self.heap.scopes[n as usize].vars = vars;
                        here = Some(n);
                        if let Some(f) = self.frames.last_mut() { f.scope = here }
                    }
                    Op::This => { let v = self.frames[self.frames.len() - 1].this.clone(); push!(v) }
                    Op::NewTarget => { let v = self.frames[self.frames.len() - 1].newt.clone(); push!(v) }
                    Op::Callee => { let v = Obj(self.frames[self.frames.len() - 1].me); push!(v) }
                    Op::ImportMeta => { let o = self.object(); push!(Obj(o)) }
                    Op::Arguments => { let v = self.arguments(); push!(v) }
                    Op::Rest(n) => { let a = self.frames.last().and_then(|f| f.extra.as_ref()?.args.as_ref()).map(|a| a.iter().skip(*n as usize).cloned().collect()).unwrap_or_default(); let v = self.array(a); push!(v) }
                    Op::HomeCtor => {
                        save!();
                        let h = self.frames.last().and_then(|f| f.home);
                        let c = match h { Some(h) => ok!(self.get(&Obj(h), k::constructor)), None => Undef };
                        let up = match c { Obj(i) => ok!(self.proto_of(i)).map_or(Null, Obj), _ => Undef };
                        if !self.is_ctor(&up) { let e = self.error(p::TypeError, "Super constructor is not a constructor"); fail!(Err::Throw(e)) }
                        push!(up);
                    }
                    Op::GetProp(n, hint) => {
                        let top = self.stack.len() - 1;
                        if let Obj(i) = self.stack[top] {
                            if let Some(v) = self.quick(i, *n, hint) { self.fit(top, v); continue }
                            if let (Class::Array(a), k::length) = (&self.heap.objs[i as usize].class, *n) { let v = Num(a.len() as f64); self.fit(top, v); continue }
                        }
                        save!();
                        let o = std::mem::take(&mut self.stack[top]);
                        let v = match self.get(&o, *n) { Ok(v) => v, Err(e) => fail!(e) };
                        self.fit(top, v);
                    }
                    Op::GetMethod(n, hint) => {
                        let top = self.stack.len() - 1;
                        let start = match &self.stack[top] { Obj(i) => Some(*i), Str(_) if *n != k::length => Some(self.realms[self.realm as usize].protos[p::String]), _ => None };
                        if let Some(v @ Obj(_)) = start.and_then(|i| self.quick(i, *n, hint)) { let o = std::mem::take(&mut self.stack[top]); self.fit(top, v); push!(o); continue }
                        save!();
                        let o = self.stack[self.stack.len() - 1].clone();
                        let v = ok!(self.get(&o, *n));
                        if !matches!(v, Obj(_)) && !o.nullish() { let t = self.key_text(*n); if !self.callable(&v) && matches!(ops[pc..].iter().find(|o| matches!(o, Op::Call(_) | Op::Swap | Op::CallArr)), Some(Op::Call(0))) && matches!(ops[pc], Op::Call(0)) { let e = self.error(p::TypeError, &format!("{t} is not a function")); fail!(Err::Throw(e)) } }
                        let top = self.stack.len() - 1;
                        self.fit(top, v);
                        push!(o);
                    }
                    Op::SetProp(n, hint) | Op::SetPropPop(n, hint) => {
                        let v = pop!();
                        let top = self.stack.len() - 1;
                        if let Obj(i) = self.stack[top] {
                            let o = &mut self.heap.objs[i as usize];
                            if !o.lazy && matches!(o.class, Class::Plain) {
                                let h = hint.get() as usize;
                                let x = if o.props.hint(h, *n) { Some(h) } else { let x = o.props.find(*n); if let Some(x) = x { hint.set(x as u16) } x };
                                if let Some(x) = x { let p = o.props.at_mut(x); if p.flags & W != 0 && !matches!(p.val, Pair(_)) { if let Op::SetPropPop(..) = op { p.val = v; let _ = pop!(); pc += 1; continue } p.val = v.clone(); self.fit(top, v); continue } }
                            }
                        }
                        save!();
                        let o = std::mem::replace(&mut self.stack[top], v.clone());
                        ok!(self.set(&o, *n, v, code.strict));
                    }
                    Op::GetIdx => {
                        let n = self.stack.len();
                        if let (Obj(i), Num(x)) = (&self.stack[n - 2], &self.stack[n - 1]) {
                            let at = *x as usize;
                            if at as f64 == *x {
                                let v = match &self.heap.objs[*i as usize].class { Class::Array(a) => a.get(at).filter(|v| !matches!(v, Empty)).cloned(), Class::Typed(..) => self.typed_get(*i, at), _ => None };
                                if let Some(v) = v { let _ = pop!(); self.fit(n - 2, v); continue }
                            }
                        }
                        save!();
                        let v = ok!(self.get_idx(false));
                        push!(v);
                    }
                    Op::GetIdxMethod => { save!(); let o = self.stack[self.stack.len() - 2].clone(); let v = ok!(self.get_idx(false)); push!(v); push!(o) }
                    Op::SetIdx => {
                        let v = pop!();
                        let n = self.stack.len();
                        if let (Obj(i), Num(x)) = (&self.stack[n - 2], &self.stack[n - 1]) {
                            let (i, at) = (*i, *x as usize);
                            if at as f64 == *x {
                                let o = &mut self.heap.objs[i as usize];
                                let done = match &mut o.class { Class::Array(a) if !o.frozen => if let Some(s) = a.get_mut(at).filter(|s| !matches!(s, Empty)) { *s = v.clone(); true } else { false }, Class::Typed(_, kind, ..) if matches!(v, Num(_)) && at < Key::MOST as usize && !matches!(kind, Kind::I64 | Kind::U64) => { let _ = self.typed_set(i, at, &v); true } _ => false };
                                if done { let _ = pop!(); self.fit(n - 2, v); continue }
                            }
                        }
                        save!();
                        let key = pop!();
                        let o = std::mem::replace(&mut self.stack[n - 2], v.clone());
                        if o.nullish() { ok!(self.set(&o, k::empty, v, true)) } else { let key = ok!(self.to_key(&key)); ok!(self.set(&o, key, v, code.strict)) }
                    }
                    Op::DelProp(n) => {
                        save!();
                        let o = pop!();
                        let o = if let Undef = o { if matches!(ops[pc.saturating_sub(2)], Op::Undef) { self.realms[self.realm as usize].global } else { ok!(self.to_object(&o)) } } else { ok!(self.to_object(&o)) };
                        let r = ok!(self.delete(o, *n));
                        if !r && code.strict { let t = self.key_text(*n); let e = self.error(p::TypeError, &format!("Cannot delete property '{t}'")); fail!(Err::Throw(e)) }
                        push!(Bool(r));
                    }
                    Op::DelIdx => { save!(); let key = pop!(); let o = pop!(); let o = ok!(self.to_object(&o)); let key = ok!(self.to_key(&key)); let r = ok!(self.delete(o, key)); if !r && code.strict { let e = self.error(p::TypeError, "Cannot delete property"); fail!(Err::Throw(e)) } push!(Bool(r)) }
                    Op::GetSuper => { save!(); let key = pop!(); let this = pop!(); let key = ok!(self.to_key(&key)); let h = self.frames.last().and_then(|f| f.home); let up = match h { Some(h) => ok!(self.proto_of(h)), None => None }; let v = match up { Some(u) => ok!(self.get_from(u, key, &this)), None => Undef }; push!(v) }
                    Op::SetSuper => { save!(); let v = pop!(); let key = pop!(); let this = pop!(); let key = ok!(self.to_key(&key)); let h = self.frames.last().and_then(|f| f.home); if let Some(u) = match h { Some(h) => ok!(self.proto_of(h)), None => None } { ok!(self.set_on(u, key, v.clone(), &this)); } push!(v) }
                    Op::GetPriv | Op::GetPrivMethod => {
                        save!();
                        let key = pop!();
                        let o = pop!();
                        let v = ok!(self.private(&o, &key));
                        let v = if let Pair(p) = &v { let g = p.0.clone(); if let Undef = g { let e = self.error(p::TypeError, "'#' was defined without a getter"); fail!(Err::Throw(e)) } ok!(self.call(&g, &o, &[])) } else { v };
                        push!(v);
                        if let Op::GetPrivMethod = op { push!(o) }
                    }
                    Op::SetPriv => {
                        save!();
                        let v = pop!();
                        let key = pop!();
                        let o = pop!();
                        let old = ok!(self.private(&o, &key));
                        if let Pair(p) = &old { let s = p.1.clone(); if let Undef = s { let e = self.error(p::TypeError, "'#' was defined without a setter"); fail!(Err::Throw(e)) } ok!(self.call(&s, &o, &[v.clone()])); }
                        else if let (Obj(i), Sym(n)) = (&o, &key) { if let Some(p) = self.o(*i).props.find(*n) { let p = self.o(*i).props.at_mut(p); if p.flags & W == 0 { let e = self.error(p::TypeError, "Private method is not writable"); fail!(Err::Throw(e)) } p.val = v.clone() } }
                        push!(v);
                    }
                    Op::HasPriv => { save!(); let key = pop!(); let o = pop!(); let (Obj(i), Sym(n)) = (&o, &key) else { let e = self.error(p::TypeError, "Cannot use 'in' operator to search for a private field"); fail!(Err::Throw(e)) }; let r = self.r(*i).props.get(*n).is_some(); push!(Bool(r)) }
                    Op::AddPriv => { let v = pop!(); if let Str(s) = v { let key = self.names.symbol(s); push!(Sym(key)) } }
                    Op::ToKey => { if !matches!(self.stack[self.stack.len() - 1], Num(_) | Str(_) | Sym(_)) { save!(); let v = pop!(); let key = ok!(self.to_key(&v)); let v = match key.index() { Some(i) => Num(i as f64), None => self.names.val(key) }; push!(v) } }
                    Op::RequireObj => if self.stack[self.stack.len() - 1].nullish() { save!(); let v = pop!(); let t = self.quick_text(&v); let e = self.error(p::TypeError, &format!("Cannot destructure '{t}' as it is {t}.")); fail!(Err::Throw(e)) },
                    Op::Bin(b) | Op::BinJmpF(b) => {
                        let n = self.stack.len();
                        if let (Num(x), Num(y)) = (&self.stack[n - 2], &self.stack[n - 1]) {
                            let (x, y) = (*x, *y);
                            if let (Op::BinJmpF(_), Op::JmpF(t)) = (op, &ops[pc]) { let v = Self::sum(*b, x, y).truth(); let _ = pop!(); let _ = pop!(); if v { pc += 1 } else { pc = *t as usize } continue }
                            if let Bin::Exp | Bin::In | Bin::InstanceOf = b { save!(); let (a, c) = (Num(x), Num(y)); self.stack.truncate(n - 2); let v = ok!(self.binary(*b, &a, &c)); push!(v); continue }
                            let v = Self::sum(*b, x, y);
                            let _ = pop!();
                            self.fit(n - 2, v);
                            continue;
                        }
                        if let Bin::Seq | Bin::Sne = b { let r = self.stack[n - 2].strict(&self.stack[n - 1]) == matches!(b, Bin::Seq); let _ = pop!(); self.fit(n - 2, Bool(r)); continue }
                        save!();
                        let y = pop!();
                        let x = pop!();
                        let v = ok!(self.binary(*b, &x, &y));
                        push!(v);
                    }
                    Op::Neg => { save!(); let v = pop!(); let v = match ok!(self.numeric(&v)) { Num(n) => Num(-n), Val::Big(b) => Val::Big(Rc::new(b.neg())), v => v }; push!(v) }
                    Op::Plus => { if !matches!(self.stack[self.stack.len() - 1], Num(_)) { save!(); let v = pop!(); let n = ok!(self.to_num(&v)); push!(Num(n)) } }
                    Op::Not => { let v = pop!(); push!(Bool(!v.truth())) }
                    Op::BitNot => { save!(); let v = pop!(); let v = match ok!(self.numeric(&v)) { Num(n) => Num(!to_i32(n) as f64), Val::Big(b) => Val::Big(Rc::new(b.neg().sub(&Big::small(1)))), v => v }; push!(v) }
                    Op::TypeOf => { let v = pop!(); let t = self.type_of(&v); let t = self.kind_names.iter().find(|k| k.0 == t).map_or_else(|| js(t), |k| k.1.clone()); push!(t) }
                    Op::Inc | Op::Dec => {
                        let d = if let Op::Inc = op { 1.0 } else { -1.0 };
                        let top = self.stack.len() - 1;
                        if let Num(n) = &mut self.stack[top] { *n += d; continue }
                        save!();
                        let v = pop!();
                        let v = match ok!(self.numeric(&v)) { Num(n) => Num(n + d), Val::Big(b) => Val::Big(Rc::new(b.add(&Big::small(d as i64)))), v => v };
                        push!(v);
                    }
                    Op::ToNumeric => { if !matches!(self.stack[self.stack.len() - 1], Num(_)) { save!(); let v = pop!(); let v = ok!(self.numeric(&v)); push!(v) } }
                    Op::ToStr => { if !matches!(self.stack[self.stack.len() - 1], Str(_)) { save!(); let v = pop!(); let s = ok!(self.to_str(&v)); push!(Str(s)) } }
                    Op::AddLoc(i, d) => {
                        let at = base + *i as usize;
                        if let Num(n) = &mut self.stack[at] { *n += *d as f64; continue }
                        save!();
                        let v = self.stack[at].clone();
                        let v = match ok!(self.numeric(&v)) { Num(n) => Num(n + *d as f64), Val::Big(b) => Val::Big(Rc::new(b.add(&Big::small(*d as i64)))), v => v };
                        self.stack[at] = v;
                    }
                    Op::CmpJmpF(b, to) => {
                        let n = self.stack.len();
                        let r = if let (Num(x), Num(y)) = (&self.stack[n - 2], &self.stack[n - 1]) { match b { Bin::Lt => x < y, Bin::Gt => x > y, Bin::Le => x <= y, Bin::Ge => x >= y, Bin::Seq | Bin::Eq => x == y, _ => x != y } }
                            else if let Bin::Seq | Bin::Sne = b { self.stack[n - 2].strict(&self.stack[n - 1]) == matches!(b, Bin::Seq) }
                            else { save!(); let y = self.stack[n - 1].clone(); let x = self.stack[n - 2].clone(); ok!(self.binary(*b, &x, &y)).truth() };
                        self.stack.truncate(n - 2);
                        if !r { pc = *to as usize }
                    }
                    Op::Jmp(t) => pc = *t as usize,
                    Op::JmpF(t) => { let v = pop!(); if !v.truth() { pc = *t as usize } }
                    Op::JmpT(t) => { let v = pop!(); if v.truth() { pc = *t as usize } }
                    Op::JmpFKeep(t) => if !self.stack[self.stack.len() - 1].truth() { pc = *t as usize },
                    Op::JmpTKeep(t) => if self.stack[self.stack.len() - 1].truth() { pc = *t as usize },
                    Op::JmpNotNullKeep(t) => if !self.stack[self.stack.len() - 1].nullish() { pc = *t as usize },
                    Op::JmpNotUndef(t) => if !matches!(self.stack[self.stack.len() - 1], Undef) { pc = *t as usize },
                    Op::JmpNull(t) => { let top = self.stack.len() - 1; if self.stack[top].nullish() { self.fit(top, Undef); pc = *t as usize } }
                    Op::JmpNullPop(t) => if self.stack[self.stack.len() - 1].nullish() { self.stack.pop(); pc = *t as usize },
                    Op::Loop(t) => { pc = *t as usize; fuel -= 1; if fuel == 0 { fuel = tank; save!(); if let Err(e) = self.tick(floor) { fail!(e) } } }
                    Op::Call(n) => { if self.dash(*n as usize, pc) { fuel = fuel.saturating_sub(4); if fuel == 0 { fuel = tank; if let Err(e) = self.tick(floor) { fail_new!(e) } } continue 'frame } call!(*n as usize, None) }
                    Op::CallArr => { let v = pop!(); let n = self.spill(v); call!(n, None) }
                    Op::New(n) => { let n = *n as usize; let at = self.stack.len() - n; self.stack.insert(at, Empty); let f = self.stack[at - 1].clone(); if !self.is_ctor(&f) { save!(); let t = self.quick_text(&f); let e = self.error(p::TypeError, &format!("{t} is not a constructor")); fail!(Err::Throw(e)) } call!(n, Some(f)) }
                    Op::NewArr => { let v = pop!(); let f = self.stack[self.stack.len() - 1].clone(); if !self.is_ctor(&f) { save!(); let t = self.quick_text(&f); let e = self.error(p::TypeError, &format!("{t} is not a constructor")); fail!(Err::Throw(e)) } push!(Empty); let n = self.spill(v); call!(n, Some(f)) }
                    Op::SuperCall(n) => { let n = *n as usize; let at = self.stack.len() - n; self.stack.insert(at, Empty); let t = self.frames[self.frames.len() - 1].newt.clone(); call!(n, Some(t)) }
                    Op::SuperCallArr => { let v = pop!(); push!(Empty); let n = self.spill(v); let t = self.frames[self.frames.len() - 1].newt.clone(); call!(n, Some(t)) }
                    Op::Eval(n, v) => {
                        let n = *n as usize;
                        let at = self.stack.len() - n - 2;
                        if matches!(self.stack[at], Obj(i) if i == self.realms[self.realm as usize].eval) {
                            save!();
                            let src = if n > 0 { self.stack[at + 2].clone() } else { Undef };
                            let r = ok!(self.direct_eval(&src, code.views[*v as usize].clone()));
                            self.stack.truncate(at);
                            push!(r);
                        } else { call!(n, None) }
                    }
                    Op::EvalArr(v) => {
                        let at = self.stack.len() - 3;
                        if matches!(self.stack[at], Obj(i) if i == self.realms[self.realm as usize].eval) {
                            save!();
                            let list = self.stack[at + 2].clone();
                            let src = ok!(self.at(&list, 0));
                            let r = ok!(self.direct_eval(&src, code.views[*v as usize].clone()));
                            self.stack.truncate(at);
                            push!(r);
                        } else { let v = pop!(); let n = self.spill(v); call!(n, None) }
                    }
                    Op::OnlyOnce => { let v = pop!(); if !matches!(v, Empty) { save!(); let e = self.error(p::ReferenceError, "Super constructor may only be called once"); fail!(Err::Throw(e)) } }
                    Op::Early(n) => { save!(); let e = self.early(*n); fail!(e) }
                    Op::ArgPut(m, i) => {
                        let v = pop!();
                        if let Obj(o) = self.stack[base + *m as usize] { if let Some(at) = self.r(o).props.find(Key::at(*i as u32)) { let p = self.o(o).props.at_mut(at); if p.flags & W != 0 && !matches!(p.val, Pair(_)) { p.val = v } } }
                    }
                    Op::ArgGet(m, i) => {
                        if let Obj(o) = self.stack[base + *m as usize] { if let Some(v) = self.r(o).props.get(Key::at(*i as u32)).filter(|p| !matches!(p.val, Pair(_))).map(|p| p.val.clone()) { let _ = pop!(); push!(v) } }
                    }
                    Op::Concat(n) => { let at = self.stack.len() - *n as usize; let parts = self.stack.split_off(at); let mut s = self.empty.clone(); for p in parts { if let Str(p) = p { s = s.concat(&p) } } push!(Str(s)) }
                    Op::TagObj(i) => { let v = self.tag_object(&self.frames[self.frames.len() - 1].code.shared(), *i); push!(v) }
                    Op::Regex(a, b) => { save!(); let (a, b) = (code.consts[*a as usize].clone(), code.consts[*b as usize].clone()); let v = ok!(super::lib::regexp(self, &a, &b)); push!(v) }
                    Op::Array(n) => { let at = self.stack.len() - *n as usize; let items = self.stack.split_off(at); let v = self.array(items); push!(v) }
                    Op::ArrPush => { let v = pop!(); if let Some(Obj(i)) = self.stack.last() { if let Class::Array(a) = &mut self.heap.objs[*i as usize].class { a.push(v) } } }
                    Op::ArrSpread => { save!(); let v = self.stack[self.stack.len() - 1].clone(); let items = ok!(self.spread(&v)); self.stack.pop(); if let Some(Obj(i)) = self.stack.last() { if let Class::Array(a) = &mut self.heap.objs[*i as usize].class { a.extend(items) } } }
                    Op::Object => { let o = self.object(); push!(Obj(o)) }
                    Op::Init(n) => { let v = pop!(); if let Some(Obj(i)) = self.stack.last() { let i = *i; self.o(i).props.put(*n, v, WEC) } }
                    Op::InitIdx => { save!(); let v = pop!(); let key = pop!(); let key = ok!(self.to_key(&key)); if let Some(Obj(i)) = self.stack.last() { let i = *i; self.o(i).props.put(key, v, WEC) } }
                    Op::Method(n) => { let v = pop!(); if let (Some(Obj(i)), Obj(f)) = (self.stack.last(), &v) { let i = *i; if let Class::Closure(c) = &mut self.o(*f).class { c.home = Some(i) } self.o(i).props.put(*n, v, WEC) } }
                    Op::MethodIdx => { save!(); let v = pop!(); let key = pop!(); let key = ok!(self.to_key(&key)); self.name_fn(&v, key, ""); if let (Some(Obj(i)), Obj(f)) = (self.stack.last(), &v) { let i = *i; if let Class::Closure(c) = &mut self.o(*f).class { c.home = Some(i) } self.o(i).props.put(key, v, WEC) } }
                    Op::Getter | Op::Setter => { save!(); let v = pop!(); let key = pop!(); let key = ok!(self.to_key(&key)); if let Some(Obj(i)) = self.stack.last() { let i = *i; self.accessor(i, key, v, matches!(op, Op::Getter), E | C) } }
                    Op::NameFn => { save!(); let n = self.stack.len(); let (key, f) = (self.stack[n - 2].clone(), self.stack[n - 1].clone()); let key = ok!(self.to_key(&key)); self.name_fn(&f, key, "") }
                    Op::Spread => { save!(); let v = self.stack[self.stack.len() - 1].clone(); let to = self.stack[self.stack.len() - 2].clone(); if let Obj(to) = to { ok!(self.copy_props(to, &v, &[])) } self.stack.pop(); }
                    Op::SetProto => { let v = pop!(); if let Some(Obj(i)) = self.stack.last() { let i = *i; match v { Obj(p) => self.o(i).proto = Some(p), Null => self.o(i).proto = None, _ => {} } } }
                    Op::ObjRest(n) => { save!(); let at = self.stack.len() - *n as usize; let keys = self.stack.split_off(at); let mut skip = vec![]; for key in &keys { skip.push(ok!(self.to_key(key))) } let v = self.stack[at - 1].clone(); let o = self.object(); self.held.push(Obj(o)); let r = self.copy_props(o, &v, &skip); self.held.pop(); ok!(r); self.stack[at - 1] = Obj(o) }
                    Op::Closure(i) => { let s = here; let f = self.closure(code.fns[*i as usize].clone(), s); push!(Obj(f)) }
                    Op::Class(derived) => {
                        save!();
                        let c = pop!();
                        let (mut up, mut cup) = (Some(self.proto(p::Object)), Some(self.proto(p::Function)));
                        if *derived {
                            let b = pop!();
                            match &b {
                                Null => up = None,
                                b if self.is_ctor(b) => { let bp = ok!(self.get(b, k::prototype)); up = match bp { Obj(i) => Some(i), Null => None, _ => { let e = self.error(p::TypeError, "Class extends value does not have valid prototype property"); fail!(Err::Throw(e)) } }; cup = b.obj() }
                                b => { let t = self.quick_text(b); let e = self.error(p::TypeError, &format!("Class extends value {t} is not a constructor or null")); fail!(Err::Throw(e)) }
                            }
                        }
                        push!(c.clone());
                        let proto = self.alloc(up, Class::Plain);
                        if let Obj(ci) = c {
                            if let Class::Closure(x) = &mut self.o(ci).class { x.home = Some(proto) }
                            self.o(ci).proto = cup;
                            self.o(ci).props.put(k::prototype, Obj(proto), 0);
                            self.hide(proto, k::constructor, Obj(ci));
                        }
                        push!(Obj(proto));
                    }
                    Op::ClassMethod(kind, fixed) => {
                        save!();
                        let f = pop!();
                        let key = pop!();
                        let n = self.stack.len();
                        let on = if *fixed { n - 2 } else { n - 1 };
                        let Obj(on) = self.stack[on] else { continue };
                        if let Obj(fi) = &f { if let Class::Closure(c) = &mut self.o(*fi).class { c.home = Some(on) } }
                        if kind & 4 != 0 { let key = ok!(self.to_key(&key)); if kind & 3 != 0 || *kind == 4 { self.name_fn(&f, key, "") } let kv = match key.index() { Some(i) => Num(i as f64), None => self.names.val(key) }; push!(kv); push!(f); continue }
                        let key = ok!(self.to_key(&key));
                        match kind { 1 | 2 => self.accessor(on, key, f, *kind == 1, C), _ => { self.name_fn(&f, key, ""); let flags = if self.names.is_private(key) { 0 } else { WC }; if self.r(on).lazy { self.wake(on) } self.o(on).props.put(key, f, flags) } }
                    }
                    Op::SetFields => {
                        let list = pop!();
                        let n = self.stack.len();
                        let f = self.fields_fn(list);
                        if let Obj(c) = self.stack[n - 2] { if let Class::Closure(c) = &mut self.o(c).class { if c.code.ctor == Some(false) { c.fields = f.clone() } } }
                        push!(f);
                    }
                    Op::DefField => {
                        save!();
                        let f = pop!();
                        let key = pop!();
                        let on = pop!();
                        let Obj(c) = on else { continue };
                        if let Obj(fi) = &f { if let Class::Closure(x) = &mut self.o(*fi).class { x.home = Some(c) } }
                        let key_ok = !matches!(key, Undef);
                        let v = if let Obj(_) = f { ok!(self.call(&f, &Obj(c), &[])) } else { Undef };
                        if key_ok { let key = ok!(self.to_key(&key)); self.name_fn(&v, key, ""); let flags = if self.names.is_private(key) { W } else { WEC }; self.wake(c); self.o(c).props.put(key, v, flags) }
                    }
                    Op::GetIter(s) => {
                        save!();
                        let v = pop!();
                        let at = base + *s as usize;
                        if let Obj(i) = v { if matches!(self.r(i).class, Class::Array(_)) && ok!(self.easy(i)) { self.stack[at] = Obj(i); self.stack[at + 1] = Num(0.0); continue } }
                        let f = if v.nullish() { Undef } else { ok!(self.get(&v, k::iterator)) };
                        if !self.callable(&f) { let t = self.quick_text(&v); let e = self.error(p::TypeError, &format!("{t} is not iterable")); fail!(Err::Throw(e)) }
                        let it = ok!(self.call(&f, &v, &[]));
                        if !matches!(it, Obj(_)) { let e = self.error(p::TypeError, "Result of the Symbol.iterator method is not an object"); fail!(Err::Throw(e)) }
                        self.stack[at] = it.clone();
                        let n = ok!(self.get(&it, k::next));
                        self.stack[at + 1] = n;
                    }
                    Op::GetAsyncIter(s) => {
                        save!();
                        let v = pop!();
                        let at = base + *s as usize;
                        let f = if v.nullish() { Undef } else { ok!(self.get(&v, k::asyncIterator)) };
                        let it = if self.callable(&f) { ok!(self.call(&f, &v, &[])) } else {
                            // Uno normal sirve: sus resultados se esperan uno a uno.
                            let f = if v.nullish() { Undef } else { ok!(self.get(&v, k::iterator)) };
                            if !self.callable(&f) { let t = self.quick_text(&v); let e = self.error(p::TypeError, &format!("{t} is not async iterable")); fail!(Err::Throw(e)) }
                            let it = ok!(self.call(&f, &v, &[]));
                            self.stack[at] = it.clone();
                            let h = self.realms[self.realm as usize].helpers.clone();
                            let w = ok!(self.prop(&h, "asyncFromSync"));
                            ok!(self.call(&w, &Undef, &[it]))
                        };
                        self.stack[at] = it.clone();
                        let n = ok!(self.get(&it, k::next));
                        self.stack[at + 1] = n;
                    }
                    Op::IterNext(s, out) => {
                        let at = base + *s as usize;
                        if let (Obj(i), Num(n)) = (&self.stack[at], &self.stack[at + 1]) {
                            let (i, n) = (*i, *n);
                            if let Class::Array(a) = &self.heap.objs[i as usize].class {
                                if let Some(v) = a.get(n as usize) { let v = if let Empty = v { Undef } else { v.clone() }; self.stack[at + 1] = Num(n + 1.0); push!(v) } else { pc = *out as usize }
                                continue;
                            }
                        }
                        save!();
                        match ok!(self.step(at)) { Some(v) => push!(v), None => pc = *out as usize }
                    }
                    Op::IterStep(s) => { save!(); let at = base + *s as usize; let v = if let Undef = self.stack[at + 1] { Undef } else { match self.step(at) { Ok(Some(v)) => v, Ok(None) => { self.stack[at + 1] = Undef; Undef } Err(e) => { self.stack[at + 1] = Undef; fail!(e) } } }; push!(v) }
                    Op::IterRest(s) => { save!(); let at = base + *s as usize; let a = self.array(vec![]); push!(a.clone()); if !matches!(self.stack[at + 1], Undef) { while let Some(v) = ok!(self.step(at)) { if let Obj(i) = &a { if let Class::Array(x) = &mut self.o(*i).class { x.push(v) } } } } self.stack[at + 1] = Undef }
                    Op::IterClose(s) | Op::IterCloseQuiet(s) => {
                        save!();
                        let at = base + *s as usize;
                        let (it, n) = (self.stack[at].clone(), std::mem::take(&mut self.stack[at + 1]));
                        if matches!(n, Undef | Num(_)) { continue }
                        let quiet = matches!(op, Op::IterCloseQuiet(_));
                        let r = self.get(&it, k::return_).and_then(|f| if f.nullish() { Ok(Obj(0)) } else { self.call(&f, &it, &[]) });
                        match r { Err(e) if !quiet || matches!(e, Err::Stop(_)) => fail!(e), Ok(v) if !quiet && !matches!(v, Obj(_)) => { let e = self.error(p::TypeError, "iterator result is not an object"); fail!(Err::Throw(e)) } _ => {} }
                    }
                    Op::IterCall(s) => { save!(); let at = base + *s as usize; let (it, n) = (self.stack[at].clone(), self.stack[at + 1].clone()); let v = ok!(self.call(&n, &it, &[])); push!(v) }
                    Op::IterCheck(out) => { save!(); let v = pop!(); if !matches!(v, Obj(_)) { let e = self.error(p::TypeError, "Iterator result is not an object"); fail!(Err::Throw(e)) } if ok!(self.get(&v, k::done)).truth() { pc = *out as usize } else { let v = ok!(self.get(&v, k::value)); push!(v) } }
                    Op::IterCloseCall(s) => { save!(); let it = self.stack[base + *s as usize].clone(); let f = ok!(self.get(&it, k::return_)); let v = if f.nullish() { let o = self.object(); Obj(o) } else { ok!(self.call(&f, &it, &[])) }; push!(v) }
                    Op::CheckObj => { let v = pop!(); if !matches!(v, Obj(_)) { save!(); let e = self.error(p::TypeError, "iterator result is not an object"); fail!(Err::Throw(e)) } }
                    Op::ForIn(s) => { save!(); let v = pop!(); let r = if v.nullish() { Undef } else { let o = ok!(self.to_object(&v)); self.stack[base + *s as usize] = Obj(o); let keys = ok!(self.for_in(o)); Obj(self.alloc(None, Class::Keys(keys, 0, o))) }; self.stack[base + *s as usize] = r }
                    Op::ForInNext(s, out) => {
                        save!();
                        let Obj(i) = self.stack[base + *s as usize] else { pc = *out as usize; continue };
                        let mut got = None;
                        while let Class::Keys(list, at, o) = &mut self.heap.objs[i as usize].class {
                            let Some(key) = list.get(*at).copied() else { break };
                            *at += 1;
                            let o = *o;
                            // Lo borrado mientras tanto ya no sale.
                            if ok!(self.has(o, key)) { got = Some(key); break }
                        }
                        match got { Some(key) => { let v = Str(self.names.str(key)); push!(v) } None => pc = *out as usize }
                    }
                    Op::Try(t) | Op::TryFinally(t) => { let height = self.stack.len() - base; if let Some(f) = self.frames.last_mut() { let scope = f.scope; f.extra().handlers.push(Handler { pc: *t, height, scope, last: matches!(op, Op::TryFinally(_)) }) } }
                    Op::EndTry => { if let Some(f) = self.frames.last_mut() { f.extra().handlers.pop(); } }
                    Op::Throw => { let v = pop!(); fail!(Err::Throw(v)) }
                    Op::Rethrow => { let r = pop!(); let v = pop!(); fail!(if r.truth() { Err::Return(v) } else { Err::Throw(v) }) }
                    Op::Await => {
                        save!();
                        let v = pop!();
                        let pr = match self.promise_of(&v) { Ok(p) => p, Err(e) => fail!(e) };
                        self.held.push(Obj(pr));
                        let gen = code.gen;
                        let first = self.frames[self.frames.len() - 1].paused.is_none();
                        let stop = self.frames[self.frames.len() - 1].stop;
                        let id = self.pause(if gen { 2 } else { 1 });
                        self.react(pr, React::Resume(id));
                        self.held.pop();
                        let out = if first { let p = self.promise(); if let Class::Paused(x) = &mut self.o(id).class { x.promise = Some(p) } Obj(p) } else { Undef };
                        if stop { return Ok(out) }
                        push!(out);
                        continue 'frame;
                    }
                    Op::Start => { save!(); let stop = self.frames[self.frames.len() - 1].stop; let id = self.pause(if code.is_async { 2 } else { 0 }); if stop { return Ok(Obj(id)) } push!(Obj(id)); continue 'frame }
                    Op::Yield | Op::YieldRaw => { save!(); let v = pop!(); let v = if let (Op::YieldRaw, true) = (op, code.is_async) { ok!(self.get(&v, k::value)) } else { v }; if let Op::YieldRaw = op { self.stack.pop(); } let raw = matches!(op, Op::YieldRaw) && !code.is_async; self.pause(0); if raw { self.raw = true } return Ok(v) }
                    Op::YieldStar(s) => {
                        save!();
                        let mode = pop!();
                        let v = pop!();
                        let at = base + *s as usize;
                        let (it, n) = (self.stack[at].clone(), self.stack[at + 1].clone());
                        let m = if let Num(m) = mode { m as u8 } else { 0 };
                        let r = ok!(self.delegate(&it, &n, m, v));
                        push!(Num(m as f64));
                        match r { Some(r) => push!(r), None => { push!(Undef) } }
                    }
                    Op::StarDone(out) => {
                        // [modo resultado]
                        save!();
                        let r = self.stack[self.stack.len() - 1].clone();
                        if !matches!(r, Obj(_)) { let e = self.error(p::TypeError, "Iterator result is not an object"); fail!(Err::Throw(e)) }
                        if ok!(self.get(&r, k::done)).truth() { let v = ok!(self.get(&r, k::value)); self.stack.pop(); push!(v); pc = *out as usize }
                    }
                    Op::StarReturn => { let v = pop!(); let m = pop!(); if matches!(m, Num(m) if m == 2.0) { fail!(Err::Return(v)) } push!(v) }
                    Op::Ret | Op::RetUndef => { let v = if let Op::Ret = op { pop!() } else { Undef }; if self.frames[self.frames.len() - 1].plain { self.cut(base - 2); self.frames.pop(); let f = &self.frames[self.frames.len() - 1]; self.realm = f.realm; push!(v); continue 'frame } match self.leave(v) { Ok(Some(v)) => return Ok(v), Ok(None) => continue 'frame, Err(e) => return Err(e) } }
                    Op::RetCtor => {
                        let this = pop!();
                        let v = pop!();
                        let v = if let Obj(_) = v { v } else if let Empty = this { save!(); let e = self.early(k::this); fail!(e) } else { this };
                        match self.leave(v) { Ok(Some(v)) => return Ok(v), Ok(None) => continue 'frame, Err(e) => return Err(e) }
                    }
                    Op::BadConst(n) => { save!(); let e = if *n == k::empty { self.error(p::SyntaxError, "Invalid left-hand side in assignment") } else { self.error(p::TypeError, "Assignment to constant variable.") }; fail!(Err::Throw(e)) }
                    Op::HasWith(_) if matches!(self.stack[self.stack.len() - 1], Undef) => push!(Bool(false)),
                    Op::HasWith(n) => { save!(); let o = self.stack[self.stack.len() - 1].clone(); let o = ok!(self.to_object(&o)); let mut r = ok!(self.has(o, *n)); if r { let u = ok!(self.get(&Obj(o), k::unscopables)); if let Obj(_) = u { r = !ok!(self.get(&u, *n)).truth() } } push!(Bool(r)) }
                    Op::Import => { save!(); let v = pop!(); let v = match self.importer { Some(f) => ok!(f(self, v)), None => { let p = self.promise(); let e = self.error(p::TypeError, "Failed to fetch dynamically imported module"); self.settle(p, false, e); Obj(p) } }; push!(v) }
                }
            }
        }
    }
}

include!("vm_more.rs");

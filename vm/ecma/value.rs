//! Valores de JavaScript, textos y claves de propiedad.
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

pub type Id = u32;

/// Dos palabras: qué es y su valor. Los que llevan cuenta de quién los usa van
/// al final: los demás se copian sin más.
#[derive(Default)]
#[repr(u64)]
pub enum Val {
    #[default]
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Sym(Key),
    Obj(Id),
    /// Hueco de una lista o variable sin estrenar. Nunca llega a la página.
    Empty,
    Str(Str),
    Big(Rc<super::big::Big>),
    /// Par `get`/`set` guardado en una propiedad.
    Pair(Rc<(Val, Val)>),
}
/// Una copia tal cual, a medio camino. Se mueve en dos palabras, como se
/// escribe: leer de golpe lo recién escrito en dos veces para al procesador.
type Raw = [std::mem::MaybeUninit<u64>; 2];
impl Clone for Val {
    #[inline(always)]
    fn clone(&self) -> Val {
        if self.counted() { return self.clone_counted() }
        // Seguro: estos no son dueños de nada; copiar sus bits es copiarlos.
        unsafe { std::mem::transmute::<Raw, Val>((self as *const Val).cast::<Raw>().read()) }
    }
}
pub use Val::*;

impl std::fmt::Debug for Val {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Undef => write!(f, "undefined"), Null => write!(f, "null"), Bool(b) => write!(f, "{b}"), Num(n) => write!(f, "{n}"),
            Str(s) => write!(f, "{:?}", s.text()), Sym(k) => write!(f, "sym{}", k.0), Big(_) => write!(f, "bigint"),
            Obj(i) => write!(f, "obj{i}"), Empty => write!(f, "hueco"), Pair(_) => write!(f, "get/set"),
        }
    }
}

impl Val {
    #[inline(always)]
    fn counted(&self) -> bool { matches!(self, Str(_) | Big(_) | Pair(_)) }
    #[inline]
    fn clone_counted(&self) -> Val { match self { Str(s) => Str(s.clone()), Big(b) => Big(b.clone()), Pair(p) => Pair(p.clone()), _ => Undef } }
    /// Escribe en un sitio que no tiene nada que soltar.
    #[inline(always)]
    pub unsafe fn write_to(self, at: *mut Val) {
        let w: Raw = std::mem::transmute(self);
        let at = at.cast::<std::mem::MaybeUninit<u64>>();
        at.write(w[0]);
        at.add(1).write(w[1]);
    }
    /// Saca el valor de un sitio que deja de tenerlo.
    #[inline(always)]
    pub unsafe fn read_from(at: *const Val) -> Val {
        let at = at.cast::<std::mem::MaybeUninit<u64>>();
        let w: Raw = [at.read(), at.add(1).read()];
        std::mem::transmute(w)
    }
    pub fn truth(&self) -> bool {
        match self {
            Undef | Null | Empty => false,
            Bool(b) => *b,
            Num(n) => *n != 0.0 && !n.is_nan(),
            Str(s) => s.len() > 0,
            Big(b) => !b.is_zero(),
            _ => true,
        }
    }
    pub fn nullish(&self) -> bool { matches!(self, Undef | Null) }
    pub fn obj(&self) -> Option<Id> { if let Obj(i) = self { Some(*i) } else { None } }
    pub fn strict(&self, o: &Val) -> bool {
        match (self, o) {
            (Num(a), Num(b)) => a == b,
            (Str(a), Str(b)) => a == b,
            (Undef, Undef) | (Null, Null) | (Empty, Empty) => true,
            (Bool(a), Bool(b)) => a == b,
            (Obj(a), Obj(b)) => a == b,
            (Sym(a), Sym(b)) => a == b,
            (Big(a), Big(b)) => a == b,
            _ => false,
        }
    }
    /// `Object.is`; con `zero`, 0 y -0 cuentan como iguales.
    pub fn same(&self, o: &Val, zero: bool) -> bool {
        match (self, o) {
            (Num(a), Num(b)) => if a.is_nan() { b.is_nan() } else { a == b && (zero || a.is_sign_negative() == b.is_sign_negative()) },
            _ => self.strict(o),
        }
    }
}

pub fn js(s: &str) -> Val { Str(Str::new(s)) }

// --- Textos ---------------------------------------------------------------

enum Flat { Latin(Box<[u8]>), Wide(Box<[u16]>) }

/// Dos textos pegados que aún no se han copiado a uno: `s += x` en un bucle
/// no puede costar una copia cada vez.
struct StrBox { len: u32, flat: OnceCell<Flat>, rope: RefCell<Option<(Str, Str)>> }

#[derive(Clone)]
pub struct Str { b: Rc<StrBox> }

impl Drop for StrBox {
    fn drop(&mut self) {
        // Sin recursión: una cadena de un millón de trozos no debe agotar la pila.
        let Some((a, b)) = self.rope.get_mut().take() else { return };
        let mut work = vec![a, b];
        while let Some(s) = work.pop() {
            if let Ok(b) = Rc::try_unwrap(s.b) {
                if let Some((x, y)) = b.rope.borrow_mut().take() { work.push(x); work.push(y) }
            }
        }
    }
}

impl Str {
    fn from_flat(f: Flat) -> Self {
        let len = match &f { Flat::Latin(b) => b.len(), Flat::Wide(w) => w.len() } as u32;
        let cell = OnceCell::new();
        let _ = cell.set(f);
        Str { b: Rc::new(StrBox { len, flat: cell, rope: RefCell::new(None) }) }
    }
    pub fn new(s: &str) -> Self {
        if s.is_ascii() { return Self::from_flat(Flat::Latin(s.as_bytes().into())) }
        if s.chars().all(|c| (c as u32) < 256) { return Self::from_flat(Flat::Latin(s.chars().map(|c| c as u8).collect())) }
        Self::from_flat(Flat::Wide(s.encode_utf16().collect()))
    }
    pub fn latin(b: &[u8]) -> Self { Self::from_flat(Flat::Latin(b.into())) }
    pub fn units(u: &[u16]) -> Self {
        if u.iter().all(|c| *c < 256) { Self::from_flat(Flat::Latin(u.iter().map(|c| *c as u8).collect())) } else { Self::from_flat(Flat::Wide(u.into())) }
    }
    pub fn unit(u: u16) -> Self { Self::units(&[u]) }
    pub fn len(&self) -> usize { self.b.len as usize }

    fn flat(&self) -> &Flat {
        self.b.flat.get_or_init(|| {
            let Some((a, b)) = self.b.rope.borrow_mut().take() else { return Flat::Latin(Box::new([])) };
            let mut parts = Vec::new();
            let mut work = vec![b, a];
            while let Some(s) = work.pop() {
                let pair = if s.b.flat.get().is_some() { None } else { s.b.rope.borrow().clone() };
                match pair { Some((x, y)) => { work.push(y); work.push(x) } None => parts.push(s) }
            }
            if parts.iter().all(|p| matches!(p.flat(), Flat::Latin(_))) {
                let mut out = Vec::with_capacity(self.len());
                for p in &parts { if let Flat::Latin(b) = p.flat() { out.extend_from_slice(b) } }
                Flat::Latin(out.into())
            } else {
                let mut out: Vec<u16> = Vec::with_capacity(self.len());
                for p in &parts { match p.flat() { Flat::Latin(b) => out.extend(b.iter().map(|c| *c as u16)), Flat::Wide(w) => out.extend_from_slice(w) } }
                Flat::Wide(out.into())
            }
        })
    }
    pub fn at(&self, i: usize) -> Option<u16> {
        match self.flat() { Flat::Latin(b) => b.get(i).map(|c| *c as u16), Flat::Wide(w) => w.get(i).copied() }
    }
    pub fn as_latin(&self) -> Option<&[u8]> { if let Flat::Latin(b) = self.flat() { Some(b) } else { None } }
    pub fn as_wide(&self) -> Option<&[u16]> { if let Flat::Wide(b) = self.flat() { Some(b) } else { None } }
    pub fn to_units(&self) -> Vec<u16> {
        match self.flat() { Flat::Latin(b) => b.iter().map(|c| *c as u16).collect(), Flat::Wide(w) => w.to_vec() }
    }
    /// Como texto de Rust; una mitad suelta de par sale como �.
    pub fn text(&self) -> String {
        match self.flat() {
            Flat::Latin(b) => if b.is_ascii() { unsafe { String::from_utf8_unchecked(b.to_vec()) } } else { b.iter().map(|c| *c as char).collect() },
            Flat::Wide(w) => String::from_utf16_lossy(w),
        }
    }
    pub fn is(&self, s: &str) -> bool {
        match self.flat() { Flat::Latin(b) if s.is_ascii() => **b == *s.as_bytes(), _ => self.text() == s }
    }
    pub fn slice(&self, a: usize, b: usize) -> Str {
        let (a, b) = (a.min(self.len()), b.min(self.len()));
        if a >= b { return Str::latin(b"") }
        if a == 0 && b == self.len() { return self.clone() }
        match self.flat() { Flat::Latin(x) => Str::latin(&x[a..b]), Flat::Wide(w) => Str::units(&w[a..b]) }
    }
    pub fn concat(&self, o: &Str) -> Str {
        if self.len() == 0 { return o.clone() }
        if o.len() == 0 { return self.clone() }
        let len = self.len() + o.len();
        if len < 24 {
            if let (Flat::Latin(a), Flat::Latin(b)) = (self.flat(), o.flat()) { return Str::latin(&[&a[..], &b[..]].concat()) }
        }
        Str { b: Rc::new(StrBox { len: len as u32, flat: OnceCell::new(), rope: RefCell::new(Some((self.clone(), o.clone()))) }) }
    }
    pub fn find(&self, o: &Str, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), o.len());
        if m == 0 { return Some(from.min(n)) }
        if m > n { return None }
        if let (Some(a), Some(b)) = (self.as_latin(), o.as_latin()) {
            let first = b[0];
            let mut i = from;
            while i + m <= n {
                match a[i..=n - m].iter().position(|c| *c == first) { None => return None, Some(p) => i += p }
                if &a[i..i + m] == b { return Some(i) }
                i += 1;
            }
            return None;
        }
        let (a, b) = (self.to_units(), o.to_units());
        (from..=n - m).find(|&i| a[i..i + m] == b[..])
    }
    pub fn rfind(&self, o: &Str, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), o.len());
        if m > n { return None }
        let (a, b) = (self.to_units(), o.to_units());
        (0..=from.min(n - m)).rev().find(|&i| a[i..i + m] == b[..])
    }
    /// Índice de lista, si el texto lo es («12» sí, «012» no).
    pub fn index(&self) -> Option<u32> {
        let n = self.len();
        if n == 0 || n > 10 { return None }
        let b = self.as_latin()?;
        if b[0] == b'0' { return (n == 1).then_some(0) }
        let mut v = 0u64;
        for c in b { if !c.is_ascii_digit() { return None } v = v * 10 + (c - b'0') as u64 }
        (v < Key::MOST as u64).then_some(v as u32)
    }
}
impl PartialEq for Str {
    fn eq(&self, o: &Str) -> bool {
        if Rc::ptr_eq(&self.b, &o.b) { return true }
        if self.len() != o.len() { return false }
        match (self.flat(), o.flat()) {
            (Flat::Latin(a), Flat::Latin(b)) => a == b,
            (Flat::Wide(a), Flat::Wide(b)) => a == b,
            // Uno ancho siempre tiene alguna letra que no cabe en el estrecho,
            // salvo que venga de unir trozos: se comparan.
            _ => self.to_units() == o.to_units(),
        }
    }
}
impl Eq for Str {}
impl std::fmt::Debug for Str { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{:?}", self.text()) } }
impl PartialOrd for Str { fn partial_cmp(&self, o: &Str) -> Option<std::cmp::Ordering> { Some(self.cmp(o)) } }
impl Ord for Str {
    fn cmp(&self, o: &Str) -> std::cmp::Ordering {
        match (self.flat(), o.flat()) { (Flat::Latin(a), Flat::Latin(b)) => a.cmp(b), _ => self.to_units().cmp(&o.to_units()) }
    }
}
impl std::hash::Hash for Str {
    fn hash<H: Hasher>(&self, h: &mut H) {
        match self.flat() { Flat::Latin(b) => for c in b.iter() { h.write_u16(*c as u16) }, Flat::Wide(w) => for c in w.iter() { h.write_u16(*c) } }
    }
}

// --- Claves ---------------------------------------------------------------

/// Clave de propiedad en 32 bits: un índice, o el número de un nombre o símbolo
/// de la tabla. Comparar dos claves es comparar dos números.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key(pub u32);
impl Key {
    pub const MOST: u32 = 1 << 31;
    pub fn at(i: u32) -> Key { Key(i | Key::MOST) }
    pub fn index(self) -> Option<u32> { (self.0 >= Key::MOST).then_some(self.0 & !Key::MOST) }
}

/// Dispersión rápida: las claves ya son números bien repartidos.
#[derive(Default)]
pub struct Quick(u64);
impl Hasher for Quick {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, b: &[u8]) { for c in b { self.write_u64(*c as u64) } }
    fn write_u8(&mut self, v: u8) { self.write_u64(v as u64) }
    fn write_u16(&mut self, v: u16) { self.write_u64(v as u64) }
    fn write_u32(&mut self, v: u32) { self.write_u64(v as u64) }
    fn write_u64(&mut self, v: u64) { self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95) }
    fn write_usize(&mut self, v: usize) { self.write_u64(v as u64) }
}
pub type QuickMap<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;

struct Name { text: Str, symbol: bool }

/// Tabla de nombres. Un símbolo es un nombre que no se puede encontrar por texto.
pub struct Names { all: Vec<Name>, by: QuickMap<Str, u32>, shared: QuickMap<Str, u32> }

macro_rules! names {
    ($($n:ident = $t:expr),* ; $($s:ident),*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms, dead_code)]
        #[repr(u32)]
        enum Known { $($n,)* $($s,)* }
        /// Nombres que el motor usa a menudo.
        #[allow(non_upper_case_globals)]
        pub mod k { use super::{Key, Known}; $(pub const $n: Key = Key(Known::$n as u32);)* $(pub const $s: Key = Key(Known::$s as u32);)* }
        const TEXTS: &[(&str, bool)] = &[$(($t, false),)* $((concat!("Symbol.", stringify!($s)), true),)*];
    };
}
names! {
    empty = "", length = "length", prototype = "prototype", constructor = "constructor", name = "name", message = "message", stack = "stack", cause = "cause", errors = "errors",
    toString = "toString", valueOf = "valueOf", toJSON = "toJSON", get = "get", set = "set", value = "value", writable = "writable", enumerable = "enumerable", configurable = "configurable",
    done = "done", next = "next", return_ = "return", throw_ = "throw", then = "then", callee = "callee", arguments = "arguments", eval = "eval", this = "%this", proto = "__proto__",
    index = "index", input = "input", groups = "groups", indices = "indices", lastIndex = "lastIndex", source = "source", flags = "flags", global = "global", default = "default", raw = "raw",
    undefined = "undefined", exec = "exec", args_ = "%args", with_ = "%with", fields = "%fields", apply = "apply", construct = "construct", has = "has", deleteProperty = "deleteProperty", ownKeys = "ownKeys",
    getPrototypeOf = "getPrototypeOf", setPrototypeOf = "setPrototypeOf", isExtensible = "isExtensible", preventExtensions = "preventExtensions", defineProperty = "defineProperty", getOwnPropertyDescriptor = "getOwnPropertyDescriptor",
    globalThis = "globalThis", status = "status", reason = "reason" ;
    iterator, asyncIterator, hasInstance, toPrimitive, toStringTag, species, isConcatSpreadable, unscopables, match_, matchAll, replace, search, split, dispose, asyncDispose
}

impl Names {
    pub fn new() -> Self {
        let mut t = Names { all: Vec::new(), by: Default::default(), shared: Default::default() };
        for (s, symbol) in TEXTS {
            let text = Str::new(if *symbol { s.trim_end_matches('_') } else { s });
            if !symbol { t.by.insert(text.clone(), t.all.len() as u32); }
            t.all.push(Name { text, symbol: *symbol });
        }
        t
    }
    pub fn key(&mut self, s: &Str) -> Key {
        if let Some(i) = s.index() { return Key::at(i) }
        self.name(s)
    }
    /// Como nombre aunque parezca un índice.
    pub fn name(&mut self, s: &Str) -> Key {
        if let Some(i) = self.by.get(s) { return Key(*i) }
        let i = self.all.len() as u32;
        self.all.push(Name { text: s.clone(), symbol: false });
        self.by.insert(s.clone(), i);
        Key(i)
    }
    pub fn of(&mut self, s: &str) -> Key { self.key(&Str::new(s)) }
    pub fn symbol(&mut self, about: Str) -> Key {
        self.all.push(Name { text: about, symbol: true });
        Key(self.all.len() as u32 - 1)
    }
    pub fn shared(&mut self, s: &Str) -> Key {
        if let Some(i) = self.shared.get(s) { return Key(*i) }
        let k = self.symbol(s.clone());
        self.shared.insert(s.clone(), k.0);
        k
    }
    pub fn shared_name(&self, k: Key) -> Option<Str> { self.shared.iter().find(|(_, v)| **v == k.0).map(|(s, _)| s.clone()) }
    pub fn is_symbol(&self, k: Key) -> bool { k.index().is_none() && self.all[k.0 as usize].symbol }
    /// Nombre privado de clase (`#x`): no aparece al listar claves.
    pub fn is_private(&self, k: Key) -> bool { self.is_symbol(k) && self.all[k.0 as usize].text.at(0) == Some(b'#' as u16) && self.all[k.0 as usize].text.len() > 1 }
    pub fn str(&self, k: Key) -> Str {
        match k.index() { Some(i) => Str::new(&i.to_string()), None => self.all[k.0 as usize].text.clone() }
    }
    pub fn text(&self, k: Key) -> String { self.str(k).text() }
    pub fn val(&self, k: Key) -> Val { if self.is_symbol(k) { Sym(k) } else { Str(self.str(k)) } }
}

// --- Números --------------------------------------------------------------

/// Un número como lo escribe JavaScript.
pub fn num_text(n: f64) -> String {
    if n.is_nan() { return "NaN".into() }
    if n == 0.0 { return "0".into() }
    if n.is_infinite() { return if n > 0.0 { "Infinity" } else { "-Infinity" }.into() }
    if n.fract() == 0.0 && n.abs() < 1e15 { return (n as i64).to_string() }
    let (digits, e) = digits(n.abs());
    let sign = if n < 0.0 { "-" } else { "" };
    let k = digits.len() as i32;
    let body = if k <= e && e <= 21 { format!("{digits}{}", "0".repeat((e - k) as usize)) }
        else if 0 < e && e <= 21 { format!("{}.{}", &digits[..e as usize], &digits[e as usize..]) }
        else if -6 < e && e <= 0 { format!("0.{}{digits}", "0".repeat(-e as usize)) }
        else {
            let x = e - 1;
            let x = format!("e{}{}", if x < 0 { '-' } else { '+' }, x.abs());
            if k == 1 { format!("{digits}{x}") } else { format!("{}.{}{x}", &digits[..1], &digits[1..]) }
        };
    format!("{sign}{body}")
}
/// Cifras más cortas que devuelven el mismo número, y dónde cae la coma.
pub fn digits(n: f64) -> (String, i32) {
    let s = format!("{n:e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    (m.replace('.', ""), e.parse::<i32>().unwrap_or(0) + 1)
}

pub fn blank(c: u16) -> bool { matches!(c, 9..=13 | 32 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff) }

pub fn parse_num(s: &Str) -> f64 {
    let t = s.text();
    let t = t.trim_matches(|c: char| (c as u32) < 0x10000 && blank(c as u16));
    if t.is_empty() { return 0.0 }
    if let Some((r, d)) = [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)].iter().find_map(|(p, r)| t.strip_prefix(p).map(|d| (*r, d))) { return radix_num(d, r).unwrap_or(f64::NAN) }
    match t { "Infinity" | "+Infinity" => return f64::INFINITY, "-Infinity" => return f64::NEG_INFINITY, _ => {} }
    if !t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')) { return f64::NAN }
    t.parse().unwrap_or(f64::NAN)
}
pub fn radix_num(d: &str, r: u32) -> Option<f64> {
    if d.is_empty() { return None }
    let mut v = 0.0f64;
    for c in d.chars() { v = v * r as f64 + c.to_digit(r)? as f64 }
    if v >= 9e15 && r == 16 { if let Ok(x) = u128::from_str_radix(d, 16) { return Some(x as f64) } }
    Some(v)
}
pub fn to_i32(n: f64) -> i32 {
    let i = n as i32;
    if i as f64 == n { return i }
    if !n.is_finite() { return 0 }
    if n.abs() < 9e15 { return n as i64 as i32 }
    let m = n.trunc() % 4294967296.0;
    m as i64 as i32
}

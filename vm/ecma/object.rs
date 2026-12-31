//! Objetos, sus propiedades en orden, y el almacén donde viven.
use super::compile::Code;
use super::value::*;
use std::cell::RefCell;
use std::rc::Rc;

pub const W: u8 = 1; // se puede cambiar
pub const E: u8 = 2; // sale al listar
pub const C: u8 = 4; // se puede borrar o redefinir
pub const WEC: u8 = 7;
pub const WC: u8 = 5;

#[derive(Clone)]
pub struct Prop { pub key: Key, pub flags: u8, pub val: Val }

/// Propiedades en el orden en que se crearon. Con pocas se buscan mirando una a
/// una; con muchas, por tabla.
#[derive(Default, Clone)]
pub struct Props { list: Vec<Prop>, by: Option<Box<QuickMap<Key, u32>>>, /** Un bit por clave: si el suyo falta, la clave no está. */ mask: u64 }
#[inline(always)]
fn bit(k: Key) -> u64 { 1 << (k.0.wrapping_mul(0x9e37_79b1) >> 26) }

impl Props {
    #[inline]
    pub fn find(&self, k: Key) -> Option<usize> {
        if self.mask & bit(k) == 0 { return None }
        self.seek(k)
    }
    fn seek(&self, k: Key) -> Option<usize> {
        match &self.by { Some(m) => m.get(&k).map(|i| *i as usize), None => self.list.iter().position(|p| p.key == k) }
    }
    #[inline]
    pub fn hint(&self, i: usize, k: Key) -> bool { self.list.get(i).is_some_and(|p| p.key == k) }
    pub fn at(&self, i: usize) -> &Prop { &self.list[i] }
    pub fn at_mut(&mut self, i: usize) -> &mut Prop { &mut self.list[i] }
    pub fn get(&self, k: Key) -> Option<&Prop> { self.find(k).map(|i| &self.list[i]) }
    pub fn put(&mut self, k: Key, val: Val, flags: u8) {
        if let Some(i) = self.find(k) { self.list[i] = Prop { key: k, flags, val }; return }
        if self.list.len() == 12 && self.by.is_none() { self.index() }
        if let Some(m) = &mut self.by { m.insert(k, self.list.len() as u32); }
        self.mask |= bit(k);
        self.list.push(Prop { key: k, flags, val });
    }
    fn index(&mut self) { self.by = Some(Box::new(self.list.iter().enumerate().map(|(i, p)| (p.key, i as u32)).collect())) }
    pub fn remove(&mut self, k: Key) {
        let Some(i) = self.find(k) else { return };
        self.list.remove(i);
        if self.by.is_some() { if self.list.len() > 12 { if i == self.list.len() { if let Some(m) = &mut self.by { m.remove(&k); } } else { self.index() } } else { self.by = None } }
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Prop> { self.list.iter() }
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, Prop> { self.list.iter_mut() }
    pub fn len(&self) -> usize { self.list.len() }
    pub fn is_empty(&self) -> bool { self.list.is_empty() }
}

/// Lo que recibe una función del motor.
pub struct Cx { pub this: Val, pub base: usize, pub n: usize, pub newt: Val, pub me: Id }
pub type Native = fn(&mut super::vm::Vm, &Cx) -> Result<Val, Err>;

/// Por qué se corta una ejecución.
#[derive(Clone, Debug)]
pub enum Err { Throw(Val), Stop(&'static str), /** `return()` de un generador: solo pasa por los `finally`. */ Return(Val) }

pub struct Closure { pub code: Rc<Code>, pub scope: Option<Id>, pub this: Val, pub newt: Val, pub home: Option<Id>, pub fields: Val, pub realm: u16 }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { I8, U8, U8C, I16, U16, I32, U32, F16, F32, F64, I64, U64 }
impl Kind {
    pub fn size(self) -> usize { match self { Kind::I8 | Kind::U8 | Kind::U8C => 1, Kind::I16 | Kind::U16 | Kind::F16 => 2, Kind::I32 | Kind::U32 | Kind::F32 => 4, _ => 8 } }
    pub fn name(self) -> &'static str { match self { Kind::I8 => "Int8Array", Kind::U8 => "Uint8Array", Kind::U8C => "Uint8ClampedArray", Kind::I16 => "Int16Array", Kind::U16 => "Uint16Array", Kind::I32 => "Int32Array", Kind::U32 => "Uint32Array", Kind::F16 => "Float16Array", Kind::F32 => "Float32Array", Kind::F64 => "Float64Array", Kind::I64 => "BigInt64Array", Kind::U64 => "BigUint64Array" } }
    pub const ALL: [Kind; 12] = [Kind::I8, Kind::U8, Kind::U8C, Kind::I16, Kind::U16, Kind::I32, Kind::U32, Kind::F16, Kind::F32, Kind::F64, Kind::I64, Kind::U64];
}

/// Clave de `Map` y `Set`: NaN es igual a sí mismo y 0 a -0.
#[derive(Clone)]
pub struct MapKey(pub Val);
impl PartialEq for MapKey { fn eq(&self, o: &Self) -> bool { self.0.same(&o.0, true) } }
impl Eq for MapKey {}
impl std::hash::Hash for MapKey {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        match &self.0 {
            Num(n) => if n.is_nan() { h.write_u64(1) } else { h.write_u64((n + 0.0).to_bits()) },
            Str(s) => s.hash(h), Obj(i) => h.write_u32(*i ^ 0x5555), Sym(k) => h.write_u32(k.0), Bool(b) => h.write_u8(*b as u8 + 2), Undef => h.write_u8(5), Big(b) => h.write_u64(b.low64()), _ => h.write_u8(6),
        }
    }
}
/// Tabla que recuerda el orden; al borrar deja un hueco para no descolocar a
/// quien la esté recorriendo.
#[derive(Default)]
pub struct Table { pub list: Vec<Option<(Val, Val)>>, pub by: QuickMap<MapKey, u32>, pub weak: bool }
impl Table {
    pub fn get(&self, k: &Val) -> Option<&Val> { self.by.get(&MapKey(k.clone())).and_then(|i| self.list[*i as usize].as_ref()).map(|e| &e.1) }
    pub fn set(&mut self, k: Val, v: Val) {
        let k = if let Num(n) = k { Num(n + 0.0) } else { k };
        match self.by.get(&MapKey(k.clone())) { Some(i) => self.list[*i as usize] = Some((k, v)), None => { self.by.insert(MapKey(k.clone()), self.list.len() as u32); self.list.push(Some((k, v))) } }
    }
    pub fn delete(&mut self, k: &Val) -> bool { match self.by.remove(&MapKey(k.clone())) { Some(i) => { self.list[i as usize] = None; true } None => false } }
    pub fn clear(&mut self) { self.by.clear(); for e in &mut self.list { *e = None } }
}

pub enum State { Wait, Good(Val), Bad(Val) }
/// Quién espera a una promesa: una función, o una función `async` parada.
#[derive(Clone)]
pub enum React { Call { good: Val, bad: Val, next: Option<Id> }, Resume(Id), Pipe(Id) }
pub struct Promise { pub state: State, pub waiting: Vec<React>, pub handled: bool }

/// Función parada a la mitad.
pub struct Paused {
    pub frame: Option<Box<super::vm::Frame>>,
    pub stack: Vec<Val>,
    pub running: bool,
    /// Promesa que devuelve la función `async`.
    pub promise: Option<Id>,
    /// Peticiones en espera de un generador `async`: modo, valor y promesa.
    pub queue: std::collections::VecDeque<(u8, Val, Id)>,
    pub kind: u8,
    pub done: bool,
}

pub enum Class {
    Plain,
    Array(Vec<Val>),
    Closure(Box<Closure>),
    Native(Native, Key, u8, bool, u16),
    Bound(Box<(Val, Val, Vec<Val>)>),
    Prim(Val),
    Error,
    Date(f64),
    RegExp(Rc<super::regex::Regex>),
    Map(Box<Table>), Set(Box<Table>),
    WeakRef(Val),
    Promise(Box<Promise>),
    /// Funciones `resolve` y `reject` de una promesa.
    Settle(Id, bool, Rc<std::cell::Cell<bool>>),
    Proxy(Val, Val, bool, bool),
    Buffer(Rc<RefCell<Vec<u8>>>),
    /// Vista de un búfer: tipo, desde dónde y cuántos (sin número, hasta el final).
    Typed(Id, Kind, usize, Option<usize>),
    View(Id, usize, Option<usize>),
    Paused(Box<Paused>),
    /// Recorrido de una lista, un texto, un mapa…: qué, por dónde va y qué da.
    Walk(Val, usize, u8),
    /// Claves pendientes de un `for…in`.
    Keys(Vec<Key>, usize, Id),
    Arguments,
    /// Objeto de la página: su clase la conoce quien aloja el motor.
    Host(u8, u32),
}

pub struct Object { pub proto: Option<Id>, pub class: Class, pub props: Props, pub fixed: bool, /** `prototype`, `name` y `length` aún sin crear. */ pub lazy: bool, /** Lista congelada. */ pub frozen: bool }

pub struct Scope { pub vars: Vec<Val>, pub up: Option<Id> }

#[derive(Default)]
pub struct Heap {
    pub objs: Vec<Object>,
    marks: Vec<bool>,
    free: Vec<Id>,
    pub scopes: Vec<Scope>,
    smarks: Vec<bool>,
    sfree: Vec<Id>,
    /// Cuánto se ha creado desde la última limpieza.
    pub fresh: usize,
    pub limit: usize,
    pub count: usize,
    /// Lo menos que se deja crear entre dos limpiezas. Las pruebas lo bajan para
    /// que salte cualquier cosa que se tire estando en uso.
    pub least: usize,
}

impl Heap {
    pub fn add(&mut self, o: Object) -> Id {
        self.fresh += 1;
        self.count += 1;
        if let Some(i) = self.free.pop() { self.objs[i as usize] = o; return i }
        self.objs.push(o);
        self.marks.push(false);
        self.objs.len() as Id - 1
    }
    pub fn scope(&mut self, n: usize, up: Option<Id>) -> Id {
        self.fresh += 1;
        if let Some(i) = self.sfree.pop() { let s = &mut self.scopes[i as usize]; s.vars.resize(n, Empty); s.up = up; return i }
        self.scopes.push(Scope { vars: vec![Empty; n], up });
        self.smarks.push(false);
        self.scopes.len() as Id - 1
    }
    /// Libera lo que ya nadie puede alcanzar desde `roots`.
    pub fn collect(&mut self, roots: Vec<Val>, scopes: Vec<Id>, also: &mut dyn FnMut(&dyn Fn(Id) -> bool, &mut Vec<Val>) -> bool) {
        self.marks.fill(false);
        self.smarks.fill(false);
        let mut work = roots;
        let mut swork = scopes;
        let mut weak: Vec<Id> = vec![];
        loop {
            while !work.is_empty() || !swork.is_empty() {
                while let Some(s) = swork.pop() {
                    if std::mem::replace(&mut self.smarks[s as usize], true) { continue }
                    let s = &self.scopes[s as usize];
                    swork.extend(s.up);
                    work.extend(s.vars.iter().filter(|v| matches!(v, Obj(_) | Pair(_))).cloned());
                }
                while let Some(v) = work.pop() {
                    let i = match v { Obj(i) => i, Pair(p) => { work.push(p.0.clone()); work.push(p.1.clone()); continue } _ => continue };
                    if std::mem::replace(&mut self.marks[i as usize], true) { continue }
                    let o = &self.objs[i as usize];
                    work.extend(o.proto.map(Obj));
                    work.extend(o.props.iter().filter(|p| matches!(p.val, Obj(_) | Pair(_))).map(|p| p.val.clone()));
                    let mut add = |v: &Val| if matches!(v, Obj(_) | Pair(_)) { work.push(v.clone()) };
                    match &o.class {
                        Class::Array(a) => a.iter().for_each(add),
                        Class::Closure(c) => { add(&c.this); add(&c.newt); add(&c.fields); work.extend(c.home.map(Obj)); swork.extend(c.scope) }
                        Class::Bound(b) => { add(&b.0); add(&b.1); b.2.iter().for_each(add) }
                        Class::Prim(v) => add(v),
                        Class::Map(t) | Class::Set(t) => if t.weak { weak.push(i) } else { for (k, v) in t.list.iter().flatten() { add(k); add(v) } },
                        Class::Promise(p) => {
                            if let State::Good(v) | State::Bad(v) = &p.state { add(v) }
                            for r in &p.waiting { match r { React::Call { good, bad, next } => { add(good); add(bad); if let Some(n) = next { add(&Obj(*n)) } } React::Resume(i) | React::Pipe(i) => add(&Obj(*i)) } }
                        }
                        Class::Settle(p, ..) => add(&Obj(*p)),
                        Class::Proxy(a, b, ..) => { add(a); add(b) }
                        Class::Typed(b, ..) | Class::View(b, ..) => add(&Obj(*b)),
                        Class::Paused(p) => {
                            p.stack.iter().for_each(&mut add);
                            if let Some(f) = &p.frame { f.roots(&mut add, &mut swork) }
                            if let Some(i) = p.promise { add(&Obj(i)) }
                            for (_, v, i) in &p.queue { add(v); add(&Obj(*i)) }
                        }
                        Class::Walk(v, ..) => add(v),
                        Class::Keys(_, _, o) => add(&Obj(*o)),
                        _ => {}
                    }
                }
            }
            // Un mapa débil solo sujeta un valor si su clave vive por otro lado.
            for i in &weak {
                if let Class::Map(t) = &self.objs[*i as usize].class { for (k, v) in t.list.iter().flatten() { if let (Obj(k), Obj(v)) = (k, v) { if self.marks[*k as usize] && !self.marks[*v as usize] { work.push(Obj(*v)) } } } }
            }
            let marks = &self.marks;
            if !also(&|i| marks[i as usize], &mut work) && work.is_empty() { break }
            if work.is_empty() { break }
        }
        for i in weak {
            let marks = &self.marks;
            if let Class::Map(t) | Class::Set(t) = &mut self.objs[i as usize].class {
                let dead: Vec<Val> = t.list.iter().flatten().filter(|(k, _)| matches!(k, Obj(k) if !marks[*k as usize])).map(|(k, _)| k.clone()).collect();
                for k in dead { t.delete(&k); }
                if t.by.len() * 2 < t.list.len() { let old = std::mem::take(&mut t.list); t.by.clear(); for (k, v) in old.into_iter().flatten() { t.set(k, v) } }
            }
        }
        self.count = 0;
        self.free.clear();
        // Lo que sobra por el final se devuelve: tras una página enorme, las
        // siguientes no recorren su sitio vacío. Y los huecos se dan de abajo
        // arriba, para que lo nuevo quede junto.
        let last = self.marks.iter().rposition(|m| *m).map_or(0, |i| i + 1);
        self.objs.truncate(last);
        self.marks.truncate(last);
        if self.objs.capacity() > last * 4 + 100_000 { self.objs.shrink_to(last * 2); self.marks.shrink_to(last * 2) }
        for i in (0..last).rev() {
            let live = self.marks[i];
            let o = &mut self.objs[i];
            if live {
                self.count += 1;
                if let Class::WeakRef(Obj(t)) = &o.class { if !self.marks.get(*t as usize).is_some_and(|m| *m) { o.class = Class::WeakRef(Undef) } }
            } else { *o = Object { proto: None, class: Class::Plain, props: Props::default(), fixed: false, lazy: false, frozen: false }; self.free.push(i as Id) }
        }
        self.sfree.clear();
        let last = self.smarks.iter().rposition(|m| *m).map_or(0, |i| i + 1);
        self.scopes.truncate(last);
        self.smarks.truncate(last);
        if self.scopes.capacity() > last * 4 + 100_000 { self.scopes.shrink_to(last * 2); self.smarks.shrink_to(last * 2) }
        for i in (0..last).rev() { if !self.smarks[i] { self.scopes[i].vars.clear(); self.scopes[i].up = None; self.sfree.push(i as Id) } }
        self.fresh = 0;
        self.limit = if self.least < 200_000 { self.least } else { (self.count * 2).max(self.least) };
    }
}

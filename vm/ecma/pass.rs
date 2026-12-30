//! Copias que pasan de un marco a otro. Nada de lo que llega apunta a un objeto
//! de quien lo manda: así dos sitios distintos se hablan sin poder tocarse.
use super::object::*;
use super::value::*;
use super::vm::{p, Vm};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

enum Leaf { Plain(Val), At(usize), Port(usize) }
enum Body { Plain, Array(Vec<Leaf>), Prim(Val), Error(usize), Date(f64), RegExp(Rc<super::regex::Regex>), Map(Vec<(Leaf, Leaf)>), Set(Vec<Leaf>), Buffer(Vec<u8>), Typed(Leaf, Kind, usize, Option<usize>), View(Leaf, usize, Option<usize>) }
pub struct Parcel { list: Vec<(Body, Vec<(Key, u8, Leaf)>)>, top: Leaf }

/// Guarda un valor ya copiado (sin funciones ni `get`). `ports` son los puertos
/// que se entregan con él.
pub fn wrap_up(vm: &mut Vm, v: &Val, ports: &[Val]) -> Parcel {
    let mut w = Writer { ports: ports.iter().filter_map(|p| p.obj()).collect(), seen: HashMap::new(), list: vec![], depth: 0 };
    let top = w.leaf(vm, v);
    Parcel { list: w.list, top }
}
struct Writer { ports: Vec<Id>, seen: HashMap<Id, usize>, list: Vec<(Body, Vec<(Key, u8, Leaf)>)>, depth: usize }
impl Writer {
    fn leaf(&mut self, vm: &mut Vm, v: &Val) -> Leaf {
        let i = match v { Obj(i) => *i, Val::Pair(_) | Val::Sym(_) => return Leaf::Plain(Undef), v => return Leaf::Plain(v.clone()) };
        if let Some(n) = self.ports.iter().position(|p| *p == i) { return Leaf::Port(n) }
        if let Some(n) = self.seen.get(&i) { return Leaf::At(*n) }
        if self.depth > 400 { return Leaf::Plain(Null) }
        self.depth += 1;
        let at = self.list.len();
        self.seen.insert(i, at);
        self.list.push((Body::Plain, vec![]));
        let proto = vm.r(i).proto;
        let kind = (p::Error..=p::AggregateError).find(|k| vm.realms.iter().any(|r| Some(r.protos[*k]) == proto)).unwrap_or(p::Error);
        // Primero se sacan los hijos: leerlos no puede ejecutar nada.
        enum Raw { Plain, List(Vec<Val>), Prim(Val), Error, Date(f64), RegExp(Rc<super::regex::Regex>), Map(Vec<(Val, Val)>), Set(Vec<Val>), Buffer(Vec<u8>), Typed(Id, Kind, usize, Option<usize>), View(Id, usize, Option<usize>) }
        let raw = match &vm.r(i).class {
            Class::Array(l) => Raw::List(l.clone()),
            Class::Prim(v) => Raw::Prim(v.clone()),
            Class::Error => Raw::Error,
            Class::Date(d) => Raw::Date(*d),
            Class::RegExp(r) => Raw::RegExp(r.clone()),
            Class::Map(t) => Raw::Map(t.list.iter().flatten().cloned().collect()),
            Class::Set(t) => Raw::Set(t.list.iter().flatten().map(|e| e.0.clone()).collect()),
            Class::Buffer(b) => Raw::Buffer(b.borrow().clone()),
            Class::Typed(b, k, o, n) => Raw::Typed(*b, *k, *o, *n),
            Class::View(b, o, n) => Raw::View(*b, *o, *n),
            _ => Raw::Plain,
        };
        let props: Vec<(Key, u8, Val)> = vm.r(i).props.iter().map(|x| (x.key, x.flags, x.val.clone())).collect();
        let body = match raw {
            Raw::Plain => Body::Plain,
            Raw::List(l) => Body::Array(l.iter().map(|v| self.leaf(vm, v)).collect()),
            Raw::Prim(v) => Body::Prim(v),
            Raw::Error => Body::Error(kind),
            Raw::Date(d) => Body::Date(d),
            Raw::RegExp(r) => Body::RegExp(r),
            Raw::Map(l) => Body::Map(l.iter().map(|(a, b)| (self.leaf(vm, a), self.leaf(vm, b))).collect()),
            Raw::Set(l) => Body::Set(l.iter().map(|v| self.leaf(vm, v)).collect()),
            Raw::Buffer(b) => Body::Buffer(b),
            Raw::Typed(b, k, o, n) => Body::Typed(self.leaf(vm, &Obj(b)), k, o, n),
            Raw::View(b, o, n) => Body::View(self.leaf(vm, &Obj(b)), o, n),
        };
        let props = props.iter().map(|(k, f, v)| (*k, *f, self.leaf(vm, v))).collect();
        self.list[at] = (body, props);
        self.depth -= 1;
        Leaf::At(at)
    }
}

/// Lo vuelve a hacer con las clases del mundo actual.
pub fn unwrap_in(vm: &mut Vm, parcel: Parcel, ports: &[Val]) -> Val {
    let made: Vec<Id> = parcel.list.iter().map(|(b, _)| {
        let (up, class) = match b {
            Body::Plain => (p::Object, Class::Plain),
            Body::Array(_) => (p::Array, Class::Array(vec![])),
            Body::Prim(v) => (match v { Str(_) => p::String, Num(_) => p::Number, Bool(_) => p::Boolean, _ => p::BigInt }, Class::Prim(v.clone())),
            Body::Error(k) => (*k, Class::Error),
            Body::Date(d) => (p::Date, Class::Date(*d)),
            Body::RegExp(r) => (p::RegExp, Class::RegExp(r.clone())),
            Body::Map(_) => (p::Map, Class::Map(Box::default())),
            Body::Set(_) => (p::Set, Class::Set(Box::default())),
            Body::Buffer(b) => (p::Buffer, Class::Buffer(Rc::new(RefCell::new(b.clone())))),
            Body::Typed(_, k, ..) => (p::Typed0 + Kind::ALL.iter().position(|x| x == k).unwrap_or(0), Class::Plain),
            Body::View(..) => (p::View, Class::Plain),
        };
        let up = vm.proto(up);
        let i = vm.alloc(Some(up), class);
        vm.held.push(Obj(i));
        i
    }).collect();
    let get = |l: &Leaf| match l { Leaf::Plain(v) => v.clone(), Leaf::At(i) => Obj(made[*i]), Leaf::Port(i) => ports.get(*i).cloned().unwrap_or(Null) };
    let id = |l: &Leaf| if let Leaf::At(i) = l { made[*i] } else { made[0] };
    for (i, (body, props)) in made.iter().zip(&parcel.list) {
        let class = match body {
            Body::Array(l) => Some(Class::Array(l.iter().map(&get).collect())),
            Body::Map(l) => { let mut t = Box::<Table>::default(); for (a, b) in l { t.set(get(a), get(b)) } Some(Class::Map(t)) }
            Body::Set(l) => { let mut t = Box::<Table>::default(); for a in l { let v = get(a); t.set(v.clone(), v) } Some(Class::Set(t)) }
            Body::Typed(b, k, o, n) => Some(Class::Typed(id(b), *k, *o, *n)),
            Body::View(b, o, n) => Some(Class::View(id(b), *o, *n)),
            _ => None,
        };
        if let Some(c) = class { vm.o(*i).class = c }
        for (k, f, v) in props { let v = get(v); vm.o(*i).props.put(*k, v, *f) }
    }
    get(&parcel.top)
}

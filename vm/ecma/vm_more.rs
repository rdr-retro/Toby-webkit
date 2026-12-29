// Ayudas de la máquina.

impl Vm {
    /// Uso de una variable antes de tener valor.
    fn early(&mut self, n: Key) -> Err {
        let m = if n == k::this { "Must call super constructor in derived class before accessing 'this' or returning from derived constructor".to_owned() } else { format!("Cannot access '{}' before initialization", self.names.text(n)) };
        Err::Throw(self.error(p::ReferenceError, &m))
    }
    /// [objeto clave] → valor; con `keep` deja el objeto.
    fn get_idx(&mut self, keep: bool) -> Res {
        let key = self.stack.pop().unwrap_or_default();
        let o = if keep { self.stack[self.stack.len() - 1].clone() } else { self.stack.pop().unwrap_or_default() };
        if let (Str(s), Num(n)) = (&o, &key) { let i = *n as usize; if i as f64 == *n { if let Some(c) = s.at(i) { return Ok(Str(Str::unit(c))) } } }
        if o.nullish() { let t = self.quick_text(&key); let w = if let Null = o { "null" } else { "undefined" }; return self.type_error(&format!("Cannot read properties of {w} (reading '{t}')")) }
        let key = self.to_key(&key)?;
        self.get(&o, key)
    }
    /// Pone en la pila los argumentos de una lista.
    fn spill(&mut self, v: Val) -> usize {
        let items = if let Obj(i) = v { if let Class::Array(a) = &mut self.heap.objs[i as usize].class { std::mem::take(a) } else { vec![] } } else { vec![] };
        let n = items.len();
        self.stack.extend(items.into_iter().map(|v| if let Empty = v { Undef } else { v }));
        n
    }
    fn spread(&mut self, v: &Val) -> Res<Vec<Val>> {
        if let Str(s) = v { return Ok(self.points(s)) }
        if v.nullish() { let t = self.quick_text(v); return self.type_error(&format!("{t} is not iterable (cannot read property Symbol(Symbol.iterator))")) }
        let held = self.held.len();
        let r = self.iterate(v);
        self.held.truncate(held);
        r
    }
    /// Un texto letra a letra, con los pares juntos.
    pub fn points(&self, s: &Str) -> Vec<Val> {
        if let Some(b) = s.as_latin() { return b.iter().map(|c| Str(Str::latin(&[*c]))).collect() }
        let u = s.to_units();
        let (mut out, mut i) = (Vec::with_capacity(u.len()), 0);
        while i < u.len() { let n = if (0xd800..0xdc00).contains(&u[i]) && u.get(i + 1).is_some_and(|c| (0xdc00..0xe000).contains(c)) { 2 } else { 1 }; out.push(Str(Str::units(&u[i..i + n]))); i += n }
        out
    }
    fn arguments(&mut self) -> Val {
        let f = &self.frames[self.frames.len() - 1];
        let (args, me, strict) = (f.args.clone().unwrap_or_default(), f.me, f.code.strict);
        let i = self.object();
        self.o(i).class = Class::Arguments;
        self.hide(i, k::length, Num(args.len() as f64));
        for (n, v) in args.into_iter().enumerate() { self.o(i).props.put(Key::at(n as u32), v, WEC) }
        if !strict { self.hide(i, k::callee, Obj(me)) }
        let it = self.realms[self.realm as usize].array_iter.clone();
        self.hide(i, k::iterator, it);
        Obj(i)
    }
    fn tag_object(&mut self, code: &Rc<Code>, i: u32) -> Val {
        let at = (Rc::as_ptr(code) as usize, i);
        if let Some(o) = self.tag_cache.get(&at) { return Obj(*o) }
        let parts = code.tags[i as usize].clone();
        let raw = self.array(parts.iter().map(|p| Str(p.1.clone())).collect());
        let all = self.array(parts.into_iter().map(|p| p.0.map_or(Undef, Str)).collect());
        if let (Obj(r), Obj(a)) = (&raw, &all) {
            for i in [*r, *a] { self.o(i).fixed = true; self.o(i).frozen = true }
            self.o(*a).props.put(k::raw, raw.clone(), 0);
            // El código vive mientras viva su función; se guarda también aquí.
            std::mem::forget(code.clone());
            self.tag_cache.insert(at, *a);
        }
        all
    }
    fn name_fn(&mut self, f: &Val, key: Key, prefix: &str) {
        let Obj(i) = f else { return };
        let Class::Closure(c) = &self.r(*i).class else { return };
        if c.code.name != k::empty { return }
        self.wake(*i);
        if self.r(*i).props.get(k::name).is_some_and(|p| !matches!(&p.val, Str(s) if s.len() == 0)) { return }
        let t = if self.names.is_symbol(key) && !self.names.is_private(key) { let d = self.names.text(key); if d.is_empty() { d } else { format!("[{d}]") } } else { self.names.text(key) };
        self.o(*i).props.put(k::name, js(&format!("{prefix}{t}")), C);
    }
    fn accessor(&mut self, on: Id, key: Key, f: Val, getter: bool, flags: u8) {
        let pre = if getter { "get " } else { "set " };
        self.name_fn(&f, key, pre);
        if let Obj(fi) = &f { if matches!(&self.r(*fi).class, Class::Closure(c) if c.code.name == key) { self.wake(*fi); let n = js(&format!("{pre}{}", self.names.text(key))); self.o(*fi).props.put(k::name, n, C) } }
        if let Obj(fi) = &f { if let Class::Closure(c) = &mut self.o(*fi).class { c.home = Some(on) } }
        if self.r(on).lazy { self.wake(on) }
        let old = match self.r(on).props.get(key).map(|p| p.val.clone()) { Some(Pair(p)) => (p.0.clone(), p.1.clone()), _ => (Undef, Undef) };
        self.o(on).props.put(key, Pair(Rc::new(if getter { (f, old.1) } else { (old.0, f) })), flags);
    }
    pub fn copy_props(&mut self, to: Id, from: &Val, skip: &[Key]) -> Res<()> {
        if from.nullish() { return Ok(()) }
        let src = self.to_object(from)?;
        let proxy = matches!(self.r(src).class, Class::Proxy(..));
        for key in self.keys(src)? {
            if skip.contains(&key) { continue }
            let Some(p) = (if proxy { self.own(src, key)? } else { self.own_plain(src, key) }) else { continue };
            if p.flags & E == 0 { continue }
            let v = if proxy || matches!(p.val, Pair(_)) { self.get(&Obj(src), key)? } else { p.val };
            self.init(to, key, v);
        }
        Ok(())
    }
    fn private(&mut self, o: &Val, key: &Val) -> Res {
        if let (Obj(i), Sym(n)) = (o, key) { if let Some(p) = self.r(*i).props.get(*n) { return Ok(p.val.clone()) } }
        let t = if let Sym(n) = key { self.names.text(*n) } else { "#".into() };
        self.type_error(&format!("Cannot read private member {t} from an object whose class did not declare it"))
    }
    /// Función que pone los campos de una clase en un objeto nuevo.
    fn fields_fn(&mut self, list: Val) -> Val {
        fn put(vm: &mut Vm, c: &Cx) -> Res {
            let Some(Obj(l)) = vm.r(c.me).props.get(k::fields).map(|p| p.val.clone()) else { return Ok(Undef) };
            let items = if let Class::Array(a) = &vm.r(l).class { a.clone() } else { vec![] };
            let Obj(on) = c.this else { return Ok(Undef) };
            for x in items.chunks(3) {
                let key = vm.to_key(&x[0])?;
                let kind = if let Num(n) = x[2] { n as u8 } else { 0 };
                if vm.names.is_private(key) && vm.r(on).props.get(key).is_some() && kind < 2 { return vm.type_error("Cannot initialize private member twice on the same object") }
                match kind {
                    0 => {
                        let v = if let Obj(_) = x[1] { vm.call(&x[1], &c.this, &[])? } else { Undef };
                        vm.name_fn(&v, key, "");
                        if vm.names.is_private(key) { vm.o(on).props.put(key, v, W) } else { vm.define(on, Prop { key, flags: WEC, val: v }, 15)?; }
                    }
                    1 => vm.o(on).props.put(key, x[1].clone(), 0),
                    n => { let Pair(p) = vm.r(on).props.get(key).map_or(Pair(Rc::new((Undef, Undef))), |p| p.val.clone()) else { continue }; vm.o(on).props.put(key, Pair(Rc::new(if n == 2 { (x[1].clone(), p.1.clone()) } else { (p.0.clone(), x[1].clone()) })), 0) }
                }
            }
            Ok(Undef)
        }
        let f = self.native(k::empty, 0, put);
        self.o(f).props.put(k::fields, list, 0);
        Obj(f)
    }
    /// Siguiente valor de un recorrido guardado en dos huecos de la pila.
    fn step(&mut self, at: usize) -> Res<Option<Val>> {
        if let (Obj(i), Num(n)) = (&self.stack[at], &self.stack[at + 1]) {
            let (i, n) = (*i, *n);
            if let Class::Array(a) = &self.r(i).class {
                let v = a.get(n as usize).map(|v| if let Empty = v { Undef } else { v.clone() });
                self.stack[at + 1] = Num(n + 1.0);
                return Ok(v);
            }
        }
        let (it, next) = (self.stack[at].clone(), self.stack[at + 1].clone());
        // Los recorridos del motor no necesitan crear un objeto por vuelta.
        if let (Obj(i), true) = (&it, next.strict(&self.realms[self.realm as usize].walk_next)) { if matches!(self.r(*i).class, Class::Walk(..)) { let r = super::lib::walk(self, *i)?; return Ok(r) } }
        let r = self.call(&next, &it, &[])?;
        if !matches!(r, Obj(_)) { return self.type_error("Iterator result is not an object") }
        if self.get(&r, k::done)?.truth() { return Ok(None) }
        Ok(Some(self.get(&r, k::value)?))
    }
    fn for_in(&mut self, o: Id) -> Res<Vec<Key>> {
        let (mut out, mut seen): (Vec<Key>, QuickMap<Key, ()>) = (vec![], Default::default());
        let mut at = Some(o);
        while let Some(i) = at {
            let proxy = matches!(self.r(i).class, Class::Proxy(..));
            let last = self.proto_of(i)?;
            if proxy || i == o || !self.r(i).props.is_empty() || !matches!(self.r(i).class, Class::Plain) {
                for key in self.keys(i)? {
                    if self.names.is_symbol(key) { continue }
                    let Some(p) = (if proxy { self.own(i, key)? } else { self.own_plain(i, key) }) else { continue };
                    if seen.insert(key, ()).is_none() && p.flags & E != 0 { out.push(key) }
                }
            }
            at = last;
        }
        Ok(out)
    }
    /// Paso de un `yield*`: pasa la petición al recorrido de dentro.
    fn delegate(&mut self, it: &Val, next: &Val, mode: u8, v: Val) -> Res<Option<Val>> {
        if let (Num(n), Obj(i)) = (next, it) {
            // Lista sencilla: se recorre como tal.
            if mode == 1 { return thrown(v) }
            if mode == 2 { return Ok(Some(self.result(v, true))) }
            let n = *n as usize;
            let got = if let Class::Array(a) = &self.r(*i).class { a.get(n).cloned() } else { None };
            let f = &self.frames[self.frames.len() - 1];
            let base = f.base;
            if let Some(s) = (base..self.stack.len() - 1).find(|s| matches!((&self.stack[*s], &self.stack[*s + 1]), (Obj(a), Num(b)) if a == i && *b == n as f64)) { self.stack[s + 1] = Num(n as f64 + 1.0) }
            return Ok(Some(match got { Some(v) => self.result(if let Empty = v { Undef } else { v }, false), None => self.result(Undef, true) }));
        }
        if mode == 0 { return Ok(Some(self.call(next, it, &[v])?)) }
        let f = self.get(it, if mode == 1 { k::throw_ } else { k::return_ })?;
        if f.nullish() {
            if mode == 2 { return Ok(Some(self.result(v, true))) }
            let r = self.get(it, k::return_)?;
            if !r.nullish() { self.call(&r, it, &[])?; }
            return self.type_error("The iterator does not provide a 'throw' method");
        }
        Ok(Some(self.call(&f, it, &[v])?))
    }
}

pub fn power(x: f64, y: f64) -> f64 { if y.is_nan() || x.abs() == 1.0 && y.is_infinite() { f64::NAN } else { x.powf(y) } }

pub fn read(b: &[u8], at: usize, kind: Kind, little: bool) -> Val {
    let n = kind.size();
    let Some(s) = b.get(at..at + n) else { return Undef };
    let mut x = [0u8; 8];
    x[..n].copy_from_slice(s);
    if !little { x[..n].reverse() }
    let u = u64::from_le_bytes(x);
    match kind {
        Kind::I8 => Num(u as u8 as i8 as f64), Kind::U8 | Kind::U8C => Num(u as f64), Kind::I16 => Num(u as u16 as i16 as f64), Kind::U16 => Num(u as f64), Kind::I32 => Num(u as u32 as i32 as f64), Kind::U32 => Num(u as f64),
        Kind::F16 => { let (s, e, m) = (if u >> 15 == 1 { -1.0 } else { 1.0 }, (u >> 10 & 31) as i32, (u & 1023) as f64); Num(s * match e { 0 => m * 2f64.powi(-24), 31 => if m == 0.0 { f64::INFINITY } else { f64::NAN }, e => (1.0 + m / 1024.0) * 2f64.powi(e - 15) }) }
        Kind::F32 => Num(f32::from_bits(u as u32) as f64), Kind::F64 => Num(f64::from_bits(u)), Kind::I64 => Val::Big(Rc::new(Big::small(u as i64))), Kind::U64 => Val::Big(Rc::new(Big::unsigned(u))),
    }
}
pub fn write(b: &mut [u8], at: usize, kind: Kind, v: &Val, little: bool) {
    let n = kind.size();
    let u = match (kind, v) {
        (_, Val::Big(b)) => b.low64(),
        (Kind::U8C, Num(x)) => { let c = x.clamp(0.0, 255.0); let r = c.floor(); (if c - r > 0.5 || c - r == 0.5 && r % 2.0 == 1.0 { r + 1.0 } else { r }) as u64 }
        (Kind::F32, Num(x)) => (*x as f32).to_bits() as u64,
        (Kind::F64, Num(x)) => x.to_bits(),
        (Kind::F16, Num(x)) => half(*x) as u64,
        (_, Num(x)) => to_i32(*x) as u32 as u64,
        _ => 0,
    };
    let mut x = u.to_le_bytes();
    if !little { x[..n].reverse() }
    if let Some(s) = b.get_mut(at..at + n) { s.copy_from_slice(&x[..n]) }
}
fn half(x: f64) -> u16 {
    if x.is_nan() { return 0x7e00 }
    let s = if x.is_sign_negative() { 0x8000 } else { 0 };
    let a = x.abs();
    let near = |v: f64| { let f = v.floor(); if v - f > 0.5 || v - f == 0.5 && f % 2.0 == 1.0 { f + 1.0 } else { f } };
    if a >= 65520.0 { return s | 0x7c00 }
    if a < 2f64.powi(-14) { return s | near(a * 2f64.powi(24)) as u16 }
    let e = a.log2().floor() as i32;
    s | (((e + 15) as u16) << 10) + near((a / 2f64.powi(e) - 1.0) * 1024.0) as u16
}

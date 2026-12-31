//! Del árbol a instrucciones para la máquina virtual.
use super::ast::*;
use super::value::{k, Key, Names, Num as N, QuickMap, Str, Val};
use std::cell::Cell;
use std::rc::Rc;

/// Instrucción. Entre corchetes, lo que toma y deja en la pila.
#[derive(Debug, Clone)]
pub enum Op {
    Nop,
    Const(u32), Int(i32), Undef, Null, True, False, Hole,
    Pop, Dup, Dup2, Swap,
    /// [a b c] → [b c a]
    RotL,
    /// [a b c] → [c a b]
    RotR,
    GetLoc(u16), SetLoc(u16), EmptyLoc(u16),
    /// Con aviso si la variable aún no tiene valor.
    GetLocT(u16, Key), CheckLoc(u16, Key),
    GetVar(u16, u16), SetVar(u16, u16), GetVarT(u16, u16, Key), CheckVar(u16, u16, Key),
    GetGlob(Key, Cell<u32>), TypeGlob(Key), SetGlob(Key, Cell<u32>), InitGlob(Key),
    DeclVar(Key), DeclFn(Key), DeclLex(Key, bool),
    /// Lo que estrena un `eval`: fuera de todo, o en la función que lo llama.
    EvalVar(Key), EvalFn(Key), EvalLoc(u16, Key), Twice(Key),
    PushScope(u16), PopScope, CopyScope,
    This, NewTarget, Callee, ImportMeta, Arguments, Rest(u16), HomeCtor,
    GetProp(Key, Cell<u16>), GetMethod(Key, Cell<u16>), SetProp(Key, Cell<u16>), GetIdx, GetIdxMethod, SetIdx, DelProp(Key), DelIdx,
    GetSuper, SetSuper, GetPriv, GetPrivMethod, SetPriv, HasPriv, AddPriv,
    ToKey, RequireObj,
    Bin(Bin), Neg, Plus, Not, BitNot, TypeOf, Inc, Dec, ToNumeric, ToStr,
    /// Suma una constante pequeña a una variable local: `i++` como sentencia.
    AddLoc(u16, i8),
    /// Compara dos y salta si no se cumple.
    CmpJmpF(Bin, u32),
    Jmp(u32), JmpF(u32), JmpT(u32), JmpFKeep(u32), JmpTKeep(u32), JmpNotNullKeep(u32), JmpNotUndef(u32),
    /// Si no es nada, deja `undefined` y salta; `Pop`, lo quita y salta.
    JmpNull(u32), JmpNullPop(u32),
    Loop(u32),
    Call(u16), CallArr, New(u16), NewArr, SuperCall(u16), SuperCallArr, Eval(u16, u32), EvalArr(u32),
    /// `super()` solo una vez, y un nombre que aún no se puede usar.
    OnlyOnce, Early(Key),
    /// Un parámetro y su sitio en `arguments`, que son lo mismo: [v] → [] y [v] → [v].
    ArgPut(u16, u16), ArgGet(u16, u16),
    Concat(u16), TagObj(u32), Regex(u32, u32),
    Array(u16), ArrPush, ArrSpread,
    Object, Init(Key), InitIdx, Method(Key), MethodIdx, Getter, Setter, Spread, SetProto, ObjRest(u16),
    Closure(u32), Class(bool), ClassMethod(u8, bool), DefField, SetFields, NameFn,
    GetIter(u16), GetAsyncIter(u16), IterNext(u16, u32), IterStep(u16), IterRest(u16), IterClose(u16), IterCloseQuiet(u16),
    IterCall(u16), IterCheck(u32), IterCloseCall(u16), CheckObj,
    ForIn(u16), ForInNext(u16, u32),
    Try(u32), TryFinally(u32), EndTry, Throw, Rethrow,
    Await, Yield, YieldStar(u16), StarDone(u32), YieldRaw, StarReturn, Start,
    Ret, RetUndef, RetCtor,
    BadConst(Key), HasWith(Key), Import,
    // Dos o tres seguidas en una. Las otras siguen en su sitio: si no se puede
    // ir por el camino corto, esta hace lo de la primera y nada más.
    LocLoc(u16, u16), LocProp(u16), LocIdx(u16), LocLocIdx(u16, u16), LocBin(u16), LocCmp(u16), IntBin(i32), ThisProp, SetPropPop(Key, Cell<u16>), Tee(u16), BinJmpF(Bin), KeepPopT(u32), KeepPopF(u32),
}
/// Junta las parejas más corrientes.
fn fuse(ops: &mut [Op]) {
    let mut i = 0;
    while i + 1 < ops.len() {
        let (new, n) = match (&ops[i], &ops[i + 1], ops.get(i + 2)) {
            (Op::GetLoc(a), Op::GetLoc(b), Some(Op::GetIdx)) => (Op::LocLocIdx(*a, *b), 3),
            (Op::GetLoc(_), Op::GetLoc(b), Some(Op::GetProp(..) | Op::Bin(_) | Op::CmpJmpF(..))) => { let _ = b; i += 1; continue }
            (Op::GetLoc(a), Op::GetLoc(b), _) => (Op::LocLoc(*a, *b), 2),
            (Op::GetLoc(a), Op::GetProp(..), _) => (Op::LocProp(*a), 2),
            (Op::GetLoc(a), Op::GetIdx, _) => (Op::LocIdx(*a), 2),
            (Op::GetLoc(a), Op::Bin(b), _) if quick(*b) => (Op::LocBin(*a), 2),
            (Op::GetLoc(a), Op::CmpJmpF(..), _) => (Op::LocCmp(*a), 2),
            (Op::Int(a), Op::Bin(b), _) if quick(*b) => (Op::IntBin(*a), 2),
            (Op::This, Op::GetProp(..), _) => (Op::ThisProp, 2),
            (Op::SetProp(k, h), Op::Pop, _) => (Op::SetPropPop(*k, h.clone()), 2),
            (Op::Dup, Op::SetLoc(a), _) => (Op::Tee(*a), 2),
            (Op::Bin(b), Op::JmpF(_), _) if quick(*b) => (Op::BinJmpF(*b), 2),
            (Op::JmpTKeep(t), Op::Pop, _) => (Op::KeepPopT(*t), 2),
            (Op::JmpFKeep(t), Op::Pop, _) => (Op::KeepPopF(*t), 2),
            _ => { i += 1; continue }
        };
        ops[i] = new;
        i += n;
    }
}
/// Las cuentas que con dos números no pueden fallar.
fn quick(b: Bin) -> bool { !matches!(b, Bin::Exp | Bin::In | Bin::InstanceOf) }

pub struct Code {
    pub ops: Vec<Op>,
    pub consts: Vec<Val>,
    pub fns: Vec<Rc<Code>>,
    /// Trozos de las plantillas con etiqueta.
    pub tags: Vec<Vec<(Option<Str>, Str)>>,
    /// Nombres a la vista de un `eval`.
    pub views: Vec<Rc<Vec<View>>>,
    pub locals: u16,
    pub params: u16,
    pub length: u16,
    pub name: Key,
    pub strict: bool, pub arrow: bool, pub is_async: bool, pub gen: bool, pub method: bool,
    pub ctor: Option<bool>,
    pub keep_args: bool,
    pub src: Rc<str>,
    pub span: (u32, u32),
    /// Dónde está en el texto cada instrucción que puede fallar.
    pub at: Vec<(u32, u32)>,
    /// Función del propio motor: su texto no se enseña.
    pub hidden: bool,
    /// Se puede llamar por el camino corto: ni se para, ni es de una clase, ni
    /// pregunta por sus argumentos.
    pub simple: bool,
}

/// Un bloque con variables fuera de la pila, visto desde un `eval`.
pub struct View { pub names: Vec<(Key, u16, How)>, pub with: bool, kind: Kind, params: bool }

/// Qué es un bloque para quien declara con `var`. `Grows` guarda lo que los
/// `eval` le añaden a la función de dentro: un objeto, como en un `with`.
#[derive(Clone, Copy, PartialEq)]
enum Kind { Block, Func, Arrow, Grows }

/// Dónde queda un `var`.
enum Home { Own(usize, u16), Grows(u16), Global, Clash }

#[derive(Clone, Copy)]
enum Place { Loc(u16), Heap(u16) }

struct Var { place: Place, how: How, ready: bool, patch: Option<usize> }

struct Sc { vars: QuickMap<Key, Var>, heap: bool, func: usize, with: bool, switch: bool, order: Vec<(Key, u16, How)>, kind: Kind, /** Se están dando los valores de los parámetros. */ params: bool, /** Los que aún no lo tienen. */ late: Vec<Key> }

/// Un bloque vacío con el mismo sitio en la cadena que otro.
fn top_like(s: &Sc) -> Sc { Sc { vars: Default::default(), heap: s.heap, func: s.func, with: false, switch: false, order: vec![], kind: Kind::Block, params: false, late: vec![] } }

enum Ctl<'a> {
    Loop { labels: Vec<Key>, breaks: Vec<usize>, nexts: Vec<usize>, looping: bool },
    Scope,
    Iter(u16, bool),
    Try,
    /// Lo que hay que hacer al salir, y cuántos bloques había abiertos fuera.
    Finally(&'a Stmt, usize),
}

struct Fc<'a> { ops: Vec<Op>, consts: Vec<Val>, fns: Vec<Rc<Code>>, tags: Vec<Vec<(Option<Str>, Str)>>, views: Vec<Rc<Vec<View>>>, at: Vec<(u32, u32)>, free: u16, most: u16, ctl: Vec<Ctl<'a>>, labels: Vec<Key>, is_async: bool, gen: bool, derived: bool, done: Option<u16>, /** Dónde está su `arguments` y qué parámetro es cada uno. */ mapped: Option<(u16, Vec<Key>)>, nums: QuickMap<u64, u32> }

pub struct Compiler<'a> { names: &'a mut Names, scopes: Vec<Sc>, fcs: Vec<Fc<'a>>, src: Rc<str>, hidden: bool, module: bool }

/// Cómo se compila el nivel de fuera.
pub enum Mode { Script, Module, Eval(Rc<Vec<View>>), Lib }

pub fn compile(p: &super::parse::Program, src: Rc<str>, names: &mut Names, mode: Mode) -> Rc<Code> {
    let hidden = matches!(mode, Mode::Lib);
    let mut c = Compiler { names, scopes: vec![], fcs: vec![], src, hidden, module: matches!(mode, Mode::Module) };
    let eval = matches!(mode, Mode::Eval(_));
    if let Mode::Eval(view) = &mode {
        for v in view.iter() {
            let vars = v.names.iter().map(|(n, i, how)| (*n, Var { place: Place::Heap(*i), how: *how, ready: false, patch: None })).collect();
            c.scopes.push(Sc { vars, heap: true, func: usize::MAX, with: v.with, switch: false, order: vec![], kind: v.kind, params: v.params, late: vec![] });
        }
    }
    c.begin(false, false, false);
    let done = c.slot();
    if let Some(f) = c.fcs.last_mut() { f.done = Some(done) }
    if eval && p.strict {
        // Lo que declara un eval estricto se queda en él.
        c.enter(&p.scope, true);
        if let Some(s) = c.scopes.last_mut() { s.kind = Kind::Func }
    } else if eval {
        c.eval_names(p);
    } else {
        for d in &p.scope.decls {
            match d.how {
                How::Var => c.op(Op::DeclVar(d.name)),
                How::Fn => {}
                How::Hidden => {}
                h => c.op(Op::DeclLex(d.name, h == How::Const)),
            }
        }
    }
    if eval && !p.strict { c.eval_functions(&p.body) } else { c.functions(&p.body) }
    for s in &p.body { c.stmt(s) }
    if eval { c.leave() }
    c.op(Op::GetLoc(done));
    c.op(Op::Ret);
    let f = c.finish();
    Rc::new(Code { name: k::empty, strict: p.strict, ..f })
}

pub fn compile_fn(f: &Rc<Func>, src: Rc<str>, names: &mut Names) -> Rc<Code> {
    let mut c = Compiler { names, scopes: vec![], fcs: vec![], src, hidden: false, module: false };
    c.function(f)
}

impl View { /// Aquí empieza una función con su propio `new.target`.
    pub fn is_function(&self) -> bool { self.kind == Kind::Func } }

impl<'a> Compiler<'a> {
    fn begin(&mut self, is_async: bool, gen: bool, derived: bool) {
        self.fcs.push(Fc { ops: vec![], consts: vec![], fns: vec![], tags: vec![], views: vec![], at: vec![], free: 0, most: 0, ctl: vec![], labels: vec![], is_async, gen, derived, done: None, mapped: None, nums: Default::default() });
    }
    fn finish(&mut self) -> Code {
        let mut f = self.fcs.pop().expect("función abierta");
        fuse(&mut f.ops);
        Code { ops: f.ops, consts: f.consts, fns: f.fns, tags: f.tags, views: f.views, locals: f.most, params: 0, length: 0, name: k::empty, strict: false, arrow: false, is_async: false, gen: false, method: false, ctor: None, keep_args: false, src: self.src.clone(), span: (0, 0), at: f.at, hidden: self.hidden, simple: false }
    }
    fn fc(&mut self) -> &mut Fc<'a> { self.fcs.last_mut().expect("función abierta") }
    fn op(&mut self, o: Op) { self.fc().ops.push(o) }
    fn op_at(&mut self, o: Op, at: u32) { let f = self.fc(); f.at.push((f.ops.len() as u32, at)); f.ops.push(o) }
    fn here(&self) -> usize { self.fcs.last().map_or(0, |f| f.ops.len()) }
    fn jump(&mut self, make: fn(u32) -> Op) -> usize { self.op(make(0)); self.here() - 1 }
    fn land(&mut self, at: usize) {
        let to = self.here() as u32;
        match &mut self.fc().ops[at] {
            Op::Jmp(t) | Op::JmpF(t) | Op::JmpT(t) | Op::JmpFKeep(t) | Op::JmpTKeep(t) | Op::JmpNotNullKeep(t) | Op::JmpNotUndef(t) | Op::JmpNull(t) | Op::JmpNullPop(t) | Op::IterNext(_, t) | Op::IterCheck(t) | Op::ForInNext(_, t) | Op::Try(t) | Op::TryFinally(t) | Op::StarDone(t) | Op::CmpJmpF(_, t) => *t = to,
            _ => {}
        }
    }
    fn slot(&mut self) -> u16 { let f = self.fc(); let s = f.free; f.free += 1; f.most = f.most.max(f.free); s }
    fn constant(&mut self, v: Val) -> u32 { let f = self.fc(); f.consts.push(v); f.consts.len() as u32 - 1 }
    fn num(&mut self, n: f64) {
        if n == (n as i32) as f64 && !(n == 0.0 && n.is_sign_negative()) { return self.op(Op::Int(n as i32)) }
        let i = match self.fc().nums.get(&n.to_bits()) { Some(i) => *i, None => { let i = self.constant(N(n)); self.fc().nums.insert(n.to_bits(), i); i } };
        self.op(Op::Const(i));
    }
    fn str(&mut self, s: &Str) { let i = self.constant(Val::Str(s.clone())); self.op(Op::Const(i)) }

    // --- Nombres ---------------------------------------------------------

    /// Entra en un bloque: reparte sus nombres entre la pila y fuera de ella.
    fn enter(&mut self, s: &Scope, var_ready: bool) {
        let func = self.fcs.len();
        let heap = s.decls.iter().filter(|d| d.caught).count();
        if heap > 0 { self.op(Op::PushScope(heap as u16)) }
        let mut sc = Sc { vars: Default::default(), heap: heap > 0, func, with: false, switch: false, order: vec![], kind: Kind::Block, params: false, late: vec![] };
        let mut next = 0;
        for d in &s.decls {
            let ready = matches!(d.how, How::Var | How::Fn | How::Param | How::Catch | How::Hidden);
            let (place, patch) = if d.caught {
                next += 1;
                if ready && var_ready { self.op(Op::Undef); self.op(Op::SetVar(0, next - 1)) }
                (Place::Heap(next - 1), None)
            } else {
                let l = self.slot();
                if ready { if var_ready { self.op(Op::Undef); self.op(Op::SetLoc(l)) } (Place::Loc(l), None) } else { self.op(Op::Nop); (Place::Loc(l), Some(self.here() - 1)) }
            };
            if let Place::Heap(i) = place { sc.order.push((d.name, i, d.how)) }
            sc.vars.insert(d.name, Var { place, how: d.how, ready, patch });
        }
        self.scopes.push(sc);
        if heap > 0 { self.fc().ctl.push(Ctl::Scope) }
    }
    fn leave(&mut self) {
        let s = self.scopes.pop().expect("bloque abierto");
        if s.heap { self.op(Op::PopScope); self.fc().ctl.pop(); }
        let locals = s.vars.values().filter(|v| matches!(v.place, Place::Loc(_))).count() as u16;
        self.fc().free -= locals;
    }
    /// Dónde vive un nombre: variable, saltos hasta su bloque, y los `with` de por medio.
    fn find(&self, n: Key) -> (Option<(usize, u16)>, Vec<(u16, bool)>) {
        let (mut hops, mut withs) = (0, vec![]);
        for (i, s) in self.scopes.iter().enumerate().rev() {
            if s.with && n != k::with_ && n != k::this { withs.push((hops, s.kind == Kind::Grows)) }
            if s.vars.contains_key(&n) { return (Some((i, hops)), withs) }
            if s.heap { hops += 1 }
        }
        (None, withs)
    }
    fn ready(&mut self, n: Key) {
        let func = self.fcs.len();
        for s in self.scopes.iter_mut().rev() { if let Some(v) = s.vars.get_mut(&n) { if s.func == func && !s.switch { v.ready = true } return } }
    }
    fn get(&mut self, n: Key, at: u32, kind: u8) {
        let (found, withs) = self.find(n);
        let mut ends = vec![];
        for (h, grows) in withs {
            self.op(Op::GetVar(h, 0));
            self.op(Op::HasWith(n));
            let no = self.jump(Op::JmpF);
            // Una función importada no recibe `this`.
            match kind { 2 if self.module || grows => { self.op_at(Op::GetProp(n, Cell::new(0)), at); self.op(Op::Undef) } 2 => self.op_at(Op::GetMethod(n, Cell::new(0)), at), _ => self.op_at(Op::GetProp(n, Cell::new(0)), at) }
            ends.push(self.jump(Op::Jmp));
            self.land(no);
            self.op(Op::Pop);
        }
        match found {
            None if n == k::undefined => self.op(Op::Undef),
            None => if kind == 1 { self.op(Op::TypeGlob(n)) } else { self.op_at(Op::GetGlob(n, Cell::new(0)), at) },
            Some((i, _)) if self.scopes[i].func == self.fcs.len() && self.scopes[i].late.contains(&n) => { self.op_at(Op::Early(n), at); self.op(Op::Undef) }
            Some((i, hops)) => {
                let func = self.fcs.len();
                let v = &self.scopes[i].vars[&n];
                debug_assert!(self.scopes[i].func == func || matches!(v.place, Place::Heap(_)), "{} es de otra función", self.names.text(n));
                let safe = v.ready && self.scopes[i].func == func || matches!(self.scopes[i].vars[&n].how, How::Var | How::Fn | How::Param | How::Catch);
                match self.scopes[i].vars[&n].place {
                    Place::Loc(l) if safe => self.op(Op::GetLoc(l)),
                    Place::Loc(l) => { self.guard(i, n, l); self.op_at(Op::GetLocT(l, n), at) }
                    Place::Heap(x) if safe => self.op(Op::GetVar(hops, x)),
                    Place::Heap(x) => self.op_at(Op::GetVarT(hops, x, n), at),
                }
            }
        }
        if kind == 2 { self.op(Op::Undef) }
        for e in ends { self.land(e) }
    }
    /// La variable se mira antes de estrenarla: hay que vaciarla al entrar.
    fn guard(&mut self, i: usize, n: Key, l: u16) {
        if let Some(p) = self.scopes[i].vars.get_mut(&n).and_then(|v| v.patch.take()) { self.fc().ops[p] = Op::EmptyLoc(l) }
    }
    /// Guarda lo de arriba de la pila en un nombre. `init`: es su estreno.
    fn put(&mut self, n: Key, at: u32, init: bool) {
        let (found, withs) = self.find(n);
        let mut ends = vec![];
        if !init {
            for (h, _) in withs {
                self.op(Op::GetVar(h, 0));
                self.op(Op::HasWith(n));
                let no = self.jump(Op::JmpF);
                self.op(Op::Swap);
                self.op_at(Op::SetProp(n, Cell::new(0)), at);
                self.op(Op::Pop);
                ends.push(self.jump(Op::Jmp));
                self.land(no);
                self.op(Op::Pop);
            }
        }
        match found {
            None => self.op_at(if init { Op::InitGlob(n) } else { Op::SetGlob(n, Cell::new(0)) }, at),
            Some((i, hops)) => {
                let func = self.fcs.len();
                let v = &self.scopes[i].vars[&n];
                let (place, how) = (v.place, v.how);
                let safe = init || v.ready && self.scopes[i].func == func || matches!(how, How::Var | How::Fn | How::Param | How::Catch);
                if !safe { match place { Place::Loc(l) => { self.guard(i, n, l); self.op_at(Op::CheckLoc(l, n), at) } Place::Heap(x) => self.op_at(Op::CheckVar(hops, x, n), at) } }
                if !init && how == How::Const { self.op_at(Op::BadConst(n), at); self.op(Op::Pop) }
                // El nombre propio de una función no se puede cambiar, pero no avisa.
                else if !init && how == How::Hidden && n != k::arguments && n != k::this { self.op(Op::Pop) }
                else { match place { Place::Loc(l) => self.op(Op::SetLoc(l)), Place::Heap(x) => self.op(Op::SetVar(hops, x)) } }
                if init { self.ready(n) } else if self.scopes[i].kind == Kind::Func && self.scopes[i].func == func { self.arg_put(n) }
            }
        }
        for e in ends { self.land(e) }
    }

    // --- `arguments` y los parámetros --------------------------------------

    /// Dónde está un parámetro de esta función, aunque otro nombre lo tape.
    fn param(&self, n: Key) -> Option<(Place, u16)> {
        let mut hops = 0;
        for s in self.scopes.iter().rev() {
            if s.func != self.fcs.len() { return None }
            if s.kind == Kind::Func { return s.vars.get(&n).map(|v| (v.place, hops)) }
            if s.heap { hops += 1 }
        }
        None
    }
    fn load(&mut self, at: (Place, u16)) { match at.0 { Place::Loc(l) => self.op(Op::GetLoc(l)), Place::Heap(x) => self.op(Op::GetVar(at.1, x)) } }
    /// Tras cambiar un parámetro, cambia también en `arguments`.
    fn arg_put(&mut self, n: Key) {
        let Some((m, i)) = self.fc().mapped.as_ref().and_then(|(m, l)| l.iter().rposition(|k| *k == n).map(|i| (*m, i as u16))) else { return };
        let Some(at) = self.param(n) else { return };
        self.load(at);
        self.op(Op::ArgPut(m, i));
    }
    /// Y al revés, tras escribir en `arguments[…]`.
    fn arg_back(&mut self, o: &Expr) {
        if !matches!(o, Expr::Name(k::arguments, _)) { return }
        let Some((m, l)) = self.fc().mapped.clone() else { return };
        for (i, n) in l.iter().enumerate().filter(|(i, n)| l.iter().rposition(|k| k == *n) == Some(*i)) {
            let Some(at) = self.param(*n) else { return };
            self.load(at);
            self.op(Op::ArgGet(m, i as u16));
            match at.0 { Place::Loc(l) => self.op(Op::SetLoc(l)), Place::Heap(x) => self.op(Op::SetVar(at.1, x)) }
        }
    }
    /// Lo que valdrá el programa si esta sentencia no da nada.
    fn fresh(&mut self) { if let Some(d) = self.fc().done { self.op(Op::Undef); self.op(Op::SetLoc(d)) } }

    // --- Lo que declara un `eval` -----------------------------------------

    /// La función (o el mundo) a la que va a parar un `var`.
    fn home(&self, n: Key) -> Home {
        let mut hops = 0;
        for (i, s) in self.scopes.iter().enumerate().rev() {
            let how = s.vars.get(&n).map(|v| v.how);
            let fixed = matches!(how, Some(How::Let | How::Const | How::Class));
            match s.kind {
                Kind::Grows => return Home::Grows(hops),
                Kind::Block => if fixed || how == Some(How::Fn) { return Home::Clash },
                // En los valores de los parámetros, el cuerpo aún no existe.
                Kind::Func | Kind::Arrow if s.params => if how == Some(How::Param) || n == k::arguments && s.kind == Kind::Func { return Home::Clash },
                Kind::Func | Kind::Arrow => match how {
                    _ if fixed => return Home::Clash,
                    None => {}
                    Some(How::Hidden) if n != k::arguments => {}
                    _ => return Home::Own(i, hops),
                },
            }
            if s.heap { hops += 1 }
        }
        Home::Global
    }
    /// Guarda lo de arriba de la pila donde iría un `var`, sin mirar los bloques.
    fn put_home(&mut self, n: Key, fresh: bool) {
        match self.home(n) {
            Home::Own(i, h) => match self.scopes[i].vars[&n].place { Place::Loc(l) => self.op(Op::SetLoc(l)), Place::Heap(x) => self.op(Op::SetVar(h, x)) },
            Home::Grows(h) => { self.op(Op::GetVar(h, 0)); self.op(Op::Swap); self.op(Op::SetProp(n, Cell::new(0))); self.op(Op::Pop) }
            Home::Global => self.op(if fresh { Op::EvalFn(n) } else { Op::SetGlob(n, Cell::new(0)) }),
            Home::Clash => self.op(Op::Pop),
        }
    }
    fn eval_names(&mut self, p: &super::parse::Program) {
        let (vars, own): (Vec<&Decl>, Vec<&Decl>) = p.scope.decls.iter().partition(|d| matches!(d.how, How::Var | How::Fn));
        // Primero lo que no puede ser: si algo choca, no se declara nada.
        for d in &vars { if let Home::Clash = self.home(d.name) { self.op(Op::Twice(d.name)) } }
        for d in &vars {
            match self.home(d.name) {
                Home::Grows(h) => self.op(Op::EvalLoc(h, d.name)),
                Home::Global if d.how == How::Var => self.op(Op::EvalVar(d.name)),
                _ => {}
            }
        }
        self.enter(&Scope { decls: own.into_iter().cloned().collect(), eval: p.scope.eval, grows: false }, true);
    }
    fn eval_functions(&mut self, body: &'a [Stmt]) {
        for s in body {
            let mut s = s;
            while let Stmt::Label(_, i) = s { s = i }
            if let Stmt::Fn(n, f, _) = s { self.closure(f); self.put_home(*n, true) }
        }
    }

    // --- Funciones --------------------------------------------------------

    fn function(&mut self, f: &'a Rc<Func>) -> Rc<Code> {
        self.begin(f.is_async, f.gen, f.ctor == Some(true));
        // Los parámetros sencillos se quedan donde los deja la llamada.
        let n = f.params.len() as u16;
        for _ in 0..n { self.slot(); }
        if f.scope.grows {
            // El nombre propio va detrás: un `eval` puede declarar otro igual.
            self.op(Op::PushScope(1 + f.own_name as u16));
            self.op(Op::Undef);
            self.op(Op::SetVar(0, 0));
            self.fc().ctl.push(Ctl::Scope);
            let mut vars: QuickMap<Key, Var> = Default::default();
            if f.own_name {
                self.op(Op::Callee);
                self.op(Op::SetVar(0, 1));
                vars.insert(f.name, Var { place: Place::Heap(1), how: How::Hidden, ready: true, patch: None });
            }
            self.scopes.push(Sc { vars, heap: true, func: self.fcs.len(), with: true, switch: false, order: vec![], kind: Kind::Grows, params: false, late: vec![] });
        }
        let aside = |d: &Decl| f.scope.grows && f.own_name && d.how == How::Hidden && d.name == f.name;
        let heap = f.scope.decls.iter().filter(|d| d.caught && !aside(d)).count();
        if heap > 0 { self.op(Op::PushScope(heap as u16)); self.fc().ctl.push(Ctl::Scope) }
        let mut sc = Sc { vars: Default::default(), heap: heap > 0, func: self.fcs.len(), with: false, switch: false, order: vec![], kind: if f.arrow { Kind::Arrow } else { Kind::Func }, params: f.params.iter().any(|(p, d)| d.is_some() || !matches!(p, Pat::To(_))) || matches!(f.rest, Some(Pat::Array(..) | Pat::Object(..))), late: vec![] };
        let mut next = 0u16;
        let mut plain: QuickMap<Key, u16> = Default::default();
        for (i, (p, _)) in f.params.iter().enumerate() { if let Pat::To(Expr::Name(n, _)) = p { plain.insert(*n, i as u16); } }
        let mut late = vec![];
        for d in f.scope.decls.iter().filter(|d| !aside(d)) {
            let ready = !matches!(d.how, How::Let | How::Const | How::Class) && d.name != k::this;
            let (place, mut patch) = if d.caught { next += 1; (Place::Heap(next - 1), None) }
                else if let Some(i) = plain.get(&d.name) { (Place::Loc(*i), None) }
                else { (Place::Loc(self.slot()), None) };
            match place {
                Place::Heap(i) => { sc.order.push((d.name, i, d.how)); if ready && !plain.contains_key(&d.name) { late.push(Op::SetVar(0, i)) } }
                Place::Loc(l) => if !ready { if d.name == k::this { self.op(Op::EmptyLoc(l)) } else { self.op(Op::Nop); patch = Some(self.here() - 1) } } else if self.fc().is_async || self.fc().gen { },
            }
            sc.vars.insert(d.name, Var { place, how: d.how, ready, patch });
        }
        for o in late { self.op(Op::Undef); self.op(o) }
        self.scopes.push(sc);
        if f.uses_args && f.scope.decls.iter().any(|d| d.name == k::arguments && d.how == How::Hidden) {
            self.op(Op::Arguments);
            // Fuera del código estricto, `arguments[0]` y el primer parámetro son lo mismo.
            if !f.strict && f.rest.is_none() && !f.params.is_empty() && f.params.iter().all(|(p, d)| d.is_none() && matches!(p, Pat::To(_))) {
                let m = self.slot();
                self.op(Op::Dup);
                self.op(Op::SetLoc(m));
                self.fc().mapped = Some((m, f.params.iter().map(|(p, _)| if let Pat::To(Expr::Name(n, _)) = p { *n } else { k::empty }).collect()));
            }
            self.put(k::arguments, 0, true)
        }
        if f.own_name && !f.scope.grows { self.op(Op::Callee); self.put(f.name, 0, true) }
        if f.params.iter().any(|(_, d)| d.is_some()) {
            let late = f.params.iter().filter_map(|(p, _)| if let Pat::To(Expr::Name(n, _)) = p { Some(*n) } else { None }).collect();
            if let Some(s) = self.scopes.last_mut() { s.late = late }
        }
        for (i, (p, d)) in f.params.iter().enumerate() {
            let i = i as u16;
            if let Some(d) = d {
                self.op(Op::GetLoc(i));
                let skip = self.jump(Op::JmpNotUndef);
                self.op(Op::Pop);
                self.expr(d);
                self.land(skip);
                self.op(Op::SetLoc(i));
            }
            match p {
                Pat::To(Expr::Name(n, at)) => {
                    // Con el mismo nombre dos veces vale el último.
                    if plain.get(n) == Some(&i) && matches!(self.find(*n).0, Some((s, _)) if matches!(self.scopes[s].vars[n].place, Place::Heap(_))) { self.op(Op::GetLoc(i)); self.put(*n, *at, true) }
                }
                p => { self.op(Op::GetLoc(i)); self.store(p, true) }
            }
            if let (Pat::To(Expr::Name(n, _)), Some(s)) = (p, self.scopes.last_mut()) { s.late.retain(|k| k != n) }
        }
        if let Some(r) = &f.rest { self.op(Op::Rest(n)); self.store(r, true) }
        if let Some(s) = self.scopes.last_mut() { s.params = false }
        if f.gen { self.op(Op::Start) }
        self.functions(&f.body);
        for s in &f.body { self.stmt(s) }
        self.finish_return(f.ctor);
        self.scopes.pop();
        if f.scope.grows { self.scopes.pop(); }
        let code = self.finish();
        let length = f.params.iter().take_while(|p| p.1.is_none()).count() as u16;
        Rc::new(Code { name: f.name, params: n, length, strict: f.strict, arrow: f.arrow, is_async: f.is_async, gen: f.gen, method: f.method, ctor: f.ctor, keep_args: f.uses_args || f.rest.is_some() || f.scope.eval, simple: !(f.uses_args || f.rest.is_some() || f.scope.eval || f.is_async || f.gen || f.ctor.is_some()), span: f.span, ..code })
    }
    fn finish_return(&mut self, ctor: Option<bool>) {
        if ctor == Some(true) { self.op(Op::Undef); self.this(); self.op(Op::RetCtor) } else { self.op(Op::RetUndef) }
    }
    fn closure(&mut self, f: &'a Rc<Func>) {
        let c = self.function(f);
        let fc = self.fc();
        fc.fns.push(c);
        let i = fc.fns.len() as u32 - 1;
        self.op(Op::Closure(i));
    }
    /// Las funciones declaradas valen desde el principio de su bloque.
    fn functions(&mut self, body: &'a [Stmt]) {
        for s in body {
            let mut s = s;
            while let Stmt::Label(_, i) = s { s = i }
            if let Stmt::Fn(n, f, _) = s {
                self.closure(f);
                if self.find(*n).0.is_none() { self.op(Op::DeclFn(*n)) } else { self.put(*n, 0, true) }
            }
        }
    }
    fn this(&mut self) {
        if self.find(k::this).0.is_some() { self.get(k::this, 0, 0) } else { self.op(Op::This) }
    }

    // --- Sentencias -------------------------------------------------------

    fn block(&mut self, body: &'a [Stmt], s: &Scope) {
        self.enter(s, true);
        self.functions(body);
        for s in body { self.stmt(s) }
        self.leave();
    }
    fn stmt(&mut self, s: &'a Stmt) {
        let labels = if matches!(s, Stmt::Label(..)) { vec![] } else { std::mem::take(&mut self.fc().labels) };
        if matches!(s, Stmt::If(..) | Stmt::While(..) | Stmt::Do(..) | Stmt::ForIn { .. } | Stmt::ForOf { .. } | Stmt::Switch(..) | Stmt::Try(..) | Stmt::With(..)) { self.fresh() }
        match s {
            Stmt::Empty => {}
            Stmt::Expr(e) => {
                if let Some(d) = self.fc().done { self.expr(e); return self.op(Op::SetLoc(d)) }
                self.effect(e);
            }
            Stmt::Decl(how, list) => for (p, v) in list {
                match (p, v) {
                    (_, Some(v)) => { self.expr(v); self.store(p, *how != How::Var) }
                    (Pat::To(Expr::Name(n, at)), None) if *how != How::Var => { self.op(Op::Undef); self.put(*n, *at, true) }
                    _ => {}
                }
            },
            Stmt::Fn(n, _, out) => if *out {
                // Al pasar por aquí, la función del bloque sale fuera.
                self.get(*n, 0, 0);
                let top = self.scopes.pop().expect("bloque");
                // Se deja un hueco: el bloque sigue abierto al correr.
                self.scopes.push(top_like(&top));
                self.put_home(*n, false);
                self.scopes.pop();
                self.scopes.push(top);
            },
            Stmt::Class(n, c) => { self.class(c); self.put(*n, 0, true) }
            Stmt::Return(e) => {
                match e { Some(e) => self.expr(e), None => self.op(Op::Undef) }
                if self.fc().is_async && self.fc().gen && e.is_some() { self.op(Op::Await) }
                let t = self.slot();
                let clean = self.fc().ctl.iter().any(|c| matches!(c, Ctl::Iter(..) | Ctl::Try | Ctl::Finally(..)));
                if clean { self.op(Op::SetLoc(t)); self.unwind(0, false); self.op(Op::GetLoc(t)) }
                self.fc().free -= 1;
                if self.fc().derived { self.this_raw(); self.op(Op::RetCtor) } else { self.op(Op::Ret) }
            }
            Stmt::If(t, a, b) => {
                let no = self.test(t);
                self.stmt(a);
                if let Some(b) = b {
                    let end = self.jump(Op::Jmp);
                    self.land(no);
                    self.stmt(b);
                    self.land(end);
                } else { self.land(no) }
            }
            Stmt::While(t, body) => {
                let top = self.here();
                let out = if matches!(t, Expr::Bool(true)) { None } else { Some(self.test(t)) };
                self.looped(labels, body);
                self.nexts();
                self.op(Op::Loop(top as u32));
                if let Some(o) = out { self.land(o) }
                self.breaks();
            }
            Stmt::Do(body, t) => {
                let top = self.here();
                self.looped(labels, body);
                self.nexts();
                let out = self.test(t);
                self.op(Op::Loop(top as u32));
                self.land(out);
                self.breaks();
            }
            Stmt::For { init, test, step, body, scope } => {
                self.enter(scope, false);
                if let Some(i) = init { self.stmt(i) }
                self.fresh();
                let copies = self.scopes.last().is_some_and(|s| s.heap) && scope.decls.iter().any(|d| d.how == How::Let && d.caught);
                if copies { self.op(Op::CopyScope) }
                let top = self.here();
                let out = test.as_ref().map(|t| self.test(t));
                self.looped(labels, body);
                self.nexts();
                if copies { self.op(Op::CopyScope) }
                if let Some(s) = step { self.effect(s) }
                self.op(Op::Loop(top as u32));
                if let Some(o) = out { self.land(o) }
                self.breaks();
                self.leave();
            }
            Stmt::ForIn { how, to, from, body, scope } => {
                self.expr(from);
                let it = self.slot();
                self.op(Op::ForIn(it));
                let top = self.here();
                self.op(Op::ForInNext(it, 0));
                self.each(*how, to, body, scope, labels, None);
                self.nexts();
                self.op(Op::Loop(top as u32));
                self.land(top);
                self.breaks();
                self.fc().free -= 1;
            }
            Stmt::ForOf { how, to, from, body, scope, wait } => {
                self.expr(from);
                let it = self.slot();
                self.slot();
                self.op(if *wait { Op::GetAsyncIter(it) } else { Op::GetIter(it) });
                let top = self.here();
                let out = if *wait { self.op(Op::IterCall(it)); self.op(Op::Await); self.jump(Op::IterCheck) } else { self.op(Op::IterNext(it, 0)); top };
                self.each(*how, to, body, scope, labels, Some((it, *wait)));
                self.nexts();
                self.op(Op::Loop(top as u32));
                self.land(out);
                self.breaks();
                self.fc().free -= 2;
            }
            Stmt::Break(l) | Stmt::Continue(l) => {
                let go = matches!(s, Stmt::Continue(_));
                let ctl = &self.fc().ctl;
                let Some(at) = ctl.iter().rposition(|c| match (c, l) {
                    (Ctl::Loop { labels, looping, .. }, Some(l)) => labels.contains(l) && (*looping || !go),
                    (Ctl::Loop { looping, labels, .. }, None) => *looping || !go && labels.is_empty(),
                    _ => false,
                }) else { return self.op(Op::BadConst(k::empty)) };
                self.unwind(at + 1, go);
                let j = self.jump(Op::Jmp);
                if let Ctl::Loop { breaks, nexts, .. } = &mut self.fc().ctl[at] { if go { nexts.push(j) } else { breaks.push(j) } }
            }
            Stmt::Throw(e, at) => { self.expr(e); self.op_at(Op::Throw, *at) }
            Stmt::Label(n, body) => {
                self.fc().labels.push(*n);
                if matches!(**body, Stmt::Label(..) | Stmt::For { .. } | Stmt::ForIn { .. } | Stmt::ForOf { .. } | Stmt::While(..) | Stmt::Do(..)) { return self.stmt(body) }
                let labels = std::mem::take(&mut self.fc().labels);
                self.fc().ctl.push(Ctl::Loop { labels, breaks: vec![], nexts: vec![], looping: false });
                self.stmt(body);
                self.breaks();
            }
            Stmt::Block(b, s) => self.block(b, s),
            Stmt::With(o, body, s) => {
                self.expr(o);
                self.enter(s, false);
                self.op(Op::SetVar(0, 0));
                if let Some(s) = self.scopes.last_mut() { s.with = true }
                self.stmt(body);
                self.leave();
            }
            Stmt::Switch(on, cases, scope) => {
                self.expr(on);
                let v = self.slot();
                self.op(Op::SetLoc(v));
                self.enter(scope, true);
                if let Some(s) = self.scopes.last_mut() { s.switch = true }
                for (_, b) in cases { self.functions(b) }
                self.fc().ctl.push(Ctl::Loop { labels, breaks: vec![], nexts: vec![], looping: false });
                // `break` sin nombre también sale de aquí.
                if let Some(Ctl::Loop { labels, .. }) = self.fc().ctl.last_mut() { labels.clear() }
                let mut jumps = vec![];
                for (t, _) in cases {
                    jumps.push(t.as_ref().map(|t| { self.op(Op::GetLoc(v)); self.expr(t); self.op(Op::Bin(Bin::Seq)); self.jump(Op::JmpT) }));
                }
                let none = self.jump(Op::Jmp);
                let mut had = false;
                for ((_, b), j) in cases.iter().zip(jumps) {
                    match j { Some(j) => self.land(j), None => { had = true; self.land(none) } }
                    for s in b { self.stmt(s) }
                }
                if !had { self.land(none) }
                self.breaks();
                self.leave();
                self.fc().free -= 1;
            }
            Stmt::Try(body, catch, last) => {
                let outer = last.as_ref().map(|l| { let h = self.jump(Op::TryFinally); let open = self.scopes.len(); self.fc().ctl.push(Ctl::Finally(l, open)); h });
                if let Some((to, b, scope)) = catch {
                    let h = self.jump(Op::Try);
                    self.fc().ctl.push(Ctl::Try);
                    self.stmt(body);
                    self.fc().ctl.pop();
                    self.op(Op::EndTry);
                    let end = self.jump(Op::Jmp);
                    self.land(h);
                    self.enter(scope, false);
                    match to { Some(p) => self.store(p, true), None => self.op(Op::Pop) }
                    self.stmt(b);
                    self.leave();
                    self.land(end);
                } else { self.stmt(body) }
                if let (Some(h), Some(l)) = (outer, last) {
                    self.fc().ctl.pop();
                    self.op(Op::EndTry);
                    self.stmt(l);
                    let end = self.jump(Op::Jmp);
                    self.land(h);
                    // Llega con el fallo y su clase: se guardan mientras corre el final.
                    let (a, b) = (self.slot(), self.slot());
                    self.op(Op::SetLoc(b));
                    self.op(Op::SetLoc(a));
                    self.stmt(l);
                    self.op(Op::GetLoc(a));
                    self.op(Op::GetLoc(b));
                    self.op(Op::Rethrow);
                    self.fc().free -= 2;
                    self.land(end);
                }
            }
        }
    }
    /// Lo de `this` al devolver desde un constructor derivado: sin mirar si está.
    fn this_raw(&mut self) {
        match self.find(k::this).0 { Some((i, h)) => match self.scopes[i].vars[&k::this].place { Place::Loc(l) => self.op(Op::GetLoc(l)), Place::Heap(x) => self.op(Op::GetVar(h, x)) }, None => self.op(Op::This) }
    }
    fn looped(&mut self, labels: Vec<Key>, body: &'a Stmt) {
        self.fc().ctl.push(Ctl::Loop { labels, breaks: vec![], nexts: vec![], looping: true });
        self.stmt(body);
    }
    fn nexts(&mut self) {
        let list = match self.fc().ctl.last_mut() { Some(Ctl::Loop { nexts, .. }) => std::mem::take(nexts), _ => vec![] };
        for j in list { self.land(j) }
    }
    fn breaks(&mut self) { if let Some(Ctl::Loop { breaks, .. }) = self.fc().ctl.pop() { for j in breaks { self.land(j) } } }
    /// Cuerpo de `for…in` y `for…of`, con el valor ya en la pila.
    fn each(&mut self, how: Option<How>, to: &'a Pat, body: &'a Stmt, scope: &'a Scope, labels: Vec<Key>, iter: Option<(u16, bool)>) {
        self.fc().ctl.push(Ctl::Loop { labels, breaks: vec![], nexts: vec![], looping: true });
        let h = iter.map(|(it, wait)| { let h = self.jump(Op::TryFinally); self.fc().ctl.push(Ctl::Iter(it, wait)); h });
        // El valor se guarda mientras se abre el bloque de esta vuelta.
        self.enter(scope, false);
        self.store(to, how.is_some_and(|h| h != How::Var));
        self.stmt(body);
        self.leave();
        // `continue` pasa por aquí con el cierre puesto: se quita antes de seguir.
        if let (Some(h), Some((it, wait))) = (h, iter) {
            self.fc().ctl.pop();
            self.op(Op::EndTry);
            let end = self.jump(Op::Jmp);
            self.land(h);
            let (a, b) = (self.slot(), self.slot());
            self.op(Op::SetLoc(b));
            self.op(Op::SetLoc(a));
            if wait { self.op(Op::IterCloseCall(it)); self.op(Op::Await); self.op(Op::Pop) } else { self.op(Op::IterCloseQuiet(it)) }
            self.op(Op::GetLoc(a));
            self.op(Op::GetLoc(b));
            self.op(Op::Rethrow);
            self.fc().free -= 2;
            self.land(end);
        }
    }
    /// Deja limpio lo abierto desde `to`: bloques, bucles y finales pendientes.
    fn unwind(&mut self, to: usize, go: bool) {
        let mut saved = vec![];
        while self.fc().ctl.len() > to {
            let c = self.fc().ctl.pop().expect("control");
            match &c {
                Ctl::Scope => self.op(Op::PopScope),
                Ctl::Iter(it, wait) => {
                    self.op(Op::EndTry);
                    // Con `continue` del propio bucle no se cierra: sigue.
                    if !(go && self.fc().ctl.len() == to) {
                        if *wait { self.op(Op::IterCloseCall(*it)); self.op(Op::Await); self.op(Op::CheckObj) } else { self.op(Op::IterClose(*it)) }
                    }
                }
                Ctl::Try => self.op(Op::EndTry),
                Ctl::Finally(s, open) => {
                    self.op(Op::EndTry);
                    let s: &'a Stmt = s;
                    // El `finally` no ve los bloques de los que se está saliendo.
                    let inner = self.scopes.split_off(*open);
                    let d = self.fc().done.take();
                    self.stmt(s);
                    self.fc().done = d;
                    self.scopes.extend(inner);
                }
                Ctl::Loop { .. } => {}
            }
            saved.push(c);
        }
        while let Some(c) = saved.pop() { self.fc().ctl.push(c) }
    }

    // --- Expresiones ------------------------------------------------------

    /// Condición: devuelve el salto que se toma si no se cumple.
    fn test(&mut self, e: &'a Expr) -> usize {
        match e {
            Expr::Paren(e) => self.test(e),
            Expr::Bin(op @ (Bin::Lt | Bin::Gt | Bin::Le | Bin::Ge | Bin::Seq | Bin::Sne | Bin::Eq | Bin::Ne), a, b, _) => {
                self.expr(a);
                self.expr(b);
                self.op(Op::CmpJmpF(*op, 0));
                self.here() - 1
            }
            Expr::Un(Un::Not, e) => { self.expr(e); self.jump(Op::JmpT) }
            e => { self.expr(e); self.jump(Op::JmpF) }
        }
    }
    /// Expresión cuyo valor no importa.
    fn effect(&mut self, e: &'a Expr) {
        match e {
            Expr::Update { inc, to, .. } => {
                if let Expr::Name(n, _) = &**to {
                    if let (Some((i, _)), true) = { let f = self.find(*n); (f.0, f.1.is_empty()) } {
                        let v = &self.scopes[i].vars[n];
                        if let (Place::Loc(l), true, false) = (v.place, v.ready && self.scopes[i].func == self.fcs.len(), matches!(v.how, How::Const | How::Hidden) || self.fcs.last().is_some_and(|f| f.mapped.is_some())) { return self.op(Op::AddLoc(l, if *inc { 1 } else { -1 })) }
                    }
                }
                self.update(*inc, true, to);
            }
            Expr::Assign(p, v, at) => match &**p {
                Pat::To(Expr::Name(n, _)) => { self.expr(v); return self.put(*n, *at, false) }
                Pat::To(_) => self.expr(e),
                p => { self.expr(v); return self.store(p, false) }
            },
            Expr::Logic(op, a, b) => {
                self.expr(a);
                let j = self.jump(match op { Logic::And => Op::JmpF, Logic::Or => Op::JmpT, Logic::Nullish => Op::JmpNotNullKeep });
                if *op == Logic::Nullish { self.op(Op::Pop); self.expr(b); self.land(j); return self.op(Op::Pop) }
                self.effect(b);
                return self.land(j);
            }
            Expr::Cond(t, a, b) => {
                let no = self.test(t);
                self.effect(a);
                let end = self.jump(Op::Jmp);
                self.land(no);
                self.effect(b);
                return self.land(end);
            }
            Expr::Seq(all) => { for e in all { self.effect(e) } return }
            Expr::Un(Un::Void, e) => return self.effect(e),
            Expr::Paren(e) => return self.effect(e),
            e => self.expr(e),
        }
        self.op(Op::Pop);
    }
    fn logic(&mut self, op: Logic) -> usize { self.jump(match op { Logic::And => Op::JmpFKeep, Logic::Or => Op::JmpTKeep, Logic::Nullish => Op::JmpNotNullKeep }) }

    fn expr(&mut self, e: &'a Expr) {
        match e {
            Expr::Num(n) => self.num(*n),
            Expr::Str(s) => self.str(s),
            Expr::Big(b) => { let v = super::big::Big::parse(b).unwrap_or_default(); let i = self.constant(Val::Big(Rc::new(v))); self.op(Op::Const(i)) }
            Expr::Bool(b) => self.op(if *b { Op::True } else { Op::False }),
            Expr::Null => self.op(Op::Null),
            Expr::Undef => self.op(Op::Undef),
            Expr::This => self.this(),
            Expr::NewTarget => self.op(Op::NewTarget),
            Expr::ImportMeta => self.op(Op::ImportMeta),
            Expr::Regex(a, b) => { let (a, b) = (self.constant(Val::Str(a.clone())), self.constant(Val::Str(b.clone()))); self.op(Op::Regex(a, b)) }
            Expr::Template(parts, vals) => {
                let mut n = 0;
                for (i, p) in parts.iter().enumerate() {
                    if p.len() > 0 || i == 0 && vals.is_empty() { self.str(p); n += 1 }
                    if let Some(v) = vals.get(i) { self.expr(v); self.op(Op::ToStr); n += 1 }
                }
                if n != 1 { self.op(Op::Concat(n)) }
            }
            Expr::Tagged(tag, parts, vals, at) => {
                self.callee(tag);
                let f = self.fc();
                f.tags.push(parts.clone());
                let i = f.tags.len() as u32 - 1;
                self.op(Op::TagObj(i));
                for v in vals { self.expr(v) }
                self.op_at(Op::Call(vals.len() as u16 + 1), *at);
            }
            Expr::Name(n, at) => self.get(*n, *at, 0),
            Expr::Array(items) => {
                let plain = items.iter().take(1000).take_while(|e| !matches!(e, Some(Expr::Spread(_)))).count();
                for e in &items[..plain] { match e { Some(e) => self.expr(e), None => self.op(Op::Hole) } }
                self.op(Op::Array(plain as u16));
                for e in &items[plain..] {
                    match e { Some(Expr::Spread(e)) => { self.expr(e); self.op(Op::ArrSpread) } Some(e) => { self.expr(e); self.op(Op::ArrPush) } None => { self.op(Op::Hole); self.op(Op::ArrPush) } }
                }
            }
            Expr::Object(items) => { self.op(Op::Object); for m in items { self.member(m) } }
            Expr::Fn(f) => self.closure(f),
            Expr::Class(c) => self.class(c),
            Expr::Un(op, e) => match op {
                Un::TypeOf => { if let Expr::Name(n, at) = &**e { self.get(*n, *at, 1) } else { self.expr(e) } self.op(Op::TypeOf) }
                Un::Delete => self.delete(e),
                Un::Void => { self.effect(e); self.op(Op::Undef) }
                Un::Not => { self.expr(e); self.op(Op::Not) }
                Un::Neg => { self.expr(e); self.op(Op::Neg) }
                Un::Plus => { self.expr(e); self.op(Op::Plus) }
                Un::BitNot => { self.expr(e); self.op(Op::BitNot) }
            },
            Expr::Update { inc, prefix, to } => self.update(*inc, *prefix, to),
            Expr::Bin(op, a, b, at) => { self.expr(a); self.expr(b); self.op_at(Op::Bin(*op), *at) }
            Expr::Logic(op, a, b) => { self.expr(a); let j = self.logic(*op); self.op(Op::Pop); self.expr(b); self.land(j) }
            Expr::Assign(p, v, at) => match &**p {
                Pat::To(Expr::Name(n, _)) => { self.expr(v); self.op(Op::Dup); self.put(*n, *at, false) }
                Pat::To(Expr::Get(o, key, _, _)) => {
                    self.expr(o);
                    match &**key {
                        Prop::Key(n) => { self.expr(v); self.op_at(Op::SetProp(*n, Cell::new(0)), *at) }
                        Prop::Computed(x) => { self.expr(x); self.expr(v); self.op_at(Op::SetIdx, *at); self.arg_back(o) }
                        Prop::Private(n) => { self.get(*n, *at, 0); self.expr(v); self.op_at(Op::SetPriv, *at) }
                    }
                }
                Pat::To(Expr::SuperGet(key, _)) => { self.this(); self.super_key(key); self.expr(v); self.op_at(Op::SetSuper, *at) }
                p => { self.expr(v); self.op(Op::Dup); self.store(p, false) }
            },
            Expr::AssignOp(to, op, v, at) => {
                self.load_ref(to);
                self.expr(v);
                self.op_at(Op::Bin(*op), *at);
                self.save_ref(to, *at);
            }
            Expr::AssignLogic(to, op, v) => {
                self.load_ref(to);
                let j = self.logic(*op);
                self.op(Op::Pop);
                self.expr(v);
                self.save_ref(to, 0);
                let end = self.jump(Op::Jmp);
                self.land(j);
                // No se asigna: queda el valor y se tira el sitio.
                for _ in 0..Self::ref_size(to) { self.op(Op::Swap); self.op(Op::Pop) }
                self.land(end);
            }
            Expr::Cond(t, a, b) => {
                let no = self.test(t);
                self.expr(a);
                let end = self.jump(Op::Jmp);
                self.land(no);
                self.expr(b);
                self.land(end);
            }
            Expr::Call(..) | Expr::Get(..) | Expr::Chain(_) => { let mut out = vec![]; self.link(e, &mut out); for j in out { self.land(j) } }
            Expr::New(f, args, at) => {
                self.expr(f);
                if self.arguments(args) { self.op_at(Op::NewArr, *at) } else { self.op_at(Op::New(args.len() as u16), *at) }
            }
            Expr::SuperGet(key, at) => { self.this(); self.super_key(key); self.op_at(Op::GetSuper, *at) }
            Expr::SuperCall(args, at) => {
                self.op(Op::HomeCtor);
                if self.arguments(args) { self.op_at(Op::SuperCallArr, *at) } else { self.op_at(Op::SuperCall(args.len() as u16), *at) }
                // El objeto ya existe: se estrena `this` y se ponen sus campos.
                self.this_raw();
                self.op_at(Op::OnlyOnce, *at);
                self.op(Op::Dup);
                self.put(k::this, *at, true);
                self.get(k::fields, 0, 0);
                let none = self.jump(Op::JmpNullPop);
                self.op(Op::Swap);
                self.op(Op::Call(0));
                self.op(Op::Pop);
                self.this();
                self.land(none);
            }
            Expr::Seq(all) => { let n = all.len() - 1; for e in &all[..n] { self.effect(e) } self.expr(&all[n]) }
            Expr::Spread(e) | Expr::Paren(e) => self.expr(e),
            Expr::Yield(e, all) => {
                match e { Some(e) => self.expr(e), None => self.op(Op::Undef) }
                let wait = self.fc().is_async;
                if *all {
                    let it = self.slot();
                    self.slot();
                    self.op(if wait { Op::GetAsyncIter(it) } else { Op::GetIter(it) });
                    self.op(Op::Undef);
                    self.op(Op::Int(0));
                    let top = self.here();
                    // [valor modo] → [modo resultado]
                    self.op(Op::YieldStar(it));
                    if wait { self.op(Op::Await) }
                    let done = self.jump(Op::StarDone);
                    self.op(Op::YieldRaw);
                    self.op(Op::Loop(top as u32));
                    self.land(done);
                    // [modo valor]: si se pedía acabar, se acaba.
                    self.op(Op::StarReturn);
                    self.fc().free -= 2;
                } else {
                    if wait { self.op(Op::Await) }
                    self.op(Op::Yield);
                }
            }
            Expr::Await(e) => { self.expr(e); self.op(Op::Await) }
            Expr::Import(e) => { self.expr(e); self.op(Op::Import) }
            Expr::HasPrivate(n, e) => { self.expr(e); self.get(*n, 0, 0); self.op(Op::HasPriv) }
            Expr::Cover(..) => self.op(Op::BadConst(k::empty)),
        }
    }
    fn super_key(&mut self, p: &'a Prop) { self.key(p) }
    fn key(&mut self, p: &'a Prop) {
        match p {
            Prop::Key(n) => { let v = match n.index() { Some(i) => N(i as f64), None => self.names.val(*n) }; let i = self.constant(v); self.op(Op::Const(i)) }
            Prop::Computed(e) => { self.expr(e); self.op(Op::ToKey) }
            Prop::Private(n) => self.get(*n, 0, 0),
        }
    }
    /// Falso si los argumentos quedan sueltos en la pila; cierto, en una lista.
    fn arguments(&mut self, args: &'a [Expr]) -> bool {
        if !args.iter().any(|a| matches!(a, Expr::Spread(_))) { for a in args { self.expr(a) } return false }
        self.op(Op::Array(0));
        for a in args { if let Expr::Spread(e) = a { self.expr(e); self.op(Op::ArrSpread) } else { self.expr(a); self.op(Op::ArrPush) } }
        true
    }
    /// Deja en la pila la función y su `this`.
    fn callee(&mut self, f: &'a Expr) { let mut out = vec![]; self.callee_in(f, &mut out); for j in out { self.land(j) } }
    fn callee_in(&mut self, f: &'a Expr, out: &mut Vec<usize>) {
        match f {
            Expr::Paren(e) if matches!(**e, Expr::Get(..)) => self.callee_in(e, out),
            // `(a?.b)()`: si se corta, queda sin función.
            Expr::Paren(e) if matches!(**e, Expr::Chain(_)) => { let Expr::Chain(e) = &**e else { return }; let mut inner = vec![]; self.callee_in(e, &mut inner); if !inner.is_empty() { let end = self.jump(Op::Jmp); for j in inner { self.land(j) } self.op(Op::Undef); self.land(end) } }
            Expr::Name(n, at) => self.get(*n, *at, 2),
            Expr::Get(o, p, opt, at) => {
                self.link(o, out);
                if *opt { out.push(self.jump(Op::JmpNull)) }
                match &**p {
                    Prop::Key(n) => self.op_at(Op::GetMethod(*n, Cell::new(0)), *at),
                    Prop::Computed(e) => { self.expr(e); self.op_at(Op::GetIdxMethod, *at) }
                    Prop::Private(n) => { self.get(*n, *at, 0); self.op_at(Op::GetPrivMethod, *at) }
                }
            }
            Expr::SuperGet(p, at) => { self.this(); self.super_key(p); self.op_at(Op::GetSuper, *at); self.this() }
            e => { self.link(e, out); self.op(Op::Undef) }
        }
    }
    /// Eslabón de una cadena: los `?.` que fallan apuntan su salto en `out`.
    fn link(&mut self, e: &'a Expr, out: &mut Vec<usize>) {
        match e {
            Expr::Chain(e) => { let mut mine = vec![]; self.link(e, &mut mine); for j in mine { self.land(j) } }
            Expr::Get(o, p, opt, at) => {
                self.link(o, out);
                if *opt { out.push(self.jump(Op::JmpNull)) }
                match &**p {
                    Prop::Key(n) => self.op_at(Op::GetProp(*n, Cell::new(0)), *at),
                    Prop::Computed(e) => { self.expr(e); self.op_at(Op::GetIdx, *at) }
                    Prop::Private(n) => { self.get(*n, *at, 0); self.op_at(Op::GetPriv, *at) }
                }
            }
            Expr::Call(f, args, opt, at) => {
                self.callee_in(f, out);
                if *opt {
                    // [f this] → si f no es nada, se corta con un solo valor.
                    self.op(Op::Swap);
                    let ok = self.jump(Op::JmpNotNullKeep);
                    self.op(Op::Swap);
                    self.op(Op::Pop);
                    out.push(self.jump(Op::JmpNull));
                    self.land(ok);
                    self.op(Op::Swap);
                }
                if self.arguments(args) {
                    if !matches!(&**f, Expr::Name(k::eval, _)) { return self.op_at(Op::CallArr, *at) }
                    let views = self.view();
                    let f = self.fc();
                    f.views.push(views);
                    let i = f.views.len() as u32 - 1;
                    return self.op_at(Op::EvalArr(i), *at);
                }
                let n = args.len() as u16;
                if matches!(&**f, Expr::Name(k::eval, _)) {
                    let views = self.view();
                    let f = self.fc();
                    f.views.push(views);
                    let i = f.views.len() as u32 - 1;
                    return self.op_at(Op::Eval(n, i), *at);
                }
                self.op_at(Op::Call(n), *at);
            }
            e => self.expr(e),
        }
    }
    fn view(&self) -> Rc<Vec<View>> { Rc::new(self.scopes.iter().filter(|s| s.heap).map(|s| View { names: if s.order.is_empty() { s.vars.iter().filter_map(|(n, v)| if let Place::Heap(i) = v.place { Some((*n, i, v.how)) } else { None }).collect() } else { s.order.clone() }, with: s.with, kind: s.kind, params: s.params }).collect()) }

    fn delete(&mut self, e: &'a Expr) {
        match e {
            Expr::Paren(e) => self.delete(e),
            Expr::Get(o, p, _, at) => {
                self.expr(o);
                match &**p { Prop::Key(n) => self.op_at(Op::DelProp(*n), *at), Prop::Computed(e) => { self.expr(e); self.op_at(Op::DelIdx, *at) } Prop::Private(_) => self.op(Op::Pop) }
                // Quien borra algo de `arguments` lo separa de los parámetros.
                if let (Expr::Name(k::arguments, _), Some((m, _))) = (&**o, self.fc().mapped.clone()) { self.op(Op::Undef); self.op(Op::SetLoc(m)) }
            }
            Expr::Chain(c) => {
                let Expr::Get(o, p, opt, _) = &**c else { self.effect(e); return self.op(Op::True) };
                let mut out = vec![];
                self.link(o, &mut out);
                if *opt { out.push(self.jump(Op::JmpNull)) }
                match &**p { Prop::Key(n) => self.op(Op::DelProp(*n)), Prop::Computed(e) => { self.expr(e); self.op(Op::DelIdx) } _ => {} }
                for j in out { self.land(j) }
            }
            Expr::Name(n, _) => {
                let (found, withs) = self.find(*n);
                let mut ends = vec![];
                for (h, _) in withs {
                    self.op(Op::GetVar(h, 0));
                    self.op(Op::HasWith(*n));
                    let no = self.jump(Op::JmpF);
                    self.op(Op::DelProp(*n));
                    ends.push(self.jump(Op::Jmp));
                    self.land(no);
                    self.op(Op::Pop);
                }
                if found.is_some() { self.op(Op::False) } else { self.op(Op::Undef); self.op(Op::DelProp(*n)) }
                for e in ends { self.land(e) }
            }
            e => { self.effect(e); self.op(Op::True) }
        }
    }
    fn ref_size(e: &Expr) -> usize { match e { Expr::Get(_, p, ..) | Expr::SuperGet(p, _) => if matches!((e, &**p), (Expr::Get(..), Prop::Key(_))) { 1 } else { 2 }, _ => 0 } }
    /// Deja el sitio (si lo hay) y su valor actual.
    fn load_ref(&mut self, e: &'a Expr) {
        match e {
            Expr::Get(o, p, _, at) => {
                self.expr(o);
                match &**p {
                    Prop::Key(n) => { self.op(Op::Dup); self.op_at(Op::GetProp(*n, Cell::new(0)), *at) }
                    Prop::Computed(e) => { self.expr(e); self.op(Op::ToKey); self.op(Op::Dup2); self.op_at(Op::GetIdx, *at) }
                    Prop::Private(n) => { self.get(*n, *at, 0); self.op(Op::Dup2); self.op_at(Op::GetPriv, *at) }
                }
            }
            Expr::SuperGet(p, at) => { self.this(); self.super_key(p); self.op(Op::Dup2); self.op_at(Op::GetSuper, *at) }
            Expr::Name(n, at) => self.get(*n, *at, 0),
            _ => self.op(Op::BadConst(k::empty)),
        }
    }
    /// Guarda en el sitio y deja el valor.
    fn save_ref(&mut self, e: &'a Expr, at: u32) {
        match e {
            Expr::Get(o, p, _, _) => match &**p { Prop::Key(n) => self.op_at(Op::SetProp(*n, Cell::new(0)), at), Prop::Computed(_) => { self.op_at(Op::SetIdx, at); self.arg_back(o) } Prop::Private(_) => self.op_at(Op::SetPriv, at) },
            Expr::SuperGet(..) => self.op_at(Op::SetSuper, at),
            Expr::Name(n, _) => { self.op(Op::Dup); self.put(*n, at, false) }
            _ => {}
        }
    }
    fn update(&mut self, inc: bool, prefix: bool, to: &'a Expr) {
        self.load_ref(to);
        let step = if inc { Op::Inc } else { Op::Dec };
        if prefix { self.op(step); return self.save_ref(to, 0) }
        // El valor de antes se aparta en una variable mientras se guarda el nuevo.
        self.op(Op::ToNumeric);
        self.op(Op::Dup);
        let t = self.slot();
        self.op(Op::SetLoc(t));
        self.op(step);
        self.save_ref(to, 0);
        self.op(Op::Pop);
        self.op(Op::GetLoc(t));
        self.fc().free -= 1;
    }

    fn default(&mut self, d: &'a Option<Expr>) {
        let Some(d) = d else { return };
        let skip = self.jump(Op::JmpNotUndef);
        self.op(Op::Pop);
        self.expr(d);
        self.land(skip);
    }
    /// Reparte lo de arriba de la pila en un patrón.
    fn store(&mut self, p: &'a Pat, init: bool) {
        match p {
            Pat::To(Expr::Name(n, at)) => self.put(*n, *at, init),
            Pat::To(Expr::Get(o, key, _, at)) => {
                self.expr(o);
                match &**key {
                    Prop::Key(n) => { self.op(Op::Swap); self.op_at(Op::SetProp(*n, Cell::new(0)), *at) }
                    Prop::Computed(e) => { self.expr(e); self.op(Op::RotL); self.op_at(Op::SetIdx, *at) }
                    Prop::Private(n) => { self.get(*n, *at, 0); self.op(Op::RotL); self.op_at(Op::SetPriv, *at) }
                }
                self.op(Op::Pop);
            }
            Pat::To(Expr::SuperGet(key, at)) => { self.this(); self.super_key(key); self.op(Op::RotL); self.op_at(Op::SetSuper, *at); self.op(Op::Pop) }
            Pat::To(_) => self.op(Op::BadConst(k::empty)),
            Pat::Array(items, rest) => {
                let it = self.slot();
                self.slot();
                self.op(Op::GetIter(it));
                for i in items {
                    self.op(Op::IterStep(it));
                    match i { Some((p, d)) => { self.default(d); self.store(p, init) } None => self.op(Op::Pop) }
                }
                match rest { Some(r) => { self.op(Op::IterRest(it)); self.store(r, init) } None => self.op(Op::IterClose(it)) }
                self.fc().free -= 2;
            }
            Pat::Object(items, rest) => {
                self.op(Op::RequireObj);
                let mut keys = vec![];
                for (key, p, d) in items {
                    self.op(Op::Dup);
                    match key {
                        Prop::Key(n) if rest.is_none() => self.op(Op::GetProp(*n, Cell::new(0))),
                        key => {
                            self.key(key);
                            if rest.is_some() { let t = self.slot(); keys.push(t); self.op(Op::Dup); self.op(Op::SetLoc(t)) }
                            self.op(Op::GetIdx);
                        }
                    }
                    self.default(d);
                    self.store(p, init);
                }
                match rest {
                    Some(r) => { let n = keys.len() as u16; for t in &keys { self.op(Op::GetLoc(*t)) } self.op(Op::ObjRest(n)); self.fc().free -= n; self.store(r, init) }
                    None => self.op(Op::Pop),
                }
            }
        }
    }

    fn member(&mut self, m: &'a Member) {
        match m {
            Member::Value(Prop::Key(n), e) => { self.expr(e); self.op(Op::Init(*n)) }
            Member::Value(p, e) => { self.key(p); self.expr(e); if Self::nameless(e) { self.op(Op::NameFn) } self.op(Op::InitIdx) }
            Member::Method(Prop::Key(n), f) => { self.closure(f); self.op(Op::Method(*n)) }
            Member::Method(p, f) => { self.key(p); self.closure(f); self.op(Op::MethodIdx) }
            Member::Get(p, f) => { self.key(p); self.closure(f); self.op(Op::Getter) }
            Member::Set(p, f) => { self.key(p); self.closure(f); self.op(Op::Setter) }
            Member::Spread(e) => { self.expr(e); self.op(Op::Spread) }
            Member::Proto(e) => { self.expr(e); self.op(Op::SetProto) }
        }
    }
    fn nameless(e: &Expr) -> bool { if let Expr::Paren(e) = e { return Self::nameless(e) } matches!(e, Expr::Fn(f) if f.name == k::empty) || matches!(e, Expr::Class(c) if c.name.is_none()) }

    fn class(&mut self, c: &'a Class) {
        self.enter(&c.scope, false);
        self.op(Op::Undef);
        self.put(k::fields, 0, true);
        // Cada `#nombre` es una clave nueva en cada evaluación de la clase.
        for d in &c.scope.decls {
            if d.how == How::Hidden && d.name != k::fields { let i = self.constant(Val::Str(self.names.str(d.name))); self.op(Op::Const(i)); self.op(Op::AddPriv); self.put(d.name, 0, true) }
        }
        if let Some(b) = &c.base { self.expr(b) }
        match &c.ctor {
            Some(f) => {
                let code = self.function(f);
                let mut code = Rc::try_unwrap(code).ok().expect("recién hecha");
                code.span = c.span;
                code.name = c.name.unwrap_or(k::empty);
                self.fc().fns.push(Rc::new(code));
            }
            None => {
                let mut code = self.empty_ctor(c);
                code.name = c.name.unwrap_or(k::empty);
                code.span = c.span;
                self.fc().fns.push(Rc::new(code));
            }
        }
        let i = self.fc().fns.len() as u32 - 1;
        self.op(Op::Closure(i));
        // [base? clase] → [clase prototipo]
        self.op(Op::Class(c.base.is_some()));
        let mut fields = vec![];
        for (fixed, item) in &c.items {
            match item {
                Item::Method(p, f) | Item::Get(p, f) | Item::Set(p, f) => {
                    let kind = match item { Item::Get(..) => 1, Item::Set(..) => 2, _ => 0 };
                    self.key(p);
                    self.closure(f);
                    if matches!(p, Prop::Private(_)) && !fixed {
                        // Los métodos privados se ponen en cada objeto.
                        let (kt, ft) = (self.keep(), self.keep());
                        self.op(Op::ClassMethod(kind | 4, false));
                        self.op(Op::SetLoc(ft));
                        self.op(Op::SetLoc(kt));
                        fields.push((kt, ft, kind + 1));
                    } else { self.op(Op::ClassMethod(kind, *fixed)) }
                }
                Item::Field(p, v) => {
                    if *fixed { continue }
                    self.key(p);
                    match v { Some(f) => self.closure(f), None => self.op(Op::Undef) }
                    let (kt, ft) = (self.keep(), self.keep());
                    self.op(Op::ClassMethod(4, false));
                    self.op(Op::SetLoc(ft));
                    self.op(Op::SetLoc(kt));
                    fields.push((kt, ft, 0));
                }
                Item::Block(_) => {}
            }
        }
        if !fields.is_empty() {
            // Primero los métodos privados, luego los campos en su orden.
            fields.sort_by_key(|f| f.2 == 0);
            self.op(Op::Array(0));
            for (kt, ft, kind) in &fields { self.op(Op::GetLoc(*kt)); self.op(Op::ArrPush); self.op(Op::GetLoc(*ft)); self.op(Op::ArrPush); self.op(Op::Int(*kind as i32)); self.op(Op::ArrPush) }
            self.op(Op::SetFields);
            self.op(Op::Dup);
            self.put(k::fields, 0, true);
            self.op(Op::Pop);
        }
        let used = fields.len() as u16 * 2;
        self.op(Op::Pop);
        if let Some(n) = c.name { if c.scope.decls.iter().any(|d| d.name == n) { self.op(Op::Dup); self.put(n, 0, true) } }
        for (fixed, item) in &c.items {
            match item {
                Item::Field(p, v) if *fixed => {
                    self.op(Op::Dup);
                    self.key(p);
                    match v { Some(f) => self.closure(f), None => self.op(Op::Undef) }
                    self.op(Op::DefField);
                }
                Item::Block(f) => { self.op(Op::Dup); self.op(Op::Undef); self.closure(f); self.op(Op::DefField) }
                _ => {}
            }
        }
        self.fc().free -= used;
        self.leave();
    }
    fn keep(&mut self) -> u16 { self.slot() }
    fn empty_ctor(&mut self, c: &'a Class) -> Code {
        self.begin(false, false, c.base.is_some());
        if c.base.is_some() {
            self.op(Op::HomeCtor);
            self.op(Op::Rest(0));
            self.op(Op::SuperCallArr);
            let t = self.slot();
            self.op(Op::Dup);
            self.op(Op::SetLoc(t));
            self.get(k::fields, 0, 0);
            let none = self.jump(Op::JmpNullPop);
            self.op(Op::Swap);
            self.op(Op::Call(0));
            self.land(none);
            self.op(Op::Pop);
            self.op(Op::Undef);
            self.op(Op::GetLoc(t));
            self.op(Op::RetCtor);
        } else { self.op(Op::RetUndef) }
        Code { strict: true, ctor: Some(c.base.is_some()), keep_args: true, ..self.finish() }
    }
}


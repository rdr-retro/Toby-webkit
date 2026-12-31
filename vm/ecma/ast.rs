//! Árbol de un programa ya leído.
use super::value::{Key, Str};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bin { Add, Sub, Mul, Div, Mod, Exp, And, Or, Xor, Shl, Shr, Ushr, Eq, Ne, Seq, Sne, Lt, Le, Gt, Ge, In, InstanceOf }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Logic { And, Or, Nullish }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Un { Neg, Plus, Not, BitNot, TypeOf, Void, Delete }

#[derive(Debug)]
pub enum Prop { Key(Key), Computed(Expr), Private(Key) }

#[derive(Debug)]
pub enum Expr {
    Num(f64), Str(Str), Big(String), Bool(bool), Null, Undef, This, NewTarget, ImportMeta,
    Regex(Str, Str),
    Template(Vec<Str>, Vec<Expr>),
    Tagged(Box<Expr>, Vec<(Option<Str>, Str)>, Vec<Expr>, u32),
    Name(Key, u32),
    Array(Vec<Option<Expr>>),
    Object(Vec<Member>),
    Fn(Rc<Func>),
    Class(Box<Class>),
    Un(Un, Box<Expr>),
    Update { inc: bool, prefix: bool, to: Box<Expr> },
    Bin(Bin, Box<Expr>, Box<Expr>, u32),
    Logic(Logic, Box<Expr>, Box<Expr>),
    Assign(Box<Pat>, Box<Expr>, u32),
    /// `a += b`, `a ??= b`.
    AssignOp(Box<Expr>, Bin, Box<Expr>, u32),
    AssignLogic(Box<Expr>, Logic, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>, bool, u32),
    New(Box<Expr>, Vec<Expr>, u32),
    /// Objeto, propiedad y si lleva `?.`.
    Get(Box<Expr>, Box<Prop>, bool, u32),
    SuperGet(Box<Prop>, u32),
    SuperCall(Vec<Expr>, u32),
    /// Hasta aquí llega el corte de un `?.` que se queda en nada.
    Chain(Box<Expr>),
    Seq(Vec<Expr>),
    Spread(Box<Expr>),
    Yield(Option<Box<Expr>>, bool),
    Await(Box<Expr>),
    Import(Box<Expr>),
    HasPrivate(Key, Box<Expr>),
    Paren(Box<Expr>),
    /// Solo para `({a = 1} = x)`: no vale como objeto.
    Cover(Key, Box<Expr>, u32),
}

#[derive(Debug)]
pub enum Member {
    Value(Prop, Expr), Get(Prop, Rc<Func>), Set(Prop, Rc<Func>), Method(Prop, Rc<Func>), Spread(Expr), Proto(Expr),
}

#[derive(Debug)]
pub enum Pat {
    To(Expr),
    Array(Vec<Option<(Pat, Option<Expr>)>>, Option<Box<Pat>>),
    Object(Vec<(Prop, Pat, Option<Expr>)>, Option<Box<Pat>>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum How { Var, Let, Const, Fn, Param, Class, Catch, Hidden }

#[derive(Debug, Clone)]
pub struct Decl { pub name: Key, pub how: How, pub caught: bool }

/// Nombres que nacen en un bloque o función. `caught`: los usa una función de
/// dentro, así que tienen que vivir fuera de la pila.
#[derive(Debug, Default)]
pub struct Scope { pub decls: Vec<Decl>, pub eval: bool, /** Tiene dentro un `eval` que puede estrenarle variables. */ pub grows: bool }

#[derive(Debug)]
pub struct Func {
    pub name: Key,
    pub params: Vec<(Pat, Option<Expr>)>,
    pub rest: Option<Pat>,
    pub body: Vec<Stmt>,
    pub scope: Scope,
    pub arrow: bool,
    pub is_async: bool,
    pub gen: bool,
    pub strict: bool,
    /// Se define con `x(){}`: no se puede usar con `new`.
    pub method: bool,
    pub ctor: Option<bool>,
    pub uses_args: bool,
    pub uses_this: bool,
    /// Función con nombre propio que se ve a sí misma.
    pub own_name: bool,
    pub span: (u32, u32),
}

#[derive(Debug)]
pub struct Class {
    pub name: Option<Key>,
    pub base: Option<Expr>,
    pub ctor: Option<Rc<Func>>,
    pub items: Vec<(bool, Item)>,
    pub scope: Scope,
    pub span: (u32, u32),
}
#[derive(Debug)]
pub enum Item { Method(Prop, Rc<Func>), Get(Prop, Rc<Func>), Set(Prop, Rc<Func>), Field(Prop, Option<Rc<Func>>), Block(Rc<Func>) }

#[derive(Debug)]
pub enum Stmt {
    Empty,
    Expr(Expr),
    Decl(How, Vec<(Pat, Option<Expr>)>),
    /// Función declarada; si está en un bloque también se ve fuera.
    Fn(Key, Rc<Func>, bool),
    Class(Key, Box<Class>),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    For { init: Option<Box<Stmt>>, test: Option<Expr>, step: Option<Expr>, body: Box<Stmt>, scope: Scope },
    ForIn { how: Option<How>, to: Pat, from: Expr, body: Box<Stmt>, scope: Scope },
    ForOf { how: Option<How>, to: Pat, from: Expr, body: Box<Stmt>, scope: Scope, wait: bool },
    While(Expr, Box<Stmt>),
    Do(Box<Stmt>, Expr),
    Break(Option<Key>),
    Continue(Option<Key>),
    Throw(Expr, u32),
    Try(Box<Stmt>, Option<(Option<Pat>, Box<Stmt>, Scope)>, Option<Box<Stmt>>),
    Switch(Expr, Vec<(Option<Expr>, Vec<Stmt>)>, Scope),
    Label(Key, Box<Stmt>),
    Block(Vec<Stmt>, Scope),
    With(Expr, Box<Stmt>, Scope),
}

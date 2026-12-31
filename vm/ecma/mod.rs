//! Núcleo de JavaScript de Toby nav, escrito desde cero.
#![allow(clippy::too_many_arguments, clippy::type_complexity)]
pub mod ast;
pub mod big;
pub mod canvas;
pub mod compile;
pub mod crypt;
pub mod pack;
pub mod lex;
pub mod lib;
pub mod loader;
pub mod object;
pub mod parse;
pub mod pass;
pub mod regex;
pub mod value;
pub mod vm;
pub mod dom;
pub mod net;
pub mod page;

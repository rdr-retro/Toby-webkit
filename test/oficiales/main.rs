#![allow(dead_code,warnings)]
#[path="."]
mod ecma {
#[path="../../vm/ecma/ast.rs"] pub mod ast;
#[path="../../vm/ecma/big.rs"] pub mod big;
#[path="../../vm/ecma/compile.rs"] pub mod compile;
#[path="../../vm/ecma/lex.rs"] pub mod lex;
#[path="../../vm/ecma/lib.rs"] pub mod lib;
#[path="../../vm/ecma/object.rs"] pub mod object;
#[path="../../vm/ecma/parse.rs"] pub mod parse;
#[path="../../vm/ecma/regex.rs"] pub mod regex;
#[path="../../vm/ecma/value.rs"] pub mod value;
#[path="../../vm/ecma/vm.rs"] pub mod vm;
pub mod page { pub fn watching()->bool{false} pub fn diary(_:&str,_:&str){} pub fn diary_file(_:&str,_:bool){} }
}
use ecma::{value::*,vm::*,object::*,value::Val::*};
use std::io::{BufRead,Write};
use std::time::*;
thread_local!{ static OUT: std::cell::RefCell<String> = Default::default(); }
fn host(vm:&mut Vm)->Val {
  let g=vm.realms[vm.realm as usize].global;
  vm.method(g,"print",1,|vm,c|{let v=c.a(vm,0);let t=vm.text(&v)?;OUT.with(|o|{let mut o=o.borrow_mut();o.push_str(&t);o.push('\n')});Ok(Undef)});
  let h=vm.object();
  vm.put(h,"global",Obj(g));
  vm.method(h,"gc",0,|_,_|Ok(Undef));
  vm.method(h,"evalScript",1,|vm,c|{let v=c.a(vm,0);let t=vm.text(&v)?;vm.eval_script(&t,"s")});
  vm.method(h,"createRealm",0,|vm,_|{let old=vm.realm;let r=ecma::lib::realm(vm);vm.realm=r;let h=host(vm);vm.realm=old;Ok(h)});
  vm.method(g,"$TX",0,|_,_|Ok(Undef));
  vm.put(g,"$262",Obj(h));
  Obj(h)
}
fn vm_key(vm:&mut Vm,s:&str)->Key{vm.names.of(s)}
fn desc(vm:&mut Vm,e:Err)->(String,String){ match e { Err::Throw(v)=>{ let n=match &v{Obj(_)=>{let c=vm.prop(&v,"constructor").unwrap_or(Undef);vm.prop(&c,"name").ok().and_then(|n|vm.text(&n).ok()).unwrap_or_default()} _=>String::new()}; let t=vm.text(&v).unwrap_or_default(); (n,t)} Err::Stop(s)=>("STOP".into(),s.to_string()), #[allow(unreachable_patterns)] _=>("?".into(),"?".into()) } }
fn field<'a>(m:&'a str,k:&str)->Vec<&'a str>{ let Some(i)=m.find(&format!("\n{k}:")) else {return vec![]}; let r=&m[i+k.len()+2..]; let l=r.lines().next().unwrap_or("").trim(); if l.starts_with('['){let e=r.find(']').unwrap_or(0);let s=r.find('[').unwrap()+1;return r[s..e].split(',').map(|x|x.trim()).filter(|x|!x.is_empty()).collect()} if !l.is_empty(){return vec![l]} r.lines().skip(1).take_while(|l|l.trim().starts_with("- ")).map(|l|l.trim()[2..].trim()).collect() }
fn one(root:&str,path:&str,strict:bool,inc:&mut std::collections::HashMap<String,String>)->Result<(),String>{
  let src=std::fs::read_to_string(path).map_err(|e|e.to_string())?;
  let a=src.find("/*---").unwrap_or(0);let b=src.find("---*/").unwrap_or(0);let m=&src[a..b].replace('\r',"\n");
  let flags=field(m,"flags");
  let mut vm=Vm::new(); host(&mut vm); vm.until=Instant::now()+Duration::from_secs(8); if let Some(n)=std::env::var("TORTURA").ok().and_then(|n|n.parse().ok()){vm.heap.least=n;vm.heap.limit=n}
  OUT.with(|o|o.borrow_mut().clear());
  let isasync=flags.contains(&"async");
  let raw=flags.contains(&"raw");
  if !raw { let mut l=vec!["assert.js","sta.js"]; if isasync{l.push("doneprintHandle.js")} l.extend(field(m,"includes"));
    for f in l { let t=inc.entry(f.into()).or_insert_with(||std::fs::read_to_string(format!("{root}/harness/{f}")).unwrap_or_default()).clone(); if let Err(e)=vm.eval_script(&t,f){let d=desc(&mut vm,e);return Err(format!("ARNES {f}: {}",d.1))} } }
  let neg=m.find("\nnegative:").map(|i|{let r=&m[i..];let g=|k:&str|r.find(k).map(|j|r[j+k.len()..].lines().next().unwrap().trim().to_string()).unwrap_or_default();(g("phase:"),g("type:"))});
  let text=if strict{format!("\"use strict\";\n{src}")}else{src.clone()};
  let r=vm.eval_script(&text,"t");
  let r=match r{Ok(_)=>{ loop{ if Instant::now()>vm.until{break Err(Err::Stop("time"))} match vm.job(){Ok(true)=>{},Ok(false)=>break Ok(()),Err(e)=>break Err(e)} } } Err(e)=>Err(e)};
  match (neg,r){
    (Some((p,t)),Ok(_))=>Err(format!("NEG {p} {t}: no falla")),
    (Some((_,t)),Err(e))=>{let d=desc(&mut vm,e);if d.0==t{Ok(())}else{Err(format!("NEG queria {t}, da {}: {}",d.0,d.1))}}
    (None,Err(e))=>{let d=desc(&mut vm,e);Err(d.1)}
    (None,Ok(_))=>if isasync{let o=OUT.with(|o|o.borrow().clone());if o.contains("Test262:AsyncTestComplete"){Ok(())}else{Err(format!("ASYNC {}",if o.is_empty(){"sin acabar".into()}else{o}))}}else{Ok(())}
  }
}
fn main(){ std::panic::set_hook(Box::new(|_|{}));
 let root=std::env::args().nth(1).unwrap();
 std::thread::Builder::new().stack_size(512<<20).spawn(move||{
  let mut inc=Default::default();
  for l in std::io::stdin().lock().lines(){let l=l.unwrap();let (s,p)=l.split_once(' ').unwrap();
   println!("> {l}");
   let r=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||one(&root,p,s=="s",&mut inc))).unwrap_or_else(|e|Err(format!("PANICO {}",e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s|s.to_string())).unwrap_or_default())));
   println!("{}",match r{Ok(())=>"ok".to_string(),Err(e)=>format!("no {}",e.replace('\n'," ").chars().take(200).collect::<String>())});
  }}).unwrap().join().unwrap();}

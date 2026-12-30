//! Trae los módulos de una página con todo lo que piden, varios a la vez.
use super::compile::Mode;

use super::page::{fetch, helper, page, Url};
use super::parse::{module, Module};
use super::value::*;
use super::vm::{Res, Vm};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

/// Lo que ya se sabe de los módulos de un documento.
#[derive(Default, Clone)]
pub struct Known {
    /// Los que ya están, y si se pudieron leer.
    done: Arc<HashMap<String, bool>>,
    /// Desde dónde vale, nombre y dirección.
    maps: Arc<Vec<(String, String, String)>>,
}
impl Known {
    pub fn has(&self, u: &str) -> bool { self.done.contains_key(u) }
    pub fn fine(&self, u: &str) -> bool { self.done.get(u) == Some(&true) }
    /// Dirección de lo que se pide desde `base`; un nombre suelto necesita mapa.
    pub fn resolve(&self, spec: &str, base: &str) -> Option<String> {
        let near = ["/", "./", "../"].iter().any(|p| spec.starts_with(p));
        let full = Url::parse(spec, if near { Some(base) } else { None }).map(|u| u.text());
        let name = full.as_deref().unwrap_or(spec);
        // Gana el ámbito más concreto y, dentro de él, el nombre más largo.
        let hit = self.maps.iter().filter(|(scope, key, _)| (scope.is_empty() || base == scope || scope.ends_with('/') && base.starts_with(scope.as_str())) && (key == name || key.ends_with('/') && name.starts_with(key.as_str())))
            .max_by_key(|(scope, key, _)| (scope.len(), key.len()));
        match hit { Some((_, key, to)) => Url::parse(&format!("{to}{}", &name[key.len()..]), Some(base)).map(|u| u.text()), None => full }
    }
}

/// Un módulo leído: su nombre, su dirección base, y a dónde lleva cada cosa que
/// pide, o por qué no se ha podido.
pub struct Found { key: String, base: String, got: Result<(Module, Vec<String>), String> }

const MOST: usize = 1500;
const MOST_BYTES: usize = 80 << 20;

struct Work { queue: VecDeque<(String, String, Option<String>, bool)>, seen: HashSet<String>, busy: usize, bytes: usize, out: Vec<Found> }

/// Cada petición es nombre, dirección base y, si no hay que bajarlo, su texto.
pub fn crawl(asks: Vec<(String, String, Option<String>)>, known: &Known) -> Vec<Found> {
    let mut w = Work { queue: VecDeque::new(), seen: HashSet::new(), busy: 0, bytes: 0, out: vec![] };
    for (key, base, text) in asks { if !known.has(&key) && w.seen.insert(key.clone()) { let base = if text.is_some() { base } else { key.clone() }; w.queue.push_back((key, base, text, false)) } }
    if w.queue.is_empty() { return vec![] }
    let (state, bell) = (Mutex::new(w), Condvar::new());
    let work = || loop {
        let (key, base, text, json) = {
            let Ok(mut w) = state.lock() else { return };
            loop {
                if let Some(j) = w.queue.pop_front() { w.busy += 1; break j }
                if w.busy == 0 { bell.notify_all(); return }
                w = match bell.wait(w) { Ok(w) => w, Err(_) => return };
            }
        };
        let got = std::panic::catch_unwind(|| text.or_else(|| fetch(&key)).ok_or(format!("Failed to fetch module: {key}")).and_then(|t| {
            let t = if json { format!("export default {t}\n") } else { t };
            let mut names = Names::new();
            module(&t, &mut names).map(|m| (m, t.len())).map_err(|(at, what)| format!("\u{1}{what} ({key}:{})", 1 + t.as_bytes()[..(at as usize).min(t.len())].iter().filter(|b| **b == b'\n').count()))
        })).unwrap_or(Err(format!("Failed to read module: {key}")));
        // Lo que pide este módulo sale en una sola tanda.
        if let Ok((m, _)) = &got { let next: Vec<String> = m.deps.iter().filter_map(|d| known.resolve(&d.0, &base)).filter(|u| !known.has(u)).collect(); if next.len() > 1 { crate::android::warm(&next) } }
        let Ok(mut w) = state.lock() else { return };
        let got = got.map(|(m, n)| {
            w.bytes += n;
            let deps: Vec<String> = m.deps.iter().map(|(spec, json)| {
                let Some(u) = known.resolve(spec, &base) else { return format!("\u{1}{spec}") };
                if !known.has(&u) && !w.seen.contains(&u) && w.seen.len() < MOST && w.bytes < MOST_BYTES { w.seen.insert(u.clone()); w.queue.push_back((u.clone(), u.clone(), None, *json)) }
                u
            }).collect();
            (m, deps)
        });
        w.out.push(Found { key, base, got });
        w.busy -= 1;
        bell.notify_all();
    };
    std::thread::scope(|s| for _ in 0..8 { let _ = std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(s, work); });
    state.into_inner().map(|w| w.out).unwrap_or_default()
}

/// Compila lo traído y lo apunta en `dom.js`, que es quien lo ejecuta.
pub fn define(vm: &mut Vm, found: Vec<Found>) {
    let r = vm.realm;
    for Found { key, base, got } in found {
        let deep = vm.held.len();
        vm.nest += 1;
        let made: Res<bool> = (|| {
            let bad = |vm: &mut Vm, x: Val| -> Res<bool> { let f = helper(vm, r, "fault")?; vm.call(&f, &Undef, &[js(&key), x])?; Ok(false) };
            let (m, deps) = match got { Ok(x) => x, Err(e) => { let x = match e.strip_prefix('\u{1}') { Some(e) => vm.error(super::vm::p::SyntaxError, e), None => vm.error(super::vm::p::TypeError, &e) }; return bad(vm, x) } };
            let f = match vm.load(&m.code, &base, Mode::Module).and_then(|c| vm.run_code(c, None, None)) { Ok(f) => f, Err(super::object::Err::Throw(x)) => return bad(vm, x), Err(e) => return Err(e) };
            vm.held.push(f.clone());
            // Un nombre que no lleva a ningún sitio falla al ejecutarlo.
            let deps = deps.iter().map(|d| js(d)).collect();
            let deps = vm.array(deps);
            vm.held.push(deps.clone());
            let list = |vm: &mut Vm, l: &[(usize, String, String)]| { let l = l.iter().map(|(i, a, b)| { let x = vm.array(vec![Num(*i as f64), js(a), js(b)]); vm.held.push(x.clone()); x }).collect(); let l = vm.array(l); vm.held.push(l.clone()); l };
            let (imports, again) = (list(vm, &m.imports), list(vm, &m.again));
            let names = m.exports.iter().map(|n| js(n)).collect();
            let names = vm.array(names);
            let d = helper(vm, r, "define")?;
            vm.call(&d, &Undef, &[js(&key), js(&base), f, Bool(m.waits), deps, imports, again, names])?;
            Ok(true)
        })();
        vm.nest -= 1;
        vm.held.truncate(deep);
        let fine = made.unwrap_or(false);
        super::page::diary_file(&key, fine);
        Arc::make_mut(&mut page(vm).modules.entry(r).or_default().done).insert(key, fine);
    }
}

/// Apunta un mapa de importación.
pub fn map(vm: &mut Vm, text: &str, base: &str) -> Res<()> {
    let f = helper(vm, vm.realm, "mapOf")?;
    let l = vm.call(&f, &Undef, &[js(text)])?;
    let mut new = vec![];
    for x in vm.list(&l)? {
        let mut t = vec![];
        for i in 0..3 { let v = vm.at(&x, i)?; t.push(vm.text(&v)?) }
        let [scope, key, to] = <[String; 3]>::try_from(t).unwrap_or_default();
        // Las claves que son direcciones se comparan enteras.
        let near = ["/", "./", "../"].iter().any(|p| key.starts_with(p));
        let key = if near { Url::parse(&key, Some(base)).map_or(key, |u| u.text()) } else { key };
        if let Some(u) = Url::parse(&to, Some(base)) { new.push((scope, key, u.text())) }
    }
    let r = vm.realm;
    Arc::make_mut(&mut page(vm).modules.entry(r).or_default().maps).extend(new);
    Ok(())
}

#[cfg(test)]
mod tests {
    /// Los módulos llegan como `data:` para no salir a la red.
    #[test]
    fn modules_share_live_values() {
        let data = |s: &str| format!("data:text/javascript,{}", s.bytes().map(|b| format!("%{b:02X}")).collect::<String>());
        let count = data("export let n=1;export function up(){n++;return this===undefined}export default class{static k='c'}export{n as 'otro nombre'}");
        let again = data("export*from'cuenta';export*as todo from'cuenta';export{default as K}from'cuenta';export const{a,b:[c]}={a:1,b:[2]};export default function(){return 'f'}");
        let late = data("await null;export const t=await Promise.resolve('tarde')");
        let bad = data("export default 1;throw new Error('roto')");
        let html = format!("<!doctype html><title>x</title><script type=importmap>{{\"imports\":{{\"cuenta\":\"{count}\",\"otra\":\"{again}\",\"tarde\":\"{late}\",\"mala\":\"{bad}\"}}}}</script><body><p id=p></p>\
            <script type=module>import K,{{n,up as sube}}from'cuenta';import f,*as o from\"otra\";import{{t}}from'tarde'\nvar r=[n,sube(),n,o.n,K.k,o.K===K,f(),o.a+o.c,o.todo.n,o.todo['otro nombre'],t,typeof this,Object.keys(o).join('')];\
            try{{n=5}}catch(e){{r.push(e.name)}}r.push(import.meta.url);\
            const m=await import('otra');r.push(m===o);await import('mala').catch(e=>r.push(e.message));await import('nada').catch(e=>r.push(e.name));document.getElementById('p').textContent=r.join()</script>\
            <script type=module>import'mala';document.title='no'</script><script>import('cuenta').then(m=>document.title=m.default.k)</script>");
        let page = crate::web::render_with_scripts(&html, "https://e.org/a", 1., true);
        assert_eq!(page.text.trim(), "1,true,2,2,c,true,f,3,2,2,tarde,undefined,Kacdefaultnotro nombretodoup,TypeError,https://e.org/a,true,roto,TypeError", "{:#?}", page.script_log);
        assert_eq!(page.title, "c", "{:#?}", page.script_log);
    }
}

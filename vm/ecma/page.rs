//! Une el núcleo de JavaScript con una página: sus scripts, temporizadores,
//! red, cookies y marcos, y la mantiene viva mientras está abierta.
use super::compile::Mode;
use super::dom::{self, data, dom, node, wrap, Data, Dom, DOCUMENT, ELEMENT, N};
use super::{loader, net};
use super::object::*;
use super::value::*;
use super::vm::{Res, Vm};
use crate::android::{NetAsk, NetReply};
use crate::web::{Node as Tree, ScriptEffects};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// Lo que hace la persona. Los elementos van por su nombre interno.
#[derive(Debug, Clone)]
pub enum Act {
    /// Clic en un sitio; con `form`, después se envía ese formulario.
    /// `held`: antes se mandó `Down` para la misma pulsación.
    Click { target: String, at: (f32, f32), form: Option<String>, held: bool },
    /// Se aprieta el botón, o se suelta en otro sitio.
    Down { target: String, at: (f32, f32) },
    Up { target: String, at: (f32, f32) },
    /// Intro en un campo: pulsa el botón del formulario y lo envía.
    Enter { target: String, button: Option<String>, form: Option<String> },
    Type { target: String, key: String, value: String },
    Choose { target: String, at: usize },
    Key { target: Option<String>, key: String },
    Hover { target: String, at: (f32, f32), down: bool },
    Focus(String),
    Blur,
    /// La página tiene otro ancho y alto.
    Resize((f32, f32)),
    Scroll(f32),
    /// Atrás o adelante dentro de la misma página.
    Travel(i32),
    /// Dónde ha quedado cada elemento: izquierda, arriba, ancho y alto.
    /// La ventana ha colocado la página. Lo que se ha desplazado por dentro.
    Layout(Vec<(String, f32)>),
    /// Guarda en un fichero el esqueleto de la página: ver `Dom::bones`.
    Bones(std::path::PathBuf),
    /// Habla otra ventana.
    Window(Word),
    /// Dónde está ahora una ventana que se abrió desde aquí, o nada si se ha cerrado.
    Other(Spot, Spot, Option<String>),
    /// Imágenes que ya han llegado, con su medida.
    Images(Vec<(String, u32, u32)>),
}

pub enum Msg {
    Act(u64, Act),
    Net(u32, Result<NetReply, String>),
    /// Script añadido por otro script, ya descargado.
    Script(N, u16, String, Option<String>),
    /// Contenido de un marco del mismo sitio.
    Frame(N, u16, String, Option<String>),
    Image(N, u32, u32),
    /// Módulos que faltaban, y quién los espera: un `<script>` o un `import()`.
    Modules(u16, Option<N>, u32, String, Vec<loader::Found>),
    Worker(u16, u64, String, Option<String>),
    /// Una hoja de estilo u otra cosa pedida con `<link>`, y si ha llegado.
    Link(N, u16, bool),
    Close,
}

/// Algo que la página pide a la ventana.
#[derive(Debug, Clone)]
pub enum Wish { /** Algo para otra ventana. */ Window(Word), /** Una pregunta que espera respuesta. */ Ask(Question), ScrollTo(f32), Reveal(String), Focus(Option<String>), Copy(String), Back(i32), /** La dirección ha cambiado sin cargar otra página. */ Moved(String, Step) }
/// Qué hace eso en el historial: un paso nuevo, el mismo, o ir a otro.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step { New, Same, Go(i32) }

/// Un sitio donde hay una página: su ventana y el documento de dentro, que solo
/// no es el 0 si es un marco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Spot { pub window: u64, pub realm: u16 }
impl Spot {
    fn number(self) -> f64 { (self.window * 65536 + self.realm as u64) as f64 }
    fn from(n: f64) -> Spot { let n = n as u64; Spot { window: n / 65536, realm: (n % 65536) as u16 } }
}
pub fn new_window() -> u64 { static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1); NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
/// Qué ventana es esta, quién la abrió y cómo se llama.
#[derive(Debug, Clone, Default)]
pub struct Seat { pub window: u64, pub opener: Option<(Spot, String)>, pub name: String, /** Página de la que se viene. */ pub from: String }
/// Lo que una ventana pide de otra. De una a otra solo pasan copias, y quien
/// recibe sabe de qué sitio vienen.
#[derive(Debug, Clone)]
pub enum Word {
    Open { to: u64, url: String, name: String, /** La nueva sabe quién la abrió. */ from: Option<Spot>, base: String },
    Say { to: Spot, from: Spot, origin: String, aim: String, text: String },
    /// Llama a una función de la otra; solo entre páginas del mismo sitio.
    Call { to: Spot, from: Spot, origin: String, name: String, text: String },
    Go { to: Spot, url: String, base: String },
    Close { to: u64, by: u64 },
}
/// `alert`, `confirm` y `prompt`: la página espera a que se conteste.
#[derive(Debug, Clone)]
pub struct Question { pub kind: String, pub text: String, pub start: String, pub reply: Sender<Option<String>> }

/// Lo que cambia en la página.
pub struct Update {
    pub page: Option<crate::web::Page>,
    pub effects: ScriptEffects,
    /// Falso en una página que no va a cambiar más.
    pub live: bool,
    /// Último suceso atendido, y si la página deja hacer lo de siempre.
    pub seq: u64,
    pub allowed: Option<bool>,
    pub wishes: Vec<Wish>,
}

/// Documento de un `<iframe>`, para dibujarlo dentro de su caja.
pub struct FrameView { pub handle: String, pub state: u64, pub tree: Tree, pub base: String, pub size: (f32, f32), pub quirks: bool, pub still: bool }

pub type Show = Box<dyn FnMut(&dyn Fn() -> Tree, u64, &str, (usize, usize), Vec<String>, Option<(f32, f32)>, Vec<FrameView>) -> crate::web::Page + Send>;

pub struct Live { pub seat: Seat, pub inbox: Receiver<Msg>, pub post: Sender<Msg>, pub updates: Sender<Update>, pub show: Show }

struct Timer { id: u32, at: f64, seq: u64, f: Val, args: Vec<Val>, every: Option<f64>, realm: u16, depth: u8 }

/// Un documento con su mundo de JavaScript: la página, o un marco de su sitio.
#[derive(Default)]
struct World {
    doc: N, url: String, phase: &'static str, current: Option<N>,
    /// El `<iframe>` que lo tiene, si no es la página.
    host: Option<N>,
    /// De qué sitio es. Uno opaco lleva un nombre único: solo es igual a lo que
    /// él mismo escribe en sus marcos.
    origin: String, opaque: bool,
    /// Un marco con `sandbox` puede no dejar que haya scripts.
    mute: bool,
    /// Solo para la representación sin red. En vivo manda la sesión compartida.
    cookies: String,
    size: (f32, f32), quirks: bool,
    /// Su marco ya muestra otra cosa.
    dead: bool,
    /// Una interacción puede abrir una ventana durante unos segundos. Una vez
    /// consumida, el documento sigue sabiendo que hubo interacción.
    activated: bool,
    touched: Option<Instant>,
    /// Es un `Worker`: quién lo ha creado.
    owner: Option<u16>,
    /// Dónde está cada cosa, desde el principio del documento, y para qué
    /// versión suya y qué medida vale.
    rects: HashMap<N, [f32; 4]>, laid: (u64, (f32, f32)),
    /// La medida que ya saben sus scripts.
    told: (f32, f32),
}
/// La ventana de la página, donde las de los marcos van por su `<iframe>`.
const TOP: N = N::MAX;
const MOST_WORLDS: usize = 60;
fn crowded(vm: &mut Vm) -> bool { page(vm).worlds.iter().filter(|w| !w.dead).count() >= MOST_WORLDS || page(vm).worlds.len() >= MOST_WORLDS * 20 }

#[derive(Default)]
pub struct Page {
    worlds: Vec<World>,
    timers: Vec<Timer>,
    next: u32,
    seq: u64,
    start: Option<Instant>,
    /// Lo que se han adelantado los temporizadores al cargar.
    skip: f64,
    depth: u8,
    pub effects: ScriptEffects,
    cookie_writes: u8,
    pub segments: Vec<(String, Vec<u8>)>,
    pub log: Vec<String>,
    pub wishes: Vec<Wish>,
    live: bool,
    post: Option<Sender<Msg>>,
    asks: VecDeque<(u32, NetAsk, u8, &'static str)>,
    calls: HashMap<u32, (Val, u16)>,
    flying: usize,
    view: (f32, f32),
    /// Lo que se ha tardado en colocar cosas en este suceso.
    laying: Duration,
    dims: HashMap<String, (u32, u32)>,
    scrolls: HashMap<N, f32>,
    size: (usize, usize),
    frames: HashMap<N, u16>,
    tasks: VecDeque<Task>,
    next_port: u64,
    /// Los dos mundos que tienen los extremos de un puerto.
    ports: HashMap<u64, (u16, u16)>,
    /// Se está atendiendo a algo que ha hecho la persona.
    gesture: bool,
    seat: Seat,
    updates: Option<Sender<Update>>,
    shared: HashMap<String, Val>,
    /// Documento donde está el ratón.
    under: u16,
    /// Lo que tiene el ratón encima y lo que se está apretando.
    over: Option<N>,
    press: Option<N>,
    pub modules: HashMap<u16, loader::Known>,
    /// Estilos ya calculados, mientras la página no cambie.
    looks: (u64, HashMap<(N, usize), Option<Rc<crate::web::Look>>>),
    /// Scripts con `async = false`: se ejecutan en el orden en que se ponen,
    /// lleguen cuando lleguen. Con su texto, cuando ya está.
    ordered: HashSet<N>,
    line: Vec<(N, u16, Option<(String, Option<String>)>)>,
    /// Scripts bajados antes de que les toque.
    early: HashMap<String, Option<String>>,
    failed: bool,
    /// Han acabado mundos desde la última limpieza a fondo.
    ended: bool,
    resting: Vec<u16>,
}
enum Task { Frame(N, u16), Link(N, u16), Go(N, String, Option<(String, Vec<u8>)>), Src(N, u16), Image(N, u16), Load(u16, String, u32), Worker(u16, u64, String, Option<String>) }

const HORIZON: f64 = 1500.0;
const MOST_FLYING: usize = 8;
const STEPS: u64 = 60_000_000;

pub fn page(vm: &mut Vm) -> &mut Page { data(vm).more.downcast_mut().expect("página") }
fn world(vm: &mut Vm) -> &mut World { let r = vm.realm as usize; &mut page(vm).worlds[r] }
pub fn helper(vm: &mut Vm, realm: u16, name: &str) -> Res { let h = vm.realms[realm as usize].helpers.clone(); vm.prop(&h, name) }
fn with<T>(vm: &mut Vm, realm: u16, f: impl FnOnce(&mut Vm) -> T) -> T { let old = std::mem::replace(&mut vm.realm, realm); let r = f(vm); vm.realm = old; r }

fn clock(vm: &mut Vm) -> f64 { let p = page(vm); p.start.map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0) + p.skip }
/// Lo maneja un programa y no una persona: `navigator.webdriver`.
static DRIVEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn driven(on: bool) { DRIVEN.store(on, std::sync::atomic::Ordering::Relaxed) }
/// `TOBY_ACCESO=1`: qué ocurre al iniciar sesión, sin nada de lo que se escribe.
/// No apunta teclas, campos, cuerpos de peticiones ni cookies, y de las
/// direcciones quita todo lo que pueda ser una clave.
pub fn watching() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var_os("TOBY_ACCESO").is_some()) }
pub fn diary(kind: &str, text: &str) { if watching() { eprintln!("[{kind}] {}", discreet(text)) } }
fn discreet(text: &str) -> String {
    let word = |w: &str| {
        let w = w.split(['?', '#', ';']).next().unwrap_or("");
        if w.contains('@') || w.contains("%40") { return "‹oculto›".to_owned() }
        w.split_inclusive(['/', '=', ':', ',', '"', '\'', '(', ')']).map(|p| {
            let n = p.chars().filter(|c| c.is_ascii_digit()).count();
            // Un nombre de sitio puede ser largo; lo demás, si lo es, no se enseña.
            let site = p.contains('.') && !p.contains('=') && n < 5;
            if p.chars().count() > 24 && !site || n > 4 { format!("…{}", p.chars().last().filter(|c| "/=:,\"'()".contains(*c)).map_or(String::new(), String::from)) } else { p.to_owned() }
        }).collect()
    };
    text.lines().next().unwrap_or("").split(' ').map(word).collect::<Vec<String>>().join(" ").chars().take(260).collect()
}
/// Un trozo de programa que ha pedido la página: solo el nombre del fichero.
pub fn diary_file(url: &str, fine: bool) {
    let name = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
    if watching() && name.ends_with(".js") { eprintln!("[guion]{} {}", if fine { "" } else { " FALLA" }, name.chars().take(120).collect::<String>()) }
}
fn note(vm: &mut Vm, line: String) { let p = page(vm); if p.log.len() < 500 { p.log.push(line.chars().take(6000).collect()) } }

// --- Lo que dom.js espera de aquí -----------------------------------------

pub(super) fn bytes_val(vm: &mut Vm, b: Vec<u8>) -> Val {
    let n = b.len();
    let bp = vm.proto(super::vm::p::Buffer);
    let buf = vm.alloc(Some(bp), Class::Buffer(Rc::new(std::cell::RefCell::new(b))));
    let up = vm.proto(super::vm::p::Typed0 + 1);
    Obj(vm.alloc(Some(up), Class::Typed(buf, Kind::U8, 0, Some(n))))
}
pub(super) fn bytes_of(vm: &mut Vm, v: &Val) -> Vec<u8> {
    let Obj(i) = v else { return vec![] };
    if let Class::Typed(b, k, off, _) = vm.r(*i).class { let n = vm.typed_len(*i) * k.size(); return vm.buffer(b).map(|b| b.borrow()[off..off + n].to_vec()).unwrap_or_default() }
    vm.buffer(*i).map(|b| b.borrow().clone()).unwrap_or_default()
}
fn need(vm: &mut Vm, c: &Cx, i: usize) -> Res<N> { let v = c.a(vm, i); match node(vm, &v) { Some(n) => Ok(n), None => vm.type_error("parameter is not of type 'Node'.") } }

fn host(vm: &mut Vm, h: Id) {
    macro_rules! on { ($n:literal, $l:literal, $f:expr) => { vm.method(h, $n, $l, $f); } }
    on!("now", 0, |vm, _| { let t = clock(vm); Ok(Num((t * 10.0).round() / 10.0)) });
    on!("origin0", 0, |_, _| Ok(Num(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0))));
    on!("log", 2, |vm, c| { let (a, b) = (vm.text(&c.a(vm, 0))?, vm.text(&c.a(vm, 1))?); note(vm, format!("{a}: {b}")); if a == "error" { page(vm).failed = true } Ok(Undef) });
    on!("document", 0, |vm, _| { let d = world(vm).doc; Ok(wrap(vm, d)) });
    on!("viewOf", 1, |vm, c| { let n = need(vm, c, 0)?; let r = page(vm).worlds.iter().position(|w| w.doc == n); let r = r.filter(|r| same(vm, *r as u16)); Ok(r.map_or(Null, |r| Obj(vm.realms[r].global))) });
    on!("url", 1, |vm, c| { let n = need(vm, c, 0)?; let u = page(vm).worlds.iter().find(|w| w.doc == n).map(|w| w.url.clone()); Ok(js(&u.unwrap_or("about:blank".into()))) });
    on!("setUrl", 2, |vm, c| { let u = vm.text(&c.a(vm, 0))?; world(vm).url = u.clone(); if vm.realm == 0 && c.n > 1 { let how = c.a(vm, 1); let step = match &how { Num(n) => Step::Go(*n as i32), v => if vm.text(v)? == "nueva" { Step::New } else { Step::Same } }; page(vm).wishes.push(Wish::Moved(u, step)) } Ok(Undef) });
    on!("origin", 0, |vm, _| { let w = world(vm); Ok(js(if w.opaque { "null" } else { &w.origin })) });
    on!("secure", 0, |vm, _| { let r = vm.realm; Ok(Bool(secure(vm, r))) });
    on!("phase", 0, |vm, _| Ok(js(world(vm).phase)));
    on!("quirks", 0, |vm, _| Ok(Bool(world(vm).quirks)));
    on!("referrer", 0, |vm, _| { let r = if vm.realm == 0 { let u = world(vm).url.clone(); let from = page(vm).seat.from.clone(); crate::android::referer(&from, &u).unwrap_or_default() } else { String::new() }; Ok(js(&r)) });
    // Quién abrió esta ventana y cómo se llama.
    on!("seat", 0, |vm, _| { let s = if vm.realm == 0 { page(vm).seat.clone() } else { Seat::default() }; let a = s.opener.as_ref().map_or(Num(0.0), |o| Num(o.0.number())); let u = js(s.opener.as_ref().map_or("", |o| &o.1)); Ok(vm.array(vec![a, u, js(&s.name)])) });
    on!("activated", 0, |vm, _| Ok(Bool(world(vm).activated)));
    on!("active", 0, |vm, _| Ok(Bool(active(world(vm)))));
    on!("popup", 3, |vm, c| {
        let (url, name) = (vm.text(&c.a(vm, 0))?, vm.text(&c.a(vm, 1))?);
        let linked = c.a(vm, 2).truth();
        let from = Spot { window: page(vm).seat.window, realm: vm.realm };
        // Una ventana por cada cosa que hace la persona, y ninguna sin eso.
        let fine = page(vm).live && from.window != 0 && active(world(vm));
        if !fine { note(vm, format!("ventana sin abrir: nadie ha pulsado nada ({})", url.chars().take(100).collect::<String>())); return Ok(Num(0.0)) }
        for w in &mut page(vm).worlds { w.touched = None }
        let to = new_window();
        let base = world(vm).url.clone();
        page(vm).wishes.push(Wish::Window(Word::Open { to, url, name, from: linked.then_some(from), base }));
        Ok(Num(Spot { window: to, realm: 0 }.number()))
    });
    on!("winDo", 5, |vm, c| {
        let to = Spot::from(vm.to_num(&c.a(vm, 0))?);
        let (what, a, b) = (vm.text(&c.a(vm, 1))?, vm.text(&c.a(vm, 2))?, vm.text(&c.a(vm, 3))?);
        let from = Spot { window: page(vm).seat.window, realm: vm.realm };
        let w = world(vm);
        let (origin, base) = (if w.opaque { "null".to_owned() } else { w.origin.clone() }, w.url.clone());
        if a.len() > 4 << 20 || page(vm).wishes.len() > 1000 { return Ok(Undef) }
        let word = match what.as_str() {
            "say" => { let aim = if b == "/" { origin.clone() } else if b == "*" { b } else { net::origin(&b).unwrap_or_default() }; Word::Say { to, from, origin, aim, text: a } }
            "call" => Word::Call { to, from, origin, name: b, text: a },
            "go" => Word::Go { to, url: a, base },
            "close" => Word::Close { to: if to.window == 0 { from.window } else { to.window }, by: from.window },
            _ => return Ok(Undef),
        };
        page(vm).wishes.push(Wish::Window(word));
        Ok(Undef)
    });
    // Mientras la persona contesta, los scripts de la página esperan.
    on!("ask", 3, |vm, c| {
        let (kind, text, start) = (vm.text(&c.a(vm, 0))?, vm.text(&c.a(vm, 1))?, vm.text(&c.a(vm, 2))?);
        let Some(up) = page(vm).updates.clone().filter(|_| page(vm).live) else { return Ok(Null) };
        let (reply, got) = std::sync::mpsc::channel();
        let text = text.chars().take(2000).collect();
        let sent = up.send(Update { page: None, effects: ScriptEffects::default(), live: true, seq: 0, allowed: None, wishes: vec![Wish::Ask(Question { kind, text, start, reply })] });
        let said = sent.ok().and_then(|_| got.recv().ok()).flatten();
        budget(vm);
        Ok(said.map_or(Null, |s| js(&s)))
    });
    on!("current", 0, |vm, _| { let n = world(vm).current; Ok(n.map_or(Null, |n| wrap(vm, n))) });
    on!("driven", 0, |_, _| Ok(Bool(DRIVEN.load(std::sync::atomic::Ordering::Relaxed))));
    on!("agent", 0, |vm, _| { let v = page(vm).view; Ok(js(crate::android::agent(v))) });
    on!("cores", 0, |_, _| Ok(Num(std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) as f64)));
    on!("view", 0, |vm, _| { let v = room(vm); Ok(vm.array(vec![Num(v.0 as f64), Num(v.1 as f64)])) });
    on!("screen", 0, |vm, _| { let v = page(vm).view; Ok(vm.array(vec![Num(v.0 as f64), Num(v.1 as f64)])) });
    on!("ratio", 0, |vm, _| Ok(Num(if page(vm).view.0 <= 600.0 { 2.0 } else { 1.0 })));
    on!("media", 1, |vm, c| { let q = vm.text(&c.a(vm, 0))?; let v = room(vm); Ok(Bool(crate::web::css_selectors::media(&q, v))) });
    on!("cookie", 1, |vm, c| {
        let live = page(vm).live;
        if c.n == 0 {
            let w = world(vm);
            if w.opaque { return Ok(js("")) }
            if !live { return Ok(js(&w.cookies)) }
            if net::origin(&w.url).as_ref() != Some(&w.origin) { return Ok(js("")) }
            return Ok(js(&crate::android::page_cookies(&w.url)))
        }
        let v = vm.text(&c.a(vm, 0))?;
        if world(vm).opaque { return Ok(Undef) }
        if v.len() > 4096 || v.chars().any(char::is_control) || page(vm).cookie_writes >= 64 { return Ok(Undef) }
        let Some((name, _)) = v.split(';').next().unwrap_or("").split_once('=') else { return Ok(Undef) };
        page(vm).cookie_writes += 1;
        if live {
            // Una petición síncrona puede salir antes de acabar este mismo script.
            let w = world(vm);
            if net::origin(&w.url).as_ref() == Some(&w.origin) { crate::android::store_cookies(&w.url, &[v]) }
            return Ok(Undef)
        }
        let name = name.trim().to_owned();
        let old = v.to_ascii_lowercase().split(';').skip(1).any(|a| { let a = a.trim(); a.strip_prefix("max-age=").is_some_and(|n| n.trim().parse::<i64>().is_ok_and(|n| n <= 0)) || a.strip_prefix("expires=").is_some_and(|d| d.contains("1970") || d.contains("-70 ")) });
        let p = world(vm);
        let mut list: Vec<String> = p.cookies.split("; ").filter(|x| !x.is_empty() && x.split('=').next() != Some(&name)).map(str::to_owned).collect();
        if !old { list.push(v.split(';').next().unwrap_or("").trim().to_owned()) }
        p.cookies = list.join("; ");
        if vm.realm == 0 { page(vm).effects.cookies.push(v) }
        Ok(Undef)
    });
    on!("go", 1, |vm, c| { let u = vm.text(&c.a(vm, 0))?; go(vm, u); Ok(Undef) });
    on!("back", 1, |vm, c| { let n = vm.to_num(&c.a(vm, 0))? as i32; page(vm).wishes.push(Wish::Back(n)); Ok(Undef) });
    // `new Worker(…)`: da el número del puerto por el que se habla con él.
    on!("worker", 3, |vm, c| {
        let (u, name) = (vm.text(&c.a(vm, 0))?, vm.text(&c.a(vm, 2))?);
        let text = c.a(vm, 1);
        let text = if text.nullish() { None } else { Some(vm.text(&text)?) };
        if crowded(vm) { return Ok(Num(0.0)) }
        let me = vm.realm;
        let doc = dom(vm).document(&crate::web::parse_document(""));
        let w = world(vm);
        let w = World { doc, url: u.clone(), phase: "complete", origin: w.origin.clone(), opaque: w.opaque, size: w.size, owner: Some(me), ..World::default() };
        let r = open_world(vm, w);
        if std::env::var_os("TOBY_REGISTRO").is_some() { eprintln!("  [worker] {}", u.chars().take(160).collect::<String>()) }
        let id = { let p = page(vm); p.next_port += 1; let id = p.next_port; p.ports.insert(id, (me, r)); id };
        let f = helper(vm, r, "toWorker")?;
        with(vm, r, |vm| vm.call(&f, &Undef, &[Num(id as f64), js(&name)]))?;
        page(vm).tasks.push_back(Task::Worker(r, id, u, text));
        Ok(Num(id as f64))
    });
    on!("drop", 1, |vm, c| { let k = vm.text(&c.a(vm, 0))?; let k = vm.names.of(&k); let g = vm.realms[vm.realm as usize].global; vm.o(g).props.remove(k); Ok(Undef) });
    on!("workerStop", 1, |vm, c| { let id = vm.to_num(&c.a(vm, 0))? as u64; if let Some((_, r)) = page(vm).ports.get(&id).copied() { stop_world(vm, r) } Ok(Undef) });
    // `importScripts`: espera a tenerlo y lo ejecuta ahí mismo.
    on!("importScript", 1, |vm, c| { let u = vm.text(&c.a(vm, 0))?; let secure = world(vm).url.starts_with("https:"); let code = if secure && u.starts_with("http:") { None } else { fetch(&u) }; match code { Some(t) => { vm.eval_script(&t, &u)?; Ok(Bool(true)) } None => Ok(Bool(false)) } });
    // Lo que hace un enlace o un formulario dentro de un marco.
    on!("framed", 0, |vm, _| Ok(Bool(vm.realm != 0)));
    on!("frameGo", 4, |vm, c| { let (u, t) = (vm.text(&c.a(vm, 0))?, vm.text(&c.a(vm, 1))?.to_ascii_lowercase()); let b = c.a(vm, 2); let body = if b.nullish() { None } else { let k = vm.text(&c.a(vm, 3))?; Some((k, bytes_of(vm, &b))) }; if matches!(t.as_str(), "_blank" | "_top") || t == "_parent" && window_parent(vm, vm.realm) == 0 { if page(vm).gesture && body.is_none() && net::origin(&u).is_some() { page(vm).effects.navigation = Some(u) } return Ok(Undef) } if let Some(h) = world(vm).host { page(vm).tasks.push_back(Task::Go(h, u, body)) } Ok(Undef) });
    on!("farGet", 2, |vm, c| { let n = vm.to_num(&c.a(vm, 0))? as N; let k = vm.text(&c.a(vm, 1))?; far_get(vm, n, &k) });
    on!("farGone", 1, |vm, c| { let n = vm.to_num(&c.a(vm, 0))? as N; Ok(Bool(n != TOP && !dom(vm).connected(n))) });
    on!("farGo", 2, |vm, c| { let n = vm.to_num(&c.a(vm, 0))? as N; let u = vm.text(&c.a(vm, 1))?; if n == TOP { if page(vm).gesture && net::origin(&u).is_some() { page(vm).effects.navigation = Some(u) } } else { page(vm).tasks.push_back(Task::Go(n, u, None)) } Ok(Undef) });
    on!("farPost", 4, |vm, c| { let n = vm.to_num(&c.a(vm, 0))? as N; let v = c.a(vm, 1); let l = vm.list(&c.a(vm, 2))?; let t = vm.text(&c.a(vm, 3))?; far_post(vm, n, &v, l, &t)?; Ok(Undef) });
    // `ventana.postMessage(…)`: quien lo manda es quien llama, no la ventana.
    on!("post", 3, |vm, c| { let me = window_id(vm, vm.realm); let from = caller(vm); let a = [Num(me as f64), c.a(vm, 0), c.a(vm, 1), c.a(vm, 2)]; with(vm, from, |vm| { let f = helper(vm, from, "sendOut")?; vm.call(&f, &Undef, &a) }) });
    on!("submit", 2, |vm, c| { let n = need(vm, c, 0)?; if vm.realm == 0 { let b = c.a(vm, 1); let b = node(vm, &b).map(dom::handle); let e = &mut page(vm).effects; (e.submit, e.submitter) = (Some(dom::handle(n)), b) } Ok(Undef) });
    on!("copy", 1, |vm, c| { let s = vm.text(&c.a(vm, 0))?; page(vm).wishes.push(Wish::Copy(s)); Ok(Undef) });
    on!("focused", 1, |vm, c| { let v = c.a(vm, 0); let n = node(vm, &v).map(dom::handle); page(vm).wishes.push(Wish::Focus(n)); Ok(Undef) });
    on!("reveal", 1, |vm, c| { let n = need(vm, c, 0)?; page(vm).wishes.push(Wish::Reveal(dom::handle(n))); Ok(Undef) });
    on!("scrollPage", 1, |vm, c| { let y = vm.to_num(&c.a(vm, 0))?; page(vm).wishes.push(Wish::ScrollTo(y as f32)); Ok(Undef) });
    on!("jump", 1, |vm, c| { let id = vm.text(&c.a(vm, 0))?; let d = world(vm).doc; if let Some(n) = dom(vm).by_id(d, id.trim_start_matches('#')) { page(vm).wishes.push(Wish::Reveal(dom::handle(n))) } Ok(Undef) });
    on!("scroll", 2, |vm, c| { let n = need(vm, c, 0)?; if c.n > 1 { let v = vm.to_num(&c.a(vm, 1))? as f32; page(vm).scrolls.insert(n, v.max(0.0)); return Ok(Undef) } let v = page(vm).scrolls.get(&n).copied().unwrap_or(0.0); Ok(Num(v as f64)) });
    on!("laid", 0, |vm, _| { let r = vm.realm; lay_out(vm, r); Ok(Bool(!world(vm).rects.is_empty())) });
    // Abierta en una ventana que aún no ha dicho dónde está cada cosa.
    // Esquina del documento dentro de la ventana.
    on!("corner", 0, |vm, _| { let (x, y) = if vm.realm == 0 { (0.0, 0.0) } else { let y = with(vm, 0, scroll_y); let r = vm.realm; let c = corner(vm, r); (c.0, c.1 - y) }; Ok(vm.array(vec![Num(x), Num(y)])) });
    on!("unlaid", 0, |vm, _| { let r = vm.realm; lay_out(vm, r); let w = world(vm); let none = w.rects.is_empty(); Ok(Bool(page(vm).live && none)) });
    on!("rect", 1, |vm, c| { let n = need(vm, c, 0)?; let r = box_of(vm, n).unwrap_or([0.0; 4]); let doc = dom(vm).n(n).doc; let y = if doc_realm(vm, doc) == 0 { with(vm, 0, scroll_y) } else { 0.0 }; Ok(vm.array(vec![Num(r[0] as f64), Num(r[1] as f64 - y), Num(r[2] as f64), Num(r[3] as f64)])) });
    on!("fromPoint", 2, |vm, c| { let oy = if vm.realm == 0 { scroll_y(vm) } else { 0.0 }; let r = vm.realm; lay_out(vm, r); let (x, y) = (vm.to_num(&c.a(vm, 0))? as f32, (vm.to_num(&c.a(vm, 1))? + oy) as f32); let me = world(vm).doc; let hit: Vec<N> = world(vm).rects.iter().filter(|(_, r)| x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]).map(|(n, _)| *n).collect(); let d = dom(vm); let top = hit.into_iter().filter(|n| d.connected(*n) && d.n(*n).doc == me).max_by_key(|n| { let mut k = 0; let mut a = Some(*n); while let Some(x) = a { k += 1; a = d.n(x).up } k }); Ok(top.map_or(Null, |n| wrap(vm, n))) });
    on!("computed", 3, |vm, c| {
        let n = need(vm, c, 0)?;
        let (k, side) = (vm.text(&c.a(vm, 1))?, vm.to_num(&c.a(vm, 2))? as usize);
        let ver = dom(vm).version;
        let p = page(vm);
        if p.looks.0 != ver { p.looks = (ver, HashMap::new()) }
        if !p.looks.1.contains_key(&(n, side)) {
            let doc = dom(vm).n(n).doc;
            let look = if dom(vm).connected(n) {
                let r = doc_realm(vm, doc);
                let size = with(vm, r, room);
                let w = &page(vm).worlds[r as usize];
                let (host, base, quirks) = (w.host.map(dom::handle), w.url.clone(), w.quirks);
                let around = dom(vm).around(n);
                around.and_then(|(top, way)| crate::web::look(&crate::web::Ask { host: host.as_deref(), base: &base, viewport: size, quirks }, &top, &way, side, || dom(vm).export(doc)))
            } else { None };
            page(vm).looks.1.insert((n, side), look.map(Rc::new));
        }
        let look = page(vm).looks.1.get(&(n, side)).cloned().flatten();
        Ok(look.and_then(|l| l.value(&k)).map_or(Null, |v| js(&v)))
    });
    super::canvas::install(vm, h);
    on!("canvas", 0, |vm, _| { let code = vm.load(include_str!("canvas.js"), "canvas", Mode::Lib)?; vm.run_code(code, None, None) });
    on!("shadow", 2, |vm, c| { let (e, r) = (need(vm, c, 0)?, need(vm, c, 1)?); let d = dom(vm); d.m(e).inner = Some(r); d.m(r).host = Some(e); d.edit_all(); d.touch(e); Ok(Undef) });
    on!("css", 2, |vm, c| { let e = need(vm, c, 0)?; let s = vm.to_str(&c.a(vm, 1))?; let d = dom(vm); d.clear(e); let doc = d.n(e).doc; let t = d.text_node(s, doc); d.insert(e, t, None); Ok(Undef) });
    on!("write", 1, |vm, c| { let s = vm.text(&c.a(vm, 0))?; write(vm, &s)?; Ok(Undef) });
    on!("timer", 4, |vm, c| {
        let f = c.a(vm, 0);
        if !vm.callable(&f) { return vm.type_error("The provided callback is not a function") }
        let ms = vm.to_num(&c.a(vm, 1))?;
        let args = vm.list(&c.a(vm, 2))?;
        let rep = c.a(vm, 3).truth();
        let now = clock(vm);
        let realm = vm.realm;
        let p = page(vm);
        // Tras varios encadenados, el mínimo son 4 milésimas.
        let ms = ms.clamp(0.0, 2147483647.0).max(if p.depth > 4 || rep && ms < 4.0 { 4.0 } else { 0.0 });
        p.next += 1;
        p.seq += 1;
        let (id, seq, depth) = (p.next, p.seq, p.depth.saturating_add(1));
        if p.timers.len() < 20_000 { p.timers.push(Timer { id, at: now + ms, seq, f, args, every: rep.then_some(ms), realm, depth }) }
        Ok(Num(id as f64))
    });
    on!("clear", 1, |vm, c| { let v = c.a(vm, 0); if v.nullish() { return Ok(Undef) } let n = vm.to_num(&v)? as u32; page(vm).timers.retain(|t| t.id != n); Ok(Undef) });
    on!("task", 1, |vm, c| { let f = c.a(vm, 0); let now = clock(vm); let realm = vm.realm; let p = page(vm); p.next += 1; p.seq += 1; let (id, seq) = (p.next, p.seq); p.timers.push(Timer { id, at: now, seq, f, args: vec![], every: None, realm, depth: 0 }); Ok(Undef) });
    on!("arrived", 1, |vm, c| { let n = need(vm, c, 0)?; arrived(vm, n)?; Ok(Undef) });
    on!("image", 1, |vm, c| { let n = need(vm, c, 0)?; let r = vm.realm; page(vm).tasks.push_back(Task::Image(n, r)); Ok(Undef) });
    on!("frameWindow", 1, |vm, c| { let n = need(vm, c, 0)?; frame_window(vm, n) });
    on!("net", 7, |vm, c| { let (ask, creds, mode) = ask_of(vm, c)?; let f = c.a(vm, 6); let realm = vm.realm; let p = page(vm); p.next += 1; let id = p.next; p.calls.insert(id, (f, realm)); p.asks.push_back((id, ask, creds, mode)); Ok(Num(id as f64)) });
    on!("netStop", 1, |vm, c| { let id = vm.to_num(&c.a(vm, 0))? as u32; let p = page(vm); p.calls.remove(&id); p.asks.retain(|a| a.0 != id); Ok(Undef) });
    on!("netNow", 6, |vm, c| { let (ask, creds, mode) = ask_of(vm, c)?; let r = if page(vm).live { net::guarded(ask, creds, mode) } else { Err("sin red".into()) }; let a = reply_args(vm, r); Ok(vm.array(a)) });
    on!("parseUrl", 2, |vm, c| { let s = vm.text(&c.a(vm, 0))?; let b = c.a(vm, 1); let b = if let Undef = b { None } else { Some(vm.text(&b)?) }; let Some(u) = Url::parse(&s, b.as_deref()) else { return Ok(Null) }; let o = vm.object(); for (k, v) in [("protocol", &u.scheme), ("username", &u.user), ("password", &u.pass), ("host", &u.host), ("pathname", &u.path), ("search", &u.query), ("hash", &u.hash)] { vm.put(o, k, js(v)) } let own = Bool(u.slashes); vm.put(o, "slashes", own); Ok(Obj(o)) });
    on!("joinUrl", 1, |vm, c| { let o = c.a(vm, 0); let mut g = |k: &str| -> Res<String> { let v = vm.prop(&o, k)?; vm.text(&v) }; let u = Url { scheme: g("protocol")?, user: g("username")?, pass: g("password")?, host: g("host")?, path: g("pathname")?, query: g("search")?, hash: g("hash")?, slashes: g("slashes")? == "true" }; Ok(js(&u.text())) });
    on!("utf8", 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; let b = match s.as_latin() { Some(b) if b.is_ascii() => b.to_vec(), _ => s.text().into_bytes() }; Ok(bytes_val(vm, b)) });
    on!("text", 1, |vm, c| { let v = c.a(vm, 0); let b = bytes_of(vm, &v); let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b); Ok(if b.is_ascii() { Str(Str::latin(b)) } else { js(&String::from_utf8_lossy(b)) }) });
    on!("binary", 1, |vm, c| { let v = c.a(vm, 0); Ok(Str(Str::latin(&bytes_of(vm, &v)))) });
    on!("b64", 1, |vm, c| { let s = vm.to_str(&c.a(vm, 0))?; let b: Vec<u8> = s.to_units().iter().map(|c| *c as u8).collect(); Ok(js(&b64(&b))) });
    on!("unb64", 1, |vm, c| { let s = vm.text(&c.a(vm, 0))?; Ok(unb64(&s).map_or(Null, |b| Str(Str::latin(&b)))) });
    on!("randomBytes", 1, |vm, c| { let Obj(i) = c.a(vm, 0) else { return Ok(Undef) }; if let Class::Typed(b, k, off, _) = vm.r(i).class { let n = vm.typed_len(i) * k.size(); let r = random(n); if let Some(b) = vm.buffer(b) { b.borrow_mut()[off..off + n].copy_from_slice(&r) } } Ok(Undef) });
    on!("cripto", 0, |vm, _| { let code = vm.load(include_str!("cripto.js"), "cripto", Mode::Lib)?; vm.run_code(code, None, None) });
    on!("crypt", 7, |vm, c| {
        use super::crypt;
        let what = vm.text(&c.a(vm, 0))?;
        let (a, d3, d4) = (c.a(vm, 1), c.a(vm, 3), c.a(vm, 4));
        let key = { let v = c.a(vm, 2); bytes_of(vm, &v) };
        let num = |vm: &mut Vm, i: usize| -> Res<usize> { let v = c.a(vm, i); let n = vm.to_num(&v)?; Ok(if n.is_finite() && n > 0.0 { n as usize } else { 0 }) };
        let out = match what.as_str() {
            "gcm" => { let (iv, data, extra) = (bytes_of(vm, &d3), bytes_of(vm, &d4), { let v = c.a(vm, 5); bytes_of(vm, &v) }); let tag = num(vm, 6)?; if tag % 8 != 0 { None } else { crypt::gcm(&key, &iv, &extra, &data, tag / 8, a.truth()) } }
            "cbc" => { let (iv, data) = (bytes_of(vm, &d3), bytes_of(vm, &d4)); crypt::cbc(&key, &iv, &data, a.truth()) }
            "ctr" => { let (iv, data) = (bytes_of(vm, &d3), bytes_of(vm, &d4)); let bits = num(vm, 5)?; crypt::ctr(&key, &iv, bits as u32, &data) }
            "hmac" => { let (h, data) = (vm.text(&a)?, bytes_of(vm, &d3)); crypt::hmac(&h, &key, &data) }
            "pbkdf2" => { let (h, salt) = (vm.text(&a)?, bytes_of(vm, &d3)); let (times, len) = (num(vm, 4)?, num(vm, 5)?); crypt::pbkdf2(&h, &key, &salt, times.min(10_000_000) as u32, len) }
            "hkdf" => { let (h, salt, info) = (vm.text(&a)?, bytes_of(vm, &d3), bytes_of(vm, &d4)); let len = num(vm, 5)?; crypt::hkdf(&h, &key, &salt, &info, len) }
            _ => None,
        };
        Ok(match out { Some(d) => bytes_val(vm, d), None => Null })
    });
    on!("extras", 0, |vm, _| { let code = vm.load(include_str!("nuevas.js"), "nuevas", Mode::Lib)?; vm.run_code(code, None, None) });
    on!("bases", 0, |vm, _| { let code = vm.load(include_str!("basedatos.js"), "basedatos", Mode::Lib)?; vm.run_code(code, None, None) });
    on!("base", 5, |vm, c| {
        let what = vm.text(&c.a(vm, 0))?;
        let place = world(vm).origin.clone();
        // Quien no tiene sitio propio no tiene dónde guardar.
        let free = !world(vm).opaque && place != "null" && !place.is_empty();
        if what == "allowed" { return Ok(Bool(free)) }
        if !free { return Ok(Null) }
        let key = vm.text(&c.a(vm, 1))?;
        let mut all = BASES.lock().unwrap_or_else(|e| e.into_inner());
        let b = all.entry(place).or_default();
        match what.as_str() {
            "get" => { let v = b.rows.get(&key).cloned(); drop(all); Ok(v.map_or(Null, |v| js(&v))) }
            // Da lo que había. Nada quita la fila; si no cabe, falso.
            "put" => {
                let v = c.a(vm, 2);
                let old = if let Null = v { b.rows.remove(&key) } else {
                    let v = vm.text(&v)?;
                    if b.size + key.len() + v.len() > MOST_BASE { return Ok(Bool(false)) }
                    b.size += key.len() + v.len();
                    b.rows.insert(key.clone(), v)
                };
                if let Some(o) = &old { b.size = b.size.saturating_sub(key.len() + o.len()) }
                drop(all);
                Ok(old.map_or(Null, |v| js(&v)))
            }
            _ => {
                let (to, most, back) = (vm.text(&c.a(vm, 2))?, vm.to_num(&c.a(vm, 3))?, c.a(vm, 4).truth());
                if key >= to { return Ok(vm.array(vec![])) }
                let most = if most < 0.0 { usize::MAX } else { most as usize };
                let found = b.rows.range(key..to).map(|(k, v)| (k.clone(), v.clone()));
                let list: Vec<(String, String)> = if back { found.rev().take(most).collect() } else { found.take(most).collect() };
                drop(all);
                let held = vm.held.len();
                let mut out = vec![];
                for (k, v) in list { let x = vm.array(vec![js(&k), js(&v)]); vm.held.push(x.clone()); out.push(x) }
                let out = vm.array(out);
                vm.held.truncate(held);
                Ok(out)
            }
        }
    });
    on!("pack", 2, |vm, c| { let (f, v) = (vm.text(&c.a(vm, 0))?, c.a(vm, 1)); let b = bytes_of(vm, &v); Ok(bytes_val(vm, super::pack::pack(&f, &b))) });
    on!("unpack", 2, |vm, c| { let (f, v) = (vm.text(&c.a(vm, 0))?, c.a(vm, 1)); let b = bytes_of(vm, &v); Ok(super::pack::unpack(&f, &b).map_or(Null, |b| bytes_val(vm, b))) });
    on!("digest", 2, |vm, c| { let (a, v) = (vm.text(&c.a(vm, 0))?, c.a(vm, 1)); let b = bytes_of(vm, &v); Ok(match digest(&a, &b) { Some(d) => bytes_val(vm, d), None => Null }) });
    // Un símbolo interno, el mismo en todos los documentos.
    on!("shared", 1, |vm, c| { let k = vm.text(&c.a(vm, 0))?; if let Some(s) = page(vm).shared.get(&k) { return Ok(s.clone()) } let s = Val::Sym(vm.names.symbol(Str::new(&k))); page(vm).shared.insert(k, s.clone()); Ok(s) });
    on!("ordered", 2, |vm, c| { let n = need(vm, c, 0)?; if c.n > 1 { let v = c.a(vm, 1).truth(); if v { page(vm).ordered.insert(n); } else { page(vm).ordered.remove(&n); } } Ok(Bool(page(vm).ordered.contains(&n))) });
    on!("moduleUrl", 2, |vm, c| { let (s, b) = (vm.text(&c.a(vm, 0))?, vm.text(&c.a(vm, 1))?); let r = vm.realm; Ok(page(vm).modules.entry(r).or_default().resolve(&s, &b).map_or(Null, |u| js(&u))) });
    on!("moduleFetch", 2, |vm, c| { let u = vm.text(&c.a(vm, 0))?; let f = c.a(vm, 1); let r = vm.realm; let p = page(vm); p.next += 1; let id = p.next; p.calls.insert(id, (f, r)); p.tasks.push_back(Task::Load(r, u, id)); Ok(Undef) });
    on!("canPlay", 1, |vm, c| { let s = vm.text(&c.a(vm, 0))?; Ok(js(can_play(&s))) });
    on!("segment", 2, |vm, c| { let (t, v) = (vm.text(&c.a(vm, 0))?, c.a(vm, 1)); let b = bytes_of(vm, &v); let p = page(vm); if p.segments.iter().map(|s| s.1.len()).sum::<usize>() + b.len() < 256 << 20 { p.segments.push((t, b)) } Ok(Undef) });
    on!("stored", 2, |vm, c| {
        let kind = vm.to_num(&c.a(vm, 0))? as u8;
        // Uno sin sitio propio no deja nada guardado para otros.
        let place = (if world(vm).opaque { format!("null {}", vm.realm) } else { world(vm).origin.clone() }, kind);
        if c.n > 1 { let m = c.a(vm, 1); let mut l = vec![]; if let Obj(i) = m { if let Class::Map(t) = &vm.r(i).class { for (a, b) in t.list.iter().flatten() { if let (Str(a), Str(b)) = (a, b) { l.push((a.text(), b.text())) } } } } if let Ok(mut s) = STORES.lock() { s.get_or_insert_default().insert(place, l); } return Ok(Undef) }
        let l = STORES.lock().ok().and_then(|s| s.as_ref().and_then(|s| s.get(&place).cloned())).unwrap_or_default();
        let l = l.into_iter().map(|(a, b)| vm.array(vec![js(&a), js(&b)])).collect();
        Ok(vm.array(l))
    });
    on!("portSend", 3, |vm, c| { let to = vm.to_num(&c.a(vm, 0))? as u64; let (v, l) = (c.a(vm, 1), vm.list(&c.a(vm, 2))?); let me = vm.realm; let Some((a, b)) = page(vm).ports.get(&to).copied() else { return Ok(Undef) }; let other = if a == me { b } else { a }; if page(vm).worlds[other as usize].dead { return Ok(Undef) } deliver(vm, other, &v, l, |vm, v, l| { let f = helper(vm, other, "portGive")?; vm.call(&f, &Undef, &[Num(to as f64), v, l]) })?; Ok(Undef) });
}
/// Lo de `indexedDB` de cada sitio: textos en orden, y cuánto ocupan.
#[derive(Default)]
struct Base { rows: std::collections::BTreeMap<String, String>, size: usize }
static BASES: std::sync::LazyLock<std::sync::Mutex<HashMap<String, Base>>> = std::sync::LazyLock::new(Default::default);
const MOST_BASE: usize = 64 << 20;
/// Lo más que se guarda de un sitio al cerrar.
const KEPT_BASE: usize = 8 << 20;
/// Delante del nombre de un sitio, en lo que se guarda: es de `indexedDB`.
const BASE_MARK: &str = "indexedDB ";

/// Lo guardado con `localStorage`: dura lo que dure el navegador abierto.
type Stores = HashMap<(String, u8), Vec<(String, String)>>;
static STORES: std::sync::Mutex<Option<Stores>> = std::sync::Mutex::new(None);
/// Lo de `localStorage` de cada sitio, para guardarlo. Lo de `sessionStorage` no.
pub fn lasting_stores() -> Vec<(String, Vec<(String, String)>)> {
    let mut l: Vec<_> = STORES.lock().ok().and_then(|s| s.as_ref().map(|s| s.iter().filter(|((o, k), l)| *k == 0 && !l.is_empty() && o.starts_with("http")).map(|((o, _), l)| (o.clone(), l.clone())).collect())).unwrap_or_default();
    if let Ok(b) = BASES.lock() { l.extend(b.iter().filter(|(o, b)| o.starts_with("http") && !b.rows.is_empty() && b.size <= KEPT_BASE).map(|(o, b)| (format!("{BASE_MARK}{o}"), b.rows.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))) }
    l.sort();
    l
}
pub fn bring_stores(list: Vec<(String, Vec<(String, String)>)>) {
    let (bases, list): (Vec<_>, Vec<_>) = list.into_iter().partition(|(o, _)| o.starts_with(BASE_MARK));
    if let Ok(mut b) = BASES.lock() { for (o, l) in bases { let e = b.entry(o[BASE_MARK.len()..].to_owned()).or_default(); if e.rows.is_empty() { e.size = l.iter().map(|(k, v)| k.len() + v.len()).sum(); e.rows = l.into_iter().collect() } } }
    if let Ok(mut s) = STORES.lock() { let s = s.get_or_insert_default(); for (o, l) in list { s.entry((o, 0)).or_insert(l); } } }
pub fn forget_stores() { if let Ok(mut b) = BASES.lock() { b.clear() } if let Ok(mut s) = STORES.lock() { *s = None } }

fn scroll_y(vm: &mut Vm) -> f64 { let g = Obj(vm.realms[vm.realm as usize].global); vm.prop(&g, "scrollY").ok().and_then(|v| if let Num(n) = v { Some(n) } else { None }).unwrap_or(0.0) }

fn ask_of(vm: &mut Vm, c: &Cx) -> Res<(NetAsk, u8, &'static str)> {
    let (method, url) = (vm.text(&c.a(vm, 0))?, vm.text(&c.a(vm, 1))?);
    let mut headers = vec![];
    for h in vm.list(&c.a(vm, 2))? { let (a, b) = (vm.at(&h, 0)?, vm.at(&h, 1)?); headers.push((vm.text(&a)?, vm.text(&b)?)) }
    let b = c.a(vm, 3);
    let body = if b.nullish() { None } else { Some(bytes_of(vm, &b)) };
    let creds = vm.to_num(&c.a(vm, 4))? as u8;
    let mode = match vm.text(&c.a(vm, 5))?.as_str() {
        "same-origin" => "same-origin",
        "no-cors" => "no-cors",
        "cors" => "cors",
        _ => return vm.type_error("Invalid request mode"),
    };
    let from = world(vm).url.clone();
    Ok((NetAsk { method, url, headers, body, cookies: false, from, frame: false }, creds, mode))
}
fn reply_args(vm: &mut Vm, r: Result<NetReply, String>) -> Vec<Val> {
    match r {
        Ok(r) => {
            let mut l = vec![];
            for (k, v) in &r.headers { l.push(vm.array(vec![js(k), js(v)])) }
            let l = vm.array(l);
            let b = bytes_val(vm, r.body);
            vec![Bool(false), Num(r.status as f64), js(&r.message), js(&r.url), l, b]
        }
        Err(e) => { note(vm, format!("red: {e}")); vec![Bool(true)] }
    }
}

// --- Mensajes entre marcos ------------------------------------------------

/// Medida del documento actual: la ventana, o la caja de su marco.
fn room(vm: &mut Vm) -> (f32, f32) { if vm.realm == 0 { page(vm).view } else { world(vm).size } }
/// Dónde empieza en la página lo que se ve de un documento.
fn corner(vm: &mut Vm, r: u16) -> (f64, f64) {
    let (mut at, mut out, mut deep) = (r, (0.0, 0.0), 0);
    while let Some(h) = page(vm).worlds[at as usize].host { at = window_parent(vm, at); let b = page(vm).worlds[at as usize].rects.get(&h).copied().unwrap_or([0.0; 4]); out = (out.0 + b[0] as f64, out.1 + b[1] as f64); deep += 1; if deep > 10 { break } }
    out
}
/// Tope de tiempo colocando cosas en un mismo suceso: una página que mide y
/// cambia sin parar sigue adelante con las últimas medidas.
const MOST_LAYING: Duration = Duration::from_millis(1500);
/// Coloca un documento si ha cambiado desde la última vez que se colocó.
fn lay_out(vm: &mut Vm, r: u16) {
    if !page(vm).live { return }
    let w = &page(vm).worlds[r as usize];
    if w.dead || w.owner.is_some() { return }
    let (host, doc) = (w.host, w.doc);
    if let Some(h) = host {
        let up = window_parent(vm, r);
        if up != r { lay_out(vm, up) }
        if !dom(vm).connected(h) { return }
        let new = frame_size(vm, h);
        page(vm).worlds[r as usize].size = new;
    }
    let size = with(vm, r, room);
    let state = dom(vm).state(doc);
    if page(vm).worlds[r as usize].laid == (state, size) || page(vm).laying > MOST_LAYING { return }
    let t = Instant::now();
    let Some(tree) = dom(vm).export(doc) else { return };
    let scrolls: HashMap<String, f32> = page(vm).scrolls.iter().map(|(n, y)| (dom::handle(*n), *y)).collect();
    let name = host.map(dom::handle).unwrap_or_default();
    let shown = state + dom(vm).painted;
    let p = page(vm);
    let w = &p.worlds[r as usize];
    let list = crate::web::measure(&name, shown, tree, &w.url, w.quirks, size, |page| crate::android::place(page, &w.url, &p.dims, &scrolls, size));
    let list = list.into_iter().filter_map(|(h, r)| dom::from_handle(&h).map(|n| (n, r))).collect();
    let w = &mut p.worlds[r as usize];
    (w.rects, w.laid) = (list, (state, size));
    p.laying += t.elapsed();
}
fn box_of(vm: &mut Vm, n: N) -> Option<[f32; 4]> { let d = dom(vm).n(n); let doc = if d.kind == DOCUMENT { n } else { d.doc }; let r = doc_realm(vm, doc); lay_out(vm, r); page(vm).worlds[r as usize].rects.get(&n).copied() }
/// ¿Es del mismo sitio que el mundo actual?
fn same(vm: &mut Vm, other: u16) -> bool { let me = vm.realm; let w = &page(vm).worlds; let (a, b) = (&w[me as usize], &w[other as usize]); me == other || a.origin == b.origin }
/// Si la página y todas las que la contienen han llegado sin que nadie las haya
/// podido cambiar por el camino: cifradas, o de este mismo equipo.
fn secure(vm: &mut Vm, mut r: u16) -> bool {
    loop {
        let w = &page(vm).worlds[r as usize];
        if !trusted(&w.url) { return false }
        match (w.owner, w.host) { (Some(o), _) => r = o, (None, Some(_)) => r = window_parent(vm, r), _ => return true }
    }
}
fn trusted(url: &str) -> bool {
    let Some(u) = Url::parse(url, None) else { return false };
    let host = u.host.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(&*u.host, |(h, _)| h);
    let here = host == "localhost" || host.ends_with(".localhost") || host == "[::1]" || host.starts_with("127.") && host.parse::<std::net::Ipv4Addr>().is_ok();
    // Lo que nace dentro de la página (`about:`, `blob:`) vale lo que quien lo crea.
    matches!(&*u.scheme.to_ascii_lowercase(), "https:" | "https" | "wss:" | "wss" | "file:" | "file" | "about:" | "about" | "blob:" | "blob" | "data:" | "data") || here
}
fn window_id(vm: &mut Vm, r: u16) -> N { page(vm).worlds[r as usize].host.unwrap_or(TOP) }
fn window_realm(vm: &mut Vm, n: N) -> Option<u16> { if n == TOP { Some(0) } else { page(vm).frames.get(&n).copied() } }
fn doc_realm(vm: &mut Vm, doc: N) -> u16 { page(vm).worlds.iter().position(|w| w.doc == doc).unwrap_or(0) as u16 }
fn window_parent(vm: &mut Vm, r: u16) -> u16 { match page(vm).worlds[r as usize].host { Some(h) => { let d = dom(vm).n(h).doc; doc_realm(vm, d) } None => 0 } }
/// La ventana tal como la puede ver el mundo actual: entera si es de su sitio.
fn window_for(vm: &mut Vm, n: N) -> Res {
    if let Some(r) = window_realm(vm, n) { if same(vm, r) { return Ok(Obj(vm.realms[r as usize].global)) } }
    let f = helper(vm, vm.realm, "far")?;
    vm.call(&f, &Undef, &[Num(n as f64)])
}
/// Mundo de la función que ha llamado a la de `dom.js` que se está ejecutando.
fn caller(vm: &mut Vm) -> u16 { vm.frames.iter().rev().nth(1).map_or(vm.realm, |f| f.realm) }
/// Marcos de un documento, en su orden.
fn frames_in(vm: &mut Vm, r: u16) -> Vec<N> { let doc = page(vm).worlds[r as usize].doc; let d = dom(vm); let mut l = vec![]; let mut at = Some(doc); while let Some(i) = at { if &*d.n(i).name == "iframe" && !unscripted(d, i) { l.push(i) } at = d.after(i, doc) } l }
/// Dentro de un `<noscript>`: con scripts es solo texto.
fn unscripted(d: &Dom, i: N) -> bool { let mut u = d.n(i).up; while let Some(x) = u { if &*d.n(x).name == "noscript" { return true } u = d.n(x).up } false }
fn far_get(vm: &mut Vm, n: N, k: &str) -> Res {
    let Some(r) = window_realm(vm, n) else { return Ok(match k { "length" => Num(0.0), "parent" => { let d = dom(vm).n(n).doc; let p = doc_realm(vm, d); let p = window_id(vm, p); return window_for(vm, p) } "top" => return window_for(vm, TOP), _ => Null }) };
    match k {
        "top" => window_for(vm, TOP),
        "parent" => { let p = window_parent(vm, r); let p = window_id(vm, p); window_for(vm, p) }
        "length" => Ok(Num(frames_in(vm, r).len() as f64)),
        _ => { let l = frames_in(vm, r); let hit = match k.parse::<usize>() { Ok(i) => l.get(i).copied(), Err(_) => l.into_iter().find(|i| dom(vm).attr(*i, "name") == Some(k)) }; match hit { Some(i) => window_for(vm, i), None => Ok(Null) } }
    }
}
/// Entrega una copia de `v` en otro mundo, con sus puertos.
fn deliver(vm: &mut Vm, to: u16, v: &Val, ports: Vec<Val>, done: impl FnOnce(&mut Vm, Val, Val) -> Res) -> Res<()> {
    let me = vm.realm;
    let parcel = super::pass::wrap_up(vm, v, &ports);
    let mut ids = vec![];
    if me != to {
        let f = helper(vm, me, "portTake")?;
        for p in &ports {
            let id = { let g = page(vm); g.next_port += 1; g.next_port };
            let Num(n) = vm.call(&f, &Undef, &[p.clone(), Num(id as f64)])? else { continue };
            let id = n.abs() as u64;
            // Negativo: el otro extremo se queda aquí. Si no, ya estaba lejos y cambia de manos.
            if n < 0.0 { page(vm).ports.insert(id, (me, to)); } else if let Some(e) = page(vm).ports.get_mut(&id) { if e.0 == me { e.0 = to } else { e.1 = to } }
            ids.push(id);
        }
    }
    with(vm, to, |vm| {
        let held = vm.held.len();
        vm.nest += 1;
        let r = (|| {
            let mut mine = ports;
            if me != to { mine = vec![]; let f = helper(vm, to, "port")?; for id in ids { let p = vm.call(&f, &Undef, &[Num(id as f64)])?; vm.held.push(p.clone()); mine.push(p) } }
            let v = super::pass::unwrap_in(vm, parcel, &mine);
            vm.held.push(v.clone());
            let l = vm.array(mine);
            done(vm, v, l).map(|_| ())
        })();
        vm.nest -= 1;
        vm.held.truncate(held);
        // Un fallo al otro lado es cosa suya.
        finish(vm, r);
    });
    Ok(())
}
fn far_post(vm: &mut Vm, n: N, v: &Val, ports: Vec<Val>, target: &str) -> Res<()> {
    let me = vm.realm;
    let Some(to) = window_realm(vm, n) else { return Ok(()) };
    if page(vm).worlds[to as usize].dead { return Ok(()) }
    let good = match target { "*" => true, "/" => same(vm, to), t => { let Some(o) = net::origin(t) else { let f = helper(vm, me, "domError")?; let e = vm.call(&f, &Undef, &[js("SyntaxError"), js(&format!("Invalid target origin '{t}' in a call to 'postMessage'."))])?; return super::vm::thrown(e) }; let w = &page(vm).worlds[to as usize]; !w.opaque && w.origin == o } };
    if !good { let o = page(vm).worlds[to as usize].origin.clone(); note(vm, format!("mensaje sin entregar: era para {target} y ahí está {o}")); return Ok(()) }
    let w = &page(vm).worlds[me as usize];
    let origin = if w.opaque { "null".to_owned() } else { w.origin.clone() };
    let from = window_id(vm, me);
    deliver(vm, to, v, ports, |vm, v, l| { let src = window_for(vm, from)?; let f = helper(vm, to, "message")?; vm.call(&f, &Undef, &[v, js(&origin), src, l]) })
}
/// Un documento cambia de dirección: la página lo pide a la ventana, un marco
/// se carga aquí.
fn go(vm: &mut Vm, u: String) { if world(vm).owner.is_some() { return } match world(vm).host { None => page(vm).effects.navigation = Some(u), Some(h) => page(vm).tasks.push_back(Task::Go(h, u, None)) } }

// --- Scripts y marcos -----------------------------------------------------

fn is_script(d: &Dom, i: N) -> Option<bool> {
    let n = d.n(i);
    if n.kind != ELEMENT || &*n.name != "script" || n.svg { return None }
    let t = d.attr(i, "type").unwrap_or("").trim().to_ascii_lowercase();
    match t.as_str() { "" | "text/javascript" | "application/javascript" | "text/ecmascript" | "application/ecmascript" | "application/x-javascript" => Some(false), "module" => Some(true), _ => None }
}
/// Un `<link>` que pide algo y avisa (`load`, `error`) cuando llega.
fn brings(d: &Dom, i: N) -> bool {
    d.attr(i, "href").is_some_and(|h| !h.trim().is_empty()) && d.attr(i, "rel").is_some_and(|r| r.split_ascii_whitespace().any(|r| ["stylesheet", "preload", "modulepreload", "prefetch"].iter().any(|k| r.eq_ignore_ascii_case(k))))
}
/// Nodos recién metidos en la página: sus scripts se ejecutan y sus marcos se
/// abren.
fn arrived(vm: &mut Vm, n: N) -> Res<()> {
    let d = dom(vm);
    if d.n(n).kind != ELEMENT || !d.connected(n) { return Ok(()) }
    let mut list = vec![];
    let mut at = Some(n);
    while let Some(i) = at {
        let x = d.n(i);
        if x.kind == ELEMENT { match &*x.name { "script" if !x.spent => list.push(i), "iframe" if !unscripted(d, i) => list.push(i), "link" if brings(d, i) => list.push(i), _ => {} } }
        at = d.after(i, n);
    }
    for i in list {
        let r = vm.realm;
        if &*dom(vm).n(i).name == "iframe" { page(vm).tasks.push_back(Task::Frame(i, r)); continue }
        if &*dom(vm).n(i).name == "link" { page(vm).tasks.push_back(Task::Link(i, r)); continue }
        let d = dom(vm);
        let Some(module) = is_script(d, i) else { continue };
        let src = d.attr(i, "src").map(str::trim).filter(|s| !s.is_empty()).is_some();
        if !src && d.content(i).len() == 0 { continue }
        if src || module { d.m(i).spent = true; page(vm).tasks.push_back(Task::Src(i, r)); continue }
        d.m(i).spent = true;
        let code = d.content(i).text();
        let u = world(vm).url.clone();
        run_script(vm, i, &code, &u);
    }
    Ok(())
}
/// Ejecuta un script y dice si ha acabado bien.
fn run_script(vm: &mut Vm, i: N, code: &str, file: &str) -> bool {
    if world(vm).mute || world(vm).dead { return false }
    let old = std::mem::replace(&mut world(vm).current, Some(i));
    let r = vm.eval_script(code, file);
    world(vm).current = old;
    finish(vm, r.map(|_| ()))
}
fn finish(vm: &mut Vm, r: Res<()>) -> bool {
    match r {
        Ok(()) => true,
        Err(Err::Throw(e)) => { if vm.missing.is_some() { let t = vm.describe(&e); vm.remark("fallo", &t) } vm.nest += 1; let held = vm.held.len(); vm.held.push(e.clone()); let f = helper(vm, vm.realm, "report"); if let Ok(f) = f { let _ = vm.call(&f, &Undef, &[e]); } vm.held.truncate(held); vm.nest -= 1; false }
        Err(Err::Stop(m)) => { note(vm, m.to_owned()); vm.jobs.clear(); page(vm).failed = true; false }
        Err(_) => false,
    }
}
fn url_of(vm: &mut Vm, i: N, k: &str) -> Option<String> {
    let d = dom(vm);
    let s = d.attr(i, k)?.trim().to_owned();
    let doc = d.n(i).doc;
    let base = base_of(vm, doc);
    Url::parse(&s, Some(&base)).map(|u| u.text())
}
fn base_of(vm: &mut Vm, doc: N) -> String {
    let u = page(vm).worlds.iter().find(|w| w.doc == doc).map(|w| w.url.clone()).unwrap_or("about:blank".into());
    let d = dom(vm);
    let mut at = Some(doc);
    while let Some(i) = at { let n = d.n(i); if &*n.name == "base" { if let Some(h) = d.attr(i, "href") { if let Some(b) = Url::parse(h, Some(&u)) { return b.text() } } } if &*n.name == "body" { break } at = d.after(i, doc) }
    u
}
fn write(vm: &mut Vm, html: &str) -> Res<()> {
    let Some(cur) = world(vm).current else { return Ok(()) };
    let r = vm.realm;
    let _ = r;
    let d = dom(vm);
    let Some((up, _)) = d.place(cur) else { return Ok(()) };
    let doc = d.n(cur).doc;
    let list = d.fragment(html, doc, "body", false);
    // Detrás del script que escribe, en el orden en que escribe.
    let mut after = cur;
    while let Some((u, p)) = d.place(after) { let Some(n) = d.n(u).kids.get(p + 1).copied() else { break }; if d.attr(n, "data-toby-escrito").is_some() { after = n } else { break } }
    let next = d.place(after).and_then(|(u, p)| d.n(u).kids.get(p + 1).copied());
    let mut fresh = vec![];
    for i in list { let mut w = vec![i]; while let Some(k) = w.pop() { d.m(k).spent = false; w.extend(d.n(k).kids.iter().copied()) } d.insert(up, i, next); fresh.push(i) }
    for i in fresh { arrived(vm, i)? }
    Ok(())
}

fn lonely(vm: &mut Vm) -> String { let p = page(vm); p.next_port += 1; format!("opaco {}", p.next_port) }
/// Qué puede hacer un documento según su dirección y el marco donde está.
fn place_of(vm: &mut Vm, url: &str, host: Option<N>) -> World {
    let mut w = World { url: url.to_owned(), phase: "loading", host, ..World::default() };
    let own = net::origin(url);
    if let Some(h) = host {
        let d = dom(vm).n(h).doc;
        let up = doc_realm(vm, d) as usize;
        // Uno vacío o escrito en la propia página es de quien lo pone.
        if url.starts_with("about:") { let u = &page(vm).worlds[up]; (w.origin, w.opaque) = (u.origin.clone(), u.opaque) }
        else { w.opaque = own.is_none(); w.origin = own.unwrap_or_default() }
        if let Some(s) = dom(vm).attr(h, "sandbox") { let s = s.to_ascii_lowercase(); let has = |k: &str| s.split_ascii_whitespace().any(|x| x == k); w.mute = !has("allow-scripts"); w.opaque |= !has("allow-same-origin") }
        w.size = frame_size(vm, h);
        w.told = w.size;
        if w.opaque && (w.origin.is_empty() || dom(vm).attr(h, "sandbox").is_some()) { w.origin = lonely(vm) }
    } else { w.opaque = own.is_none(); w.origin = match own { Some(o) => o, None => lonely(vm) }; w.size = page(vm).view; }
    w
}
/// Lo que mide la caja de un marco; antes de colocarla, lo que pide.
fn frame_size(vm: &mut Vm, n: N) -> (f32, f32) {
    let doc = dom(vm).n(n).doc;
    let up = doc_realm(vm, doc);
    if let Some(r) = page(vm).worlds[up as usize].rects.get(&n) { if r[2] >= 1.0 && r[3] >= 1.0 { return (r[2], r[3]) } }
    let d = dom(vm);
    let side = |k: &str, usual: f32| d.attr(n, "style").and_then(|s| s.split(';').filter_map(|p| p.split_once(':')).find(|p| p.0.trim().eq_ignore_ascii_case(k)).and_then(|p| p.1.trim().strip_suffix("px")?.parse().ok())).or_else(|| d.attr(n, k).and_then(|v| v.trim().trim_end_matches("px").parse().ok())).filter(|v: &f32| *v >= 1.0).unwrap_or(usual);
    (side("width", 300.0), side("height", 150.0))
}
fn new_world(vm: &mut Vm, doc: N, url: &str, host_el: Option<N>, quirks: bool) -> u16 {
    let w = World { doc, quirks, ..place_of(vm, url, host_el) };
    open_world(vm, w)
}
fn open_world(vm: &mut Vm, w: World) -> u16 {
    let (doc, host_el, inside) = (w.doc, w.host, w.owner.is_none());
    let r = super::lib::realm(vm);
    let d = data(vm);
    if (r as usize) < d.protos.len() {
        (d.protos[r as usize], d.bases[r as usize]) = (HashMap::new(), [None; 12]);
        page(vm).worlds[r as usize] = w;
    } else {
        d.protos.push(HashMap::new());
        d.bases.push([None; 12]);
        page(vm).worlds.push(w);
    }
    if let Some(e) = host_el {
        // Lo que hubiera antes en el marco se para.
        if let Some(old) = page(vm).frames.insert(e, r) { stop_world(vm, old) }
        dom(vm).m(e).inner = Some(doc);
        dom(vm).edit_all();
    }
    with(vm, r, |vm| {
        vm.nest += 1;
        let Obj(h) = vm.realms[r as usize].helpers.clone() else { return };
        let _ = doc;
        dom::install(vm, h);
        host(vm, h);
        let run = vm.load(include_str!("dom.js"), "dom", Mode::Lib).and_then(|code| { let f = vm.run_code(code, None, None)?; vm.call(&f, &Undef, &[Obj(h)]) });
        if let Err(Err::Throw(e)) = run { let t = vm.describe(&e); note(vm, format!("error: dom.js {t}")); if cfg!(test) { panic!("dom.js: {t}") } }
        let me = vm.realms[r as usize].global;
        if !inside { vm.nest -= 1; if vm.nest == 0 { vm.held.clear() } return }
        let up = window_parent(vm, r);
        let pid = window_id(vm, up);
        let (parent, top) = (window_for(vm, pid).unwrap_or(Null), window_for(vm, TOP).unwrap_or(Null));
        let el = match host_el { Some(e) if same(vm, up) => with(vm, up, |vm| wrap(vm, e)), _ => Null };
        let name = match host_el { Some(e) => dom(vm).attr(e, "name").map(str::to_owned).unwrap_or_default(), None => page(vm).seat.name.clone() };
        for (k, v) in [("parent", parent), ("top", top), ("frameElement", el), ("name", js(&name))] { vm.put(me, k, v) }
        vm.nest -= 1;
        if vm.nest == 0 { vm.held.clear() }
    });
    if host_el.is_some() { let up = window_parent(vm, r); name_frames(vm, up) }
    r
}
fn stop_world(vm: &mut Vm, r: u16) {
    let p = page(vm);
    p.worlds[r as usize].dead = true;
    p.ended = true;
    p.timers.retain(|t| t.realm != r);
    p.calls.retain(|_, c| c.1 != r);
    let doc = p.worlds[r as usize].doc;
    let d = dom(vm);
    let old: Vec<N> = d.drawn.keys().copied().filter(|n| d.n(*n).doc == doc).collect();
    for n in old { if let Some(id) = d.drawn.remove(&n) { d.easels.remove(&id); } }
}
/// `window[0]`, `window.nombre` y `window.length` llevan a los marcos.
fn name_frames(vm: &mut Vm, r: u16) {
    let list = frames_in(vm, r);
    let me = vm.realms[r as usize].global;
    with(vm, r, |vm| {
        vm.put(me, "length", Num(list.len() as f64));
        for (i, n) in list.into_iter().enumerate() {
            if window_realm(vm, n).is_none() { continue }
            let Ok(w) = window_for(vm, n) else { continue };
            vm.put(me, &i.to_string(), w.clone());
            let Some(name) = dom(vm).attr(n, "name").filter(|s| !s.is_empty()).map(str::to_owned) else { continue };
            let k = vm.names.of(&name);
            // Una variable de la página con ese nombre manda; otro marco, no.
            let free = vm.r(me).props.get(k).is_none_or(|p| p.flags & E == 0 && p.flags & C != 0 && matches!(p.val, Obj(_)));
            if free && vm.realms[r as usize].lex.get(&k).is_none() { vm.o(me).props.put(k, w, W | C) }
        }
    });
}
/// La ventana de un marco; si aún no tiene, se le hace una vacía.
fn frame_window(vm: &mut Vm, n: N) -> Res {
    if page(vm).frames.contains_key(&n) { return window_for(vm, n) }
    if !dom(vm).connected(n) { return Ok(Null) }
    let src = dom(vm).attr(n, "src").unwrap_or("").trim().to_owned();
    if !src.is_empty() && !src.starts_with("about:") && !src.starts_with("javascript:") && dom(vm).attr(n, "srcdoc").is_none() {
        let u = url_of(vm, n, "src").unwrap_or_default();
        let w = world(vm);
        if w.opaque || net::origin(&u).as_ref() != Some(&w.origin) { let f = helper(vm, vm.realm, "far")?; return vm.call(&f, &Undef, &[Num(n as f64)]) }
    }
    if crowded(vm) { return Ok(Null) }
    let doc = dom(vm).document(&crate::web::parse_document(""));
    let r = new_world(vm, doc, "about:blank", Some(n), true);
    page(vm).worlds[r as usize].phase = "complete";
    window_for(vm, n)
}

fn load_frame(vm: &mut Vm, n: N, html: &str, url: &str) {
    // Un marco dentro de sí mismo no puede seguir para siempre.
    let (mut deep, mut at) = (0, Some(n));
    while let Some(h) = at { deep += 1; let d = dom(vm).n(h).doc; let r = doc_realm(vm, d); at = page(vm).worlds[r as usize].host }
    if crowded(vm) || deep > 5 { return note(vm, "marcos: demasiados".into()) }
    let doc = dom(vm).document(&crate::web::parse_noted(html));
    let r = new_world(vm, doc, url, Some(n), crate::web::quirky(html));
    if std::env::var_os("TOBY_REGISTRO").is_some() { let z = page(vm).worlds[r as usize].size; eprintln!("  [marco] n{n} {}x{}, {} bytes, sandbox {:?}: {}", z.0, z.1, html.len(), dom(vm).attr(n, "sandbox"), url.chars().take(160).collect::<String>()) }
    let inner = frames_in(vm, r);
    with(vm, r, |vm| { let mut all = vec![]; let n = run_all(vm, r, &mut all); if std::env::var_os("TOBY_REGISTRO").is_some() { eprintln!("  [marco] n{n}: {} de {n} scripts", all.iter().filter(|d| d.1).count()) } ready(vm, r, true) });
    for i in inner { if !page(vm).frames.contains_key(&i) { page(vm).tasks.push_back(Task::Frame(i, r)) } }
    loaded(vm, n);
}
/// Documentos de los marcos que están en la página, los de fuera primero.
fn frame_views(vm: &mut Vm) -> Vec<FrameView> {
    let mut out = vec![];
    for r in 1..page(vm).worlds.len() {
        let w = &page(vm).worlds[r];
        let (Some(h), false) = (w.host, w.dead) else { continue };
        let (doc, base, size, quirks) = (w.doc, w.url.clone(), w.size, w.quirks);
        if !dom(vm).connected(h) { continue }
        let state = dom(vm).state(doc) + dom(vm).painted;
        if let Some(tree) = dom(vm).export(doc) { let still = dom(vm).attr(h, "scrolling").is_some_and(|v| v.eq_ignore_ascii_case("no")); out.push(FrameView { handle: dom::handle(h), state, tree, base, size, quirks, still }) }
    }
    out
}
/// Trae el documento de un marco, si su sitio deja que lo enseñen estos otros.
fn fetch_frame(u: &str, from: &str, over: &[Option<String>], body: Option<(String, Vec<u8>)>) -> Option<(String, String)> {
    if u.starts_with("data:") { let html = u[5..].to_ascii_lowercase().starts_with("text/html"); return fetch(u).map(|t| (u.to_owned(), if html { t } else { plain(&t) })) }
    if from.starts_with("https:") && !u.starts_with("https:") { return None }
    let mut headers = vec![("Accept".to_owned(), "text/html,application/xhtml+xml,*/*;q=0.8".to_owned())];
    let post = body.map(|(k, b)| { headers.push(("Content-Type".into(), k)); b });
    let r = crate::android::exchange(&NetAsk { method: if post.is_some() { "POST" } else { "GET" }.into(), url: u.to_owned(), headers, body: post, cookies: true, from: from.to_owned(), frame: true }).ok()?;
    let get = |k: &str| r.headers.iter().filter(|h| h.0.eq_ignore_ascii_case(k)).map(|h| h.1.as_str()).collect::<Vec<_>>();
    if !may_frame(&r.url, &get("x-frame-options"), &get("content-security-policy"), over) { return None }
    let kind = get("content-type").last().copied().unwrap_or("").to_owned();
    let low = kind.to_ascii_lowercase();
    if low.starts_with("image/") { return Some((r.url.clone(), format!("<!doctype html><body style='margin:0'><img src=\"{}\">", r.url.replace('"', "%22")))) }
    let text = crate::web::decode_html(&r.body, &kind);
    Some((r.url, if low.is_empty() || low.contains("html") { text } else { plain(&text) }))
}
fn plain(t: &str) -> String { format!("<!doctype html><pre>{}</pre>", t.replace('&', "&amp;").replace('<', "&lt;")) }
/// `over` son los sitios que lo tienen dentro, de cerca a lejos.
fn may_frame(url: &str, xfo: &[&str], csp: &[&str], over: &[Option<String>]) -> bool {
    let own = net::origin(url);
    let lists: Vec<&str> = csp.iter().flat_map(|c| c.split([';', ','])).map(str::trim).filter(|d| d.to_ascii_lowercase().starts_with("frame-ancestors")).collect();
    if !lists.is_empty() {
        return lists.iter().all(|l| over.iter().all(|o| l.split_ascii_whitespace().skip(1).any(|s| {
            let Some(o) = o else { return false };
            let s = s.trim_end_matches('/').to_ascii_lowercase();
            let Some((scheme, host)) = o.split_once("://") else { return false };
            if s == "*" { return true }
            if s == "'self'" { return own.as_deref() == Some(o) }
            if let Some(only) = s.strip_suffix(':') { return only == scheme }
            let (want, name) = match s.split_once("://") { Some((a, b)) => (Some(a), b), None => (None, s.as_str()) };
            let name = name.split('/').next().unwrap_or("");
            want.is_none_or(|w| w == scheme || w == "http" && scheme == "https") && match name.strip_prefix("*.") { Some(end) => host.strip_suffix(end).is_some_and(|h| h.ends_with('.')), None => name.trim_end_matches(":*") == host.split(':').next().unwrap_or("") || name == host }
        })));
    }
    xfo.iter().flat_map(|x| x.split(',')).all(|x| match x.trim().to_ascii_lowercase().as_str() { "deny" => false, "sameorigin" => over.iter().all(|o| o.is_some() && *o == own), _ => true })
}
fn worker_came(vm: &mut Vm, r: u16, id: u64, u: &str, code: Option<String>) {
    if page(vm).worlds[r as usize].dead { return }
    let owner = page(vm).worlds[r as usize].owner.unwrap_or(0);
    let ok = match code { Some(c) => with(vm, r, |vm| { let x = vm.eval_script(&c, u).map(|_| ()); let ok = finish(vm, x); let x = helper(vm, r, "workerReady").and_then(|f| vm.call(&f, &Undef, &[])).map(|_| ()); finish(vm, x); ok }), None => { note(vm, format!("worker sin descargar: {u}")); false } };
    if !ok { with(vm, owner, |vm| { let x = helper(vm, owner, "workerFailed").and_then(|f| vm.call(&f, &Undef, &[Num(id as f64)])).map(|_| ()); finish(vm, x); }) }
}
fn frame_came(vm: &mut Vm, n: N, u: String, got: Option<(String, String)>) {
    if !dom(vm).connected(n) { return }
    match got { Some((at, t)) => load_frame(vm, n, &t, &at), None => { note(vm, format!("marco sin abrir: {u}")); loaded(vm, n) } }
}
fn loaded(vm: &mut Vm, n: N) {
    let doc = dom(vm).n(n).doc;
    let r = page(vm).worlds.iter().position(|w| w.doc == doc).unwrap_or(0) as u16;
    with(vm, r, |vm| { fire(vm, n, "load") });
}
fn fire(vm: &mut Vm, n: N, what: &str) { let el = wrap(vm, n); let r = helper(vm, vm.realm, "fire").and_then(|f| vm.call(&f, &Undef, &[el, js(what)]).map(|_| ())); finish(vm, r); }

/// Trabajo que se hace fuera del script que lo ha pedido.
fn do_task(vm: &mut Vm, t: Task) {
    let post = page(vm).post.clone().filter(|_| page(vm).live);
    match t {
        Task::Src(n, r) => with(vm, r, |vm| {
            if is_script(dom(vm), n) == Some(true) {
                let base = { let d = dom(vm).n(n).doc; base_of(vm, d) };
                let (key, text) = match url_of(vm, n, "src") { Some(u) => (u, None), None => (format!("{base}#guion-{n}"), Some(dom(vm).content(n).text())) };
                let known = page(vm).modules.entry(r).or_default().clone();
                let ask = (key.clone(), base, text);
                return match post { Some(p) => { std::thread::spawn(move || { let _ = p.send(Msg::Modules(r, Some(n), 0, key, loader::crawl(vec![ask], &known))); }); } None => { let l = loader::crawl(vec![ask], &known); modules_came(vm, Some(n), 0, &key, l) } };
            }
            let src = url_of(vm, n, "src");
            let base = { let d = dom(vm).n(n).doc; base_of(vm, d) };
            let name = src.clone().unwrap_or(base.clone());
            let get = move || src.as_deref().and_then(fetch);
            if post.is_some() && page(vm).ordered.contains(&n) { page(vm).line.push((n, r, None)) }
            match post { Some(p) => { std::thread::spawn(move || { let _ = p.send(Msg::Script(n, r, name, get())); }); } None => { let code = match page(vm).early.remove(&name) { Some(c) => c, None => get() }; script_came(vm, n, &name, code) } }
        }),
        Task::Link(n, r) => with(vm, r, |vm| {
            let u = url_of(vm, n, "href");
            if let Some(p) = post { std::thread::spawn(move || { let ok = u.as_deref().and_then(fetch).is_some(); let _ = p.send(Msg::Link(n, r, ok)); }); return }
            // Antes de que la página esté viva se traen todos de una vez.
            let mut all = vec![(n, r, u)];
            let rest: Vec<(N, u16)> = page(vm).tasks.iter().filter_map(|t| match t { Task::Link(n, r) => Some((*n, *r)), _ => None }).collect();
            page(vm).tasks.retain(|t| !matches!(t, Task::Link(..)));
            for (n, r) in rest { let u = with(vm, r, |vm| url_of(vm, n, "href")); all.push((n, r, u)) }
            let got = fetch_all(&all.iter().map(|l| l.2.clone().unwrap_or_default()).collect::<Vec<_>>());
            for ((n, r, _), t) in all.iter().zip(got) { with(vm, *r, |vm| fire(vm, *n, if t.is_some() { "load" } else { "error" })) }
        }),
        Task::Frame(n, r) => with(vm, r, |vm| {
            if world(vm).dead { return }
            let d = dom(vm);
            if !d.connected(n) { return }
            if let Some(s) = d.attr(n, "srcdoc").map(str::to_owned) { return load_frame(vm, n, &s, "about:srcdoc") }
            let src = d.attr(n, "src").unwrap_or("").trim().to_owned();
            if src.is_empty() || src.starts_with("about:") || src.starts_with("javascript:") {
                // Quien lo ha puesto puede haber escrito ya en él.
                let _ = frame_window(vm, n);
                return loaded(vm, n);
            }
            if let Some(u) = url_of(vm, n, "src") { page(vm).tasks.push_front(Task::Go(n, u, None)) }
        }),
        Task::Go(n, u, body) => {
            if !dom(vm).connected(n) { return }
            let d = dom(vm).n(n).doc;
            let up = doc_realm(vm, d);
            // Solo cambia lo de detrás de la almohadilla: no se carga otra vez.
            if let Some(r) = page(vm).frames.get(&n).copied().filter(|_| body.is_none()) {
                let w = &mut page(vm).worlds[r as usize];
                if let Some((a, _)) = u.split_once('#') { if w.url.split('#').next() == Some(a) && !w.dead { w.url = u; return } }
            }
            let (mut over, mut r) = (vec![], up);
            loop { let w = &page(vm).worlds[r as usize]; over.push((!w.opaque).then(|| w.origin.clone())); if w.host.is_none() { break } r = window_parent(vm, r) }
            let mut from = page(vm).worlds[up as usize].url.clone();
            if from.starts_with("about:") { from = page(vm).worlds[0].url.clone() }
            match post {
                Some(p) => { std::thread::spawn(move || { let (at, t) = match fetch_frame(&u, &from, &over, body) { Some((at, t)) => (at, Some(t)), None => (u, None) }; let _ = p.send(Msg::Frame(n, up, at, t)); }); }
                None => { let got = fetch_frame(&u, &from, &over, body); frame_came(vm, n, u, got) }
            }
        }
        Task::Worker(r, id, u, text) => match (post, text) {
            (Some(p), None) => { std::thread::spawn(move || { let t = fetch(&u); let _ = p.send(Msg::Worker(r, id, u, t)); }); }
            (_, text) => { let t = text.or_else(|| fetch(&u)); worker_came(vm, r, id, &u, t) }
        },
        Task::Load(r, key, id) => with(vm, r, |vm| {
            let known = page(vm).modules.entry(r).or_default().clone();
            if known.has(&key) { return modules_came(vm, None, id, &key, vec![]) }
            let ask = (key.clone(), key.clone(), None);
            match post { Some(p) => { std::thread::spawn(move || { let _ = p.send(Msg::Modules(r, None, id, key, loader::crawl(vec![ask], &known))); }); } None => { let l = loader::crawl(vec![ask], &known); modules_came(vm, None, id, &key, l) } }
        }),
        Task::Image(n, r) => with(vm, r, |vm| {
            // Las que están en la página las carga quien la dibuja.
            if dom(vm).connected(n) && page(vm).live { return }
            let Some(u) = url_of(vm, n, "src") else { return };
            if let Some(p) = post { std::thread::spawn(move || { let s = if u.starts_with("http") { crate::android::http_request("GET", &u, &[], b"", true, 5000, 20000).ok().filter(|r| (200..300).contains(&(r.status as i32))).map(|r| r.body) } else { u.split_once(";base64,").and_then(|(_, b)| unb64(b)) }.and_then(|b| picture_size(&b)).unwrap_or((0, 0)); let _ = p.send(Msg::Image(n, s.0, s.1)); }); }
        }),
    }
}
pub fn fetch(u: &str) -> Option<String> {
    if let Some(d) = u.strip_prefix("data:") { let (m, b) = d.split_once(',')?; let b = super::page::decode_percent(b); return Some(if m.ends_with(";base64") { String::from_utf8_lossy(&unb64(&String::from_utf8_lossy(&b))?).into_owned() } else { String::from_utf8_lossy(&b).into_owned() }) }
    if !(u.starts_with("https://") || u.starts_with("http://")) || u.chars().any(|c| c.is_control() || c == '\\') { return None }
    let r = crate::android::http_request("GET", u, &[], b"", true, 5000, 20000).ok()?;
    ((200..300).contains(&(r.status as i32)) && r.body.len() <= 40_000_000).then(|| { let b = r.body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&r.body); String::from_utf8_lossy(b).into_owned() })
}
fn decode_percent(s: &str) -> Vec<u8> { let b = s.as_bytes(); let (mut o, mut i) = (vec![], 0); while i < b.len() { if b[i] == b'%' { if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) { o.push(v); i += 3; continue } } o.push(b[i]); i += 1 } o }
/// Ha llegado un script: si va en fila, espera a los que se pusieron antes.
fn in_line(vm: &mut Vm, n: N, r: u16, name: String, code: Option<String>) {
    let Some(at) = page(vm).line.iter().position(|l| l.0 == n && l.2.is_none()) else { return with(vm, r, |vm| script_came(vm, n, &name, code)) };
    page(vm).line[at].2 = Some((name, code));
    loop {
        let line = &mut page(vm).line;
        let Some(at) = line.iter().position(|l| l.1 == r) else { return };
        if line[at].2.is_none() { return }
        let (n, _, got) = line.remove(at);
        if let Some((name, code)) = got { budget(vm); with(vm, r, |vm| script_came(vm, n, &name, code)); jobs_all(vm) }
    }
}
fn script_came(vm: &mut Vm, n: N, name: &str, code: Option<String>) {
    if std::env::var_os("TOBY_REGISTRO").is_some() { eprintln!("  [script] {} {}", code.as_ref().map_or(0, |c| c.len()), name.chars().take(3000).collect::<String>()) }
    let ok = code.is_some();
    diary_file(name, ok);
    if let Some(c) = code { run_script(vm, n, &c, name); } else { note(vm, format!("script sin descargar: {name}")) }
    fire(vm, n, if ok { "load" } else { "error" });
}

/// Han llegado módulos: se preparan y sigue quien los esperaba.
fn modules_came(vm: &mut Vm, n: Option<N>, call: u32, key: &str, found: Vec<loader::Found>) {
    loader::define(vm, found);
    let r = vm.realm;
    if let Some(n) = n { let ok = page(vm).modules.entry(r).or_default().fine(key); start(vm, key); fire(vm, n, if ok { "load" } else { "error" }); }
    else if let Some((f, realm)) = page(vm).calls.remove(&call) { with(vm, realm, |vm| { let r = vm.call(&f, &Undef, &[]).map(|_| ()); finish(vm, r); }) }
}
fn start(vm: &mut Vm, key: &str) -> bool { let r = helper(vm, vm.realm, "start").and_then(|f| vm.call(&f, &Undef, &[js(key)])).map(|_| ()); finish(vm, r) }
/// `<script type=importmap>`: qué dirección corresponde a cada nombre.
fn import_maps(vm: &mut Vm, doc: N) {
    let d = dom(vm);
    let mut list = vec![];
    let mut at = Some(doc);
    while let Some(i) = at { if &*d.n(i).name == "script" && d.attr(i, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("importmap")) { list.push(d.content(i).text()) } at = d.after(i, doc) }
    let base = base_of(vm, doc);
    for t in list { let r = loader::map(vm, &t, &base); finish(vm, r); }
}

/// Todos los scripts de un documento, en el orden que manda el estándar.
fn run_all(vm: &mut Vm, r: u16, done: &mut Vec<(usize, bool)>) -> usize {
    if page(vm).worlds[r as usize].mute { return 0 }
    let doc = page(vm).worlds[r as usize].doc;
    let mut list = vec![];
    let d = dom(vm);
    let mut at = Some(doc);
    while let Some(i) = at { if !d.n(i).spent { if let Some(m) = is_script(d, i) { let mut u = d.n(i).up; let mut off = false; while let Some(x) = u { off |= &*d.n(x).name == "noscript"; u = d.n(x).up } if !off && !(d.attr(i, "nomodule").is_some() && !m) { list.push((i, m)) } } } at = d.after(i, doc) }
    let total = list.len();
    // Se descargan todos a la vez; se ejecutan en su orden.
    import_maps(vm, doc);
    let base = base_of(vm, doc);
    let jobs: Vec<(usize, String)> = list.iter().enumerate().filter(|(_, (_, m))| !m).filter_map(|(k, (i, _))| Some((k, url_of(vm, *i, "src")?))).collect();
    // Los módulos, con todo lo que piden.
    let mut keys: HashMap<usize, String> = HashMap::new();
    let mut asks = vec![];
    for (k, (i, m)) in list.iter().enumerate() { if *m { let (key, text) = match url_of(vm, *i, "src") { Some(u) => (u, None), None => (format!("{base}#guion-{i}"), Some(dom(vm).content(*i).text())) }; keys.insert(k, key.clone()); asks.push((key, base.clone(), text)) } }
    if jobs.len() > 1 { crate::android::warm(&jobs.iter().map(|j| j.1.clone()).collect::<Vec<_>>()) }
    let known = page(vm).modules.entry(r).or_default().clone();
    let crawl = (!asks.is_empty()).then(|| std::thread::spawn(move || loader::crawl(asks, &known)));
    let mut texts: HashMap<usize, Option<String>> = HashMap::new();
    if !jobs.is_empty() {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let out = std::sync::Mutex::new(vec![]);
        std::thread::scope(|s| { for _ in 0..jobs.len().min(8) { s.spawn(|| while let Some((k, u)) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) { let t = fetch(u); if let Ok(mut o) = out.lock() { o.push((*k, t)) } }); } });
        texts.extend(out.into_inner().unwrap_or_default());
    }
    if let Some(found) = crawl.and_then(|c| c.join().ok()) { budget(vm); loader::define(vm, found) }
    let late = |vm: &mut Vm, k: usize| -> bool { let (i, m) = list[k]; let d = dom(vm); m || d.attr(i, "src").is_some() && (d.attr(i, "defer").is_some() || d.attr(i, "async").is_some()) };
    let mut order: Vec<usize> = (0..total).filter(|k| !late(vm, *k)).collect();
    order.extend((0..total).filter(|k| late(vm, *k)));
    for k in order {
        let (i, m) = list[k];
        if dom(vm).n(i).spent || !dom(vm).connected(i) { continue }
        dom(vm).m(i).spent = true;
        budget(vm);
        let ext = dom(vm).attr(i, "src").is_some_and(|s| !s.trim().is_empty());
        let file = if ext { url_of(vm, i, "src").unwrap_or_default() } else { page(vm).worlds[r as usize].url.clone() };
        page(vm).failed = false;
        let ok = if m {
            let key = keys.remove(&k).unwrap_or_default();
            let got = page(vm).modules.entry(r).or_default().fine(&key);
            let ok = start(vm, &key);
            if ext { fire(vm, i, if got { "load" } else { "error" }) }
            ok
        } else if ext {
            match texts.remove(&k).flatten() { Some(c) => { let ok = run_script(vm, i, &c, &file); if ext { fire(vm, i, "load") } ok } None => { note(vm, format!("script sin descargar: {file}")); if ext { fire(vm, i, "error") } false } }
        } else { let c = dom(vm).content(i).text(); run_script(vm, i, &c, &file) };
        jobs_all(vm);
        done.push((k + 1, ok && !page(vm).failed));
    }
    total
}
fn budget(vm: &mut Vm) { page(vm).laying = Duration::ZERO; vm.steps = STEPS; vm.until = Instant::now() + Duration::from_secs(if page(vm).live { 20 } else { 60 }) }
/// Promesas y avisos de cambios, hasta que no quede nada.
fn jobs_all(vm: &mut Vm) {
    for _ in 0..200_000 {
        match vm.job() { Ok(true) => {} Ok(false) => { if vm.jobs.is_empty() && !settle(vm) { break } if vm.jobs.is_empty() { break } } Err(e) => { finish(vm, Err(e)); } }
    }
    for p in std::mem::take(&mut vm.lost) {
        let Class::Promise(x) = &vm.r(p).class else { continue };
        let State::Bad(e) = &x.state else { continue };
        let e = e.clone();
        // Se avisa en el mundo de la promesa, no en otro.
        let up = vm.r(p).proto;
        let at = vm.realms.iter().position(|r| Some(r.protos[super::vm::p::Promise]) == up).unwrap_or(vm.realm as usize) as u16;
        with(vm, at, |vm| { let r = helper(vm, at, "lost").and_then(|f| vm.call(&f, &Undef, &[Obj(p), e]).map(|_| ())); finish(vm, r); });
    }
}
fn settle(vm: &mut Vm) -> bool {
    if dom(vm).changes.is_empty() { return false }
    let mut any = false;
    let mut list: Vec<u16> = data(vm).watching.iter().copied().collect();
    list.sort_unstable();
    for r in list { with(vm, r, |vm| { let x = helper(vm, r, "settle").and_then(|f| vm.call(&f, &Undef, &[])); match x { Ok(v) => any |= v.truth(), Err(e) => { finish(vm, Err(e)); } } }) }
    // Lo que nadie miraba en su documento no se guarda.
    let docs: Vec<N> = data(vm).watching.iter().copied().collect::<Vec<_>>().into_iter().map(|r| page(vm).worlds[r as usize].doc).collect();
    let d = dom(vm);
    let left = std::mem::take(&mut d.changes);
    d.changes = left.into_iter().filter(|c| docs.contains(&d.n(c.on).doc)).collect();
    any
}
fn ready(vm: &mut Vm, r: u16, all: bool) {
    let say = |vm: &mut Vm, t: &str| { budget(vm); let x = helper(vm, r, "lifecycle").and_then(|f| vm.call(&f, &Undef, &[js(t)]).map(|_| ())); finish(vm, x); jobs_all(vm) };
    page(vm).worlds[r as usize].phase = "interactive";
    say(vm, "readystatechange");
    say(vm, "DOMContentLoaded");
    if !all { return }
    page(vm).worlds[r as usize].phase = "complete";
    say(vm, "readystatechange");
    say(vm, "load");
}
/// Un temporizador que ya toca. Falso si no hay ninguno antes de `limit`.
fn tick(vm: &mut Vm, limit: f64) -> bool {
    // Un marco que ya no está en la página no sigue contando.
    for r in 1..page(vm).worlds.len() { let w = &page(vm).worlds[r]; if let (Some(h), false) = (w.host, w.dead) { if !dom(vm).connected(h) { stop_world(vm, r as u16); page(vm).frames.remove(&h); let up = window_parent(vm, r as u16); let me = vm.realms[up as usize].global; for i in 0..60u32 { if vm.r(me).props.get(Key::at(i)).is_none() { break } vm.o(me).props.remove(Key::at(i)); } name_frames(vm, up) } } let w = &page(vm).worlds; if let (Some(o), false) = (w[r].owner, w[r].dead) { if w[o as usize].dead { stop_world(vm, r as u16) } } }
    let p = page(vm);
    let Some(k) = p.timers.iter().enumerate().filter(|(_, t)| t.at <= limit).min_by(|a, b| a.1.at.total_cmp(&b.1.at).then(a.1.seq.cmp(&b.1.seq))).map(|x| x.0) else { return false };
    let t = p.timers.remove(k);
    p.depth = t.depth;
    let now = clock(vm);
    if t.at > now { page(vm).skip += t.at - now }
    if let Some(ms) = t.every { let now = clock(vm); let p = page(vm); p.seq += 1; let seq = p.seq; p.timers.push(Timer { at: now + ms, seq, f: t.f.clone(), args: t.args.clone(), ..t }) }
    budget(vm);
    with(vm, t.realm, |vm| {
        let held = vm.held.len();
        vm.held.push(t.f.clone());
        vm.held.extend(t.args.iter().cloned());
        let g = Obj(vm.realms[t.realm as usize].global);
        let r = vm.call(&t.f, &g, &t.args).map(|_| ());
        vm.held.truncate(held);
        finish(vm, r);
        jobs_all(vm);
    });
    page(vm).depth = 0;
    true
}
fn tasks_all(vm: &mut Vm) {
    // Los scripts añadidos de golpe se piden en una tanda. Sin ventana no hay quien
    // avise de lo que llega: se espera a todos y se ejecutan en su orden.
    {
        let live = page(vm).live;
        let list: Vec<(N, u16)> = page(vm).tasks.iter().filter_map(|t| if let Task::Src(n, r) = t { Some((*n, *r)) } else { None }).collect();
        let mut urls = vec![];
        for (n, r) in list { if is_script(dom(vm), n) == Some(false) { if let Some(u) = with(vm, r, |vm| url_of(vm, n, "src")) { if !page(vm).early.contains_key(&u) && !urls.contains(&u) { urls.push(u) } } } }
        if live { if urls.len() > 1 { crate::android::warm(&urls) } } else if urls.len() > 1 { let got = fetch_all(&urls); page(vm).early.extend(urls.into_iter().zip(got)) }
    }
    for _ in 0..500 { let Some(t) = page(vm).tasks.pop_front() else { break }; budget(vm); do_task(vm, t); jobs_all(vm) }
}
/// Baja varias cosas a la vez, y las da en el mismo orden.
fn fetch_all(urls: &[String]) -> Vec<Option<String>> {
    crate::android::warm(urls);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = std::sync::Mutex::new(vec![None; urls.len()]);
    std::thread::scope(|s| for _ in 0..urls.len().min(8) { s.spawn(|| while let Some((i, u)) = { let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed); urls.get(i).map(|u| (i, u)) } { let t = fetch(u); if let Ok(mut o) = out.lock() { o[i] = t } }); });
    out.into_inner().unwrap_or_default()
}

fn roots(vm: &Vm, out: &mut Vec<Val>) {
    let Some(d) = vm.data.downcast_ref::<Data>() else { return };
    out.extend(d.dom.nodes.iter().filter_map(|n| n.wrap.map(Obj)));
    for p in &d.protos { out.extend(p.values().map(|i| Obj(*i))) }
    for b in &d.bases { out.extend(b.iter().flatten().map(|i| Obj(*i))) }
    if let Some(p) = d.more.downcast_ref::<Page>() {
        for t in &p.timers { out.push(t.f.clone()); out.extend(t.args.iter().cloned()) }
        out.extend(p.calls.values().map(|c| c.0.clone()));
    }
}

/// Limpieza a fondo: se van también los nodos que nadie puede volver a ver y
/// los mundos de los marcos cerrados, si nadie guarda nada suyo.
fn sweep(vm: &mut Vm) {
    // Los sitios libres se repiten una limpieza después: puede venir de camino
    // algo para quien los tenía.
    let old = std::mem::take(&mut page(vm).resting);
    vm.vacant.extend(old);
    let none = N::MAX;
    let ended: Vec<u16> = page(vm).worlds.iter().enumerate().filter(|(_, w)| w.dead && w.doc != none).map(|w| w.0 as u16).collect();
    let docs: Vec<N> = page(vm).worlds.iter().map(|w| w.doc).collect();
    let top = dom(vm).groups();
    let mut groups: HashMap<N, Vec<Id>> = HashMap::new();
    for (i, n) in dom(vm).nodes.iter().enumerate() { if let Some(w) = n.wrap { groups.entry(top[i]).or_default().push(w) } }
    // Lo que se usa sin pasar por ningún objeto.
    let mut native: Vec<N> = docs.iter().enumerate().filter(|(r, d)| **d != none && !ended.contains(&(*r as u16))).map(|x| *x.1).collect();
    native.extend(data(vm).focus);
    for c in &dom(vm).changes { native.push(c.on); native.extend(c.added.iter().chain(&c.gone).copied()); native.extend(c.prev.iter().chain(&c.next)) }
    let p = page(vm);
    native.extend(p.worlds.iter().filter(|w| !w.dead).filter_map(|w| w.host));
    native.extend(p.line.iter().map(|l| l.0));
    for t in &p.tasks { match t { Task::Frame(n, _) | Task::Link(n, _) | Task::Go(n, ..) | Task::Src(n, _) | Task::Image(n, _) => native.push(*n), Task::Load(..) | Task::Worker(..) => {} } }
    let alive = std::cell::RefCell::new(native.into_iter().map(|n| top[n as usize]).collect::<HashSet<N>>());
    let back = std::cell::RefCell::new(HashSet::<u16>::new());
    let mut more: Vec<Val> = alive.borrow().iter().filter_map(|t| groups.get(t)).flatten().map(|i| Obj(*i)).collect();
    let p = page(vm);
    for t in &p.timers { more.push(t.f.clone()); more.extend(t.args.iter().cloned()) }
    more.extend(p.calls.values().map(|c| c.0.clone()));
    for r in 0..docs.len() { if !ended.contains(&(r as u16)) { let d = data(vm); more.extend(d.protos[r].values().map(|i| Obj(*i))); more.extend(d.bases[r].iter().flatten().map(|i| Obj(*i))) } }
    vm.clean_with(&ended, more, |any, realms, marked, work| {
        let Some(d) = any.downcast_ref::<Data>() else { return false };
        let (mut alive, mut back, mut new) = (alive.borrow_mut(), back.borrow_mut(), false);
        for r in &ended {
            if back.contains(r) { continue }
            let w = &realms[*r as usize];
            let lives = alive.contains(&top[docs[*r as usize] as usize]) || marked(w.global) || w.protos.iter().any(|i| marked(*i)) || matches!(&w.helpers, Obj(h) if marked(*h)) || d.protos[*r as usize].values().chain(d.bases[*r as usize].iter().flatten()).any(|i| marked(*i));
            if !lives { continue }
            back.insert(*r);
            new = true;
            work.extend(Vm::whole(w));
            work.extend(d.protos[*r as usize].values().chain(d.bases[*r as usize].iter().flatten()).map(|i| Obj(*i)));
            let t = top[docs[*r as usize] as usize];
            if alive.insert(t) { work.extend(groups.get(&t).into_iter().flatten().map(|i| Obj(*i))) }
        }
        for (t, l) in &groups { if !alive.contains(t) && l.iter().any(|i| marked(*i)) { alive.insert(*t); new = true; work.extend(l.iter().map(|i| Obj(*i))) } }
        new
    });
    let (alive, back) = (alive.into_inner(), back.into_inner());
    for r in ended.into_iter().filter(|r| !back.contains(r)) {
        let global = vm.realms[0].global;
        vm.realms[r as usize] = super::vm::Realm { global, lex: Default::default(), protos: vm.realms[0].protos.clone(), walk_next: Undef, array_iter: Undef, eval: vm.realms[0].eval, helpers: Undef, tags: Default::default() };
        let d = data(vm);
        (d.protos[r as usize], d.bases[r as usize]) = (HashMap::new(), [None; 12]);
        d.watching.remove(&r);
        let p = page(vm);
        p.modules.remove(&r);
        p.worlds[r as usize] = World { doc: none, dead: true, ..World::default() };
        page(vm).resting.push(r);
    }
    let gone = dom(vm).bury(&top, |t| !alive.contains(&t));
    let p = page(vm);
    for n in &gone { p.scrolls.remove(n); p.ordered.remove(n); p.frames.remove(n); }
    let gone: HashSet<N> = gone.into_iter().collect();
    crate::web::forget(|h| dom::from_handle(h).is_some_and(|n| gone.contains(&n)));
    if std::env::var_os("TOBY_REGISTRO").is_some() { let left = page(vm).worlds.iter().filter(|w| w.doc != none).count(); for w in page(vm).worlds.iter().filter(|w| w.dead && w.doc != none) { eprintln!("  [limpieza] sigue vivo: {}", w.url) } eprintln!("  [limpieza] {} nodos fuera, {} dentro, {left} mundos, {} objetos", gone.len(), dom(vm).used(), vm.heap.count) }
}

// --- De fuera -------------------------------------------------------------

/// Ejecuta los scripts de una página. Si trae `live`, no vuelve hasta que se
/// cierra. Devuelve cuántos han acabado bien y cuántos hay.
#[allow(clippy::too_many_arguments)]
pub fn run(root: &mut Tree, title: &mut String, log: &mut Vec<String>, base: &str, effects: &mut ScriptEffects, viewport: (f32, f32), quirks: bool, live: Option<Live>, frames: &mut Vec<FrameView>) -> (usize, usize) {
    let Tree::Element(top) = &*root else { return (0, 0) };
    let mut vm = Vm::new_bare();
    vm.data = Box::new(Data { dom: Dom::default(), protos: vec![], bases: vec![], focus: None, paths: HashMap::new(), watching: HashSet::new(), doc_of: |vm| world(vm).doc, more: Box::new(Page { start: Some(Instant::now()), view: viewport, live: live.is_some(), post: live.as_ref().map(|l| l.post.clone()), seat: live.as_ref().map(|l| l.seat.clone()).unwrap_or_default(), updates: live.as_ref().map(|l| l.updates.clone()), ..Page::default() }) });
    vm.extra_roots = Some(roots);
    vm.named = Some(|vm, k| {
        if k.index().is_some() || vm.names.is_symbol(k) { return None }
        let name = vm.names.text(k);
        let w = world(vm);
        if w.owner.is_some() || name.is_empty() { return None }
        let doc = w.doc;
        dom(vm).by_id(doc, &name).map(|n| wrap(vm, n))
    });
    vm.importer = Some(|vm, v| { let d = world(vm).doc; let base = base_of(vm, d); let f = helper(vm, vm.realm, "load")?; vm.call(&f, &Undef, &[v, js(&base)]) });
    let doc = dom(&mut vm).document(top);
    let had = title.clone();
    new_world(&mut vm, doc, if base.is_empty() { "about:blank" } else { base }, None, quirks);
    let mut done = vec![];
    // Marcos que ya venían en la página.
    let inside = frames_in(&mut vm, 0);
    let total = run_all(&mut vm, 0, &mut done);
    for n in inside { page(&mut vm).tasks.push_back(Task::Frame(n, 0)) }
    ready(&mut vm, 0, true);
    tasks_all(&mut vm);
    let mut n = 0;
    let most = if live.is_some() { 1500 } else { 4096 };
    let stop = Instant::now() + Duration::from_secs(if live.is_some() { 6 } else { 60 });
    while n < most && Instant::now() < stop && tick(&mut vm, if live.is_some() { HORIZON } else { f64::INFINITY }) { n += 1; tasks_all(&mut vm); tidy(&mut vm) }
    let good: Vec<usize> = done.iter().filter(|d| d.1).map(|d| d.0).collect();
    page(&mut vm).size = (good.len(), total);
    let mut lines = std::mem::take(&mut page(&mut vm).log);
    lines.extend(good.iter().map(|n| format!("#{n} completed")));
    if let Some(l) = live {
        keep(&mut vm, l, lines, &had);
        return (good.len(), total);
    }
    log.append(&mut lines);
    *title = title_of(&mut vm, doc).unwrap_or(had);
    if let Some(t) = dom(&mut vm).export(doc) { *root = t }
    *frames = frame_views(&mut vm);
    let p = page(&mut vm);
    *effects = std::mem::take(&mut p.effects);
    effects.media_segments = std::mem::take(&mut p.segments);
    effects.navigation = effects.navigation.as_deref().and_then(|h| crate::web::same_origin_url(base, h));
    (good.len(), total)
}
fn title_of(vm: &mut Vm, doc: N) -> Option<String> { let d = dom(vm); let mut at = Some(doc); while let Some(i) = at { if &*d.n(i).name == "title" && !d.n(i).svg { return Some(d.content(i).text().split_whitespace().collect::<Vec<_>>().join(" ")) } at = d.after(i, doc) } None }

fn active(w: &World) -> bool { w.touched.is_some_and(|t| t.elapsed() < Duration::from_secs(5)) }

/// El gesto cuenta en la ventana, sus antecesoras y los marcos que contiene
/// de su mismo origen. Un marco ajeno no hereda el permiso de abrir ventanas.
fn activate(vm: &mut Vm, r: u16) {
    let now = Instant::now();
    let mark = |w: &mut World| { w.activated = true; w.touched = Some(now) };
    let mut at = r;
    loop {
        mark(&mut page(vm).worlds[at as usize]);
        if at == 0 { break }
        at = window_parent(vm, at);
    }
    for i in 1..page(vm).worlds.len() {
        let worlds = &page(vm).worlds;
        if worlds[i].dead || worlds[i].owner.is_some() || worlds[i].origin != worlds[r as usize].origin { continue }
        let mut at = i as u16;
        while at != 0 && at != r { at = window_parent(vm, at) }
        if at == r { mark(&mut page(vm).worlds[i]) }
    }
}

/// Cada suceso va al mundo del elemento donde ocurre, con sus coordenadas.
fn act(vm: &mut Vm, mut a: Act) -> Res<bool> {
    let on = match &a { Act::Click { target, .. } | Act::Down { target, .. } | Act::Up { target, .. } | Act::Enter { target, .. } | Act::Type { target, .. } | Act::Choose { target, .. } | Act::Hover { target, .. } | Act::Focus(target) | Act::Key { target: Some(target), .. } => dom::from_handle(target), Act::Blur | Act::Key { target: None, .. } => data(vm).focus, _ => None };
    let r = on.filter(|n| (*n as usize) < dom(vm).nodes.len()).map_or(0, |n| { let d = dom(vm).n(n).doc; doc_realm(vm, d) });
    if r != 0 { if let Act::Click { at, .. } | Act::Down { at, .. } | Act::Up { at, .. } | Act::Hover { at, .. } = &mut a { let y = with(vm, 0, scroll_y); let (l, t) = corner(vm, r); *at = (at.0 - l as f32, at.1 + (y - t) as f32) } }
    match a {
        Act::Window(Word::Say { to, from, origin, aim, text }) => {
            let w = page(vm).worlds.get(to.realm as usize).filter(|w| !w.dead).map(|w| if w.opaque { "null".to_owned() } else { w.origin.clone() });
            // Solo se entrega si aquí está el sitio al que iba dirigido.
            let Some(here) = w.filter(|h| aim == "*" || *h == aim) else { note(vm, format!("mensaje de otra ventana sin entregar: era para {aim}")); return Ok(true) };
            let _ = here;
            return with(vm, to.realm, |vm| { let f = helper(vm, to.realm, "heard")?; vm.call(&f, &Undef, &[Num(from.number()), js(&origin), js(&text)]).map(|_| true) });
        }
        Act::Window(Word::Call { to, from, origin, name, text }) => {
            if !page(vm).worlds.get(to.realm as usize).is_some_and(|w| !w.dead && !w.opaque && w.origin == origin) { return Ok(true) }
            return with(vm, to.realm, |vm| { let f = helper(vm, to.realm, "called")?; vm.call(&f, &Undef, &[Num(from.number()), js(&name), js(&text)]).map(|_| true) });
        }
        Act::Bones(to) => {
            let doc = page(vm).worlds[0].doc;
            let mut s = String::from("<!doctype html>");
            dom(vm).bones(doc, &mut s);
            let _ = std::fs::write(to, s);
            return Ok(true);
        }
        Act::Window(_) => return Ok(true),
        Act::Other(to, who, url) => {
            if !page(vm).worlds.get(to.realm as usize).is_some_and(|w| !w.dead) { return Ok(true) }
            return with(vm, to.realm, |vm| { let f = helper(vm, to.realm, "other")?; vm.call(&f, &Undef, &[Num(who.number()), url.map_or(Null, |u| js(&u))]).map(|_| true) });
        }
        _ => {}
    }
    page(vm).gesture = matches!(a, Act::Click { .. } | Act::Down { .. } | Act::Enter { .. } | Act::Type { .. } | Act::Choose { .. } | Act::Key { .. });
    // El clic al soltar no vuelve a conceder lo consumido en mousedown.
    if page(vm).gesture && !matches!(&a, Act::Click { held: true, .. } | Act::Choose { .. })
        && !matches!(&a, Act::Key { key, .. } if key == "Escape") { activate(vm, r) }
    if matches!(a, Act::Click { .. } | Act::Down { .. } | Act::Hover { .. }) { cross(vm, r) }
    match &a { Act::Hover { .. } => page(vm).over = on, Act::Down { .. } => (page(vm).over, page(vm).press) = (on, on), Act::Up { .. } | Act::Click { .. } => page(vm).press = None, _ => {} }
    let out = with(vm, r, |vm| act_in(vm, r, a));
    page(vm).gesture = false;
    out
}
/// El ratón pasa de un documento a otro: el que deja lo ve salir, y quien
/// contiene al nuevo lo ve sobre su marco.
fn cross(vm: &mut Vm, r: u16) {
    let old = std::mem::replace(&mut page(vm).under, r);
    if old == r { return }
    let mut up = vec![];
    let mut at = r;
    while let Some(h) = page(vm).worlds[at as usize].host { at = window_parent(vm, at); up.push((at, h)) }
    let tell = |vm: &mut Vm, w: u16, n: Option<N>| {
        if page(vm).worlds[w as usize].dead { return }
        with(vm, w, |vm| {
            let mut args = vec![Null, Num(0.0), Num(0.0)];
            if let Some(n) = n { let r = box_of(vm, n).unwrap_or([0.0; 4]); let y = if w == 0 { scroll_y(vm) } else { 0.0 }; args = vec![wrap(vm, n), Num(r[0] as f64), Num(r[1] as f64 - y)] }
            let x = helper(vm, w, "act").and_then(|h| { let f = vm.prop(&h, "hover")?; vm.call(&f, &h, &args) }).map(|_| ());
            finish(vm, x);
        });
    };
    if old != 0 && !up.iter().any(|u| u.0 == old) { tell(vm, old, None) }
    for (w, h) in up.into_iter().rev() { tell(vm, w, Some(h)) }
}
fn act_in(vm: &mut Vm, r: u16, a: Act) -> Res<bool> {
    let h = helper(vm, r, "act")?;
    let el = |vm: &mut Vm, h: &str| match dom::from_handle(h) { Some(n) if (n as usize) < dom(vm).nodes.len() => wrap(vm, n), _ => Null };
    let opt = |vm: &mut Vm, h: &Option<String>| match h { Some(h) => el(vm, h), None => Null };
    let (name, args) = match a {
        // Ya las ha atendido `act`.
        Act::Window(_) | Act::Other(..) | Act::Bones(_) => return Ok(true),
        Act::Click { target, at, form, held } => ("click", vec![el(vm, &target), Num(at.0 as f64), Num(at.1 as f64), opt(vm, &form), Bool(held)]),
        Act::Down { target, at } => ("down", vec![el(vm, &target), Num(at.0 as f64), Num(at.1 as f64)]),
        Act::Up { target, at } => ("up", vec![el(vm, &target), Num(at.0 as f64), Num(at.1 as f64)]),
        Act::Enter { target, button, form } => ("enter", vec![el(vm, &target), opt(vm, &button), opt(vm, &form)]),
        Act::Type { target, key, value } => ("type", vec![el(vm, &target), js(&key), js(&value)]),
        Act::Choose { target, at } => ("choose", vec![el(vm, &target), Num(at as f64)]),
        Act::Key { target, key } => ("key", vec![opt(vm, &target), js(&key)]),
        Act::Hover { target, at, down } => ("hover", vec![el(vm, &target), Num(at.0 as f64), Num(at.1 as f64), Num(down as u8 as f64)]),
        Act::Focus(t) => ("focus", vec![el(vm, &t)]),
        Act::Blur => ("blur", vec![]),
        Act::Resize(s) => { page(vm).view = s; ("resize", vec![Num(s.0 as f64), Num(s.1 as f64)]) }
        Act::Travel(n) => { let f = helper(vm, 0, "travel")?; return Ok(vm.call(&f, &Undef, &[Num(n as f64)])?.truth()) }
        Act::Scroll(y) => ("scroll", vec![Num(y as f64)]),
        Act::Layout(l) => { for (h, y) in l { if let Some(n) = dom::from_handle(&h) { page(vm).scrolls.insert(n, y); } } fit_frames(vm); for r in 0..page(vm).worlds.len() as u16 { if page(vm).worlds[r as usize].dead { continue } with(vm, r, |vm| { let f = helper(vm, r, "look")?; vm.call(&f, &Undef, &[]) })?; } return Ok(true) }
        Act::Images(l) => {
            for x in &l { page(vm).dims.insert(x.0.clone(), (x.1, x.2)); }
            for w in &mut page(vm).worlds { w.laid.0 = 0 }
            for r in 0..page(vm).worlds.len() as u16 {
                let w = &page(vm).worlds[r as usize];
                if w.dead { continue }
                let doc = w.doc;
                let d = dom(vm);
                let (mut hits, mut at) = (vec![], Some(doc));
                while let Some(i) = at { if &*d.n(i).name == "img" { hits.push(i) } at = d.after(i, doc) }
                with(vm, r, |vm| -> Res<()> {
                    let f = helper(vm, r, "imageDone")?;
                    for i in hits { let Some(u) = url_of(vm, i, "src") else { continue }; if let Some(x) = l.iter().find(|x| x.0 == u) { let e = wrap(vm, i); vm.call(&f, &Undef, &[e, Num(x.1 as f64), Num(x.2 as f64)])?; } }
                    Ok(())
                })?;
            }
            return Ok(true)
        }
    };
    let f = vm.prop(&h, name)?;
    Ok(vm.call(&f, &h, &args)?.truth())
}

/// Los marcos que han cambiado de tamaño lo saben y se vuelven a dibujar.
fn fit_frames(vm: &mut Vm) {
    for r in 1..page(vm).worlds.len() {
        let w = &page(vm).worlds[r];
        let (Some(h), false, old) = (w.host, w.dead, w.told) else { continue };
        if box_of(vm, h).is_none() { continue }
        let new = frame_size(vm, h);
        if (new.0 - old.0).abs() < 0.5 && (new.1 - old.1).abs() < 0.5 { continue }
        (page(vm).worlds[r].size, page(vm).worlds[r].told) = (new, new);
        dom(vm).version += 1;
        with(vm, r as u16, |vm| { let x = helper(vm, r as u16, "act").and_then(|h| { let f = vm.prop(&h, "resize")?; vm.call(&f, &h, &[Num(new.0 as f64), Num(new.1 as f64)]) }).map(|_| ()); finish(vm, x); });
    }
}

/// La página abierta: atiende a la persona, a la red y a sus temporizadores, y
/// enseña cada cambio.
fn keep(vm: &mut Vm, mut live: Live, log: Vec<String>, had: &str) {
    let doc = page(vm).worlds[0].doc;
    let (mut shown, mut seq, mut allowed, mut size) = (None, 0, None, None);
    let mut log = Some(log);
    let (mut last, mut cost) = (Instant::now(), Duration::ZERO);
    let trace = std::env::var_os("TOBY_REGISTRO").is_some();
    loop {
        let p = page(vm);
        let effects = std::mem::take(&mut p.effects);
        let wishes = std::mem::take(&mut p.wishes);
        p.cookie_writes = 0;
        let acts = effects.navigation.is_some() || effects.submit.is_some() || !wishes.is_empty();
        let ver = dom(vm).version;
        let changed = shown != Some(ver);
        let hurry = allowed.is_some() || acts || shown.is_none();
        let rest = (cost * 3).max(Duration::from_millis(30));
        if hurry || changed && last.elapsed() >= rest {
            let page_now = changed.then(|| {
                let t = Instant::now();
                let title = title_of(vm, doc).unwrap_or(had.to_owned());
                let sz = page(vm).size;
                let frames = frame_views(vm);
                let d = &*dom(vm);
                let out = (live.show)(&|| d.export(doc).unwrap_or(Tree::Text(String::new())), d.state(doc) + d.painted, &title, sz, log.take().unwrap_or_default(), size, frames);
                cost = t.elapsed();
                last = Instant::now();
                shown = Some(ver);
                out
            });
            if live.updates.send(Update { page: page_now, effects, live: true, seq, allowed: allowed.take(), wishes }).is_err() { return }
        }
        let lines = std::mem::take(&mut page(vm).log);
        if watching() { for l in lines.iter().filter(|l| ["error", "red:", "ventana", "mensaje", "script sin", "promesa", "warn"].iter().any(|k| l.starts_with(k))) { diary("aviso", &l.lines().take(4).map(str::trim).collect::<Vec<_>>().join(" | ")) } }
        if trace { for l in lines { eprintln!("  [viva] {}", l.chars().take(6000).collect::<String>()) } }
        // Red pedida por los scripts.
        while page(vm).flying < MOST_FLYING {
            let Some((id, ask, creds, mode)) = page(vm).asks.pop_front() else { break };
            page(vm).flying += 1;
            let post = live.post.clone();
            let what = trace.then(|| format!("{} {}", ask.method, ask.url.chars().take(200).collect::<String>()));
            let seen = watching().then(|| format!("{} {}", ask.method, ask.url));
            std::thread::spawn(move || { let r = net::guarded(ask, creds, mode); if let Some(w) = seen { let w = w.split(['?', '#']).next().unwrap_or("").to_owned(); diary("red", &format!("{} {w}", match &r { Ok(r) => r.status.to_string(), Err(e) => format!("FALLO ({e})") })) } if let Some(w) = what { eprintln!("  [red] {w}: {}", match &r { Ok(r) => format!("{} ({} bytes)", r.status, r.body.len()), Err(e) => e.clone() }) } let _ = post.send(Msg::Net(id, r)); });
        }
        let now = clock(vm);
        let mut wait = page(vm).timers.iter().map(|t| (t.at - now).max(0.0)).fold(3_600_000.0f64, f64::min).ceil() as u64;
        if !page(vm).tasks.is_empty() { wait = 0 }
        if shown != Some(dom(vm).version) { wait = wait.min(rest.saturating_sub(last.elapsed()).as_millis() as u64 + 1) }
        let msg = match live.inbox.recv_timeout(Duration::from_millis(wait)) { Ok(Msg::Close) | Err(RecvTimeoutError::Disconnected) => return, Ok(m) => Some(m), Err(RecvTimeoutError::Timeout) => None };
        budget(vm);
        match msg {
            Some(Msg::Act(n, a)) => {
                if watching() { match &a { Act::Click { form, .. } => diary("persona", if form.is_some() { "pulsa un botón de enviar" } else { "pulsa" }), Act::Enter { .. } => diary("persona", "pulsa Intro"), Act::Window(_) => diary("ventana", "llega un mensaje de otra ventana"), Act::Other(_, _, u) => diary("ventana", if u.is_some() { "la otra ventana ha cambiado de página" } else { "la otra ventana se ha cerrado" }), _ => {} } }
                if trace && !matches!(a, Act::Layout(_)) { eprintln!("  [suceso] {}", format!("{a:?}").chars().take(200).collect::<String>()) }
                let quiet = matches!(a, Act::Layout(_) | Act::Images(_) | Act::Scroll(_) | Act::Hover { .. } | Act::Down { .. } | Act::Up { .. } | Act::Bones(_));
                if let Act::Resize(s) = &a { size = Some(*s); shown = None }
                let r = act(vm, a);
                let ok = *r.as_ref().unwrap_or(&true);
                if trace && !quiet { eprintln!("  [suceso] {}", if ok { "permitido" } else { "retenido por la página" }) }
                finish(vm, r.map(|_| ()));
                if !quiet { seq = n; allowed = Some(ok) }
            }
            Some(Msg::Net(id, r)) => { page(vm).flying -= 1; if let Some((f, realm)) = page(vm).calls.remove(&id) { with(vm, realm, |vm| { let h = vm.held.len(); vm.nest += 1; vm.held.push(f.clone()); let a = reply_args(vm, r); let r = vm.call(&f, &Undef, &a).map(|_| ()); vm.nest -= 1; vm.held.truncate(h); finish(vm, r) }); } }
            Some(Msg::Link(n, r, ok)) => with(vm, r, |vm| fire(vm, n, if ok { "load" } else { "error" })),
            Some(Msg::Script(n, r, name, code)) => in_line(vm, n, r, name, code),
            Some(Msg::Frame(n, r, u, t)) => with(vm, r, |vm| { let got = t.map(|t| (u.clone(), t)); frame_came(vm, n, u, got) }),
            Some(Msg::Modules(r, n, call, key, found)) => with(vm, r, |vm| modules_came(vm, n, call, &key, found)),
            Some(Msg::Worker(r, id, u, t)) => worker_came(vm, r, id, &u, t),
            Some(Msg::Image(n, w, h)) => { let d = dom(vm).n(n).doc; let at = doc_realm(vm, d); with(vm, at, |vm| { let e = wrap(vm, n); let r = helper(vm, at, "imageDone").and_then(|f| vm.call(&f, &Undef, &[e, Num(w as f64), Num(h as f64)]).map(|_| ())); finish(vm, r); }) }
            _ => {}
        }
        jobs_all(vm);
        tasks_all(vm);
        { let (o, p, f) = (page(vm).over, page(vm).press, data(vm).focus); dom(vm).moods(o, p, f) }
        // Un respiro tras un clic: muchas páginas terminan en un temporizador de cero.
        let turn = Instant::now();
        let limit = clock(vm) + if allowed.is_some() { 20.0 } else { 0.0 };
        for _ in 0..2000 { if !tick(vm, limit) { break } tasks_all(vm); if turn.elapsed() > Duration::from_millis(400) { break } }
        tidy(vm);
    }
}
/// Entre un suceso y otro: limpia si hace falta.
fn tidy(vm: &mut Vm) {
    let used = dom(vm).used();
    let many = used > 100_000 && used > dom(vm).kept * 2;
    if std::mem::take(&mut page(vm).ended) || many { sweep(vm) } else if vm.heap.fresh > vm.heap.limit { vm.clean() }
}

// --- Direcciones ----------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct Url { pub scheme: String, pub user: String, pub pass: String, pub host: String, pub path: String, pub query: String, pub hash: String, pub slashes: bool }
fn special(s: &str) -> bool { matches!(s, "http:" | "https:" | "ws:" | "wss:" | "ftp:" | "file:") }
fn escape(s: &str, bad: &str) -> String { let mut o = String::with_capacity(s.len()); for c in s.chars() { if c <= ' ' || c as u32 > 126 || bad.contains(c) { let mut b = [0; 4]; for x in c.encode_utf8(&mut b).bytes() { o += &format!("%{x:02X}") } } else { o.push(c) } } o }
impl Url {
    pub fn text(&self) -> String {
        let auth = if self.user.is_empty() && self.pass.is_empty() { String::new() } else if self.pass.is_empty() { format!("{}@", self.user) } else { format!("{}:{}@", self.user, self.pass) };
        format!("{}{}{auth}{}{}{}{}", self.scheme, if self.slashes || special(&self.scheme) { "//" } else { "" }, self.host, self.path, self.query, self.hash)
    }
    pub fn parse(s: &str, base: Option<&str>) -> Option<Url> {
        let s: String = s.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
        let colon = s.find(':').filter(|i| *i > 0 && s.as_bytes()[0].is_ascii_alphabetic() && s[..*i].bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)));
        let b = base.and_then(|b| Url::parse(b, None));
        let mut u = Url::default();
        let rest: String;
        match colon {
            Some(i) => {
                u.scheme = s[..=i].to_ascii_lowercase();
                rest = s[i + 1..].to_owned();
                // `https:ruta` sin barras es relativa a una página https.
                if special(&u.scheme) && !rest.starts_with(['/', '\\']) { if let Some(b) = b.as_ref().filter(|b| b.scheme == u.scheme) { return Url::parse(&rest, Some(&b.text())) } }
            }
            None => {
                let b = b?;
                let sp = special(&b.scheme);
                let t = if sp { s.replacen('\\', "/", 2) } else { s.clone() };
                if !sp && !b.path.starts_with('/') { if t.starts_with('#') { return Some(Url { hash: escape(&t, "\"<>`"), ..b }) } return None }
                if t.starts_with("//") { return Url::parse(&format!("{}{t}", b.scheme), None) }
                let (main, hash) = match t.find('#') { Some(i) => (&t[..i], escape(&t[i..], "\"<>`")), None => (&t[..], String::new()) };
                let hash = if hash == "#" { String::new() } else { hash };
                if main.is_empty() { return Some(Url { hash, ..b }) }
                let (path, query) = match main.find('?') { Some(i) => (&main[..i], escape(&main[i..], "\"<>'")), None => (main, String::new()) };
                let query = if query == "?" { String::new() } else { query };
                if path.is_empty() { return Some(Url { query, hash, ..b }) }
                let path = if path.starts_with('/') || sp && path.starts_with('\\') { path.to_owned() } else { format!("{}/{path}", b.path.rsplit_once('/').map_or("", |x| x.0)) };
                return Some(Url { path: clean_path(&path, sp), query, hash, ..b });
            }
        }
        let sp = special(&u.scheme);
        let (main, hash) = match rest.find('#') { Some(i) => (rest[..i].to_owned(), escape(&rest[i..], "\"<>`")), None => (rest, String::new()) };
        let (main, query) = match main.find('?') { Some(i) => (main[..i].to_owned(), escape(&main[i..], if sp { "\"<>'" } else { "\"<>" })), None => (main, String::new()) };
        u.hash = if hash == "#" { String::new() } else { hash };
        u.query = if query == "?" { String::new() } else { query };
        let main = if sp { main.replace('\\', "/") } else { main };
        if !sp && !main.starts_with("//") { u.path = if main.starts_with('/') { clean_path(&main, false) } else { main.chars().map(|c| if c.is_control() || c as u32 > 126 { escape(&c.to_string(), "") } else { c.to_string() }).collect() }; return Some(u) }
        u.slashes = true;
        let main = main.trim_start_matches('/');
        let (auth, path) = match main.find('/') { Some(i) => (&main[..i], &main[i..]), None => (main, "") };
        let (cred, host) = match auth.rfind('@') { Some(i) => (&auth[..i], &auth[i + 1..]), None => ("", auth) };
        if let Some((a, b)) = cred.split_once(':') { u.user = escape(a, "\"#<>?`{}/:;=@[\\]^|"); u.pass = escape(b, "\"#<>?`{}/:;=@[\\]^|") } else { u.user = escape(cred, "\"#<>?`{}/:;=@[\\]^|") }
        let (name, port) = if host.starts_with('[') { match host.find(']') { Some(i) => (&host[..=i], host[i + 1..].strip_prefix(':').unwrap_or("")), None => return None } } else { host.rsplit_once(':').unwrap_or((host, "")) };
        if !port.bytes().all(|b| b.is_ascii_digit()) { return None }
        let port: Option<u32> = if port.is_empty() { None } else { Some(port.parse().ok().filter(|p| *p < 65536)?) };
        let name = String::from_utf8(decode_percent(name)).ok()?.to_lowercase();
        if sp && u.scheme != "file:" && name.is_empty() || name.chars().any(|c| c.is_whitespace() || "#/<>?@\\^|%".contains(c)) { return None }
        let name = if name.is_ascii() { name } else { name.split('.').map(|l| if l.is_ascii() { l.to_owned() } else { format!("xn--{}", puny(l)) }).collect::<Vec<_>>().join(".") };
        let usual = match u.scheme.as_str() { "http:" | "ws:" => Some(80), "https:" | "wss:" => Some(443), "ftp:" => Some(21), _ => None };
        u.host = match port { Some(p) if Some(p) != usual => format!("{name}:{p}"), _ => name };
        u.path = clean_path(path, sp);
        if u.path.is_empty() && sp { u.path = "/".into() }
        Some(u)
    }
}
fn clean_path(p: &str, sp: bool) -> String {
    if p.is_empty() { return String::new() }
    let p = if sp { p.replace('\\', "/") } else { p.to_owned() };
    let parts: Vec<&str> = p.split('/').skip(1).collect();
    let mut out: Vec<String> = vec![];
    for (i, x) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        match x.to_ascii_lowercase().replace("%2e", ".").as_str() { "." => if last { out.push(String::new()) }, ".." => { out.pop(); if last { out.push(String::new()) } } _ => out.push(escape(x, "\"#<>?`{}^")) }
    }
    format!("/{}", out.join("/"))
}
/// Nombre de dominio con letras propias, en la forma que entiende la red.
fn puny(s: &str) -> String {
    let c: Vec<u32> = s.chars().map(|c| c as u32).collect();
    let mut out: String = s.chars().filter(char::is_ascii).collect();
    let b = out.len() as u32;
    if b > 0 { out.push('-') }
    let (mut n, mut delta, mut bias, mut h) = (128u32, 0u32, 72u32, b);
    while (h as usize) < c.len() {
        let m = c.iter().copied().filter(|x| *x >= n).min().unwrap_or(0);
        delta += (m - n) * (h + 1);
        n = m;
        for &x in &c {
            if x < n { delta += 1 }
            if x == n {
                let mut q = delta;
                let mut k = 36;
                loop { let t = if k <= bias { 1 } else if k >= bias + 26 { 26 } else { k - bias }; if q < t { break } let d = t + (q - t) % (36 - t); out.push(if d < 26 { b'a' + d as u8 } else { b'0' + (d - 26) as u8 } as char); q = (q - t) / (36 - t); k += 36 }
                out.push(if q < 26 { b'a' + q as u8 } else { b'0' + (q - 26) as u8 } as char);
                let mut d = if h == b { delta / 700 } else { delta / 2 };
                d += d / (h + 1);
                let mut k = 0;
                while d > 455 { d /= 35; k += 36 }
                bias = k + 36 * d / (d + 38);
                delta = 0;
                h += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    out
}

// --- Piezas sueltas -------------------------------------------------------

fn random(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    #[cfg(unix)]
    { use std::io::Read; if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_ok() { return b } }
    // Sin fuente del sistema: la semilla que Rust saca de él.
    use std::hash::{BuildHasher, Hasher};
    for c in b.chunks_mut(8) { let mut h = std::collections::hash_map::RandomState::new().build_hasher(); h.write_usize(c.len()); let v = h.finish().to_le_bytes(); let n = c.len(); c.copy_from_slice(&v[..n]) }
    b
}
const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn b64(b: &[u8]) -> String { let mut o = String::with_capacity(b.len() * 4 / 3 + 4); for c in b.chunks(3) { let v = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32; for i in 0..4 { if i <= c.len() { o.push(B64[(v >> (18 - 6 * i) & 63) as usize] as char) } else { o.push('=') } } } o }
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut b: Vec<u8> = s.bytes().filter(|c| !matches!(c, b' ' | b'\n' | b'\r' | b'\t' | 12)).collect();
    if b.len() % 4 == 0 { for _ in 0..2 { if b.last() == Some(&b'=') { b.pop(); } } }
    if b.len() % 4 == 1 { return None }
    let (mut o, mut v, mut n) = (Vec::with_capacity(b.len() * 3 / 4), 0u32, 0);
    for c in b { let d = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None }; v = v << 6 | d as u32; n += 6; if n >= 8 { n -= 8; o.push((v >> n) as u8) } }
    Some(o)
}
/// Medida de una imagen mirando solo su cabecera.
fn picture_size(b: &[u8]) -> Option<(u32, u32)> {
    let be = |i: usize, n: usize| -> Option<u32> { b.get(i..i + n).map(|s| s.iter().fold(0, |a, x| a << 8 | *x as u32)) };
    let le = |i: usize, n: usize| -> Option<u32> { b.get(i..i + n).map(|s| s.iter().rev().fold(0, |a, x| a << 8 | *x as u32)) };
    if b.starts_with(b"\x89PNG") { return Some((be(16, 4)?, be(20, 4)?)) }
    if b.starts_with(b"GIF8") { return Some((le(6, 2)?, le(8, 2)?)) }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") { return match b.get(12..16)? { b"VP8X" => Some((le(24, 3)? + 1, le(27, 3)? + 1)), b"VP8L" => { let v = le(21, 4)?; Some(((v & 0x3fff) + 1, (v >> 14 & 0x3fff) + 1)) } _ => Some((le(26, 2)? & 0x3fff, le(28, 2)? & 0x3fff)) } }
    if b.starts_with(&[0xff, 0xd8]) { let mut i = 2; while i + 9 < b.len() { if b[i] != 0xff { i += 1; continue } let m = b[i + 1]; if (0xc0..=0xcf).contains(&m) && !matches!(m, 0xc4 | 0xc8 | 0xcc) { return Some((be(i + 7, 2)?, be(i + 5, 2)?)) } i += 2 + be(i + 2, 2)? as usize } return None }
    let t = String::from_utf8_lossy(&b[..b.len().min(2000)]).into_owned();
    t.contains("<svg").then(|| { let n = |k: &str| t.split_once(&format!("{k}=\"")).and_then(|x| x.1.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()); (n(" width").unwrap_or(300), n(" height").unwrap_or(150)) })
}
pub(super) fn digest(name: &str, data: &[u8]) -> Option<Vec<u8>> {
    match name { "SHA-1" => Some(sha1(data)), "SHA-256" => Some(sha256(data)), "SHA-384" => Some(sha512(data, true)), "SHA-512" => Some(sha512(data, false)), _ => None }
}
fn padded(d: &[u8], block: usize) -> Vec<u8> { let mut m = d.to_vec(); m.push(0x80); let n = block / 8; while m.len() % block != block - n { m.push(0) } let bits = (d.len() as u128) * 8; m.extend_from_slice(&bits.to_be_bytes()[16 - n..]); m }
fn sha1(d: &[u8]) -> Vec<u8> {
    let mut h = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];
    for b in padded(d, 64).chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 { w[i] = u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]) }
        for i in 16..80 { w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1) }
        let [mut a, mut b, mut c, mut dd, mut e] = h;
        for (i, x) in w.iter().enumerate() { let (f, k) = match i / 20 { 0 => (b & c | !b & dd, 0x5a827999), 1 => (b ^ c ^ dd, 0x6ed9eba1), 2 => (b & c | b & dd | c & dd, 0x8f1bbcdc), _ => (b ^ c ^ dd, 0xca62c1d6u32) }; let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*x); e = dd; dd = c; c = b.rotate_left(30); b = a; a = t }
        for (x, y) in h.iter_mut().zip([a, b, c, dd, e]) { *x = x.wrapping_add(y) }
    }
    h.iter().flat_map(|x| x.to_be_bytes()).collect()
}
/// Primeros números primos y las cifras de sus raíces, de donde salen las
/// constantes de SHA-2: calcularlas evita escribir ciento y pico números.
fn roots_of(n: usize, cube: bool, bits: u32) -> Vec<u64> {
    let (mut out, mut p) = (vec![], 2u64);
    while out.len() < n {
        if (2..).take_while(|d| d * d <= p).all(|d| p % d != 0) {
            // Raíz entera de p·2^(k·bits), con números grandes.
            use super::big::Big;
            let k = if cube { 3 } else { 2 };
            let target = Big::unsigned(p).shift(&Big::small((k * bits) as i64), true).unwrap_or_default();
            let (mut lo, mut hi) = (Big::default(), Big::small(1).shift(&Big::small(bits as i64 + 6), true).unwrap_or_default());
            let one = Big::small(1);
            while lo.add(&one).order(&hi) == std::cmp::Ordering::Less { let mid = lo.add(&hi).shift(&one, false).unwrap_or_default(); let sq = if cube { mid.mul(&mid).mul(&mid) } else { mid.mul(&mid) }; if sq.order(&target) == std::cmp::Ordering::Greater { hi = mid } else { lo = mid } }
            out.push(lo.wrap(bits as usize, false).low64());
        }
        p += 1;
    }
    out
}
fn sha256(d: &[u8]) -> Vec<u8> {
    static K: std::sync::OnceLock<(Vec<u32>, Vec<u32>)> = std::sync::OnceLock::new();
    let (k, h0) = K.get_or_init(|| (roots_of(64, true, 32).iter().map(|x| *x as u32).collect(), roots_of(8, false, 32).iter().map(|x| *x as u32).collect()));
    let mut h: Vec<u32> = h0.clone();
    for b in padded(d, 64).chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 { w[i] = u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]) }
        for i in 16..64 { let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ w[i - 15] >> 3; let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ w[i - 2] >> 10; w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1) }
        let mut v = h.clone();
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let t1 = v[7].wrapping_add(s1).wrapping_add(v[4] & v[5] ^ !v[4] & v[6]).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let t2 = s0.wrapping_add(v[0] & v[1] ^ v[0] & v[2] ^ v[1] & v[2]);
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(t1);
            v[0] = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip(v) { *x = x.wrapping_add(y) }
    }
    h.iter().flat_map(|x| x.to_be_bytes()).collect()
}
fn sha512(d: &[u8], short: bool) -> Vec<u8> {
    static K: std::sync::OnceLock<(Vec<u64>, Vec<u64>)> = std::sync::OnceLock::new();
    let (k, h0) = K.get_or_init(|| (roots_of(80, true, 64), roots_of(16, false, 64)));
    let mut h: Vec<u64> = if short { h0[8..].to_vec() } else { h0[..8].to_vec() };
    for b in padded(d, 128).chunks(128) {
        let mut w = [0u64; 80];
        for i in 0..16 { let mut x = [0; 8]; x.copy_from_slice(&b[i * 8..i * 8 + 8]); w[i] = u64::from_be_bytes(x) }
        for i in 16..80 { let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ w[i - 15] >> 7; let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ w[i - 2] >> 6; w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1) }
        let mut v = h.clone();
        for i in 0..80 {
            let s1 = v[4].rotate_right(14) ^ v[4].rotate_right(18) ^ v[4].rotate_right(41);
            let t1 = v[7].wrapping_add(s1).wrapping_add(v[4] & v[5] ^ !v[4] & v[6]).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(28) ^ v[0].rotate_right(34) ^ v[0].rotate_right(39);
            let t2 = s0.wrapping_add(v[0] & v[1] ^ v[0] & v[2] ^ v[1] & v[2]);
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(t1);
            v[0] = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip(v) { *x = x.wrapping_add(y) }
    }
    let out: Vec<u8> = h.iter().flat_map(|x| x.to_be_bytes()).collect();
    out[..if short { 48 } else { 64 }].to_vec()
}
/// Lo que de verdad sabe reproducir quien aloja el motor.
fn can_play(mime: &str) -> &'static str {
    let l = mime.to_ascii_lowercase();
    let (kind, rest) = l.split_once(';').unwrap_or((&l, ""));
    let codecs = rest.split("codecs").nth(1).map(|r| r.trim_matches(['=', ' ', '"', '\''])).unwrap_or("");
    let known = |list: &[&str]| codecs.split(',').all(|c| list.iter().any(|k| c.trim().starts_with(k)));
    let pick = |list: &[&str]| if codecs.is_empty() { "maybe" } else if known(list) { "probably" } else { "" };
    match kind.trim() { "video/mp4" | "audio/mp4" | "video/x-m4v" => pick(&["avc1", "avc3", "mp4a", "mp4v"]), "video/webm" | "audio/webm" => pick(&["vp8", "vp9", "vp09", "opus", "vorbis"]), "video/ogg" | "audio/ogg" | "application/ogg" => pick(&["theora", "vorbis", "opus", "flac"]), "audio/mpeg" | "audio/mp3" | "audio/wav" | "audio/x-wav" | "audio/aac" | "audio/flac" | "application/vnd.apple.mpegurl" | "application/x-mpegurl" | "application/dash+xml" => "maybe", _ => "" }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hex(b: &[u8]) -> String { b.iter().map(|x| format!("{x:02x}")).collect() }

    /// Cada línea «MAL» es una comprobación que no da lo que manda el estándar.
    fn check(code: &str) {
        let page = crate::web::render_with_scripts(&format!("<!doctype html><title>x</title><body><div id=zona></div><script>{code}\ndocument.title=total+'/'+malas</script>"), "https://e.org/dir/p?q=1#h", 1., true);
        let bad: Vec<&String> = page.script_log.iter().filter(|l| !l.ends_with("completed") && !l.contains("todo bien")).collect();
        assert!(bad.is_empty() && page.title.ends_with("/0") && page.script_log.iter().any(|l| l.contains("todo bien")), "{} {bad:#?}", page.title);
    }
    #[test]
    fn only_what_cannot_be_changed_on_the_way_is_secure() {
        for (u, yes) in [("https://a.org/x", true), ("http://a.org/", false), ("http://localhost:8000/", true), ("http://127.0.0.1:81/", true), ("http://[::1]:3/", true), ("http://127.a.org/", false), ("http://localhost.a.org/", false), ("about:blank", true), ("ftp://a.org/", false)] { assert_eq!(trusted(u), yes, "{u}") }
        for (u, want) in [("https://e.org/", "true"), ("http://e.org/", "false")] {
            let p = crate::web::render_with_scripts("<!doctype html><title>x</title><body><script>document.title=isSecureContext+''</script>", u, 1., true);
            assert_eq!(p.title, want, "{u}");
        }
    }
    #[test]
    fn the_diary_keeps_secrets() {
        for (a, b) in [
            ("200 https://github.com/session?user=ana&pass=x", "200 https://github.com/session"),
            ("302 https://a.org/reset/9f8e7d6c5b4a39281706f5e4d3c2b1a0/ok", "302 https://a.org/reset/…/ok"),
            ("error: mal usuario ana@correo.es", "error: mal usuario ‹oculto›"),
            ("https://a.org/#access_token=abc", "https://a.org/"),
            ("codigo 482913 no vale", "codigo … no vale"),
            ("https://login.microsoftonline-tenant.example.com/common", "https://login.microsoftonline-tenant.example.com/common"),
        ] { assert_eq!(discreet(a), b) }
        assert!(!discreet("token=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9").contains("eyJ"));
    }
    #[test]
    fn styles_are_the_ones_the_sheets_say() {
        let html = "<!doctype html><title>x</title><style>:root{--m:7px}.a{color:#ff0000;margin:1px 2px;padding:var(--m);--n:5;transition-duration:.3s;font-size:20px}.a>b+b{display:flex;position:fixed;z-index:3;opacity:.5}@media(max-width:10px){.a{color:blue}}.a::before{content:'hola';color:#00ff00}.oculto{display:none}</style><body><div class=a id=d><b>1</b><b id=e>2</b></div><script>var d=document.getElementById('d'),s=getComputedStyle(d),e=getComputedStyle(document.getElementById('e')),r=[s.color,s.marginLeft,s.margin,s.paddingTop,s.getPropertyValue('--n'),s.transitionDuration,s.display,e.display,e.position,e.zIndex,e.opacity,e.fontSize,e.color,getComputedStyle(d,'::before').content,getComputedStyle(d,':before').color,getComputedStyle(document.head).display];d.className='oculto';r.push(s.display,s.color);document.title=r.join('|')</script>";
        let page = crate::web::render_with_scripts(html, "https://e.org/a", 1., true);
        assert_eq!(page.title, "rgb(255, 0, 0)|2px|1px 2px|7px|5|.3s|block|flex|fixed|3|0.5|20px|rgb(255, 0, 0)|'hola'|rgb(0, 255, 0)|none|none|rgb(0, 0, 0)", "{:#?}", page.script_log);
    }
    #[test]
    fn the_language_does_what_the_standard_says() { check(include_str!("pruebas/lenguaje.js")) }
    #[test]
    fn scripts_see_the_page_as_the_standard_says() { check(include_str!("pruebas/pagina.js")) }

    #[test]
    fn digests_match_the_published_examples() {
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&sha512(b"abc", false))[..64], *"ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a");
        assert_eq!(hex(&sha512(b"abc", true))[..64], *"cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed");
    }

    #[test]
    fn addresses_are_split_and_joined() {
        let j = |a: &str, b: &str| Url::parse(a, Some(b)).map(|u| u.text()).unwrap_or("mal".into());
        let base = "https://a.org/x/y?q=1#z";
        for (rel, want) in [("k", "https://a.org/x/k"), ("../k?a b", "https://a.org/k?a%20b"), ("?n", "https://a.org/x/y?n"), ("#h", "https://a.org/x/y?q=1#h"), ("//B.com:443/p", "https://b.com/p"), ("http://ñandú.es:80", "http://xn--and-6ma2c.es/"), ("data:text/x,a b", "data:text/x,a b"), ("https://u:p@h.io:8/./a/../b", "https://u:p@h.io:8/b"), ("", "https://a.org/x/y?q=1"), ("https://a b/", "mal"), ("/é", "https://a.org/%C3%A9")] { assert_eq!(j(rel, base), want, "{rel}") }
        assert!(Url::parse("k", None).is_none());
    }

    #[test]
    fn a_site_chooses_who_can_show_it_inside() {
        let a = |l: &[&str]| l.iter().map(|o| Some(o.to_string())).collect::<Vec<_>>();
        let u = "https://b.org/x";
        assert!(may_frame(u, &[], &[], &a(&["https://a.org"])));
        assert!(!may_frame(u, &["DENY"], &[], &a(&["https://b.org"])));
        assert!(may_frame(u, &["SAMEORIGIN"], &[], &a(&["https://b.org"])) && !may_frame(u, &["SAMEORIGIN"], &[], &a(&["https://b.org", "https://a.org"])) && !may_frame(u, &["SAMEORIGIN"], &[], &[None]));
        let c = |l: &str, o: &str| may_frame(u, &["DENY"], &[&format!("default-src *; frame-ancestors {l}")], &a(&[o]));
        assert!(c("'self'", "https://b.org") && !c("'self'", "https://a.org") && !c("'none'", "https://b.org") && c("https:", "https://a.org") && c("*.a.org", "https://w.a.org") && !c("*.a.org", "https://a.org") && !c("*.a.org", "https://mala.org") && c("a.org", "https://a.org") && !c("a.org", "https://a.org.malo.net"));
    }

    #[test]
    fn added_scripts_keep_their_order_when_asked() {
        let mut vm = Vm::new_bare();
        vm.data = Box::new(Data { dom: Dom::default(), protos: vec![], bases: vec![], focus: None, paths: HashMap::new(), watching: HashSet::new(), doc_of: |vm| world(vm).doc, more: Box::new(Page::default()) });
        vm.extra_roots = Some(roots);
        let doc = dom(&mut vm).document(&crate::web::parse_document(""));
        new_world(&mut vm, doc, "https://e.org/", None, false);
        let made = |vm: &mut Vm, code: &str| { let v = vm.eval_script(code, "x").ok().unwrap(); node(vm, &v).unwrap() };
        let free = made(&mut vm, "var l=[],s=document.createElement('script');s");
        assert!(!page(&mut vm).ordered.contains(&free));
        let ids: Vec<N> = (0..3).map(|_| made(&mut vm, "s=document.createElement('script');s.async=false;s")).collect();
        for i in &ids { assert!(page(&mut vm).ordered.contains(i)); page(&mut vm).line.push((*i, 0, None)) }
        for (n, k) in [(ids[2], 3), (free, 0), (ids[0], 1), (ids[1], 2)] { in_line(&mut vm, n, 0, "x".into(), Some(format!("l.push({k})"))) }
        let v = vm.eval_script("l.join()", "x").ok().unwrap();
        assert_eq!(vm.text(&v).ok().unwrap(), "0,1,2,3");
    }
    #[test]
    fn an_event_made_here_can_be_sent_inside_a_frame() {
        let html = "<!doctype html><title>x</title><body><iframe id=f srcdoc=\"<div id=d><b id=b></b></div><script>var l=[];d.addEventListener('x',function(e){l.push('d'+e.eventPhase+e.target.id+e.detail)});b.onclick=function(e){l.push('clic',e instanceof parent.MouseEvent)};addEventListener('x',function(){l.push('w')})</script>\"></iframe><script>document.getElementById('f').onload=function(){var w=this.contentWindow,b=w.document.getElementById('b');b.dispatchEvent(new CustomEvent('x',{bubbles:true,detail:7}));b.dispatchEvent(new MouseEvent('click',{bubbles:true}));try{b.dispatchEvent({})}catch(e){w.l.push(e.name)}document.title=w.l.join()}</script>";
        let page = crate::web::render_with_scripts(html, "https://e.org/a", 1., true);
        assert_eq!(page.title, "d3b7,w,clic,true,TypeError", "{:#?}", page.script_log);
    }
    /// Lo que se aprovecha de un dibujo a otro tiene que dar lo mismo que
    /// empezar de cero.
    #[test]
    fn what_is_kept_draws_the_same_as_starting_over() {
        let css = "body{color:#111}.a{color:red}.a .b{font-size:20px}.a>.b+.b{color:green}li:nth-child(odd){margin:3px}li:last-child b{color:blue}.c :first-child{padding:2px}#x .b{border:1px solid}b:only-child{width:9px}[k]{height:7px}:host(.a) i{color:lime}.b::before{content:'·'}";
        let html = format!("<!doctype html><style>{css}</style><body><div class=a id=x><p class=b>1</p><p class=b>2<i>3</i></p></div><ul class=c><li><b>4</b></li><li><b>5</b><label>6<input type=checkbox></label></li></ul><section></section>");
        let mut vm = Vm::new_bare();
        vm.data = Box::new(Data { dom: Dom::default(), protos: vec![], bases: vec![], focus: None, paths: HashMap::new(), watching: HashSet::new(), doc_of: |vm| world(vm).doc, more: Box::new(Page::default()) });
        let d = dom(&mut vm);
        let doc = d.document(&crate::web::parse_noted(&html));
        let mut seed = 7u64;
        let mut roll = |n: usize| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as usize % n };
        let show = |p: &crate::web::Page| p.visuals.iter().map(|v| format!("{v:?}").split("mark: ").enumerate().map(|(i, t)| if i == 0 { t.to_owned() } else { t.trim_start_matches(|c: char| c.is_ascii_digit()).to_owned() }).collect::<String>()).collect::<Vec<_>>();
        for step in 0..400 {
            let all: Vec<N> = { let mut l = vec![]; let mut at = Some(doc); while let Some(i) = at { l.push(i); at = d.after(i, doc) } l };
            let els: Vec<N> = all.iter().copied().filter(|i| d.n(*i).kind == ELEMENT && !matches!(&*d.n(*i).name, "html" | "head" | "body" | "style")).collect();
            let Some(&i) = els.get(roll(els.len().max(1))) else { break };
            match roll(8) {
                0 => d.set_attr(i, "class", ["a", "b", "c", "a b", ""][roll(5)]),
                1 => { let up = els[roll(els.len())]; if els.len() < 60 { let n = d.add(ELEMENT, ["b", "li", "p", "input", "i"][roll(5)], doc); let t = d.text_node(Str::new(&step.to_string()), doc); d.insert(n, t, None); d.insert(up, n, None) } }
                2 => if els.len() > 12 { d.detach(i) },
                3 => { let to = els[roll(els.len())]; if !d.contains(i, to) { d.insert(to, i, None) } }
                4 => d.set_attr(i, "k", "1"),
                5 => d.drop_attr(i, "k"),
                6 => { let c = d.copy(i, true, doc); let up = d.n(i).up; if let Some(up) = up.filter(|_| els.len() < 60) { d.insert(up, c, Some(i)) } }
                _ => if d.n(i).inner.is_none() && &*d.n(i).name == "p" { let r = d.add(super::super::dom::FRAGMENT, "#document-fragment", doc); d.m(i).inner = Some(r); d.m(r).host = Some(i); let l = d.fragment("<style>i{color:red}:host{color:teal}</style><i>s</i><slot>nada</slot>", doc, "div", false); for x in l { d.insert(r, x, None) } d.edit_all(); d.touch(i) },
            }
            if roll(3) == 0 { continue }
            let state = d.state(doc);
            let kept = crate::web::measure("", state, d.export(doc).unwrap(), "https://e.org/", false, (800.0, 600.0), show);
            // Sin nada guardado: ni copias, ni estilos, ni dibujos.
            fn anew(t: &Tree) -> Tree { match t { Tree::Text(s) => Tree::Text(s.clone()), Tree::Element(e) => { let mut e = (**e).clone(); e.children = e.children.iter().map(anew).collect(); Tree::Element(e.into()) } } }
            let fresh = { let t = anew(&d.export(doc).unwrap()); std::thread::spawn(move || crate::web::measure("", 1, t, "https://e.org/", false, (800.0, 600.0), show)).join().unwrap() };
            assert_eq!(kept, fresh, "paso {step}");
            if step % 7 == 0 {
                let old = format!("{:?}", d.export(doc));
                for n in &d.nodes { n.forget() }
                assert_eq!(old, format!("{:?}", d.export(doc)), "copia, paso {step}");
            }
        }
    }
    #[test]
    fn closed_frames_leave_nothing_behind() {
        let html = "<!doctype html><title>x</title><body><div id=z></div><script>var n=0,viejo;function otro(){var f=document.createElement('iframe');f.srcdoc='<p id=p>'+n+'</p><scr'+'ipt>window.v=new Array(50).fill({})</scr'+'ipt>';f.onload=function(){if(n===3)viejo=f.contentDocument.getElementById('p');n++;f.remove();if(n<150)setTimeout(otro,0);else setTimeout(function(){document.title=[n,viejo.textContent,viejo.ownerDocument.body.children.length>0,window.length].join()},9)};document.body.append(f)}otro()</script>";
        let page = crate::web::render_with_scripts(html, "https://e.org/a", 1., true);
        assert_eq!(page.title, "150,3,true,0", "{:#?}", page.script_log);
    }
    #[test]
    fn a_clock_can_keep_ticking() {
        let page = crate::web::render_with_scripts("<!doctype html><title>x</title><script>var n=0;(function t(){n++;document.title=n>600?'sigue':'va';if(n<601)setTimeout(t,0)})()</script>", "https://e.org/a", 1., true);
        assert_eq!(page.title, "sigue", "{:?}", page.script_log);
    }

    #[test]
    fn workers_answer_without_seeing_the_page() {
        let html = "<!doctype html><title>x</title><body><script>var l=[],c=\"onmessage=function(e){postMessage([e.data.n*2,typeof document,typeof window,self===this||typeof this,self instanceof WorkerGlobalScope,name])};postMessage(typeof importScripts)\";\
            var w=new Worker(URL.createObjectURL(new Blob([c])),{name:'w1'});w.onmessage=function(e){l.push(e.data);if(Array.isArray(e.data)){w.terminate();w.postMessage({n:1})}document.title=l.join('|')};w.postMessage({n:21});\
            var m=new Worker(URL.createObjectURL(new Blob(['x y'])));m.onerror=function(){l.push('roto');document.title=l.join('|')};try{new Worker('https://otro.org/w.js')}catch(e){document.body.append(e.name)}</script>";
        let page = crate::web::render_with_scripts(html, "https://e.org/a", 1., true);
        assert!(page.title.contains("function") && page.title.contains("42,undefined,undefined,true,true,w1") && page.title.contains("roto"), "{} {:#?}", page.title, page.script_log);
        assert_eq!(page.text.trim(), "SecurityError");
    }

    fn data(html: &str) -> String { format!("data:text/html,{}", html.bytes().map(|b| format!("%{b:02X}")).collect::<String>()) }

    #[test]
    fn frames_of_other_sites_only_exchange_copies() {
        let inner = data("<!doctype html><p id=p>marco</p><script>var r=[];function no(n,f){try{f();r.push('MAL '+n)}catch(e){r.push(e.name+(e instanceof DOMException))}}\
            no('doc',()=>parent.document);no('var',()=>parent.secreto);no('dir',()=>top.location.href);no('pone',()=>{parent.x=1});\
            try{localStorage.setItem('k','v')}catch(e){}document.cookie='robo=1';\
            onmessage=function(e){r.push(e.origin,e.source===parent,e.data.constructor===Object,e.data.l[1].getTime(),e.data.m.get('a'),new Uint8Array(e.data.b)[1],e.data.yo===e.data);r.push(self!==top,frameElement===null,origin,innerWidth);\
            e.ports[0].onmessage=function(m){e.ports[0].postMessage(m.data*2)};e.source.postMessage({r:r.join(),c:document.cookie},'*')}</script>");
        let html = format!("<!doctype html><title>x</title><body><p id=o></p><iframe id=f name=otro width=200 height=80 src=\"{inner}\"></iframe><script>var secreto=1,l=[];var f=document.getElementById('f');\
            addEventListener('message',function(e){{l.push(e.data.r,'c'+e.data.c,e.origin,e.source===f.contentWindow,e.data.constructor===Object);c.port1.postMessage(21)}});var c=new MessageChannel();c.port1.onmessage=function(e){{l.push(e.data);document.getElementById('o').textContent=l.join('|')}};\
            f.onload=function(){{try{{f.contentWindow.document;l.push('MAL')}}catch(e){{l.push(e.name)}}l.push(f.contentDocument===null,window.otro===f.contentWindow,window[0]===f.contentWindow,length);\
            var d={{l:[1,new Date(7)],m:new Map([['a',3]]),b:new Uint8Array([4,5]).buffer}};d.yo=d;f.contentWindow.postMessage('perdido','https://otro.org');f.contentWindow.postMessage(d,'*',[c.port2])}}</script>");
        let page = crate::web::render_with_scripts(&html, "https://e.org/a", 1., true);
        assert!(page.text.contains("SecurityError|true|true|true|1|SecurityErrortrue,SecurityErrortrue,SecurityErrortrue,SecurityErrortrue,https://e.org,true,true,7,3,5,true,true,true,null,200|c|null|true|true|42"), "{} {:#?}", page.text, page.script_log);
        // Se dibuja dentro de su caja, con su propio nombre para los sucesos.
        let at = page.visuals.iter().position(|v| matches!(&**v, crate::web::Visual::Box { tag, .. } if tag == "iframe")).unwrap();
        assert!(page.visuals[at..].iter().any(|v| matches!(&**v, crate::web::Visual::Text(_, t) if t == "marco")));
    }

    #[test]
    fn what_a_page_keeps_comes_back_after_closing() {
        let rows = vec![("d\0b".to_owned(), "{}".to_owned()), ("r\0b\0s\0n8".to_owned(), "[1,[]]".to_owned())];
        bring_stores(vec![("https://guarda.example".into(), vec![("a".into(), "1".into())]), (format!("{BASE_MARK}https://guarda.example"), rows.clone())]);
        let kept = lasting_stores();
        assert!(kept.contains(&(format!("{BASE_MARK}https://guarda.example"), rows)) && kept.contains(&("https://guarda.example".into(), vec![("a".into(), "1".into())])));
        assert!(BASES.lock().unwrap()["https://guarda.example"].size > 10);
    }

    #[test]
    fn frames_of_the_same_site_share_and_know_who_writes() {
        let html = "<!doctype html><title>x</title><style>p{color:red}</style><body><p id=o></p><iframe id=f name=n1 srcdoc=\"<p id=q>dentro</p><script>var dato=5;addEventListener('message',function(e){parent.fin(e.source===parent,e.origin,e.data)});parent.postMessage('hola','*')</script>\"></iframe><iframe sandbox srcdoc=\"<script>parent.roto=1</script>\"></iframe><script>var l=[];\
            function fin(a,b,c){l.push(a,b,c);document.getElementById('o').textContent=l.join('|')}onmessage=function(e){var w=document.getElementById('f').contentWindow;l.push(e.source===w,w!==window,w.dato,n1===w,w.document.getElementById('q').textContent,w.frameElement.id,w.location.href,typeof roto,e.data);w.postMessage([1],location.origin)}</script>";
        let page = crate::web::render_with_scripts(html, "https://e.org/a", 1., true);
        assert!(page.text.contains("true|true|5|true|dentro|f|about:srcdoc|undefined|hola|true|https://e.org|1"), "{} {:#?}", page.text, page.script_log);
    }
}

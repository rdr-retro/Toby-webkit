//! La página sigue viva después de cargar: recibe clics, teclas y respuestas de
//! la red, deja correr sus temporizadores y enseña cada cambio.
use super::*;
use crate::android::{NetAsk, NetReply};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// Lo que hace la persona. Los elementos van por su nombre interno.
#[derive(Debug, Clone)]
pub(crate) enum Act {
    /// Clic en un sitio; con `form`, después se envía ese formulario.
    Click { target: String, at: (f32, f32), form: Option<String> },
    /// Intro en un campo: pulsa el botón del formulario y lo envía.
    Enter { target: String, button: Option<String>, form: Option<String> },
    Type { target: String, key: String, value: String },
    Choose { target: String, at: usize },
    Key { target: Option<String>, key: String },
    Focus(String),
    Blur,
    /// La página tiene otro ancho y alto.
    Resize((f32, f32)),
}

pub(crate) enum Msg {
    Act(u64, Act),
    Net(u32, Result<NetReply, String>),
    /// Script añadido por otro script, ya descargado.
    Script(String, Option<String>),
    Close,
}

/// Lo que cambia en la página.
pub(crate) struct Update {
    pub page: Option<crate::web::Page>,
    pub effects: crate::web::ScriptEffects,
    /// Falso en una página sin scripts: no habrá más.
    pub live: bool,
    /// Último suceso atendido, y si la página deja hacer lo de siempre.
    pub seq: u64,
    pub allowed: Option<bool>,
}

pub(in crate::web) type Show = Box<dyn FnMut(&Node, &str, (usize, usize), Vec<String>, Option<(f32, f32)>) -> crate::web::Page + Send>;

pub(crate) struct Live {
    pub inbox: Receiver<Msg>,
    pub post: Sender<Msg>,
    pub updates: Sender<Update>,
    pub(in crate::web) show: Show,
}

/// Red pedida por los scripts.
#[derive(Default)]
pub(super) struct Net {
    next: u32,
    waiting: Vec<(u32, NetAsk, u8)>,
    callbacks: BTreeMap<u32, V>,
    flying: usize,
    /// Scripts que ya se han puesto en marcha.
    started: HashSet<String>,
}

const PRELUDE: &str = include_str!("js_prelude.js");
/// Temporizadores que se adelantan antes de enseñar la página.
pub(super) const HORIZON: u64 = 1500;
const MOST_FLYING: usize = 8;
const EVENT_SECS: u64 = 20;

impl Vm<'_> {
    pub(super) fn go_live(&mut self) {
        self.net = Some(self.net.take().unwrap_or_default());
        self.state.heap[DOC].props.insert("cookie".into(), text(crate::android::page_cookies(&self.state.base)));
        self.refill();
        if let Ok(tree) = super::super::syntax::parse(PRELUDE) {
            if let Err(e) = self.eval(&tree, GLOBAL) { self.state.frame_log.push(format!("preludio: {}", e.message())) }
        } else { self.state.frame_log.push("preludio: sintaxis".into()) }
    }

    fn refill(&mut self) {
        self.steps = 64_000_000;
        self.bytes = 536_870_912;
        self.initial_bytes = self.bytes;
        self.depth = 0;
        self.clock = Instant::now();
        self.limit = EVENT_SECS;
    }

    pub(super) fn net_ask(&mut self, args: &[V]) -> Res {
        let url = super::super::super::resolve_url(&self.state.base, &arg(args, 1).string());
        let mut headers = Vec::new();
        let list = arg(args, 2);
        let n = self.get(&list, "length")?.number() as usize;
        for i in 0..n.min(100) {
            let pair = self.get(&list, &i.to_string())?;
            headers.push((self.get(&pair, "0")?.string(), self.get(&pair, "1")?.string()));
        }
        let body = match arg(args, 3) { Null | U => None, v => Some(v.string().into_bytes()) };
        let ask = NetAsk { method: arg(args, 0).string(), url, headers, body, cookies: false, from: self.state.base.clone() };
        let Some(net) = &mut self.net else { return Ok(U) };
        net.next += 1;
        net.callbacks.insert(net.next, arg(args, 5));
        net.waiting.push((net.next, ask, arg(args, 4).number() as u8));
        Ok(Num(net.next as f64))
    }
    pub(super) fn net_abort(&mut self, id: u32) {
        if let Some(net) = &mut self.net {
            net.callbacks.remove(&id);
            net.waiting.retain(|w| w.0 != id);
        }
    }
    pub(super) fn net_roots(&self) -> Vec<V> {
        self.net.iter().flat_map(|n| n.callbacks.values().cloned()).collect()
    }

    fn start_net(&mut self, post: &Sender<Msg>) {
        let Some(net) = &mut self.net else { return };
        while net.flying < MOST_FLYING && !net.waiting.is_empty() {
            let (id, ask, creds) = net.waiting.remove(0);
            net.flying += 1;
            let post = post.clone();
            std::thread::spawn(move || { let _ = post.send(Msg::Net(id, guarded(ask, creds))); });
        }
    }

    /// Pone en marcha los `<script>` que la página ha añadido al árbol.
    pub(super) fn known_scripts(&mut self) {
        let mut all = Vec::new();
        list_scripts(self.root, &mut all);
        self.net.get_or_insert_default().started.extend(all.into_iter().map(|s| s.0));
    }
    fn new_scripts(&mut self, title: &mut String, post: &Sender<Msg>) {
        // Uno puede añadir otro, y así hasta que no salga ninguno nuevo.
        for _ in 0..20 {
            let mut all = Vec::new();
            list_scripts(self.root, &mut all);
            let Some(net) = &mut self.net else { return };
            all.retain(|s| net.started.len() < 400 && net.started.insert(s.0.clone()));
            if all.is_empty() { return }
            for (handle, src, code) in all {
                match src {
                    Some(src) => {
                        let (url, post) = (super::super::super::resolve_url(&self.state.base, &src), post.clone());
                        std::thread::spawn(move || {
                            let got = crate::android::http_request("GET", &url, &[], b"", true, 5000, 20000).ok().filter(|r| (200..300).contains(&(r.status as i32)) && r.body.len() <= 4_194_304);
                            let _ = post.send(Msg::Script(handle, got.map(|r| String::from_utf8_lossy(&r.body).into_owned())));
                        });
                    }
                    None => { let done = self.run_script(&code); self.catch(done) }
                }
            }
            let done = self.flush(title);
            self.catch(done);
        }
    }
    fn run_script(&mut self, code: &str) -> Res<()> {
        match super::super::syntax::parse(code) {
            Ok(tree) => self.eval(&tree, GLOBAL).map(|_| ()),
            Err(at) => { self.state.frame_log.push(format!("script añadido: sintaxis en {at}: {}", code.chars().skip(at.saturating_sub(40)).take(80).collect::<String>())); Ok(()) }
        }
    }

    fn net_done(&mut self, id: u32, got: Result<NetReply, String>) -> Res<()> {
        let Some(net) = &mut self.net else { return Ok(()) };
        net.flying = net.flying.saturating_sub(1);
        let Some(f) = net.callbacks.remove(&id) else { return Ok(()) };
        let args = match got {
            Ok(r) => vec![Bool(false), Num(r.status as f64), text(r.message), text(r.url), text(r.headers.iter().map(|(k, v)| format!("{k}: {v}\n")).collect::<String>()), text(String::from_utf8_lossy(&r.body))],
            Err(e) => {
                self.state.frame_log.push(format!("red: {e}"));
                vec![Bool(true)]
            }
        };
        self.invoke(f, Obj(GLOBAL), args).map(|_| ())
    }

    /// Lanza un suceso como si viniera de la persona. Devuelve si se permite.
    fn fire(&mut self, target: &V, class: &str, kind: &str, props: Vec<(&str, V)>) -> Res<bool> {
        let options = self.alloc(Object::default())?;
        for (k, v) in [("bubbles", Bool(true)), ("cancelable", Bool(true)), ("composed", Bool(true))].into_iter().chain(props.clone()) {
            self.state.heap[options].props.insert(k.into(), v);
        }
        let event = self.make_event(class, text(kind), Obj(options))?;
        if let Obj(i) = &event {
            for (k, v) in props.into_iter().chain([("isTrusted", Bool(true))]) { self.state.heap[*i].props.insert(k.into(), v); }
        }
        self.dispatch_event(target.clone(), event, EventFilter::All)
    }

    fn key(&mut self, target: &V, kind: &str, key: &str) -> Res<bool> {
        let one = key.chars().next().filter(|_| key.chars().count() == 1);
        let (code, number) = match key {
            "Enter" => ("Enter".to_owned(), 13), "Tab" => ("Tab".into(), 9), "Escape" => ("Escape".into(), 27), "Backspace" => ("Backspace".into(), 8), "Delete" => ("Delete".into(), 46),
            "ArrowLeft" => (key.into(), 37), "ArrowUp" => (key.into(), 38), "ArrowRight" => (key.into(), 39), "ArrowDown" => (key.into(), 40),
            _ => match one {
                Some(' ') => ("Space".into(), 32),
                Some(c) if c.is_ascii_digit() => (format!("Digit{c}"), c as u32),
                Some(c) if c.is_ascii_alphabetic() => (format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as u32),
                _ => (String::new(), 229),
            },
        };
        let number = if kind == "keypress" { one.map_or(number, |c| c as u32) } else { number };
        self.fire(target, "KeyboardEvent", kind, vec![("key", text(key)), ("code", text(code)), ("keyCode", Num(number as f64)), ("which", Num(number as f64))])
    }

    fn send_form(&mut self, form: Option<String>) -> Res<bool> {
        let Some(form) = form else { return Ok(true) };
        let target = self.element(form)?;
        if target == Null { return Ok(true) }
        self.fire(&target, "Event", "submit", vec![])
    }

    fn act(&mut self, act: Act) -> Res<bool> {
        let find = |vm: &mut Self, h: String| vm.element(h);
        match act {
            Act::Click { target, at, form } => {
                let el = find(self, target)?;
                if el == Null { return Ok(true) }
                let place = |buttons: f64| vec![("clientX", Num(at.0 as f64)), ("clientY", Num(at.1 as f64)), ("pageX", Num(at.0 as f64)), ("pageY", Num(at.1 as f64)), ("detail", Num(1.)), ("buttons", Num(buttons)), ("pointerId", Num(1.)), ("pointerType", text("mouse")), ("isPrimary", Bool(true))];
                for (class, kind, buttons) in [("PointerEvent", "pointerdown", 1.), ("MouseEvent", "mousedown", 1.), ("PointerEvent", "pointerup", 0.), ("MouseEvent", "mouseup", 0.)] {
                    self.fire(&el, class, kind, place(buttons))?;
                }
                self.trusted = Some(at);
                self.click_ok = true;
                let done = self.click_element(el);
                self.trusted = None;
                done?;
                Ok(self.click_ok && self.send_form(form)?)
            }
            Act::Enter { target, button, form } => {
                let el = find(self, target)?;
                if el == Null { return self.send_form(form) }
                let down = self.key(&el, "keydown", "Enter")?;
                let press = down && self.key(&el, "keypress", "Enter")?;
                self.key(&el, "keyup", "Enter")?;
                if !press { return Ok(false) }
                self.fire(&el, "Event", "change", vec![])?;
                if let Some(b) = button {
                    let b = find(self, b)?;
                    self.click_ok = true;
                    if b != Null { self.click_element(b)?; }
                    if !self.click_ok { return Ok(false) }
                }
                self.send_form(form)
            }
            Act::Type { target, key, value } => {
                let el = find(self, target)?;
                let Obj(id) = el else { return Ok(true) };
                self.key(&el, "keydown", &key)?;
                self.put(id, "value".into(), text(value))?;
                let one = key.chars().count() == 1;
                let kind = if one { "insertText" } else if key == "Backspace" { "deleteContentBackward" } else { "insertFromPaste" };
                self.fire(&el, "InputEvent", "input", vec![("data", if one { text(&key) } else { Null }), ("inputType", text(kind))])?;
                self.key(&el, "keyup", &key)?;
                self.typed = Some(el);
                Ok(true)
            }
            Act::Choose { target, at } => {
                let el = find(self, target.clone())?;
                if el == Null { return Ok(true) }
                let options = self.query("querySelectorAll", "option", Some(target))?;
                let n = self.get(&options, "length")?.number() as usize;
                let mut seen = 0;
                for i in 0..n {
                    let option = self.get(&options, &i.to_string())?;
                    let Obj(id) = option else { continue };
                    if self.get(&option, "disabled")?.truth() { continue }
                    self.put(id, "selected".into(), Bool(seen == at))?;
                    if seen == at {
                        // Sin tocar el atributo: el valor de la lista es el de su opción.
                        let value = self.get(&option, "value")?;
                        if let Obj(list) = &el {
                            self.state.heap[*list].props.insert("selectedIndex".into(), Num(i as f64));
                            self.put(*list, "value".into(), value)?;
                        }
                    }
                    seen += 1;
                }
                self.fire(&el, "Event", "input", vec![])?;
                self.fire(&el, "Event", "change", vec![])?;
                Ok(true)
            }
            Act::Key { target, key } => {
                let el = find(self, target.unwrap_or_else(|| "\0tag:body".into()))?;
                if el == Null { return Ok(true) }
                let ok = self.key(&el, "keydown", &key)?;
                self.key(&el, "keyup", &key)?;
                Ok(ok)
            }
            Act::Resize(size) => {
                for (k, v) in [("innerWidth", size.0), ("outerWidth", size.0), ("innerHeight", size.1), ("outerHeight", size.1)] {
                    self.state.heap[GLOBAL].props.insert(k.into(), Num(v as f64));
                }
                self.fire(&Obj(GLOBAL), "Event", "resize", vec![("bubbles", Bool(false))])
            }
            Act::Focus(target) => {
                let el = find(self, target)?;
                if el != Null { self.set_focus(el, true)?; }
                Ok(true)
            }
            Act::Blur => {
                if let Some(el) = self.typed.take() { self.fire(&el, "Event", "change", vec![])?; }
                if let Some(el) = self.state.focused.clone() { self.set_focus(el, false)?; }
                Ok(true)
            }
        }
    }

    /// Siguiente trabajo que ya toca.
    pub(super) fn pick_due(&mut self, now: u64) -> Option<Job> {
        let job = self.pick_job()?;
        if matches!(job.kind, Task::Timer(_)) && job.at > now {
            self.state.pending.push(job);
            return None;
        }
        Some(job)
    }

    fn wake(&self) -> Option<u64> {
        self.state.pending.iter().map(|j| if matches!(j.kind, Task::Timer(_)) { j.at } else { 0 }).min()
    }

    fn catch(&mut self, done: Res<()>) {
        if let Err(e) = done {
            let what = match &e { Flow::Throw(v) => { let v = v.clone(); self.get(&v, "message").map(|m| m.string()).unwrap_or_default() } _ => String::new() };
            if self.state.frame_log.len() < 400 { self.state.frame_log.push(format!("suceso: {} {what}", e.message())) }
        }
    }

    pub(super) fn live(&mut self, title: &mut String, mut live: Live, scripts: (usize, usize), log: Vec<String>) {
        let start = Instant::now();
        let from = self.state.now;
        let clock = move || from + start.elapsed().as_millis() as u64;
        let (mut shown, mut seq) = (None, 0);
        let mut allowed = None;
        let mut size = None;
        let mut log = Some(log);
        // Lo que ha costado enseñarla la última vez: si es mucho, menos a menudo.
        let (mut last, mut cost) = (Instant::now(), Duration::ZERO);
        loop {
            let flushed = self.flush(title);
            self.catch(flushed);
            self.new_scripts(title, &live.post);
            let effects = std::mem::take(&mut self.state.effects);
            if !effects.cookies.is_empty() { crate::android::store_cookies(&self.state.base, &effects.cookies) }
            let acts = effects.navigation.is_some() || effects.submit.is_some();
            let changed = shown != Some((self.state.dom_version, title.clone()));
            let hurry = allowed.is_some() || acts || shown.is_none();
            let rest = (cost * 3).max(Duration::from_millis(30));
            if hurry || changed && last.elapsed() >= rest {
                let page = changed.then(|| {
                    let t = Instant::now();
                    name_new(self.root, &mut self.state.next_node);
                    let page = (live.show)(self.root, title, scripts, log.take().unwrap_or_default(), size);
                    cost = t.elapsed();
                    last = Instant::now();
                    shown = Some((self.state.dom_version, title.clone()));
                    page
                });
                if live.updates.send(Update { page, effects, live: true, seq, allowed: allowed.take() }).is_err() { return }
            }
            if std::env::var_os("TOBY_REGISTRO").is_some() {
                for line in self.state.frame_log.drain(..) { eprintln!("  [viva] {}", line.chars().take(300).collect::<String>()) }
            } else { self.state.frame_log.clear() }
            self.start_net(&live.post);

            let late = shown != Some((self.state.dom_version, title.clone()));
            let mut wait = self.wake().map_or(3_600_000, |at| at.saturating_sub(clock()));
            if late { wait = wait.min(rest.saturating_sub(last.elapsed()).as_millis() as u64 + 1) }
            let msg = match live.inbox.recv_timeout(Duration::from_millis(wait)) {
                Ok(Msg::Close) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
            };
            self.refill();
            self.state.now = clock().max(self.state.now);
            match msg {
                Some(Msg::Act(n, act)) => {
                    seq = n;
                    if let Act::Resize(s) = &act {
                        size = Some(*s);
                        shown = None;
                    }
                    let got = self.act(act);
                    // Si la página falla, se hace lo de siempre.
                    allowed = Some(*got.as_ref().unwrap_or(&true));
                    self.catch(got.map(|_| ()));
                }
                Some(Msg::Script(handle, code)) => {
                    let ok = code.is_some();
                    let done = code.map_or(Ok(()), |c| self.run_script(&c));
                    self.catch(done);
                    if let Ok(el) = self.element(handle) {
                        if el != Null {
                            let done = self.fire(&el, "Event", if ok { "load" } else { "error" }, vec![("bubbles", Bool(false))]).map(|_| ());
                            self.catch(done);
                        }
                    }
                }
                Some(Msg::Net(id, got)) => { let done = self.net_done(id, got); self.catch(done) }
                _ => {}
            }
            // Lo que ya toca, sin quedarse aquí para siempre.
            let turn = Instant::now();
            for _ in 0..2000 {
                // Un respiro tras un clic: muchas páginas terminan en un temporizador de cero.
                let now = clock() + if allowed.is_some() { 20 } else { 0 };
                let Some(job) = self.pick_due(now) else { break };
                self.state.now = job.at.max(self.state.now);
                let done = self.run_job(job).map(|_| ());
                self.catch(done);
                if turn.elapsed() > Duration::from_millis(400) { break }
            }
        }
    }
}

/// Nombre, dirección y texto de cada script. Los que llegan con `innerHTML` no
/// se ejecutan nunca.
fn list_scripts(node: &Node, out: &mut Vec<(String, Option<String>, String)>) {
    let Node::Element(el) = node else { return };
    if matches!(el.tag.as_str(), "template" | "noscript") { return }
    if el.tag.eq_ignore_ascii_case("script") {
        let kind = el.attr("type").unwrap_or("").trim().to_ascii_lowercase();
        let plain = matches!(kind.as_str(), "" | "text/javascript" | "application/javascript");
        if let Some(h) = el.handle.as_ref().filter(|h| plain && !h.starts_with("\0html:")) {
            let src = el.attr("src").filter(|s| !s.trim().is_empty()).map(str::to_owned);
            let code = el.text();
            if src.is_some() || !code.trim().is_empty() { out.push((h.clone(), src, code)) }
        }
        return;
    }
    for child in &el.children { list_scripts(child, out) }
}

/// Pone nombre a los elementos que aún no lo tienen.
fn name_new(node: &mut Node, next: &mut usize) {
    if let Node::Element(el) = node {
        if el.handle.is_none() {
            el.handle = Some(format!("\0late:{next}"));
            *next += 1;
        }
        for child in &mut el.children { name_new(child, next) }
    }
}

fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let host = match scheme { "https" => host.strip_suffix(":443").unwrap_or(&host), _ => host.strip_suffix(":80").unwrap_or(&host) };
    (matches!(scheme, "https" | "http") && !host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// Una página solo lee de otro sitio lo que ese sitio le permite.
fn guarded(ask: NetAsk, creds: u8) -> Result<NetReply, String> {
    guard_with(ask, creds, &|a| crate::android::exchange(a))
}
fn guard_with(mut ask: NetAsk, creds: u8, send: &dyn Fn(&NetAsk) -> Result<NetReply, String>) -> Result<NetReply, String> {
    let (Some(here), Some(there)) = (origin(&ask.from), origin(&ask.url)) else { return Err("dirección no admitida".into()) };
    if here.starts_with("https:") && there.starts_with("http:") { return Err("contenido sin cifrar en página cifrada".into()) }
    ask.method.make_ascii_uppercase();
    if !ask.method.bytes().all(|b| b.is_ascii_alphabetic()) || matches!(ask.method.as_str(), "CONNECT" | "TRACE" | "TRACK") { return Err("método no admitido".into()) }
    // Las cabeceras que son cosa del navegador no las pone la página.
    ask.headers.retain(|(k, v)| {
        let k = k.to_ascii_lowercase();
        !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && !v.contains(['\r', '\n', '\0'])
            && !k.starts_with("sec-") && !k.starts_with("proxy-")
            && !matches!(k.as_str(), "cookie" | "host" | "origin" | "referer" | "user-agent" | "content-length" | "connection" | "accept-encoding" | "transfer-encoding" | "te" | "upgrade" | "via" | "expect" | "keep-alive" | "trailer" | "date" | "dnt" | "access-control-request-method" | "access-control-request-headers")
    });
    let foreign = here != there;
    ask.cookies = creds == 2 || creds == 1 && !foreign;
    let header = |r: &NetReply, name: &str| r.headers.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned());
    let opened = |r: &NetReply| {
        let allow = header(r, "access-control-allow-origin").unwrap_or_default();
        if creds == 2 { allow == here && header(r, "access-control-allow-credentials").as_deref() == Some("true") } else { allow == "*" || allow == here }
    };
    if foreign || !matches!(ask.method.as_str(), "GET" | "HEAD") { ask.headers.push(("Origin".into(), here.clone())) }
    if foreign {
        let odd: Vec<String> = ask.headers.iter().filter(|(k, v)| {
            let (k, v) = (k.to_ascii_lowercase(), v.to_ascii_lowercase());
            !matches!(k.as_str(), "accept" | "accept-language" | "content-language" | "origin")
                && !(k == "content-type" && ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"].iter().any(|t| v.split(';').next().unwrap_or("").trim() == *t))
        }).map(|(k, _)| k.to_ascii_lowercase()).collect();
        let simple = matches!(ask.method.as_str(), "GET" | "HEAD" | "POST");
        if !simple || !odd.is_empty() {
            // Primero se pregunta si deja hacer esa petición.
            let mut first = NetAsk { method: "OPTIONS".into(), body: None, cookies: false, headers: vec![("Origin".into(), here.clone()), ("Access-Control-Request-Method".into(), ask.method.clone())], ..ask.clone() };
            if !odd.is_empty() { first.headers.push(("Access-Control-Request-Headers".into(), odd.join(","))) }
            let r = send(&first)?;
            let lists = |name: &str, wanted: &str| header(&r, name).is_some_and(|l| l.split(',').any(|x| x.trim().eq_ignore_ascii_case(wanted) || x.trim() == "*" && creds != 2 && !wanted.eq_ignore_ascii_case("authorization")));
            if !(200..300).contains(&r.status) || origin(&r.url).as_deref() != Some(&there) || !opened(&r) || !simple && !lists("access-control-allow-methods", &ask.method) || !odd.iter().all(|h| lists("access-control-allow-headers", h)) {
                return Err(format!("{there} no deja que la lea {here}"));
            }
        }
    }
    let mut r = send(&ask)?;
    // También cuenta si ha acabado en otro sitio por una redirección.
    let end = origin(&r.url).unwrap_or_default();
    if end != here {
        if !opened(&r) { return Err(format!("{end} no deja que la lea {here}")) }
        let shown = header(&r, "access-control-expose-headers").unwrap_or_default().to_ascii_lowercase();
        r.headers.retain(|(k, _)| {
            let k = k.to_ascii_lowercase();
            matches!(k.as_str(), "cache-control" | "content-language" | "content-length" | "content-type" | "expires" | "last-modified" | "pragma") || shown.split(',').any(|s| s.trim() == k || s.trim() == "*" && creds != 2)
        });
    }
    r.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("set-cookie"));
    Ok(r)
}

#[test]
fn other_sites_are_read_only_with_their_permission() {
    let ask = |url: &str, method: &str, headers: &[(&str, &str)]| NetAsk { method: method.into(), url: url.into(), headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: None, cookies: false, from: "https://a.org/p".into() };
    let reply = |a: &NetAsk, h: &[(&str, &str)]| Ok(NetReply { status: 200, message: String::new(), url: a.url.clone(), headers: h.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: vec![] });
    let seen = std::cell::RefCell::new(Vec::new());
    let closed = |a: &NetAsk| { seen.borrow_mut().push((a.method.clone(), a.cookies)); reply(a, &[]) };
    let open = |a: &NetAsk| { seen.borrow_mut().push((a.method.clone(), a.cookies)); reply(a, &[("Access-Control-Allow-Origin", "*"), ("Access-Control-Allow-Headers", "x-a"), ("X-Secret", "1"), ("Set-Cookie", "s=1")]) };
    assert!(guard_with(ask("https://a.org/x", "GET", &[("Cookie", "robada=1")]), 1, &|a| { assert!(a.headers.is_empty() && a.cookies); reply(a, &[]) }).is_ok());
    assert!(guard_with(ask("https://b.org/x", "GET", &[]), 1, &closed).is_err());
    let r = guard_with(ask("https://b.org/x", "GET", &[]), 1, &open).unwrap();
    assert!(r.headers.is_empty());
    assert!(guard_with(ask("https://b.org/x", "GET", &[]), 2, &open).is_err(), "con cookies no basta el asterisco");
    assert!(seen.borrow().iter().take(2).all(|s| !s.1));
    // Una petición rara pregunta antes, y sin permiso no llega a salir.
    seen.borrow_mut().clear();
    assert!(guard_with(ask("https://b.org/x", "DELETE", &[]), 1, &open).is_err());
    assert_eq!(*seen.borrow(), [("OPTIONS".to_owned(), false)]);
    assert!(guard_with(ask("https://b.org/x", "GET", &[("X-A", "1")]), 1, &open).is_ok());
    assert!(guard_with(ask("https://b.org/x", "GET", &[("X-B", "1")]), 1, &open).is_err());
    assert!(guard_with(ask("http://a.org/x", "GET", &[]), 1, &open).is_err());
}

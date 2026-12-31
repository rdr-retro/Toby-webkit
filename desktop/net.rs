//! HTTP transport (curl), cookie jar and image fetching for the desktop shell.
//!
//! This module is compiled as `mod android` so `vm/web.rs` finds
//! `crate::android::http_request` without modifying the engine.

use crate::web;
use image::{ImageFormat, ImageReader, RgbaImage};
use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[path = "cache.rs"]
mod cache;
pub use cache::warm;

/// Donde se recuerda qué sitios exigen HTTPS. `curl` lo lee y lo pone al día.
static STRICT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
pub fn remember_strict(file: PathBuf) {
    if let Some(d) = file.parent() { let _ = fs::create_dir_all(d); }
    let _ = STRICT.set(file);
}
pub fn forget_strict() { if let Some(f) = STRICT.get() { let _ = fs::remove_file(f); } }

/// Pide las respuestas comprimidas, si este `curl` sabe abrirlas.
fn squeeze(cmd: &mut Command) {
    // Lo que sabe este `curl`: el de algunos teléfonos viene recortado.
    static KNOWS: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    let (packed, strict) = *KNOWS.get_or_init(|| {
        let mut c = Command::new("curl");
        c.arg("--version").stdin(Stdio::null()).stderr(Stdio::null());
        no_window(&mut c);
        let said = c.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        (said.contains("libz"), said.contains("HSTS"))
    });
    if packed { cmd.arg("--compressed"); }
    // Sitios que han pedido ir siempre por HTTPS (`Strict-Transport-Security`).
    if let Some(f) = STRICT.get().filter(|_| strict) { cmd.arg("--hsts").arg(f); }
}

pub struct Response {
    pub status: i32,
    #[allow(dead_code)]
    pub message: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

fn no_window(cmd: &mut Command) {
    let _ = cmd;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let Some(end) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        if end > 12 {
            out.push('&');
            rest = &rest[pos + 1..];
            continue;
        }
        let ent = &after[1..end];
        let decoded = match ent {
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "lt" => Some('<'),
            "gt" => Some('>'),
            _ => {
                if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                } else if let Some(dec) = ent.strip_prefix('#') {
                    dec.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    None
                }
            }
        };
        if let Some(ch) = decoded {
            out.push(ch);
        } else {
            out.push_str(&after[..=end]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// La página sin lo que es solo para navegadores sin JavaScript.
fn without_noscript(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let (mut out, mut from) = (String::with_capacity(html.len()), 0);
    while let Some(open) = lower[from..].find("<noscript").map(|i| i + from) {
        out.push_str(&html[from..open]);
        from = lower[open..].find("</noscript").map_or(lower.len(), |i| i + open);
    }
    out + &html[from..]
}

/// Extracts `url` from an immediate `<meta http-equiv="refresh" content="0;url=...">`.
/// Handles both attribute orders, single/double quotes and HTML entities.
///
/// Lo que va dentro de `<noscript>` es para navegadores sin JavaScript: aquí se
/// ejecuta, así que no cuenta.
fn meta_refresh_url(html: &str) -> Option<String> {
    let html = &without_noscript(html);
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut from = 0usize;
    while let Some(rel) = lower[from..].find("<meta") {
        let start = from + rel;
        let after_name = start + 5;
        let next = *bytes.get(after_name)?;
        if !(next.is_ascii_whitespace() || next == b'>' || next == b'/') {
            from = after_name;
            continue;
        }
        // Find closing '>' outside quotes.
        let mut quote: Option<u8> = None;
        let mut end = after_name;
        while end < bytes.len() {
            let b = bytes[end];
            match quote {
                Some(q) if b == q => quote = None,
                Some(_) => {}
                None if b == b'"' || b == b'\'' => quote = Some(b),
                None if b == b'>' => break,
                None => {}
            }
            end += 1;
        }
        if end >= bytes.len() {
            return None;
        }
        let tag = &html[after_name..end];
        from = end + 1;

        let mut http_equiv = false;
        let mut content: Option<String> = None;
        let tb = tag.as_bytes();
        let mut i = 0usize;
        while i < tb.len() {
            while i < tb.len() && (tb[i].is_ascii_whitespace() || tb[i] == b'/') {
                i += 1;
            }
            let name_start = i;
            while i < tb.len()
                && !tb[i].is_ascii_whitespace()
                && tb[i] != b'='
                && tb[i] != b'/'
            {
                i += 1;
            }
            if i == name_start {
                i += 1;
                continue;
            }
            let name = tag[name_start..i].to_ascii_lowercase();
            while i < tb.len() && tb[i].is_ascii_whitespace() {
                i += 1;
            }
            let mut value = String::new();
            if i < tb.len() && tb[i] == b'=' {
                i += 1;
                while i < tb.len() && tb[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < tb.len() && (tb[i] == b'"' || tb[i] == b'\'') {
                    let q = tb[i];
                    i += 1;
                    let vs = i;
                    while i < tb.len() && tb[i] != q {
                        i += 1;
                    }
                    value = decode_entities(&tag[vs..i.min(tb.len())]);
                    if i < tb.len() {
                        i += 1;
                    }
                } else {
                    let vs = i;
                    while i < tb.len() && !tb[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    value = decode_entities(&tag[vs..i]);
                }
            }
            if name == "http-equiv" {
                http_equiv = value.trim().eq_ignore_ascii_case("refresh");
            } else if name == "content" {
                content = Some(value);
            }
        }

        if !http_equiv {
            continue;
        }
        let Some(content) = content else { continue };
        let Some((delay_str, rest)) = content.split_once(';') else {
            continue;
        };
        let Ok(delay) = delay_str.trim().parse::<f32>() else {
            continue;
        };
        if !delay.is_finite() || !(0.0..=2.0).contains(&delay) {
            continue;
        }
        let rest = rest.trim_start();
        if rest.len() < 3 || !rest[..3].eq_ignore_ascii_case("url") {
            continue;
        }
        let mut tail = rest[3..].trim_start();
        let Some(after_eq) = tail.strip_prefix('=') else {
            continue;
        };
        tail = after_eq.trim();
        if tail.len() >= 2 {
            let first = tail.as_bytes()[0];
            if (first == b'"' || first == b'\'') && tail.as_bytes()[tail.len() - 1] == first {
                tail = &tail[1..tail.len() - 1];
            }
        }
        let url = tail.trim();
        if !url.is_empty() {
            return Some(url.to_owned());
        }
    }
    None
}

/// URL decomposed into (scheme, authority, host) lowercase pieces.
fn split_url(url: &str) -> Option<(String, String, String)> {
    let sep = url.find("://")?;
    let scheme = url[..sep].to_ascii_lowercase();
    let rest = &url[sep + 3..];
    let auth_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest[..auth_end].to_ascii_lowercase();
    if authority.is_empty() {
        return None;
    }
    let host = if let Some(end) = authority.find(']') {
        if !authority.starts_with('[') {
            return None;
        }
        authority[..=end].to_owned()
    } else {
        authority
            .split(':')
            .next()
            .unwrap_or("")
            .to_owned()
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme, authority, host))
}

fn origin_of(url: &str) -> Option<(String, String)> {
    split_url(url).map(|(s, a, _)| (s, a))
}

/// De qué sitio a qué otro va una petición, como lo dice `Sec-Fetch-Site`. Los
/// servidores lo miran para no atender lo que otra página pide sin permiso.
fn relation(from: Option<&str>, to: &str) -> &'static str {
    let Some(from) = from else { return "none" };
    if origin_of(from) == origin_of(to) { return "same-origin" }
    let own = |u: &str| {
        let (scheme, _, host) = split_url(u)?;
        let parts: Vec<&str> = host.split('.').collect();
        if parts.iter().all(|p| p.parse::<u8>().is_ok()) || parts.len() < 2 { return Some((scheme, host)) }
        // `ejemplo.co.uk`: el sitio son tres partes y no dos.
        let n = if parts.len() > 2 && parts[parts.len() - 1].len() == 2 && matches!(parts[parts.len() - 2], "co" | "com" | "org" | "net" | "gov" | "gob" | "edu" | "ac" | "or" | "ne") { 3 } else { 2 };
        Some((scheme, parts[parts.len() - n..].join(".")))
    };
    if own(from).is_some() && own(from) == own(to) { "same-site" } else { "cross-site" }
}

/// `a.b.ejemplo.com` y `ejemplo.com` son el mismo sitio.
fn site_of(host: &str) -> String {
    let host = host.trim_start_matches('.').to_ascii_lowercase();
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() < 2 || parts.iter().all(|p| p.parse::<u8>().is_ok()) { return host.clone() }
    let n = if parts.len() > 2 && parts[parts.len() - 1].len() == 2 && matches!(parts[parts.len() - 2], "co" | "com" | "org" | "net" | "gov" | "gob" | "edu" | "ac" | "or" | "ne") { 3 } else { 2 };
    parts[parts.len() - n..].join(".")
}

/// `SameSite` de cada cookie (dominio, camino y nombre): 1 `Lax`, 2 `Strict` y
/// 3 `None`. La que no lo dice cuenta como `Lax`, pero va en los formularios.
type Limits = HashMap<(String, String, String), u8>;
static LIMITS: std::sync::LazyLock<std::sync::Mutex<Limits>> = std::sync::LazyLock::new(Default::default);
fn limits() -> std::sync::MutexGuard<'static, Limits> { LIMITS.lock().unwrap_or_else(|e| e.into_inner()) }
fn limit_name(r: &CookieRow) -> (String, String, String) { (r.domain.trim_start_matches('.').to_ascii_lowercase(), r.path.clone(), r.name.clone()) }
fn limit_of(v: &str) -> Option<u8> { match v.trim().to_ascii_lowercase().as_str() { "lax" => Some(1), "strict" => Some(2), "none" => Some(3), _ => None } }
fn set_limit(r: &CookieRow, v: Option<u8>) { let mut l = limits(); match v { Some(v) => { l.insert(limit_name(r), v); } None => { l.remove(&limit_name(r)); } } }
/// Lee en las cabeceras de una respuesta qué límite trae cada cookie nueva.
fn note_limits(heads: &str, rows: &[CookieRow]) {
    for line in heads.lines() {
        let Some((k, v)) = line.split_once(':') else { continue };
        if !k.trim().eq_ignore_ascii_case("set-cookie") { continue }
        let mut parts = v.split(';').map(str::trim);
        let Some((name, value)) = parts.next().and_then(|p| p.split_once('=')) else { continue };
        let limit = parts.filter_map(|p| p.split_once('=')).find(|p| p.0.trim().eq_ignore_ascii_case("samesite")).and_then(|p| limit_of(p.1));
        for r in rows.iter().filter(|r| r.name == name.trim() && r.value == value.trim()) { set_limit(r, limit) }
    }
}
/// Quién pide algo: la página de la que sale, si es ir a otra página, y si envía.
#[derive(Clone, Copy)]
struct Asker<'a> { from: &'a str, top: bool, post: bool }
impl Asker<'_> {
    /// Si una cookie puede ir en su petición. Lo que pide la persona las lleva
    /// todas; lo que pide otro sitio, solo las que dejan.
    fn may(&self, r: &CookieRow) -> bool {
        if self.from.is_empty() || self.from.starts_with("about:") { return true }
        let near = split_url(self.from).is_some_and(|(_, _, host)| site_of(&host) == site_of(&r.domain));
        near || match limits().get(&limit_name(r)) { Some(3) => r.secure, Some(2) => false, Some(_) => self.top && !self.post, None => self.top }
    }
    fn jar(&self, rows: &[CookieRow]) -> String { serialize_refs(&rows.iter().filter(|r| self.may(r)).collect::<Vec<_>>()) }
}
fn unique() -> u64 { static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }

fn page_path(url: &str) -> &str {
    url.split_once("://").and_then(|(_, rest)| rest.split(['?', '#']).next())
        .and_then(|r| r.find('/').map(|i| &r[i..])).unwrap_or("/")
}

fn default_path_of(url: &str) -> String {
    page_path(url).rsplit_once('/').map(|(dir, _)| dir).filter(|dir| !dir.is_empty()).unwrap_or("/").to_owned()
}

pub fn valid(url: &str) -> bool {
    if url.chars().any(|c| (c as u32) < 0x21 || c == '\\' || c == '\u{7f}') {
        return false;
    }
    let Some((scheme, authority, _host)) = split_url(url) else {
        return false;
    };
    (scheme == "https" || scheme == "http") && !authority.contains('@')
}

/// Lo más que se baja de una vez. Hay programas de una sola pieza que pasan de 13 MB.
const MOST_BYTES: &str = "40000000";

/// Petición de un script de la página.
#[derive(Debug, Clone)]
pub struct NetAsk {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub cookies: bool,
    pub from: String,
    /// Es la página de un marco, y no algo que pide un script.
    pub frame: bool,
}
#[derive(Debug, Clone)]
pub struct NetReply {
    pub status: i32,
    pub message: String,
    /// Dirección final, tras las redirecciones.
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Con qué nombre se presenta el navegador. Lo que dicen las peticiones y lo que
/// leen los scripts tiene que ser lo mismo.
static NARROW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn agent(_: (f32, f32)) -> &'static str { agent_now() }
fn agent_now() -> &'static str { web::user_agent((if NARROW.load(std::sync::atomic::Ordering::Relaxed) { 400.0 } else { 1000.0 }, 0.0)) }

/// Carpeta de esta sesión, solo para esta persona: cookies y lo que está de
/// paso. Donde el sistema la ofrece, vive en memoria y no llega al disco.
pub fn private_dir() -> &'static Path {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| cfg!(unix) && d.is_dir()).unwrap_or_else(std::env::temp_dir);
        let pid = std::process::id();
        for n in 0..100 {
            let dir = base.join(if n == 0 { format!("toby-nav-{pid}") } else { format!("toby-nav-{pid}-{n}") });
            // Tiene que ser nueva: si ya está, puede haberla puesto otro.
            if make_private(&dir).is_ok() { return dir }
        }
        panic!("no se puede crear una carpeta privada en {}", base.display())
    })
}
fn make_private(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700).create(dir);
    #[cfg(not(unix))]
    fs::DirBuilder::new().create(dir)
}
/// Al salir no queda nada de la sesión.
pub fn leave_nothing() { let _ = fs::remove_dir_all(private_dir()); }
/// Restos de otras veces que acabaron mal: solo los de programas que ya no están.
pub fn sweep() {
    let mut places = vec![std::env::temp_dir()];
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR") { places.push(d.into()) }
    for e in places.iter().filter_map(|p| fs::read_dir(p).ok()).flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("asteroid-desktop-cookies-").and_then(|r| r.strip_suffix(".txt")).or(name.strip_prefix("toby-nav-")) else { continue };
        let Ok(pid) = rest.split('-').next().unwrap_or("").parse::<u32>() else { continue };
        if pid == std::process::id() || !gone(pid, &e) { continue }
        let _ = if e.file_type().is_ok_and(|t| t.is_dir()) { fs::remove_dir_all(e.path()) } else { fs::remove_file(e.path()) };
    }
}
fn gone(pid: u32, e: &fs::DirEntry) -> bool {
    if cfg!(target_os = "linux") { return !Path::new(&format!("/proc/{pid}")).exists() }
    // Sin forma sencilla de preguntarlo, se espera un par de días.
    e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > Duration::from_secs(2 * 86400)))
}

/// La red y los documentos abiertos ven las mismas cookies. El fichero lo
/// necesita curl, pero leer document.cookie no debe tocar el disco.
struct Jar { path: PathBuf, rows: Vec<CookieRow> }
static JAR: std::sync::Mutex<Option<Jar>> = std::sync::Mutex::new(None);

impl Jar {
    fn open(path: &Path) -> Self {
        Self { path: path.to_owned(), rows: parse_jar_text(&fs::read_to_string(path).unwrap_or_default()) }
    }
    fn save(&mut self, rows: Vec<CookieRow>) {
        if self.rows == rows { return }
        let _ = fs::write(&self.path, serialize_jar(&rows));
        self.rows = rows;
    }
}

pub fn use_jar(path: &Path) {
    let mut jar = JAR.lock().unwrap();
    if jar.as_ref().is_none_or(|j| j.path != path) { *jar = Some(Jar::open(path)) }
}

/// Las imágenes pueden usar una copia aparte de la sesión.
fn with_jar<T>(path: &Path, f: impl FnOnce(&mut Jar) -> T) -> T {
    let mut jar = JAR.lock().unwrap();
    if let Some(j) = jar.as_mut().filter(|j| j.path == path) { return f(j) }
    f(&mut Jar::open(path))
}

/// Cookies que puede leer un script de esa página: las de servidor no.
pub fn page_cookies(url: &str) -> String {
    let jar = JAR.lock().unwrap();
    let (Some(jar), Some((scheme, _, host))) = (jar.as_ref(), split_url(url)) else { return String::new() };
    let page = page_path(url);
    let now = unix_now();
    jar.rows.iter().filter(|r| {
        let domain = r.domain.trim_start_matches('.').to_ascii_lowercase();
        !r.http_only && (host == domain || r.flag && host.ends_with(&format!(".{domain}")))
            && page.strip_prefix(&r.path).is_some_and(|p| p.is_empty() || r.path.ends_with('/') || p.starts_with('/'))
            && (!r.secure || scheme == "https") && (r.expires == 0 || r.expires > now)
    }).map(|r| format!("{}={}", r.name, r.value)).collect::<Vec<_>>().join("; ")
}

pub fn store_cookies(url: &str, cookies: &[String]) {
    if let Some(jar) = JAR.lock().unwrap().as_mut() { apply_cookies(jar, cookies, url) }
}

/// Hace una petición de un script. Varias pueden ir a la vez, así que cada una
/// escribe sus cookies aparte y luego se juntan.
pub fn exchange(ask: &NetAsk) -> Result<NetReply, String> {
    if !valid(&ask.url) { return Err("URL no admitida".into()) }
    let n = unique();
    let own = |what: &str| private_dir().join(format!("{n}-{what}"));
    let (heads, sent, mine) = (own("cabeceras"), own("cuerpo"), own("cookies"));
    let asker = Asker { from: &ask.from, top: false, post: false };
    let before = if ask.cookies { JAR.lock().unwrap().as_ref().map(|j| (j.path.clone(), asker.jar(&j.rows))) } else { None };
    let mut cmd = Command::new("curl");
    cmd.args(["-q", "-gsS", "--max-redirs", "8", "--proto", "=https,http", "--proto-redir", if ask.url.starts_with("https:") { "=https" } else { "=https,http" }, "--max-time", "25", "--max-filesize", MOST_BYTES, "-A", agent_now(), "-H", "Accept-Language: es-ES,es;q=0.9", "-H", "@-", "-D"]).arg(&heads);
    // En fetch y XHR es el motor el que revisa cada salto antes de enviarlo.
    if ask.frame { cmd.args(["-L", "-H", "Sec-Fetch-Mode: navigate"]); }
    squeeze(&mut cmd);
    if let Some((_, text)) = &before {
        fs::write(&mine, text).map_err(|e| e.to_string())?;
        cmd.arg("-b").arg(&mine).arg("-c").arg(&mine);
    }
    if let Some(from) = referer(&ask.from, &ask.url) { cmd.arg("-e").arg(from); }
    let near = relation(Some(&ask.from), &ask.url);
    for h in [format!("Sec-Fetch-Site: {near}"), format!("Sec-Fetch-Dest: {}", if ask.frame { "iframe" } else { "empty" })] { cmd.arg("-H").arg(h); }
    match (&ask.body, ask.method.as_str()) {
        (_, "HEAD") => { cmd.arg("-I"); }
        (Some(b), m) => {
            fs::write(&sent, b).map_err(|e| e.to_string())?;
            let mut at = std::ffi::OsString::from("@");
            at.push(&sent);
            cmd.arg("--data-binary").arg(at);
            if m != "POST" { cmd.args(["-X", m]); }
        }
        (None, "GET") => {}
        (None, "POST") => { cmd.args(["--data-binary", ""]); }
        (None, m) => { cmd.args(["-X", m]); }
    }
    cmd.args(["-w", "\n%{http_code}\n%{url_effective}", "--", &ask.url]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    no_window(&mut cmd);
    let run = || -> Result<NetReply, String> {
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        if let Some(mut input) = child.stdin.take() {
            for (k, v) in &ask.headers { let _ = writeln!(input, "{k}: {v}"); }
            if ask.body.is_some() && !ask.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) { let _ = writeln!(input, "Content-Type:"); }
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).chars().take(200).collect()) }
        let mut parts = out.stdout.rsplitn(3, |b| *b == b'\n');
        let url = String::from_utf8_lossy(parts.next().unwrap_or_default()).trim().to_owned();
        let status = String::from_utf8_lossy(parts.next().unwrap_or_default()).trim().parse().map_err(|_| "HTTP")?;
        let body = if ask.method == "HEAD" { vec![] } else { parts.next().unwrap_or_default().to_vec() };
        let raw = String::from_utf8_lossy(&fs::read(&heads).unwrap_or_default()).replace('\r', "");
        // Con redirecciones hay varios bloques: vale el último.
        let last = raw.trim_end().rsplit("\n\n").next().unwrap_or("").to_owned();
        let mut lines = last.lines();
        let message = lines.next().unwrap_or("").splitn(3, ' ').nth(2).unwrap_or("").to_owned();
        let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect();
        Ok(NetReply { status, message, url, headers, body })
    };
    let got = { let mut run = run; run() };
    if let (Some((path, before)), Ok(_)) = (&before, &got) {
        let after = fs::read_to_string(&mine).unwrap_or_default();
        merge_cookies(path, before, &after, &heads)
    }
    for f in [&heads, &sent, &mine] { let _ = fs::remove_file(f); }
    got
}

/// Las cookies que duran más que el programa: las que tienen fecha.
pub fn lasting_cookies() -> String {
    let jar = JAR.lock().unwrap();
    let now = unix_now();
    let rows = jar.as_ref().map(|j| j.rows.as_slice()).unwrap_or_default();
    let mut text = serialize_refs(&rows.iter().filter(|r| r.expires > now).collect::<Vec<_>>());
    // Hasta dónde puede viajar cada una, en líneas que `curl` se salta.
    let all = limits();
    for r in rows.iter().filter(|r| r.expires > now) { if let Some(v) = all.get(&limit_name(r)) { text += &format!("#SameSite\t{}\t{}\t{}\t{v}\n", r.domain, r.path, r.name) } }
    text
}
/// Devuelve a su sitio las de la última vez. Las que ya se tengan mandan.
pub fn bring_cookies(text: &str) {
    for l in text.lines().filter_map(|l| l.strip_prefix("#SameSite\t")) {
        let f: Vec<&str> = l.split('\t').collect();
        if let ([d, p, n, v], mut all) = (&f[..], limits()) { if let Ok(v @ 1..=3) = v.parse() { all.entry((d.trim_start_matches('.').to_ascii_lowercase(), p.to_string(), n.to_string())).or_insert(v); } }
    }
    let mut jar = JAR.lock().unwrap();
    let Some(jar) = jar.as_mut() else { return };
    let mut rows = jar.rows.clone();
    let now = unix_now();
    for r in parse_jar_text(text) { if r.expires > now && !rows.iter().any(|o| o.name == r.name && o.domain == r.domain && o.path == r.path) { rows.push(r) } }
    jar.save(rows);
}
pub fn forget_cookies() { let mut jar = JAR.lock().unwrap(); limits().clear(); if let Some(j) = jar.as_mut() { j.save(vec![]) } }

/// Pasa a las cookies de todos lo que ha cambiado en las de una petición.
fn merge_cookies(path: &Path, before: &str, after: &str, heads: &Path) {
    let (old, new) = (parse_jar_text(before), parse_jar_text(after));
    let headers = fs::read(heads).unwrap_or_default();
    with_jar(path, |jar| {
        note_limits(&String::from_utf8_lossy(&headers), &new);
        if let Some(rows) = merged(&jar.rows, &old, &new) { jar.save(rows) }
    });
}
fn merged(now: &[CookieRow], old: &[CookieRow], new: &[CookieRow]) -> Option<Vec<CookieRow>> {
    let same = |a: &CookieRow, b: &CookieRow| a.name == b.name && a.domain == b.domain && a.path == b.path;
    let gone = |r: &CookieRow| old.iter().any(|o| same(o, r)) && !new.iter().any(|n| same(n, r));
    // También cuenta que la misma cookie haya pasado a ser HttpOnly o Secure.
    let fresh: Vec<&CookieRow> = new.iter().filter(|n| !old.contains(n)).collect();
    if fresh.is_empty() && !now.iter().any(gone) { return None }
    let mut rows: Vec<_> = now.iter().filter(|r| !gone(r) && !fresh.iter().any(|f| same(f, r))).cloned().collect();
    rows.extend(fresh.into_iter().cloned());
    Some(rows)
}

pub fn http_request(
    _: &str,
    url: &str,
    headers: &[(String, String)],
    _: &[u8],
    follow: bool,
    _: i32,
    _: i32,
) -> Result<Response, String> {
    if !valid(url) {
        return Err("URL no admitida".into());
    }
    if follow && headers.is_empty() {
        let k = cache::get(url, || request(url, headers, follow).map(|(r, rule)| { let mime = r.headers.first().map(|h| h.1.clone()).unwrap_or_default(); cache::kept(r.status, mime, url.to_owned(), r.body, &rule) }))?;
        return Ok(Response { status: k.status, message: String::new(), headers: vec![("Content-Type".into(), k.mime), ("Location".into(), String::new())], body: k.body.to_vec() });
    }
    request(url, headers, follow).map(|r| r.0)
}

fn request(url: &str, headers: &[(String, String)], follow: bool) -> Result<(Response, String), String> {
    let mut cmd = Command::new("curl");
    cmd.args(["-q", "-gsS"]);
    squeeze(&mut cmd);
    if follow {
        cmd.arg("-L");
    }
    if !headers.is_empty() {
        cmd.args(["-H", "@-"]).stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.args([
        "--proto",
        "=https,http",
        "--max-time",
        "25",
        "--max-filesize",
        MOST_BYTES,
        "-A",
        agent_now(),
        "-H",
        "Accept-Language: es-ES,es;q=0.9",
        "-w",
        "\n%{http_code}\n%{content_type}\n%{redirect_url}\n%header{cache-control}",
        "--",
        url,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    no_window(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(mut input) = child.stdin.take() {
        for (name, value) in headers {
            if name.contains(['\r', '\n']) || value.contains(['\r', '\n']) {
                continue;
            }
            let _ = writeln!(input, "{name}: {value}");
        }
        drop(input);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).chars().take(200).collect());
    }
    let mut parts = out.stdout.rsplitn(5, |b| *b == b'\n');
    let rule = String::from_utf8_lossy(parts.next().unwrap_or_default()).trim().to_owned();
    let location = String::from_utf8_lossy(parts.next().unwrap_or_default())
        .trim_end_matches('\r')
        .to_owned();
    let mime = String::from_utf8_lossy(parts.next().unwrap_or_default())
        .trim_end_matches('\r')
        .to_owned();
    let status: i32 = String::from_utf8_lossy(parts.next().unwrap_or_default())
        .trim()
        .parse()
        .map_err(|_| "HTTP")?;
    Ok((Response {
        status,
        message: String::new(),
        headers: vec![("Content-Type".into(), mime), ("Location".into(), location)],
        body: parts.next().unwrap_or_default().to_vec(),
    }, rule))
}

/// Loads a document with redirects, early static stage and cookie commit.
/// `early_stage` receives the scripts-disabled page as soon as HTML is parsed.
pub fn load(
    url: &str,
    jar: &Path,
    viewport: (f32, f32),
    early_stage: impl FnMut(&web::Page, &str),
) -> Result<(web::Page, String), String> {
    load_from(&Ask { url: url.to_owned(), ..Ask::default() }, jar, viewport, early_stage)
}

/// Lo que se pide al abrir una página.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    pub url: String,
    /// Tipo y contenido de un formulario enviado con POST.
    pub body: Option<(String, Vec<u8>)>,
    /// Página desde la que se va.
    pub from: String,
    /// En qué ventana se abre y quién la abrió.
    pub seat: web::live::Seat,
}

/// Lo que se cuenta a la página siguiente sobre la anterior: entera si es del
/// mismo sitio, solo el sitio si es otro, y nada si se baja de https a http.
pub fn referer(from: &str, to: &str) -> Option<String> {
    if !valid(from) || from.starts_with("https:") && !to.starts_with("https:") {
        return None;
    }
    if origin_of(from) == origin_of(to) {
        return from.split('#').next().map(str::to_owned);
    }
    let (scheme, authority, _) = split_url(from)?;
    Some(format!("{scheme}://{authority}/"))
}

/// Página abierta, su dirección y, si tiene scripts, lo que la mantiene viva.
pub type Loaded = (web::Page, String, Option<web::OpenPage>);

/// Al terminar un acceso, la primera instrucción de la página puede devolver
/// la pestaña a otro origen. Las capturas estáticas no salen del origen.
fn follow_script(from: &str, to: &str, live: bool) -> bool {
    if to.starts_with("data:") { return true }
    valid(from) && can_redirect(from, to) && (live || origin_of(from) == origin_of(to))
}

pub fn load_from(
    ask: &Ask,
    jar: &Path,
    viewport: (f32, f32),
    early_stage: impl FnMut(&web::Page, &str),
) -> Result<(web::Page, String), String> {
    load_with(ask, jar, viewport, false, early_stage).map(|(p, u, _)| (p, u))
}

pub fn load_with(
    ask: &Ask,
    jar: &Path,
    viewport: (f32, f32),
    live: bool,
    mut early_stage: impl FnMut(&web::Page, &str),
) -> Result<Loaded, String> {
    use_jar(jar);
    NARROW.store(viewport.0 <= 600.0, std::sync::atomic::Ordering::Relaxed);
    let render = |html: &str, url: &str, from: &str| match live {
        true => web::open_live(html.to_owned(), url.to_owned(), viewport, web::live::Seat { from: from.to_owned(), ..ask.seat.clone() }).ok_or("la página no se ha podido abrir".to_owned()),
        false => Ok((web::render_viewport(html, url, 1.0, true, viewport), None)),
    };
    let url = &ask.url;
    if url == "about:blank" { let (page, open) = render("<!doctype html><title></title><body></body>", url, &ask.from)?; return Ok((page, url.to_owned(), open)) }
    if let Some(html) = crate::chrome::local_about_html(url) {
        let final_url = url.to_owned();
        let early = web::render_viewport(&html, &final_url, 1.0, false, viewport);
        early_stage(&early, &final_url);
        let (page, open) = render(&html, &final_url, &ask.from)?;
        return Ok((page, final_url, open));
    }
    let mut current = url.to_owned();
    let mut from = ask.from.clone();
    let mut body = ask.body.clone();
    for _hop in 0..6 {
        let got = transfer(&current, Some(jar), body.take().as_ref(), false, true, referer(&from, &current), &from);
        // Lo que no se puede abrir también tiene su página: dice qué ha pasado.
        let told = |html: String, url: String| Ok((web::render_viewport(&html, &url, 1.0, false, viewport), url, None));
        let (raw, status, final_url, mime) = match got { Ok(g) => g, Err(e) => { web::live::diary("página", &format!("NO SE ABRE {current} : {e}")); return told(crate::notice::unreachable(&current, &e), current) } };
        if status.starts_with(['4', '5']) && raw.iter().all(u8::is_ascii_whitespace) { return told(crate::notice::refused(&final_url, &status), final_url) }
        web::live::diary("página", &format!("{status} {final_url}"));
        let html = web::decode_html(&raw, &mime);
        // Standard <meta http-equiv="refresh"> redirect (e.g. Google -> ?gbv=1).
        if let Some(target) = meta_refresh_url(&html) {
            let resolved = web::resolve_url(&final_url, &target);
            if can_redirect(&final_url, &resolved) && resolved != final_url {
                from = final_url;
                current = resolved;
                continue;
            }
        }
        let early = web::render_viewport(&without_noscript(&html), &final_url, 1.0, false, viewport);
        early_stage(&early, &final_url);
        let (page, open) = render(&html, &final_url, &from)?;
        if std::env::var_os("TOBY_REGISTRO").is_some() {
            eprintln!("{final_url}: {} de {} scripts, navega a {:?}, {} cookies", page.scripts.0, page.scripts.1, page.effects.navigation, page.effects.cookies.len());
            for line in page.script_log.iter().take(40) { eprintln!("  {}", line.chars().take(300).collect::<String>()); }
        }
        if web::live::watching() { web::live::diary("página", &format!("lista: {} de {} scripts", page.scripts.0, page.scripts.1)); for l in page.script_log.iter().filter(|l| l.starts_with("error") || l.starts_with("script sin")) { web::live::diary("aviso", l) } }
        commit_cookies(&page.effects.cookies, &final_url, jar);
        let dest = page
            .effects
            .navigation
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(dest) = dest {
            let resolved = if dest.starts_with("data:") {
                dest.to_owned()
            } else {
                web::resolve_url(&final_url, dest)
            };
            if follow_script(&final_url, &resolved, live) {
                from = final_url;
                current = resolved;
                continue;
            }
        }
        // Un formulario que se envía solo, como el de muchos inicios de sesión.
        let sent = page.effects.submit.as_ref().and_then(|h| page.sending.iter().position(|f| &f.handle == h))
            .and_then(|f| {
                let by = page.effects.submitter.as_ref().and_then(|b| page.controls.iter().position(|c| &c.handle == b));
                web::forms::request(&page.sending, &page.controls, f, by, &final_url)
            });
        if let Some(r) = sent {
            from = final_url;
            (current, body) = (r.url, r.body);
            continue;
        }
        return Ok((page, final_url, open));
    }
    Err("Demasiadas navegaciones consecutivas".into())
}

/// Downloads a document or image. Returns (body, status, effective_url, mime).
pub fn transfer(
    url: &str,
    jar: Option<&Path>,
    mut body: Option<&(String, Vec<u8>)>,
    image: bool,
    save: bool,
    mut source: Option<String>,
    from: &str,
) -> Result<(Vec<u8>, String, String, String), String> {
    if !image && url.starts_with("data:") {
        return transfer_data_url(url);
    }
    if !valid(url) {
        return Err("Solo se admiten direcciones HTTP y HTTPS".into());
    }
    // Una imagen o una fuente sin cookies puede estar ya aquí.
    if image && jar.is_none() && body.is_none() {
        let k = cache::get(url, || carry(url, None, None, true, false, source.as_deref(), "").map(|r| cache::kept(r.status.parse().unwrap_or(0), r.mime, r.url, r.raw, &r.rule)))?;
        return Ok((k.body.to_vec(), k.status.to_string(), k.url, k.mime));
    }
    // En cada salto se vuelve a limitar Referer. Una vez recortado al origen,
    // no se recuperan el camino ni los parámetros, ni siquiera al volver.
    let mut at = url.to_owned();
    for _ in 0..=8 {
        let r = carry(&at, jar, body, image, save, source.as_deref(), from)?;
        if image && body.is_none() || r.next.is_empty() || !matches!(r.status.as_str(), "301" | "302" | "303" | "307" | "308") {
            return Ok((r.raw, r.status, r.url, r.mime));
        }
        if !can_redirect(&r.url, &r.next) { return Err("Redirección no válida".into()) }
        if !matches!(r.status.as_str(), "307" | "308") { body = None }
        source = source.as_deref().and_then(|u| referer(u, &r.next));
        at = r.next;
    }
    Err("Demasiadas redirecciones".into())
}

fn can_redirect(current: &str, next: &str) -> bool {
    let https = |u: &str| u.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("https:"));
    valid(next) && (!https(current) || https(next))
}

struct Carried { raw: Vec<u8>, status: String, url: String, mime: String, rule: String, next: String }
fn carry(url: &str, jar: Option<&Path>, body: Option<&(String, Vec<u8>)>, image: bool, save: bool, referer: Option<&str>, from: &str) -> Result<Carried, String> {
    let asker = Asker { from, top: true, post: body.is_some() };
    let n = unique();
    let (mine, heads) = (private_dir().join(format!("{n}-ida")), private_dir().join(format!("{n}-vuelta")));
    let before = jar.map(|j| with_jar(j, |j| asker.jar(&j.rows)));
    let out = carry_with(url, before.as_deref().map(|b| (b, mine.as_path(), heads.as_path())), body, image, save, referer);
    if let (Some(before), Some(j), true, Ok(_)) = (&before, jar, save, &out) {
        let after = fs::read_to_string(&mine).unwrap_or_default();
        merge_cookies(j, before, &after, &heads);
    }
    for f in [&mine, &heads] { let _ = fs::remove_file(f); }
    out
}
/// `jar`: las cookies que van, dónde ponerlas y dónde dejar las cabeceras.
fn carry_with(url: &str, jar: Option<(&str, &Path, &Path)>, body: Option<&(String, Vec<u8>)>, image: bool, save: bool, referer: Option<&str>) -> Result<Carried, String> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        if image && body.is_none() { "-gsSL" } else { "-gsS" },
        "--proto",
        "=https,http",
        "--max-redirs",
        "8",
        "--max-time",
        if image { "6" } else { "25" },
        "--max-filesize",
        if image { "2000000" } else { MOST_BYTES },
        "-A",
        agent_now(),
        "-H",
        "Accept-Language: es-ES,es;q=0.9",
    ]);
    squeeze(&mut cmd);
    if let Some((text, mine, heads)) = jar {
        fs::write(mine, text).map_err(|e| e.to_string())?;
        cmd.arg("-b").arg(mine).arg("-D").arg(heads);
    }
    if image {
        cmd.args([
            "--proto-redir",
            if url.starts_with("https:") {
                "=https"
            } else {
                "=https,http"
            },
        ]);
    }
    if save {
        if let Some((_, mine, _)) = jar {
            cmd.arg("-c").arg(mine);
        }
    }
    // La URL efectiva incluye los cambios de HSTS. La siguiente aún no se ha pedido.
    cmd.args(["-w", "\n%{http_code}\n%{url_effective}\n%{redirect_url}\n%{content_type}\n%header{cache-control}"]);
    if let Some((kind, _)) = body {
        cmd.args(["-H", &format!("Content-Type: {kind}"), "--data-binary", "@-"]);
        // Quien recibe un formulario puede comprobar de qué sitio sale.
        let from = referer.and_then(crate::web::ecma::net::origin);
        cmd.args(["-H", &format!("Origin: {}", from.as_deref().unwrap_or("null"))]);
    }
    if !image { cmd.args(["-H", "Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"]); }
    if !image { for h in [format!("Sec-Fetch-Site: {}", relation(referer, url)), "Sec-Fetch-Mode: navigate".into(), "Sec-Fetch-Dest: document".into()] { cmd.arg("-H").arg(h); } }
    if let Some(r) = referer {
        cmd.arg("-e").arg(r);
    }
    cmd.arg("--").arg(url);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    no_window(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(mut input) = child.stdin.take() {
        if let Some((_, b)) = body {
            let _ = input.write_all(b);
        }
        drop(input);
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).chars().take(200).collect());
    }
    let mut parts = out.stdout.rsplitn(6, |b| *b == b'\n');
    let rule = String::from_utf8_lossy(parts.next().unwrap_or_default()).trim().to_owned();
    let mime = String::from_utf8_lossy(parts.next().unwrap_or_default())
        .trim_end_matches('\r')
        .to_owned();
    let next = String::from_utf8_lossy(parts.next().unwrap_or_default()).trim_end_matches('\r').to_owned();
    let target = String::from_utf8_lossy(parts.next().unwrap_or_default())
        .trim_end_matches('\r')
        .to_owned();
    let status = String::from_utf8_lossy(parts.next().unwrap_or_default())
        .trim()
        .to_owned();
    let raw = parts.next().unwrap_or_default().to_vec();
    if !valid(&target) {
        return Err("Destino no valido".into());
    }
    Ok(Carried { raw, status, url: target, mime, rule, next })
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn percent_decode(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes = input.as_bytes();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() % 4 != 0 {
        return Err("base64 longitud invalida".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (chunk_idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let last = chunk_idx == bytes.len() / 4 - 1;
        let a = val(chunk[0]).ok_or("base64 char")?;
        let b = val(chunk[1]).ok_or("base64 char")?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        if pad2 && !pad3 {
            return Err("base64 padding".into());
        }
        if (pad2 || pad3) && !last {
            return Err("base64 padding anticipado".into());
        }
        let c = if pad2 {
            0
        } else {
            val(chunk[2]).ok_or("base64 char")?
        };
        let d = if pad3 {
            0
        } else {
            val(chunk[3]).ok_or("base64 char")?
        };
        let triple = (a << 18) | (b << 12) | (c << 6) | d;
        out.push((triple >> 16) as u8);
        if !pad2 {
            out.push((triple >> 8) as u8);
        }
        if !pad3 {
            out.push(triple as u8);
        }
    }
    Ok(out)
}

fn transfer_data_url(url: &str) -> Result<(Vec<u8>, String, String, String), String> {
    let rest = &url[5..];
    let comma = rest.find(',').ok_or("data URL sin coma")?;
    let header = &rest[..comma];
    let payload = &rest[comma + 1..];
    let lower = header.to_ascii_lowercase();
    let is_b64 = lower.split(';').any(|p| p.trim() == "base64");
    let mime = if header.is_empty() || header.starts_with(';') {
        "text/plain;charset=US-ASCII".to_owned()
    } else {
        header.to_owned()
    };
    let decoded_bytes = percent_decode(payload);
    let raw = if is_b64 {
        let text = String::from_utf8(decoded_bytes).map_err(|_| "data base64 utf8")?;
        base64_decode(&text)?
    } else {
        decoded_bytes
    };
    if raw.len() > 8_000_000 {
        return Err("data URL demasiado grande".into());
    }
    Ok((raw, "200".into(), url.to_owned(), mime))
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CookieRow {
    domain: String,
    flag: bool,
    path: String,
    secure: bool,
    expires: i64,
    name: String,
    value: String,
    http_only: bool,
}

fn parse_jar_text(text: &str) -> Vec<CookieRow> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let (http_only, body_line) = if line.len() > 10 && line[..10].eq_ignore_ascii_case("#httponly_") {
            (true, &line[10..])
        } else if line.starts_with('#') {
            continue;
        } else {
            (false, line)
        };
        let f: Vec<&str> = body_line.split('\t').collect();
        if f.len() < 6 {
            continue;
        }
        rows.push(CookieRow {
            domain: f[0].to_owned(),
            flag: f[1].eq_ignore_ascii_case("TRUE"),
            path: f[2].to_owned(),
            secure: f[3].eq_ignore_ascii_case("TRUE"),
            expires: f[4].trim().parse::<i64>().unwrap_or(0),
            name: f[5].to_owned(),
            value: f.get(6).copied().unwrap_or("").to_owned(),
            http_only,
        });
    }
    rows
}

fn serialize_jar(rows: &[CookieRow]) -> String {
    serialize_refs(&rows.iter().collect::<Vec<_>>())
}

fn serialize_refs(rows: &[&CookieRow]) -> String {
    let mut out = String::from(
        "# Netscape HTTP Cookie File\n# Written by asteroid-desktop.\n\n",
    );
    for r in rows {
        out.push_str(&format!(
            "{}{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            if r.http_only { "#HttpOnly_" } else { "" },
            r.domain,
            if r.flag { "TRUE" } else { "FALSE" },
            r.path,
            if r.secure { "TRUE" } else { "FALSE" },
            r.expires,
            r.name,
            r.value
        ));
    }
    out
}

fn month_num(s: &str) -> Option<i64> {
    match s.to_ascii_lowercase().as_str() {
        "jan" => Some(1),
        "feb" => Some(2),
        "mar" => Some(3),
        "apr" => Some(4),
        "may" => Some(5),
        "jun" => Some(6),
        "jul" => Some(7),
        "aug" => Some(8),
        "sep" => Some(9),
        "oct" => Some(10),
        "nov" => Some(11),
        "dec" => Some(12),
        _ => None,
    }
}

/// Days since 1970-01-01 (civil calendar conversion).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn parse_http_date(s: &str) -> Option<i64> {
    // Supports IMF-fixdate ("Sun, 06 Nov 1994 08:49:37 GMT") and common variants.
    let cleaned = s.trim();
    let rest = if let Some((_, after_comma)) = cleaned.split_once(',') {
        after_comma.trim()
    } else {
        cleaned
    };
    let tokens: Vec<&str> = rest.split_whitespace().collect();
    if tokens.is_empty() {
        return None;
    }
    if month_num(tokens[0]).is_some() && tokens.len() >= 4 {
        // asctime without weekday: "Nov 6 08:49:37 1994"
        return civil_to_ts(tokens[1], tokens[0], tokens[3], tokens[2]);
    }
    if tokens.len() >= 5
        && tokens[0].parse::<i64>().is_err()
        && month_num(tokens[1]).is_some()
    {
        // asctime with weekday: "Sun Nov  6 08:49:37 1994"
        return civil_to_ts(tokens[2], tokens[1], tokens[4], tokens[3]);
    }
    if tokens[0].contains('-') && tokens.len() >= 2 {
        // RFC 850: "06-Nov-94 08:49:37 GMT"
        let parts: Vec<&str> = tokens[0].split('-').collect();
        if parts.len() == 3 {
            return civil_to_ts(parts[0], parts[1], parts[2], tokens[1]);
        }
        return None;
    }
    if tokens.len() >= 4 {
        // IMF-fixdate: "06 Nov 1994 08:49:37 GMT"
        return civil_to_ts(tokens[0], tokens[1], tokens[2], tokens[3]);
    }
    None
}

fn civil_to_ts(d: &str, mon: &str, y: &str, hms: &str) -> Option<i64> {
    let day: i64 = d.trim_matches(|c: char| !c.is_ascii_digit()).parse().ok()?;
    let month = month_num(mon)?;
    let mut year: i64 = y.trim_matches(|c: char| !c.is_ascii_digit()).parse().ok()?;
    if year < 100 {
        year += if year < 70 { 2000 } else { 1900 };
    }
    let hms_clean: String = hms.chars().filter(|c| c.is_ascii_digit() || *c == ':').collect();
    let t: Vec<&str> = hms_clean.split(':').collect();
    if t.len() < 2 {
        return None;
    }
    let hh: i64 = t[0].parse().ok()?;
    let mm: i64 = t[1].parse().ok()?;
    let ss: i64 = t.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    Some(days_from_civil(year, month, day) * 86400 + hh * 3600 + mm * 60 + ss)
}

/// Stores `document.cookie` assignments from an HTTPS document into the jar.
pub fn commit_cookies(cookies: &[String], page_url: &str, path: &Path) {
    if !cookies.is_empty() { with_jar(path, |j| apply_cookies(j, cookies, page_url)) }
}

fn apply_cookies(jar: &mut Jar, cookies: &[String], page_url: &str) {
    let Some((scheme, _authority, host)) = split_url(page_url) else {
        return;
    };
    if scheme != "https" || host.is_empty() {
        return;
    }
    let mut rows = jar.rows.clone();
    let now = unix_now();

    for assignment in cookies {
        let parts: Vec<String> = assignment.split(';').map(|s| s.trim().to_owned()).collect();
        if parts.is_empty() || parts[0].is_empty() {
            continue;
        }
        let (name, value) = match parts[0].split_once('=') {
            Some((n, v)) => (n.trim(), v.trim()),
            None => (parts[0].as_str(), ""),
        };
        if name.is_empty()
            || !name.is_ascii()
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            continue;
        }
        if !value
            .chars()
            .all(|c| (c as u32) > 32 && (c as u32) < 127 && !matches!(c, '"' | '\\' | ','))
        {
            continue;
        }
        let mut attrs: HashMap<String, String> = HashMap::new();
        for p in &parts[1..] {
            let (k, v) = match p.split_once('=') {
                Some((k, v)) => (k.trim().to_ascii_lowercase(), v.trim().to_owned()),
                None => (p.trim().to_ascii_lowercase(), String::new()),
            };
            attrs.entry(k).or_insert(v);
        }
        if attrs.contains_key("httponly") {
            continue;
        }
        let shared = attrs.get("domain").is_some_and(|d| d.trim_start_matches('.').contains('.'));
        let domain = attrs
            .get("domain")
            .map(|d| d.trim_start_matches('.').to_ascii_lowercase())
            .unwrap_or_else(|| host.clone());
        if domain.is_empty() || (domain != host && !host.ends_with(&format!(".{domain}"))) {
            continue;
        }
        let limit = attrs.get("samesite").and_then(|v| limit_of(v));
        if !attrs.contains_key("secure") && (limit == Some(3) || name.starts_with("__Secure-") || name.starts_with("__Host-")) { continue }
        if name.starts_with("__Host-")
            && (attrs.contains_key("domain")
                || attrs.get("path").map(|s| s.as_str()) != Some("/"))
        {
            continue;
        }
        let owner = if shared { format!(".{domain}") } else { host.clone() };
        let mut cookie_path = attrs.get("path").cloned().unwrap_or_default();
        if !cookie_path.starts_with('/') {
            cookie_path = default_path_of(page_url);
        }
        // La cookie de servidor de otro sitio puede tener el mismo nombre.
        if rows.iter().any(|r| r.http_only && r.name == name && r.domain == owner && r.path == cookie_path
            && (r.expires == 0 || r.expires > now)) { continue }
        let mut expiry: Option<i64> = None;
        if let Some(ma) = attrs.get("max-age") {
            match ma.parse::<i64>().ok().and_then(|n| now.checked_add(n)) {
                Some(t) => expiry = Some(t),
                None => continue,
            }
        } else if let Some(exp) = attrs.get("expires") {
            match parse_http_date(exp) {
                Some(t) => expiry = Some(t),
                None => continue,
            }
        }
        if let Some(e) = expiry {
            if e <= now {
                rows.retain(|r| !(r.name == name && r.domain == owner && r.path == cookie_path));
                continue;
            }
        }
        let row = CookieRow {
            domain: owner,
            flag: shared,
            path: cookie_path,
            secure: true,
            expires: expiry.unwrap_or(0),
            name: name.to_owned(),
            value: value.to_owned(),
            http_only: false,
        };
        set_limit(&row, limit);
        if let Some(slot) = rows
            .iter_mut()
            .find(|r| r.name == row.name && r.domain == row.domain && r.path == row.path)
        {
            *slot = row;
        } else {
            rows.push(row);
        }
    }
    jar.save(rows);
}

type Drawn = ([f32; 4], Vec<(u32, Vec<Vec<(f32, f32)>>)>);
/// Los SVG que han llegado como imagen, para dibujarlos otra vez a la medida en
/// que se ven: estirar sus puntos los dejaría borrosos.
static DRAWINGS: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<u64, std::sync::Arc<Drawn>>>> = std::sync::LazyLock::new(Default::default);
fn face(img: &RgbaImage) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (img.width(), img.height(), img.as_raw()).hash(&mut h);
    h.finish()
}
pub fn redraw(img: &RgbaImage, w: u32, h: u32) -> Option<tiny_skia::Pixmap> {
    let all = DRAWINGS.lock().unwrap_or_else(|e| e.into_inner());
    if all.is_empty() || w > 4000 || h > 4000 { return None }
    let d = all.get(&face(img))?.clone();
    drop(all);
    Some(sketch(&d, w, h).pixmap)
}
fn sketch((view, shapes): &Drawn, w: u32, h: u32) -> crate::paint::Canvas {
    let mut c = crate::paint::Canvas::blank(w, h);
    let k = (w as f32 / view[2]).min(h as f32 / view[3]);
    c.draw_shapes(shapes, k, (w as f32 - view[2] * k) / 2.0 - view[0] * k, (h as f32 - view[3] * k) / 2.0 - view[1] * k);
    c
}

/// Un SVG como imagen, a su medida.
fn draw_picture(text: &str) -> Option<RgbaImage> {
    let ((w, h), view, shapes) = crate::web::picture(text)?;
    let (pw, ph) = (w.round().clamp(1.0, 2000.0) as u32, h.round().clamp(1.0, 2000.0) as u32);
    let d = (view, shapes);
    let mut raw = sketch(&d, pw, ph).pixmap.data().to_vec();
    // El lienzo guarda el color ya multiplicado por su transparencia.
    for p in raw.chunks_exact_mut(4) { let a = p[3] as u32; if a != 0 && a != 255 { for v in &mut p[..3] { *v = ((*v as u32 * 255 + a / 2) / a).min(255) as u8 } } }
    let img = RgbaImage::from_raw(pw, ph, raw)?;
    let mut all = DRAWINGS.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() > 2000 { all.clear() }
    all.insert(face(&img), std::sync::Arc::new(d));
    Some(img)
}

pub fn decode_image(bytes: &[u8]) -> Option<RgbaImage> {
    if bytes.len() < 8 || bytes.len() > 12_000_000 {
        return None;
    }
    if bytes[..bytes.len().min(2000)].windows(4).any(|w| w == b"<svg") { return draw_picture(&String::from_utf8_lossy(bytes)) }
    let r1 = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let fmt = r1.format()?;
    if !matches!(
        fmt,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP
    ) {
        return None;
    }
    let (w, h) = r1.into_dimensions().ok()?;
    if !(1..=6000).contains(&w) || !(1..=6000).contains(&h) {
        return None;
    }
    let mut r2 = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(6000);
    limits.max_image_height = Some(6000);
    limits.max_alloc = Some(160 * 1024 * 1024);
    r2.limits(limits);
    r2.decode().ok().map(|d| d.to_rgba8())
}

pub fn decode_inline_image(raw_src: &str) -> Option<RgbaImage> {
    if let Some((_, text)) = raw_src.strip_prefix("data:image/svg+xml").and_then(|r| r.split_once(',')).filter(|r| !r.0.contains("base64")) { return draw_picture(&String::from_utf8_lossy(&percent_decode(text))) }
    let (head, payload) = raw_src.split_once(";base64,")?;
    if !head.to_ascii_lowercase().starts_with("data:image/") {
        return None;
    }
    let raw = base64_decode(payload).ok()?;
    if raw.is_empty() || raw.len() > 2_000_000 {
        return None;
    }
    let magic_ok = raw.starts_with(b"\x89PNG\r\n\x1a\n")
        || raw.starts_with(b"\xff\xd8")
        || raw.starts_with(b"GIF8")
        || raw.starts_with(b"RIFF")
        || head.contains("svg");
    if !magic_ok {
        return None;
    }
    decode_image(&raw)
}

thread_local! {
    /// Las fuentes de quien mide y dibuja en este hilo, con las de la página
    /// que ya se han bajado.
    static BOOK: std::cell::RefCell<crate::fonts::FontBook> = std::cell::RefCell::new(crate::fonts::FontBook::new());
    static ADDED: std::cell::RefCell<Vec<crate::web::FontFace>> = const { std::cell::RefCell::new(vec![]) };
}
/// Dónde cae cada elemento de un documento, desde su principio.
pub fn place(page: &crate::web::Page, base: &str, dims: &std::collections::HashMap<String, (u32, u32)>, scrolls: &std::collections::HashMap<String, f32>, size: (f32, f32)) -> Vec<(String, [f32; 4])> {
    use crate::layout;
    let mut tree = layout::Tree::from_visuals(&page.visuals, base);
    if !scrolls.is_empty() { for e in &mut tree.elems { if let Some(y) = scrolls.get(&e.handle) { e.scroll = *y } } }
    if !page.faces.is_empty() {
        for f in layout::faces_used(&tree, &page.faces) {
            if ADDED.with_borrow(|a| a.contains(&f)) { continue }
            let Some(data) = kept_font(&f.url) else { continue };
            BOOK.with_borrow_mut(|b| b.add(&f, data.to_vec()));
            ADDED.with_borrow_mut(|a| a.push(f));
        }
    }
    BOOK.with_borrow(|b| { let (frags, root, _) = layout::compute_layout(&tree, b, dims, size); layout::boxes(&tree, &frags, root) })
}
/// Letras para dibujarlas en un lienzo.
pub fn letters(family: u16, px: f32, bold: bool, italic: bool, mono: bool, text: &str) -> crate::web::ecma::canvas::Letters {
    BOOK.with_borrow(|b| { let (shapes, wide, up, down) = b.shapes_of(crate::fonts::FontKey::new(px, bold, italic, mono).of(family), text); crate::web::ecma::canvas::Letters { shapes, wide, up, down } })
}
/// Una imagen, ya abierta, para un lienzo: medida y RGBA.
pub fn photo(url: &str) -> Option<(u32, u32, Vec<u8>)> {
    let img = if url.starts_with("data:") { decode_inline_image(url)? } else {
        if !valid(url) { return None }
        let (raw, status, _, _) = transfer(url, None, None, true, false, None, "").ok()?;
        if status != "200" { return None }
        decode_image(&raw)?
    };
    Some((img.width(), img.height(), img.into_raw()))
}

static KEPT_FONTS: std::sync::Mutex<Vec<(String, std::sync::Arc<Vec<u8>>)>> = std::sync::Mutex::new(Vec::new());
fn kept_font(url: &str) -> Option<std::sync::Arc<Vec<u8>>> { KEPT_FONTS.lock().ok()?.iter().find(|k| k.0 == url).map(|k| k.1.clone()) }
/// Fuente de una página, ya lista para usar. Se guarda por si la pide otra.
pub fn fetch_font(url: &str) -> Option<Vec<u8>> {
    if let Some(d) = kept_font(url) { return Some(d.to_vec()) }
    let raw = if let Some((_, b)) = url.strip_prefix("data:").and_then(|u| u.split_once(";base64,")) { base64_decode(b).ok()? } else {
        if !valid(url) { return None }
        let (raw, status, _, _) = transfer(url, None, None, true, false, None, "").ok()?;
        if status != "200" { return None }
        raw
    };
    let data = crate::woff::open(&raw)?;
    if let Ok(mut k) = KEPT_FONTS.lock() { if k.iter().map(|x| x.1.len()).sum::<usize>() > 64 << 20 { k.clear() } k.push((url.to_owned(), std::sync::Arc::new(data.clone()))) }
    Some(data)
}

pub struct ImageLoaded {
    pub page_id: u64,
    pub key: String,
    pub image: RgbaImage,
}

/// Cuántas imágenes baja una página, y cuántas a la vez.
const MOST_IMAGES: usize = 400;
const IMAGES_AT_ONCE: usize = 8;

/// Fetches the images of a page in background threads.
/// Never writes to the shared cookie jar: same-origin requests read a temporary
/// copy and cross-origin requests carry no cookies at all.
pub fn fetch_images_async(
    candidates: Vec<String>,
    page_url: String,
    jar: Option<PathBuf>,
    page_id: u64,
    tx: Sender<ImageLoaded>,
) {
    std::thread::spawn(move || {
        let page_origin = origin_of(&page_url);
        let mut list = Vec::new();
        for key in candidates.into_iter().take(MOST_IMAGES) {
            if key.starts_with("data:image/") && (key.contains(";base64,") || key.starts_with("data:image/svg+xml")) {
                if let Some(img) = decode_inline_image(&key) {
                    let _ = tx.send(ImageLoaded {
                        page_id,
                        key: key.clone(),
                        image: img,
                    });
                }
                continue;
            }
            if !valid(&key) {
                continue;
            }
            let origin = origin_of(&key);
            let scheme_https = key.to_ascii_lowercase().starts_with("https:");
            let same_origin = origin.is_some() && origin == page_origin;
            if !same_origin && !scheme_https {
                continue;
            }
            list.push((key, same_origin));
        }

        let tmp_jar: Option<PathBuf> = jar.filter(|p| p.exists()).and_then(|src| {
            let dst = private_dir().join(format!(
                "asteroid-img-jar-{}-{}.txt",
                std::process::id(),
                page_id
            ));
            match fs::copy(&src, &dst) {
                Ok(_) => Some(dst),
                Err(_) => None,
            }
        });

        warm(&list.iter().filter(|i| !i.1).map(|i| i.0.clone()).collect::<Vec<_>>());
        // Por orden: las de arriba se ven antes.
        let queue = std::sync::Mutex::new(list.into_iter());
        std::thread::scope(|scope| {
            for _ in 0..IMAGES_AT_ONCE {
                let (tx, queue, tmp_jar) = (tx.clone(), &queue, &tmp_jar);
                scope.spawn(move || while let Some((key, same_origin)) = { let next = queue.lock().ok().and_then(|mut q| q.next()); next } {
                    let jar_ref = if same_origin { tmp_jar.as_deref() } else { None };
                    for attempt in 0..2 {
                        match transfer(&key, jar_ref, None, true, false, None, "") {
                            Ok((raw, status, _, _)) => {
                                if status == "200" {
                                    if let Some(image) = decode_image(&raw) {
                                        // Si nadie escucha, la página se ha cerrado.
                                        if tx.send(ImageLoaded { page_id, key, image }).is_err() { return }
                                    }
                                }
                                break;
                            }
                            Err(_) => {
                                if attempt == 0 {
                                    std::thread::sleep(Duration::from_millis(400));
                                }
                            }
                        }
                    }
                });
            }
        });
        if let Some(p) = tmp_jar {
            let _ = fs::remove_file(p);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_is_kept_where_nobody_else_can_read() {
        let dir = private_dir();
        assert!(dir.is_dir());
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(dir).unwrap().permissions()) & 0o777, 0o700);
        assert!(make_private(dir).is_err(), "no se usa una que ya estaba");
        // El 4 000 000 000 no puede ser de nadie; el nuestro sí.
        let (old, live) = (std::env::temp_dir().join("asteroid-desktop-cookies-4000000000.txt"), std::env::temp_dir().join(format!("asteroid-desktop-cookies-{}.txt", std::process::id())));
        fs::write(&old, "x").unwrap();
        fs::write(&live, "x").unwrap();
        sweep();
        if cfg!(target_os = "linux") { assert!(!old.exists()) }
        assert!(live.exists());
        let _ = (fs::remove_file(&old), fs::remove_file(&live));
    }

    /// Un sitio que para a quien no conoce, le da un permiso al enviar un
    /// formulario y lo devuelve a donde iba.
    #[test]
    fn a_permission_given_on_the_way_is_kept() {
        use std::io::{BufRead, BufReader, Read};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let home = format!("http://{}", server.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = seen.clone();
        std::thread::spawn(move || for c in server.incoming().flatten() {
            let mut r = BufReader::new(c);
            let (mut top, mut line, mut size) = (String::new(), String::new(), 0);
            while r.read_line(&mut line).is_ok_and(|n| n > 2) { if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") { size = n.trim().parse().unwrap() } top += &line; line.clear() }
            let mut body = vec![0; size];
            let _ = r.read_exact(&mut body);
            let ok = top.contains("permiso=si");
            log.lock().unwrap().push(format!("{} origin={} permiso={ok} {}", top.lines().next().unwrap_or(""), top.contains("Origin:"), String::from_utf8_lossy(&body)));
            let reply = if top.starts_with("POST") { "HTTP/1.1 302 x\r\nLocation: /busca?q=1\r\nSet-Cookie: permiso=si; path=/; HttpOnly; expires=Thu, 31-Dec-2099 23:00:00 GMT\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned() } else { format!("HTTP/1.1 200 x\r\nContent-Type: text/html\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}", if ok { "si" } else { "no" }) };
            let _ = r.get_mut().write_all(reply.as_bytes());
        });
        let jar = private_dir().join("permiso.txt");
        fs::write(&jar, "# Netscape HTTP Cookie File\n").unwrap();
        let (raw, status, end, _) = transfer(&format!("{home}/paso"), Some(&jar), Some(&("application/x-www-form-urlencoded".into(), b"a=1".to_vec())), false, true, Some(format!("{home}/paso")), &home).unwrap();
        assert_eq!((raw.as_slice(), status.as_str(), end), (b"si".as_slice(), "200", format!("{home}/busca?q=1")));
        assert_eq!(*seen.lock().unwrap(), ["POST /paso HTTP/1.1 origin=true permiso=false a=1", "GET /busca?q=1 HTTP/1.1 origin=false permiso=true "]);
        // Y vale para la siguiente visita.
        assert_eq!(transfer(&format!("{home}/busca"), Some(&jar), None, false, true, None, "").unwrap().0, b"si");
        let _ = fs::remove_file(&jar);
    }

    #[test]
    fn a_request_says_how_far_it_goes() {
        for (a, b, want) in [("https://a.b.org/x", "https://a.b.org/y", "same-origin"), ("https://a.b.org/", "https://c.b.org/", "same-site"), ("http://b.org/", "https://b.org/", "cross-site"), ("https://a.co.uk/", "https://b.co.uk/", "cross-site"), ("https://x.a.co.uk/", "https://a.co.uk/", "same-site"), ("http://127.0.0.1:1/", "http://127.0.0.1:2/", "same-site"), ("http://10.0.0.1/", "http://9.0.0.1/", "cross-site")] { assert_eq!(relation(Some(a), b), want, "{a} {b}") }
        assert_eq!(relation(None, "https://a.org/"), "none");
    }
    #[test]
    fn cookies_of_parallel_requests_are_joined() {
        let row = |n: &str, v: &str| format!("a.org\tFALSE\t/\tFALSE\t0\t{n}\t{v}\n");
        let before = row("a", "1") + &row("b", "1");
        // Mientras tanto otra petición ha puesto `c` y ha cambiado `a`.
        let now = row("a", "2") + &row("b", "1") + &row("c", "1");
        let after = row("a", "1") + &format!("#HttpOnly_{}", row("d", "9"));
        let (now, before, after) = (parse_jar_text(&now), parse_jar_text(&before), parse_jar_text(&after));
        let cookies = merged(&now, &before, &after).unwrap();
        let rows: Vec<_> = cookies.iter().map(|r| (r.name.clone(), r.value.clone(), r.http_only)).collect();
        assert_eq!(rows, [("a".into(), "2".into(), false), ("c".into(), "1".into(), false), ("d".to_owned(), "9".to_owned(), true)]);
        assert!(merged(&now, &before, &before).is_none());
    }

    /// Un POST de verdad contra un servidor de aquí, que además redirige.
    #[test]
    fn a_posted_form_arrives_with_its_origin() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", server.local_addr().unwrap());
        let seen = std::thread::spawn(move || (0..2).map(|i| {
            let (mut s, _) = server.accept().unwrap();
            let (mut text, mut buf) = (String::new(), [0u8; 4096]);
            while !text.contains("\r\n\r\n") || i == 0 && !text.ends_with("q=a+b") {
                let n = s.read(&mut buf).unwrap();
                text.push_str(std::str::from_utf8(&buf[..n]).unwrap());
            }
            s.write_all(if i == 0 { b"HTTP/1.1 303 X\r\nLocation: /fin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".as_slice() } else { b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 18\r\nConnection: close\r\n\r\n<title>Ya</title>." }).unwrap();
            text
        }).collect::<Vec<_>>());
        let jar = std::env::temp_dir().join(format!("toby-post-{}.txt", std::process::id()));
        let ask = Ask { url: format!("{at}/envia"), body: Some(("application/x-www-form-urlencoded".into(), b"q=a+b".to_vec())), from: format!("{at}/form?x=1#y"), ..Default::default() };
        let (page, url) = load_from(&ask, &jar, (800., 600.), |_, _| {}).unwrap();
        let _ = std::fs::remove_file(&jar);
        assert_eq!((page.title.as_str(), url), ("Ya", format!("{at}/fin")));
        let seen = seen.join().unwrap();
        assert!(seen[0].starts_with("POST /envia") && seen[0].contains(&format!("Referer: {at}/form?x=1\r\n")), "{}", seen[0]);
        assert!(seen[1].starts_with("GET /fin"), "{}", seen[1]);
    }

    #[test]
    fn only_the_site_is_told_to_others() {
        assert_eq!(referer("https://a.org/x?y#z", "https://a.org/b").as_deref(), Some("https://a.org/x?y"));
        assert_eq!(referer("https://a.org/x?y", "https://b.org/").as_deref(), Some("https://a.org/"));
        assert_eq!(referer("https://a.org/x", "http://a.org/"), None);
        assert_eq!(referer("about:inicio", "https://a.org/"), None);
    }

    #[test]
    fn a_script_can_return_the_tab_to_a_secure_service() {
        let at = "https://cuentas.example/entrar";
        assert!(follow_script(at, "https://correo.example/", true));
        assert!(!follow_script(at, "https://correo.example/", false));
        assert!(follow_script(at, "https://cuentas.example/otro", false));
        for bad in ["http://correo.example/", "file:///tmp/x", "about:cerrar-sesiones", "https://a@b.example/"] {
            assert!(!follow_script(at, bad, true), "{bad}");
        }
    }

    #[test]
    fn document_redirects_never_downgrade_https() {
        assert!(can_redirect("http://a.example/", "https://b.example/"));
        assert!(can_redirect("https://a.example/", "HTTPS://b.example/"));
        for u in ["http://a.example/", "HTTP://b.example/", "file:///x", "https://user@b.example/"] {
            assert!(!can_redirect("HTTPS://a.example/", u), "{u}");
        }
    }

    #[test]
    fn document_redirects_trim_the_referer_on_the_first_change_of_origin() {
        use std::io::{BufRead, BufReader, Read};
        use std::net::TcpListener;
        fn reply(server: &TcpListener, status: u16, to: &str) -> (String, String) {
            let mut r = BufReader::new(server.accept().unwrap().0);
            let (mut head, mut line, mut size) = (String::new(), String::new(), 0);
            while r.read_line(&mut line).unwrap() > 2 {
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") { size = n.trim().parse().unwrap() }
                head += &line;
                line.clear();
            }
            let mut body = vec![0; size];
            r.read_exact(&mut body).unwrap();
            let location = if to.is_empty() { String::new() } else { format!("Location: {to}\r\n") };
            write!(r.get_mut(), "HTTP/1.1 {status} X\r\n{location}Content-Length: 2\r\nConnection: close\r\n\r\nok").unwrap();
            (head, String::from_utf8(body).unwrap())
        }
        for (post, status) in [(false, 301), (false, 302), (true, 302), (true, 303), (true, 307), (true, 308)] {
            let a = TcpListener::bind("127.0.0.1:0").unwrap();
            let b = TcpListener::bind("127.0.0.1:0").unwrap();
            let home = format!("http://{}", a.local_addr().unwrap());
            let other = format!("http://{}", b.local_addr().unwrap());
            let end = format!("{home}/fin");
            let back = end.clone();
            let seen = std::thread::spawn(move || {
                reply(&a, 307, "/paso");
                let same = reply(&a, status, &format!("{other}/fuera"));
                let away = reply(&b, 303, &back);
                let last = reply(&a, 200, "");
                (same, away, last)
            });
            let from = format!("{home}/form?x=1#y");
            let start = format!("{home}/inicio");
            let body = post.then(|| ("application/x-www-form-urlencoded".into(), b"a=1".to_vec()));
            let (raw, code, url, _) = transfer(&start, None, body.as_ref(), false, false, referer(&from, &start), &from).unwrap();
            assert_eq!((code.as_str(), url, raw.as_slice()), ("200", end, b"ok".as_slice()));
            let (same, away, last) = seen.join().unwrap();
            assert!(same.0.contains(&format!("Referer: {home}/form?x=1\r\n")));
            assert_eq!(same.1, if post { "a=1" } else { "" });
            for h in [&away.0, &last.0] { assert!(h.contains(&format!("Referer: {home}/\r\n")) && !h.contains("/form"), "{h}") }
            let keep = post && matches!(status, 307 | 308);
            assert!(away.0.starts_with(if keep { "POST /fuera " } else { "GET /fuera " }));
            assert_eq!(away.1, if keep { "a=1" } else { "" });
            assert!(last.0.starts_with("GET /fin ") && last.1.is_empty());
        }
    }

    #[test]
    fn redirects_for_browsers_without_scripts_are_ignored() {
        let go = "<meta http-equiv=refresh content='0;url=/x'>";
        assert_eq!(meta_refresh_url(&format!("<noscript>{go}</noscript>")), None);
        assert_eq!(meta_refresh_url(&format!("<noscript>ñ</noscript>{go}")).as_deref(), Some("/x"));
    }

    #[test]
    fn meta_refresh_parsing() {
        assert_eq!(
            meta_refresh_url(
                r#"<meta content="0;url=/?gbv=1&amp;a=2" http-equiv="refresh">"#
            )
            .as_deref(),
            Some("/?gbv=1&a=2")
        );
        assert_eq!(
            meta_refresh_url(
                r#"<META HTTP-EQUIV='Refresh' CONTENT=' 1 ; URL = "https://example.com/a" '>"#
            )
            .as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            meta_refresh_url(r#"<meta http-equiv=refresh content=0;url=/ok>"#).as_deref(),
            Some("/ok")
        );
        assert_eq!(
            meta_refresh_url(r#"<meta http-equiv="refresh" content="30;url=/later">"#),
            None
        );
        assert_eq!(
            meta_refresh_url(r#"<metadata content="0;url=/x" http-equiv="refresh">"#),
            None
        );
        assert_eq!(
            meta_refresh_url(r#"<meta name="description" content="0;url=/x">"#),
            None
        );
        assert_eq!(
            decode_entities("a&amp;b&#39;c&#x2F;d&lt;"),
            "a&b'c/d<"
        );
    }

    #[test]
    fn valid_urls() {
        assert!(valid("https://www.google.com/"));
        assert!(valid("http://example.com:8080/a?b=1#c"));
        assert!(!valid("ftp://example.com/x"));
        assert!(!valid("https://user:pass@example.com/"));
        assert!(!valid("https://example.com\\@evil.com"));
        assert!(!valid("https:///nohost"));
        assert!(!valid("javascript:alert(1)"));
        assert!(!valid("https://exa mple.com/"));
        assert!(!valid("file:///etc/passwd"));
    }

    #[test]
    fn base64_roundtrip() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("").unwrap(), b"");
        assert_eq!(base64_decode("AA==").unwrap(), vec![0]);
        assert!(base64_decode("abc").is_err());
        assert!(base64_decode("a=b=").is_err());
        assert!(base64_decode("====").is_err());
    }

    #[test]
    fn data_url_html() {
        let (raw, status, _, mime) =
            transfer("data:text/html,%3Ch1%3EHola%3C/h1%3E", None, None, false, true, None, "").unwrap();
        assert_eq!(status, "200");
        assert!(mime.starts_with("text/html"));
        assert_eq!(String::from_utf8(raw).unwrap(), "<h1>Hola</h1>");
    }

    #[test]
    fn cookie_commit_rules() {
        let dir = std::env::temp_dir().join(format!("asteroid-test-cookies-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let jar = dir.join("jar.txt");
        let _ = fs::remove_file(&jar);
        // Seed an HttpOnly cookie from the server.
        fs::write(
            &jar,
            "# Netscape HTTP Cookie File\n#HttpOnly_www.example.com\tFALSE\t/\tTRUE\t0\tsid\tsecret\n",
        )
        .unwrap();
        let cookies = vec![
            "token=abc123; Path=/; Secure".to_string(),
            "sid=evil; Path=/".to_string(), // must not overwrite HttpOnly sid
            "httponly_try=x; HttpOnly".to_string(), // JS cannot set HttpOnly
            "__Host-bad=1; Domain=example.com; Path=/".to_string(), // __Host- forbids Domain
            "__Host-missing=1; Path=/".to_string(),
            "__Secure-missing=1".to_string(),
            "cross=1; SameSite=None".to_string(),
            "evil_domain=1; Domain=evil.com".to_string(),
            "bad_val=\"quo;te\"".to_string(),
        ];
        commit_cookies(&cookies, "https://www.example.com/account/page", &jar);
        let text = fs::read_to_string(&jar).unwrap();
        assert!(!text.contains("\tssid\t"));
        assert!(text.contains("#HttpOnly_www.example.com\tFALSE\t/\tTRUE\t0\tsid\tsecret"));
        assert!(text.contains("www.example.com\tFALSE\t/\tTRUE\t0\ttoken\tabc123"));
        assert!(!text.contains("evil.com"));
        assert!(!text.contains("httponly_try"));
        assert!(!text.contains("__Host-") && !text.contains("__Secure-") && !text.contains("\tcross\t"));
        commit_cookies(&["sid=propia".to_string()], "https://otra.example?u=/acceso/ir", &jar);
        assert!(fs::read_to_string(&jar).unwrap().contains("otra.example\tFALSE\t/\tTRUE\t0\tsid\tpropia"));

        // Expiry without Path targets default directory only (RFC 6265).
        commit_cookies(
            &["token=gone; Max-Age=0".to_string()],
            "https://www.example.com/account/page",
            &jar,
        );
        assert!(fs::read_to_string(&jar).unwrap().contains("\ttoken\tabc123"));

        // Expired cookie with matching Path deletes it; default path is dir of URL.
        commit_cookies(
            &["token=gone; Max-Age=0; Path=/".to_string(), "p=1".to_string()],
            "https://www.example.com/account/page",
            &jar,
        );
        let text2 = fs::read_to_string(&jar).unwrap();
        assert!(!text2.contains("\ttoken\t"));
        assert!(text2.contains("www.example.com\tFALSE\t/account\tTRUE\t0\tp\t1"));
        let _ = fs::remove_file(&jar);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn a_drawing_used_as_an_image_is_drawn_at_the_size_it_is_seen() {
        let img = decode_image(b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4' viewBox='0 0 4 4'><path d='M0 0h2v4H0z' fill='#f00'/></svg>").unwrap();
        assert_eq!((img.width(), img.height()), (4, 4));
        let big = redraw(&img, 40, 40).unwrap();
        // Estirado, el borde se repartiría entre varios puntos.
        assert_eq!((big.pixel(19, 20).unwrap().alpha(), big.pixel(20, 20).unwrap().alpha()), (255, 0));
        assert!(redraw(&RgbaImage::new(4, 4), 40, 40).is_none(), "una foto se estira como siempre");
    }

    #[test]
    fn cookies_only_travel_as_far_as_their_site_says() {
        let row = |name: &str, secure: bool| CookieRow { domain: ".banco.example".into(), flag: true, path: "/".into(), secure, expires: 0, name: name.into(), value: "v".into(), http_only: true };
        let rows = [row("estricta", true), row("laxa", true), row("abierta", true), row("sin", true), row("floja", false)];
        note_limits("HTTP/2 200\r\nset-cookie: estricta=v; Path=/; SameSite=Strict\r\nSet-Cookie: laxa=v; samesite=LAX; Secure\r\nset-cookie: abierta=v; SameSite=None; Secure\r\nset-cookie: sin=v\r\nset-cookie: floja=v; SameSite=None", &rows);
        let go = |from: &str, top: bool, post: bool| rows.iter().filter(|r| Asker { from, top, post }.may(r)).map(|r| r.name.as_str()).collect::<Vec<_>>().join(" ");
        let all = "estricta laxa abierta sin floja";
        assert_eq!((go("", true, false), go("https://www.banco.example/a", false, true)), (all.into(), all.into()), "la persona, o el propio sitio");
        assert_eq!(go("https://malo.example/", true, false), "laxa abierta sin", "un enlace desde fuera");
        assert_eq!(go("https://malo.example/", true, true), "abierta sin", "un formulario desde fuera");
        assert_eq!(go("https://malo.example/", false, false), "abierta", "una petición escondida desde fuera");
        // Lo mismo tras cerrar y volver a abrir.
        for r in &rows { set_limit(r, None) }
        bring_cookies("#SameSite\t.banco.example\t/\testricta\t2\n#SameSite\tmal\n");
        assert_eq!(go("https://malo.example/", true, false), "laxa abierta sin floja");
        assert_eq!((site_of("a.b.tienda.co.uk"), site_of(".tienda.co.uk"), site_of("127.0.0.1")), ("tienda.co.uk".into(), "tienda.co.uk".into(), "127.0.0.1".into()));
    }

    #[test]
    fn http_date_parses() {
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784111777));
    }

    /// Con `curl` de verdad: el salto lo da el motor, y la página lee el final.
    #[test]
    fn scripts_follow_redirections_through_the_real_network() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", server.local_addr().unwrap());
        let work = std::thread::spawn(move || (0..2).map(|i| {
            let (mut s, _) = server.accept().unwrap();
            let mut got = vec![0; 8192];
            let n = std::io::Read::read(&mut s, &mut got).unwrap();
            let reply = if i == 0 { "HTTP/1.1 302 Found\r\nLocation: /fin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" } else { "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nhola" };
            s.write_all(reply.as_bytes()).unwrap();
            String::from_utf8_lossy(&got[..n]).into_owned()
        }).collect::<Vec<_>>());
        let ask = NetAsk { method: "GET".into(), url: format!("{at}/ini"), headers: vec![], body: None, cookies: false, from: format!("{at}/p"), frame: false };
        let r = crate::web::ecma::net::guarded(ask, 1, "cors").unwrap();
        let seen = work.join().unwrap();
        assert_eq!((r.status, &r.body[..], r.url), (200, &b"hola"[..], format!("{at}/fin")));
        assert!(seen[1].starts_with("GET /fin ") && seen.iter().all(|s| s.matches("Sec-Fetch-Mode: cors").count() == 1), "{seen:?}");
    }
}

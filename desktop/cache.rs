//! Lo que ya se ha bajado, para no bajarlo otra vez, y las descargas por
//! tandas: varias direcciones por la misma conexión. Vive en memoria y solo
//! guarda lo que se pide sin cookies, así que nada de esto es de nadie.
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Kept { pub status: i32, pub mime: String, pub url: String, pub body: Arc<Vec<u8>>, until: Instant }
enum Slot { Coming(Instant), Here(Kept) }

static ALL: Mutex<Option<HashMap<String, Slot>>> = Mutex::new(None);
static BELL: Condvar = Condvar::new();
const ROOM: usize = 160 << 20;
/// Lo que no dice cuánto vale sirve para la carga en curso y poco más.
const BRIEF: Duration = Duration::from_secs(20);
const PATIENCE: Duration = Duration::from_secs(28);

/// Cuánto vale una respuesta según su `Cache-Control`.
pub fn life(rule: &str) -> Duration {
    let rule = rule.to_ascii_lowercase();
    let part = |k: &str| rule.split(',').map(str::trim).find_map(|p| p.strip_prefix(k)?.strip_prefix('=')?.trim_matches('"').parse::<u64>().ok());
    if ["no-store", "no-cache", "private"].iter().any(|k| rule.contains(k)) { return BRIEF }
    part("max-age").map_or(BRIEF, |s| Duration::from_secs(s.min(7 * 86400)).max(BRIEF))
}
pub fn kept(status: i32, mime: String, url: String, body: Vec<u8>, rule: &str) -> Kept { Kept { status, mime, url, body: Arc::new(body), until: Instant::now() + life(rule) } }

fn place(url: &str) -> String { format!("{} {}", super::agent((0.0, 0.0)).len(), url) }
fn put(key: &str, got: Option<Kept>) {
    let Ok(mut all) = ALL.lock() else { return };
    let map = all.get_or_insert_default();
    match got.filter(|k| k.status == 200) { Some(k) => { map.insert(key.to_owned(), Slot::Here(k)); } None => { map.remove(key); } }
    let size = |m: &HashMap<String, Slot>| m.values().map(|s| if let Slot::Here(k) = s { k.body.len() } else { 0 }).sum::<usize>();
    if size(map) > ROOM {
        let now = Instant::now();
        map.retain(|_, s| !matches!(s, Slot::Here(k) if k.until < now));
        // Si aún no cabe, fuera lo más grande.
        while size(map) > ROOM { let Some(big) = map.iter().filter_map(|(u, s)| if let Slot::Here(k) = s { Some((k.body.len(), u.clone())) } else { None }).max() else { break }; map.remove(&big.1); }
    }
    BELL.notify_all();
}

/// Lo guardado si vale; si otro lo está bajando, lo espera; si no, lo trae.
pub fn get(url: &str, fetch: impl FnOnce() -> Result<Kept, String>) -> Result<Kept, String> {
    let key = place(url);
    {
        let Ok(mut all) = ALL.lock() else { return fetch() };
        let start = Instant::now();
        loop {
            match all.get_or_insert_default().get(&key) {
                Some(Slot::Here(k)) if k.until > Instant::now() => return Ok(k.clone()),
                Some(Slot::Coming(t)) if t.elapsed() < PATIENCE && start.elapsed() < PATIENCE => match BELL.wait_timeout(all, Duration::from_secs(2)) { Ok((a, _)) => all = a, Err(_) => return fetch() },
                _ => { all.get_or_insert_default().insert(key.clone(), Slot::Coming(Instant::now())); break }
            }
        }
    }
    let got = fetch();
    put(&key, got.as_ref().ok().cloned());
    got
}

/// Pide de una vez lo que se va a necesitar. No espera: quien lo use después lo
/// encontrará llegando. Si algo falla, se pedirá suelto cuando haga falta.
pub fn warm(urls: &[String]) {
    let mut list = Vec::new();
    if let Ok(mut all) = ALL.lock() {
        let map = all.get_or_insert_default();
        for u in urls {
            if !super::valid(u) || u.chars().any(|c| c.is_control()) || list.len() >= 200 { continue }
            let key = place(u);
            let ready = match map.get(&key) { Some(Slot::Here(k)) => k.until > Instant::now(), Some(Slot::Coming(t)) => t.elapsed() < PATIENCE, None => false };
            if !ready { map.insert(key.clone(), Slot::Coming(Instant::now())); list.push((key, u.clone())) }
        }
    }
    if list.is_empty() { return }
    std::thread::spawn(move || {
        let mut left: Vec<bool> = vec![true; list.len()];
        let _ = batch(&list, &mut left);
        // Lo que no ha llegado deja de estar en camino.
        for (i, l) in left.iter().enumerate() { if *l { put(&list[i].0, None) } }
    });
}

fn batch(list: &[(String, String)], left: &mut [bool]) -> Option<()> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("toby-tanda-{}-{n}", std::process::id()));
    std::fs::create_dir(&dir).ok()?;
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let file = |i: usize| dir.join(i.to_string());
    let mut cmd = Command::new("curl");
    cmd.args(["-q", "-gsSL", "-Z", "--proto", "=https,http", "--max-redirs", "8", "--max-time", "25", "--max-filesize", "8000000", "-A", super::agent((0.0, 0.0)), "-H", "Accept-Language: es-ES,es;q=0.9"]);
    super::squeeze(&mut cmd);
    cmd.args(["-w", "%{stderr}%{urlnum}\\t%{http_code}\\t%{content_type}\\t%{url_effective}\\t%header{cache-control}\\n", "-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    super::no_window(&mut cmd);
    let run = || -> Option<()> {
        let mut child = cmd.spawn().ok()?;
        if let Some(mut input) = child.stdin.take() { for (i, (_, u)) in list.iter().enumerate() { writeln!(input, "url=\"{}\"\noutput=\"{}\"", quote(u), quote(&file(i).to_string_lossy())).ok()? } }
        for line in BufReader::new(child.stderr.take()?).lines() {
            let Ok(line) = line else { break };
            let f: Vec<&str> = line.split('\t').collect();
            let [i, code, mime, url, rule] = f[..] else { continue };
            let (Ok(i), Ok(status)) = (i.parse::<usize>(), code.parse::<i32>()) else { continue };
            if i >= list.len() { continue }
            let body = std::fs::read(file(i)).ok().filter(|_| status == 200);
            // De una dirección cifrada no se acepta acabar en una que no lo es.
            let safe = super::valid(url) && (!list[i].1.starts_with("https:") || url.starts_with("https:"));
            put(&list[i].0, body.filter(|_| safe).map(|b| kept(status, mime.to_owned(), url.to_owned(), b, rule)));
            left[i] = false;
            let _ = std::fs::remove_file(file(i));
        }
        let _ = child.wait();
        Some(())
    };
    let done = { let mut run = run; run() };
    let _ = std::fs::remove_dir_all(&dir);
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn answers_last_what_their_site_says() {
        assert_eq!(life("public, max-age=3600"), Duration::from_secs(3600));
        assert_eq!(life("max-age=99999999, immutable"), Duration::from_secs(7 * 86400));
        assert_eq!(life("private, max-age=3600"), BRIEF);
        assert_eq!(life("no-store"), BRIEF);
        assert_eq!(life(""), BRIEF);
    }
    #[test]
    fn two_who_want_the_same_wait_for_one_download() {
        let count = std::sync::atomic::AtomicUsize::new(0);
        let ask = |u: &str, code: i32| get(u, || { count.fetch_add(1, std::sync::atomic::Ordering::SeqCst); std::thread::sleep(Duration::from_millis(60)); Ok(kept(code, "t".into(), u.into(), b"hola".to_vec(), "max-age=60")) }).unwrap().body.len();
        std::thread::scope(|s| for _ in 0..5 { s.spawn(|| assert_eq!(ask("https://cache.test/a", 200), 4)); });
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Un fallo no se guarda.
        ask("https://cache.test/b", 500);
        ask("https://cache.test/b", 500);
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 3);
        assert!(get("https://cache.test/c", || Err("sin red".into())).is_err());
        assert!(get("https://cache.test/c", || Ok(kept(200, String::new(), String::new(), vec![], ""))).is_ok());
    }
}

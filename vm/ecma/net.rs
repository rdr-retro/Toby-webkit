//! Peticiones de los scripts, con las reglas de qué se puede leer de otro sitio.
use crate::android::{NetAsk, NetReply};

pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let host = match scheme { "https" => host.strip_suffix(":443").unwrap_or(&host), _ => host.strip_suffix(":80").unwrap_or(&host) };
    (matches!(scheme, "https" | "http") && !host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// Una página solo lee de otro sitio lo que ese sitio le permite. `mode` es el de
/// `fetch`: `cors`, `same-origin` o `no-cors` (se pide, pero no se puede leer).
pub fn guarded(ask: NetAsk, creds: u8, mode: &str) -> Result<NetReply, String> {
    guard_with(ask, creds, mode, &|a| crate::android::exchange(a))
}
const MOST_HOPS: usize = 20;
fn header(r: &NetReply, name: &str) -> Option<String> { r.headers.iter().rev().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned()) }

fn guard_with(mut ask: NetAsk, creds: u8, mode: &str, send: &dyn Fn(&NetAsk) -> Result<NetReply, String>) -> Result<NetReply, String> {
    let Some(here) = origin(&ask.from) else { return Err("dirección no admitida".into()) };
    ask.method.make_ascii_uppercase();
    if !ask.method.bytes().all(|b| b.is_ascii_alphabetic()) || matches!(ask.method.as_str(), "CONNECT" | "TRACE" | "TRACK") { return Err("método no admitido".into()) }
    // Las cabeceras que son cosa del navegador no las pone la página.
    ask.headers.retain(|(k, v)| {
        let k = k.to_ascii_lowercase();
        !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && !v.contains(['\r', '\n', '\0'])
            && !k.starts_with("sec-") && !k.starts_with("proxy-")
            && !matches!(k.as_str(), "cookie" | "host" | "origin" | "referer" | "user-agent" | "content-length" | "connection" | "accept-encoding" | "transfer-encoding" | "te" | "upgrade" | "via" | "expect" | "keep-alive" | "trailer" | "date" | "dnt" | "access-control-request-method" | "access-control-request-headers")
    });
    // Quién dice ser la página. Si va dando saltos entre sitios ajenos, nadie.
    let mut who = here.clone();
    // Al salir una vez a otro sitio, ya cuenta como ajena aunque vuelva.
    let mut foreign = false;
    for _ in 0..=MOST_HOPS {
        let Some(there) = origin(&ask.url) else { return Err("dirección no admitida".into()) };
        if here.starts_with("https:") && there.starts_with("http:") { return Err("contenido sin cifrar en página cifrada".into()) }
        foreign |= here != there;
        if foreign && mode == "same-origin" { return Err(format!("{there} no es el sitio de la página")) }
        ask.cookies = creds == 2 || creds == 1 && !foreign;
        let opened = |r: &NetReply| {
            let allow = header(r, "access-control-allow-origin").unwrap_or_default();
            if creds == 2 { allow == who && header(r, "access-control-allow-credentials").as_deref() == Some("true") } else { allow == "*" || allow == who }
        };
        if foreign && mode == "cors" { ask_first(&ask, creds, &who, &here, &there, &opened, send)? }
        let mut now = ask.clone();
        if foreign && mode == "cors" || !matches!(ask.method.as_str(), "GET" | "HEAD") { now.headers.push(("Origin".into(), who.clone())) }
        now.headers.push(("Sec-Fetch-Mode".into(), mode.into()));
        let mut r = send(&now)?;
        // El permiso hace falta en cada salto, no solo en el último.
        if foreign && mode == "cors" && !opened(&r) { return Err(format!("{there} no deja que la lea {here}")) }
        let next = header(&r, "location").filter(|_| matches!(r.status, 301 | 302 | 303 | 307 | 308));
        let Some(next) = next else {
            if foreign && mode != "cors" { r.body.clear(); r.headers.clear() }
            else if foreign {
                let shown = header(&r, "access-control-expose-headers").unwrap_or_default().to_ascii_lowercase();
                r.headers.retain(|(k, _)| {
                    let k = k.to_ascii_lowercase();
                    matches!(k.as_str(), "cache-control" | "content-language" | "content-length" | "content-type" | "expires" | "last-modified" | "pragma") || shown.split(',').any(|s| s.trim() == k || s.trim() == "*" && creds != 2)
                });
            }
            r.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("set-cookie"));
            return Ok(r);
        };
        let next = crate::web::resolve_url(&ask.url, &next);
        let Some(to) = origin(&next) else { return Err("redirección no admitida".into()) };
        let named = next.split_once("://").is_some_and(|(_, l)| l.split(['/', '?', '#']).next().unwrap_or("").contains('@'));
        if named && mode == "cors" && (foreign || to != here) { return Err("redirección con usuario y contraseña".into()) }
        if to != there {
            // Las claves para un sitio no se le dan al siguiente.
            ask.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
            if there != here { who = "null".into() }
        }
        if matches!(r.status, 301 | 302) && ask.method == "POST" || r.status == 303 && !matches!(ask.method.as_str(), "GET" | "HEAD") {
            ask.method = "GET".into();
            ask.body = None;
            ask.headers.retain(|(k, _)| !["content-encoding", "content-language", "content-location", "content-type"].iter().any(|n| k.eq_ignore_ascii_case(n)));
        }
        ask.url = next;
    }
    Err("demasiadas redirecciones".into())
}

/// Lo que se sale de lo corriente se pregunta antes al otro sitio.
fn ask_first(ask: &NetAsk, creds: u8, who: &str, here: &str, there: &str, opened: &dyn Fn(&NetReply) -> bool, send: &dyn Fn(&NetAsk) -> Result<NetReply, String>) -> Result<(), String> {
    let odd: Vec<String> = ask.headers.iter().filter(|(k, v)| {
        let (k, v) = (k.to_ascii_lowercase(), v.to_ascii_lowercase());
        !matches!(k.as_str(), "accept" | "accept-language" | "content-language")
            && !(k == "content-type" && ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"].iter().any(|t| v.split(';').next().unwrap_or("").trim() == *t))
    }).map(|(k, _)| k.to_ascii_lowercase()).collect();
    let simple = matches!(ask.method.as_str(), "GET" | "HEAD" | "POST");
    if simple && odd.is_empty() { return Ok(()) }
    let mut first = NetAsk { method: "OPTIONS".into(), body: None, cookies: false, headers: vec![("Origin".into(), who.into()), ("Access-Control-Request-Method".into(), ask.method.clone()), ("Sec-Fetch-Mode".into(), "cors".into())], ..ask.clone() };
    if !odd.is_empty() { first.headers.push(("Access-Control-Request-Headers".into(), odd.join(","))) }
    let r = send(&first)?;
    let lists = |name: &str, wanted: &str| header(&r, name).is_some_and(|l| l.split(',').any(|x| x.trim().eq_ignore_ascii_case(wanted) || x.trim() == "*" && creds != 2 && !wanted.eq_ignore_ascii_case("authorization")));
    if !(200..300).contains(&r.status) || !opened(&r) || !simple && !lists("access-control-allow-methods", &ask.method) || !odd.iter().all(|h| lists("access-control-allow-headers", h)) {
        return Err(format!("{there} no deja que la lea {here}"));
    }
    Ok(())
}

#[test]
fn other_sites_are_read_only_with_their_permission() {
    let ask = |url: &str, method: &str, headers: &[(&str, &str)]| NetAsk { method: method.into(), url: url.into(), headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: None, cookies: false, from: "https://a.org/p".into(), frame: false };
    let reply = |a: &NetAsk, h: &[(&str, &str)]| Ok(NetReply { status: 200, message: String::new(), url: a.url.clone(), headers: h.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: vec![] });
    let seen = std::cell::RefCell::new(Vec::new());
    let closed = |a: &NetAsk| { seen.borrow_mut().push((a.method.clone(), a.cookies)); reply(a, &[]) };
    let open = |a: &NetAsk| { seen.borrow_mut().push((a.method.clone(), a.cookies)); reply(a, &[("Access-Control-Allow-Origin", "*"), ("Access-Control-Allow-Headers", "x-a"), ("X-Secret", "1"), ("Set-Cookie", "s=1")]) };
    assert!(guard_with(ask("https://a.org/x", "GET", &[("Cookie", "robada=1")]), 1, "cors", &|a| { assert!(a.headers.iter().all(|h| h.0 == "Sec-Fetch-Mode") && a.cookies); reply(a, &[]) }).is_ok());
    assert!(guard_with(ask("https://b.org/x", "GET", &[]), 1, "cors", &closed).is_err());
    let r = guard_with(ask("https://b.org/x", "GET", &[]), 1, "cors", &open).unwrap();
    assert!(r.headers.is_empty());
    assert!(guard_with(ask("https://b.org/x", "GET", &[]), 2, "cors", &open).is_err(), "con cookies no basta el asterisco");
    assert!(seen.borrow().iter().take(2).all(|s| !s.1));
    // Una petición rara pregunta antes, y sin permiso no llega a salir.
    seen.borrow_mut().clear();
    assert!(guard_with(ask("https://b.org/x", "DELETE", &[]), 1, "cors", &open).is_err());
    assert_eq!(*seen.borrow(), [("OPTIONS".to_owned(), false)]);
    assert!(guard_with(ask("https://b.org/x", "GET", &[("X-A", "1")]), 1, "cors", &open).is_ok());
    assert!(guard_with(ask("https://b.org/x", "GET", &[("X-B", "1")]), 1, "cors", &open).is_err());
    assert!(guard_with(ask("http://a.org/x", "GET", &[]), 1, "cors", &open).is_err());
}

#[test]
fn every_redirection_is_checked_before_following_it() {
    // «dirección → estado, adónde, quién puede leerlo».
    let run = |mode: &str, creds: u8, method: &str, url: &str, steps: &[(&str, i32, &str, &str)]| {
        let seen = std::cell::RefCell::new(Vec::new());
        let body = (method == "POST").then(|| b"x=1".to_vec());
        let ask = NetAsk { method: method.into(), url: url.into(), headers: vec![("Authorization".into(), "clave".into())].into_iter().filter(|_| method == "GET" && mode == "cors" && url.starts_with("https://a.org/")).collect(), body, cookies: false, from: "https://a.org/p".into(), frame: false };
        let r = guard_with(ask, creds, mode, &|a| {
            let h = |n: &str| a.headers.iter().find(|h| h.0 == n).map_or("-", |h| &h.1).to_owned();
            seen.borrow_mut().push(format!("{} {} {} origen {} clave {} cuerpo {}", a.method, a.url, if a.cookies { "con" } else { "sin" }, h("Origin"), h("Authorization"), a.body.is_some()));
            let s = steps.iter().find(|s| s.0 == a.url).unwrap_or_else(|| panic!("no debía ir a {}", a.url));
            let mut headers = vec![("Set-Cookie".into(), "s=1".into())];
            if !s.2.is_empty() { headers.push(("Location".into(), s.2.into())) }
            if !s.3.is_empty() { headers.push(("Access-Control-Allow-Origin".into(), s.3.into())) }
            Ok(NetReply { status: s.1, message: String::new(), url: a.url.clone(), headers, body: b"cuerpo".to_vec() })
        });
        (r, seen.into_inner())
    };
    // Dentro del sitio: con sus cookies, y un POST que cambia a GET pierde el cuerpo.
    let (r, seen) = run("cors", 1, "POST", "https://a.org/1", &[("https://a.org/1", 302, "/2", ""), ("https://a.org/2", 200, "", "")]);
    assert_eq!(r.unwrap().url, "https://a.org/2");
    assert_eq!(seen, ["POST https://a.org/1 con origen https://a.org clave - cuerpo true", "GET https://a.org/2 con origen - clave - cuerpo false"]);
    let (_, seen) = run("cors", 1, "POST", "https://a.org/1", &[("https://a.org/1", 307, "/2", ""), ("https://a.org/2", 200, "", "")]);
    assert!(seen[1].starts_with("POST") && seen[1].ends_with("true"));
    // A otro sitio: ni cookies ni claves, y solo se lee con su permiso.
    let (r, seen) = run("cors", 1, "GET", "https://a.org/1", &[("https://a.org/1", 302, "https://b.org/2", ""), ("https://b.org/2", 200, "", "https://a.org")]);
    assert_eq!(r.unwrap().body, b"cuerpo");
    assert_eq!(seen, ["GET https://a.org/1 con origen - clave clave cuerpo false", "GET https://b.org/2 sin origen https://a.org clave - cuerpo false"]);
    assert!(run("cors", 1, "GET", "https://a.org/1", &[("https://a.org/1", 302, "https://b.org/2", ""), ("https://b.org/2", 200, "", "")]).0.is_err());
    // Un salto sin permiso no se sigue, y de un sitio ajeno a otro no se dice quién es.
    let (r, seen) = run("cors", 1, "GET", "https://b.org/1", &[("https://b.org/1", 302, "https://c.org/2", "")]);
    assert!(r.is_err() && seen.len() == 1);
    let (r, seen) = run("cors", 1, "GET", "https://b.org/1", &[("https://b.org/1", 302, "https://c.org/2", "*"), ("https://c.org/2", 200, "", "https://a.org")]);
    assert!(r.is_err() && seen[1].contains("origen null"));
    // Volver a casa pasando por fuera no devuelve las cookies.
    let (r, seen) = run("cors", 1, "GET", "https://b.org/1", &[("https://b.org/1", 302, "https://a.org/2", "*"), ("https://a.org/2", 200, "", "")]);
    assert!(r.is_err() && seen[1].contains(" sin "));
    // Nada que baje a sin cifrar, ni a otra cosa que no sea la web, ni sin fin.
    for to in ["http://a.org/2", "file:///etc/passwd", "https://u:p@b.org/", "/1"] { assert!(run("cors", 1, "GET", "https://a.org/1", &[("https://a.org/1", 302, to, "")]).0.is_err(), "{to}") }
    let (r, seen) = run("same-origin", 1, "GET", "https://a.org/1", &[("https://a.org/1", 302, "https://b.org/2", "")]);
    assert!(r.is_err() && seen.len() == 1);
    // `no-cors` llega, pero no se puede leer.
    let (r, _) = run("no-cors", 2, "GET", "https://b.org/1", &[("https://b.org/1", 302, "https://c.org/2", ""), ("https://c.org/2", 200, "", "")]);
    let r = r.unwrap();
    assert!(r.body.is_empty() && r.headers.is_empty());
}

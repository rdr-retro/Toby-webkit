//! Peticiones de los scripts, con las reglas de qué se puede leer de otro sitio.
use crate::android::{NetAsk, NetReply};

pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    let host = match scheme { "https" => host.strip_suffix(":443").unwrap_or(&host), _ => host.strip_suffix(":80").unwrap_or(&host) };
    (matches!(scheme, "https" | "http") && !host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// Una página solo lee de otro sitio lo que ese sitio le permite.
pub fn guarded(ask: NetAsk, creds: u8, blind: bool) -> Result<NetReply, String> {
    guard_with(ask, creds, blind, &|a| crate::android::exchange(a))
}
fn guard_with(mut ask: NetAsk, creds: u8, blind: bool, send: &dyn Fn(&NetAsk) -> Result<NetReply, String>) -> Result<NetReply, String> {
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
    if foreign && !blind {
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
    // `no-cors`: se pide, pero la página no puede leer la respuesta.
    if end != here && blind { r.body.clear(); r.headers.clear() }
    else if end != here {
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
    let ask = |url: &str, method: &str, headers: &[(&str, &str)]| NetAsk { method: method.into(), url: url.into(), headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: None, cookies: false, from: "https://a.org/p".into(), frame: false };
    let reply = |a: &NetAsk, h: &[(&str, &str)]| Ok(NetReply { status: 200, message: String::new(), url: a.url.clone(), headers: h.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: vec![] });
    let seen = std::cell::RefCell::new(Vec::new());
    let closed = |a: &NetAsk| { seen.borrow_mut().push((a.method.clone(), a.cookies)); reply(a, &[]) };
    let open = |a: &NetAsk| { seen.borrow_mut().push((a.method.clone(), a.cookies)); reply(a, &[("Access-Control-Allow-Origin", "*"), ("Access-Control-Allow-Headers", "x-a"), ("X-Secret", "1"), ("Set-Cookie", "s=1")]) };
    assert!(guard_with(ask("https://a.org/x", "GET", &[("Cookie", "robada=1")]), 1, false, &|a| { assert!(a.headers.is_empty() && a.cookies); reply(a, &[]) }).is_ok());
    assert!(guard_with(ask("https://b.org/x", "GET", &[]), 1, false, &closed).is_err());
    let r = guard_with(ask("https://b.org/x", "GET", &[]), 1, false, &open).unwrap();
    assert!(r.headers.is_empty());
    assert!(guard_with(ask("https://b.org/x", "GET", &[]), 2, false, &open).is_err(), "con cookies no basta el asterisco");
    assert!(seen.borrow().iter().take(2).all(|s| !s.1));
    // Una petición rara pregunta antes, y sin permiso no llega a salir.
    seen.borrow_mut().clear();
    assert!(guard_with(ask("https://b.org/x", "DELETE", &[]), 1, false, &open).is_err());
    assert_eq!(*seen.borrow(), [("OPTIONS".to_owned(), false)]);
    assert!(guard_with(ask("https://b.org/x", "GET", &[("X-A", "1")]), 1, false, &open).is_ok());
    assert!(guard_with(ask("https://b.org/x", "GET", &[("X-B", "1")]), 1, false, &open).is_err());
    assert!(guard_with(ask("http://a.org/x", "GET", &[]), 1, false, &open).is_err());
}

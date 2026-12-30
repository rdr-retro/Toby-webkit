//! Página de aviso cuando un sitio no se puede abrir: qué ha pasado, qué se
//! puede hacer y un botón para volver a intentarlo.

/// Título, explicación y consejos según lo que diga `curl`.
fn reason(error: &str, host: &str) -> (&'static str, String, &'static [&'static str]) {
    let code = error.split("curl: (").nth(1).and_then(|e| e.split(')').next()).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    // Un corte a mitad del saludo no dice nada de la seguridad del sitio.
    let low = error.to_lowercase();
    let cut = code == 35 && ["recv failure", "send failure", "reset", "reinicializada", "unexpected eof", "syscall"].iter().any(|w| low.contains(w));
    let code = if cut { 56 } else { code };
    match code {
        6 | 5 => ("No se encuentra este sitio", format!("No existe ningún sitio en «{host}», o no hay conexión a Internet."), &["Comprueba que la dirección está bien escrita.", "Comprueba que tienes conexión a Internet."]),
        7 => ("No se puede conectar", format!("«{host}» existe, pero no acepta la conexión."), &["Puede estar apagado o caído: prueba dentro de un rato.", "Comprueba tu conexión y tu cortafuegos."]),
        28 => ("El sitio tarda demasiado", format!("«{host}» no ha contestado a tiempo."), &["Prueba dentro de un rato.", "Comprueba que tu conexión funciona con otra página."]),
        35 | 51 | 53..=60 | 77 | 80 | 83 | 90 | 91 if !matches!(code, 55 | 56) => ("La conexión no es segura", format!("No se ha podido comprobar que «{host}» sea quien dice ser, y no se ha enviado nada."), &["Comprueba la fecha y la hora de tu equipo.", "Si estás en una red wifi pública, puede pedirte que inicies sesión en ella."]),
        47 => ("El sitio no deja de redirigir", format!("«{host}» manda de una dirección a otra sin acabar."), &["Prueba con la dirección principal del sitio."]),
        63 => ("La página es demasiado grande", format!("Lo que manda «{host}» no cabe en Toby."), &[]),
        52 | 55 | 56 | 18 | 92 => ("Se ha cortado la conexión", format!("«{host}» ha cerrado la conexión sin mandar la página."), &["Vuelve a intentarlo."]),
        _ => ("No se puede abrir esta página", format!("No se ha podido cargar «{host}»."), &["Vuelve a intentarlo."]),
    }
}
fn safe(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;") }

fn page(url: &str, title: &str, text: &str, tips: &[&str], detail: &str) -> String {
    let tips = if tips.is_empty() { String::new() } else { format!("<ul>{}</ul>", tips.iter().map(|t| format!("<li>{}</li>", safe(t))).collect::<String>()) };
    format!(
        "<!doctype html><html lang=es><head><meta charset=utf-8><title>{t}</title><style>\
         body{{margin:0;background:#f5f8fc;color:#233750;font:16px/24px sans-serif}}\
         main{{max-width:520px;margin:0 auto;padding:72px 24px 24px}}\
         .marca{{width:56px;height:56px;border-radius:28px;background:#dfe9f8;color:#1762df;font:bold 32px/56px sans-serif;text-align:center}}\
         h1{{color:#173d79;font-size:26px;line-height:34px;margin:20px 0 8px}}p{{margin:0 0 12px}}ul{{margin:0 0 20px;padding-left:22px}}\
         .otra{{display:inline-block;background:#1762df;color:#fff;text-decoration:none;padding:10px 22px;border-radius:22px}}\
         .casa{{color:#1558ac;margin-left:16px}}small{{display:block;margin-top:28px;color:#6b7c93;font-size:13px;line-height:19px;overflow-wrap:break-word}}\
         </style></head><body><main><div class=marca>!</div><h1>{t}</h1><p>{x}</p>{tips}\
         <p><a class=otra href=\"{u}\">Reintentar</a><a class=casa href=\"about:inicio\">Ir al inicio</a></p>\
         <small>{u}<br>{d}</small></main></body></html>",
        t = safe(title), x = safe(text), u = safe(url), d = safe(detail)
    )
}
fn host(url: &str) -> &str { url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or(url).rsplit('@').next().unwrap_or(url) }

/// Para una dirección que no ha dado nada.
pub fn unreachable(url: &str, error: &str) -> String {
    let (title, text, tips) = reason(error, host(url));
    page(url, title, &text, tips, error.trim())
}
/// Para un sitio que contesta con un error y una página vacía.
pub fn refused(url: &str, status: &str) -> String {
    let (title, text) = match status {
        "404" | "410" => ("Esta página no existe", "El sitio funciona, pero no tiene nada en esta dirección."),
        "401" | "403" => ("No tienes permiso", "El sitio no deja ver esta página."),
        "429" => ("Demasiadas peticiones", "El sitio pide esperar un poco antes de volver a entrar."),
        s if s.starts_with('5') => ("El sitio tiene un problema", "El fallo es suyo, no tuyo. Prueba dentro de un rato."),
        _ => ("No se puede abrir esta página", "El sitio ha contestado con un error."),
    };
    page(url, title, text, &[], &format!("«{}» ha contestado con el error {status}.", host(url)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_notice_says_why_and_lets_nothing_in() {
        assert!(unreachable("https://a.b/", "curl: (35) Recv failure: Conexión reinicializada por la máquina remota").contains("Se ha cortado la conexión"));
        assert!(unreachable("https://a.b/", "curl: (35) error:0A000086: certificate verify failed").contains("La conexión no es segura"));
        let p = unreachable("https://no.existe/a?b=\"><script>x()</script>", "curl: (6) Could not resolve host: <b>no.existe");
        assert!(p.contains("No se encuentra este sitio") && p.contains("«no.existe»") && p.contains("Reintentar"));
        assert!(!p.contains("<script>") && !p.contains("<b>no"));
        for (e, t) in [("curl: (7) x", "No se puede conectar"), ("curl: (28) x", "tarda demasiado"), ("curl: (60) x", "no es segura"), ("curl: (56) x", "cortado"), ("raro", "No se puede abrir")] { assert!(unreachable("https://a.b/", e).contains(t), "{e}") }
        assert!(refused("https://a.b/x", "404").contains("no existe"));
    }
    /// Un puerto donde no escucha nadie, y uno que contesta con error y nada más.
    #[test]
    fn a_dead_site_shows_the_notice() {
        let free = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); l.local_addr().unwrap().port() };
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bad = format!("http://{}/x", server.local_addr().unwrap());
        std::thread::spawn(move || for mut c in server.incoming().flatten() { use std::io::{Read, Write}; let _ = c.read(&mut [0; 2048]); let _ = c.write_all(b"HTTP/1.1 503 No\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"); });
        let jar = std::env::temp_dir().join(format!("toby-aviso-{}.txt", std::process::id()));
        for (url, want) in [(format!("http://127.0.0.1:{free}/"), "No se puede conectar"), (bad, "tiene un problema")] {
            let ask = crate::android::Ask { url: url.clone(), ..Default::default() };
            let (page, at) = crate::android::load_from(&ask, &jar, (900.0, 600.0), |_, _| {}).unwrap();
            assert!(page.text.contains(want), "{}", page.text);
            assert_eq!(at, url);
        }
        let _ = std::fs::remove_file(jar);
    }
}

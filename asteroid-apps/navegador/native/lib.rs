#![allow(dead_code)]
// The exact same parser, style resolver and interpreter as the desktop engine.
#[path = "../../../vm/web.rs"]
mod web;

use jni::{
    objects::{JByteArray, JClass, JString, JValue},
    sys::jstring,
    JNIEnv, JavaVM,
};
use serde_json::{json, Value};
use std::sync::OnceLock;
static JVM: OnceLock<JavaVM> = OnceLock::new();

mod gui {
    #[derive(Debug, Clone, Default)]
    pub struct TextRun {
        pub start: usize,
        pub end: usize,
        pub color: Option<u32>,
        pub size: Option<f32>,
        pub bold: bool,
        pub underline: bool,
        pub strike: bool,
    }
}

mod android {
    use super::*;
    pub struct Response {
        pub status: i32,
        pub message: String,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
    }
    // Called synchronously by the engine on the Java worker thread.
    pub fn http_request(
        method: &str,
        url: &str,
        _: &[(String, String)],
        _: &[u8],
        follow: bool,
        _: i32,
        _: i32,
    ) -> Result<Response, String> {
        if method != "GET" || !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("Solo se admiten páginas HTTP y HTTPS".into());
        }
        let mut env = JVM
            .get()
            .ok_or("JNI")?
            .get_env()
            .map_err(|e| e.to_string())?;
        let data = env
            .with_local_frame(12, |env| -> jni::errors::Result<Vec<u8>> {
                let input = env.new_string(url)?;
                let bytes = env
                    .call_static_method(
                        "es/raul/asteroid/navegador/Engine",
                        "fetch",
                        "(Ljava/lang/String;Z)[B",
                        &[JValue::Object(&input), JValue::Bool(follow as u8)],
                    )?
                    .l()?;
                env.convert_byte_array(JByteArray::from(bytes))
            })
            .map_err(|e| {
                let _ = env.exception_clear();
                e.to_string()
            })?;
        let mut parts = data.splitn(4, |b| *b == b'\n');
        let mut line = || String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
        let status = line().parse().map_err(|_| "Respuesta no válida")?;
        let mime = line();
        let location = line();
        if status == 0 {
            return Err(mime);
        }
        Ok(Response {
            status,
            message: String::new(),
            headers: vec![("Content-Type".into(), mime), ("Location".into(), location)],
            body: parts.next().unwrap_or_default().into(),
        })
    }
}

fn display(page: web::Page, url: &str) -> Value {
    // Android spans use UTF-16 indices, ASTEROID counts Unicode scalars.
    let mut positions = vec![0usize];
    for c in page.text.chars() {
        positions.push(positions.last().unwrap() + c.len_utf16());
    }
    let at = |i: usize| positions[i.min(positions.len() - 1)];
    let runs: Vec<_> = page
        .runs
        .iter()
        .take(20000)
        .map(|r| {
            json!([
                at(r.start),
                at(r.end),
                r.color.unwrap_or(0xff202530) as i32,
                r.size.unwrap_or(16.0).clamp(9., 52.),
                r.bold,
                r.underline,
                r.strike
            ])
        })
        .collect();
    let links: Vec<_> = page
        .links
        .iter()
        .take(5000)
        .filter(|(_, _, u)| u.starts_with("https://") || u.starts_with("http://"))
        .map(|(a, b, u)| json!([at(*a), at(*b), u]))
        .collect();
    json!({"url":url,"title":page.title,"text":page.text,"runs":runs,"links":links,
        "background":page.background.unwrap_or(0xffffffff) as i32,"scripts":page.scripts})
}

fn navigate(mut url: String, viewport: (f32, f32)) -> Result<Value, String> {
    for _ in 0..6 {
        let html = if url == "about:inicio" {
            include_str!("../inicio.html").to_owned()
        } else {
            let res = android::http_request("GET", &url, &[], &[], false, 5000, 15000)?;
            let header = |key: &str| {
                res.headers
                    .iter()
                    .find(|(k, _)| k == key)
                    .map(|p| p.1.as_str())
                    .unwrap_or("")
            };
            if matches!(res.status, 301 | 302 | 303 | 307 | 308) && !header("Location").is_empty() {
                url = web::resolve_url(&url, header("Location"));
                continue;
            }
            if !(200..300).contains(&res.status) {
                return Err(format!("HTTP {}", res.status));
            }
            let mime = header("Content-Type");
            if !(mime.is_empty()
                || mime.starts_with("text/")
                || mime.starts_with("application/xhtml+xml"))
            {
                return Err("Este formato no es una página web".into());
            }
            web::decode_html(&res.body, mime)
        };
        let page = web::render_with_scripts_viewport(&html, &url, 1., true, viewport);
        if let Some(next) = &page.effects.navigation {
            if next != &url && (next.starts_with("https://") || next.starts_with("http://")) {
                url = next.clone();
                continue;
            }
        }
        return Ok(display(page, &url));
    }
    Err("Demasiadas redirecciones".into())
}

#[no_mangle]
pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_render(
    mut env: JNIEnv,
    _: JClass,
    input: JString,
    width: i32,
    height: i32,
) -> jstring {
    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<Value, String> {
            if JVM.get().is_none() {
                let _ = JVM.set(env.get_java_vm().map_err(|e| e.to_string())?);
            }
            let url: String = env.get_string(&input).map_err(|e| e.to_string())?.into();
            navigate(url, (width.max(1) as f32, height.max(1) as f32))
        }))
        .unwrap_or_else(|_| Err("Error al interpretar la página".into()))
        .unwrap_or_else(|message| json!({"error":message}));
    env.new_string(result.to_string())
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

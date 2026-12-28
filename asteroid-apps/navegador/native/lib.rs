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
    // Transport (Engine.java) owns UA, language and session cookies;
    // headers the engine sets (e.g. Cookie from a Session) pass through.
    pub fn http_request(
        method: &str,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
        follow: bool,
        _: i32,
        _: i32,
    ) -> Result<Response, String> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err("Solo se admiten páginas HTTP y HTTPS".into());
        }
        let mut env = JVM
            .get()
            .ok_or("JNI")?
            .get_env()
            .map_err(|e| e.to_string())?;
        let header_text = headers
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join("\n");
        let data = env
            .with_local_frame(16, |env| -> jni::errors::Result<Vec<u8>> {
                let jmethod = env.new_string(method)?;
                let jurl = env.new_string(url)?;
                let jheaders = env.new_string(header_text)?;
                let jbody = env.byte_array_from_slice(body)?;
                let bytes = env
                    .call_static_method(
                        "es/raul/asteroid/navegador/Engine",
                        "fetch",
                        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;[BZ)[B",
                        &[
                            JValue::Object(&jmethod),
                            JValue::Object(&jurl),
                            JValue::Object(&jheaders),
                            JValue::Object(&jbody),
                            JValue::Bool(follow as u8),
                        ],
                    )?
                    .l()?;
                env.convert_byte_array(JByteArray::from(bytes))
            })
            .map_err(|e| {
                let _ = env.exception_clear();
                e.to_string()
            })?;
        // status line, "Name: value" header lines, blank line, body.
        let split = data
            .windows(2)
            .position(|w| w == b"\n\n")
            .ok_or("Respuesta no válida")?;
        let head = String::from_utf8_lossy(&data[..split]).into_owned();
        let mut lines = head.lines();
        let status: i32 = lines
            .next()
            .unwrap_or_default()
            .trim()
            .parse()
            .map_err(|_| "Respuesta no válida")?;
        let mut response_headers = Vec::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                response_headers.push((name.trim().to_string(), value.trim().to_string()));
            }
        }
        if status == 0 {
            let message = response_headers
                .iter()
                .find(|(k, _)| k == "X-Error")
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| "Sin conexión".into());
            return Err(message);
        }
        Ok(Response {
            status,
            message: String::new(),
            headers: response_headers,
            body: data[split + 2..].to_vec(),
        })
    }
}


/// Serialise the styled visual tree exactly as the desktop painter
/// consumes it (same fields as the --paint protocol in test/engine.rs),
/// so the Android painter can lay out boxes/images/controls instead of
/// flattening the page to text.
fn visuals_json(page: &web::Page) -> Value {
    let mut out = Vec::new();
    for item in &page.visuals {
        match item {
            web::Visual::Text(depth, text) => out.push(json!(["t", depth, text])),
            web::Visual::Choice(label, value, selected) => {
                out.push(json!(["c", label, value, selected]))
            }
            web::Visual::Box {
                depth,
                tag,
                style: s,
                url,
                label,
                kind,
                form,
                name,
                value,
                view,
                polygons,
                media,
            } => {
                let g = &s.layout;
                let dims = [
                    s.width.unwrap_or(-1.),
                    s.height.unwrap_or(-1.),
                    g.width_pct.unwrap_or(-1.),
                    g.height_pct.unwrap_or(-1.),
                    g.min_width,
                    g.max_width.unwrap_or(-1.),
                    g.max_pct.unwrap_or(-1.),
                    g.radius,
                    g.line.unwrap_or(-1.),
                    if s.border_style { s.border_width } else { 0. },
                    g.gap,
                    g.min_height,
                ];
                let flags: String = [
                    s.bold,
                    s.underline,
                    s.strike,
                    g.italic,
                    g.pre,
                    g.border_box,
                    g.column,
                    g.auto_margin[3],
                    g.auto_margin[1],
                    g.nowrap,
                ]
                .iter()
                .map(|b| if *b { '1' } else { '0' })
                .collect();
                let paths: Vec<_> = polygons
                    .iter()
                    .map(|(fill, group)| {
                        json!([
                            *fill as i32,
                            group
                                .iter()
                                .map(|points| {
                                    points
                                        .iter()
                                        .flat_map(|(x, y)| [*x, *y])
                                        .collect::<Vec<_>>()
                                })
                                .collect::<Vec<_>>()
                        ])
                    })
                    .collect();
                let opt = |v: Option<f32>| v.unwrap_or(-99999.);
                let extra = [
                    g.position as f32,
                    opt(g.inset[0]),
                    opt(g.inset[1]),
                    opt(g.inset[2]),
                    opt(g.inset[3]),
                    opt(g.inset_pct[0]),
                    opt(g.inset_pct[1]),
                    opt(g.inset_pct[2]),
                    opt(g.inset_pct[3]),
                    g.opacity,
                    g.hidden as u8 as f32,
                    g.overflow_hidden as u8 as f32,
                    opt(g.max_height),
                    g.flex_grow,
                    g.flex_shrink,
                    g.align_self as f32,
                    g.order as f32,
                    g.z_index as f32,
                    g.shadow.map_or(0., |sh| sh.0),
                    g.shadow.map_or(0., |sh| sh.1),
                    g.shadow.map_or(0., |sh| sh.2),
                    g.translate.0,
                    g.translate.1,
                    g.translate_pct.0,
                    g.translate_pct.1,
                    g.wrap as u8 as f32,
                    opt(g.min_pct),
                    // Borde por lado [top, right, bottom, left].
                    if s.border_style { s.border_widths[0] } else { 0. },
                    if s.border_style { s.border_widths[1] } else { 0. },
                    if s.border_style { s.border_widths[2] } else { 0. },
                    if s.border_style { s.border_widths[3] } else { 0. },
                ];
                out.push(json!([
                    "b",
                    depth,
                    tag,
                    format!("{:?}", s.display),
                    format!("{:?}", s.float),
                    format!("{:?}", s.align),
                    s.size,
                    flags,
                    s.color as i32,
                    s.background.unwrap_or(0) as i32,
                    s.border_color as i32,
                    g.fill.unwrap_or(s.color) as i32,
                    s.margin,
                    s.padding,
                    dims,
                    g.justify,
                    g.items,
                    g.valign,
                    url,
                    label,
                    kind,
                    form.map_or(-1, |i| i as i64),
                    name,
                    value,
                    view,
                    paths,
                    extra,
                    g.shadow.map_or(0, |sh| sh.3) as i32,
                    g.bg_image,
                    media
                ]));
            }
        }
    }
    Value::Array(out)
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
    let visuals = visuals_json(&page);
    let forms: Vec<_> = page
        .forms
        .iter()
        .map(|f| {
            json!([f.post, f.action,
                f.fields.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>()])
        })
        .collect();
    json!({"url":url,"title":page.title,"text":page.text,"runs":runs,"links":links,
        "visuals":visuals,"forms":forms,"density":page.density,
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
                    .find(|(k, _)| k.eq_ignore_ascii_case(key))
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

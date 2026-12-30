//! Test the renderer independently of the Android VM.
#![allow(dead_code)]
#[path = "../vm/web.rs"]
mod web;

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
    /// Esta prueba dibuja la página una vez: los scripts no tienen red.
    pub fn exchange(ask: &NetAsk) -> Result<NetReply, String> {
        Err(format!("sin red: {}", ask.url))
    }
    pub fn warm(_: &[String]) {}
    /// Sin fuentes: cada letra es un cuadro de media eme.
    pub fn letters(_: u16, px: f32, _: bool, _: bool, _: bool, text: &str) -> crate::web::ecma::canvas::Letters {
        crate::web::ecma::canvas::Letters { shapes: (0..text.chars().count()).filter_map(|i| Some(tiny_skia::PathBuilder::from_rect(tiny_skia::Rect::from_xywh(i as f32 * px / 2., -px / 2., px / 2., px / 2.)?))).collect(), wide: text.chars().count() as f32 * px / 2., up: px * 0.9, down: px * 0.2 }
    }
    pub fn place(_: &crate::web::Page, _: &str, _: &std::collections::HashMap<String, (u32, u32)>, _: &std::collections::HashMap<String, f32>, _: (f32, f32)) -> Vec<(String, [f32; 4])> { vec![] }
    pub fn photo(_: &str) -> Option<(u32, u32, Vec<u8>)> { None }
    pub fn agent(v: (f32, f32)) -> &'static str { crate::web::user_agent(v) }
    pub fn page_cookies(_: &str) -> String {
        String::new()
    }
    pub fn store_cookies(_: &str, _: &[String]) {}
    pub fn referer(_: &str, _: &str) -> Option<String> { None }
    pub struct Response {
        pub status: i32,
        pub message: String,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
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
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut cmd = Command::new("curl");
        cmd.args(["-q", "-gsS"]);
        if follow {
            cmd.arg("-L");
        }
        if !headers.is_empty() {
            cmd.args(["-H", "@-"]).stdin(Stdio::piped());
        }
        let mut child = cmd
            .args([
                "--proto",
                "=https,http",
                "--max-time",
                "25",
                "--max-filesize",
                "8000000",
                "-A",
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36",
                "-H",
                "Accept-Language: es-ES,es;q=0.9",
                "-w",
                "\n%{http_code}\n%{content_type}\n%{redirect_url}",
                "--",
                url,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut input) = child.stdin.take() {
            for (name, value) in headers {
                writeln!(input, "{name}: {value}").map_err(|e| e.to_string())?;
            }
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into());
        }
        let mut parts = out.stdout.rsplitn(4, |b| *b == b'\n');
        let location = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
        let mime = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
        let status = String::from_utf8_lossy(parts.next().unwrap_or_default())
            .parse()
            .map_err(|_| "HTTP")?;
        Ok(Response {
            status,
            message: String::new(),
            headers: vec![("Content-Type".into(), mime), ("Location".into(), location)],
            body: parts.next().unwrap_or_default().into(),
        })
    }
}

fn show(page: &web::Page) {
    println!(
        "JS {}/{} {}",
        page.scripts.0,
        page.scripts.1,
        page.script_log.join(", ")
    );
    println!(
        "{} | {} links | {} runs | {} forms\n{}",
        page.title,
        page.links.len(),
        page.runs.len(),
        page.forms.len(),
        page.text.chars().take(1200).collect::<String>()
    );
    let len = page.text.chars().count();
    assert!(page.runs.iter().all(|r| r.start < r.end && r.end <= len));
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let url = args.next().ok_or("engine URL [query]")?;
    if url == "--reload" {
        let url = args.next().ok_or("Missing URL")?;
        if !url.starts_with("https://") {
            return Err("Expected HTTPS".into());
        }
        let mut session = web::Session::default();
        for _ in 0..2 {
            let page = web::load_session(&url, 1., true, &mut session)?;
            show(&page);
        }
        return Ok(());
    }
    // Ejecuta los scripts de una página que llega por la entrada y dice qué queda.
    if url == "--guion" {
        let html = std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?;
        let page = web::render_with_scripts(&html, &args.next().unwrap_or("https://e.org/".into()), 1., true);
        println!("título: {}\nscripts: {:?}\n{}", page.title, page.scripts, page.text);
        for l in &page.script_log { println!("| {l}") }
        return Ok(());
    }
    if matches!(url.as_str(), "--paint" | "--paint-static") {
        use std::io::Read;
        let mut bytes = vec![];
        std::io::stdin()
            .take(8_000_001)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 8_000_000 {
            return Err("Page too large".into());
        }
        let base = args.next().ok_or("Base URL")?;
        let mime = args.next().unwrap_or_default();
        let html = web::decode_html(&bytes, &mime);
        let mut dimension = |default| {
            args.next()
                .and_then(|v| v.parse::<u16>().ok())
                .unwrap_or(default)
                .max(1) as f32
        };
        paint(web::render_viewport(
            &html,
            &base,
            1.,
            url == "--paint",
            (dimension(1100), dimension(680)),
        ));
        return Ok(());
    }
    let page = web::load_page(&url, 1., true)?;
    show(&page);
    if let Some(input) = args.next() {
        let form = page
            .forms
            .iter()
            .find(|f| !f.post && !f.query.is_empty())
            .ok_or("No GET form")?;
        let target = form.submit(&input);
        if !target.starts_with("https://") || target.split('/').nth(2) != url.split('/').nth(2) {
            return Err("Expected same HTTPS host".into());
        }
        let result = web::load_page(&target, 1., true)?;
        show(&result);
        if result
            .links
            .iter()
            .any(|(_, _, href)| href.contains("/httpservice/retry/enablejs"))
            || result.text.trim().is_empty()
        {
            return Err("Missing results or JavaScript interstitial".into());
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires public internet and curl"]
fn google_homepage() {
    let page = web::load_page("https://www.google.com/", 1., true).unwrap();
    show(&page);
    assert_eq!(page.title.trim(), "Google");
    assert!(!page.text.contains('\u{fffd}'));
    assert!(page.forms.iter().any(|f| f.query == "q"));
    assert!(!page.links.is_empty());
}

#[test]
#[ignore = "requires public internet and Google Search results"]
fn google_search() {
    let page = web::load_page("https://www.google.com/", 1., true).unwrap();
    let form = page
        .forms
        .iter()
        .find(|f| f.query == "q")
        .expect("search field");
    let url = form.submit("rust language");
    assert!(url.starts_with("https://www.google.com/search?"));
    let results = web::load_page(&url, 1., true).unwrap();
    show(&results);
    assert!(
        results.links.iter().any(|(_, _, href)| {
            let dest = href
                .strip_prefix("https://www.google.com/url?q=")
                .unwrap_or(href);
            matches!(
                dest.split('/').nth(2),
                Some("rust-lang.org" | "www.rust-lang.org" | "doc.rust-lang.org")
            )
        }),
        "No visible result linking to the Rust project"
    );
}

// Tab-separated drawing commands. Arbitrary strings are hex-encoded UTF-8.
fn paint(page: web::Page) {
    fn hex(s: &str) -> String {
        use std::fmt::Write;
        let mut out = String::with_capacity(s.len() * 2);
        for b in s.bytes() {
            write!(out, "{b:02x}").unwrap();
        }
        out
    }
    println!(
        "page\t{}\t{:06x}\t{}",
        hex(&page.title),
        page.background.unwrap_or(0xffffff) & 0xffffff,
        hex(&page.text)
    );
    println!("scripts\t{}\t{}", page.scripts.0, page.scripts.1);
    for entry in &page.script_log {
        println!("script-log\t{entry}");
    }
    if let Some(url) = page.effects.navigation {
        println!("navigate\t{}", hex(&url));
    }
    for cookie in page.effects.cookies {
        println!("cookie\t{}", hex(&cookie));
    }
    for (mime, bytes) in &page.effects.media_segments {
        // base64 without a dependency
        const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
            out.push(T[(b[0] >> 2) as usize] as char);
            out.push(T[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
            out.push(if chunk.len() > 1 { T[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
            out.push(if chunk.len() > 2 { T[(b[2] & 63) as usize] as char } else { '=' });
        }
        println!("mse\t{}\t{}", hex(mime), out);
    }
    for item in page.visuals {
        match std::sync::Arc::unwrap_or_clone(item) {
            web::Visual::Text(depth, text) => println!("text\t{depth}\t{}", hex(&text)),
            web::Visual::Choice(label, value, selected) => println!(
                "choice\t{}\t{}\t{}",
                hex(&label),
                hex(&value),
                selected as u8
            ),
            web::Visual::Box { hint: _,
                depth,
                tag,
                style: s,
                url,
                label,
                kind,
                form,
                control: _,
                handle: _,
                id: _,
                name,
                value,
                view,
                polygons,
                media,
            } => {
                let g = &s.layout;
                let list = |values: &[f32]| {
                    values
                        .iter()
                        .map(f32::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                };
                let dims = list(&[
                    s.width.unwrap_or(-1.),
                    s.height.unwrap_or(-1.),
                    g.width_pct.unwrap_or(-1.),
                    g.height_pct.unwrap_or(-1.),
                    g.min_width,
                    g.max_width.unwrap_or(-1.),
                    g.max_pct.unwrap_or(-1.),
                    g.corners[0].0.0,
                    g.line.unwrap_or(-1.),
                    [0, 1, 2, 3].map(|i| s.border_room(i)).into_iter().fold(0., f32::max),
                    g.gap,
                    g.min_height,
                ]);
                let flags = [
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
                .map(|b| if b { '1' } else { '0' })
                .iter()
                .collect::<String>();
                let paths = std::sync::Arc::unwrap_or_clone(polygons)
                    .into_iter()
                    .map(|(fill, group)| {
                        format!(
                            "{fill:08x}:{}",
                            group
                                .into_iter()
                                .map(|points| list(
                                    &points
                                        .into_iter()
                                        .flat_map(|(x, y)| [x, y])
                                        .collect::<Vec<_>>(),
                                ))
                                .collect::<Vec<_>>()
                                .join("|")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(";");
                let opt = |v: Option<f32>| v.unwrap_or(-99999.);
                let extra = list(&[
                    g.position as f32,
                    opt(g.inset[0]), opt(g.inset[1]), opt(g.inset[2]), opt(g.inset[3]),
                    opt(g.inset_pct[0]), opt(g.inset_pct[1]), opt(g.inset_pct[2]), opt(g.inset_pct[3]),
                    g.opacity,
                    g.hidden as u8 as f32,
                    g.overflow_hidden as u8 as f32,
                    opt(g.max_height),
                    g.flex_grow, g.flex_shrink,
                    g.align_self as f32, g.order as f32, g.z_index as f32,
                    g.shadow.map_or(0., |sh| sh.0), g.shadow.map_or(0., |sh| sh.1),
                    g.shadow.map_or(0., |sh| sh.2),
                    g.translate.0, g.translate.1, g.translate_pct.0, g.translate_pct.1,
                    g.wrap as u8 as f32, opt(g.min_pct),
                    // Borde por lado [top, right, bottom, left].
                    s.border_room(0),
                    s.border_room(1),
                    s.border_room(2),
                    s.border_room(3),
                ]);
                let shadow_color = g.shadow.map_or(0, |sh| sh.3);
                let bg_image = hex(g.bg.urls().next().unwrap_or(""));
                println!("box\t{depth}\t{}\t{:?}\t{:?}\t{:?}\t{}\t{flags}\t{:08x}\t{:08x}\t{:08x}\t{:08x}\t{}\t{}\t{dims}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{paths}\t{extra}\t{shadow_color:08x}\t{bg_image}\t{}",
                    hex(&tag),s.display,s.float,s.align,s.size,s.color,s.background.unwrap_or(0),
                    s.border_tone(0),g.fill.unwrap_or(s.color),list(&s.margin),list(&s.padding),
                    g.justify,g.items,g.valign,hex(&url),hex(&label),hex(&kind),
                    form.map_or(-1,|i|i as i64),hex(&name),hex(&value),list(&view),hex(&media));
            }
        }
    }
    for r in page.runs {
        println!(
            "run\t{}\t{}\t{:06x}\t{}\t{}\t{}\t{}\t{}",
            r.start,
            r.end,
            r.color.unwrap_or(0) & 0xffffff,
            r.size.unwrap_or(16.),
            r.bold as u8,
            r.underline as u8,
            r.strike as u8,
            page.centered.binary_search(&r.start).is_ok() as u8
        );
    }
    for (s, e, url) in page.links {
        println!("link\t{s}\t{e}\t{}", hex(&url));
    }
    for (i, f) in page.forms.iter().enumerate() {
        println!("form\t{}\t{}", f.post as u8, hex(&f.action));
        for (k, v) in &f.fields {
            println!("field\t{i}\t{}\t{}", hex(k), hex(v));
        }
    }
    for w in page.widgets {
        println!(
            "widget\t{}\t{}\t{}\t{}\t{}",
            w.start,
            w.kind,
            w.form.map_or(-1, |i| i as i64),
            hex(&w.name),
            hex(&w.value)
        );
    }
    for (s, e, st) in &page.blocks {
        let hex_bg = st
            .background
            .map_or("ffffff".to_string(), |c| format!("{:06x}", c & 0xffffff));
        let hex_border = format!("{:06x}", st.border_tone(0) & 0xffffff);
        let align = match st.align {
            web::Align::Center => "center",
            web::Align::Right => "right",
            web::Align::Justify => "justify",
            _ => "left",
        };
        println!(
            "block\t{}\t{}\t{}\t{}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{}\t{}\t{:.1}\t{:.1}\t{:?}\t{:?}",
            s, e, hex_bg, align,
            st.margin[0], st.margin[1], st.margin[2], st.margin[3],
            st.padding[0], st.padding[1], st.padding[2], st.padding[3],
            [0, 1, 2, 3].map(|i| st.border_room(i)).into_iter().fold(0., f32::max), hex_border, (0..4).any(|i| st.border_styles[i] != 0) as u8,
            st.width.map_or(-1.0, |w| w),
            st.height.map_or(-1.0, |h| h),
            st.display,
            st.float,
        );
    }
}

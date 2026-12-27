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
    pub struct Response {
        pub status: i32,
        pub message: String,
        pub headers: Vec<(String, String)>,
        pub body: Vec<u8>,
    }
    pub fn http_request(
        _: &str,
        url: &str,
        _: &[(String, String)],
        _: &[u8],
        _: bool,
        _: i32,
        _: i32,
    ) -> Result<Response, String> {
        let out = std::process::Command::new("curl")
            .args([
                "-q",
                "-sSL",
                "--proto",
                "=https,http",
                "--max-time",
                "25",
                "--max-filesize",
                "8000000",
                "-A",
                "asteroid-rust",
                "-w",
                "\n%{http_code}\n%{content_type}",
                "--",
                url,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into());
        }
        let mut parts = out.stdout.rsplitn(3, |b| *b == b'\n');
        let mime = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
        let status = String::from_utf8_lossy(parts.next().unwrap_or_default())
            .parse()
            .map_err(|_| "HTTP")?;
        Ok(Response {
            status,
            message: String::new(),
            headers: vec![("Content-Type".into(), mime)],
            body: parts.next().unwrap_or_default().into(),
        })
    }
}

fn show(page: &web::Page) {
    println!(
        "{} | {} links | {} runs | {} forms\n{}",
        page.title,
        page.links.len(),
        page.runs.len(),
        page.forms.len(),
        page.text.chars().take(1200).collect::<String>()
    );
    assert!(page
        .runs
        .iter()
        .all(|r| r.start < r.end && r.end <= page.text.chars().count()));
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let url = args.next().ok_or("engine URL [query]")?;
    let page = web::load_page(&url, 1., true)?;
    show(&page);
    if let Some(input) = args.next() {
        let form = page.forms.first().ok_or("No GET form")?;
        let target = form.submit(&input);
        if !target.starts_with("https://") || target.split('/').nth(2) != url.split('/').nth(2) {
            return Err("Expected same HTTPS host".into());
        }
        let result = web::load_page(&target, 1., true)?;
        show(&result);
        if result.links.iter().any(|(_, _, href)| href.contains("/httpservice/retry/enablejs"))
            || result.text.trim().is_empty()
        {
            return Err("Missing results or JavaScript interstitial".into());
        }
    }
    Ok(())
}

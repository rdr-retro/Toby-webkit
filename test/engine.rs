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
        pub body: Vec<u8>,
    }
    pub fn http_request(
        _: &str, _: &str, _: &[()], _: &[u8], _: bool, _: i32, _: i32,
    ) -> Result<Response, String> {
        Err("offline".into())
    }
}

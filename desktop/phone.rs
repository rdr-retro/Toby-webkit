//! La «ventana» cuando Toby va dentro de otro: en un teléfono Android la pone la
//! actividad, y en ASTEROID (`embed`), su máquina virtual. Los dedos y el teclado
//! llegan aquí como si fueran los de un ordenador.
use crate::window::{CursorShape, Event, Key};
#[cfg(target_os = "android")]
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

#[cfg(target_os = "android")]
#[repr(C)]
struct Buffer { width: i32, height: i32, stride: i32, format: i32, bits: *mut c_void, reserved: [u32; 6] }
#[cfg(target_os = "android")]
#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
    fn ANativeWindow_release(w: *mut c_void);
    fn ANativeWindow_setBuffersGeometry(w: *mut c_void, width: i32, height: i32, format: i32) -> i32;
    fn ANativeWindow_lock(w: *mut c_void, out: *mut Buffer, dirty: *mut c_void) -> i32;
    fn ANativeWindow_unlockAndPost(w: *mut c_void) -> i32;
}
#[cfg(target_os = "android")]
#[link(name = "log")]
extern "C" { fn __android_log_write(level: c_int, tag: *const c_char, text: *const c_char) -> c_int; }

#[derive(Default)]
struct Shared {
    events: Vec<Event>,
    /// Medida de la pantalla en píxeles de la página.
    size: (u32, u32),
    typing: bool,
    /// Última vez que la persona ha tocado: el teclado solo sale si es por ella, y
    /// no porque la página elija un campo por su cuenta.
    tapped: Option<std::time::Instant>,
    back: bool,
    ended: bool,
    running: bool,
    /// Lo copiado aquí, hasta que se lo lleve el teléfono.
    copied: Option<String>,
    clip: String,
    key: Option<Vec<u8>>,
    /// Dónde guarda sus cosas.
    place: Option<std::path::PathBuf>,
}
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static NEWS: Condvar = Condvar::new();
/// La superficie donde se pinta. Aparte: Android no puede quitarla a medias.
static SURFACE: Mutex<Surface> = Mutex::new(Surface { at: 0, last: Vec::new(), size: (0, 0), turn: 0 });
/// `turn` sube con cada imagen nueva.
struct Surface { at: usize, last: Vec<u32>, size: (u32, u32), turn: u64 }

fn held<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
fn with<T>(f: impl FnOnce(&mut Shared) -> T) -> T { f(held(&SHARED).get_or_insert_with(Shared::default)) }
fn send(e: Event) { with(|s| s.events.push(e)); NEWS.notify_all() }
/// Sin ventana delante no hay que gastar batería.
fn seen() -> bool { held(&SURFACE).at != 0 }

#[cfg(target_os = "android")]
pub fn key() -> Option<Vec<u8>> { with(|s| s.key.clone()).filter(|k| k.len() == 32) }

#[cfg(feature = "embed")]
pub fn place() -> Option<std::path::PathBuf> { with(|s| s.place.clone()) }

#[cfg(target_os = "android")]
impl Surface {
    fn show(&self) {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        if self.at == 0 || w == 0 || self.last.len() < w * h { return }
        let win = self.at as *mut c_void;
        // Seguro: la superficie no se suelta sin coger antes este mismo cerrojo.
        unsafe {
            let mut b: Buffer = std::mem::zeroed();
            if ANativeWindow_lock(win, &mut b, std::ptr::null_mut()) != 0 { return }
            if !b.bits.is_null() && matches!(b.format, 1 | 2) {
                let (bw, bh, stride) = (b.width.max(0) as usize, b.height.max(0) as usize, b.stride.max(0) as usize);
                for y in 0..bh {
                    let to = std::slice::from_raw_parts_mut(b.bits.cast::<u32>().add(y * stride), bw);
                    // La escala puede dejar un punto suelto en el borde: se repite el último.
                    let from = &self.last[y.min(h - 1) * w..][..w];
                    for (d, s) in to.iter_mut().zip(from) { *d = s & 0xff00_ff00 | (s & 0xff) << 16 | s >> 16 & 0xff }
                    if bw > w { let v = to[w - 1]; to[w..].fill(v) }
                }
            }
            ANativeWindow_unlockAndPost(win);
        }
    }
}

pub struct Window;
impl Window {
    pub fn new(_: &str, _: u32, _: u32) -> Result<Self, String> { Ok(Window) }
    pub fn size(&self) -> (u32, u32) { with(|s| s.size) }
    /// `pixels` ya viene en puntos de la pantalla; la medida, en los de la página.
    pub fn update(&mut self, pixels: &[u32], width: u32, height: u32) {
        let k = crate::paint::scale();
        let real = |v: u32| (v as f32 * k).round() as u32;
        let mut s = held(&SURFACE);
        s.size = (real(width), real(height));
        s.last.clear();
        s.last.extend_from_slice(pixels);
        s.turn += 1;
        #[cfg(target_os = "android")]
        s.show();
    }
    pub fn set_title(&self, _: &str) {}
    pub fn set_cursor(&mut self, _: CursorShape) {}
    pub fn get_clipboard(&self) -> Option<String> { with(|s| Some(s.clip.clone()).filter(|c| !c.is_empty())) }
    pub fn set_clipboard(&self, text: &str) { with(|s| { s.clip = text.to_owned(); s.copied = Some(text.to_owned()) }) }
    pub fn minimize(&self) {}
    pub fn toggle_maximize(&self) {}
    pub fn is_maximized(&self) -> bool { true }
    pub fn start_drag(&self) {}
    pub fn close(&self) { send(Event::Close) }
    pub fn tell(&self, typing: bool, back: bool) { with(|s| (s.typing, s.back) = (typing && (s.typing || s.tapped.is_some_and(|t| t.elapsed() < Duration::from_millis(1500))), back)) }
    pub fn poll(&mut self) -> Vec<Event> { with(|s| std::mem::take(&mut s.events)) }
    pub fn wait(&mut self, timeout_ms: u64) {
        let ms = if seen() { timeout_ms.clamp(1, 50) } else { 400 };
        let g = held(&SHARED);
        if g.as_ref().is_some_and(|s| !s.events.is_empty()) { return }
        let _ = NEWS.wait_timeout(g, Duration::from_millis(ms));
    }
}

#[cfg(target_os = "android")]
fn note(text: &str) {
    if let Ok(t) = CString::new(text.replace('\0', " ")) { unsafe { __android_log_write(5, c"Toby".as_ptr(), t.as_ptr()); } }
}
#[cfg(not(target_os = "android"))]
fn note(text: &str) { eprintln!("toby: {text}") }

/// Arranca el navegador, o le pasa la dirección si ya estaba en marcha.
/// `files`: carpeta para sus cosas; `w` y `h`, en puntos de la pantalla.
pub fn start(files: &str, key: Option<Vec<u8>>, url: &str, w: i32, h: i32, scale: f32) {
    let size = sized(w, h, scale);
    let first = with(|s| {
        s.size = size;
        if s.running { return false }
        *s = Shared { size, key, running: true, place: Some(files.into()), ..Shared::default() };
        true
    });
    if !first {
        if !url.is_empty() { send(Event::Open(url.to_owned())) }
        return send(Event::Resize(size.0, size.1));
    }
    let url = if url.is_empty() { crate::chrome::HOME_URL.to_owned() } else { url.to_owned() };
    let work = move || {
        crate::android::sweep();
        crate::web::use_own_name(crate::marks::own_name_kept());
        if let Err(e) = crate::run_window(url, size) { note(&e) }
        crate::android::leave_nothing();
    };
    let run = move || {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        with(|s| (s.running, s.ended) = (false, true));
    };
    if let Err(e) = std::thread::Builder::new().name("toby".into()).stack_size(64 << 20).spawn(run) { note(&e.to_string()); with(|s| (s.running, s.ended) = (false, true)) }
}

/// Medida de la página en una pantalla de `w` por `h`, que tiene `scale` puntos
/// por cada uno de los suyos.
fn sized(w: i32, h: i32, scale: f32) -> (u32, u32) {
    crate::paint::set_scale(scale);
    let k = crate::paint::scale();
    ((w.max(1) as f32 / k).round().max(1.0) as u32, (h.max(1) as f32 / k).round().max(1.0) as u32)
}
pub fn resize(w: i32, h: i32, scale: f32) {
    let size = sized(w, h, scale);
    with(|s| s.size = size);
    send(Event::Resize(size.0, size.1));
}

/// 0 mover, 1 apretar, 2 soltar y 3 desplazar (`y`, cuánto), en la pantalla.
pub fn touch(kind: i32, x: f32, y: f32) {
    let k = crate::paint::scale();
    let (x, y) = (x / k, y / k);
    if kind == 2 { with(|s| s.tapped = Some(std::time::Instant::now())) }
    send(match kind { 0 => Event::MouseMove(x, y), 1 => Event::MouseDown(x, y), 2 => Event::MouseUp(x, y), _ => Event::MouseWheel(0.0, y / crate::WHEEL_STEP) });
}

/// `what`: el número de una letra, o en negativo una tecla de la lista.
pub fn press(what: i32, ctrl: bool, alt: bool, shift: bool) {
    const KEYS: [Key; 13] = [Key::Backspace, Key::Return, Key::Tab, Key::Escape, Key::Delete, Key::Left, Key::Right, Key::Up, Key::Down, Key::Home, Key::End, Key::PageUp, Key::PageDown];
    let key = if what < 0 { KEYS.get((-1 - what) as usize).copied() } else { match char::from_u32(what as u32) { Some('\n') => Some(Key::Return), Some(' ') => Some(Key::Space), Some(c) if !c.is_control() => Some(Key::Char(c)), _ => None } };
    if let Some(key) = key { send(Event::Key { key, ctrl, alt, shift }) }
}

/// 1: se está escribiendo; 2: se puede ir atrás; 4: hay algo copiado; 8: ha acabado.
pub fn state() -> i32 { with(|s| s.typing as i32 | (s.back as i32) << 1 | (s.copied.is_some() as i32) << 2 | (s.ended as i32) << 3) }
pub fn copied() -> String { with(|s| s.copied.take()).unwrap_or_default() }
/// Lo que hay copiado fuera, para poder pegarlo.
pub fn set_clip(t: String) { with(|s| s.clip = t) }
/// Deja de verse: puede que nos cierren sin avisar.
pub fn keep() { crate::vault::save() }
/// Si se está viendo; si no, no hay que gastar.
#[cfg(feature = "embed")]
pub fn shown(on: bool) { held(&SURFACE).at = on as usize }
/// Da la última imagen (`0xFFRRGGBB`, ancho y alto) si es otra que la número
/// `had`, y dice su número.
#[cfg(feature = "embed")]
pub fn frame(had: u64, f: impl FnOnce(&[u32], u32, u32)) -> u64 {
    let s = held(&SURFACE);
    if s.turn != had && s.size.0 > 0 { f(&s.last, s.size.0, s.size.1) }
    s.turn
}

/// Las puertas para la actividad de Android.
#[cfg(target_os = "android")]
mod doors {
    use super::*;
    use jni::objects::{JByteArray, JClass, JObject, JString};
    use jni::sys::{jboolean, jfloat, jint, jstring};
    use jni::JNIEnv;

    fn text(env: &mut JNIEnv, s: &JString) -> String { env.get_string(s).map(|s| s.into()).unwrap_or_default() }

    #[no_mangle]
    pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_start(mut env: JNIEnv, _: JClass, files: JString, cache: JString, key: JByteArray, url: JString, w: jint, h: jint, scale: jfloat) {
        let (files, cache, url) = (text(&mut env, &files), text(&mut env, &cache), text(&mut env, &url));
        if !files.is_empty() {
            std::env::set_var("HOME", &files);
            std::env::set_var("TMPDIR", &cache);
            std::panic::set_hook(Box::new(|p| note(&format!("fallo: {p}"))));
        }
        let key = env.convert_byte_array(key).ok();
        start(&files, key, &url, w, h, scale);
    }
    #[no_mangle]
    pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_surface(env: JNIEnv, _: JClass, surface: JObject, w: jint, h: jint, scale: jfloat) {
        let mut s = held(&SURFACE);
        let old = std::mem::take(&mut s.at);
        // Seguro: `at` es de aquí y ya no lo tiene nadie más.
        if old != 0 { unsafe { ANativeWindow_release(old as *mut c_void) } }
        if surface.as_raw().is_null() { return }
        let win = unsafe { ANativeWindow_fromSurface(env.get_raw().cast(), surface.as_raw().cast()) };
        if win.is_null() { return }
        unsafe { ANativeWindow_setBuffersGeometry(win, w, h, 1); }
        s.at = win as usize;
        s.show();
        drop(s);
        resize(w, h, scale);
    }
    #[no_mangle]
    pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_touch(_: JNIEnv, _: JClass, kind: jint, x: jfloat, y: jfloat) { touch(kind, x, y) }
    #[no_mangle]
    pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_key(_: JNIEnv, _: JClass, what: jint, ctrl: jboolean, alt: jboolean, shift: jboolean) { press(what, ctrl != 0, alt != 0, shift != 0) }
    #[no_mangle]
    pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_state(_: JNIEnv, _: JClass) -> jint { state() }
    #[no_mangle]
    pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_copied(env: JNIEnv, _: JClass) -> jstring { env.new_string(copied()).map_or(std::ptr::null_mut(), |s| s.into_raw()) }
    #[no_mangle]
    pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_clip(mut env: JNIEnv, _: JClass, t: JString) { let t = text(&mut env, &t); set_clip(t) }
    #[no_mangle]
    pub extern "system" fn Java_es_raul_asteroid_navegador_Engine_keep(_: JNIEnv, _: JClass) { keep() }
}

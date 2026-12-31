//! Recordar la sesión al cerrar: las cookies que tienen fecha y lo guardado con
//! `localStorage`, cifrados en un fichero. La clave la guarda el sistema en su
//! almacén (Secret Service en Linux, DPAPI en Windows, Keychain en macOS). Si no
//! lo hay, no se escribe nada en el disco.
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

// --- Cifrado: ChaCha20-Poly1305, como en RFC 8439 ---------------------------

fn block(key: &[u8; 32], count: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let word = |b: &[u8], i: usize| u32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
    let mut s = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574, 0, 0, 0, 0, 0, 0, 0, 0, count, 0, 0, 0];
    for i in 0..8 { s[4 + i] = word(key, i) }
    for i in 0..3 { s[13 + i] = word(nonce, i) }
    let start = s;
    let mut turn = |a: usize, b: usize, c: usize, d: usize| {
        s[a] = s[a].wrapping_add(s[b]); s[d] = (s[d] ^ s[a]).rotate_left(16);
        s[c] = s[c].wrapping_add(s[d]); s[b] = (s[b] ^ s[c]).rotate_left(12);
        s[a] = s[a].wrapping_add(s[b]); s[d] = (s[d] ^ s[a]).rotate_left(8);
        s[c] = s[c].wrapping_add(s[d]); s[b] = (s[b] ^ s[c]).rotate_left(7);
    };
    for _ in 0..10 {
        for i in 0..4 { turn(i, 4 + i, 8 + i, 12 + i) }
        for i in 0..4 { turn(i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4) }
    }
    let mut out = [0; 64];
    for i in 0..16 { out[i * 4..i * 4 + 4].copy_from_slice(&s[i].wrapping_add(start[i]).to_le_bytes()) }
    out
}
fn stream(key: &[u8; 32], nonce: &[u8; 12], data: &mut [u8]) {
    for (i, part) in data.chunks_mut(64).enumerate() { for (d, k) in part.iter_mut().zip(block(key, i as u32 + 1, nonce)) { *d ^= k } }
}
/// El sello: con otra clave, o con un solo bit cambiado, sale distinto.
fn seal(key: &[u8; 32], nonce: &[u8; 12], extra: &[u8], data: &[u8]) -> [u8; 16] {
    let once = block(key, 0, nonce);
    let mut text = Vec::with_capacity(data.len() + 64);
    for part in [extra, data] { text.extend_from_slice(part); text.resize(text.len().div_ceil(16) * 16, 0) }
    text.extend_from_slice(&(extra.len() as u64).to_le_bytes());
    text.extend_from_slice(&(data.len() as u64).to_le_bytes());
    poly(once[..32].try_into().unwrap(), &text)
}
fn poly(key: &[u8; 32], text: &[u8]) -> [u8; 16] {
    const M: u64 = (1 << 26) - 1;
    let w = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as u64;
    let r = [w(key, 0) & 0x3ff_ffff, w(key, 3) >> 2 & 0x3ff_ff03, w(key, 6) >> 4 & 0x3ff_c0ff, w(key, 9) >> 6 & 0x3f0_3fff, w(key, 12) >> 8 & 0x00f_ffff];
    let mut h = [0u64; 5];
    for part in text.chunks(16) {
        let mut b = [0u8; 17];
        b[..part.len()].copy_from_slice(part);
        b[part.len()] = 1;
        h[0] += w(&b, 0) & M; h[1] += w(&b, 3) >> 2 & M; h[2] += w(&b, 6) >> 4 & M; h[3] += w(&b, 9) >> 6 & M; h[4] += w(&b, 12) >> 8 | (b[16] as u64) << 24;
        let mut d = [0u64; 5];
        for (i, x) in h.iter().enumerate() { for (j, y) in r.iter().enumerate() { let k = i + j; d[k % 5] += x * y * if k > 4 { 5 } else { 1 } } }
        let mut c = 0;
        for i in 0..5 { d[i] += c; c = d[i] >> 26; h[i] = d[i] & M }
        h[0] += c * 5;
        h[1] += h[0] >> 26;
        h[0] &= M;
    }
    let mut c = 0;
    for i in 0..5 { h[i] += c; c = h[i] >> 26; h[i] &= M }
    h[0] += c * 5; h[1] += h[0] >> 26; h[0] &= M;
    // Menos el primo, si cabe; sin mirar cuál de los dos es.
    let mut g = [0u64; 5];
    c = 5;
    for i in 0..5 { g[i] = h[i] + c; c = g[i] >> 26; g[i] &= M }
    let pick = 0u64.wrapping_sub(c);
    for i in 0..5 { h[i] = h[i] & !pick | g[i] & pick }
    let all = h[0] as u128 | (h[1] as u128) << 26 | (h[2] as u128) << 52 | (h[3] as u128) << 78 | (h[4] as u128) << 104;
    all.wrapping_add(u128::from_le_bytes(key[16..].try_into().unwrap())).to_le_bytes()
}
const MARK: &[u8] = b"TOBY-SESION-1\n";
fn close(key: &[u8; 32], nonce: [u8; 12], text: &[u8]) -> Vec<u8> {
    let mut data = text.to_vec();
    stream(key, &nonce, &mut data);
    let tag = seal(key, &nonce, MARK, &data);
    [MARK, &nonce, &tag, &data].concat()
}
fn open(key: &[u8; 32], file: &[u8]) -> Option<Vec<u8>> {
    let rest = file.strip_prefix(MARK)?;
    if rest.len() < 28 { return None }
    let (nonce, tag, data) = (rest[..12].try_into().ok()?, &rest[12..28], &rest[28..]);
    let good = seal(key, nonce, MARK, data).iter().zip(tag).fold(0, |n, (a, b)| n | (a ^ b)) == 0;
    good.then(|| { let mut d = data.to_vec(); stream(key, nonce, &mut d); d })
}

// --- Lo que se guarda -------------------------------------------------------

type Kept = (String, Vec<(String, Vec<(String, String)>)>);
fn pack(k: &Kept) -> Vec<u8> {
    let mut out = Vec::new();
    let text = |out: &mut Vec<u8>, s: &str| { out.extend_from_slice(&(s.len() as u32).to_le_bytes()); out.extend_from_slice(s.as_bytes()) };
    text(&mut out, &k.0);
    out.extend_from_slice(&(k.1.len() as u32).to_le_bytes());
    for (site, list) in &k.1 {
        text(&mut out, site);
        out.extend_from_slice(&(list.len() as u32).to_le_bytes());
        for (a, b) in list { text(&mut out, a); text(&mut out, b) }
    }
    out
}
fn unpack(mut d: &[u8]) -> Option<Kept> {
    fn num(d: &mut &[u8]) -> Option<usize> { let (n, r) = d.split_at_checked(4)?; *d = r; Some(u32::from_le_bytes(n.try_into().ok()?) as usize) }
    fn text(d: &mut &[u8]) -> Option<String> { let n = num(d)?; let (s, r) = d.split_at_checked(n)?; *d = r; String::from_utf8(s.to_vec()).ok() }
    let cookies = text(&mut d)?;
    let mut sites = Vec::new();
    for _ in 0..num(&mut d)? { let site = text(&mut d)?; let mut list = Vec::new(); for _ in 0..num(&mut d)? { list.push((text(&mut d)?, text(&mut d)?)) } sites.push((site, list)) }
    Some((cookies, sites))
}

pub fn folder() -> Option<PathBuf> {
    #[cfg(feature = "embed")]
    return crate::phone::place().map(|d| d.join("toby-nav"));
    #[cfg(not(feature = "embed"))]
    let dir = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    #[cfg(not(feature = "embed"))]
    let base = if cfg!(windows) { dir("LOCALAPPDATA") } else if cfg!(target_os = "macos") { dir("HOME").map(|h| h.join("Library/Application Support")) } else { dir("XDG_DATA_HOME").or_else(|| dir("HOME").map(|h| h.join(".local/share"))) };
    #[cfg(not(feature = "embed"))]
    Some(base?.join("toby-nav"))
}
/// Escribe a la vez todo o nada, y solo para esta persona.
fn write(path: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    if let Some(d) = path.parent() { fs::create_dir_all(d)?; #[cfg(unix)] { use std::os::unix::fs::PermissionsExt; fs::set_permissions(d, fs::Permissions::from_mode(0o700))? } }
    let temp = path.with_extension("nuevo");
    let _ = fs::remove_file(&temp);
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)] std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&temp)?;
    f.write_all(data)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&temp, path)
}
fn chance<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0; N];
    random(&mut b).then_some(b)
}
#[cfg(unix)]
fn random(b: &mut [u8]) -> bool { use std::io::Read; fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(b)).is_ok() }
#[cfg(windows)]
fn random(b: &mut [u8]) -> bool {
    #[link(name = "bcrypt")]
    extern "system" { fn BCryptGenRandom(alg: *mut std::ffi::c_void, buf: *mut u8, n: u32, flags: u32) -> i32; }
    unsafe { BCryptGenRandom(std::ptr::null_mut(), b.as_mut_ptr(), b.len() as u32, 2) == 0 }
}

struct Vault { key: [u8; 32], path: PathBuf, last: Vec<u8> }
static VAULT: Mutex<Option<Vault>> = Mutex::new(None);
/// Ya se sabe si hay algo que recordar.
static READY: OnceLock<()> = OnceLock::new();
static ASKED: OnceLock<()> = OnceLock::new();

/// Pide la clave y devuelve a su sitio lo de la última vez. Va aparte: el
/// sistema puede tener que preguntar por la contraseña del almacén.
pub fn start() {
    let _ = ASKED.set(());
    let work = || {
        let Some(path) = folder().map(|d| d.join("sesion")) else { return };
        let old = fs::read(&path).ok();
        match secret() {
            Ok(key) => {
                if let Some(k) = old.and_then(|o| open(&key, &o)).and_then(|d| unpack(&d)) {
                    crate::android::bring_cookies(&k.0);
                    crate::web::live::bring_stores(k.1);
                }
                *VAULT.lock().unwrap() = Some(Vault { key, path, last: Vec::new() });
            }
            Err(e) => eprintln!("La sesión no se recordará al cerrar: {e}"),
        }
    };
    let _ = std::thread::Builder::new().name("toby-sesion".into()).spawn(move || {
        work();
        let _ = READY.set(());
        // Por si el programa acaba de golpe.
        loop { std::thread::sleep(std::time::Duration::from_secs(15)); save() }
    });
}
/// Espera un poco a lo recordado antes de pedir la primera página.
pub fn settle() {
    if ASKED.get().is_none() { return }
    let start = std::time::Instant::now();
    while READY.get().is_none() && start.elapsed().as_millis() < 1500 { std::thread::sleep(std::time::Duration::from_millis(10)) }
}
pub fn save() {
    let mut v = VAULT.lock().unwrap();
    let Some(v) = v.as_mut() else { return };
    let text = pack(&(crate::android::lasting_cookies(), crate::web::live::lasting_stores()));
    if text == v.last || text.len() > 64 << 20 { return }
    let Some(nonce) = chance() else { return };
    match write(&v.path, &close(&v.key, nonce, &text)) { Ok(()) => v.last = text, Err(e) => eprintln!("No se puede guardar la sesión: {e}") }
}
/// Sale de todos los sitios: no queda nada, ni aquí ni en el disco.
pub fn forget() {
    crate::android::forget_cookies();
    crate::android::forget_strict();
    crate::web::live::forget_stores();
    if let Some(p) = folder().map(|d| d.join("sesion")) { let _ = fs::remove_file(p); }
    if let Some(v) = VAULT.lock().unwrap().as_mut() { v.last.clear() }
}

/// La clave del almacén del sistema; si no hay, se crea una.
fn secret() -> Result<[u8; 32], String> {
    match keys::read()? {
        Some(k) => <[u8; 32]>::try_from(k.as_slice()).map_err(|_| "la clave guardada no vale".into()),
        None => { let k: [u8; 32] = chance().ok_or("sin números al azar")?; keys::write(&k)?; Ok(k) }
    }
}

#[cfg(windows)]
mod keys {
    use std::ffi::c_void;
    #[repr(C)]
    struct Blob { n: u32, p: *mut u8 }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(data: *const Blob, name: *const u16, salt: *const Blob, a: *mut c_void, b: *mut c_void, flags: u32, out: *mut Blob) -> i32;
        fn CryptUnprotectData(data: *const Blob, name: *mut *mut u16, salt: *const Blob, a: *mut c_void, b: *mut c_void, flags: u32, out: *mut Blob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" { fn LocalFree(p: *mut c_void) -> *mut c_void; }
    fn turn(data: &[u8], lock: bool) -> Option<Vec<u8>> {
        let (from, mut out) = (Blob { n: data.len() as u32, p: data.as_ptr() as *mut u8 }, Blob { n: 0, p: std::ptr::null_mut() });
        let none = std::ptr::null_mut();
        // 1: sin preguntar nada en pantalla.
        unsafe {
            let ok = if lock { CryptProtectData(&from, std::ptr::null(), std::ptr::null(), none, none, 1, &mut out) } else { CryptUnprotectData(&from, std::ptr::null_mut(), std::ptr::null(), none, none, 1, &mut out) };
            if ok == 0 || out.p.is_null() { return None }
            let v = std::slice::from_raw_parts(out.p, out.n as usize).to_vec();
            LocalFree(out.p.cast());
            Some(v)
        }
    }
    pub fn read() -> Result<Option<Vec<u8>>, String> {
        let Some(p) = super::folder().map(|d| d.join("clave")) else { return Err("sin carpeta".into()) };
        // Una clave de otra persona o de otro equipo no se puede abrir: se hace otra.
        Ok(std::fs::read(p).ok().and_then(|d| turn(&d, false)))
    }
    pub fn write(k: &[u8]) -> Result<(), String> {
        let d = turn(k, true).ok_or("Windows no protege la clave")?;
        super::write(&super::folder().ok_or("sin carpeta")?.join("clave"), &d).map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "macos")]
mod keys {
    use std::ffi::c_void;
    #[link(name = "Security", kind = "framework")]
    extern "C" {
        fn SecKeychainFindGenericPassword(chain: *const c_void, sn: u32, s: *const u8, an: u32, a: *const u8, n: *mut u32, p: *mut *mut c_void, item: *mut *mut c_void) -> i32;
        fn SecKeychainAddGenericPassword(chain: *mut c_void, sn: u32, s: *const u8, an: u32, a: *const u8, n: u32, p: *const c_void, item: *mut *mut c_void) -> i32;
        fn SecKeychainItemFreeContent(attrs: *mut c_void, p: *mut c_void) -> i32;
    }
    const S: &[u8] = b"Toby nav";
    const A: &[u8] = b"sesion";
    pub fn read() -> Result<Option<Vec<u8>>, String> {
        let (mut n, mut p) = (0, std::ptr::null_mut());
        match unsafe { SecKeychainFindGenericPassword(std::ptr::null(), S.len() as u32, S.as_ptr(), A.len() as u32, A.as_ptr(), &mut n, &mut p, std::ptr::null_mut()) } {
            0 => unsafe { let v = std::slice::from_raw_parts(p as *const u8, n as usize).to_vec(); SecKeychainItemFreeContent(std::ptr::null_mut(), p); Ok(Some(v)) },
            // errSecItemNotFound
            -25300 => Ok(None),
            e => Err(format!("el llavero contesta {e}")),
        }
    }
    pub fn write(k: &[u8]) -> Result<(), String> {
        match unsafe { SecKeychainAddGenericPassword(std::ptr::null_mut(), S.len() as u32, S.as_ptr(), A.len() as u32, A.as_ptr(), k.len() as u32, k.as_ptr().cast(), std::ptr::null_mut()) } { 0 => Ok(()), e => Err(format!("el llavero contesta {e}")) }
    }
}

/// La guarda la aplicación, cifrada con el almacén de claves del teléfono.
#[cfg(target_os = "android")]
mod keys {
    pub fn read() -> Result<Option<Vec<u8>>, String> { crate::phone::key().map(Some).ok_or_else(|| "el teléfono no ha dado su clave".into()) }
    pub fn write(_: &[u8]) -> Result<(), String> { Err("la clave la pone el teléfono".into()) }
}

#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
mod keys {
    //! Secret Service por D-Bus: lo justo para guardar una clave y volver a leerla.
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    /// Escribe valores como los quiere D-Bus: cada uno en un múltiplo de su medida.
    #[derive(Default)]
    struct Out(Vec<u8>);
    impl Out {
        fn pad(&mut self, n: usize) -> &mut Self { while self.0.len() % n != 0 { self.0.push(0) } self }
        fn num(&mut self, n: u32) -> &mut Self { self.pad(4).0.extend_from_slice(&n.to_le_bytes()); self }
        fn text(&mut self, s: &str) -> &mut Self { self.num(s.len() as u32).0.extend_from_slice(s.as_bytes()); self.0.push(0); self }
        fn sig(&mut self, s: &str) -> &mut Self { self.0.push(s.len() as u8); self.0.extend_from_slice(s.as_bytes()); self.0.push(0); self }
        fn bytes(&mut self, b: &[u8]) -> &mut Self { self.num(b.len() as u32).0.extend_from_slice(b); self }
        /// Una lista: su medida va delante y no cuenta el hueco del primero.
        fn list(&mut self, align: usize, f: impl FnOnce(&mut Self)) -> &mut Self {
            self.num(0);
            let at = self.0.len();
            self.pad(align);
            let from = self.0.len();
            f(self);
            let n = (self.0.len() - from) as u32;
            self.0[at - 4..at].copy_from_slice(&n.to_le_bytes());
            self
        }
    }
    struct In<'a>(&'a [u8], usize);
    impl In<'_> {
        fn pad(&mut self, n: usize) { self.1 = self.1.div_ceil(n) * n }
        fn num(&mut self) -> Option<u32> { self.pad(4); let b = self.0.get(self.1..self.1 + 4)?; self.1 += 4; Some(u32::from_le_bytes(b.try_into().ok()?)) }
        fn bytes(&mut self) -> Option<Vec<u8>> { let n = self.num()? as usize; let b = self.0.get(self.1..self.1.checked_add(n)?)?.to_vec(); self.1 += n; Some(b) }
        fn text(&mut self) -> Option<String> { let b = self.bytes()?; self.1 += 1; String::from_utf8(b).ok() }
        fn sig(&mut self) -> Option<String> { let n = *self.0.get(self.1)? as usize; let b = self.0.get(self.1 + 1..self.1 + 1 + n)?.to_vec(); self.1 += n + 2; String::from_utf8(b).ok() }
        fn paths(&mut self) -> Option<Vec<String>> { let n = self.num()? as usize; let end = self.1 + n; let mut l = vec![]; while self.1 < end { l.push(self.text()?) } Some(l) }
    }
    struct Heard { kind: u8, answers: u32, path: String, body: Vec<u8> }
    struct Bus { s: UnixStream, serial: u32 }
    const WHO: &str = "org.freedesktop.secrets";
    const ROOT: &str = "/org/freedesktop/secrets";
    const SERVICE: &str = "org.freedesktop.Secret.Service";

    impl Bus {
        fn new() -> Option<Bus> {
            let env = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok();
            let near = std::env::var("XDG_RUNTIME_DIR").ok().map(|d| format!("unix:path={d}/bus"));
            let place = env.or(near)?.split(';').find_map(|a| a.strip_prefix("unix:")?.split(',').find_map(|p| p.strip_prefix("path=").map(str::to_owned)))?;
            let s = UnixStream::connect(place).ok()?;
            s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
            let mut b = Bus { s, serial: 0 };
            use std::os::unix::fs::MetadataExt;
            let uid = std::fs::metadata("/proc/self").ok()?.uid().to_string();
            let hex: String = uid.bytes().map(|c| format!("{c:02x}")).collect();
            b.s.write_all(format!("\0AUTH EXTERNAL {hex}\r\n").as_bytes()).ok()?;
            let mut line = Vec::new();
            while !line.ends_with(b"\r\n") { let mut c = [0]; b.s.read_exact(&mut c).ok()?; line.push(c[0]); if line.len() > 500 { return None } }
            if !line.starts_with(b"OK ") { return None }
            b.s.write_all(b"BEGIN\r\n").ok()?;
            b.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "Hello", "", Out::default())?;
            Some(b)
        }
        fn send(&mut self, to: &str, path: &str, face: &str, name: &str, sig: &str, body: Out) -> Option<u32> {
            self.serial += 1;
            let mut m = Out(vec![b'l', 1, 0, 1]);
            m.num(body.0.len() as u32).num(self.serial);
            m.list(8, |m| {
                for (code, kind, v) in [(1u8, "o", path), (2, "s", face), (3, "s", name), (6, "s", to)] { m.pad(8).0.push(code); m.sig(kind).text(v); }
                if !sig.is_empty() { m.pad(8).0.push(8); m.sig("g").sig(sig); }
            });
            m.pad(8).0.extend_from_slice(&body.0);
            self.s.write_all(&m.0).ok()?;
            Some(self.serial)
        }
        fn hear(&mut self) -> Option<Heard> {
            let mut h = [0; 16];
            self.s.read_exact(&mut h).ok()?;
            if h[0] != b'l' { return None }
            let n = |i: usize| u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]) as usize;
            let (body, fields) = (n(4), n(12));
            if body > 1 << 24 || fields > 1 << 20 { return None }
            let mut rest = vec![0; fields.div_ceil(8) * 8 + body];
            self.s.read_exact(&mut rest).ok()?;
            let mut out = Heard { kind: h[1], answers: 0, path: String::new(), body: rest[fields.div_ceil(8) * 8..].to_vec() };
            let mut r = In(&rest[..fields], 0);
            while r.1 < fields {
                r.pad(8);
                let Some(code) = r.0.get(r.1).copied() else { break };
                r.1 += 1;
                match r.sig()?.as_str() { "u" => { let v = r.num()?; if code == 5 { out.answers = v } } "g" => { r.sig()?; } "s" | "o" => { let v = r.text()?; if code == 1 { out.path = v } } _ => return None }
            }
            Some(out)
        }
        fn call(&mut self, to: &str, path: &str, face: &str, name: &str, sig: &str, body: Out) -> Option<Vec<u8>> {
            let n = self.send(to, path, face, name, sig, body)?;
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(10) { let m = self.hear()?; if m.answers == n && m.kind != 4 { return (m.kind == 2).then_some(m.body) } }
            None
        }
        /// El sistema pregunta algo a la persona, como la contraseña del almacén.
        fn prompt(&mut self, path: &str) -> bool {
            if path == "/" || path.is_empty() { return true }
            let mut rule = Out::default();
            rule.text(&format!("type='signal',interface='org.freedesktop.Secret.Prompt',path='{path}'"));
            if self.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "AddMatch", "s", rule).is_none() { return false }
            let mut id = Out::default();
            id.text("");
            if self.send(WHO, path, "org.freedesktop.Secret.Prompt", "Prompt", "s", id).is_none() { return false }
            let _ = self.s.set_read_timeout(Some(Duration::from_secs(120)));
            let done = loop { match self.hear() { Some(m) if m.kind == 4 && m.path == path => break In(&m.body, 0).num() == Some(0), Some(m) if m.kind == 3 => break false, Some(_) => {} None => break false } };
            let _ = self.s.set_read_timeout(Some(Duration::from_secs(5)));
            done
        }
        fn unlock(&mut self, item: &str) -> bool {
            let mut b = Out::default();
            b.list(4, |b| { b.text(item); });
            let Some(r) = self.call(WHO, ROOT, SERVICE, "Unlock", "ao", b) else { return false };
            let mut r = In(&r, 0);
            let (_, Some(p)) = (r.paths(), r.text()) else { return false };
            self.prompt(&p)
        }
        fn session(&mut self) -> Option<String> {
            let mut b = Out::default();
            b.text("plain").sig("s").text("");
            let r = self.call(WHO, ROOT, SERVICE, "OpenSession", "sv", b)?;
            let mut r = In(&r, 0);
            r.sig()?; r.text()?; r.text()
        }
    }
    fn labels(b: &mut Out, name: &str) { b.list(8, |b| { for (k, v) in [("application", "toby-nav"), ("uso", name)] { b.pad(8).text(k).text(v); } }); }

    const NAME: &str = "sesion";
    const NONE: &str = "no hay almacén de claves en este sistema";
    pub fn read() -> Result<Option<Vec<u8>>, String> { read_as(NAME) }
    pub fn write(k: &[u8]) -> Result<(), String> { write_as(NAME, k) }
    pub(super) fn read_as(name: &str) -> Result<Option<Vec<u8>>, String> {
        let mut bus = Bus::new().ok_or(NONE)?;
        let mut q = Out::default();
        labels(&mut q, name);
        let r = bus.call(WHO, ROOT, SERVICE, "SearchItems", "a{ss}", q).ok_or(NONE)?;
        let mut r = In(&r, 0);
        let (free, shut) = (r.paths().unwrap_or_default(), r.paths().unwrap_or_default());
        let item = match (free.first(), shut.first()) { (Some(i), _) => i.clone(), (None, Some(i)) => { if !bus.unlock(i) { return Err("el almacén de claves sigue cerrado".into()) } i.clone() } _ => return Ok(None) };
        let session = bus.session().ok_or("el almacén no abre sesión")?;
        let mut b = Out::default();
        b.text(&session);
        let r = bus.call(WHO, &item, "org.freedesktop.Secret.Item", "GetSecret", "o", b).ok_or("el almacén no da la clave")?;
        let mut r = In(&r, 0);
        r.pad(8);
        let got = (|| { r.text()?; r.bytes()?; r.bytes() })();
        got.map(Some).ok_or("respuesta extraña del almacén".into())
    }
    pub(super) fn write_as(name: &str, k: &[u8]) -> Result<(), String> {
        let mut bus = Bus::new().ok_or(NONE)?;
        let mut a = Out::default();
        a.text("default");
        let r = bus.call(WHO, ROOT, SERVICE, "ReadAlias", "s", a).ok_or(NONE)?;
        let chest = In(&r, 0).text().filter(|p| p != "/").ok_or("el almacén de claves no tiene dónde guardar")?;
        if !bus.unlock(&chest) { return Err("el almacén de claves sigue cerrado".into()) }
        let session = bus.session().ok_or("el almacén no abre sesión")?;
        let mut b = Out::default();
        b.list(8, |b| {
            b.pad(8).text("org.freedesktop.Secret.Item.Label").sig("s").text("Toby nav: sesión");
            b.pad(8).text("org.freedesktop.Secret.Item.Attributes").sig("a{ss}");
            labels(b, name);
        });
        b.pad(8).text(&session).bytes(&[]).bytes(k).text("application/octet-stream").num(1);
        let r = bus.call(WHO, &chest, "org.freedesktop.Secret.Collection", "CreateItem", "a{sv}(oayays)b", b).ok_or("el almacén no guarda la clave")?;
        let mut r = In(&r, 0);
        let (_, Some(p)) = (r.text(), r.text()) else { return Err("respuesta extraña del almacén".into()) };
        if bus.prompt(&p) { Ok(()) } else { Err("no se ha dado permiso".into()) }
    }
    #[cfg(test)]
    pub(super) fn remove_as(name: &str) {
        let Some(mut bus) = Bus::new() else { return };
        let mut q = Out::default();
        labels(&mut q, name);
        let Some(r) = bus.call(WHO, ROOT, SERVICE, "SearchItems", "a{ss}", q) else { return };
        for i in In(&r, 0).paths().unwrap_or_default() { bus.call(WHO, &i, "org.freedesktop.Secret.Item", "Delete", "", Out::default()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hex(s: &str) -> Vec<u8> { let s: String = s.split_whitespace().collect(); (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect() }

    #[test]
    fn the_lock_gives_what_the_standard_says() {
        // RFC 8439, 2.5.2 y 2.8.2.
        let key: [u8; 32] = hex("85d6be7857556d337f4452fe42d506a80103808afb0db2fd4abff6af4149f51b").try_into().unwrap();
        assert_eq!(poly(&key, b"Cryptographic Forum Research Group").to_vec(), hex("a8061dc1305136c6c22b8baf0c0127a9"));
        let key: [u8; 32] = std::array::from_fn(|i| 0x80 + i as u8);
        let nonce: [u8; 12] = hex("070000004041424344454647").try_into().unwrap();
        let mut d = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.".to_vec();
        stream(&key, &nonce, &mut d);
        assert_eq!(d[..16], hex("d31a8d34648e60db7b86afbc53ef7ec2"));
        assert_eq!(seal(&key, &nonce, &hex("50515253c0c1c2c3c4c5c6c7"), &d).to_vec(), hex("1ae10b594f09e26a7e902ecbd0600691"));
        // Todo unos: los acarreos llegan hasta el final.
        let key: [u8; 32] = hex("0200000000000000000000000000000000000000000000000000000000000000").try_into().unwrap();
        assert_eq!(poly(&key, &[0xff; 16]).to_vec(), hex("03000000000000000000000000000000"));
    }
    #[test]
    fn what_is_kept_opens_only_with_its_key() {
        let kept: Kept = ("a.org\tFALSE\t/\tTRUE\t9999999999\tsid\tñ".into(), vec![("https://a.org".into(), vec![("k".into(), "v\n1".into())])]);
        let (key, nonce) = ([7; 32], [9; 12]);
        let file = close(&key, nonce, &pack(&kept));
        assert!(!file.windows(3).any(|w| w == b"sid"));
        assert_eq!(unpack(&open(&key, &file).unwrap()).unwrap(), kept);
        assert!(open(&[8; 32], &file).is_none());
        for i in [0, 20, 40, file.len() - 1] { let mut f = file.clone(); f[i] ^= 1; assert!(open(&key, &f).is_none(), "{i}"); }
        assert!(open(&key, &file[..20]).is_none() && unpack(&[255; 9]).is_none());
    }
    /// Usa el almacén de claves de verdad, con otro nombre: se pasa a mano.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn almacen_de_claves_del_sistema() {
        keys::remove_as("prueba");
        assert_eq!(keys::read_as("prueba"), Ok(None));
        keys::write_as("prueba", &[1, 2, 0, 255]).unwrap();
        assert_eq!(keys::read_as("prueba"), Ok(Some(vec![1, 2, 0, 255])));
        keys::remove_as("prueba");
        assert_eq!(keys::read_as("prueba"), Ok(None));
    }
}

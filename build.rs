//! En Linux la ventana usa Xlib. Casi todos los equipos traen `libX11.so.6`,
//! pero el nombre `libX11.so` que busca el enlazador solo lo pone el paquete
//! de desarrollo: si falta, se hace aquí un enlace a la que hay.
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Al compilar para otro sistema, sus bibliotecas no son las de aquí.
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    if var("CARGO_CFG_TARGET_OS") != "linux" || var("HOST") != var("TARGET") { return; }
    let arch = var("CARGO_CFG_TARGET_ARCH");
    let dirs = [format!("/usr/lib/{arch}-linux-gnu"), format!("/lib/{arch}-linux-gnu"), "/usr/lib64".into(), "/usr/lib".into(), "/lib64".into()];
    if dirs.iter().any(|d| Path::new(d).join("libX11.so").exists()) { return; }
    let Some(real) = dirs.iter().map(|d| Path::new(d).join("libX11.so.6")).find(|p| p.exists()) else {
        println!("cargo:warning=no encuentro libX11.so.6: instala libx11-6");
        return;
    };
    let out = PathBuf::from(var("OUT_DIR"));
    let link = out.join("libX11.so");
    let _ = std::fs::remove_file(&link);
    if std::fs::copy(&real, &link).is_ok() { println!("cargo:rustc-link-search=native={}", out.display()); }
}

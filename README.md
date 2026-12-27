# webview 1 port

Snapshot de la port de WebView de ASTEROID, copiado el 2026-12-26.

## Contenido

- `vm/web.rs` — renderer mínimo HTML/CSS.
- `vm/web17.rs` — capa Android 17 / `android.webkit`.
- `vm/android.rs` — integración de `WebView` en la VM.
- `vm/compat.rs` — compatibilidad de la capa web.
- `vm/native_stub.rs`, `vm/tls17_stub.rs` — stubs nativos/TLS.
- `vm/webkit.dex` — dex del motor web para la capa 17.
- `bridge/` — transporte y comunicación del motor web.
- `framework/webkit/` — capa Java de `android.webkit` para Android 17.
- `test/make_apk.py`, `test/webview-test.apk` — generador y APK de prueba.

## Origen

Los originales siguen en:

- `C:\Users\rdr-ryzen\asteroid\crates\vm\src\`
- `C:\Users\rdr-ryzen\asteroid\crates\bridge\`
- `C:\Users\rdr-ryzen\asteroid\tools\webview-test\`

Esta carpeta es una copia de referencia. No se movió nada para no romper el workspace, y los archivos copiados no compilan solos sin las dependencias y assets del crate `asteroid-vm`.
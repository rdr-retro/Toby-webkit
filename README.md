# ASTEROID WebView

El motor de texto en Rust se compila por separado de la VM Android. Requiere Rust estable y Cargo. Para HTTP y HTTPS, el ejecutable de prueba usa curl desde el PATH. El análisis de HTML, CSS y scripts se hace en Rust dentro del proyecto.

## Uso en Windows, macOS y Linux/Unix

Desde la carpeta del repositorio se pueden ejecutar las pruebas locales y consultar una página.

```sh
cargo test --locked --offline
cargo run --locked -- https://www.google.com/
cargo run --locked -- https://www.google.com/ "rust language"
```

El segundo argumento envía el primer formulario GET de texto del mismo host HTTPS. La consola muestra hasta 1200 caracteres del resultado. Para ejecutar las dos pruebas de Google con conexión a Internet se usa el siguiente comando.

```sh
cargo test --locked google_ -- --ignored --nocapture --test-threads=1
```

La prueba de portada verifica título, enlaces, codificación y campo de búsqueda. La prueba de resultados busca un enlace visible al proyecto Rust. Depende de la respuesta de Google y falla cuando el servidor devuelve la página que pide activar JavaScript.

## Alcance

- `vm/web.rs` construye un árbol HTML y produce texto con estilos, enlaces y formularios GET sencillos. Admite CSS interno y atributos de estilo. Quedan pendientes las hojas externas y la composición visual completa.
- `vm/js.rs` procesa scripts internos clásicos después de construir el árbol. Admite declaraciones simples, suma y concatenación, cambios de título y cambios de texto, clase y algunos estilos por ID. Omite programas fuera de este subconjunto. Faltan funciones, eventos, scripts externos y otras API del navegador.
- `test/engine.rs` adapta la entrada HTTP y la salida de texto a la consola. Los controles se representan como texto. La interacción con formularios desde la interfaz Android sigue pendiente.
- `vm/android.rs`, `vm/web17.rs`, `bridge/` y `framework/webkit/` corresponden a la integración Android. La VM completa requiere dependencias y recursos de ASTEROID que no forman parte de este proyecto Cargo.
- `test/engine.workflow.yml` contiene una plantilla de GitHub Actions para Windows, macOS y Ubuntu. Queda inactiva hasta que se publique en `.github/workflows/engine.yml` con permiso de escritura de workflows.

# Toby nav

**No copiamos, interpretamos.**

El motor Toby nav interpreta HTML, CSS y JavaScript en Rust. La interfaz de escritorio (`asteroid-desktop`) está escrita al 100 % en Rust y vive en el mismo proceso que el motor: dibuja por software con `tiny-skia` y `ab_glyph` usando fuentes TTF embebidas, y la ventana nativa (Win32, X11 o Cocoa) únicamente presenta píxeles `0xFFRRGGBB`. No hay Python, ni Tk, ni widgets nativos del sistema, ni Chromium/WebKit/V8. curl gestiona HTTP y HTTPS.

Para retomar el desarrollo desde otra sesión, utiliza el [prompt de continuación](CONTINUAR.md).

## Toby nav para Android y Asteroid

[Fuentes, recursos y compilación del APK](asteroid-apps/navegador/README.md).
Toby nav 1.3 para Android incluye el motor Toby nav en Rust para ARM y ARM64.

## Abrir el navegador de escritorio

Solo se necesitan Rust estable con Cargo y curl. No hace falta Python ni ningún paquete de Tk. Desde la raíz del repositorio:

```sh
cargo fetch --locked
cargo build --locked --offline
cargo run --locked --offline
cargo run --locked --offline -- https://rust-lang.org/
```

`cargo run` abre directamente la interfaz de escritorio (`asteroid-desktop` es el binario por defecto). La URL inicial se pasa como argumento; si no se indica, abre `https://www.google.com/`.

En Linux y macOS, `./run.sh` compila y abre la ventana. Acepta una dirección, `--prueba` para pasar las pruebas y `--foto archivo.png DIRECCIÓN` para guardar una captura sin ventana. En Linux basta con `libX11.so.6`; no hace falta el paquete de desarrollo.

En Windows con PowerShell (o PowerShell 7 en macOS/Linux) también hay un lanzador directo al binario Rust: `.\run.ps1`, `.\run.ps1 -Url https://rust-lang.org/` o `.\run.ps1 -Release`. Compila `asteroid-desktop` y abre la ventana sin Python ni otros scripts.

También se puede ejecutar el binario ya compilado:

- Windows: `target\debug\asteroid-desktop.exe https://www.google.com/`
- macOS, Linux o Unix: `./target/debug/asteroid-desktop https://www.google.com/`

### Qué dibuja y qué no (de momento)

- La ventana contiene la página renderizada y, flotando arriba a la izquierda, el mismo botón circular de menú de Toby nav para Android (`ic_menu`): círculo blanco de `54×54` en `(18, 12)`, borde de `1px`, sombra e icono de dos barras redondeadas. Como en Android, la página deja un margen superior de `80px` para que el botón no la tape. La píldora de direcciones permite escribir una URL o buscar con Ctrl+L y Enter.
- Al pulsar ese botón se abre el **menú lateral** de Android (animación deslizante de `260ms`, la página se desplaza a la derecha con esquinas redondeadas y un velo semitransparente; el propio botón viaja con ella). Contiene:
  - **Inicio** (con icono `ic_home`): abre la página local `about:inicio` (la misma `inicio.html` embebida de Android, servida sin red).
  - **Ajustes** (con icono `ic_settings`): abre una página interna local `about:ajustes` con información de la interfaz y atajos de escritorio.
  - **Nueva pestaña** (píldora azul `#1762df`) y el botón circular de puntos (`ic_tabs`), que muestra la lista **Pestañas (N)** con la pestaña activa en azul, selección con un clic y cierre con `×` (siempre queda al menos una pestaña, igual que en Android). Las pestañas viven en memoria en el mismo proceso.
- Se pulsa el botón otra vez, sobre el velo de la página o con `Esc` para cerrar el menú (el primer `Esc` con la lista de pestañas abierta vuelve al menú principal). Todo se dibuja por software con nuestras fuentes y vectores, sin widgets nativos.
- `input`, `button`, `select` y `textarea` se pintan **solo de forma estática** (caja, borde y valor, placeholder o etiqueta; las contraseñas se muestran con `•`). No se escribe ni se pulsan.
- `video` solo pinta un rectángulo negro con su póster. No hay reproductor ni controles de vídeo.
- Los enlaces `<a href>` se pulsan con el ratón y cambian el cursor a mano al pasar por encima. Las imágenes (PNG, JPEG, GIF y WebP estáticos, incluidas `data:`) se cargan de forma asíncrona tras la primera pintada.
- Al redimensionar la ventana se recalcula el layout de la página.

Atajos de teclado y ratón:

| Acción | Entrada |
| --- | --- |
| Desplazamiento vertical | Rueda del ratón, `↑` / `↓`, `Re Pág` / `Av Pág`, `Espacio` / `Mayús+Espacio`, `Inicio` / `Fin` |
| Abrir enlace | Clic sobre un enlace |
| Abrir / cerrar menú lateral | Clic en el botón circular de arriba a la izquierda, clic fuera del menú o `Esc` |
| Volver atrás | `Alt+←` o `Retroceso` |
| Recargar | `F5` o `Ctrl+R` |
| Salir | `Ctrl+Q` o cerrar la ventana |

El historial en memoria conserva hasta 15 páginas de la sesión. Las cookies duran lo que la sesión: van en una carpeta que solo puede leer tu usuario (en memoria, donde el sistema lo permite) y se borran al salir.

Es un prototipo para pruebas con páginas públicas. No tiene el aislamiento de un navegador de producción. Evita introducir credenciales o información privada.

## Pruebas y capturas sin ventana

```powershell
cargo test --locked --offline
cargo run --locked --offline --bin asteroid-desktop -- --self-test
cargo run --locked --offline -- --screenshot google.png --size 1280x800 --wait 6000 https://www.google.com/
```

- `cargo test --locked --offline` ejecuta las pruebas unitarias del motor (`test/engine.rs`) y de la interfaz (`desktop/`).
- `--self-test` verifica sin ventana ni red el layout, el pintado determinista, el ajuste de línea y el hit-test de enlaces, y termina con `--self-test OK`.
- `--screenshot salida.png` carga la página sin abrir ventana, espera hasta `--wait` milisegundos a las imágenes (por defecto 3500) y escribe un PNG del tamaño indicado por `--size WxH` (por defecto `1120x760`).

Para comprobar páginas por consola está el binario `asteroid-web` (`test/engine.rs`). Estas peticiones independientes no conservan cookies entre cargas y pueden producir respuestas diferentes.

```sh
cargo run --locked --offline --bin asteroid-web -- https://www.google.com/
cargo run --locked --offline --bin asteroid-web -- https://www.google.com/ "rust language"
cargo test --locked --offline google_ -- --ignored --nocapture --test-threads=1
```

## Componentes y límites

- `vm/css_grid.rs` lee las pistas de `display: grid`. `vm/web.rs` construye el árbol HTML, carga hojas de estilo internas y externas y genera una vista de texto y un árbol visual. Los módulos `vm/css_*.rs` resuelven selectores, colores, unidades y propiedades de caja. El soporte para CSS y SVG es parcial: faltan máscaras y degradados de verdad. Las consultas de medios se evalúan al cargar la página.
- `vm/ecma/` es el motor de JavaScript, escrito desde cero: lectura, compilador, máquina virtual, recolector de memoria, expresiones regulares, biblioteca del lenguaje, módulos (`import`, `export`, `importmap`) y las API de la página. Las clases de caracteres de `unicode.txt` salen de los datos públicos de Unicode. También los `iframe`, aislados por sitio, y los `Worker`.
- `desktop/main.rs` gestiona la ventana, el bucle de eventos, el historial en memoria, las pestañas en memoria, los workers de carga (descartando resultados antiguos), las imágenes asíncronas y la CLI (`--screenshot`, `--size`, `--wait`, `--self-test`).
- `desktop/view.rs` es la vista de una página, sin ventana, pestañas ni barra: recibe una medida, el ratón y las teclas, y pide en `out` lo que no puede hacer sola (ir a otra página, copiar, moverse por el historial). La usa el navegador y la usará el WebView de ASTEROID.
- `desktop/chrome.rs` dibuja por software el botón circular `ic_menu` y el menú lateral deslizante (geometría, colores y animación de `WebActivity.java`: filas `Inicio` y `Ajustes`, pie `Nueva pestaña` + `ic_tabs`, lista de pestañas y composición con esquinas `48px` y velo `0x16000000`), y define las páginas locales `about:inicio` y `about:ajustes` que sirve `desktop/net.rs` sin curl.
- `desktop/flow.rs` (con `flow_flex.rs` y `flow_table.rs`) coloca las cajas: bloques con márgenes que se juntan, texto en línea, flotantes, flex, rejilla, tablas y posicionadas. No depende de la ventana, para poder compartirlo con el WebView de ASTEROID. `desktop/layout.rs` prepara el árbol y lo recorre para pintar. `desktop/paint.rs` pinta fondos, bordes, cajas, sombras, trazos vectoriales redondeados, bloques (`blit`), SVG básico y texto sobre un `Pixmap` premultiplicado; `desktop/fonts.rs` rasteriza contornos de las fuentes TTF embebidas en `desktop/fonts/` mediante `ab_glyph` (sin rasterizador de fuentes del sistema), y `desktop/woff.rs` lee las fuentes WOFF2 de las páginas con ayuda de `brotli-decompressor` (BSD-3-Clause/MIT).
- `desktop/window.rs` abre la ventana nativa y traduce sus eventos a píxeles por FFI sin crates de ventana externos: Win32 (`StretchDIBits`) en Windows, X11 (`ZPixmap`) en Linux/FreeBSD y Cocoa (`objc_msgSend`, vista invertida) en macOS. `desktop/net.rs` encapsula curl para `load`, redirecciones (hasta 4), `<meta http-equiv="refresh">` de pocos segundos, cookies estilo Netscape (con `Max-Age`/`Expires` y `#HttpOnly_`), navegación JS y descarga de imágenes con límite de 10 por página, máximo 2000×2000 píxeles / 64 MiB y cookies solo de mismo origen en HTTPS para imágenes externas.
- `test/engine.rs` (binario `asteroid-web`) expone la consola y los modos `--paint-static` y `--paint`, que leen HTML desde stdin y emiten líneas separadas por tabuladores con cadenas en hexadecimal. Es la herramienta de diagnóstico del motor; la interfaz gráfica no la usa porque comparte el proceso con `vm/web.rs`.
- `vm/android.rs`, `vm/web17.rs`, `bridge/` y `framework/webkit/` corresponden a la integración Android. La ventana de escritorio llama directamente a `vm/web.rs` y no pasa por la VM Android.
- `test/engine.workflow.yml` es una plantilla inactiva de GitHub Actions. Ejecuta `cargo fetch --locked`, `cargo test --locked --offline`, la compilación, `--self-test` de `asteroid-desktop` y una prueba de consola de `asteroid-web` en Windows, macOS y Ubuntu. Las comprobaciones con `cargo check` para macOS Intel y Apple Silicon, Linux x86-64 y FreeBSD x86-64 validan el código Rust. La ejecución gráfica nativa se ha probado en Windows y en Linux.

# ASTEROID WebView

**No copiamos, interpretamos.**

ASTEROID interpreta HTML, CSS y un subconjunto de JavaScript en Rust. La interfaz de escritorio usa Tk para dibujar los elementos indicados por el motor. curl gestiona HTTP y HTTPS.

Para retomar el desarrollo desde otra sesión, utiliza el [prompt de continuación](CONTINUAR.md).

## Toby nav para Android y Asteroid

[Fuentes, recursos y compilación del APK](asteroid-apps/navegador/README.md).
Toby nav 1.2 para Android incluye el motor ASTEROID en Rust para ARM y ARM64.

## Abrir el navegador de escritorio

Se necesitan Rust estable con Cargo, curl y Python 3.9 o posterior con Tk 8.6. En Linux o Unix la instalación de Python puede requerir el paquete de Tk por separado. Ejecuta estos comandos desde el repositorio.

En Windows con PowerShell o en otros sistemas con PowerShell 7 se puede usar el lanzador, que compila el motor antes de abrir la ventana.

```powershell
.\navegador.ps1
.\navegador.ps1 -Url https://rust-lang.org/
```

En macOS, Linux o Unix también se puede arrancar sin PowerShell.

```sh
cargo build --offline --locked --target-dir target
python3 -B navegador.py
```

Escribe una dirección o una consulta en la barra superior. Ctrl+L o Cmd+L selecciona la dirección. El historial conserva hasta 15 páginas en memoria. Las cookies se guardan en una carpeta temporal durante la sesión y se eliminan al cerrar normalmente la ventana.

Es un prototipo para pruebas con páginas públicas. No tiene el aislamiento de un navegador de producción. Evita introducir credenciales o información privada.

## Pruebas

```powershell
cargo test --locked --offline
.\navegador.ps1 -Prueba
.\navegador.ps1 -PruebaGoogle
```

La primera orden prueba el motor. La segunda utiliza una ventana oculta, datos locales y formularios GET y POST simulados. La tercera abre Google, escribe «rust language» y envía la consulta. Si aparece el consentimiento, el usuario decide en la ventana. Solo se identifica un resultado verificado cuando se detecta un enlace visible al proyecto Rust. En otros sistemas, tras compilar, los modos equivalentes son `python3 -B navegador.py --test` y `python3 -B navegador.py --google`.

La prueba de Windows mostró la portada de Google con el logotipo, el icono SVG, los enlaces y el formulario. La consulta en una sesión nueva llegó al consentimiento, cuya decisión se reserva al usuario. En tres respuestas de búsqueda guardadas localmente se completaron los cinco scripts internos sin resultados visibles. El contador indica cuántos scripts internos clásicos terminaron sin errores no capturados. Los programas pueden capturar errores o esperar funciones que el motor todavía no implementa.

La consola permite comprobar páginas sin la interfaz gráfica. Estas peticiones independientes no conservan cookies entre cargas y pueden producir respuestas diferentes.

```sh
cargo run --locked -- https://www.google.com/
cargo run --locked -- https://www.google.com/ "rust language"
cargo test --locked google_ -- --ignored --nocapture --test-threads=1
```

## Componentes y límites

- `vm/web.rs` construye el árbol HTML, carga hojas de estilo internas y externas y genera una vista de texto y un árbol visual. Los módulos `vm/css_*.rs` resuelven selectores, colores, unidades y propiedades de caja. El soporte para CSS y SVG es parcial. Las consultas de medios se evalúan al cargar la página.
- `vm/js.rs`, `vm/js_syntax.rs` y `vm/js_runtime.rs` implementan el intérprete, objetos, funciones, temporizadores, algunos eventos y mutaciones del DOM. Faltan partes de ECMAScript, de las API del navegador y la carga de scripts externos. Se procesan hasta 32 scripts internos de 128 KiB cada uno con un máximo conjunto de 512 KiB.
- `test/engine.rs` expone la consola y los modos `--paint-static` y `--paint`. `desktop_layout.py` mide las fuentes nativas y dispone bloques, texto, tablas, filas flexibles, enlaces, imágenes y formularios. Al cambiar el ancho recalcula posiciones y conserva la entrada del usuario. Aún faltan la disposición completa de flex y tablas, grid y el posicionamiento avanzado.
- `navegador.py` limita los envíos POST al mismo origen HTTPS. Las imágenes de otros orígenes se solicitan por HTTPS sin las cookies de la sesión. Tk muestra PNG. Si está instalado Pillow, el navegador también admite JPEG, GIF y WebP estáticos y mejora el reescalado.
- `vm/android.rs`, `vm/web17.rs`, `bridge/` y `framework/webkit/` corresponden a la integración Android. La ventana de escritorio es independiente de la VM Android, que requiere recursos adicionales.
- `test/engine.workflow.yml` es una plantilla inactiva de GitHub Actions. Las comprobaciones con cargo check para macOS Intel y Apple Silicon, Linux x86-64 y FreeBSD x86-64 validan el código Rust. La ejecución gráfica nativa en esos sistemas sigue pendiente.

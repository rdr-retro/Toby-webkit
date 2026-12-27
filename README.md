# ASTEROID WebView

**No copiamos, interpretamos.**

ASTEROID interpreta HTML, CSS y un subconjunto de JavaScript en Rust. La interfaz de escritorio usa Tk para dibujar los elementos indicados por el motor. curl gestiona HTTP y HTTPS.

## Abrir el navegador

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

En la prueba de Windows la portada mostró el logotipo, la caja y los botones. Tras el consentimiento, la respuesta de búsqueda pidió JavaScript y no contenía resultados visibles. El contador de la barra inferior indica cuántos scripts internos clásicos ha procesado el intérprete sobre el total detectado. No garantiza que funcionen todas las API de la página.

La consola permite comprobar páginas sin la interfaz gráfica. Estas peticiones independientes no conservan cookies entre cargas y pueden producir respuestas diferentes.

```sh
cargo run --locked -- https://www.google.com/
cargo run --locked -- https://www.google.com/ "rust language"
cargo test --locked google_ -- --ignored --nocapture --test-threads=1
```

## Componentes y límites

- `vm/web.rs` construye el árbol HTML y aplica estilos internos y en línea. Genera texto, enlaces, alineación básica, imágenes y controles. Faltan las hojas externas y el modelo completo de cajas CSS.
- `vm/js.rs` admite expresiones aritméticas, objetos, propiedades de window, funciones sencillas con retorno, algunos manejadores DOMContentLoaded y cambios de texto, clase y estilo por ID. No implementa ECMAScript completo, el bucle de eventos ni la carga de scripts externos. Procesa hasta 32 scripts internos de 128 KiB cada uno con un máximo conjunto de 512 KiB.
- `test/engine.rs` contiene la consola y el modo de salida gráfica `--paint`. La interfaz en `navegador.py` consume estas instrucciones, admite imágenes PNG del mismo origen y limita los envíos POST al mismo origen HTTPS.
- `vm/android.rs`, `vm/web17.rs`, `bridge/` y `framework/webkit/` corresponden a la integración Android. La ventana de escritorio es independiente de la VM Android, que requiere recursos adicionales.
- `test/engine.workflow.yml` es una plantilla inactiva de GitHub Actions. Las comprobaciones con cargo check para macOS Intel y Apple Silicon, Linux x86-64 y FreeBSD x86-64 validan el código Rust. La ejecución gráfica nativa en esos sistemas sigue pendiente.

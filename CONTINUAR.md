# Prompt para continuar ASTEROID WebView

Copia desde la siguiente línea hasta el final en la otra IA.

---

Continúa el desarrollo del motor de navegador propio de ASTEROID en Rust. Contéstame en español. Trabaja sobre el proyecto existente y cambia el código. Quiero que puedas demostrar los cambios con pruebas.

La carpeta exacta es `C:\Users\rdr-ryzen\asteroid\webview 1 port`. Es un repositorio Git independiente dentro de otra carpeta. La rama es `main` y el remoto es https://github.com/rdr-retro/asteroid-webkit. Publica cada cambio lógico verificado en ese repositorio. Antes de empezar, abre PowerShell y ejecuta estos comandos.

```powershell
Set-Location -LiteralPath 'C:\Users\rdr-ryzen\asteroid\webview 1 port'
git rev-parse --show-toplevel
git status -sb
git remote -v
git log -6 --oneline
Get-Content -LiteralPath README.md
```

Si hay cambios sin confirmar, revisa `git diff` y conserva el trabajo ajeno. Comprueba que estás en la carpeta y el remoto correctos. No hagas reset, push forzado ni git add indiscriminado.

## Objetivo que debes mantener

Estoy portando Android a Rust. Necesito mi propio WebView porque el de Android no me funciona en Windows. También debe funcionar en macOS, Linux y Unix. Nuestro lema es «No copiamos, interpretamos». Implementa reglas generales de HTML, CSS, SVG, JavaScript y DOM. Mantén el intérprete propio. Evita incrustar Chromium, WebKit, V8, Node u otro navegador. No diseñes una copia de Google, no añadas excepciones por dominio al motor ni inventes resultados. Dibuja lo que envía la página y lo que su JavaScript modifica.

La meta inmediata es abrir https://www.google.com/ con ASTEROID, escribir «rust language» en el campo real de la página, enviar el formulario y mostrar enlaces de resultados reales sobre Rust. Debo poder pulsar uno y navegar. La portada debe verse bien con la ventana ancha y estrecha. Si Google pide consentimiento, deja que yo elija en la ventana. No pulses aceptar ni rechazar, no fabriques cookies, no intentes saltar las comprobaciones del sitio. Puedes seguir depurando con pruebas locales mientras tanto.

## Dónde está cada cosa

- `navegador.ps1` compila en Windows y arranca la aplicación. `navegador.py` administra la ventana Tk, el historial, curl, las cookies temporales, los formularios y las imágenes.
- `vm/web.rs` analiza HTML y crea el DOM, aplica CSS y construye `Page`, `Visual`, `GetForm` y los fragmentos de texto para la VM. `vm/css_selectors.rs`, `vm/css_values.rs` y `vm/css_box.rs` resuelven selectores, valores y propiedades. `vm/svg.rs` interpreta los trazados.
- `test/engine.rs` es el binario de Cargo. Con `--paint-static` y `--paint` lee HTML desde stdin y emite líneas por tabuladores. Las cadenas están codificadas en hexadecimal. El segundo modo ejecuta JavaScript. Si cambias el protocolo, cambia también `Page` en `navegador.py` y `Node` o `Tree` en `desktop_layout.py`.
- `desktop_layout.py` mide las fuentes y dispone cajas, filas, flex, texto, imágenes y controles. `toolbar.py` dibuja la barra. El diseño de escritorio usa Tk. La integración con Android en `vm/android.rs` es distinta y necesita recursos adicionales.
- `vm/js.rs` recoge scripts internos clásicos. `vm/js_syntax.rs` analiza sintaxis. `vm/js_runtime.rs` evalúa programas, aplica cambios DOM y gestiona eventos y temporizadores. `vm/js_pattern.rs` trata expresiones regulares. `vm/js_session.rs` gestiona cookies en la consola Rust.

## Cómo probar

Desde la carpeta exacta indicada arriba ejecuta estos comandos. La última orden abre una ventana y se queda activa hasta que se cierre. Haz esa prueba por separado.

```powershell
$env:CARGO_INCREMENTAL = '0'
cargo test --locked --offline
.\navegador.ps1 -Prueba
.\navegador.ps1
```

Para probar el envío automático de «rust language» usa `.\navegador.ps1 -PruebaGoogle`. La decisión de consentimiento sigue siendo mía. Si PowerShell bloquea el script, compila con `cargo build --offline --locked --target-dir target` y arranca `python -B navegador.py --google`. En macOS y Linux usa `python3 -B navegador.py` tras compilar. Necesitas curl, Rust, Python 3.9 o posterior y Tk.

Para comprobar el intérprete con respuestas auténticas ya guardadas localmente, compila primero el binario y ejecuta esto en PowerShell. Los archivos de `target` son temporales y pueden faltar en otro equipo. No subas a GitHub contenido de terceros, HTML capturado, cookies, tokens, datos privados ni registros con direcciones completas de sesión.

```powershell
cargo build --locked --offline --target-dir target
@'
from pathlib import Path
from navegador import HOME, Page, search_state
for name in ("own-home", "search-test", "fresh", "latest"):
    path = Path("target") / (name + ".html")
    if not path.exists():
        print(name, "sin muestra local")
        continue
    url = HOME if name == "own-home" else HOME + "search?q=rust+language"
    p = Page(path.read_bytes(), "200", url, "text/html; charset=ISO-8859-1")
    print(name, p.scripts, p.script_log, len(p.links), bool(p.navigation), search_state(p))
'@ | python -B -
```

Comprueba las plataformas instaladas con `rustup target list --installed`. Este bucle comprueba compilación de Rust. La interfaz se debe probar por separado en cada sistema disponible.

```powershell
foreach ($platform in @('x86_64-unknown-linux-gnu','aarch64-apple-darwin','x86_64-apple-darwin','x86_64-unknown-freebsd')) {
    cargo check --locked --offline --all-targets --target $platform
    if ($LASTEXITCODE) { break }
}
```

## Punto de partida y orden de trabajo

Última comprobación con el motor de `594945d` en Windows. Pasaron 61 pruebas de Rust, se omitieron dos de red y pasó `.\navegador.ps1 -Prueba`. También pasó `cargo check` en los cuatro destinos anteriores. Solo se ejecutó la interfaz nativa en Windows.

| Prueba | Resultado que debes intentar reproducir |
| --- | --- |
| Portada en vivo y `target/own-home.html` | HTTP 200 en vivo, 13 enlaces y 7/10 scripts. Fallan los números 2, 7 y 8 con `value is not callable`. Empieza por el 2. |
| Envío real desde el campo de búsqueda | Redirección a la pantalla de consentimiento, con 3 botones y 1 selector de idioma. La elección queda pendiente. |
| `search-test.html`, `fresh.html` y `latest.html` dentro de `target` | Cada una procesa 5/5 scripts con cero enlaces y sin navegación solicitada. Aún no se ven resultados. |

El motor ya incluye `querySelector`, `querySelectorAll`, colecciones DOM, eventos de carga, temporizadores y una versión parcial de `JSON.parse`. Para localizar el fallo de la portada busca el texto `value is not callable` en `vm/js_runtime.rs` y revisa cómo se resuelve el receptor y la propiedad antes de invocar la función. Para comparar la búsqueda antes y después de JS, repite el ejemplo de Python con `scripts=False` como último argumento de `Page`. En la muestra `latest` el enlace de redirección de `noscript` desaparece al activar JavaScript. No lo cuentes como resultado.

1. Repite las pruebas para obtener tu línea base. En Windows ya se vio la portada auténtica con logotipo, cabecera, menú SVG, campo centrado, botones con sus etiquetas y pie. Se probó a 1120 y 640 px. Google entregó a ASTEROID una variante clásica con tablas. Respeta las medidas y el CSS que realmente llegan. Distingue la barra de ASTEROID del contenido web.
2. En la última prueba de sesión la consulta llegó a `consent.google.com`. Los controles de aceptar y rechazar se veían. No se tomó ninguna decisión. Las muestras locales de la respuesta de búsqueda completaban 5/5 scripts y seguían sin resultados verificados. El número de scripts de la portada es distinto. El contador solo indica que no escapó un error del programa. Los scripts pueden capturar fallos internamente.
3. Trabaja en un fallo reproducible por vez. Empieza por el primer error de la portada en `p.script_log`. Identifica la operación o API que falta. Si necesitas diagnóstico añade una traza local opcional que muestre índice de script, tipo de operación y nombre de API, sin valores de sesión ni código ajeno. Escribe una prueba mínima original que falle, implementa la operación de forma general y comprueba que la prueba pasa. Vuelve a ejecutar todas las muestras. No subas límites del intérprete indiscriminadamente ni silencies errores.
4. Si hay 5/5 y no hay enlaces, examina el DOM visible después de JS, las excepciones capturadas, las tareas pendientes, las mutaciones y la navegación solicitada. Comprueba qué API necesita realmente la página. Investiga el soporte de promesas y microtareas si aparece en la traza. Separa un fallo del intérprete de una respuesta del servidor que aún no contiene resultados. No declares éxito por recibir HTTP 200.
5. Comprueba la página real con `-PruebaGoogle`. Solo cuenta como éxito si hay un resultado visible de Rust, su destino es auténtico y puedes abrirlo desde ASTEROID. Si el servicio devuelve una pantalla intermedia, indica cuál. Verifica también foco, escritura, redimensionado, enlaces y desplazamiento. Si falta una característica visual, añade una prueba pequeña independiente de Google y corrige la regla general.
6. Después de cada mejora ejecuta las pruebas, `git diff --check` y `git status -sb`. Añade solo los archivos de esa mejora con `git add --` seguido de sus rutas. Haz un commit descriptivo en español y `git push origin main`. Verifica que `git rev-parse HEAD` coincide con el SHA de `git ls-remote origin refs/heads/main`. Si falla el push, conserva el commit y explica el motivo.
7. Al terminar informa de los cambios, commits subidos, pruebas ejecutadas, estado real de la búsqueda y siguiente fallo concreto. No prometas compatibilidad del 100 % sin demostrarla.

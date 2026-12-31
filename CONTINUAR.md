# Para continuar Toby nav

Motor de navegador propio en Rust: HTML, CSS, SVG, JavaScript y DOM. Lema: «No copiamos, interpretamos».

## Objetivo

Sustituir el WebView de Android en ASTEROID por este motor. Antes tiene que mostrar bien páginas reales, a lo ancho de un móvil y de un escritorio.

## Normas

- Todo escrito desde cero a partir del comportamiento público de la web. No se mira ni se copia código de Chromium, WebKit, Gecko ni otros motores.
- No se añaden bibliotecas, fuentes ni iconos sin revisar antes su licencia.
- Reglas generales: nada de excepciones por dominio ni resultados inventados.
- Las pantallas de consentimiento las decide la persona, nunca el programa.
- No se sube contenido de terceros: ni páginas capturadas, ni cookies, ni registros con direcciones de sesión.
- Cada mejora lleva su prueba y su commit en español. Nada de `push` forzado.

## Cómo se trabaja

    ./run.sh                       # abre el navegador
    ./run.sh --prueba              # todas las pruebas
    ./run.sh --foto a.png URL      # captura sin ventana

Páginas para comparar antes y después, a 1000 y a 412 de ancho (Google no, ver `agent.md`): Wikipedia, Hacker News, rust-lang.org, un repositorio de GitHub, la búsqueda HTML de DuckDuckGo, BBC Mundo y example.com.


## Qué falta, por orden

1. Máscaras, degradados de verdad (hoy, la media de sus colores), `<use>` en SVG y fuentes WOFF antiguas.
2. `z-index` negativo y transiciones.
3. Tiempo de carga de GitHub: unos 6 s son cálculo nuestro.
4. Comprobar a mano el captcha de Google y vídeos y formularios incrustados.
5. Llevar `desktop/flow.rs` y la pintura a ASTEROID y servir con ellos `android.webkit.WebView`.

## Formularios

`vm/forms.rs` reúne los controles y prepara la petición (GET, POST y multipart); `desktop/fields.rs` lleva lo escrito, el cursor y las listas. Se prueba sin ventana con `--escribe TEXTO` (solo con `--features pruebas`), que escribe en el primer campo y pulsa Intro. `TOBY_REGISTRO=1` enseña qué scripts fallan y `TOBY_REGISTRO=cajas`, además, las cajas colocadas.

Google: el formulario se envía bien y su script se ejecuta entero, pero responde con su página de «tráfico inusual» (captcha). No se disfraza el navegador para esquivarla. DuckDuckGo y Wikipedia sí dan resultados.

## JavaScript

Está en `vm/ecma/`, escrito desde cero: `lex` y `parse` leen, `compile` traduce, `vm` ejecuta, `lib.rs` y `core.js` son la biblioteca del lenguaje. `dom.rs` guarda el árbol y `dom.js` las clases que ven los scripts; `page.rs` lo une todo (scripts, temporizadores, red, marcos) y `loader.rs` trae los módulos. Las comprobaciones están en `vm/ecma/pruebas/`: una por línea, con lo que manda el estándar.

    target/debug/asteroid-web --guion < pagina.html    # ejecuta y enseña título, texto y registro
    TOBY_REGISTRO=1 ./target/debug/asteroid-desktop …  # fallos, red y sucesos de la página

Lo que hizo un script antes de fallar se queda hecho, como en cualquier navegador.

Pendiente: un módulo no ve las funciones de otro que lo pide a él hasta que ese se ejecuta.

### `eval`

Lo que declara un `eval` con `var` o `function` se queda en la función que lo llama (`Kind::Grows` y `home` en `compile.rs`): un objeto que se mira como el de un `with`. Solo lo llevan las funciones que lo usan. Falta: cuerpo y parámetros con ámbitos separados. Ladybird contó en enero de 2025 que Google les daba «este navegador no es seguro» porque su script no acababa, por un fallo con `eval`. En Toby ese script ya acababa, y con `eval` arreglado Google sigue respondiendo que el navegador puede no ser seguro (31 de diciembre de 2026, con el nombre compatible): 23 de 23 scripts, ningún fallo y todas las peticiones con 200. Lo decide su servidor. Con «Presentarse solo como TobyNav» da una página más sencilla y contestó que no había JavaScript: Toby preparaba el formulario antes de avisar a la página y enviaba el campo oculto sin lo que su script acababa de poner. Arreglado (`After::Send`): ya no lo dice, pero rechaza igual como navegador no seguro, con los dos nombres. No insistir ni disfrazarlo. Con `eval`, `arguments`, `SVGAnimatedString` (cortaba un script de su página) y la versión 159, la página carga sin ningún fallo nuestro y rechaza igual. A veces, no siempre, uno de sus programas falla al leer una casilla de algo que no existe: no se sabe si es cosa nuestra. Para eso está «Otro navegador» en el menú (`outside` en `main.rs`): abre la página de ahora en el navegador del sistema. En Android no sale todavía.

### Pruebas oficiales

`test/oficiales/` pasa test262 (licencia BSD, no se sube: se descarga en `/dev/shm/t262`). 31 de diciembre de 2026: 68.836 de 78.502 (87,7 %); un tercio de los fallos son errores de sintaxis que Toby no avisa. Siempre con tope de memoria: sin él, una sola prueba se comió 4 GB y cerró la sesión.

Con `TORTURA=20` se limpia la memoria cada veinte objetos, para ver si se tira algo en uso: 31.600 pruebas, ninguna cambia.

    cd test/oficiales && CARGO_TARGET_DIR=/dev/shm/toby-oficiales cargo build --release
    systemd-run --user --scope -p MemoryMax=4G -p MemorySwapMax=0 python3 mide.py eval-code

## Páginas vivas

`web::open_live` abre la página en su hilo y devuelve una `OpenPage`: se le mandan sucesos (`live::Act`) y responde con la página cambiada (`live::Update`), con si deja hacer lo de siempre (seguir el enlace, enviar) y con lo que pide ella (`live::Wish`: foco, desplazarse, copiar). La ventana le cuenta dónde ha quedado cada elemento, el desplazamiento y el paso del ratón. Lo de otros sitios solo se lee con su permiso (CORS). Al salir de la página su hilo se para.

Con `--features pruebas`, `--pulsa TEXTO` (repetible) pulsa lo que tenga ese texto usando la ventana sin abrirla, y `--banco` mide los milisegundos por imagen. GitHub necesita `--wait 6000` para acabar de llenarse.

## Marcos y trabajadores

Cada `<iframe>` es otro mundo de JavaScript (`World` en `page.rs`) dentro del hilo de la página, con su origen, sus cookies y su tamaño. `web::put_frames` lo dibuja con sus propios estilos y mete el resultado en la caja del `<iframe>`, así que el ratón, los campos y las imágenes van solos. Un suceso va al mundo del elemento donde ocurre.

- Del mismo sitio se ven enteros. De otro sitio solo queda una ventana (`H.far`) que admite mensajes y cambiar de dirección. Lo que pasa entre mundos se copia en `pass.rs`: nunca debe llegar un objeto del otro lado.
- Se respetan `X-Frame-Options`, `frame-ancestors`, `sandbox` y no meter HTTP en HTTPS.
- Un `Worker` es un mundo sin documento que habla por un puerto. Comparte hilo con la página: si calcula mucho, la frena. No hay `SharedWorker` ni módulos en trabajadores.

Es aislamiento entre mundos de un mismo motor, no entre procesos.

## Lienzo y medidas

`vm/ecma/canvas.rs` dibuja `<canvas>` en dos dimensiones con tiny-skia, y `canvas.js` son sus clases, que se cargan al nombrarlas. Lo dibujado viaja al pintor con un nombre (`lienzo:número:versión`). Quien aloja el motor pone las letras, las imágenes y la colocación: `android::letters`, `photo` y `place`. Falta: WebGL, degradado cónico y filtros.

Cuando un script pregunta dónde está algo, `lay_out` coloca su documento en ese momento, si ha cambiado. Hay un tope de 1,5 s por suceso.

## Velocidad

Speedometer 3.1 es la medida. El 30 de diciembre de 2026 pasó de no acabar a completarse; en un i5-1135G7, de 0,90 a unos 3,5–3,8 (Chrome y Safari andan por 20–40). Lo que más ayudó:

- Tabla de `id` al día y selectores leídos una vez.
- `compute_style` recuerda estilos; `render_node` reutiliza las cajas de lo que no cambia (`Piece`); `Dom::export` comparte las copias. La prueba `what_is_kept_draws_the_same_as_starting_over` lo compara con empezar de cero: si se toca algo de esto, tiene que seguir fallando al romperlo a propósito.
- Las sombras con el mismo texto comparten sus reglas (`Part`).
- `desktop/heap.rs`, reparto de memoria propio.
- `sweep` libera marcos cerrados y nodos sueltos; solo entre sucesos.

Lo siguiente: el intérprete (más de la mitad del tiempo) y colocar solo lo que cambia.

## Comparar con otro navegador

Para Google se descarga la página una sola vez, se guarda fuera del repositorio con sus hojas y sin sus scripts, y se abre en local en Firefox (`--headless --screenshot`) y en Toby. Así salió lo del 30 de diciembre: `height: 100%` de la ventana, `rows` de los textos, `currentColor`, sombras con `rgba()`, giros y escalas, `letter-spacing`, grosores de las fuentes variables y direcciones entre comillas con dibujos dentro. Falta comprobar los scripts de Google con esa página: eso lo prueba Raúl.

Con Speedometer se comparan todas sus páginas, también en uso (tareas añadidas, gráficas pintadas). Dos cuidados: `--screenshot` a secas no usa la página viva y las medidas dan 0, así que hay que añadir `--viva`; y Firefox hace la foto al terminar la carga, así que hay que retrasarla con una imagen lenta. De ahí salieron el `&nbsp;` entre botones, los altos en % dentro de una rejilla, `transform-origin` en píxeles, el texto dentro de los SVG, `<details>`, los controles desactivados y la flecha de las listas.

Lo que cambia la persona en un campo (`put` en `dom.js`) usa la propiedad de serie y no la que haya puesto un script encima: React vigila sus campos así, y si no, no se entera de que se ha escrito o marcado algo.

Webs reales (Wikipedia, BBC, GitHub, MDN, El País, Rust, Debian, Hacker News, Python): se abren en Firefox y en Toby con la misma medida y se ponen lado a lado. De ahí salió lo que más se notaba: `css_paint.rs` (fondos en capas, degradados, máscaras, esquinas y bordes por lado), reglas anidadas, `@layer`, `@property`, `@supports`, `:has`, `:hover` y `:focus` (ver `moods` en `dom.rs`), `<base href>`, `line-height` sin unidad y altos mínimos en cajas flexibles. `@container` mira aún la ventana y no la caja.

Lo invisible (`visibility: hidden`, `opacity: 0`) ocupa su sitio y se mide; solo `display: none` no tiene caja. GitHub mide así sus pestañas antes de enseñarlas.

## Dentro de ASTEROID

`embed/` hace de Toby una pieza de Rust (`toby-nav`, función `embed`): el mismo código, con `desktop/phone.rs` de ventana. ASTEROID la toma de este repositorio por su commit (`crates/vm/Cargo.toml`) y sus puertas están allí, en `crates/vm/src/toby.rs`. Al subir algo aquí que deba llegar a ASTEROID, hay que cambiar allí el `rev`. Ya no hay que llevar copias de `vm/`.

El teclado de la pantalla solo sale si la persona ha tocado (`tapped`), y al salir se enseña el campo donde se escribe (`reveal_focus`).

## Que un sitio se fíe

Lo que pide Google a un navegador (guía de 2020): JavaScript, no ir incrustado en otra app, no automatizar, decir quién es y no tocar la conexión. Por eso pulsar y escribir desde la línea de órdenes solo existe con `--features pruebas`, y `navigator.webdriver` dice la verdad cuando no hay nadie delante. Falta: CSP entera, llaves de acceso (hace falta una llave de seguridad de verdad; no se anuncian sin poder cumplirlas), y ver qué echa en falta su página de acceso. Eso lo apunta `TOBY_ACCESO=1` como `[falta]`, `[atrapado]` y `[fallo]`, sin nada de lo que se escribe. Si rechazan a Toby, no se disfraza: se les escribe.

31 de diciembre de 2026, primer intento de Raúl: el campo no recibía el clic (en una caja flexible, `z-index` vale aunque no haya posición: `Geometry.lifted`). Con eso se pulsa «Siguiente», su script acaba y responde «No se ha podido iniciar sesión». Su página comprueba si el navegador es el que dice (`window.chrome`, `userAgentData`, `Navigator.gpu`, `BluetoothRemoteGATTService`, `StorageBucket`…) y si lo maneja un programa. Que diga Chrome sin serlo puede ser la causa, pero no está demostrado. No se fingen esas piezas. Las que sí tiene sentido hacer de verdad: `PublicKeyCredential`, `CompressionStream`, `cookieStore`, `Permissions`, `Animation`, `SVGUseElement`.

## Piezas que se cargan aparte

`nuevas.js` y `basedatos.js` solo se leen si una página las nombra. La primera: avisos de transiciones y animaciones (Toby enseña el final, pero cuenta el tiempo), `Element.animate`, `CompressionStream` (`pack.rs`), `Permissions` y `cookieStore`. La segunda: IndexedDB, con sus filas en `BASES` (`page.rs`), aparte por sitio, hasta 64 MB y cifradas con la sesión hasta 8 MB. `<use>` se resuelve en `reused` (`web.rs`); falta traerlo de otro fichero. Siguen sin estar: `WebAssembly`, `WebGL`, *service workers*, audio.

## Con qué nombre se presenta

`UA_DESKTOP` y `UA_MOBILE` (`vm/web.rs`): la cadena de Chrome por compatibilidad y `TobyNav/2.0` al final. Lo decidió Raúl. La versión de Chrome hay que ponerla al día (159 el 31 de diciembre de 2026): estuvo un año en la 143, y Google cuenta las versiones viejas entre los motivos para no dejar entrar. Falta comprobar a mano que Google y los inicios de sesión siguen igual.

`popover` (`dom.js`, `Geometry.top`): va en la capa de encima, como los diálogos, y se coloca desde la página. Los `<link>` que añade un script avisan con `load` o `error` (`Task::Link`): sin eso GitHub se quedaba a medias.

## Elegir texto

`pick.rs`. Un sitio del texto es cuántas letras hay antes en la página, sin contar espacios: así lo elegido aguanta que cambien los renglones. En Linux el portapapeles lo lleva la propia ventana (X11), sin `xclip`. Su prueba necesita pantalla: `cargo test -- --ignored copied`.

## Iniciar sesión

- **Ventanas de otros sitios** («Continuar con…»): `window.open` abre una pestaña y la original sigue viva (`TabState.kept`). Hablan con `Word` y `Act::Window`: solo copias, con el sitio de origen puesto por el navegador y comprobando a quién van. Solo se abre una por cada cosa que hace la persona. `opener` y las ventanas se ven desde JavaScript con `remote` (`dom.js`).
- **Preguntas** (`confirm`, `prompt`, `alert`): `dialog.rs`. Los scripts esperan; dicen siempre qué sitio pregunta.
- **`crypto.subtle`** (`crypt.rs` y `cripto.js`): Facebook e Instagram cifran la contraseña en la página. Se comprueba con claves hechas por otra biblioteca (`pruebas/claves.js`). Faltan generar claves RSA y la curva P-521.
- Cada petición dice de dónde sale (`Sec-Fetch-*`): sin eso Facebook contesta con un error.
- **Estado a 30 de diciembre** (sin escribir nada en ellos): se ve el formulario en GitHub, Steam, Microsoft, Spotify, LinkedIn, Netflix y Facebook (tras su aviso de cookies). Instagram enseña su aviso. No salen: Discord (pide WebAssembly), Dropbox (decodifica mal unos datos suyos) y Apple. GitLab y Wikipedia piden verificar que no se es un robot, y Reddit bloquea la conexión: eso no se esquiva.
- **Para mirar un inicio de sesión de verdad**: `TOBY_ACCESO=1 ./run.sh`. No apunta lo que se escribe. `TOBY_REGISTRO` sí, contraseñas incluidas: nunca al iniciar sesión.
- **No abrir en pruebas automáticas páginas que incrustan a Google** (LinkedIn, Netflix, Spotify con reCAPTCHA…): también es llamar a Google.
- **Recordar la sesión**: `vault.rs`. Se borra todo desde Ajustes.
- Pruebas: `cargo test -- --ignored acceso --test-threads=1` (un sitio y un proveedor de verdad en este equipo) y `--ignored almacen` (almacén de claves real).
- `SameSite` (`Asker` y `LIMITS` en `net.rs`): quién pide decide qué cookies van. Dentro de un marco cuenta el marco y no la página de fuera: falta eso. HTTPS obligatorio, con `--hsts` de `curl`.
- Falta: llaves de acceso (passkeys), y que la contraseña se pueda guardar.

## Redirecciones de los scripts

En `fetch` y XHR, `curl` no sigue los saltos: los da `guard_with` (`vm/ecma/net.rs`), que mira en cada uno el permiso (CORS), las cookies, el cifrado y qué claves se quitan. Los marcos sí los sigue `curl`. Falta: `redirect: 'error'` y `'manual'`.

## Avisos

`desktop/notice.rs` hace la página que se ve cuando un sitio no se puede abrir.

La app para teléfonos (`asteroid-apps/navegador`) es el navegador de escritorio entero: `desktop/phone.rs` hace de ventana. El lienzo tiene escala (`paint::scale`): quien pinta usa medidas de la página y dentro de `Canvas` solo hay píxeles de la pantalla (`sized!`). Probada en un Xperia 5 III con Android 13 (Raúl ha hecho una búsqueda en Google desde él). Falta: ampliar con dos dedos, sucesos `touch*` para las páginas, SVG de fondo con más detalle y probar en 32 bits.

## Captcha de Google

Se prueba en `https://www.google.com/recaptcha/api2/demo`, no con búsquedas (bloquean la conexión). La casilla se ve y arrancan sus dos marcos y su `Worker`. La cuadrícula de imágenes se ha probado con una copia local de su estructura. `TOBY_REGISTRO=faltas` apunta lo que una página busca y aquí no existe. El ratón se cuenta como ocurre (pulsar, mover, soltar), nunca inventado. El 30 de diciembre de 2026 Raúl lo completó a mano en el escritorio y pudo buscar en Google. La casilla y las imágenes las resuelve la persona, nunca el programa. En el teléfono falta comprobarlo: en la página de aviso el hueco del captcha salía vacío.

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

Páginas para comparar antes y después, a 1000 y a 412 de ancho: Google, Wikipedia, Hacker News, rust-lang.org, un repositorio de GitHub, la búsqueda HTML de DuckDuckGo, BBC Mundo y example.com.

Los archivos `vm/web.rs`, `vm/ecma/`, `vm/js.rs`, `vm/css_*.rs` y `vm/svg.rs` están también en `asteroid-rust/crates/vm/src`. Lo que cambie aquí hay que llevarlo allí.

## Qué falta, por orden

1. `::before` y `::after`, máscaras, degradados e imágenes SVG: iconos y logotipos.
2. Orden de pintado con `z-index` y cajas fijas al desplazar.
3. Tiempo de carga de GitHub y BBC.
4. `iframe` como página aparte (cada uno con sus scripts, `postMessage` y scripts añadidos sobre la marcha): sin eso no se ve el captcha de Google ni muchos vídeos y formularios incrustados.
5. Llevar `desktop/flow.rs` y la pintura a ASTEROID y servir con ellos `android.webkit.WebView`.

## Formularios

`vm/forms.rs` reúne los controles y prepara la petición (GET, POST y multipart); `desktop/fields.rs` lleva lo escrito, el cursor y las listas. Se prueba sin ventana con `--escribe TEXTO`, que escribe en el primer campo y pulsa Intro. `TOBY_REGISTRO=1` enseña qué scripts fallan y `TOBY_REGISTRO=cajas`, además, las cajas colocadas.

Google: el formulario se envía bien y su script se ejecuta entero, pero responde con su página de «tráfico inusual» (captcha). No se disfraza el navegador para esquivarla. DuckDuckGo y Wikipedia sí dan resultados.

## JavaScript

Está en `vm/ecma/`, escrito desde cero: `lex` y `parse` leen, `compile` traduce, `vm` ejecuta, `lib.rs` y `core.js` son la biblioteca del lenguaje. `dom.rs` guarda el árbol y `dom.js` las clases que ven los scripts; `page.rs` lo une todo (scripts, temporizadores, red, marcos) y `loader.rs` trae los módulos. Las comprobaciones están en `vm/ecma/pruebas/`: una por línea, con lo que manda el estándar.

    target/debug/asteroid-web --guion < pagina.html    # ejecuta y enseña título, texto y registro
    TOBY_REGISTRO=1 ./target/debug/asteroid-desktop …  # fallos, red y sucesos de la página

Lo que hizo un script antes de fallar se queda hecho, como en cualquier navegador.

El motor de antes (`vm/js_runtime.rs`, `js_syntax.rs`, `js_pattern.rs`, `js_live.rs`, `js_prelude.js` y el empaquetador de módulos de `vm/web.rs`) ya no se usa: solo falta borrarlo. De `vm/js.rs` valen las pruebas.

Pendiente: un módulo no ve las funciones de otro que lo pide a él hasta que ese se ejecuta; «atrás» tras `history.pushState` sale de la página en vez de volver un paso; `getComputedStyle` da valores por defecto, no los de las hojas de estilo.

## Páginas vivas

`web::open_live` abre la página en su hilo y devuelve una `OpenPage`: se le mandan sucesos (`live::Act`) y responde con la página cambiada (`live::Update`), con si deja hacer lo de siempre (seguir el enlace, enviar) y con lo que pide ella (`live::Wish`: foco, desplazarse, copiar). La ventana le cuenta dónde ha quedado cada elemento, el desplazamiento y el paso del ratón. Lo de otros sitios solo se lee con su permiso (CORS). Al salir de la página su hilo se para.

`--pulsa TEXTO` (repetible) pulsa lo que tenga ese texto usando la ventana sin abrirla, y `--banco` mide los milisegundos por imagen. GitHub necesita `--wait 6000` para acabar de llenarse.

## Captcha de Google

Se prueba en `https://www.google.com/recaptcha/api2/demo`, no con búsquedas (bloquean la conexión). El núcleo de JavaScript ya está; falta `iframe` de otro sitio como página viva aparte: `page.rs` ya aparta los mensajes que van a esos marcos (`Wish::Message` y `Wish::Port`) y sabe recibirlos (`Act::Message` y `Act::Port`), pero la ventana aún no los abre.

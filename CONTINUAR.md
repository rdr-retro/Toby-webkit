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

Los archivos `vm/web.rs`, `vm/js*.rs`, `vm/css_*.rs` y `vm/svg.rs` están también en `asteroid-rust/crates/vm/src`. Lo que cambie aquí hay que llevarlo allí.

## Qué falta, por orden

1. `::before` y `::after`, máscaras, degradados e imágenes SVG: iconos y logotipos.
2. Orden de pintado con `z-index` y cajas fijas al desplazar.
3. Tiempo de carga: el JavaScript de GitHub y BBC se lleva casi todo.
4. Escribir en los campos y enviar formularios dentro de la página.
5. Llevar `desktop/flow.rs` y la pintura a ASTEROID y servir con ellos `android.webkit.WebView`.

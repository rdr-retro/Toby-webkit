# Objetivo de Toby

Escrito el 30 de diciembre de 2026. Las normas y el estado técnico del motor están en [CONTINUAR.md](CONTINUAR.md).

## Qué se quiere

Dos productos a la vez, para personas con **Windows, macOS y Linux**:

1. **Un navegador propio**: Toby nav.
2. **Un WebView propio**: el que usan las apps de Android dentro de ASTEROID, en lugar del de Google.

El uso principal del WebView es **iniciar sesión en Google para Play Store y los servicios de Google Play**.

**Por qué:** el WebView de Google se distribuye para Android, con bibliotecas nativas de Android. No sirve en Windows, así que hace falta uno que funcione igual en los tres sistemas.

## Cómo encajan

Una sola pieza con dos usos: motor (`vm/`) y vista (`desktop/view.rs`, con `flow*.rs`, `layout.rs`, `paint.rs`, `fonts.rs`, `woff.rs`, `fields.rs`, `edit.rs` y `keys.rs`). De fuera solo necesita cinco cosas de red: `Ask`, `ImageLoaded`, `fetch_images_async`, `fetch_font` y `percent_decode`. El navegador le pone ventana y pestañas; el WebView la pone dentro de una vista de Android. No se mantienen dos pintores.

## Lo que ha decidido Raúl

- En ASTEROID no queda más navegador que Toby. Chrome, el WebView de Xperia, Browser2 y el Browser de 2.2 se borraron el 30 de diciembre de 2026.
- El motor de JavaScript viejo se borró; solo queda `vm/ecma/`.

## Comprobado el 30 de diciembre de 2026

Con Toby de escritorio en Linux y sin escribir ninguna cuenta, las tres cargan sin fallos de script y con sus letras, iconos y fondo:

- `accounts.google.com/ServiceLogin`: «Siguiente» con el campo vacío avisa del error.
- `accounts.google.com/EmbeddedSetup`, el acceso desde Android.
- `play.google.com/store/apps`: además se navega entre secciones sin recargar.

En ASTEROID, con el motor nuevo en una copia de prueba: la app Toby nav y un WebView de Android 2 cargan páginas con JavaScript moderno, pero la página es una foto y no responde a los toques.

**Sin comprobar:** entrar con una cuenta de verdad, y Windows y macOS con el motor nuevo.

## Riesgos que hay que tener presentes

- **Google puede rechazar el acceso** desde navegadores que no reconoce («Es posible que este navegador o esta app no sean seguros»). Hoy Toby se presenta con la identificación de Chrome. Está por decidir si se identifica como Toby.
- **Abrir la página de acceso no es tener servicios de Google Play.** Hace falta además un componente que guarde la cuenta y dé permisos a las apps. Los de Google son privados y no se pueden repartir con ASTEROID; microG es una alternativa libre que habría que estudiar, con su licencia.
- **Play Integrity y la certificación del dispositivo no se falsifican** (norma de ASTEROID). Las apps que las exigen, como muchas de bancos, no funcionarán.
- Entrar en Play desde un cliente no oficial puede ir contra sus condiciones y acabar en un bloqueo de la cuenta. Las pruebas las hace Raúl, mejor con una cuenta secundaria.
- **Los marcos no están aislados por procesos **. Mientras Toby está abierto, las cookies viven en una carpeta que solo lee su usuario. Las que tienen fecha y `localStorage` se guardan cifrados al cerrar, con la clave en el almacén del sistema; sin él, no se guardan.
- Las contraseñas las escribe la persona. Nunca van en código, pruebas, registros ni commits. `TOBY_REGISTRO` anota lo que se escribe: no usarlo al iniciar sesión.

## Pasos, por orden

1. ~~Arreglar los fallos de script de las páginas de Google.~~ Hecho.
2. ~~Fuentes web, imágenes SVG, `::before` y `::after`.~~ Hecho. También `getComputedStyle`.
   Hechos además «atrás» dentro de una página, la descarga por tandas y la carpeta privada de la sesión.
3. ~~Sacar la vista a una pieza común.~~ Hecho: `desktop/view.rs`. Falta usarla en `android.webkit.WebView`, con toques, teclado y desplazamiento.
4. Completar lo que usan las apps al iniciar sesión: `CookieManager`, `addJavascriptInterface`, `evaluateJavascript`, `shouldOverrideUrlLoading` y ventanas nuevas.
5. ~~Recordar la sesión entre arranques, cifrada con el almacén de claves de Windows, macOS y Linux.~~ Hecho: `desktop/vault.rs`. Probado en Linux; en Windows y macOS solo se ha comprobado que compila.
   Captcha: Raúl lo completa y Google contesta que hay «más tráfico de lo habitual en la red». Eso lo decide Google por la conexión y por cómo ve el navegador. Comprobado en local que el justificante se envía y que el permiso que devuelve se guarda y se usa.
   **No hacer pruebas automáticas contra Google** (buscador, acceso, Play ni captcha): suman tráfico a la red de Raúl y empeoran justo esto. Usar páginas locales; las de verdad las prueba él.
6. Raúl prueba a entrar con una cuenta secundaria, primero en el navegador y después en el WebView.
7. Estudiar microG y decidir cómo se llega a Play Store.
8. Probar en Windows y macOS de verdad.

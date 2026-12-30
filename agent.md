# Objetivo de Toby

Escrito el 30 de diciembre de 2026. Las normas y el estado técnico del motor están en [CONTINUAR.md](CONTINUAR.md).

## Qué se quiere

Dos productos a la vez, para personas con **Windows, macOS y Linux**:

1. **Un navegador propio**: Toby nav.
2. **Un WebView propio**: el que usan las apps de Android dentro de ASTEROID, en lugar del de Google.

El uso principal del WebView es **iniciar sesión en Google para Play Store y los servicios de Google Play**.

**Por qué:** el WebView de Google se distribuye para Android, con bibliotecas nativas de Android. No sirve en Windows, así que hace falta uno que funcione igual en los tres sistemas.

## Cómo encajan

Una sola pieza con dos usos: motor (`vm/`), colocación y pintura (`desktop/flow*.rs`, `layout.rs`, `paint.rs`), página viva y entrada de ratón y teclado. El navegador le pone ventana y pestañas; el WebView la pone dentro de una vista de Android. No se mantienen dos pintores.

## Lo que ha decidido Raúl

- En ASTEROID no queda más navegador que Toby. Chrome, el WebView de Xperia, Browser2 y el Browser de 2.2 se borraron el 30 de diciembre de 2026.
- El motor de JavaScript viejo se borró; solo queda `vm/ecma/`.

## Comprobado el 30 de diciembre de 2026

Con Toby de escritorio en Linux y sin escribir ninguna cuenta:

| Página | Resultado |
|---|---|
| `accounts.google.com/ServiceLogin` | Se ve bien, 23 de 23 scripts. «Siguiente» con el campo vacío avisa del error. Hay un fallo de script: `Error: int32` |
| `accounts.google.com/EmbeddedSetup` (acceso desde Android) | Abre y responde, pero un fondo gris tapa parte. Fallo: `Cannot read properties of undefined (reading 'Symbol(mb)')` |
| `play.google.com/store/apps` | Se ve, 26 de 26 scripts. Los iconos salen como texto y faltan imágenes. Fallo: `undefined is not a function` |

En ASTEROID, con el motor nuevo en una copia de prueba: la app Toby nav y un WebView de Android 2 cargan páginas con JavaScript moderno, pero la página es una foto y no responde a los toques.

**Sin comprobar:** entrar con una cuenta de verdad, y Windows y macOS con el motor nuevo.

## Riesgos que hay que tener presentes

- **Google puede rechazar el acceso** desde navegadores que no reconoce («Es posible que este navegador o esta app no sean seguros»). Hoy Toby se presenta con la identificación de Chrome. Está por decidir si se identifica como Toby.
- **Abrir la página de acceso no es tener servicios de Google Play.** Hace falta además un componente que guarde la cuenta y dé permisos a las apps. Los de Google son privados y no se pueden repartir con ASTEROID; microG es una alternativa libre que habría que estudiar, con su licencia.
- **Play Integrity y la certificación del dispositivo no se falsifican** (norma de ASTEROID). Las apps que las exigen, como muchas de bancos, no funcionarán.
- Entrar en Play desde un cliente no oficial puede ir contra sus condiciones y acabar en un bloqueo de la cuenta. Las pruebas las hace Raúl, mejor con una cuenta secundaria.
- **Los marcos no están aislados por procesos y las cookies del escritorio están en un archivo temporal sin cifrar.** Hay que resolver el guardado seguro antes de recomendar a nadie que meta su cuenta.
- Las contraseñas las escribe la persona. Nunca van en código, pruebas, registros ni commits. `TOBY_REGISTRO` anota lo que se escribe: no usarlo al iniciar sesión.

## Pasos, por orden

1. Arreglar los fallos de script de las tres páginas de la tabla.
2. Fuentes web (iconos) y las imágenes y el fondo que faltan.
3. Sacar la vista a una pieza común y usarla en `android.webkit.WebView`, con toques, teclado y desplazamiento.
4. Completar lo que usan las apps al iniciar sesión: `CookieManager`, `addJavascriptInterface`, `evaluateJavascript`, `shouldOverrideUrlLoading` y ventanas nuevas.
5. Guardar cookies y sesión de forma segura en los tres sistemas.
6. Raúl prueba a entrar con una cuenta secundaria, primero en el navegador y después en el WebView.
7. Estudiar microG y decidir cómo se llega a Play Store.
8. Probar en Windows y macOS de verdad.

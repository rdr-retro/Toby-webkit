# Toby nav

El navegador de escritorio, entero, en un teléfono Android.
El paquete sigue siendo `es.raul.asteroid.navegador`. Requiere Android 11
(API 30) o posterior y declara la API 37 como destino.

El mismo APK sirve para ARM de 32 bits (`armeabi-v7a`) y ARM de 64 bits
(`arm64-v8a`). El motor ASTEROID está incluido en ambas arquitecturas.
No se utiliza el WebView del sistema ni se delega la navegación en otra app.

## Compilar

Instala un JDK 17 o posterior, Rust estable, el SDK de Android con Build
Tools, una plataforma reciente y el NDK (probado con r27d). Añade los
dos destinos de Rust y configura `ANDROID_NDK_HOME` si el NDK está fuera
del SDK.

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi
```

En Windows, ejecuta desde la raíz del repositorio

```powershell
.\asteroid-apps\navegador\build.ps1
```

Puedes indicar la ruta del SDK con `-Sdk` y la del NDK con `-Ndk`. En Linux con Bash, zip y el SDK
configurado en `ANDROID_SDK_ROOT`, ejecuta

```bash
bash asteroid-apps/navegador/build.sh
```

El resultado es `target/toby-nav/Toby nav.apk`. Los scripts usan la clave
de depuración local en `~/.android/debug.keystore` y la crean si falta.
Para actualizar una instalación Android existente se necesita la misma
firma. No publiques tu almacén de claves.

Con `ABIS=arm64-v8a` delante se compila solo para teléfonos de 64 bits, que
tarda la mitad. Para instalarlo por cable: `adb install -r "Toby nav.apk"`.

## Componentes

- `native/Cargo.toml` hace `libtoby.so` con el mismo código que la versión
  de escritorio (`desktop/main.rs`): páginas vivas, formularios, pestañas,
  inicio de sesión y pintor.
- `desktop/phone.rs` es la «ventana» de Android: la superficie donde se
  pinta, los dedos, el teclado y el portapapeles.
- `ScreenView.java` convierte los dedos en ratón y el teclado en teclas.
  Dejar pulsado y arrastrar elige texto y lo copia al soltar.
- `WebActivity.java` pone la pantalla y atiende los enlaces de otras apps.
- `Keys.java` guarda la clave de la sesión, cerrada con el almacén de claves
  del teléfono (AndroidKeyStore).
- La red la lleva el `curl` que trae Android.
- `inicio.html` es la página de inicio, también en el escritorio.
- `toby.ico` es el icono para Windows.

## Límites

El motor es experimental. No hay vídeo, WebAssembly ni ampliación con dos
dedos, y no hay aislamiento por sitio. El teclado no aprende lo que se
escribe.

Código de ASTEROID, copyright 2026 Raúl Díaz Gutiérrez y colaboradores.
Licencia [GPL-3.0-only](LICENSE).

## En Asteroid

ASTEROID usa su propia copia de la app anterior, en su repositorio, con el
motor servido por la VM.

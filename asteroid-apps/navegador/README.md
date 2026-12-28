# Toby nav

Aplicación Android con barra de direcciones, búsqueda, historial y recarga.
El paquete sigue siendo `es.raul.asteroid.navegador`. Requiere Android 11
(API 30) o posterior y declara la API 37 como destino.

El mismo APK sirve para ARM de 32 bits (`armeabi-v7a`) y ARM de 64 bits
(`arm64-v8a`). El código de la app se compila a DEX sin bibliotecas nativas.
En Android se necesita un proveedor de WebView habilitado en el dispositivo.

## Compilar

Instala un JDK 17 o posterior y el SDK de Android con Build Tools y una
plataforma reciente. En Windows, ejecuta desde la raíz del repositorio

```powershell
.\asteroid-apps\navegador\build.ps1
```

Puedes indicar la ruta del SDK con `-Sdk`. En Linux con Bash, zip y el SDK
configurado en `ANDROID_SDK_ROOT`, ejecuta

```bash
bash asteroid-apps/navegador/build.sh
```

El resultado es `target/toby-nav/Toby nav.apk`. Los scripts usan la clave
de depuración local en `~/.android/debug.keystore` y la crean si falta.
Para actualizar una instalación Android existente se necesita la misma
firma. No publiques tu almacén de claves.

## Componentes

- `src/` contiene la actividad Java. `AndroidManifest.xml` registra el
  lanzador y los enlaces HTTP y HTTPS.
- `res/` incluye textos, tema, el PNG original y el icono adaptativo.
- `inicio.html` y `toby.ico` son recursos del anfitrión Asteroid para
  Windows. El anfitrión integra la portada al compilar la máquina virtual
  y usa el ICO en la ventana y el acceso directo.
- El APK usa `android.webkit.WebView`. En Asteroid para Windows lo
  proporciona la máquina virtual con el motor Rust integrado. En un
  dispositivo Android se utiliza el WebView del sistema y la página
  inicial de la actividad es DuckDuckGo.

Código de ASTEROID, copyright 2026 Raúl Díaz Gutiérrez y colaboradores.
Licencia [GPL-3.0-only](LICENSE).

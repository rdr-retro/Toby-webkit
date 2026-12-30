#!/usr/bin/env bash
# Compila el navegador: aapt2 + javac + d8 + zipalign + apksigner.
# Uso: asteroid-apps/navegador/build.sh [salida.apk]
# Sin argumentos deja el APK en target/toby-nav.
# ABIS="arm64-v8a" compila solo para esos procesadores.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
SDK=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Android/Sdk}}
BT=$(ls -d "$SDK"/build-tools/* | sort -V | tail -1)
JAR=$(ls -d "$SDK"/platforms/android-*/android.jar | sort -V | tail -1)
if [[ -z ${JAVA_HOME:-} ]]; then
    for d in "$HOME/Applications/android-studio/jbr" /opt/android-studio/jbr /usr/lib/jvm/*; do
        if [[ -x $d/bin/javac ]]; then JAVA_HOME=$d; break; fi
    done
fi
export JAVA_HOME PATH="${JAVA_HOME:?hace falta un JDK}/bin:$PATH"
OUT=$(realpath -m "${1:-../../target/toby-nav/Toby nav.apk}")
W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
mkdir -p "$W"/{gen,cls,dex} "$(dirname "$OUT")"
NDK=${ANDROID_NDK_HOME:-$(ls -d "$SDK"/ndk/* | sort -V | tail -1)}
CLANG="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/clang"
ABIS=${ABIS:-arm64-v8a armeabi-v7a}
for pair in arm64-v8a:aarch64-linux-android armeabi-v7a:armv7-linux-androideabi; do
    abi=${pair%:*}
    [[ " $ABIS " == *" $abi "* ]] || continue
    arch=${pair#*:}
    target=${arch/armv7-/armv7a-}
    CARGO_ENCODED_RUSTFLAGS=$(printf '%s\037' -C "linker=$CLANG" -C linker-flavor=gcc -C "link-arg=--target=${target}30" -C)
    export CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS}link-arg=-Wl,-z,max-page-size=16384"
    cargo build --locked --release --manifest-path native/Cargo.toml --target-dir "${TOBY_OBRA:-../../target/toby-native}" --target "$arch"
    mkdir -p "$W/lib/$abi"
    cp "${TOBY_OBRA:-../../target/toby-native}/$arch/release/libtoby.so" "$W/lib/$abi/"
done
"$BT/aapt2" compile --no-crunch --dir res -o "$W/res.zip"
"$BT/aapt2" link -o "$W/app.apk" -I "$JAR" --manifest AndroidManifest.xml --java "$W/gen" "$W/res.zip"
find src "$W/gen" -name '*.java' -print0 | xargs -0 javac -encoding UTF-8 -nowarn -Xlint:-options -source 17 -target 17 \
    -classpath "$JAR" -d "$W/cls"
"$BT/d8" --release --min-api 30 --lib "$JAR" --output "$W/dex" $(find "$W/cls" -name '*.class')
(cd "$W" && zip -q "$W/app.apk" lib/*/libtoby.so)
(cd "$W/dex" && zip -q -0 "$W/app.apk" classes.dex)
"$BT/zipalign" -f -p 4 "$W/app.apk" "$W/lista.apk"
KEY=${DEBUG_KEYSTORE:-$HOME/.android/debug.keystore}
if [[ ! -f $KEY ]]; then
    mkdir -p "$(dirname "$KEY")"
    keytool -genkeypair -keystore "$KEY" -storepass android -keypass android -alias androiddebugkey \
        -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug"
fi
"$BT/apksigner" sign --ks "$KEY" --ks-pass pass:android --key-pass pass:android --out "$OUT" "$W/lista.apk"
rm -f "$OUT.idsig"
echo "$OUT ($(stat -c %s "$OUT") bytes)"

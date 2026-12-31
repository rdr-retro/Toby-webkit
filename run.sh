#!/usr/bin/env bash
# Compila y abre Toby nav en Linux o macOS.
#   ./run.sh                     abre la portada
#   ./run.sh --google            abre la cuenta de Google en la ventana de Toby
#   ./run.sh https://rust-lang.org/
#   ./run.sh --prueba            pasa todas las pruebas
#   ./run.sh --foto pagina.png https://example.com/   guarda una captura sin abrir ventana
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || { echo "Falta Rust: instálalo desde https://rustup.rs"; exit 1; }
command -v curl >/dev/null || { echo "Falta curl: Toby nav lo usa para descargar las páginas"; exit 1; }
# Sin datos de depuración ni compilación incremental: ocupa mucho menos disco.
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
if [ "${1:-}" = --prueba ]; then
    cargo test --locked
    exit
fi
cargo build --locked --release --bin asteroid-desktop
BIN="${CARGO_TARGET_DIR:-target}/release/asteroid-desktop"
if [ "${1:-}" = --foto ]; then
    [ $# -ge 3 ] || { echo "Uso: ./run.sh --foto archivo.png DIRECCIÓN"; exit 2; }
    exec "$BIN" --screenshot "$2" --size 1200x800 --wait 5000 "$3"
fi
exec "$BIN" "$@"

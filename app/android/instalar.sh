#!/usr/bin/env bash
# Compila Phunes para Android y lo instala por adb en el teléfono o emulador conectado, desde el repo:
# 1. La app de Rust (release) con cargo-ndk, como biblioteca (libphunes_app.so), para el ABI del aparato
#    conectado: arm64-v8a (los teléfonos y el emulador de una Mac con Apple Silicon) o x86_64 (el emulador de
#    una PC). PHUNES_ABIS="arm64-v8a x86_64" elige otros.
# 2. La APK con Gradle (release, sin depurar), firmada con la clave de debug de esta máquina
#    (~/.android/debug.keystore; Gradle la crea si falta). Queda en app/android/build/outputs/apk/release.
# 3. adb install -r (con un solo aparato conectado; si hay más, ANDROID_SERIAL dice cuál).
# `instalar.sh --solo-apk`: compila la APK y no instala nada (sin aparato: arm64-v8a).
set -euo pipefail

ANDROID_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RAIZ="$(cd "$ANDROID_DIR/../.." && pwd)"
PAQUETE="io.github.hexshire.phunes"
API_MINIMA=26

falla() {
    echo "error: $*" >&2
    exit 1
}

SOLO_APK=0
case "${1:-}" in
"") ;;
--solo-apk) SOLO_APK=1 ;;
-h | --help)
    sed -n '2,10p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
*) falla "unknown argument: $1 (try --help)" ;;
esac

VERSION="$(sed -n 's/^pub const VERSION_APP: &str = "\(.*\)";$/\1/p' "$RAIZ/cliente/src/motor.rs")"
[ -n "$VERSION" ] || falla "cannot read VERSION_APP from cliente/src/motor.rs"

# ───────────── las herramientas ─────────────

command -v cargo >/dev/null || falla "cargo not found: install Rust from https://rustup.rs, then open a new terminal"
cargo ndk --version >/dev/null 2>&1 || falla "cargo-ndk not found: cargo install cargo-ndk"
command -v gradle >/dev/null || falla "gradle not found: install Gradle 9 (macOS: brew install gradle; or https://gradle.org/install)"

if [ -z "${ANDROID_HOME:-}" ]; then
    if [ -n "${ANDROID_SDK_ROOT:-}" ]; then
        ANDROID_HOME="$ANDROID_SDK_ROOT"
    elif [ "$(uname -s)" = Darwin ]; then
        ANDROID_HOME="$HOME/Library/Android/sdk"
    else
        ANDROID_HOME="$HOME/Android/Sdk"
    fi
fi
[ -d "$ANDROID_HOME/platforms" ] || falla "no Android SDK in $ANDROID_HOME: install it (see the README, Android) or set ANDROID_HOME"
export ANDROID_HOME

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    # El NDK más nuevo que haya en el SDK.
    ANDROID_NDK_HOME="$(find "$ANDROID_HOME/ndk" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | sort -V | tail -1)"
fi
[ -n "$ANDROID_NDK_HOME" ] && [ -d "$ANDROID_NDK_HOME" ] || falla "no Android NDK: sdkmanager \"ndk;28.2.13676358\" (or set ANDROID_NDK_HOME)"
export ANDROID_NDK_HOME

ADB="$ANDROID_HOME/platform-tools/adb"
[ -x "$ADB" ] || ADB="$(command -v adb || true)"

# ───────────── el aparato ─────────────

if [ "$SOLO_APK" = 0 ]; then
    [ -n "$ADB" ] || falla "adb not found: sdkmanager platform-tools"
    if [ -z "${ANDROID_SERIAL:-}" ]; then
        aparatos="$("$ADB" devices | awk 'NR > 1 && $2 == "device" { print $1 }')"
        case "$(printf '%s\n' "$aparatos" | grep -c .)" in
        0) falla "no phone or emulator: connect one with USB debugging on, or start an emulator (or use --solo-apk)" ;;
        1) ANDROID_SERIAL="$aparatos" ;;
        *) falla "more than one phone or emulator: set ANDROID_SERIAL to one of: $(echo $aparatos)" ;;
        esac
    fi
    export ANDROID_SERIAL
fi

if [ -z "${PHUNES_ABIS:-}" ]; then
    PHUNES_ABIS=arm64-v8a
    if [ "$SOLO_APK" = 0 ]; then
        abi="$("$ADB" shell getprop ro.product.cpu.abi | tr -d '\r')"
        case "$abi" in
        arm64-v8a | x86_64) PHUNES_ABIS="$abi" ;;
        *) falla "this phone is $abi: Phunes builds for arm64-v8a and x86_64" ;;
        esac
    fi
fi

# ───────────── la app de Rust ─────────────

DESTINO="${CARGO_TARGET_DIR:-target}"
case "$DESTINO" in /*) ;; *) DESTINO="$RAIZ/$DESTINO" ;; esac
LIBS="$ANDROID_DIR/build/rust/jniLibs"
rm -rf "$LIBS"
for abi in $PHUNES_ABIS; do
    case "$abi" in
    arm64-v8a) triple=aarch64-linux-android ;;
    x86_64) triple=x86_64-linux-android ;;
    *) falla "unknown ABI $abi (arm64-v8a or x86_64)" ;;
    esac
    rustup target list --installed 2>/dev/null | grep -qx "$triple" || falla "missing Rust target: rustup target add $triple"
    echo "Building Phunes $VERSION for $abi (release)..."
    # Como biblioteca (cdylib) solo acá: la app de escritorio sigue siendo un binario.
    (cd "$RAIZ" && cargo ndk -t "$abi" -P "$API_MINIMA" rustc -p phunes-app --lib --release --crate-type cdylib)
    mkdir -p "$LIBS/$abi"
    cp "$DESTINO/$triple/release/libphunes_app.so" "$LIBS/$abi/"
done

# ───────────── la APK ─────────────

echo "Packaging the APK (Gradle)..."
(cd "$ANDROID_DIR" && gradle --console=plain --quiet assembleRelease)
APK="$ANDROID_DIR/build/outputs/apk/release/phunes-release.apk"
[ -f "$APK" ] || falla "the build did not leave $APK"

if [ "$SOLO_APK" = 1 ]; then
    echo "Done: $APK (Phunes $VERSION, $PHUNES_ABIS). Install it with: adb install -r \"$APK\""
    exit 0
fi

echo "Installing on $ANDROID_SERIAL..."
if ! salida="$("$ADB" install -r "$APK" 2>&1)"; then
    echo "$salida" >&2
    case "$salida" in
    *INSTALL_FAILED_UPDATE_INCOMPATIBLE*)
        falla "the Phunes on that phone was signed with another key. Uninstalling it deletes its data: export a backup first (settings), then: adb uninstall $PAQUETE" ;;
    *) falla "adb install failed" ;;
    esac
fi
echo "Done: Phunes $VERSION is installed. Open it from the phone's app list."

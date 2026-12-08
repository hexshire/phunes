#!/usr/bin/env bash
# Compila Phunes para Android y lo instala por adb en el teléfono o emulador conectado, desde el repo:
# 1. La app de Rust (release) con cargo-ndk, como biblioteca (libphunes_app.so), para el ABI del aparato
#    conectado: arm64-v8a (los teléfonos y el emulador de una Mac con Apple Silicon) o x86_64 (el emulador de
#    una PC). PHUNES_ABIS="arm64-v8a x86_64" elige otros.
# 2. La APK con Gradle (release, sin depurar), firmada con tu clave (ver abajo) o, si no tenés, con la de
#    debug de esta máquina (~/.android/debug.keystore; Gradle la crea si falta). Queda en
#    app/android/build/outputs/apk/release, también como phunes-<versión>.apk.
# 3. adb install -r (con un solo aparato conectado; si hay más, ANDROID_SERIAL dice cuál).
# `--solo-apk`: compila la APK y no instala nada (sin aparato: arm64-v8a).
# `--crear-clave`: antes, crea tu clave (una vez): para pasarle la APK a otros. Va en
#   ~/.config/phunes-android/firma.p12 (o PHUNES_CLAVE), con una contraseña que se pide cada vez (o
#   PHUNES_CLAVE_CONTRASENA). Respaldala: sin ella, quien la instaló no puede actualizarla.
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
CREAR_CLAVE=0
for arg in "$@"; do
    case "$arg" in
    --solo-apk) SOLO_APK=1 ;;
    --crear-clave) CREAR_CLAVE=1 ;;
    -h | --help)
        cat <<'AYUDA'
Builds Phunes for Android and installs it with adb on the connected phone or emulator.

  app/android/instalar.sh [--solo-apk] [--crear-clave]

  --solo-apk     only build the APK (app/android/build/outputs/apk/release/phunes-<version>.apk)
  --crear-clave  first create your own signing key, once: to share the APK with others. It goes in
                 ~/.config/phunes-android/firma.p12 (or PHUNES_CLAVE) and its password is asked on
                 every build (or PHUNES_CLAVE_CONTRASENA). Back it up: without it, nobody who installed
                 Phunes from you can update it. Without a key, this computer's debug key signs.

  ANDROID_SERIAL   the device, when several are connected
  PHUNES_ABIS      "arm64-v8a", "x86_64" or both (default: the connected device's)
AYUDA
        exit 0
        ;;
    *) falla "unknown argument: $arg (try --help)" ;;
    esac
done
CLAVE="${PHUNES_CLAVE:-$HOME/.config/phunes-android/firma.p12}"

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

# ───────────── la clave ─────────────

# Un JDK (keytool, apksigner): JAVA_HOME, el del sistema o el de Homebrew.
buscar_jdk() {
    local d
    for d in "${JAVA_HOME:-}" "$( [ -x /usr/libexec/java_home ] && /usr/libexec/java_home 2>/dev/null )" \
        /opt/homebrew/opt/openjdk/libexec/openjdk.jdk/Contents/Home /opt/homebrew/opt/openjdk@*/libexec/openjdk.jdk/Contents/Home \
        /usr/local/opt/openjdk/libexec/openjdk.jdk/Contents/Home /usr/lib/jvm/default-java; do
        if [ -n "$d" ] && "$d/bin/keytool" -help >/dev/null 2>&1; then
            JDK="$d"
            return 0
        fi
    done
    return 1
}

# La contraseña de la clave: la de PHUNES_CLAVE_CONTRASENA o, si no, se pide (sin mostrarla).
pedir_contrasena() {
    if [ -z "${PHUNES_CLAVE_CONTRASENA:-}" ]; then
        [ -t 0 ] || falla "no terminal to ask the password of $CLAVE: set PHUNES_CLAVE_CONTRASENA"
        read -r -s -p "Password of your signing key: " PHUNES_CLAVE_CONTRASENA
        echo
    fi
    export PHUNES_CLAVE_CONTRASENA
}

crear_clave() {
    [ -e "$CLAVE" ] && falla "there is already a key in $CLAVE: never replace it (whoever installed Phunes with it could not update)"
    [ -t 0 ] || falla "--crear-clave asks for a password: run it in a terminal"
    local otra
    echo "Creating your signing key in $CLAVE."
    echo "Pick a password (8 characters or more). Keep it, and back up the key file: without them nobody who"
    echo "installed Phunes from you can update it."
    read -r -s -p "New password: " PHUNES_CLAVE_CONTRASENA
    echo
    [ "${#PHUNES_CLAVE_CONTRASENA}" -ge 8 ] || falla "the password needs 8 characters or more"
    read -r -s -p "Repeat it: " otra
    echo
    [ "$otra" = "$PHUNES_CLAVE_CONTRASENA" ] || falla "the passwords do not match"
    export PHUNES_CLAVE_CONTRASENA
    mkdir -p "$(dirname "$CLAVE")"
    chmod 700 "$(dirname "$CLAVE")"
    # Sin datos personales: el certificado dice solo "Phunes". RSA de 4096 bits, por unos 27 años.
    "$JDK/bin/keytool" -genkeypair -keystore "$CLAVE" -storetype PKCS12 -storepass:env PHUNES_CLAVE_CONTRASENA \
        -alias phunes -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=Phunes" >/dev/null 2>&1 ||
        falla "keytool could not create the key"
    chmod 600 "$CLAVE"
    echo "Done: your key is in $CLAVE. Back it up now (with its password, in a safe place)."
}

if [ "$CREAR_CLAVE" = 1 ] || [ -f "$CLAVE" ]; then
    buscar_jdk || falla "no JDK found (keytool): install one, 17 or newer, or set JAVA_HOME"
fi
[ "$CREAR_CLAVE" = 1 ] && crear_clave
if [ -f "$CLAVE" ]; then
    pedir_contrasena
    # Antes de compilar: una contraseña equivocada fallaría recién al firmar.
    "$JDK/bin/keytool" -list -keystore "$CLAVE" -storetype PKCS12 -storepass:env PHUNES_CLAVE_CONTRASENA >/dev/null 2>&1 ||
        falla "wrong password for $CLAVE"
    export PHUNES_CLAVE="$CLAVE"
    FIRMA="your key ($CLAVE)"
else
    unset PHUNES_CLAVE
    FIRMA="this computer's debug key (to share the APK with others, make your own: --crear-clave)"
fi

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

echo "Packaging the APK (Gradle), signed with $FIRMA..."
(cd "$ANDROID_DIR" && gradle --console=plain --quiet assembleRelease)
APK="$ANDROID_DIR/build/outputs/apk/release/phunes-release.apk"
[ -f "$APK" ] || falla "the build did not leave $APK"
# La misma, con la versión en el nombre (la que se pasa).
cp "$APK" "$ANDROID_DIR/build/outputs/apk/release/phunes-$VERSION.apk"
APK="$ANDROID_DIR/build/outputs/apk/release/phunes-$VERSION.apk"

if [ "$SOLO_APK" = 1 ]; then
    echo "Done: $APK (Phunes $VERSION, $PHUNES_ABIS)."
    echo "  SHA-256 of the file: $(shasum -a 256 "$APK" | cut -d' ' -f1)"
    # La huella del certificado: la misma en cada versión firmada con la misma clave.
    if [ -n "${JDK:-}" ] || buscar_jdk; then
        firmante="$(find "$ANDROID_HOME/build-tools" -name apksigner -type f 2>/dev/null | sort -V | tail -1)"
        [ -n "$firmante" ] && JAVA_HOME="$JDK" "$firmante" verify --print-certs "$APK" 2>/dev/null |
            sed -n 's/^Signer #1 certificate SHA-256 digest: /  SHA-256 of the signing certificate: /p'
    fi
    echo "Install it with: adb install -r \"$APK\""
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

#!/usr/bin/env bash
# Compila Phunes (release) y lo instala para este usuario, desde el repo:
# - macOS: arma Phunes.app (Info.plist, el ícono .icns de app/recursos/icono, firma ad hoc) y lo pone en
#   /Applications, en lugar del Phunes.app que hubiera (nunca toca otra app); lo registra en Launch Services
#   para que los .phunes se abran con él.
# - Linux: el binario en ~/.local/bin/phunes; el .desktop, el ícono y el tipo MIME de los .phunes en
#   ~/.local/share (o $XDG_DATA_HOME).
# Windows: sin script (ver docs/install.md).
set -euo pipefail

RAIZ="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RECURSOS="$RAIZ/app/recursos"
IDENTIFICADOR="io.github.hexshire.phunes"
TIPO_UTI="io.github.hexshire.phunes.invite"
TIPO_MIME="application/x-phunes-invite"

falla() {
    echo "error: $*" >&2
    exit 1
}

VERSION="$(sed -n 's/^pub const VERSION_APP: &str = "\(.*\)";$/\1/p' "$RAIZ/cliente/src/motor.rs")"
[ -n "$VERSION" ] || falla "cannot read VERSION_APP from cliente/src/motor.rs"
command -v cargo >/dev/null || falla "cargo not found: install Rust from https://rustup.rs, then open a new terminal"

compilar() {
    echo "Building Phunes $VERSION (release)..."
    (cd "$RAIZ" && cargo build --release -p phunes-app)
    local destino="${CARGO_TARGET_DIR:-target}"
    case "$destino" in /*) ;; *) destino="$RAIZ/$destino" ;; esac
    BINARIO="$destino/release/phunes"
    [ -x "$BINARIO" ] || falla "the build did not leave $BINARIO"
}

info_plist() {
    cat <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>Phunes</string>
	<key>CFBundleExecutable</key>
	<string>phunes</string>
	<key>CFBundleIconFile</key>
	<string>Phunes</string>
	<key>CFBundleIdentifier</key>
	<string>$IDENTIFICADOR</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>Phunes</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$VERSION</string>
	<key>CFBundleVersion</key>
	<string>$VERSION</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.social-networking</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSMicrophoneUsageDescription</key>
	<string>Phunes records voice notes.</string>
	<key>CFBundleDocumentTypes</key>
	<array>
		<dict>
			<key>CFBundleTypeName</key>
			<string>Phunes invite</string>
			<key>CFBundleTypeRole</key>
			<string>Viewer</string>
			<key>CFBundleTypeIconFile</key>
			<string>Phunes</string>
			<key>LSHandlerRank</key>
			<string>Owner</string>
			<key>LSItemContentTypes</key>
			<array>
				<string>$TIPO_UTI</string>
			</array>
		</dict>
	</array>
	<key>UTExportedTypeDeclarations</key>
	<array>
		<dict>
			<key>UTTypeIdentifier</key>
			<string>$TIPO_UTI</string>
			<key>UTTypeDescription</key>
			<string>Phunes invite</string>
			<key>UTTypeIconFile</key>
			<string>Phunes</string>
			<key>UTTypeConformsTo</key>
			<array>
				<string>public.data</string>
			</array>
			<key>UTTypeTagSpecification</key>
			<dict>
				<key>public.filename-extension</key>
				<array>
					<string>phunes</string>
				</array>
				<key>public.mime-type</key>
				<array>
					<string>$TIPO_MIME</string>
				</array>
			</dict>
		</dict>
	</array>
</dict>
</plist>
EOF
}

instalar_macos() {
    local h
    for h in iconutil codesign plutil ditto; do
        command -v "$h" >/dev/null || falla "$h not found (it comes with macOS and the Xcode command line tools)"
    done
    local destino="/Applications/Phunes.app"
    [ -w /Applications ] || falla "cannot write to /Applications"
    if pgrep -f "$destino/Contents/MacOS/phunes" >/dev/null; then
        falla "Phunes is running: quit it, then run this again"
    fi
    compilar

    TEMPORAL="$(mktemp -d)"
    trap 'rm -rf "$TEMPORAL"' EXIT
    local app="$TEMPORAL/Phunes.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$TEMPORAL/Phunes.iconset"
    cp "$BINARIO" "$app/Contents/MacOS/phunes"
    # El ícono: los PNG que ya están en el repo (los arma app/recursos/iconos.py).
    cp "$RECURSOS"/icono/icon_*.png "$TEMPORAL/Phunes.iconset/"
    iconutil -c icns "$TEMPORAL/Phunes.iconset" -o "$app/Contents/Resources/Phunes.icns"
    info_plist >"$app/Contents/Info.plist"
    printf 'APPL????' >"$app/Contents/PkgInfo"
    plutil -lint "$app/Contents/Info.plist" >/dev/null || falla "Info.plist is not valid"
    # Firma ad hoc: compilada en esta máquina, no pide la firma de un desarrollador ni pasa por Gatekeeper.
    codesign --force --deep -s - "$app"

    echo "Installing $destino..."
    rm -rf "$destino"
    ditto "$app" "$destino"
    codesign --verify --deep "$destino" || falla "the installed app does not verify"
    local lsregister="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
    [ -x "$lsregister" ] && "$lsregister" -f "$destino"
    echo "Done: Phunes $VERSION is in /Applications. Open it from Launchpad or Spotlight, or open a .phunes file."
}

instalar_linux() {
    compilar
    local bin="$HOME/.local/bin"
    local datos="${XDG_DATA_HOME:-$HOME/.local/share}"
    mkdir -p "$bin" "$datos/applications" "$datos/icons/hicolor/512x512/apps" "$datos/mime/packages"
    cp "$BINARIO" "$bin/phunes.nuevo"
    chmod 755 "$bin/phunes.nuevo"
    mv -f "$bin/phunes.nuevo" "$bin/phunes"
    cp "$RECURSOS/icono/icon_512x512.png" "$datos/icons/hicolor/512x512/apps/phunes.png"
    cat >"$datos/mime/packages/phunes.xml" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
  <mime-type type="$TIPO_MIME">
    <comment>Phunes invite</comment>
    <icon name="phunes"/>
    <glob pattern="*.phunes"/>
  </mime-type>
</mime-info>
EOF
    # El app id de la ventana es "phunes" (app/src/lib.rs): así el escritorio la junta con este .desktop.
    cat >"$datos/applications/phunes.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Phunes
Comment=End-to-end encrypted chat rooms on any EVM chain
Exec="$bin/phunes" %f
Icon=phunes
Terminal=false
Categories=Network;Chat;InstantMessaging;
MimeType=$TIPO_MIME;
StartupWMClass=phunes
EOF
    command -v update-mime-database >/dev/null && update-mime-database "$datos/mime" || true
    command -v update-desktop-database >/dev/null && update-desktop-database "$datos/applications" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t -f "$datos/icons/hicolor" 2>/dev/null || true
    command -v xdg-mime >/dev/null && xdg-mime default phunes.desktop "$TIPO_MIME" || true
    echo "Done: Phunes $VERSION is in $bin/phunes, with its menu entry and the .phunes file type."
    case ":$PATH:" in
    *":$bin:"*) ;;
    *) echo "Note: $bin is not in your PATH; the menu entry works anyway." ;;
    esac
}

case "$(uname -s)" in
Darwin) instalar_macos ;;
Linux) instalar_linux ;;
*) falla "this script installs on macOS and Linux; on Windows, see docs/install.md (cargo build --release -p phunes-app)" ;;
esac

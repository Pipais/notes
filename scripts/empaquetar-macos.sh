#!/bin/sh
# Crea target/release/notes.app: la app de macOS con su icono, firmada en local (ad hoc)
# con el runtime endurecido.
#
#   --universal  binario para Apple Silicon e Intel (necesita los dos destinos de Rust:
#                rustup target add aarch64-apple-darwin x86_64-apple-darwin)
#   --instalar   la copia además a /Applications
#
# El runtime endurecido es parte de las protecciones (punto 13 de docs/seguridad.md):
# sin él, otro programa podría arrancar notes con una librería suya inyectada
# (DYLD_INSERT_LIBRARIES) y leer las notas desde dentro.
#
# La firma ad hoc no identifica a nadie: en otro Mac, macOS avisará al abrirla. Para que
# no avise haría falta una firma de desarrollador de Apple y notarizarla (ver TODO.md).
#
# Mete en el paquete la licencia de notes y los avisos de licencia de las librerías que
# lleva dentro (obligatorios al distribuir el binario). Los genera cargo-about, según
# `about.toml`; hace falta tenerlo instalado, en la versión de CARGO_ABOUT:
#   cargo install --locked cargo-about --version 0.9.3 --features cli
set -eu

CARGO_ABOUT=0.9.3

UNIVERSAL=0
INSTALL=0
for arg in "$@"; do
    case "$arg" in
        --universal) UNIVERSAL=1 ;;
        --instalar) INSTALL=1 ;;
        *) echo "Opción desconocida: $arg" >&2; exit 2 ;;
    esac
done

cd "$(dirname "$0")/.."
APP=target/release/notes.app
RES=crates/notes-app/macos

if [ "$(cargo about --version 2>/dev/null)" != "cargo-about $CARGO_ABOUT" ]; then
    echo "Hace falta cargo-about $CARGO_ABOUT para los avisos de licencia:" >&2
    echo "  cargo install --locked cargo-about --version $CARGO_ABOUT --features cli" >&2
    exit 1
fi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
if [ "$UNIVERSAL" = 1 ]; then
    for target in aarch64-apple-darwin x86_64-apple-darwin; do
        cargo build --release --locked -p notes-app --target "$target"
    done
    lipo -create \
        target/aarch64-apple-darwin/release/notes \
        target/x86_64-apple-darwin/release/notes \
        -output "$APP/Contents/MacOS/notes"
else
    cargo build --release --locked -p notes-app
    cp target/release/notes "$APP/Contents/MacOS/notes"
fi

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/notes-app/Cargo.toml | head -n 1)
sed "s/@VERSION@/$VERSION/g" "$RES/Info.plist" > "$APP/Contents/Info.plist"
plutil -lint -s "$APP/Contents/Info.plist"

# Icono: todos los tamaños que pide macOS, a partir del de 1024 px.
ICONSET=$(mktemp -d)/notes.iconset
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
    double=$((size * 2))
    sips -z "$size" "$size" "$RES/icono-1024.png" --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
    sips -z "$double" "$double" "$RES/icono-1024.png" --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/notes.icns"
rm -rf "$(dirname "$ICONSET")"

# Licencias: la de notes y los avisos de las librerías de terceros. Sin consultar
# servicios externos (--offline): si una librería no trae su archivo de licencia, va el
# texto estándar. Falla si alguna no tiene una licencia aceptada en about.toml. El sed
# quita las marcas de plantilla SPDX que traen algunos textos estándar.
#
# cargo-about lee `cargo metadata`, que necesita descargadas todas las dependencias del
# Cargo.lock, también las de otros sistemas (aunque no entren en el binario). La
# compilación solo descarga las de macOS: en una máquina limpia, como la de GitHub,
# faltarían. `cargo fetch --locked` las baja de crates.io comprobando sus checksums.
cp LICENSE "$APP/Contents/Resources/LICENSE"
cargo fetch --locked
LICENCIAS=$(mktemp)
cargo about generate --offline --locked "$RES/licencias-terceros.hbs" -o "$LICENCIAS"
sed -E 's/<<beginOptional;[^>]*>>//g; s/<<endOptional>>//g; s/<<var;name=[^;]*;original=([^;]*);match=[^>]*>>/\1/g' \
    "$LICENCIAS" > "$APP/Contents/Resources/LICENCIAS-TERCEROS.txt"
rm -f "$LICENCIAS"
# Avisos de los diccionarios incrustados en el binario (no son crates de Cargo): los
# ortográficos y las palabras frecuentes del medidor de contraseñas.
{
    printf '\n------------------------------------------------------------------------------------------\n'
    printf 'Diccionario ortográfico español (es_ES v2.8 — rla-es)\n'
    printf 'Origen: https://github.com/wooorm/dictionaries (commit 8cfea406b505e4d7df52d5a19bce525df98c54ab)\n'
    printf 'Licencia elegida: MPL-2.0 (de la triple licencia GPL-3.0+ / LGPL-3.0+ / MPL-1.1+; texto MPL-2.0 arriba).\n\n'
    cat crates/notes-app/dictionaries/LICENSE-es.txt
    printf '\n------------------------------------------------------------------------------------------\n'
    printf 'Diccionario ortográfico inglés (en_US 2020.12.07 — SCOWL)\n'
    printf 'Origen: https://github.com/wooorm/dictionaries (commit 8cfea406b505e4d7df52d5a19bce525df98c54ab)\n\n'
    cat crates/notes-app/dictionaries/LICENSE-en.txt
    printf '\n------------------------------------------------------------------------------------------\n'
    printf 'Palabras frecuentes en español del medidor de contraseñas (Google Books Ngram)\n\n'
    cat crates/notes-app/dictionaries/LICENSE-frecuentes-es.txt
    printf '\n'
} >> "$APP/Contents/Resources/LICENCIAS-TERCEROS.txt"
# Si el archivo de licencia de los iconos cambia (checksum en about.toml), cargo-about
# solo avisa y lo deja fuera: aquí se convierte en error.
for marca in 'Lucide Icons and Contributors' 'Santiago Bosio' 'Kevin Atkinson' \
    'Google Books Ngram Viewer'; do
    if ! grep -q "$marca" "$APP/Contents/Resources/LICENCIAS-TERCEROS.txt"; then
        echo "Falta el aviso de licencia esperado («$marca») en LICENCIAS-TERCEROS.txt." >&2
        exit 1
    fi
done

# Firma ad hoc con el runtime endurecido y sin derechos extra (ni depurar, ni cargar
# librerías de otros, ni memoria ejecutable).
codesign --force --sign - --options runtime --timestamp=none "$APP"
codesign --verify --strict --verbose=2 "$APP"

echo "Creada $APP (versión $VERSION, $(lipo -archs "$APP/Contents/MacOS/notes"))"

if [ "$INSTALL" = 1 ]; then
    if pgrep -x notes >/dev/null 2>&1; then
        echo "Cierra notes antes de instalar la nueva versión." >&2
        exit 1
    fi
    rm -rf /Applications/notes.app
    ditto "$APP" /Applications/notes.app
    echo "Instalada en /Applications/notes.app"
fi

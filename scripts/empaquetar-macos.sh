#!/bin/sh
# Crea target/release/notes.app: la app de macOS con su icono, firmada en local (ad hoc)
# con el runtime endurecido.
#
#   --universal  binario para Apple Silicon e Intel (necesita los dos destinos de Rust:
#                rustup target add aarch64-apple-darwin x86_64-apple-darwin)
#   --instalar   la copia además a /Applications
#
# El runtime endurecido es parte de las protecciones (ver "Decisiones de seguridad" en el
# README): sin él, otro programa podría arrancar notes con una librería suya inyectada
# (DYLD_INSERT_LIBRARIES) y leer las notas desde dentro.
#
# La firma ad hoc no identifica a nadie: en otro Mac, macOS avisará al abrirla. Para que
# no avise haría falta una firma de desarrollador de Apple y notarizarla (ver TODO.md).
set -eu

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

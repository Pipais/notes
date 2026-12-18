#!/bin/sh
# Crea el paquete .deb de notes para Debian 13 (Trixie), en la arquitectura de la máquina
# (`amd64` o `arm64`):
#   target/release/notes_<VERSION>_<ARCH>.deb
#
# Incluye el binario en /usr/bin/notes, el lanzador .desktop, los iconos en hicolor y
# /usr/share/doc/notes/copyright con la licencia MIT de notes y los avisos de licencia de
# las librerías de terceros para Linux (generados con cargo-about según about.toml).
#
# Dependencias en Debian 13 para empaquetar:
#   - Librerías de compilación de GPUI (ver .github/workflows/ci.yml)
#   - Herramientas de empaquetado: dpkg-dev, binutils, desktop-file-utils,
#     python3-pil (o imagemagick) y opcionalmente lintian
#   - cargo-about en la versión fijada en scripts/empaquetar-macos.sh:
#       cargo install --locked cargo-about --version 0.9.3 --features cli
#
# Para instalar el paquete generado:
#   sudo apt install ./target/release/notes_<VERSION>_<ARCH>.deb
set -eu
umask 022

for arg in "$@"; do
    echo "Opción desconocida: $arg" >&2
    exit 2
done

cd "$(dirname "$0")/.."
RES=crates/notes-app/linux
ICON_SRC=crates/notes-app/macos/icono-1024.png
TARGET_DIR=${CARGO_TARGET_DIR:-target}

CARGO_ABOUT=$(sed -n 's/^CARGO_ABOUT=//p' scripts/empaquetar-macos.sh)
if [ -z "$CARGO_ABOUT" ]; then
    echo "No se pudo leer CARGO_ABOUT de scripts/empaquetar-macos.sh." >&2
    exit 1
fi

if [ "$(cargo about --version 2>/dev/null || true)" != "cargo-about $CARGO_ABOUT" ]; then
    echo "Hace falta cargo-about $CARGO_ABOUT para los avisos de licencia:" >&2
    echo "  cargo install --locked cargo-about --version $CARGO_ABOUT --features cli" >&2
    exit 1
fi

for cmd in dpkg dpkg-deb dpkg-shlibdeps desktop-file-validate strip; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "Falta '$cmd'. En Debian 13 instala: dpkg-dev binutils desktop-file-utils" >&2
        exit 1
    fi
done

if command -v python3 >/dev/null 2>&1 && python3 -c "from PIL import Image" 2>/dev/null; then
    ICON_TOOL=pil
elif command -v magick >/dev/null 2>&1; then
    ICON_TOOL=magick
elif command -v convert >/dev/null 2>&1; then
    ICON_TOOL=convert
else
    echo "Falta una herramienta para generar los iconos PNG: instala python3-pil o imagemagick." >&2
    exit 1
fi

ARCH=$(dpkg --print-architecture)
case "$ARCH" in
    amd64) RUST_TARGET=x86_64-unknown-linux-gnu ;;
    arm64) RUST_TARGET=aarch64-unknown-linux-gnu ;;
    *)
        echo "Arquitectura no soportada: $ARCH (solo amd64 y arm64)." >&2
        exit 1
        ;;
esac

# Comprobar el archivo .desktop antes de compilar.
desktop-file-validate "$RES/io.github.pipais.notes.desktop"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/notes-app/Cargo.toml | head -n 1)
if [ -z "$VERSION" ]; then
    echo "No se pudo leer la versión de crates/notes-app/Cargo.toml." >&2
    exit 1
fi

cargo build --release --locked -p notes-app

STAGE=$(mktemp -d)
SHLIB_DIR=$(mktemp -d)
LICENCIAS=$(mktemp)
trap 'rm -rf "$STAGE" "$SHLIB_DIR" "$LICENCIAS"' EXIT

chmod 0755 "$STAGE"
mkdir -p \
    "$STAGE/DEBIAN" \
    "$STAGE/usr/bin" \
    "$STAGE/usr/share/applications" \
    "$STAGE/usr/share/doc/notes" \
    "$STAGE/usr/share/man/man1"

# Binario sin símbolos de depuración (deja intacto target/release/notes).
install -m 0755 "$TARGET_DIR/release/notes" "$STAGE/usr/bin/notes"
strip --remove-section=.comment --remove-section=.note "$STAGE/usr/bin/notes"

# Entrada de escritorio FreeDesktop y página de manual.
install -m 0644 "$RES/io.github.pipais.notes.desktop" \
    "$STAGE/usr/share/applications/io.github.pipais.notes.desktop"
sed "s/@VERSION@/$VERSION/g" "$RES/notes.1" | gzip -9n > "$STAGE/usr/share/man/man1/notes.1.gz"
chmod 0644 "$STAGE/usr/share/man/man1/notes.1.gz"

# Iconos en hicolor a partir del de 1024 px.
for size in 16 32 48 64 128 256 512; do
    mkdir -p "$STAGE/usr/share/icons/hicolor/${size}x${size}/apps"
done

case "$ICON_TOOL" in
    pil)
        python3 - "$ICON_SRC" "$STAGE" <<'PY'
import sys
from PIL import Image

src, stage = sys.argv[1], sys.argv[2]
resample = getattr(Image, "Resampling", Image).LANCZOS
with Image.open(src) as img:
    img = img.convert("RGBA")
    for size in (16, 32, 48, 64, 128, 256, 512):
        out = f"{stage}/usr/share/icons/hicolor/{size}x{size}/apps/io.github.pipais.notes.png"
        img.resize((size, size), resample).save(out, format="PNG", optimize=True)
PY
        ;;
    magick)
        for size in 16 32 48 64 128 256 512; do
            magick "$ICON_SRC" -resize "${size}x${size}" \
                "PNG32:$STAGE/usr/share/icons/hicolor/${size}x${size}/apps/io.github.pipais.notes.png"
        done
        ;;
    convert)
        for size in 16 32 48 64 128 256 512; do
            convert "$ICON_SRC" -resize "${size}x${size}" \
                "PNG32:$STAGE/usr/share/icons/hicolor/${size}x${size}/apps/io.github.pipais.notes.png"
        done
        ;;
esac

for size in 16 32 48 64 128 256 512; do
    chmod 0644 "$STAGE/usr/share/icons/hicolor/${size}x${size}/apps/io.github.pipais.notes.png"
done

# Licencias: la MIT de notes y los avisos de las librerías de terceros para este destino
# de Linux. cargo-about lee `cargo metadata` y necesita descargadas todas las dependencias
# del Cargo.lock aunque no entren en el binario (`cargo fetch --locked`).
COPYRIGHT="$STAGE/usr/share/doc/notes/copyright"
{
    printf 'Upstream-Name: notes\n'
    printf 'Source: https://github.com/Pipais/notes\n\n'
    cat LICENSE
    printf '\n'
} > "$COPYRIGHT"

cargo fetch --locked
cargo about generate --offline --locked --target "$RUST_TARGET" \
    "$RES/licencias-terceros.hbs" -o "$LICENCIAS"
sed -E 's/<<beginOptional;[^>]*>>//g; s/<<endOptional>>//g; s/<<var;name=[^;]*;original=([^;]*);match=[^>]*>>/\1/g' \
    "$LICENCIAS" >> "$COPYRIGHT"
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
} >> "$COPYRIGHT"
chmod 0644 "$COPYRIGHT"

# Si el archivo de licencia de los iconos cambia (checksum en about.toml), cargo-about
# solo avisa y lo deja fuera: aquí se convierte en error.
for marca in 'Lucide Icons and Contributors' 'Santiago Bosio' 'Kevin Atkinson' \
    'Google Books Ngram Viewer'; do
    if ! grep -q "$marca" "$COPYRIGHT"; then
        echo "Falta el aviso de licencia esperado («$marca») en $COPYRIGHT." >&2
        exit 1
    fi
done
if ! grep -q '^Usada por:' "$COPYRIGHT"; then
    echo "El archivo de copyright no contiene los avisos de licencias de terceros." >&2
    exit 1
fi

# Registro de cambios mínimo exigido por la política de Debian.
CHANGELOG_DATE=$(LC_ALL=C date -u -R)
cat <<EOF | gzip -9n > "$STAGE/usr/share/doc/notes/changelog.gz"
notes ($VERSION) trixie; urgency=medium

  * Empaquetado de notes $VERSION para Debian 13 (Trixie).

 -- Pedro Martín Pais <113803393+Pipais@users.noreply.github.com>  $CHANGELOG_DATE
EOF
chmod 0644 "$STAGE/usr/share/doc/notes/changelog.gz"

# Dependencias de librerías compartidas detectadas del binario ELF con dpkg-shlibdeps.
mkdir -p "$SHLIB_DIR/debian"
cat > "$SHLIB_DIR/debian/control" <<'EOF'
Source: notes

Package: notes
Architecture: any
EOF

DEPENDS=$(cd "$SHLIB_DIR" && dpkg-shlibdeps -O "$STAGE/usr/bin/notes" | sed -n 's/^shlibs:Depends=//p')

append_dep() {
    dep=$1
    pkg=$(printf '%s' "$dep" | sed 's/[[:space:]|].*//')
    case ", $DEPENDS," in
        *", $pkg,"*|*", $pkg "*) ;;
        *)
            if [ -n "$DEPENDS" ]; then
                DEPENDS="$DEPENDS, $dep"
            else
                DEPENDS="$dep"
            fi
            ;;
    esac
}

# Librerías cargadas en tiempo de ejecución con dlopen (ash/wgpu, wayland-sys, xcb) y
# controlador Vulkan (mesa-vulkan-drivers incluye lavapipe por software si no hay GPU).
append_dep "libvulkan1"
append_dep "libwayland-client0"
append_dep "libwayland-cursor0"
append_dep "libwayland-egl1"
append_dep "libxcb1"
append_dep "libxkbcommon0"
append_dep "libxkbcommon-x11-0"
append_dep "mesa-vulkan-drivers | vulkan-icd"

RECOMMENDS="xdg-desktop-portal"
INSTALLED_SIZE=$(du -sk "$STAGE/usr" | cut -f1)

sed \
    -e "s#@VERSION@#$VERSION#g" \
    -e "s#@ARCH@#$ARCH#g" \
    -e "s#@INSTALLED_SIZE@#$INSTALLED_SIZE#g" \
    -e "s#@DEPENDS@#$DEPENDS#g" \
    -e "s#@RECOMMENDS@#$RECOMMENDS#g" \
    "$RES/control.in" > "$STAGE/DEBIAN/control"
chmod 0644 "$STAGE/DEBIAN/control"

(cd "$STAGE" && find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum) \
    > "$STAGE/DEBIAN/md5sums"
chmod 0644 "$STAGE/DEBIAN/md5sums"

OUT="$TARGET_DIR/release/notes_${VERSION}_${ARCH}.deb"
rm -f "$OUT"
dpkg-deb --root-owner-group --build "$STAGE" "$OUT"

if command -v lintian >/dev/null 2>&1; then
    echo "Comprobando el paquete con lintian..."
    lintian --tag-display-limit 0 "$OUT" || true
fi

case "$OUT" in
    /*) INSTALL_ARG=$OUT ;;
    *) INSTALL_ARG=./$OUT ;;
esac
echo "Creado $OUT (versión $VERSION, $ARCH)"
echo "Instalar con: sudo apt install $INSTALL_ARG"

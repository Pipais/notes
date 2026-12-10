# Soporte para Debian 13 (Trixie)

> **Versión preliminar.** En Debian 13, GNOME 48 y KDE Plasma 6.3 dejan que cualquier
> programa de la sesión registre las teclas (contraseña incluida) y teclee en `notes`, y
> GNOME, que grabe la pantalla. `notes` no puede impedirlo y lo avisa con una franja
> amarilla. Cómo se comprobó: [apartado 6](#gnome-48-y-kde-plasma-63-ataques-desde-un-programa-de-la-sesión).

Este documento describe de principio a fin el soporte de `notes` en **Debian 13 (Trixie)**
(`amd64` y `arm64`): qué entornos se soportan, cómo se instala y verifica el paquete
`.deb`, cómo se desarrolla y prueba desde macOS con OrbStack y Docker, qué decisiones de
implementación se tomaron en Linux, cómo se construye y publica la release, y qué
pruebas y ataques reales se ejecutaron (junto con lo que conviene rematar en un
escritorio real).

Contenido:

- [1. Requisitos y entornos soportados](#1-requisitos-y-entornos-soportados)
- [2. Instalación y verificación](#2-instalación-y-verificación)
- [3. Desarrollo y pruebas desde macOS con OrbStack y Docker](#3-desarrollo-y-pruebas-desde-macos-con-orbstack-y-docker)
- [4. Decisiones de implementación en Linux](#4-decisiones-de-implementación-en-linux)
- [5. Empaquetado `.deb` y flujo de release](#5-empaquetado-deb-y-flujo-de-release)
- [6. Verificación y pruebas de ataque realizadas](#6-verificación-y-pruebas-de-ataque-realizadas)
- [7. Qué quedó verificado aquí y qué conviene probar en un escritorio real](#7-qué-quedó-verificado-aquí-y-qué-conviene-probar-en-un-escritorio-real)

## 1. Requisitos y entornos soportados

- **Sistema operativo:** Debian 13 (Trixie), en arquitecturas **`amd64`** (`x86_64`) y
  **`arm64`** (`aarch64`). El binario se compila dentro de `debian:trixie` para enlazar
  contra su `glibc` (`>= 2.39`) y sus librerías de sistema.
- **Sesión gráfica (Wayland frente a X11):**
  - **Wayland nativo (recomendado):** GNOME 48 (Mutter 48), KDE Plasma 6.3 (KWin 6.3) o
    compositores basados en `wlroots` (como Sway). Wayland aísla a los clientes Wayland
    entre sí, pero GNOME y KDE abren la pantalla, el teclado y la inyección de eventos a
    cualquier programa de la sesión por D-Bus (ver el apartado 6): la app muestra un
    aviso en una franja amarilla.
  - **X11 y XWayland (sin protección de pantalla ni teclado):** `notes` arranca y cifra
    el baúl igual, pero muestra avisos en una franja amarilla advirtiendo de que en X11
    cualquier programa puede capturar la pantalla, registrar lo que tecleas y mandar
    teclas o clics. Cuando `WAYLAND_DISPLAY` está definido, `notes` rechaza caer a
    XWayland en silencio.
- **Gráficos (Vulkan):** la interfaz ([GPUI](https://www.gpui.rs)) renderiza sobre
  Vulkan. En máquinas sin GPU con soporte Vulkan (o máquinas virtuales sin aceleración),
  funciona con el controlador por software `lavapipe` (`mesa-vulkan-drivers`, ICD en
  `/usr/share/vulkan/icd.d/lvp_icd.json`). El paquete `.deb` declara
  `mesa-vulkan-drivers | vulkan-icd` en `Depends:` para que siempre haya un controlador
  disponible.
- **Archivos de datos:** los baúles se guardan en `$XDG_DATA_HOME/notes/` (por defecto
  `~/.local/share/notes/`), con permisos `0700` en la carpeta y `0600` en cada archivo.
  Junto a los baúles solo existen los tres archivos de preferencias no sensibles
  (`apariencia`, `ultimo-baul` y `atajos`). Los baúles eliminados van cifrados a la
  papelera de FreeDesktop (`$XDG_DATA_HOME/Trash` o `~/.local/share/Trash`).

El modelo de amenazas completo para Debian 13 (incluyendo las diferencias entre Wayland
y X11, y los límites propios de Linux) está en el
[README](../README.md#en-debian-13-linux-versión-preliminar) y en
[docs/seguridad.md](seguridad.md).

## 2. Instalación y verificación

Cada versión publicada en [Releases](https://github.com/Pipais/notes/releases/latest)
incluye los paquetes `notes_X.Y.Z_amd64.deb` y `notes_X.Y.Z_arm64.deb`, cada uno con su
archivo `.sha256` y su atestación de procedencia firmada por GitHub Actions.

1. Comprueba el hash y la atestación antes de instalar:

   ```sh
   sha256sum notes_X.Y.Z_amd64.deb   # compara con notes_X.Y.Z_amd64.deb.sha256
   gh attestation verify notes_X.Y.Z_amd64.deb --repo Pipais/notes
   ```

   En `arm64`, sustituye `amd64` por `arm64`. Si verificas el archivo desde macOS antes
   de copiarlo al equipo Debian, usa `shasum -a 256` en lugar de `sha256sum`.

2. Instala el paquete con `apt` (resuelve e instala automáticamente las dependencias):

   ```sh
   sudo apt install ./notes_X.Y.Z_amd64.deb   # o ./notes_X.Y.Z_arm64.deb
   ```

   Instalarlo como `root` deja el binario en `/usr/bin/notes`, de modo que un programa
   sin privilegios que corra bajo tu usuario no puede sobrescribir el ejecutable.

3. Archivos instalados por el paquete:
   - `/usr/bin/notes`: binario principal (sin símbolos de depuración).
   - `/usr/share/applications/io.github.pipais.notes.desktop`: lanzador de escritorio.
   - `/usr/share/icons/hicolor/<N>x<N>/apps/io.github.pipais.notes.png`: iconos en 16,
     32, 48, 64, 128, 256 y 512 px.
   - `/usr/share/man/man1/notes.1.gz`: página de manual en español.
   - `/usr/share/doc/notes/copyright`: licencia MIT de `notes` y avisos de licencia de
     todas las dependencias Rust incluidas en el binario (incluida la licencia de los
     iconos de Lucide).
   - `/usr/share/doc/notes/changelog.gz`: registro de versión del paquete.

## 3. Desarrollo y pruebas desde macOS con OrbStack y Docker

Para desarrollar, compilar, empaquetar y ejecutar ataques reales contra `notes` en
Debian 13 desde un Mac, se usa una máquina virtual de **OrbStack** (`notes-debian`,
`arm64` en Apple Silicon) junto con contenedores **Docker** `debian:trixie` (`arm64` y
`amd64`, este último mediante Rosetta/emulación en OrbStack).

### Crear y preparar la máquina virtual `notes-debian`

```sh
orb create debian:trixie notes-debian
```

Dentro de `notes-debian`, instala Rust estable, las librerías de compilación de GPUI,
las herramientas de empaquetado `.deb` y el entorno de pruebas headless/ataque:

```sh
orb -m notes-debian bash -lc '
  sudo apt-get update
  sudo apt-get install -y --no-install-recommends \
    build-essential curl ca-certificates git libssl-dev pkg-config \
    libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxcb1-dev \
    libfontconfig1-dev libfreetype-dev libvulkan-dev \
    mesa-vulkan-drivers vulkan-tools \
    dpkg-dev fakeroot debhelper lintian imagemagick python3-pil desktop-file-utils \
    sway wayland-utils wl-clipboard xclip xvfb xwayland \
    gdb strace procps dbus-x11 at-spi2-core \
    python3-dbus python3-gi gir1.2-atspi-2.0 xdotool fonts-dejavu-core

  curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --profile minimal --default-toolchain stable --component rustfmt,clippy
  export PATH="$HOME/.cargo/bin:$PATH"
  cargo install --locked cargo-about --version 0.9.3 --features cli
  cargo install --locked cargo-audit --version 0.23.0
'
```

Detalles importantes al trabajar con `orb -m notes-debian`:

- **Shell de login (`bash -lc`):** una invocación no interactiva de `orb -m notes-debian`
  no carga `~/.profile` y omite `~/.cargo/bin` del `PATH`. Usa siempre `bash -lc '...'`
  o exporta `PATH="$HOME/.cargo/bin:$PATH"`.
- **Compilación rápida y separada de macOS (`CARGO_TARGET_DIR`):** OrbStack monta la
  carpeta del usuario del Mac en la misma ruta (p. ej. `/Users/<usuario>/...`), pero
  compilar Rust sobre el sistema de archivos compartido es más lento y mezclaría
  artefactos con macOS. Usa siempre `CARGO_TARGET_DIR="$HOME/.cache/notes-target"` para
  compilar sobre el disco `ext4` nativo de la VM:

  ```sh
  orb -m notes-debian bash -lc '
    export CARGO_TARGET_DIR="$HOME/.cache/notes-target"
    cd /ruta/al/repositorio
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo test --workspace --locked
    cargo audit --deny unsound --deny yanked
  '
  ```

- **Grupo `input` en OrbStack:** el usuario creado por defecto en una VM de OrbStack
  pertenece al grupo `input`. En un escritorio real eso abriría el acceso a
  `/dev/input/*` (ver [docs/seguridad.md](seguridad.md#15-límites-específicos-de-linux-debian-13)).

### Sesión Wayland sin pantalla (`sway` headless + `lavapipe`)

**Por qué `sway` y no `weston`:** en Debian 13, `weston --backend=headless` (14.0.2) no
expone `wl_seat` ni `zwlr_data_control_manager_v1`, por lo que GPUI falla al arrancar
(`Wayland compositor does not provide wl_seat`) y `wl-copy` tampoco funciona. En cambio,
**`sway` 1.10.1 (`wlroots` 0.18)** en modo headless expone `wl_seat` v9,
`wl_data_device_manager` v3, `zwlr_data_control_manager_v1` v2,
`zwp_primary_selection_device_manager_v1` v1 y `xdg_wm_base` v5.

El controlador Vulkan por software (`lavapipe`) en Debian 13 está en
`/usr/share/vulkan/icd.d/lvp_icd.json` (`Mesa 25.0.7-2+deb13u1`, `llvmpipe`, Vulkan
1.4.305 con `VK_KHR_wayland_surface`). Receta verificada para arrancar `notes` en
Wayland nativo puro dentro de `notes-debian`:

```sh
orb -m notes-debian bash -lc '
  set -euo pipefail
  TD=$(mktemp -d /tmp/notes-wl-XXXXXX)
  trap "kill ${SPID:-} 2>/dev/null || true; rm -rf $TD" EXIT
  mkdir -p "$TD/xdg" && chmod 700 "$TD/xdg"
  printf "xwayland disable\n" > "$TD/sway.conf"

  XDG_RUNTIME_DIR="$TD/xdg" WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
    sway -c "$TD/sway.conf" >"$TD/sway.log" 2>&1 &
  SPID=$!
  for i in $(seq 1 50); do
    SOCK=$(ls "$TD/xdg"/wayland-* 2>/dev/null | grep -v "\.lock$" | head -n1 || true)
    [ -n "$SOCK" ] && break
    sleep 0.1
  done

  unset DISPLAY
  export XDG_RUNTIME_DIR="$TD/xdg" WAYLAND_DISPLAY=$(basename "$SOCK")
  export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json
  export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
  export NOTES_VAULT="$TD/prueba.vault"

  "$HOME/.cache/notes-target/debug/notes" &
  NPID=$!
  sleep 3
  SWAYSOCK=$(ls "$TD/xdg"/sway-ipc.*.sock | head -n1) swaymsg -t get_tree
  kill "$NPID" 2>/dev/null || true; wait "$NPID" 2>/dev/null || true
'
```

### Contenedores limpios `debian:trixie` (`arm64` y `amd64`)

Para comprobar compilación y empaquetado sin depender de nada instalado en la VM, y para
probar la instalación limpia de ambos `.deb` con `apt-get install`:

```sh
# Comprobar que el .deb instala sin librerías faltantes en un Debian 13 vacío
docker run --rm --platform linux/arm64 \
  -v "$PWD/target/release/notes_0.1.0_arm64.deb:/tmp/pkg.deb:ro" \
  debian:trixie sh -eu -c '
    apt-get update
    DEBIAN_FRONTEND=noninteractive apt-get install -y /tmp/pkg.deb
    ! ldd /usr/bin/notes | grep -q "not found"
  '

# Igual para amd64 cambiando --platform linux/amd64 y el archivo .deb
```

## 4. Decisiones de implementación en Linux

Todo el código de macOS se mantuvo intacto; lo específico de Linux vive detrás de
`#[cfg(target_os = "linux")]` o `#[cfg(not(target_os = "macos"))]`, sin añadir ni un
solo crate nuevo a `Cargo.lock` (las 6 dependencias Linux añadidas a
`crates/notes-app/Cargo.toml` —`smol`, `wayland-client`, `wayland-protocols`,
`wayland-protocols-wlr`, `x11rb` y `zbus`— ya venían en `Cargo.lock` a través de
`gpui-pre-linux` y `ashpd`).

### Atajos de teclado (`crates/notes-app/src/shortcuts.rs`)

En Linux se usa `Ctrl` como modificador principal en lugar de `⌘`, y las etiquetas se
muestran en español con formato estándar (`Ctrl+N`, `Ctrl+Mayús+F`, `Ctrl+RePág`,
`Ctrl+AvPág`, `Ctrl+Mayús+Retroceso`, `Alt+…`, `Super+…`). Todos los atajos de fábrica
evitan teclas que requieran `AltGr` en un teclado español:

| Acción | macOS | Linux (Debian 13) |
|---|---|---|
| Buscar en todas las notas | `⇧⌘F` (`cmd-shift-f`) | `Ctrl+Mayús+F` (`ctrl-shift-f`) |
| Nueva nota | `⌘N` (`cmd-n`) | `Ctrl+N` (`ctrl-n`) |
| Nueva carpeta | `⇧⌘N` (`cmd-shift-n`) | `Ctrl+Mayús+N` (`ctrl-shift-n`) |
| Nota de arriba / abajo | `fn⌃↑` / `fn⌃↓` | `Ctrl+RePág` / `Ctrl+AvPág` |
| Buscar en la nota | `⌘F` (`cmd-f`) | `Ctrl+F` (`ctrl-f`) |
| Mandar la nota a la papelera | `⇧⌘⌫` (`cmd-shift-backspace`) | `Ctrl+Mayús+Retroceso` (`ctrl-shift-backspace`) |
| Mostrar u ocultar barra lateral | `⌃⌘S` (`cmd-ctrl-s`) | `Ctrl+B` (`ctrl-b`) |
| Bloquear | `⌘L` (`cmd-l`) | `Ctrl+L` (`ctrl-l`) |

El archivo `atajos` acepta `cmd`, `super`, `win`, `ctrl`, `alt` y `shift`, rechaza
teclas de solo modificador y guarda `super-` en sistemas que no son macOS.

### Papelera de FreeDesktop (`crates/notes-app/src/trash.rs`, `dates.rs`)

Al eliminar un baúl en Linux, `trash.rs` implementa la especificación FreeDesktop.org
Trash v1.0:

- Usa `$XDG_DATA_HOME/Trash` (o `~/.local/share/Trash`), creando `Trash/`, `files/` e
  `info/` con permisos `0700`.
- Reserva primero el archivo `<nombre>.trashinfo` de forma atómica con `O_CREAT | O_EXCL`
  y permisos `0600` (con sufijos `.2`, `.3`… si hay colisión, respetando también
  archivos huérfanos), codificando `Path=` según RFC 2396 (conservando `/`) y
  `DeletionDate=YYYY-MM-DDTHH:MM:SS` en hora local (`libc::localtime_r`).
- Mueve tanto archivos (`.vault`, `.bak`) como carpetas completas (`<baúl>.adjuntos`),
  con respaldo de copia y borrado si `rename` devuelve `EXDEV` (distintos sistemas de
  archivos), revirtiendo si algo falla.

### Wayland nativo, detección real del servidor gráfico e integración de escritorio

- **`app_id` de la ventana (`main.rs`):** `WindowOptions::app_id` se fija a
  `"io.github.pipais.notes"`, que se traduce a `xdg_toplevel.set_app_id` en Wayland y a
  `WM_CLASS` en X11, coincidiendo exactamente con `io.github.pipais.notes.desktop` y su
  `StartupWMClass` para que GNOME y KDE asocien el icono correcto.
- **Sin caída silenciosa a XWayland (`main.rs`):** `gpui-pre-linux` compila soporte de
  Wayland y X11. Cuando `WAYLAND_DISPLAY` está definido (y no está activo el modo
  headless), `main.rs` borra `x11_display` mediante `WindowingRequest::Windowed(env)`:
  si el compositor Wayland no responde, la app falla en lugar de abrirse silenciosamente
  sobre XWayland sin protecciones.
- **Avisos según el servidor real (`capture.rs`, `secure_input.rs`, `synthetic_input.rs`):**
  `capture::linux_display(window)` inspecciona el `RawWindowHandle` real de la ventana y
  distingue `Wayland`, `X11` y `XWayland`. En Wayland nativo aparece un aviso amarillo
  (otros programas pueden registrar las teclas, manejar la app y, en GNOME, grabar la
  pantalla); en X11 o XWayland, tres (capturas de pantalla, registradores de teclas y
  entrada sintética) recomendando Wayland nativo.
- **Textos neutros y carpeta de exportación (`app/mod.rs`, `auto_lock.rs`):** fuera de macOS
  los textos hablan de «Papelera», «gestor de archivos», «equipo» y «copias de seguridad
  externas» en lugar de «Mac», «Finder» o «Time Machine». `export_dir()` resuelve en
  Linux `XDG_DOCUMENTS_DIR` → `~/.config/user-dirs.dirs` → `~/Documentos` →
  `~/Documents` → `$HOME`.

### Portapapeles protegido (`crates/notes-app/src/clipboard.rs`)

El portapapeles de Linux funciona en Rust puro sobre los sockets nativos (sin lanzar
`wl-copy` ni `xclip`, y sin escribir archivos temporales):

- **Nunca escribe en `PRIMARY`:** solo usa la selección `CLIPBOARD`. Además se auditó el
  código fuente de `gpui-pre-0.3.15`, `gpui-pre-linux-0.3.15`, `gpui-base-0.12.0`,
  `gpui-component-0.12.0` y `gpui-kit-0.12.0`: aunque `gpui-pre-linux` define las
  primitivas de `PRIMARY`, ningún componente de GPUI ni de `gpui-kit` llama nunca a
  `write_to_primary` al seleccionar texto, y `app/mod.rs` intercepta `Copy` y `Cut` en la
  raíz de la ventana.
- **Marca confidencial y borrado seguro:** ofrece los tipos MIME
  `text/plain;charset=utf-8`, `UTF8_STRING`, `text/plain` y
  `x-kde-passwordManagerHint` con contenido `secret` (reconocido por Klipper en KDE y
  otros gestores de historial compatibles). El contenido se guarda en memoria en
  `Zeroizing<Vec<u8>>` y se borra al cumplirse el minuto, al bloquear, al sobrescribir,
  cuando otra app toma el portapapeles o al cerrar la app (sin ceder nunca el contenido
  a `CLIPBOARD_MANAGER`).
- **Cuatro backends en cascada** desde un hilo dedicado con `poll` + `eventfd` y tiempos
  acotados para no colgarse al cerrar:
  1. `ext_data_control_manager_v1` (KDE Plasma 6.3 / KWin 6.3, Niri, COSMIC): no necesita
     foco.
  2. `zwlr_data_control_manager_v1` (wlroots 0.18 / Sway 1.10): no necesita foco.
  3. `wl_data_device` estándar (GNOME 48 / Mutter 48 y Weston, que no implementan
     `data-control`): crea una superficie auxiliar transparente 1×1 en memoria RAM
     (`memfd_create`) con `app_id = "io.github.pipais.notes"`, espera el serial de
     `wl_keyboard::Enter` (límite de 450 ms), registra `set_selection` y destruye de
     inmediato la superficie auxiliar manteniendo vivo `wl_data_source`. Al limpiar
     (`clear_if_unchanged`), basta destruir nuestro `wl_data_source` sin pedir foco y
     sin tocar el portapapeles si otra app copió algo después.
  4. X11 (`x11rb` `RustConnection`): para sesiones X11 (o respaldo si Wayland no obtiene
     foco y existe `DISPLAY`), con `TIMESTAMP` real del servidor, `TARGETS`, protocolo
     ICCCM `INCR` para copias grandes y `SetSelectionOwner(NONE, CLIPBOARD, own_ts)`
     atómico al limpiar.

### Bloqueo al suspender, bloquear pantalla o cambiar de usuario (`crates/notes-app/src/system_lock.rs`)

Un hilo dedicado (`notes-system-lock`) con `smol::LocalExecutor` y `zbus 5` (`async-io`)
escucha los eventos del sistema y se degrada en silencio si D-Bus no está disponible
(manteniendo el autobloqueo por inactividad medido con `CLOCK_BOOTTIME`, que cuenta el
tiempo dormido):

- **Bus del sistema (`org.freedesktop.login1`):**
  - Se suscribe a `PrepareForSleep(bool)` y adquiere un inhibidor de tipo `delay`
    (`Inhibit("sleep", "notes", "Bloquear el baúl antes de suspender", "delay")`). Al
    recibir `PrepareForSleep(true)`, envía `Reason::Sleep`, espera 500 ms para que la
    interfaz guarde, bloquee el baúl y limpie el portapapeles (muy por debajo del límite
    de 5 s de `InhibitDelayMaxSec` en `logind`), suelta el inhibidor y vuelve a tomarlo
    al despertar (`PrepareForSleep(false)`).
  - Resuelve la sesión gráfica activa en cadena (`GetSessionByPID` → `XDG_SESSION_ID` →
    `GetSession("auto")` → `GetUser(uid)` + `User.Display`), necesario en Debian 13
    porque las apps lanzadas bajo `systemd --user` pueden quedar fuera de
    `session-*.scope`. Escucha `Session.Lock` (`Reason::ScreenLocked`) y cambios en
    `Active == false` (`Reason::SessionSwitched`) y `LockedHint == true`
    (`Reason::ScreenLocked`).
  - **Defensa contra señales falsificadas:** en Debian 13, `/usr/share/dbus-1/system.conf`
    permite a cualquier proceso local emitir señales arbitrarias en el bus del sistema.
    Todas las reglas de suscripción fijan `.sender("org.freedesktop.login1")` y además
    `is_from_login1()` verifica el remitente real frente a
    `org.freedesktop.DBus.GetNameOwner("org.freedesktop.login1")` al recibir el mensaje
    (lo que bloquea también señales *unicast* dirigidas a nuestro nombre único). Así un
    programa sin privilegios no puede falsificar `PrepareForSleep(true)` para hacernos
    soltar el inhibidor de suspensión.
- **Bus de sesión:** escucha `ActiveChanged(bool)` en `org.gnome.ScreenSaver` y
  `org.freedesktop.ScreenSaver` sin fijar una ruta concreta (cubre tanto
  `/org/freedesktop/ScreenSaver` como `/ScreenSaver` en KDE Plasma 6).

## 5. Empaquetado `.deb` y flujo de release

### Archivos en `crates/notes-app/linux/`

- `io.github.pipais.notes.desktop`: lanzador FreeDesktop (`Exec=/usr/bin/notes`,
  `Icon=io.github.pipais.notes`, `StartupWMClass=io.github.pipais.notes`,
  `Categories=Utility;Office;`).
- `control.in`: plantilla de `DEBIAN/control` (`Section: utils`, `Priority: optional`,
  descripción en español, `Depends:` y `Recommends: xdg-desktop-portal`).
- `licencias-terceros.hbs`: plantilla de `cargo-about` para `/usr/share/doc/notes/copyright`.
- `notes.1`: página de manual en español.

### Script `scripts/empaquetar-debian.sh`

Produce `target/release/notes_<VERSION>_<ARCH>.deb` (respetando `CARGO_TARGET_DIR`) para
la arquitectura de la máquina (`dpkg --print-architecture`: `amd64` o `arm64`):

1. Lee la versión de `cargo-about` fijada en `scripts/empaquetar-macos.sh` (`0.9.3`) y
   comprueba que estén instaladas las herramientas (`dpkg`, `dpkg-deb`,
   `dpkg-shlibdeps`, `desktop-file-validate`, `strip` y `python3-pil` o `magick`/`convert`).
2. Valida `io.github.pipais.notes.desktop` con `desktop-file-validate`.
3. Compila `cargo build --release --locked -p notes-app` y elimina los símbolos de
   depuración del binario en el directorio temporal (`strip`).
4. Genera los 7 iconos PNG (`16`, `32`, `48`, `64`, `128`, `256`, `512` px) a partir de
   `crates/notes-app/macos/icono-1024.png`.
5. Genera `/usr/share/doc/notes/copyright` concatenando `LICENSE` y la salida de
   `cargo about generate --offline --locked --target <target-linux>`, limpiando con
   `sed` las marcas de plantilla SPDX (necesario por ejemplo con `notify 9.0.0`, CC0-1.0)
   y fallando si faltan `Usada por:` o `Lucide Icons and Contributors`.
6. Calcula las dependencias de librerías enlazadas mediante `dpkg-shlibdeps` y añade sin
   duplicados las librerías que GPUI carga dinámicamente con `dlopen()` y que
   `dpkg-shlibdeps` no ve: `libvulkan1`, `libwayland-client0`, `libwayland-cursor0`,
   `libwayland-egl1`, `libxcb1`, `libxkbcommon0`, `libxkbcommon-x11-0` y
   `mesa-vulkan-drivers | vulkan-icd`.
7. Genera `changelog.gz` y `DEBIAN/md5sums`, construye el `.deb` con
   `dpkg-deb --root-owner-group --build` y ejecuta `lintian --tag-display-limit 0` si
   está disponible.

### Licencias de dependencias en Linux (`about.toml` y `ci.yml`)

La auditoría con `cargo-about 0.9.3` sobre `x86_64-unknown-linux-gnu` y
`aarch64-unknown-linux-gnu` pasa con 0 errores y 0 avisos usando la misma lista de
licencias aceptadas que macOS (ninguna dependencia GPL ni LGPL). `about.toml` conserva
sus `targets` de macOS para que `scripts/empaquetar-macos.sh` no cambie; Linux pasa
`--target` explícitamente. En `.github/workflows/ci.yml`, el job `licencias` valida
tanto macOS como ambos objetivos Linux en cada PR, y el job `linux` valida el `.desktop`
e instala `dbus-daemon` para los tests de `system_lock`.

### Flujo de release (`.github/workflows/release.yml`)

Al subir una etiqueta `vX.Y.Z` (o al lanzar el flujo a mano con `workflow_dispatch`):

- El job `macos` sigue generando `notes-X.Y.Z-macos-universal.zip`, su `.sha256` y su
  atestación.
- La matriz `debian` corre en `ubuntu-latest` (`amd64`) y `ubuntu-24.04-arm` (`arm64`):
  1. Compila, pasa los tests (`cargo test --workspace --locked`) y ejecuta
     `./scripts/empaquetar-debian.sh` dentro de `docker run --rm debian:trixie`, para
     enlazar exactamente con Debian 13 mientras `checkout`, `attest-build-provenance` y
     `upload-artifact` corren directamente en el runner de GitHub.
  2. Abre un **segundo contenedor limpio** `debian:trixie` y comprueba
     `apt-get install -y`, `ldd /usr/bin/notes`, los 7 iconos, `.desktop`, `notes.1.gz`,
     `changelog.gz` y `copyright`.
  3. Calcula el `.sha256` y firma la atestación de procedencia de cada `.deb`.
- El job `publicar` (solo en etiquetas `v*`) descarga los tres artefactos, verifica los
  tres `.sha256` y publica la release con los 6 archivos (`.zip`, dos `.deb` y sus tres
  `.sha256`) usando `.github/release-notes.md`. Todas las acciones del flujo son
  exclusivamente `actions/*` fijadas por commit SHA.

## 6. Verificación y pruebas de ataque realizadas

Todas las pruebas siguientes se ejecutaron sobre la integración completa de los cambios
en **Debian GNU/Linux 13.8 (Trixie)** (VM `notes-debian`, `aarch64`, kernel
`7.2.12-orbstack`, Rust `1.100.1`) y contenedores limpios `debian:trixie` (`arm64` y
`amd64`), además de comprobar la no regresión en macOS.

### Calidad de código, auditoría y tests unitarios

- **Debian 13 (`notes-debian`):**
  - `cargo fmt --all -- --check`: correcto.
  - `cargo clippy --workspace --all-targets --locked -- -D warnings`: correcto (0 avisos).
  - `cargo audit --deny unsound --deny yanked`: salida 0 (sin vulnerabilidades ni crates
    `unsound`/`yanked`; solo 8 avisos informativos `unmaintained` de dependencias
    indirectas: `chrono`, `instant`, `paste`, `rustls-pemfile`, `ttf-parser`,
    `zbus_names 4.3.5`, `zvariant 5.15.1`, `zvariant_derive 5.15.1`).
  - `cargo test --workspace --locked`: 55/55 en `notes-app` y 59/59 en `notes-core`.
  - `desktop-file-validate crates/notes-app/linux/io.github.pipais.notes.desktop`: salida 0.
- **macOS (no regresión):** `fmt`, `clippy -D warnings`, `cargo test --workspace --locked`
  (53/53 en `notes-app`, 59/59 en `notes-core`) y `cargo-about 0.9.3` (macOS y Linux)
  en verde.

### Ataque a la memoria del proceso (`PR_SET_DUMPABLE=0` y `RLIMIT_CORE=0`)

Probado contra `notes` en marcha bajo el **mismo usuario sin privilegios** (`uid 501`)
e incluso con `/proc/sys/kernel/yama/ptrace_scope = 0`:

```sh
grep -i "Max core file size" /proc/$PID/limits
# Max core file size        0                    0                    bytes

ls -ld /proc/$PID/mem /proc/$PID/maps
# -rw------- 1 root root ... /proc/$PID/mem
# -r--r--r-- 1 root root ... /proc/$PID/maps

head -c 16 /proc/$PID/mem       # Permission denied (salida 1)
head -n 2 /proc/$PID/maps       # Permission denied (salida 1)
strace -p $PID -e trace=none    # strace: attach: ptrace(PTRACE_SEIZE, ...): Operation not permitted (salida 1)
gdb -batch -ex "attach $PID"    # ptrace: Operation not permitted. (salida 1)
```

**Inmunidad en build release:** al lanzar el binario de producción con
`NOTES_ALLOW_DEBUGGER=1 NOTES_ALLOW_ACCESSIBILITY=1 NOTES_ALLOW_CAPTURE=1 NOTES_ALLOW_SYNTHETIC_INPUT=1`,
se confirmó que todas esas variables se ignoran (`Max core file size = 0`, `root:root`
en `/proc/$PID/mem`, `strace` rechazado con `Operation not permitted` y 0 elementos en
AT-SPI2).

### Ataque por accesibilidad (AT-SPI2)

Probado bajo `dbus-run-session` con `/usr/libexec/at-spi-bus-launcher --launch-immediately`,
`org.a11y.Status.IsEnabled=true`, `ScreenReaderEnabled=true` y consulta desde Python con
`python3-gi` (`Atspi.get_desktop(0)`):

- **Por defecto (`notes` normal):** `AT-SPI2 desktop child count: 0` (ninguna ventana ni
  campo expuesto).
- **Control positivo (build debug con `NOTES_ALLOW_ACCESSIBILITY=1`):**
  `AT-SPI2 desktop child count: 1` (`application: 'notes'` → `frame: 'notes'` → 5
  controles visibles, incluidos `entry: 'Nombre del baúl'`, campo de contraseña y
  botones). Confirma que `Application::new_inaccessible` desactiva de verdad
  `accesskit_unix::Adapter` en Linux.
- **Build release con `NOTES_ALLOW_ACCESSIBILITY=1`:** `AT-SPI2 desktop child count: 0`.

### Wayland nativo, bloqueo de caída a XWayland y X11

- **Wayland nativo (`sway` 1.10.1 headless + `lavapipe`, `xwayland disable`):**
  `swaymsg -t get_tree` muestra la ventana nativa
  `{'name': 'notes', 'app_id': 'io.github.pipais.notes', 'shell': 'xdg_shell'}` sin
  errores.
- **Prueba anti-XWayland:** al arrancar con `WAYLAND_DISPLAY=wayland-broken DISPLAY=:99`
  (con un servidor `Xvfb :99` activo), el binario termina con código 101
  (`failed to connect to Wayland compositor`) en lugar de caer a X11/XWayland.
- **X11 puro (`WAYLAND_DISPLAY` sin definir, `DISPLAY=:99` en `Xvfb`):** abre ventana
  X11; los tests unitarios de `capture`, `secure_input` y `synthetic_input` verifican
  los 3 avisos amarillos en X11/XWayland y 1 en Wayland nativo.

### Portapapeles protegido

Test `linux_live_clipboard_end_to_end` ejecutado tanto en **Wayland en vivo** (`sway`
headless con `zwlr_data_control_manager_v1` y `DISPLAY` sin definir) como en **X11 en
vivo** (`xvfb-run` con `WAYLAND_DISPLAY` sin definir):

- Copia texto UTF-8 en `CLIPBOARD` ofreciendo `x-kde-passwordManagerHint` con valor
  `secret`.
- Deja la selección `PRIMARY` sin tocar.
- `clear_if_unchanged` limpia el portapapeles si sigue teniendo nuestra copia, no pisa
  una copia externa posterior (`wl-copy` / `xclip`) y tampoco pisa una copia propia más
  reciente (copiar `A` → copiar `B` → `clear_if_unchanged(A)` conserva `B`, y
  `clear_if_unchanged(B)` limpia `B`).
- Maneja copias grandes (>150 KiB por tubería en Wayland y >400 KiB mediante ICCCM
  `INCR` en X11) sin bloquear ni perder datos.

### Bloqueo por D-Bus y ataque de suplantación de señales

Test `linux_dbus_watchers_receive_login1_and_screensaver_signals` contra un
`dbus-daemon` privado:

- Comprobó la adquisición del inhibidor `delay`, el envío de `Reason::Sleep` y la espera
  de 500 ms antes de soltarlo en `PrepareForSleep(true)`, la readquisición en
  `PrepareForSleep(false)`, `Session.Lock`, `PropertiesChanged(Active=false)`,
  `org.gnome.ScreenSaver.ActiveChanged(true)` y
  `org.freedesktop.ScreenSaver.ActiveChanged(true)` en `/ScreenSaver`.
- **Ataque de suplantación:** un segundo cliente sin privilegios (sin poseer el nombre
  `org.freedesktop.login1`) envió señales falsificadas de `PrepareForSleep(true)` (tanto
  *broadcast* como *unicast* directo), `Session.Lock` y `PropertiesChanged(Active=false)`.
  Todas fueron ignoradas y el inhibidor de suspensión siguió abierto.

### GNOME 48 y KDE Plasma 6.3: ataques desde un programa de la sesión

Con los escritorios reales de Debian 13 sin pantalla en la VM, cada uno en su propia
sesión de D-Bus y un `XDG_RUNTIME_DIR` temporal:

- **GNOME 48.7:** `gnome-shell --headless --wayland --no-x11 --virtual-monitor 1280x800`
  bajo `dbus-run-session`, en modo normal (sin `--unsafe-mode`: `org.gnome.Shell.Eval`
  responde `false` y `org.gnome.Shell.Screenshot` se niega). Para pantallas, PipeWire en
  la misma sesión.
- **KDE Plasma 6.3.6:** `kwin_wayland --virtual --width 1280 --height 800 --no-lockscreen`
  con `kwin-common` instalado (trae los complementos que instala un escritorio Plasma:
  `eis.so`, `screencast.so`…) y sin `KWIN_WAYLAND_NO_PERMISSION_CHECKS`, que desactivaría
  las comprobaciones de KWin con solo estar definida.

El atacante es un script de Python (`dbus-python`) o un programa en C (libei) sin
permisos especiales, lanzado en la misma sesión, como lo haría un agente de IA:

| Prueba | GNOME 48 | KDE Plasma 6.3 |
|---|---|---|
| Escuchar el teclado (`org.freedesktop.a11y.KeyboardMonitor.WatchKeyboard`) sin más | Denegado | Denegado («Only screen readers are allowed…») |
| Lo mismo tras quedarse el nombre `org.gnome.Orca.KeyboardMonitor` | **Permitido**: recibió las 6 pulsaciones de prueba | **Permitido**: recibió las 6 |
| Seguir escuchando tras soltar ese nombre y quedárselo otro proceso | **Sí** | **Sí** |
| Teclado y ratón virtuales | **Permitido** sin diálogo (`org.gnome.Mutter.RemoteDesktop`, indicador naranja) | **Permitido** sin diálogo (`org.kde.KWin.EIS.RemoteDesktop.connectToEIS` da un descriptor de libei) |
| Grabar la pantalla | **Permitido** sin diálogo: `org.gnome.Mutter.ScreenCast` abrió un flujo de PipeWire con el monitor (indicador naranja) | Sin comprobar: KWin no ofrece `org.kde.KWin.ScreenShot2` sin aceleración gráfica |

Ataque completo en KDE: con `notes` abierta sobre una copia de `tests/fixtures/v4.vault`,
el programa de libei tecleó la contraseña e Intro, Ctrl+N, un título, Ctrl+A y Ctrl+C, y
`wl-paste` (por `zwlr_data_control_manager_v1`) leyó `secreto-kde` del portapapeles. En
GNOME, el teclado virtual de `org.gnome.Mutter.RemoteDesktop` desbloqueó el baúl y
escribió en la búsqueda de la misma forma.

`notes` no puede defenderse desde dentro: los eventos inyectados llegan a la ventana
como los reales, no hay API para saber quién escucha el teclado, y que la app se quedara
el nombre de Orca no echaría a quien ya escucha. Por eso la app avisa siempre en Linux
y el README trata Debian 13 como versión preliminar.

### Papelera FreeDesktop

Probado en `trash.rs`: creación de directorios `0700` y `.trashinfo` atómico `0600`,
codificación porcentual de espacios y tildes en `Path=`, `DeletionDate` en hora local,
colisiones con sufijos numéricos, conservación de huérfanos, movimiento de carpetas
`<baúl>.adjuntos`, rutas inexistentes y respaldo `EXDEV`.

### Paquetes `.deb` en contenedores Debian 13 limpios (`arm64` y `amd64`)

Ambos paquetes se compilaron con `./scripts/empaquetar-debian.sh` y se instalaron en
contenedores `debian:trixie` nuevos con `apt-get install -y`:

- **`notes_0.1.0_arm64.deb`** (8.762.508 bytes, `Installed-Size: 31952` KiB) y
  **`notes_0.1.0_amd64.deb`** (10.033.444 bytes, `Installed-Size: 36356` KiB).
- **`Depends:`** resuelto en ambos:
  `libc6 (>= 2.39), libgcc-s1 (>= 4.2), libxcb1 (>= 1.12), libxkbcommon-x11-0 (>= 0.5.0), libxkbcommon0 (>= 0.5.0), libvulkan1, libwayland-client0, libwayland-cursor0, libwayland-egl1, mesa-vulkan-drivers | vulkan-icd`,
  con `Recommends: xdg-desktop-portal`.
- **`lintian`:** 0 avisos en ambas arquitecturas; la única etiqueta es la esperada
  `E: notes: copyright-file-contains-full-apache-2-license` (intencional: `copyright`
  incluye íntegros los avisos de las librerías Rust enlazadas estáticamente).
- **Instalación limpia:** `apt-get install -y` terminó con código 0; `ldd /usr/bin/notes`
  tuvo 0 librerías faltantes; verificados `/usr/bin/notes`, `.desktop`, los 7 iconos
  `hicolor`, `notes.1.gz`, `changelog.gz` y `/usr/share/doc/notes/copyright` (`MIT License`,
  `Usada por:`, `Lucide Icons and Contributors`).

## 7. Qué quedó verificado aquí y qué conviene probar en un escritorio real

OrbStack y Docker permitieron verificar en Debian 13 real el núcleo de seguridad
(`PR_SET_DUMPABLE=0`, `RLIMIT_CORE=0`, AT-SPI2, Wayland `xdg_shell` + `app_id`, rechazo
de XWayland, portapapeles sobre `zwlr_data_control_manager_v1` y X11, D-Bus `login1` +
antisuplantación, papelera FreeDesktop y empaquetado/instalación `.deb` `arm64`/`amd64`),
y los ataques del escritorio del apartado 6 en GNOME 48 y KDE Plasma 6.3 sin pantalla.
También se comprobó copiar en los dos: en GNOME con el backend `wl_data_device` (la
superficie auxiliar de 1×1 recibe el foco y el portapapeles queda con la copia), y en
KDE sobre `zwlr_data_control_manager_v1`, con `x-kde-passwordManagerHint` entre los
tipos ofrecidos.

Quedan para una pasada manual en un **escritorio Debian 13 real** (equipo físico o
máquina virtual con escritorio gráfico como UTM):

- **Klipper (KDE):** confirmar que respeta `x-kde-passwordManagerHint=secret` y no guarda
  la copia en el historial.
- **Eventos reales de escritorio:** suspensión del equipo, bloqueo de pantalla (GNOME sin
  pantalla no ofrece `org.gnome.ScreenSaver`), cambio de usuario y diálogos de archivo
  por `xdg-desktop-portal`.
- **Capturas en KDE:** si `org.kde.KWin.ScreenShot2` o `zkde_screencast_unstable_v1` se
  pueden usar sin diálogo desde un programa cualquiera con aceleración gráfica.

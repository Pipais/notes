# TODO

Lista de trabajo de `notes`. Al terminar algo, bórralo de aquí en el mismo commit.

**De momento solo trabajamos en la versión de macOS**, para simplificar. Lo de Windows
y Linux queda al final, en "Más adelante" (hay estudios de viabilidad para ambos).

## Publicar

En este orden, para que la primera release ya salga con atestación de procedencia (GitHub
solo las da en repositorios públicos y no se pueden añadir a una release ya hecha):

1. **Revisar antes de abrirlo:** el README como portada del proyecto. Ya está revisado
   que no hay nada privado en el historial, las ramas, los PR ni sus comentarios; están
   las licencias, `SECURITY.md`, las reglas de `main` y de las etiquetas `v*`, y Actions
   solo admite acciones de GitHub fijadas por commit.
2. **Pasar el repositorio a público** (GitHub → Settings → General → Danger Zone).
3. **Ajustes que GitHub solo deja activar en repositorios públicos:**
   - Aviso privado de vulnerabilidades (Settings → Advanced Security → Private
     vulnerability reporting), que es la vía que indica `SECURITY.md`.
   - Pedir aprobación antes de lanzar flujos en PR de cualquier colaborador externo
     (Settings → Actions → General → "Require approval for all external contributors").
   - Escaneo de secretos con protección al subir, y alertas de Dependabot.
4. **Avisos de licencia de las dependencias:** las licencias MIT, Apache-2.0, BSD y
   demás de las librerías que van dentro del binario obligan a incluir sus avisos al
   distribuirlo. Generarlos en el flujo de releases (p. ej. con `cargo about`) y meterlos
   en `notes.app` (`Contents/Resources`). Ninguna dependencia obliga a usar GPL: las que
   la ofrecen tienen alternativa permisiva, y las MPL-2.0 se usan sin modificar.
5. **Probar el flujo sin publicar:** Actions → Release → "Run workflow"
   (`gh workflow run release.yml`) y descargar el .zip del artefacto para comprobarlo.
6. **Publicar la `v0.1.0`:** `git tag v0.1.0 && git push origin v0.1.0` (ver "Publicar
   una release" en `AGENTS.md`) y comprobar la descarga con
   `gh attestation verify … --repo Pipais/notes`.

## A largo plazo

- **Diccionario en español para el medidor de contraseñas.** zxcvbn solo trae
  diccionarios en inglés y valora de más las frases en español ("gato azul mesa" sale
  "muy buena"). Habría que añadir una lista de palabras frecuentes en español (unas
  10.000, con licencia compatible) como diccionario propio.

- **VoiceOver sin exponer las notas.** La app se crea sin accesibilidad para que otros
  programas no lean el contenido, así que los lectores de pantalla no pueden usarla.
  Para recuperarlos sin abrir la puerta, gpui-kit tendría que permitir publicar los
  controles sin el texto de los campos (hoy solo lo oculta en los de contraseña).

- **Subcarpetas.** El formato ya guarda la carpeta madre (siempre vacía de momento),
  así que no hace falta otra versión del formato para añadirlas.
- **Editor propio.** Hoy el título y el cuerpo son dos campos pegados que parecen una
  sola hoja, porque el editor de gpui-kit usa la misma altura para todas las líneas y
  no permite un título más grande dentro del mismo campo. Con un editor propio sobre
  GPUI, la nota sería un único texto con estilos por línea (títulos, negrita, listas)
  y se podría seleccionar todo de una vez. Es mucho trabajo: días, y código que
  mantener. Pista: el `Textarea` de gpui-kit sí admite decoraciones de texto (negrita,
  colores) aunque no tamaños distintos.

## A muy largo plazo: abrir sin escribir la contraseña

La condición es que la llave no quede en ningún archivo: lo que la app pudiera leer sin
ti, también lo leería un agente. La contraseña sigue siendo siempre la llave de
respaldo. Antes de empezar, explicar en el README qué protege y qué cuesta.

- **Firmar las releases con Developer ID y notarizarlas.** Con la misma cuenta de
  desarrollador de Apple que pide Touch ID: así macOS no avisa al abrir la `notes.app`
  descargada. Se haría en `.github/workflows/release.yml`, con el certificado y las
  credenciales de notarización como secretos del repositorio, sin quitar el runtime
  endurecido.
- **Touch ID con el llavero de macOS.** La primera vez se abre con la contraseña y la
  clave del baúl se guarda en el llavero protegida con Touch ID
  (`SecAccessControl` con `biometryCurrentSet`); después basta el dedo. Tras reiniciar
  o cambiar las huellas vuelve a pedir la contraseña. macOS solo da la clave a la app
  firmada y con el dedo puesto, así que un agente no la consigue. Requisitos: cuenta
  de desarrollador de Apple (99 $/año), firmar `notes.app` con ella (hoy se firma ad
  hoc con `scripts/empaquetar-macos.sh`) y el permiso del llavero (`keychain-access-groups`, con perfil de
  aprovisionamiento). Riesgo: que el usuario ponga el dedo en un aviso que no pidió.
  Ojo: un aviso de Touch ID sin llavero (solo `LAContext`) no protege nada.
- **Llave física (YubiKey o similar).** Abrir tocando la llave: la app le pide un
  secreto (`hmac-secret` de FIDO2) que solo la llave sabe calcular y con él descifra
  la clave del baúl. No necesita cuenta de Apple; sí hablar con la llave por USB y
  conviene registrar dos llaves por si se pierde una. Probablemente cambie el formato
  del baúl (otra ranura para la clave): ver la regla 5 de `AGENTS.md`.

Descartadas por ahora: las passkeys (están pensadas para webs; para cifrar hace falta
la extensión PRF, un dominio propio y la misma cuenta de Apple, y no aportan nada sobre
Touch ID en un solo Mac) y el gestor de contraseñas (copiar la contraseña la deja en el
portapapeles, donde un agente puede leerla, y su línea de comandos también la podría
usar el agente).

## Más adelante: Windows

Estudio de viabilidad (diciembre de 2026): **se puede, pero protegería menos que en macOS**
y hace falta un Windows real (PC o máquina virtual) para probar cada protección
atacándola, como se ha hecho en Mac.

- **Estado:** la interfaz (GPUI) ya funciona en Windows (es la de Zed) y el núcleo es Rust
  sin nada de plataforma. Del código propio de Windows solo están la exclusión de
  capturas (`capture.rs`) y la ruta del baúl (`paths.rs`). No se puede compilar para
  Windows desde un Mac: GPUI necesita el compilador de recursos de Windows (`llvm-rc`).
- **Fase 1, compilar en GitHub Actions** con `windows-latest` (`cargo check` y tests) para
  ver qué falla. En repositorio privado, los minutos de Windows cuentan el doble.
- **Fase 2, versión básica:** atajos con Ctrl en vez de ⌘ (y mostrarlos como "Ctrl+N";
  fn⌃↑ es Ctrl+RePág), textos que nombran el Mac ("Papelera del Mac", "Finder",
  "suspender el Mac"), comprobar `%APPDATA%\notes` y los permisos de los archivos (hoy
  0600 solo en Unix).
- **Fase 3, protecciones viables:**
  - Capturas: comprobar `WDA_EXCLUDEFROMCAPTURE` (Windows 10 2004+), también con Recall.
  - Accesibilidad: comprobar con Inspect / Accessibility Insights que no se publica el
    texto (UI Automation).
  - Portapapeles: formatos `ExcludeClipboardContentFromMonitorProcessing`,
    `CanIncludeInClipboardHistory` = 0 y `CanUploadToCloudClipboard` = 0, y borrado al
    minuto con `GetClipboardSequenceNumber`.
  - Bloquear al suspender o bloquear la sesión: `WTSRegisterSessionNotification` y
    `WM_POWERBROADCAST` (ventana de mensajes propia o subclase de la de GPUI). Reloj del
    autobloqueo con `GetTickCount64`, que cuenta el tiempo suspendido.
  - Eliminar un baúl a la Papelera de reciclaje (`SHFileOperationW` con
    `FOF_ALLOWUNDO`).
  - Sin volcados de memoria (Informe de errores de Windows).
- **Fase 4, lo difícil (parcial):**
  - **Memoria del proceso:** en Windows cualquier programa del mismo usuario puede
    leerla por defecto. Mitigaciones: DACL del proceso que niegue `PROCESS_VM_READ`,
    `PROCESS_VM_WRITE` y `PROCESS_CREATE_THREAD` (con un ACE "OWNER RIGHTS" para que el
    usuario no pueda devolvérselos), y políticas de mitigación contra inyección (solo
    DLL firmadas por Microsoft, sin código dinámico, `SetDefaultDllDirectories`). No
    para a quien arranque `notes` él mismo como depurador ni a un administrador.
  - **Teclas y clics sintéticos:** `SendInput` llega a la ventana y `PostMessage` ni
    siquiera pasa por los ganchos. Posible: ganchos de bajo nivel (`LLKHF_INJECTED`) y
    entrada sin procesar (`WM_INPUT` con dispositivo nulo = inyectada), complejo y frágil.
  - **Registradores de teclas:** no hay equivalente a la entrada segura de macOS.
  - **Investigar el modo administrador:** con `notes` elevado, la integridad obligatoria
    de Windows impide que un programa normal le lea la memoria, le mande teclas o se
    enganche a él. Coste: aviso de Control de cuentas al abrirla; no sirve si el agente
    también es administrador. Comprobar si corta también a los registradores de teclas.
- **Fase 5, distribución:** .zip o instalador (MSIX/MSI) en el flujo de releases.
  Sin firma, SmartScreen avisa ("Windows protegió tu PC"): certificado de firma de
  código de pago, o el servicio de firma de Microsoft si lo ofrece a particulares en
  España (comprobar).
- **README:** una tabla de "Qué protege y qué no" para Windows, diciendo claramente en
  qué protege menos.

## Más adelante: Linux

Estudio de viabilidad (diciembre de 2026), centrado en **Fedora, Ubuntu y Debian**: **se
puede, y en Wayland (GNOME o KDE Plasma) protege mejor que Windows y se acerca a macOS**,
pero en X11 no hay protección real de pantalla ni de teclado. Hace falta probar cada
protección atacándola en máquinas virtuales o instalaciones reales, como se ha hecho en
Mac.

- **Distribuciones objetivo:**
  - **Fedora Workstation:** GNOME o KDE Plasma en Wayland puro, Mesa/Vulkan al día,
    `systemd-logind`, SELinux y Flatpak integrado. Es la mejor referencia para probar. En
    KDE, vigilar Klipper (historial de portapapeles activo por defecto).
  - **Ubuntu (24.04 LTS+):** GNOME en Wayland por defecto (algunos equipos con NVIDIA
    antigua caen a X11). Mejor `.deb` o Flatpak que Snap (suele dar problemas con Vulkan y
    los portales).
  - **Debian (12/13):** GNOME en Wayland por defecto, pero con `glibc` y Mesa más
    antiguas: para que un `.deb` sirva en Debian y Ubuntu a la vez hay que compilar sobre
    una base con `glibc` antigua o usar Flatpak.
- **Estado:** la interfaz (GPUI) ya funciona en Linux (requiere Vulkan, por hardware o
  `lavapipe`) y el núcleo es Rust sin nada de plataforma con archivos `0600`. Ya existen
  `hardening.rs` (`RLIMIT_CORE=0` y `PR_SET_DUMPABLE=0`), `paths.rs`
  (`$XDG_DATA_HOME/notes` con `0700`), el reloj `CLOCK_BOOTTIME` en `system_lock.rs` y la
  detección de Wayland/X11 en `capture.rs`.
- **Fase 1, compilar en GitHub Actions** con `ubuntu-latest` (`cargo check`, tests y
  `clippy`), instalando las librerías de sistema que pide GPUI (`libxkbcommon-dev`,
  `libwayland-dev`, `libvulkan-dev`, etc.).
- **Fase 2, versión básica:** atajos con Ctrl en vez de ⌘ y textos neutros sin nombrar el
  Mac (compartido con Windows), mandar baúles a la papelera de FreeDesktop
  (`~/.local/share/Trash` o portal `org.freedesktop.portal.Trash`), usar siempre Wayland
  nativo cuando exista `WAYLAND_DISPLAY` (sin caer a XWayland en silencio) y ajustar los
  avisos de `capture.rs`, `secure_input.rs` y `synthetic_input.rs` según la sesión sea
  Wayland o X11 (en X11, aviso claro de que no protege pantalla ni teclado).
- **Fase 3, protecciones en Wayland:**
  - **Memoria del proceso:** comprobar atacando que `PR_SET_DUMPABLE=0` y Yama impiden
    leer `/proc/<pid>/mem` o adjuntar `gdb`/`strace` desde el mismo usuario.
  - **Capturas, entrada sintética y registradores de teclas:** en GNOME y KDE sobre
    Wayland el compositor los bloquea por diseño salvo permiso interactivo por portal
    (`xdg-desktop-portal`) o pertenecer al grupo `input`; comprobar atacando que no pasan
    sin interacción.
  - **Accesibilidad:** comprobar con Accerciser / AT-SPI2 que
    `Application::new_inaccessible` no publica el texto (tampoco en diálogos de archivo).
  - **Portapapeles:** implementar `clipboard.rs` con borrado al minuto y al bloquear,
    marcarlo con `x-kde-passwordManagerHint` (`secret`) para que Klipper y gestores
    compatibles no lo guarden, y comprobar que GPUI no vuelca lo seleccionado en `PRIMARY`.
  - **Bloquear al suspender o bloquear la pantalla:** `systemd-logind` por D-Bus
    (`PrepareForSleep` con inhibidor `delay` para guardar antes de suspender, `Lock` y
    cambio de sesión) y señales de bloqueo de GNOME/KDE.
- **Fase 4, límites propios de Linux:**
  - **Entorno de arranque (`$HOME`):** no hay equivalente al runtime endurecido de macOS
    para binarios sin privilegios. Un agente con escritura en `$HOME` puede intentar
    inyectar `LD_PRELOAD`, sobrescribir el lanzador en `~/.local/share/applications/` o
    poner un proxy en `WAYLAND_DISPLAY`. Instalar el binario como root (`/usr/bin/notes` o
    Flatpak de sistema) evita al menos que pueda modificar el ejecutable.
  - **Sesiones X11 y permisos previos:** en X11 la app no puede impedir capturas,
    registradores ni entrada sintética. En Wayland, si el usuario pertenece al grupo
    `input` o concedió un permiso persistente de captura o escritorio remoto al agente,
    esas vías quedan abiertas.
  - **Swap sin cifrar:** `PR_SET_DUMPABLE=0` evita volcados tras un fallo, pero no impide
    que el kernel pagine memoria a una partición swap sin cifrar.
- **Fase 5, distribución:** `.deb` (Ubuntu y Debian), `.rpm` (Fedora) y/o Flatpak con
  archivo `.desktop` e icono desde el flujo de releases, con SHA-256 y atestación.
- **README:** una tabla de "Qué protege y qué no" para Linux (distinguiendo Wayland de X11
  y dejando claros los límites de `$HOME`/`LD_PRELOAD`).

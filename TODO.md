# TODO

Lista de trabajo de `notes`. Al terminar algo, bórralo de aquí en el mismo commit.

**Las plataformas activas son macOS y Debian 13 (Trixie).** Lo pendiente de Windows y
del resto de distribuciones Linux queda al final, en "Más adelante".

## Seguridad y fiabilidad

- **Evitar abrir el mismo baúl en dos instancias a la vez.** Usar un bloqueo de archivo
  (`flock` en Unix) sobre el `.vault` o un archivo de bloqueo junto a él, para que dos
  instancias de `notes` no puedan abrir el mismo baúl y pisarse los cambios en silencio.
- **Recuperación guiada desde `.bak`.** Si un baúl aparece dañado al abrirlo pero existe
  `<baúl>.bak` con cabecera válida, ofrecer probar o restaurar la copia desde la pantalla
  de bloqueo, en lugar de obligar a renombrar archivos a mano en el Finder.
- **Asegurar guardado y borrado de portapapeles al salir (`on_app_quit`).** Hoy `flush` y
  `clear_clipboard` solo corren en `window.on_window_should_close`: comprobar y cubrir
  también el cierre con ⌘Q o desde el Dock (`cx.on_app_quit`), para no perder un
  autoguardado pendiente ni dejar texto copiado.

## Uso diario

- **Pegar imágenes desde el portapapeles como adjunto (⌘V).** Leer los bytes de imagen del
  portapapeles directamente en memoria y cifrarlos como adjunto de la nota abierta, sin
  tocar el disco. Además de cómodo, evita guardar capturas en claro en el Escritorio solo
  para adjuntarlas y borrarlas después.
- **Buscar también en los nombres de los adjuntos.** Hoy `note_search.rs` solo busca en el
  título y el cuerpo; incluir los nombres de archivo de los adjuntos (sigue ocurriendo
  todo en memoria, sin índice en el disco).
- **Abrir archivos `.vault` con doble clic en el Finder.** Registrar
  `CFBundleDocumentTypes` en `crates/notes-app/macos/Info.plist` para abrir o importar
  copias cifradas y notas compartidas directamente desde el Finder.
- **Mostrar la versión instalada y las licencias dentro de la app.** Enseñar la versión
  (`CARGO_PKG_VERSION`) y el acceso a los avisos de licencia (p. ej. en el pie de Ajustes
  o en un panel «Acerca de notes»).
- **Avisar de que hay una versión nueva (desactivado por defecto).** Hoy la app no se
  conecta a nada: no lleva cliente HTTP ni TLS. Si se añade, que sea así:
  - Una opción en Ajustes («Buscar actualizaciones»), apagada hasta que el usuario la
    active. Con ella, una vez al día pregunta por HTTPS a la API de GitHub
    (`/repos/Pipais/notes/releases/latest`) si hay una versión mayor que
    `CARGO_PKG_VERSION`.
  - Si la hay, muestra «Hay una versión nueva (X.Y.Z)» con un botón que abre la página de
    la release. El enlace se construye con el número de versión, nunca se toma de la
    respuesta, para que una respuesta manipulada no pueda mandar a otro sitio.
  - Nunca descarga ni instala nada: el usuario actualiza a mano y comprueba el SHA-256 y
    la atestación, como en «Instalar». Nada de actualización automática mientras la app
    no esté notarizada: un actualizador que sustituye el binario es justo lo que
    atacaría alguien.
  - Coste: un cliente HTTPS con TLS (unas 20–30 crates más en `notes-app`, revisando sus
    licencias en `about.toml`), y GitHub ve la IP y que se usa `notes` una vez al día.
    Explicarlo en `docs/seguridad.md` y en el README («solo se conecta si lo activas»).

## Mantenimiento

- **Trocear `crates/notes-app/src/app.rs`.** Ya ronda las 4.800 líneas; dividirlo en
  módulos más pequeños (pantalla de bloqueo, barra lateral, editor, paneles de ajustes,
  baúl, compartir y atajos) antes de añadir subcarpetas o más vistas.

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

## A muy largo plazo

- **Probar en macOS anteriores (12–15) e Intel.** `Info.plist` declara macOS 12 como
  mínimo y la release se compila universal, pero de momento solo se ha probado en macOS 27
  con Apple Silicon. Comprobar que la interfaz y las protecciones funcionan en versiones
  anteriores de macOS y en un Mac con Intel (o subir el mínimo declarado si algo falla).

### Abrir sin escribir la contraseña

La condición es que la llave no quede en ningún archivo: lo que la app pudiera leer sin
ti, también lo leería un agente. La contraseña sigue siendo siempre la llave de
respaldo. Antes de empezar, explicar en `docs/seguridad.md` qué protege y qué cuesta.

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
  sin nada de plataforma; `.github/workflows/ci.yml` ya compila y pasa `clippy` y tests en
  `windows-latest` en cada PR. Del código propio de Windows solo están la exclusión de
  capturas (`capture.rs`) y la ruta del baúl (`paths.rs`). No se puede compilar para
  Windows desde un Mac: GPUI necesita el compilador de recursos de Windows (`llvm-rc`).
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

## Más adelante: Linux (remates en escritorio real y otras distribuciones)

El soporte para **Debian 13 (Trixie, `amd64` y `arm64`)** está implementado, probado en
OrbStack/Docker (también GNOME 48 y KDE Plasma 6.3 sin pantalla) y empaquetado como
`.deb` en releases, como **versión preliminar**: GNOME y KDE dejan a cualquier programa
de la sesión escuchar el teclado, manejar la app y (GNOME) grabar la pantalla (ver
`docs/debian.md`, apartado 6). Queda pendiente:

- **Avisar en privado a GNOME y KDE** de que cualquier programa de la sesión puede
  escuchar el teclado por `org.freedesktop.a11y.KeyboardMonitor` quedándose un momento
  el nombre `org.gnome.Orca.KeyboardMonitor` (y que sigue escuchando tras soltarlo).
- **Volver a evaluar Linux** cuando los escritorios restrinjan esas interfaces (o con un
  aislamiento que se pueda recomendar, p. ej. ejecutar los agentes con Flatpak o
  `bubblewrap` sin acceso al bus de sesión), y entonces quitar «preliminar».
- **Verificación final en escritorio Debian 13 real (GNOME 48 y KDE Plasma 6.3)** (equipo
  físico o máquina virtual con escritorio gráfico como UTM):
  - **KDE Plasma 6.3 (KWin 6.3):** confirmar que Klipper respeta
    `x-kde-passwordManagerHint=secret` sin guardar la entrada en su historial, y si
    `org.kde.KWin.ScreenShot2` deja capturar sin diálogo con aceleración gráfica.
  - **Eventos reales de escritorio y portales:** suspensión del equipo, bloqueo de
    pantalla, cambio de usuario y diálogos de archivo/portal (`xdg-desktop-portal`).
- **Otras distribuciones y formatos:**
  - **Fedora Workstation (`.rpm`):** probar en GNOME y KDE Plasma sobre Wayland puro con
    SELinux y empaquetar `.rpm` desde el flujo de releases.
  - **Ubuntu (24.04 LTS+):** comprobar compatibilidad del `.deb` (o base `glibc`) y
    comportamiento en equipos con Wayland / NVIDIA.
  - **Flatpak:** evaluar empaquetado Flatpak (revisando portales, Vulkan y acceso a
    `systemd-logind`/portapapeles dentro del sandbox).

# AGENTS.md

Guía para agentes de IA (y personas) que trabajen en este repositorio.

## Qué es `notes`

Una app de escritorio de notas (macOS, Windows, Linux) cuyo único propósito es que **un
programa con acceso a la máquina del usuario, como un agente de IA, no pueda leer las
notas**. Cada cambio de seguridad se evalúa contra ese objetivo. El modelo de amenazas
resumido está en el `README.md` ("Qué protege y qué no") y el porqué de cada protección,
en `docs/seguridad.md`; léelos antes de tocar `notes-core` o las protecciones. Si
añades o cambias una protección, explícala en `docs/seguridad.md` (qué protege, cómo,
qué cuesta y qué no cubre) y, si cambia lo que promete la app, en la tabla del README.

**Las plataformas activas son macOS y Debian 13 (Trixie, `amd64` y `arm64`).** No hace
falta implementar ni probar lo específico de Windows ni de otras distribuciones Linux
todavía, pero el código de Windows debe seguir compilando. La guía completa de Debian 13
está en `docs/debian.md`, y la lista de trabajo en `TODO.md`.

## Estructura

```
crates/notes-core/   Formato del baúl y cifrado. Sin interfaz ni código de plataforma.
  src/crypto.rs        Todas las primitivas (Argon2id, XChaCha20-Poly1305, RNG).
  src/format.rs        Formato binario del archivo (v6; lee de la v1 a la v5): cabecera, límites
                       de Argon2.
  src/codec.rs         Serialización en claro de ajustes, carpetas, notas y adjuntos (v1 a v6), con
                       relleno a 4 KiB. Desde la v6, ajustes ampliables con etiqueta (las
                       carpetas plegadas; los desconocidos se conservan al guardar).
  src/note.rs          `Note`, `Folder` y sus identificadores.
  src/attachment.rs    Adjuntos: cada uno en su archivo cifrado con su propia clave, en
                       `<baúl>.adjuntos`.
  src/vault.rs         API pública `Vault`, guardado atómico con `.bak`, cambio de
                       nombre del archivo sin sobrescribir nunca (`move_to`), copias
                       cifradas (`save_copy`), compartir una nota como baúl propio
                       (`share_note`) y comprobar un archivo sin contraseña (`check_file`).
  tests/fixtures/      Baúles reales de versiones anteriores del formato, para comprobar
                       que se siguen abriendo: `v1.vault` (contraseña `prueba-v1`),
                       `v2.vault` (`prueba-v2`), `v3.vault` (`prueba-v3`), `v4.vault`
                       (`prueba-v4`) y `v5.vault` (`prueba-v5`, con su adjunto dentro:
                       creado con `save_copy`). No los regeneres.
crates/notes-app/    App de escritorio con GPUI + gpui-kit. Binario: `notes`.
  dictionaries/        Diccionarios Hunspell comprimidos (`es_ES` y `en_US`) incrustados
                       en el binario, las 30.000 palabras más usadas en español para el
                       medidor de contraseñas (`frecuentes-es.txt`, de Google Books
                       Ngram) y sus licencias (`LICENSE-es.txt`, `LICENSE-en.txt`,
                       `LICENSE-frecuentes-es.txt`).
  macos/               `Info.plist` (con `CFBundleDocumentTypes` para `.vault`), icono
                       (1024 px) y plantilla de los avisos de licencia
                       (`licencias-terceros.hbs`) de `notes.app`.
  linux/               Lanzador FreeDesktop (`io.github.pipais.notes.desktop`), plantilla
                       de control Debian (`control.in`), plantilla de licencias para
                       `copyright` (`licencias-terceros.hbs`) y página de manual
                       (`notes.1`).
  src/about.rs         «Acerca de notes»: versión, licencia MIT incrustada y avisos de
                       terceros leídos del paquete instalado (`notes.app/Contents/Resources`
                       o `/usr/share/doc/notes/copyright`), cortados a 90 columnas.
  src/accessibility.rs La app se crea sin accesibilidad: otros programas no leen las
                       notas (ni en macOS ni por AT-SPI2 en Linux).
  src/app/             Interfaz principal dividida por áreas:
    mod.rs               Estado raíz (`NotesApp`, `Screen`, `Unlocked`), vista
                         desbloqueada, menú de Ajustes, portapapeles y cierre limpio.
    lock.rs              Pantalla de bloqueo, abrir/crear, recuperación desde `.bak` y
                         selector/importación de baúles.
    sidebar.rs           Barra lateral: árbol de carpetas y subcarpetas, notas,
                         papelera, filtro y arrastrar (notas y carpetas).
    editor.rs            Editor de la nota abierta, autoguardado, búsqueda en la nota y
                         papelera.
    undo.rs              «Deshacer» durante 10 s tras eliminar (papelera, carpetas y
                         borrar del todo, cuyos adjuntos se borran al acabar el plazo).
    attachments.rs       Adjuntos de la nota abierta y visor de imágenes.
    password.rs          Panel de cambio de contraseña del baúl.
    vault_panel.rs       Panel del baúl: renombrar, copia cifrada y eliminar.
    share.rs             Panel para compartir una nota como baúl cifrado o Markdown.
    import_panel.rs      Importar notas desde archivos/carpetas y resumen.
    shortcuts_panel.rs   Atajos de teclado globales y panel de configuración.
    quick_note.rs        Ventana de la nota rápida (atajo global): una nota nueva cada vez,
                         guardada mientras se escribe, con las mismas protecciones.
    about_panel.rs       Panel «Acerca de notes» (Ajustes y menú de macOS, también con el
                         baúl bloqueado); las licencias se pintan con `uniform_list`.
  src/attachments.rs   Adjuntos en la interfaz: leer archivos, clasificar/pegar imágenes
                       del portapapeles, nombres sin colisiones, tamaños y guardar una
                       copia sin cifrar.
  src/appearance.rs    Modo claro, oscuro o del sistema (`apariencia`) y temas visuales
                       (`tema`: Clásico, Liquid Glass y Papel).
  src/auto_lock.rs     Tiempos de autobloqueo que se pueden elegir (el elegido va dentro
                       del baúl, cifrado).
  src/assets.rs        Iconos: los de gpui-kit más los extra que pide la app.
  src/global_hotkey.rs Atajo en todo el sistema para la nota rápida (Carbon
                       `RegisterEventHotKey` en macOS; sin permisos ni escuchar el teclado).
  src/glass.rs         Vidrio líquido nativo en macOS (`NSGlassEffectView` en macOS 26+,
                       fallback a vibrancia en macOS 12–15).
  src/i18n.rs          Idioma de la interfaz (español o inglés, archivo `idioma`): `tr("es",
                       "en")`, `trf!` (con `format!`), `Text` para los avisos que se
                       guardan y los errores de `notes-core` en inglés (`vault_error`).
  src/hardening.rs     Sin volcados de memoria (`RLIMIT_CORE=0`), sin depurador
                       (`PT_DENY_ATTACH` en macOS, `PR_SET_DUMPABLE=0` en Linux).
  src/capture.rs       Excluir la ventana de capturas de pantalla y detectar Wayland,
                       X11 o XWayland en Linux por el `RawWindowHandle` real.
  src/dates.rs         Fechas de la lista ("hace 5 min", "ayer", "3 dic") y hora local
                       para `.trashinfo` en Linux.
  src/clipboard/       Portapapeles protegido con borrado al minuto: `mod.rs` (API y
                       lógica común), `macos.rs` (solo local y confidencial) y `linux/`
                       (`wayland.rs` y `x11.rs`, solo `CLIPBOARD` con
                       `x-kde-passwordManagerHint=secret`).
  src/password_strength.rs  Medidor de fuerza de la contraseña nueva (zxcvbn con las
                       palabras más usadas en español, sin premiar los separadores entre
                       palabras, con textos en español y niveles pensados para Argon2).
  src/import.rs        Importar notas de archivos Markdown o de texto (y de carpetas).
  src/markdown_editor/ Editor Markdown propio en GPUI con Live Preview:
    mod.rs               Fachada pública (`MarkdownEditor`, `MarkdownEditorEvent`).
    buffer.rs            Buffer único UTF-8 en `Zeroizing<String>`, historial reversible
                         borrable, IME/UTF-16, listas/bloques de código inteligentes,
                         acciones de formato y búsqueda `⌘F`.
    markdown.rs          Clasificación de bloques (incluidos bloques de código cercados),
                         estilos en línea, validación de enlaces seguros (`https`/`http`/
                         `mailto`) y proyección bidireccional Live Preview.
    view.rs              Entidad GPUI `MarkdownEditor`, estado agrupado, API pública,
                         modo «Ver Markdown sin formato», búsqueda y `Render`.
    layout.rs            Caché de layout moldeado en columna centrada (~740 px),
                         métricas de altura variable, `prepaint` y hit-testing.
    paint.rs             Pintado en canvas (bloques de código, selecciones, casillas,
                         cursor y barra de desplazamiento).
    input.rs             Teclado, ratón, arrastre con autoscroll, enlaces con
                         `⌘+clic`/`Ctrl+clic` e `EntityInputHandler` (IME).
    spell.rs             Corrector ortográfico en el editor y menú de sugerencias.
  src/note_search.rs   Buscar en todas las notas (título, cuerpo y nombres de adjuntos,
                       sin mayúsculas ni tildes) y el fragmento de texto o adjunto de cada
                       resultado.
  src/paths.rs         Ubicación del baúl por sistema operativo.
  src/share.rs         Compartir una nota: nombre de archivo y Markdown (el baúl cifrado
                       lo crea `Vault::share_note`).
  src/shortcuts.rs     Atajos de teclado (`⌘` en macOS, `Ctrl` en Linux/Windows) y el
                       archivo `atajos` donde se guardan.
  src/spellcheck.rs    Corrector ortográfico 100% en proceso (`spellbook` + diccionarios
                       `es_ES`/`en_US` incrustados), preferencia `ortografia` y palabras
                       ignoradas en memoria (`Zeroizing`).
  src/secure_input.rs  Entrada segura mientras la ventana está delante en macOS; en Linux
                       no hay protección posible y avisa siempre (GNOME y KDE dejan
                       escuchar el teclado y manejar la app).
  src/synthetic_input.rs  En macOS ignora teclas y clics sintéticos con el baúl abierto;
                       en Linux no puede distinguirlos (avisa `secure_input.rs`).
  src/trash.rs         Mandar un baúl eliminado a la Papelera (macOS y FreeDesktop Trash
                       v1.0 en Linux).
  src/updates.rs       Comprobación opcional de nuevas versiones en GitHub Releases
                       (apagada por defecto; HTTPS con TLS del sistema, sin descargas).
  src/system_lock/     Bloquear al suspender, bloquear la pantalla o cambiar de usuario
                       y reloj que cuenta el tiempo dormido: `mod.rs`, `macos.rs` y
                       `linux.rs` (D-Bus `systemd-logind`/ScreenSaver y `CLOCK_BOOTTIME`).
  src/vaults.rs        Varios baúles: los `*.vault` de la carpeta, nombres nuevos, el
                       último abierto (`ultimo-baul`), URLs `file://` locales del Finder,
                       detección de baúles ya existentes y añadir una copia (`import`).
scripts/
  empaquetar-macos.sh  Crea `notes.app` firmada con el runtime endurecido
                       (`--universal`: Apple Silicon e Intel; `--instalar`).
  empaquetar-debian.sh Crea `notes_<VERSION>_<ARCH>.deb` (`amd64`/`arm64`) para Debian 13
                       con iconos, `.desktop`, página de manual, `copyright` y
                       dependencias (`dpkg-shlibdeps` + librerías `dlopen`).
  palabras-frecuentes.py  Genera `dictionaries/frecuentes-es.txt` a partir de los
                       1-gramas en español de Google Books Ngram (CC BY 3.0).
  novedades.sh         Saca de `CHANGELOG.md` la sección de una versión (falla si no
                       está); el flujo de releases la pone en las notas de la release.
CHANGELOG.md         Novedades de cada versión, para usuarios y en español.
LICENSE              Licencia MIT.
about.toml           Licencias aceptadas en las dependencias (cargo-about).
SECURITY.md          Cómo avisar de un fallo de seguridad (en privado) y qué cuenta.
docs/
  seguridad.md         Cada protección en detalle (qué protege, cómo, qué cuesta y qué
                       no cubre) en macOS y Linux, y la criptografía.
  debian.md            Documentación completa de Debian 13 (requisitos, OrbStack/Docker,
                       decisiones en Linux, empaquetado `.deb` y pruebas de ataque).
  captura.png          Captura del README: baúl de prueba con notas inventadas.
.github/
  workflows/ci.yml     En cada PR y en `main`: formato, clippy, tests (macOS, Linux con
                       `desktop-file-validate` y `dbus-daemon`, y Windows) y comprobación
                       de licencias (`cargo-about` para macOS y Linux).
  workflows/audit.yml  En cada PR, en `main` y cada semana: auditoría de `Cargo.lock` con
                       `cargo-audit` (vulnerabilidades, `unsound` y `yanked`).
  workflows/release.yml  Al subir una etiqueta `vX.Y.Z`, compila en GitHub `notes.app`
                       universal y los `.deb` de Debian 13 (`amd64` y `arm64`, probados
                       en contenedores limpios), con sus SHA-256 y atestaciones.
  release-notes.md     Plantilla de las notas de cada release (macOS y Debian 13).
```

## Comandos

```sh
cargo test --workspace                      # tests (los del núcleo son rápidos)
cargo clippy --workspace --all-targets      # debe quedar sin avisos
cargo fmt --all
cargo run -p notes-app                      # abre la app
./scripts/empaquetar-macos.sh               # notes.app firmada (ad hoc, runtime endurecido)
./scripts/empaquetar-debian.sh              # Debian 13: notes_<VERSION>_<ARCH>.deb
```

Empaquetar necesita cargo-about en la versión que fija `CARGO_ABOUT` en
`scripts/empaquetar-macos.sh` (`cargo install --locked cargo-about --version 0.9.3 --features cli`).
Mete en el paquete `LICENSE` y `LICENCIAS-TERCEROS.txt` (en Debian, `/usr/share/doc/notes/copyright`),
y falla si una dependencia trae una licencia que no está en `about.toml`: no la añadas a
la lista sin revisarla (nada de GPL ni licencias que obliguen a abrir el código de `notes`
o impidan distribuirla).

### Publicar una release

1. Sube la versión en `crates/notes-app/Cargo.toml` (y `Cargo.lock`) con un PR, y en
   el mismo PR añade a `CHANGELOG.md` la sección `## X.Y.Z` con lo nuevo: el flujo la
   copia en las notas de la release y falla si no está (las releases son inmutables, así
   que las notas tienen que salir bien a la primera).
2. Ya en `main`: `git tag vX.Y.Z && git push origin vX.Y.Z`. El flujo
   `.github/workflows/release.yml` comprueba que la etiqueta coincide con la versión,
   pasa los tests, crea `notes.app` universal en macOS y los paquetes `.deb` de Debian 13
   (`amd64` y `arm64`, compilados y probados en contenedores `debian:trixie`), comprueba
   firmas/instalación y publica la release.
3. Las etiquetas `v*` solo las crea el administrador del repositorio y no se pueden
   mover ni borrar (reglas del repositorio): si una release sale mal, se arregla con
   una versión nueva, nunca reutilizando la etiqueta.
4. Cada artefacto (`.zip` y ambos `.deb`) lleva su atestación de procedencia (GitHub
   solo la da en repositorios públicos; si el repositorio volviera a ser privado, el
   flujo se la salta). Para probar el flujo sin publicar nada, lánzalo a mano
   (`gh workflow run release.yml`): deja los tres paquetes como artefactos de la
   ejecución.

Las acciones del flujo van fijadas por commit, no por etiqueta: al actualizarlas,
busca el commit de la versión nueva y revisa sus cambios. El repositorio solo admite
acciones de GitHub (`actions/*`) fijadas por commit; una de otro autor no arrancará.

`main` solo cambia por PR (no admite `push` directo, forzado ni borrarla): trabaja en
una rama y abre un PR. Las ramas se borran solas al fusionar el PR.

Antes de dar un cambio por terminado: `fmt`, `clippy` sin avisos y tests en verde.

## Reglas de seguridad (no negociables)

1. **Nada de criptografía propia.** Solo crates de RustCrypto. Cualquier cambio en
   `crypto.rs` o `format.rs` debe justificarse y lo revisa una persona.
2. **El texto en claro nunca toca el disco.** Nada de archivos temporales, cachés,
   `$EDITOR` externo, logs ni informes de errores con contenido de notas.
3. **Nunca imprimas secretos.** Ni contraseñas, ni claves, ni títulos o cuerpos de notas,
   tampoco en `println!`/`dbg!` temporales. `Note` y `Vault` ocultan su contenido en
   `Debug`: mantenlo así.
4. **Borra los secretos de memoria.** Usa `Zeroizing<…>` para buffers con contraseñas,
   claves o texto en claro. Reserva la capacidad exacta antes de escribir en un `Vec`
   (una realocación deja una copia sin borrar; ver `codec::encode`).
5. **Cambiar el formato del baúl exige subir `VERSION`** en `format.rs` y mantener la
   lectura de versiones anteriores. Un usuario nunca debe perder un baúl por actualizar.
   Antes de cambiarlo, guarda en `tests/fixtures/` un baúl real creado con el código
   anterior (como los de `tests/fixtures/`) y un test que lo abra. Los ajustes que
   afectan a la seguridad (como el autobloqueo) van dentro del baúl, no en archivos
   sin cifrar que otro programa podría editar. Para guardar un ajuste nuevo dentro del
   baúl no hace falta cambiar el formato: dale la siguiente etiqueta de los ajustes
   ampliables de `codec.rs` (solo hay que subir `VERSION` si una versión anterior de la
   app no debe abrir el baúl sin entenderlo).
6. **No debilites las protecciones** (el runtime endurecido de `empaquetar-macos.sh`,
   sin derechos extra; `hardening.rs`, `capture.rs`, `accessibility.rs`,
   `synthetic_input.rs`, `secure_input.rs`, `clipboard.rs`, `system_lock.rs`,
   autobloqueo) salvo
   detrás de `cfg!(debug_assertions)` y una variable de entorno explícita.
7. **Dependencias:** la superficie importa. No añadas crates a `notes-core` sin motivo
   claro; en `notes-app`, prefiere lo que ya trae gpui-kit. Excepciones aceptadas:
   `zxcvbn` para el medidor de fuerza de la contraseña y `spellbook` (con `flate2`, ya
   transitiva) para el corrector ortográfico en proceso.

## Variables de entorno

| Variable | Efecto | Builds |
|---|---|---|
| `NOTES_VAULT=<ruta>` | Usa la carpeta de ese archivo como carpeta de baúles y lo elige al abrir | todas |
| `NOTES_ALLOW_CAPTURE=1` | La ventana sí aparece en capturas (para probar la interfaz) | solo debug |
| `NOTES_ALLOW_DEBUGGER=1` | Permite adjuntar un depurador | solo debug |
| `NOTES_ALLOW_ACCESSIBILITY=1` | Activa la accesibilidad (para manejar la app con herramientas que la usan) | solo debug |
| `NOTES_ALLOW_SYNTHETIC_INPUT=1` | Acepta teclas y clics sintéticos con el baúl abierto | solo debug |

La app lista todos los `*.vault` de esa carpeta: para probar, usa una carpeta temporal
propia con solo tus baúles de prueba.

**Nunca uses el baúl real del usuario para probar.** Usa siempre `NOTES_VAULT` con un
archivo temporal y bórralo al terminar.

## Probar la interfaz

- La ventana está excluida de las capturas: sin `NOTES_ALLOW_CAPTURE=1` una captura no
  la muestra (y eso es lo esperado).
- En macOS, GPUI ignora los clics de AppleScript (`click at`); hacen falta eventos reales
  de `CGEvent`. Las pulsaciones de teclado con `keystroke` sí funcionan.
- Los botones de la vista desbloqueada tienen `tab_stop(false)`: con el teclado, el foco
  no debe poder caer en "Eliminar" mientras se escribe.
- La app no tiene accesibilidad y, con el baúl abierto, ignora las teclas y los clics
  sintéticos. Para manejarla con herramientas automáticas (p. ej. `orca computer`)
  lánzala con `NOTES_ALLOW_ACCESSIBILITY=1` y `NOTES_ALLOW_SYNTHETIC_INPUT=1`. Con la
  accesibilidad, `get-app-state` muestra los botones y campos con su etiqueta, pero no
  las filas de la barra lateral. La pantalla de bloqueo acepta teclas sintéticas siempre.
- Para comprobar que una protección funciona, pruébala sin las variables: lo que tiene
  que fallar, debe fallar. Esas se
  pulsan por coordenadas, en puntos (la mitad de los píxeles de una captura a 2x).
- Arrastrar notas (`on_drag`/`on_drop` en `render_note_row`, `render_folder_row`,
  `render_trash_row` y la lista) se puede probar con `orca computer drag` por
  coordenadas, con la entrada sintética permitida; la prueba final, con el ratón real.
- Un elemento con `invisible()` no recibe clics, ni de ratón ni por accesibilidad. Para
  controles que solo se ven al pasar el ratón, usa `opacity(0.)` con `group_hover`.
- La accesibilidad de macOS puede escribir en un campo de solo lectura: `set_readonly`
  no protege datos por sí solo (ver cómo lo trata `on_edit` con la papelera).
- Para probar la migración de formato, abre una copia de un baúl de `tests/fixtures/`
  (`v1.vault` a `v5.vault`).
- Para probar adjuntos sin diálogos, se pueden añadir a un baúl de prueba con un
  ejemplo temporal de `notes-core` (`Vault::add_attachment`) antes de abrir la app.
  Adjuntar con el diálogo, arrastrar desde el Finder y guardar una copia necesitan la
  ventana delante: pídeselo al usuario y borra después sus archivos de prueba.
- El bloqueo al suspender o al bloquear la pantalla solo se puede probar de verdad
  haciéndolo: pídeselo al usuario. `pmset -g log` da la hora exacta a la que el Mac
  entró en suspensión, para comprobar que el baúl se bloqueó antes.
- Para medir tiempos de inactividad no uses `Instant`: en macOS no cuenta el tiempo
  dormido. Usa `system_lock::Clock`.
- Al probar "Eliminar baúl", el archivo de prueba acaba en la Papelera del usuario
  (`~/.Trash`): bórralo de allí al terminar, solo ese archivo. Igual con las copias de
  prueba que se exporten (el diálogo de guardar necesita la ventana delante: pídeselo
  al usuario).
- El usuario puede tener su propia instancia de `notes` abierta: cierra solo la tuya,
  por su PID. No uses `pkill`.

### Probar Debian 13 desde macOS (OrbStack y Docker)

- Se usa una VM Debian 13 en OrbStack (`orb create debian:trixie notes-debian`) y
  contenedores Docker `debian:trixie` (`--platform linux/arm64` y `--platform linux/amd64`)
  para pruebas limpias de compilación e instalación `.deb`.
- Ejecuta siempre con `orb -m notes-debian bash -lc '...'` (para cargar `~/.cargo/bin`) y
  `export CARGO_TARGET_DIR="$HOME/.cache/notes-target"` (para compilar sobre `ext4` sin
  mezclar con el `target/` de macOS).
- Para Wayland sin pantalla usa **`sway` 1.10 en modo headless**
  (`WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman`) con Vulkan por
  software `lavapipe` (`VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json`). No uses
  `weston --backend=headless` 14.0: no expone `wl_seat` ni `zwlr_data_control_manager_v1`
  y GPUI falla al arrancar.
- La receta completa (paquetes, tests en vivo de portapapeles/D-Bus/AT-SPI2 y validación
  en contenedores limpios) está en `docs/debian.md`.

## Convenciones

- Rust edición 2024, workspace con `resolver = "3"`.
- Comentarios en **español**. Los textos de la interfaz y los mensajes de error van en
  español y en inglés, juntos en el código: `tr("Nueva nota", "New note")`,
  `trf!("hace {n} min", "{n} min ago")` y, para lo que se guarda y se enseña más tarde
  (los avisos amarillos), `Text`/`text!` (ver `src/i18n.rs`). Un texto nuevo sin su
  traducción se queda en español al cambiar de idioma: no lo dejes así. Los errores de
  `notes-core` se escriben en español; en la interfaz, pásalos por `i18n::vault_error`.
- Commits en español, en imperativo o descriptivos, con un cuerpo que explique el porqué.
- GPUI y gpui-kit son pre-1.0: fija versiones y revisa los cambios al actualizarlos.

## Limitaciones conocidas

- Con el baúl abierto, root/administrador puede leer la memoria. No tiene solución.
- El editor de notas propio borra su buffer e historial de deshacer con `Zeroizing`, pero
  los campos auxiliares de gpui-kit (búsqueda, contraseñas) y las líneas moldeadas por
  GPUI (`SharedString`) guardan copias que no podemos borrar; la defensa sigue siendo que
  nadie pueda leer la memoria del proceso.
- Windows: falta proteger la memoria del proceso.
- Linux X11 no permite excluir la ventana de capturas; la app lo avisa.
- La app se crea sin accesibilidad para no exponer las notas, así que VoiceOver, Orca y
  los demás lectores de pantalla no pueden usarla.
- En macOS, con el baúl abierto no funciona nada que teclee o pulse por el usuario
  (gestores de contraseñas, expansores de texto, Control Universal, control remoto). Un
  teclado o ratón virtual instalado como extensión del sistema sí pasa el filtro.
- En Linux (Debian 13, versión preliminar) no hay protección de pantalla, teclado ni
  entrada sintética: GNOME 48 y KDE Plasma 6.3 dejan a cualquier programa de la sesión
  escuchar las teclas (tomando el nombre de D-Bus `org.gnome.Orca.KeyboardMonitor`) e
  inyectar eventos, y GNOME, grabar la pantalla (ver `docs/seguridad.md`, apartado 15).
  Tampoco en X11/XWayland. Además no hay equivalente al runtime endurecido de macOS
  frente a cambios en `$HOME` (`LD_PRELOAD`, `.desktop`, proxy en `WAYLAND_DISPLAY`) ni
  protección contra swap sin cifrar.
- En Windows todavía no están implementados el portapapeles protegido, el bloqueo al
  suspender ni la protección de memoria/entrada; fuera de macOS y Linux, copiar desde la
  app no hace nada.
- Copiar y cortar no los atienden los campos de texto: la raíz de la ventana intercepta
  las acciones `Copy` y `Cut` (`capture_action`) y copia con `clipboard.rs`. Si añades
  un campo de texto nuevo, inclúyelo en `focused_selection` para que se pueda copiar.
- Los atajos de teclado no son acciones de GPUI: los atiende `handle_keystroke` con
  `intercept_keystrokes`, antes que los campos de texto, para que funcionen también
  mientras se escribe y se puedan cambiar sin tocar el mapa de teclas. Por eso todos
  llevan modificador (`⌘`, `⌃` o `⌥` en macOS; `Ctrl`, `Alt` o `Super` en Linux/Windows).
  Para añadir uno, crea una variante en `shortcuts::Command` y atiéndela en `run_command`.
  Solo se atienden en la ventana principal: en la de la nota rápida no.
- Los atajos de fábrica tienen que funcionar con un teclado español: evita teclas que
  en él lleven ⌥ (`\`, `[`, `]`, `{`, `}`, `@`, `#`).
- Mientras `notes` está delante, las apps que escuchan el teclado (TextExpander, atajos
  de Keyboard Maestro) no ven lo que se teclea: es la entrada segura, a propósito.
- Para comprobar si la entrada segura está activa: `ioreg -l -w 0 | grep SecureInput`
  muestra el PID del proceso que la tiene (vacío si nadie). Las herramientas que mandan
  teclas sintéticas siguen funcionando con ella.

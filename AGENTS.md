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

**Por ahora solo se desarrolla y se prueba la versión de macOS.** No hace falta
implementar ni probar lo específico de Windows o Linux, pero tampoco hay que romper lo
que ya existe: el código de esas plataformas debe seguir compilando. La lista de trabajo
está en `TODO.md`.

## Estructura

```
crates/notes-core/   Formato del baúl y cifrado. Sin interfaz ni código de plataforma.
  src/crypto.rs        Todas las primitivas (Argon2id, XChaCha20-Poly1305, RNG).
  src/format.rs        Formato binario del archivo (v5; lee de la v1 a la v4): cabecera, límites
                       de Argon2.
  src/codec.rs         Serialización en claro de ajustes, carpetas, notas y adjuntos (v1 a v5), con
                       relleno a 4 KiB.
  src/note.rs          `Note`, `Folder` y sus identificadores.
  src/attachment.rs    Adjuntos: cada uno en su archivo cifrado con su propia clave, en
                       `<baúl>.adjuntos`.
  src/vault.rs         API pública `Vault`, guardado atómico con `.bak`, cambio de
                       nombre del archivo sin sobrescribir nunca (`move_to`), copias
                       cifradas (`save_copy`), compartir una nota como baúl propio
                       (`share_note`) y comprobar un archivo sin contraseña (`check_file`).
  tests/fixtures/      Baúles reales de versiones anteriores del formato, para comprobar
                       que se siguen abriendo: `v1.vault` (contraseña `prueba-v1`),
                       `v2.vault` (`prueba-v2`), `v3.vault` (`prueba-v3`) y `v4.vault`
                       (`prueba-v4`). No los regeneres.
crates/notes-app/    App de escritorio con GPUI + gpui-kit. Binario: `notes`.
  macos/               `Info.plist`, icono (1024 px) y plantilla de los avisos de
                       licencia (`licencias-terceros.hbs`) de `notes.app`.
  src/accessibility.rs La app se crea sin accesibilidad: otros programas no leen las notas.
  src/app.rs           Pantalla de bloqueo, lista, editor, autoguardado, autobloqueo.
  src/attachments.rs   Adjuntos en la interfaz: leer archivos, imágenes, tamaños y
                       guardar una copia sin cifrar.
  src/appearance.rs    Modo claro, oscuro o del sistema; preferencia en `apariencia`.
  src/auto_lock.rs     Tiempos de autobloqueo que se pueden elegir (el elegido va dentro
                       del baúl, cifrado).
  src/assets.rs        Iconos: los de gpui-kit más los extra que pide la app.
  src/hardening.rs     Sin volcados de memoria, sin depurador.
  src/capture.rs       Excluir la ventana de capturas de pantalla.
  src/dates.rs         Fechas de la lista ("hace 5 min", "ayer", "3 dic") en hora local.
  src/clipboard.rs     Copiar sin dejar el texto en el portapapeles: solo este Mac,
                       confidencial y borrado al minuto.
  src/password_strength.rs  Medidor de fuerza de la contraseña nueva (zxcvbn, con
                       textos en español y niveles pensados para Argon2).
  src/import.rs        Importar notas de archivos Markdown o de texto (y de carpetas).
  src/note_search.rs   Buscar en todas las notas (sin mayúsculas ni tildes) y el
                       fragmento de texto de cada resultado.
  src/paths.rs         Ubicación del baúl por sistema operativo.
  src/share.rs         Compartir una nota: nombre de archivo y Markdown (el baúl cifrado
                       lo crea `Vault::share_note`).
  src/shortcuts.rs     Atajos de teclado y el archivo `atajos` donde se guardan.
  src/secure_input.rs  Entrada segura mientras la ventana está delante (contra
                       registradores de teclas).
  src/synthetic_input.rs  Con el baúl abierto, ignora teclas y clics que no vienen del
                       teclado y el ratón reales.
  src/trash.rs         Mandar un baúl eliminado a la Papelera del Mac.
  src/system_lock.rs   Bloquear al suspender el Mac, bloquear la pantalla o cambiar de
                       usuario; reloj del autobloqueo que cuenta el tiempo dormido.
  src/vaults.rs        Varios baúles: los `*.vault` de la carpeta, nombres nuevos, el
                       último abierto (`ultimo-baul`) y añadir una copia (`import`).
scripts/
  empaquetar-macos.sh  Crea `notes.app` firmada con el runtime endurecido
                       (`--universal`: Apple Silicon e Intel; `--instalar`).
LICENSE              Licencia MIT.
about.toml           Licencias aceptadas en las dependencias (cargo-about).
SECURITY.md          Cómo avisar de un fallo de seguridad (en privado) y qué cuenta.
docs/
  seguridad.md         Cada protección en detalle (qué protege, cómo, qué cuesta y qué
                       no cubre) y la criptografía.
  captura.png          Captura del README: baúl de prueba con notas inventadas.
.github/
  workflows/ci.yml     En cada PR y en `main`: formato, clippy, tests (macOS, Linux y
                       Windows) y comprobación de licencias (`cargo-about`).
  workflows/audit.yml  En cada PR, en `main` y cada semana: auditoría de `Cargo.lock` con
                       `cargo-audit` (vulnerabilidades, `unsound` y `yanked`).
  workflows/release.yml  Al subir una etiqueta `vX.Y.Z`, compila en GitHub, firma,
                       publica el .zip con su SHA-256 y la atestación de procedencia.
  release-notes.md     Plantilla de las notas de cada release.
```

## Comandos

```sh
cargo test --workspace                      # tests (los del núcleo son rápidos)
cargo clippy --workspace --all-targets      # debe quedar sin avisos
cargo fmt --all
cargo run -p notes-app                      # abre la app
./scripts/empaquetar-macos.sh               # notes.app firmada (ad hoc, runtime endurecido)
```

Empaquetar necesita cargo-about en la versión que fija `CARGO_ABOUT` en el script
(`cargo install --locked cargo-about --version 0.9.3 --features cli`). Mete en el
paquete `LICENSE` y `LICENCIAS-TERCEROS.txt`, y falla si una dependencia trae una
licencia que no está en `about.toml`: no la añadas a la lista sin revisarla (nada de
GPL ni licencias que obliguen a abrir el código de `notes` o impidan distribuirla).

### Publicar una release

1. Sube la versión en `crates/notes-app/Cargo.toml` (y `Cargo.lock`) con un PR.
2. Ya en `main`: `git tag vX.Y.Z && git push origin vX.Y.Z`. El flujo
   `.github/workflows/release.yml` comprueba que la etiqueta coincide con la versión,
   pasa los tests, crea `notes.app` universal, comprueba la firma y publica la release.
3. Las etiquetas `v*` solo las crea el administrador del repositorio y no se pueden
   mover ni borrar (reglas del repositorio): si una release sale mal, se arregla con
   una versión nueva, nunca reutilizando la etiqueta.
4. Cada .zip lleva su atestación de procedencia (GitHub solo la da en repositorios
   públicos; si el repositorio volviera a ser privado, el flujo se la salta). Para
   probar el flujo sin publicar nada, lánzalo a mano (`gh workflow run release.yml`):
   deja el .zip como artefacto de la ejecución.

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
   sin cifrar que otro programa podría editar.
6. **No debilites las protecciones** (el runtime endurecido de `empaquetar-macos.sh`,
   sin derechos extra; `hardening.rs`, `capture.rs`, `accessibility.rs`,
   `synthetic_input.rs`, `secure_input.rs`, `clipboard.rs`, `system_lock.rs`,
   autobloqueo) salvo
   detrás de `cfg!(debug_assertions)` y una variable de entorno explícita.
7. **Dependencias:** la superficie importa. No añadas crates a `notes-core` sin motivo
   claro; en `notes-app`, prefiere lo que ya trae gpui-kit. Excepción aceptada:
   `zxcvbn` para el medidor de fuerza de la contraseña.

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
  (`v1.vault` a `v4.vault`).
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

## Convenciones

- Rust edición 2024, workspace con `resolver = "3"`.
- Textos de la interfaz, mensajes de error y comentarios en **español**.
- Commits en español, en imperativo o descriptivos, con un cuerpo que explique el porqué.
- GPUI y gpui-kit son pre-1.0: fija versiones y revisa los cambios al actualizarlos.

## Limitaciones conocidas

- Con el baúl abierto, root/administrador puede leer la memoria. No tiene solución.
- Los campos de texto de gpui-kit guardan copias (`SharedString`, historial de deshacer)
  que no podemos borrar; la defensa es que nadie pueda leer la memoria del proceso.
- Windows: falta proteger la memoria del proceso.
- Linux X11 no permite excluir la ventana de capturas; la app lo avisa.
- La app se crea sin accesibilidad para no exponer las notas, así que VoiceOver y los
  demás lectores de pantalla no pueden usarla.
- Con el baúl abierto no funciona nada que teclee o pulse por el usuario (gestores de
  contraseñas, expansores de texto, Control Universal, control remoto). Un teclado o
  ratón virtual instalado como extensión del sistema sí pasa el filtro.
- El filtro de entrada sintética, la entrada segura, el portapapeles protegido y el
  bloqueo al suspender o al bloquear la pantalla solo existen en macOS. Fuera de macOS, copiar desde la app no hace nada.
- Copiar y cortar no los atienden los campos de texto: la raíz de la ventana intercepta
  las acciones `Copy` y `Cut` (`capture_action`) y copia con `clipboard.rs`. Si añades
  un campo de texto nuevo, inclúyelo en `focused_selection` para que se pueda copiar.
- Los atajos de teclado no son acciones de GPUI: los atiende `handle_keystroke` con
  `intercept_keystrokes`, antes que los campos de texto, para que funcionen también
  mientras se escribe y se puedan cambiar sin tocar el mapa de teclas. Por eso todos
  llevan ⌘, ⌃ o ⌥. Para añadir uno, crea una variante en `shortcuts::Command` y
  atiéndela en `run_command`.
- Los atajos de fábrica tienen que funcionar con un teclado español: evita teclas que
  en él lleven ⌥ (`\`, `[`, `]`, `{`, `}`, `@`, `#`).
- Mientras `notes` está delante, las apps que escuchan el teclado (TextExpander, atajos
  de Keyboard Maestro) no ven lo que se teclea: es la entrada segura, a propósito.
- Para comprobar si la entrada segura está activa: `ioreg -l -w 0 | grep SecureInput`
  muestra el PID del proceso que la tiene (vacío si nadie). Las herramientas que mandan
  teclas sintéticas siguen funcionando con ella.

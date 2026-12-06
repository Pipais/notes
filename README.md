# notes

Notas cifradas para tu ordenador, pensadas para un mundo en el que das a agentes de IA
acceso completo a tu máquina: ellos pueden leer tus archivos, pero no tus notas.

> Estado: en desarrollo, todavía sin versión publicada. De momento solo para macOS.

## Qué hace

- Notas con título y texto, que se guardan cifradas mientras escribes.
- Varios baúles, cada uno con su contraseña: se elige cuál abrir en la pantalla de
  bloqueo, y sale el último que abriste. Con el baúl abierto, en Ajustes → Baúl… se le
  cambia el nombre o se elimina (zona "Peligro": hay que escribir su nombre, y va a la
  Papelera del Mac, cifrado, de donde se puede recuperar).
- Copias de seguridad: Ajustes → Baúl… → Exportar copia… guarda una copia cifrada donde
  quieras (un USB, iCloud Drive…), que se abre con la contraseña que tenía el baúl al
  exportarla. Para recuperarla, o para llevar tus notas a otro Mac: en la pantalla de
  bloqueo, desplegable de baúles → Abrir una copia…
- Adjuntar archivos a una nota (⋯ → Adjuntar archivo…, o arrastrándolos desde el
  Finder), de hasta 50 MB cada uno. Se guardan cifrados; las imágenes se ven dentro de
  la app y de los demás se puede guardar una copia (sin cifrar, con aviso).
- Compartir una nota (⋯ → Compartir…): como baúl cifrado con una contraseña nueva, que
  quien lo reciba abre en `notes` con "Abrir una copia…", o como Markdown sin cifrar,
  con aviso.
- Importar notas de archivos Markdown o de texto (Ajustes → Importar notas…): cada
  archivo es una nota (el título, su primer encabezado `#` o el nombre del archivo) y
  cada carpeta elegida, con sus subcarpetas, una carpeta del baúl. Los originales no se
  tocan: siguen sin cifrar en el disco y la app avisa de que conviene borrarlos.
- Carpetas para organizarlas, y una papelera: lo eliminado se puede restaurar durante
  30 días; después se borra del todo. Las notas se arrastran a una carpeta, a la
  papelera o al hueco de la lista (sin carpeta); sacarlas de la papelera así las
  restaura.
- Cada nota muestra cuándo se cambió ("hace 5 min", "ayer", "3 dic"). Se pueden fijar
  arriba (⋯ → Fijar arriba) y ordenar por última modificación, fecha de creación o
  título (Ajustes → Ordenar notas); el orden se guarda cifrado dentro del baúl.
- Buscar en todas las notas (⇧⌘F), sin distinguir mayúsculas ni tildes, también en la
  papelera; y dentro de la nota abierta (⌘F). La búsqueda se hace en memoria, sobre el
  baúl abierto: no se guarda ningún índice en el disco.
- Atajos de teclado que se pueden cambiar en Ajustes → Atajos de teclado: buscar en
  todas (⇧⌘F), nota nueva
  (⌘N), carpeta nueva (⇧⌘N), nota de arriba y de abajo (fn⌃↑ y fn⌃↓), mandar la nota a
  la papelera (⇧⌘⌫), mostrar u ocultar la barra lateral (⌃⌘S) y bloquear (⌘L).
- Modo claro, oscuro o el del sistema.
- Se bloquea a mano, tras un rato sin actividad (5 minutos si no eliges otro tiempo) y
  en cuanto el Mac se suspende o se bloquea la pantalla. Se puede cambiar la contraseña.

## Qué protege y qué no

Un agente de IA que controla tu ordenador puede leer tus archivos, hacer capturas de
pantalla, leer el contenido de las ventanas y pulsar y teclear por ti. `notes` está
pensada para que, aun así, no pueda leer tus notas.

| Un programa en tu máquina (p. ej. un agente de IA) que… | ¿Puede leer tus notas? |
|---|---|
| lee los archivos del disco | **No.** El baúl está cifrado. |
| borra o estropea los archivos del disco | **No puede leerlas, pero sí hacerte perderlas.** Ningún programa puede impedir que otro con acceso a tus archivos los borre: guarda copias del baúl en otro sitio (Ajustes → Baúl… → Exportar copia…). Las copias van cifradas igual que el baúl; si las guardas en la nube, todo depende de la contraseña (punto 10). |
| lista la carpeta de la app | **Solo los nombres de tus baúles**, no lo que contienen: son los nombres de los archivos. |
| lee la memoria de la app, sin ser administrador | **No.** El sistema se lo impide. |
| arranca `notes` con una librería suya dentro (`DYLD_INSERT_LIBRARIES`) | **No**, usando `notes.app`: el runtime endurecido no la carga. |
| hace capturas de pantalla o graba la pantalla | **No.** La ventana queda fuera. |
| lee el contenido de la ventana con la accesibilidad del sistema | **No.** La app no publica nada por accesibilidad. |
| manda teclas o clics a la ventana (p. ej. Cmd+A y Cmd+C) | **No**, con el baúl abierto: se ignoran. |
| controla la terminal en la que trabaja | **No.** `notes` tiene ventana propia. |
| lee el portapapeles | **Solo durante un minuto** lo que copies tú; luego se borra. No viaja a tus otros dispositivos. |
| registra lo que tecleas (permiso de Monitorización de entrada) | **No**, mientras `notes` está delante: la entrada segura de macOS se lo impide. |
| instala un teclado o ratón virtual como extensión del sistema | **Sí**: llega como si fuera real. Exige que lo apruebes al instalarlo. |
| tiene permisos de **root/administrador mientras el baúl está abierto** | **Sí.** Ningún programa puede impedirlo. |

Con el baúl **bloqueado**, lo único que hay en tu ordenador es el archivo cifrado: sin la
contraseña no se puede leer, tenga los permisos que tenga quien lo intente. Bloquéalo
cuando no lo uses; la app lo hace sola tras un rato sin actividad y al suspenderse el
Mac o bloquearse la pantalla.

## Decisiones de seguridad

Cada protección cierra una forma concreta de leer tus notas. Algunas tienen un coste que
se acepta a propósito: el único objetivo de la app es que otro programa no pueda leerlas.

### 1. Todo cifrado en el disco

- **Qué protege:** el archivo del baúl. Es lo primero que vería un agente que lee tus
  archivos, tus copias de seguridad o tu nube.
- **Cómo:** la contraseña se convierte en una clave con Argon2id y todo el contenido
  (notas, títulos y carpetas) se cifra junto con XChaCha20-Poly1305, con relleno para no
  revelar cuánto has escrito. Detalles en [Criptografía](#criptografía).
- **Coste:** si olvidas la contraseña, las notas no se pueden recuperar. No se guarda en
  ningún sitio.

### 2. La memoria de la app, cerrada a otros programas

- **Qué protege:** las notas descifradas mientras el baúl está abierto, que viven en la
  memoria de la app.
- **Cómo:** la app impide que se le adjunte un depurador y que el sistema guarde
  volcados de su memoria. Así otro programa del mismo usuario no puede leerla.
- **Coste:** ninguno en el uso normal. No detiene a root/administrador; nada puede.

### 3. Fuera de las capturas de pantalla

- **Qué protege:** lo que se ve en la ventana. Los agentes que controlan el ordenador
  "miran" la pantalla haciendo capturas continuas.
- **Cómo:** la ventana se excluye de capturas y grabaciones; en ellas sale vacía.
- **Coste:** tampoco puedes capturar ni compartir la ventana tú.

### 4. Sin accesibilidad

- **Qué protege:** el texto de la ventana. Las APIs de accesibilidad del sistema dejan a
  otro programa leer y escribir los campos de texto aunque la ventana no salga en las
  capturas. Es justo el permiso que piden los agentes que controlan el ordenador. Se
  comprobó: con la accesibilidad activa, se podía leer y modificar la nota abierta.
- **Cómo:** la app se crea sin accesibilidad. Por esa vía solo se ve el marco de la
  ventana (título y botones de cerrar, minimizar y ampliar).
- **Coste:** VoiceOver y los demás lectores de pantalla no pueden usar la app.

### 5. Solo el teclado y el ratón reales, con el baúl abierto

- **Qué protege:** que otro programa use la app por ti. Con el mismo permiso de
  accesibilidad, un programa puede mandar teclas y clics a la ventana sin que se note:
  pulsar en una nota, hacer Cmd+A y Cmd+C y leer el portapapeles, o eliminar notas. Se
  comprobó que funcionaba aunque la app no tuviera accesibilidad.
- **Cómo:** el sistema marca cada evento con el programa que lo generó; los del teclado y
  el ratón reales vienen del hardware. Con el baúl abierto, la app ignora las teclas y los
  clics que no vienen del hardware y lo avisa en la barra de estado.
- **Por qué no en la pantalla de bloqueo:** ahí se permiten, para que un gestor de
  contraseñas pueda escribir la tuya. No dan ventaja a un atacante: el archivo cifrado ya
  está en el disco y, con la contraseña, podría descifrarlo sin la app.
- **Coste:** con el baúl abierto no funciona nada que teclee o pulse por ti: gestores de
  contraseñas que escriben solos, expansores de texto, Keyboard Maestro, Control
  Universal, compartir pantalla o control remoto. Karabiner y los teclados y ratones
  físicos sí funcionan.
- **No cubre:** un teclado o ratón virtual instalado como extensión del sistema, que
  llega como hardware. Instalarlo exige tu aprobación.

### 6. Entrada segura: nadie más ve lo que tecleas

- **Qué protege:** lo que escribes, empezando por la contraseña. Un programa con permiso
  de Monitorización de entrada puede escuchar todas las teclas del sistema (un
  registrador de teclas) y vería tanto la contraseña al abrir el baúl como todo lo que
  escribes en las notas, sin necesidad de leer la ventana.
- **Cómo:** mientras la ventana de `notes` está delante, la app activa la entrada segura
  de macOS: las teclas solo llegan a `notes` y los programas que escuchan no reciben
  nada. Es lo mismo que hacen los campos de contraseña del sistema y la "Entrada de
  teclado segura" de Terminal. Se desactiva al cambiar a otra app, porque dejarla puesta
  estropearía en todo el sistema las apps que escuchan el teclado.
- **Coste:** mientras `notes` está delante, las apps que escuchan el teclado no ven lo
  que tecleas: no funcionan las abreviaturas de TextExpander ni los atajos de Keyboard
  Maestro o BetterTouchTool que dependen de ello.
- **No cubre:** un registrador instalado como controlador o extensión del sistema, ni
  root.

### 7. Lo que copias no se queda en el portapapeles

- **Qué protege:** lo que copias de una nota. El portapapeles es común a todo el sistema:
  cualquier programa puede leerlo sin pedir ningún permiso. Sin más, el texto copiado se
  quedaría ahí indefinidamente, se guardaría en los gestores de historial del
  portapapeles y, con el portapapeles universal, viajaría a tu iPhone o tu iPad.
- **Cómo:** la app hace la copia ella misma, en lugar de dejársela a los campos de texto:
  - la marca como solo de este Mac, para que no salga hacia tus otros dispositivos;
  - la marca como confidencial y temporal (el convenio de nspasteboard.org), para que
    los gestores de historial que lo respetan (Raycast, Alfred, Maccy, Paste…) no la
    guarden;
  - la borra al cabo de un minuto, al bloquear y al cerrar la app, pero solo si el
    portapapeles sigue teniendo lo que copiaste de `notes`: si has copiado otra cosa
    después, no se toca.
- **Coste:** tienes un minuto para pegar; después hay que volver a copiar. Lo copiado no
  llega a tus otros dispositivos.
- **No cubre:** un programa que lea el portapapeles durante ese minuto, ni un gestor de
  historial que no respete el convenio.

### 8. Bloqueo automático, también al suspender el Mac

- **Qué protege:** el baúl abierto y olvidado. Mientras está abierto, las notas están en
  memoria y root podría leerlas; cuanto menos tiempo esté abierto, menos ocasiones hay.
  También el Mac que se queda dormido con el baúl abierto: al despertarlo, tú o quien lo
  tenga delante vería las notas, y mientras duerme su memoria puede acabar en la imagen
  de hibernación del disco.
- **Cómo:**
  - Se bloquea tras un tiempo sin actividad que eliges en Ajustes → Bloqueo automático
    o pulsando el texto de abajo a la derecha: 1, 5 (por defecto), 15 o 30 minutos,
    1 hora, o solo al suspender o bloquear la pantalla.
  - Ese tiempo se guarda **cifrado dentro de cada baúl**, no en un archivo aparte. Un
    archivo de ajustes sin cifrar lo podría editar cualquier programa para alargar el
    tiempo y que el baúl siguiera abierto más rato sin que lo notaras; dentro del baúl,
    nadie puede cambiarlo sin la contraseña. Por eso cada baúl tiene el suyo.
  - Se bloquea en el acto cuando macOS avisa de que el Mac se suspende, de que se
    bloquea la pantalla o de que se cambia a otro usuario. La pantalla de bloqueo dice
    por qué. Comprobado: al cerrar la tapa, el baúl se bloqueó 4,5 segundos antes de que
    el Mac se durmiera.
  - El tiempo sin actividad se mide con un reloj que sigue contando mientras el Mac
    duerme, por si se pierde el aviso. Antes se medía con el reloj habitual de Rust
    (`Instant`), que en macOS se para al dormir: con la tapa cerrada, el baúl seguía
    abierto al despertar aunque hubieran pasado días.
  - Al bloquear, el baúl y sus claves se borran de la memoria. (Los campos de texto de
    la interfaz guardan copias que no se pueden borrar; por eso importa que nadie más
    pueda leer esa memoria, punto 2.)
- **Coste:** hay que volver a escribir la contraseña, también al volver de la
  suspensión o del bloqueo de pantalla. Cuanto más largo el tiempo que elijas, más rato
  está el baúl abierto (ver la tabla de arriba: con el baúl abierto, root puede leerlo).
  "Solo al suspender o bloquear la pantalla" deja el baúl abierto mientras el Mac esté
  encendido y en uso.
- **No cubre:** un Mac que no se suspende ni se bloquea (la tapa cerrada con una pantalla
  externa conectada, o sin contraseña para desbloquear la pantalla); ahí solo queda el
  bloqueo por inactividad. Cualquier programa puede mandar el aviso de "pantalla
  bloqueada" y bloquear el baúl: es una molestia, pero no le da acceso a nada.

### 9. Cambiar la contraseña invalida la anterior de verdad

- **Qué protege:** el caso en que la contraseña se ha filtrado. Si solo se cambiara la
  forma de abrir la clave, quien conociera la antigua y tuviera una copia vieja del baúl
  seguiría pudiendo leer las versiones nuevas.
- **Cómo:** al cambiarla se genera una clave maestra nueva, se vuelve a cifrar todo y se
  reemplaza la copia `.bak`, que se abría con la anterior.
- **Coste:** ninguno. Las copias de seguridad que hayas hecho tú (p. ej. Time Machine)
  siguen abriéndose con la contraseña anterior.

### 10. Contraseñas fuertes: el medidor avisa de las débiles

- **Qué protege:** el archivo del baúl copiado. Quien lo tenga puede probar contraseñas
  en su propio equipo todo el tiempo que quiera; solo lo frena Argon2. Contra eso, lo
  único que sirve es una contraseña difícil de adivinar.
- **Cómo:** al crear un baúl y al cambiar la contraseña, una barra de 4 tramos dice si
  la nueva es muy débil, débil, mejorable, buena o muy buena, y qué falla (palabra
  común, año, fila del teclado…). La estimación es de
  [zxcvbn](https://github.com/shssoichiro/zxcvbn-rs) (de Dropbox), que reconoce
  contraseñas filtradas comunes, palabras, nombres, fechas, secuencias y repeticiones.
  Los niveles los fijamos nosotros pensando en un atacante con el archivo y muchas GPU,
  unos 10.000 intentos por segundo contra Argon2: "débil" se adivina en horas,
  "mejorable" en días, "buena" en años y "muy buena" en siglos. Solo avisa: la app no
  impide usar una contraseña débil (sí exige un mínimo de 10 caracteres).
- **Coste:** unos 800 KB de diccionarios en la app. zxcvbn hace copias de la contraseña
  en memoria que no se borran al terminar, igual que el campo de texto; por eso importa
  que nadie más pueda leer esa memoria (punto 2). Nada sale de la app.
- **No cubre:** sus diccionarios son casi todos en inglés. Se le añade una lista corta
  de palabras típicas de contraseñas en español y el nombre del baúl, pero una frase de
  palabras en español la puede valorar mejor de lo que es (p. ej. "gato azul mesa" sale
  "muy buena"; un atacante con un diccionario español la adivinaría antes). Para estar
  seguro, usa cuatro o más palabras sin relación entre ellas.

### 11. El texto en claro nunca toca el disco

- **Qué protege:** que las notas acaben sin cifrar en archivos temporales, cachés o
  registros que un agente sí podría leer.
- **Cómo:** la app no escribe nada sin cifrar salvo tres archivos pequeños junto a los
  baúles: `apariencia` (modo claro u oscuro), `ultimo-baul` (el nombre del último baúl
  abierto, para que salga elegido al volver) y `atajos` (las combinaciones de teclas).
  Ninguno dice nada de las notas. Otro programa podría editarlos, pero como mucho
  cambiaría el aspecto, qué baúl sale elegido o qué tecla hace qué (por ejemplo, que una
  combinación mande la nota a la papelera, de donde se recupera); lo que sí afecta a la
  seguridad, como el tiempo de autobloqueo, va cifrado dentro del baúl (punto 8).
- **Coste:** no hay editores externos. La única forma de sacar una nota en claro es
  pedirlo a propósito (⋯ → Compartir… → Como Markdown), después de un aviso de que
  cualquier programa podrá leer ese archivo; lo recomendado es compartirla como baúl
  cifrado, con una contraseña propia y una clave maestra nueva, que no abre nada más
  de tu baúl. Igual con los adjuntos: no se abren con otras apps (habría que escribirlos
  en claro en el disco); solo se puede guardar una copia sin cifrar, a propósito y con
  aviso. Importar notas lee archivos en claro, pero no escribe ninguno: los originales
  son tuyos y la app avisa de que siguen ahí, sin cifrar, hasta que los borres.

### 12. Los nombres de los baúles se ven

- **Qué se acepta:** cada baúl es un archivo que se llama como el baúl
  (`Trabajo.vault`), así que su nombre, y cuántos baúles tienes, se ven sin abrirlos.
  Su contenido, no.
- **Por qué:** para poder elegir el baúl por su nombre en la pantalla de bloqueo. La
  alternativa, archivos con nombres genéricos y el nombre real cifrado dentro, obligaría
  a recordar cuál es "Baúl 1" y cuál "Baúl 2".
- **Cómo se compensa:** al crear un baúl y al cambiarle el nombre, la app avisa de que
  el nombre se ve sin abrirlo, para que uses uno neutro si importa. Se puede cambiar
  cuando quieras en Ajustes → Baúl…; el contenido no cambia.

### 13. La app, firmada con el runtime endurecido

- **Qué protege:** que otro programa meta código suyo dentro de `notes`. Con la
  variable `DYLD_INSERT_LIBRARIES` (o `launchctl setenv`, que la pone para todo lo que se
  abra después, también desde el Dock), macOS carga una librería cualquiera dentro de la
  app al arrancar; desde dentro se leen las notas ya descifradas, y ninguna de las
  demás protecciones lo impide.
- **Cómo:** `scripts/empaquetar-macos.sh` crea `notes.app` y la firma (ad hoc, en local)
  con el runtime endurecido y sin ningún derecho extra: macOS se niega a cargar
  librerías inyectadas o de terceros, a que se adjunte un depurador y a ejecutar código
  generado en memoria. Comprobado: una librería de prueba se cargó dentro del binario sin
  firmar así y no dentro de `notes.app`.
- **Coste:** hay que usar `notes.app` (el binario de `cargo run` no tiene esta
  protección). La firma ad hoc solo vale en el Mac donde se crea; para dar la app a
  otras personas haría falta una cuenta de desarrollador de Apple y notarizarla.
- **No cubre:** root, ni un programa que sustituya `notes.app` por otra (la carpeta
  Aplicaciones la puede escribir un usuario administrador). Comprueba la firma si
  sospechas: `codesign -dv /Applications/notes.app` debe decir `flags=0x10002(adhoc,runtime)`.

### 14. Adjuntos cifrados aparte, cada uno con su clave

- **Qué protege:** los archivos que adjuntas a las notas, igual que el texto.
- **Cómo:**
  - Cada adjunto va en su propio archivo dentro de la carpeta `<baúl>.adjuntos`, junto
    al baúl, cifrado con XChaCha20-Poly1305 bajo una clave aleatoria propia. Esa clave,
    el nombre original y el tamaño van dentro del baúl, cifrados con la nota.
  - Los archivos se llaman con un identificador aleatorio y se rellenan a bloques de
    64 KiB: no se ven sus nombres ni su tamaño exacto.
  - Ir aparte evita que cada autoguardado vuelva a cifrar todos los adjuntos. Y como sus
    claves van dentro del baúl, cambiar la contraseña no obliga a tocarlos: el baúl se
    vuelve a cifrar con la clave maestra nueva y con él, sus claves.
  - Las imágenes se descifran solo en memoria para verlas en la app. Nunca se escribe
    un adjunto en claro en el disco salvo que pidas "Guardar una copia sin cifrar…".
  - Las copias del baúl y las notas compartidas llevan sus adjuntos dentro del mismo
    archivo; al abrirlas se vuelven a separar en su carpeta.
- **Coste:** hasta 50 MB por adjunto (se cifra y descifra entero en memoria). Las
  imágenes que se ven quedan en memoria sin poder borrarse, como el texto de los campos
  (punto 2). Los demás archivos (PDF, etc.) no se pueden ver dentro de `notes`.
- **No cubre:** quien liste la carpeta ve cuántos adjuntos hay y su tamaño aproximado.
  El archivo de un adjunto quitado se borra al guardar: si restauras a mano la copia
  `.bak` anterior, ese adjunto ya no estará.

### Excepciones para desarrollo

Para probar la interfaz con herramientas automáticas, algunas protecciones se pueden
desactivar con variables de entorno (`NOTES_ALLOW_CAPTURE`, `NOTES_ALLOW_ACCESSIBILITY`,
`NOTES_ALLOW_SYNTHETIC_INPUT`, `NOTES_ALLOW_DEBUGGER`). Solo existen en builds de
desarrollo: una versión publicada las ignora. Cuando alguna está activa, la app lo avisa
con una franja amarilla.

## Criptografía

- Contraseña → clave con **Argon2id** (64 MiB, 3 pasadas).
- Esa clave protege una clave maestra aleatoria de 256 bits. Al cambiar la contraseña se
  genera una clave maestra nueva y se reemplaza la copia `.bak`.
- Todas las notas y carpetas, títulos y nombres incluidos, se cifran juntas con
  **XChaCha20-Poly1305**. La cabecera está autenticada y el contenido se rellena en
  bloques de 4 KiB, para no revelar cuánto has escrito.
- Formato del archivo en su versión 5 (la 2 añadió carpetas y papelera; la 3, el tiempo
  de autobloqueo; la 4, el orden de las notas y las fijadas; la 5, los adjuntos). Los
  baúles de versiones anteriores se siguen abriendo y pasan a la 5 al guardar.
- Solo librerías de [RustCrypto](https://github.com/RustCrypto); nada de criptografía propia.

## Estructura

- `crates/notes-core`: formato del baúl y cifrado. Sin interfaz ni código de plataforma.
- `crates/notes-app`: aplicación de escritorio con [GPUI](https://www.gpui.rs) y gpui-kit.

## Instalar desde una release

Cada release trae `notes-X.Y.Z-macos-universal.zip` (Apple Silicon e Intel, macOS 12 o
posterior) y su SHA-256. Se compila en GitHub, no en el ordenador de nadie.

1. Comprueba que el archivo es el publicado:
   ```sh
   shasum -a 256 notes-X.Y.Z-macos-universal.zip   # igual que el de la release
   gh attestation verify notes-X.Y.Z-macos-universal.zip --repo Pipais/notes
   ```
   La atestación prueba que el .zip salió de este código y del flujo de
   `.github/workflows/release.yml` (solo existe mientras el repositorio sea público).
2. Descomprímelo y arrastra `notes.app` a Aplicaciones.
3. La primera vez macOS avisará de que no puede comprobar la app: está firmada ad hoc
   (con el runtime endurecido del punto 13), sin cuenta de desarrollador de Apple. Ábrela
   una vez y en Ajustes del Sistema → Privacidad y seguridad pulsa «Abrir igualmente».
   Hazlo solo si el paso 1 ha salido bien: es tu decisión de fiarte de ese archivo.
4. Para comprobar la firma ya instalada: `codesign -dv /Applications/notes.app` debe decir
   `flags=0x10002(adhoc,runtime)`.

Para que macOS no avise haría falta firmarla con Developer ID y notarizarla (ver
`TODO.md`).

Dentro de `notes.app` (clic derecho → Mostrar contenido del paquete → `Contents/Resources`)
van la licencia de `notes` (`LICENSE`) y la de cada librería que lleva
(`LICENCIAS-TERCEROS.txt`).

## Desarrollo

```sh
cargo test --workspace
cargo run -p notes-app
./scripts/empaquetar-macos.sh              # crea target/release/notes.app
./scripts/empaquetar-macos.sh --instalar   # y la copia a /Applications
./scripts/empaquetar-macos.sh --universal  # para Apple Silicon e Intel
```

Empaquetar necesita [cargo-about](https://github.com/EmbarkStudios/cargo-about), que
genera los avisos de licencia de las dependencias (`about.toml`):
`cargo install --locked cargo-about --version 0.9.3 --features cli`.

Para usar `notes` a diario, instala `notes.app` (punto 13): el binario de `cargo run` no
tiene el runtime endurecido. Para probar sin tocar tu baúl, usa `NOTES_VAULT=/ruta/temporal.vault`. El resto de
la guía de desarrollo está en `AGENTS.md`.

## Avisar de un fallo de seguridad

En privado, desde la pestaña **Security** del repositorio → **Report a vulnerability**,
nunca en un issue público. Qué se considera un fallo y qué contar: `SECURITY.md`.

## Licencia

[MIT](LICENSE). Las licencias de las librerías que usa van en
`notes.app` (`Contents/Resources/LICENCIAS-TERCEROS.txt`).

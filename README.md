# notes

**Español** · [English](README.en.md)

Notas cifradas para macOS que un agente de IA no puede leer, ni siquiera mientras las
tienes abiertas delante.

> Estado: en desarrollo ([última versión](https://github.com/Pipais/notes/releases/latest);
> qué trae cada una: [CHANGELOG.md](CHANGELOG.md)).
> Disponible para **macOS** 12 o posterior (Apple Silicon e Intel).

## ¿Por qué no otra app?

Las notas con contraseña, como las bloqueadas de Notas de Apple, protegen lo que hay en
el disco. Pero en cuanto las abres, cualquier programa con permiso de grabación de
pantalla o de accesibilidad, justo los que piden los agentes que controlan tu
ordenador, puede hacer una captura, leer el texto de la ventana o pulsar ⌘A ⌘C por ti.

`notes` está hecha para ese momento: con la nota abierta, la ventana no sale
en las capturas, no publica su texto, ignora las teclas y los clics que no vienen de tu
teclado y tu ratón, y lo que copias se borra del portapapeles al minuto.

![notes en modo oscuro con el tema Liquid Glass: carpetas y subcarpetas a la izquierda, una nota con lista de tareas y dos adjuntos a la derecha](docs/captura.png)

## Qué protege y qué no

Un agente de IA que controla tu ordenador puede leer tus archivos, hacer capturas de
pantalla, leer el contenido de las ventanas y pulsar y teclear por ti. `notes` está
pensada para que, aun así, no pueda leer tus notas.

| Un programa en tu máquina (p. ej. un agente de IA) que… | ¿Puede leer tus notas? |
|---|---|
| lee los archivos del disco | **No.** El baúl está cifrado. |
| borra o estropea los archivos del disco | **No puede leerlas, pero sí hacerte perderlas.** Ningún programa puede impedir que otro con acceso a tus archivos los borre: guarda copias del baúl en otro sitio (Ajustes → Baúl… → Exportar copia…). Las copias van cifradas igual que el baúl; si las guardas en la nube, todo depende de la [contraseña](docs/seguridad.md#10-contraseñas-fuertes-el-medidor-avisa-de-las-débiles). |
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
cuando no lo uses; la app lo hace sola tras un rato sin actividad y al suspenderse el Mac
o bloquearse la pantalla.

Cómo lo consigue cada protección, qué cuesta y qué no cubre:
[docs/seguridad.md](docs/seguridad.md). Lo que se cifra y cómo:
[Criptografía](docs/seguridad.md#criptografía).

## Instalar

Las releases se compilan en GitHub, no en el ordenador de nadie, con su SHA-256 y su
atestación de procedencia (`gh attestation verify`), que prueba que el paquete salió de
este código y de `.github/workflows/release.yml`.

Descárgala de [Releases](https://github.com/Pipais/notes/releases/latest): cada versión
trae `notes-X.Y.Z-macos-universal.zip` (Apple Silicon e Intel) y su SHA-256. Requiere
macOS 12 o posterior; de momento solo se ha probado en macOS 27 con Apple Silicon.

1. Comprueba que el archivo es el publicado:
   ```sh
   shasum -a 256 notes-X.Y.Z-macos-universal.zip   # igual que el de la release
   gh attestation verify notes-X.Y.Z-macos-universal.zip --repo Pipais/notes
   ```
2. Descomprímelo y arrastra `notes.app` a Aplicaciones.
3. La primera vez macOS avisará de que no puede comprobar la app: está firmada ad hoc
   (con el [runtime endurecido](docs/seguridad.md#13-la-app-firmada-con-el-runtime-endurecido)),
   sin cuenta de desarrollador de Apple. Ábrela una vez y en Ajustes del Sistema →
   Privacidad y seguridad pulsa «Abrir igualmente». Hazlo solo si el paso 1 ha salido
   bien: es tu decisión de fiarte de ese archivo.
4. Para comprobar la firma ya instalada: `codesign -dv /Applications/notes.app` debe decir
   `flags=0x10002(adhoc,runtime)`.

Para que macOS no avise haría falta firmarla con Developer ID y notarizarla (ver
`TODO.md`). Dentro de `notes.app` (`Contents/Resources`) van la licencia de `notes`
(`LICENSE`) y la de cada librería que lleva (`LICENCIAS-TERCEROS.txt`).

Las versiones 0.2.0 y 0.3.0 trajeron también paquetes `.deb` preliminares para Debian 13.
Linux ya no tiene soporte: esos paquetes no recibirán arreglos de seguridad.

## Qué hace

- Editor Markdown propio en una sola hoja con vista previa en vivo (la primera línea es el
  título grande; soporta encabezados `#`/`##`/`###`, **negrita** `⌘B`, *cursiva* `⌘I`,
  `código` `⌘E`, ~~tachado~~ `⇧⌘X`, bloques de código cercados ```` ``` ```` con etiqueta
  de idioma, listas con continuación automática, casillas `- [ ]` clicables, citas,
  separadores, enlaces `[texto](url)` seguros que solo se abren con `⌘+clic`,
  barra de formato plegable en la cabecera y modo «Ver Markdown sin formato» en el menú
  `⋯`, con columna de lectura centrada y buffer/deshacer en `Zeroizing`), que se guarda
  cifrado mientras escribes.
- Interfaz en español o en inglés (Ajustes → Idioma / Language, o el botón de debajo de
  la tarjeta de la pantalla de bloqueo). Cambia al momento; la elección se guarda en el
  archivo `idioma`, junto a los baúles.
- Varios baúles, cada uno con su contraseña: se elige cuál abrir en la pantalla de
  bloqueo, y sale el último que abriste. Con el baúl abierto, en Ajustes → Baúl… se le
  cambia el nombre o se elimina (zona "Peligro": hay que escribir su nombre, y va a la
  Papelera del sistema, cifrado, de donde se puede recuperar).
- Copias de seguridad: Ajustes → Baúl… → Exportar copia… guarda una copia cifrada donde
  quieras (un USB, la nube…), que se abre con la contraseña que tenía el baúl al
  exportarla. Para recuperarla, o para llevar tus notas a otro equipo: en la pantalla de
  bloqueo, desplegable de baúles → Abrir una copia… (también puedes hacer doble clic en el
  archivo `.vault` desde el Finder; la app pide confirmación antes de añadir la copia
  cifrada).
- Adjuntar archivos a una nota (⋯ → Adjuntar archivo…, arrastrándolos desde el Finder
  o pegando una imagen desde el portapapeles con ⌘V directamente en memoria), de hasta 50 MB cada uno. Se guardan cifrados; las imágenes se ven dentro
  de la app y de los demás se puede guardar una copia (sin cifrar, con aviso).
- Compartir una nota (⋯ → Compartir…): como baúl cifrado con una contraseña nueva, que
  quien lo reciba abre en `notes` con "Abrir una copia…" (o con doble clic en el Finder),
  o como Markdown sin cifrar, con aviso.
- Importar notas de archivos Markdown o de texto (Ajustes → Importar notas…): cada
  archivo es una nota (el título, su primer encabezado `#` o el nombre del archivo) y
  cada carpeta elegida, una carpeta del baúl con las mismas subcarpetas. Los originales no se
  tocan: siguen sin cifrar en el disco y la app avisa de que conviene borrarlos.
- Carpetas y subcarpetas para organizarlas (⋯ → Nueva subcarpeta), y una papelera: lo
  eliminado se puede restaurar durante 30 días; después se borra del todo. Las notas se
  arrastran a una carpeta, a la papelera o al hueco de la lista (sin carpeta); sacarlas
  de la papelera así las restaura. Las carpetas se arrastran dentro de otra o al hueco
  de la lista (primer nivel), o se mueven con ⋯ → Mover a; eliminar una manda a la
  papelera las notas de todas sus subcarpetas. Las carpetas plegadas se recuerdan
  (cifradas, dentro del baúl) y la barra lateral se ensancha arrastrando su borde (doble
  clic: ancho por defecto). La app no pregunta antes de eliminar: la barra de abajo
  ofrece «Deshacer» durante 10 segundos (también al borrar del todo o vaciar la
  papelera).
- Cada nota muestra cuándo se cambió ("hace 5 min", "ayer", "3 dic"). Se pueden fijar
  arriba (⋯ → Fijar arriba) y ordenar por última modificación, fecha de creación o
  título (Ajustes → Ordenar notas); el orden se guarda cifrado dentro del baúl.
- Buscar en todas las notas (⇧⌘F), en título, texto y nombres de adjuntos,
  sin distinguir mayúsculas ni tildes (palabras sueltas o frases exactas entre comillas
  `"…"`), también en la papelera; y dentro de la nota abierta (⌘F). La búsqueda
  se hace en memoria, sobre el baúl abierto: no se guarda ningún índice en el disco.
- Atajos de teclado que se pueden cambiar en Ajustes → Atajos de teclado: buscar en todas
  (⇧⌘F), buscar en la nota (⌘F), nota nueva (⌘N), carpeta nueva (⇧⌘N), nota de arriba y de
  abajo (fn⌃↑ y fn⌃↓), mandar la nota a la papelera (⇧⌘⌫), mostrar u ocultar la barra
  lateral (⌃⌘S) y bloquear (⌘L).
- Nota rápida desde cualquier app (⌃⌥N): abre una ventana pequeña para apuntar
  algo, con las mismas protecciones que la principal; cada vez es una nota nueva que se
  guarda cifrada mientras escribes. Si el baúl está bloqueado, primero pide la
  contraseña. El atajo no escucha el teclado ni pide permisos.
- Modo claro, oscuro o el del sistema, temas visuales en Ajustes → Tema (**Clásico**,
  **Liquid Glass** con `NSGlassEffectView` nativo en macOS 26+ y **Papel**) y corrector
  ortográfico 100% local y sin autocorrección en Ajustes → Ortografía (**Español e inglés**
  por defecto, **Español**, **Inglés** o **Desactivado**): subraya en rojo ondulado las
  posibles faltas (saltando código, URLs, siglas y `camelCase`) y muestra sugerencias y
  «Ignorar en esta sesión» al hacer clic o clic derecho sobre la palabra.
- Comprobación opcional de nuevas versiones en Ajustes → Actualizaciones (**apagada por
  defecto**: solo se conecta a GitHub si la activas o pulsas «Comprobar ahora», una vez al
  día, sin enviar datos de tus notas y sin descargar ni instalar nada automáticamente).
- Ajustes → Acerca de notes… (también en el menú notes → Acerca de notes): la
  versión instalada, la licencia de `notes` y los avisos de licencia de las librerías
  que lleva.
- Se bloquea a mano, tras un rato sin actividad (5 minutos si no eliges otro tiempo) y
  en cuanto el Mac se suspende o se bloquea la pantalla. Se puede cambiar la
  contraseña.
- Al crear un baúl o cambiar la contraseña (de al menos 10 caracteres), un medidor dice
  lo difícil que es de adivinar y qué falla. Usa [zxcvbn](https://github.com/shssoichiro/zxcvbn-rs)
  con las 30.000 palabras más usadas en español, así que una frase de tres palabras
  comunes ("gato azul mesa") ya no sale "muy buena".
- Cada cambio se guarda entero o no se guarda (nunca a medias), con una copia `.bak` de
  la versión anterior: si el baúl se estropea, la pantalla de bloqueo ofrece recuperarlo
  desde ella. Un mismo baúl no se puede abrir en dos ventanas a la vez.

## Desarrollo

- `crates/notes-core`: formato del baúl y cifrado. Sin interfaz ni código de plataforma.
- `crates/notes-app`: aplicación de escritorio con [GPUI](https://www.gpui.rs) y gpui-kit.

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

Para usar `notes` a diario, instala `notes.app` (el binario de `cargo run` no tiene el
[runtime endurecido](docs/seguridad.md#13-la-app-firmada-con-el-runtime-endurecido)). Para
probar sin tocar tu baúl, usa `NOTES_VAULT=/ruta/temporal.vault`. El resto de la guía de
desarrollo está en `AGENTS.md`.

## Avisar de un fallo de seguridad

En privado, desde la pestaña **Security** del repositorio → **Report a vulnerability**,
nunca en un issue público. Qué se considera un fallo y qué contar: `SECURITY.md`.

## Licencia

[MIT](LICENSE). Las licencias de las librerías que usa (y de los diccionarios ortográficos
`es_ES` y `en_US` y de la lista de palabras frecuentes del medidor de contraseñas, sacada
de Google Books Ngram con licencia CC BY 3.0, que van incrustados) van en `notes.app`
(`Contents/Resources/LICENCIAS-TERCEROS.txt`) y se pueden leer en la propia app (Ajustes → Acerca de notes… → Licencias de terceros).

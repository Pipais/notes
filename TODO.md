# TODO

Lista de trabajo de `notes`. Al terminar algo, bórralo de aquí en el mismo commit.

**De momento solo trabajamos en la versión de macOS**, para simplificar. Lo de Windows
y Linux queda al final, en "Más adelante".

## Seguridad

- **Bloquear al suspender el Mac o al bloquear la pantalla.** Es un fallo: el
  autobloqueo mide el tiempo con `Instant`, que en macOS no avanza mientras el Mac
  duerme. Si se cierra la tapa con el baúl abierto, al día siguiente sigue abierto.
  Escuchar `NSWorkspaceWillSleepNotification` y `com.apple.screenIsLocked` y bloquear
  en el acto. Comprobarlo de verdad (suspender y bloquear la pantalla con el baúl
  abierto) y explicarlo en el README.
- **Medidor de fuerza de la contraseña** al crear un baúl y al cambiar la contraseña.
  Todo depende de ella: quien copie el archivo puede probar contraseñas sin límite,
  solo frenado por Argon2. Avisar si es débil (longitud, palabras comunes) sin
  impedirla. Mirar si hay un crate pequeño y fiable (p. ej. `zxcvbn`) o hacer algo
  simple; nada de enviar la contraseña a ningún sitio.
- **Elegir el tiempo de autobloqueo.** Hoy el baúl se bloquea a los 5 minutos sin
  usarlo. Poder elegirlo (p. ej. 5 min, 15 min, 1 hora, solo al suspender el Mac) y
  guardarlo junto a `apariencia`. Con el baúl abierto ya protegen las demás defensas;
  más tiempo abierto solo importa frente a root, que puede leer la memoria. Explicarlo
  en el README.

## Organización

- **Renombrar y eliminar baúles.** Hoy se pueden crear y elegir, pero no cambiarles el
  nombre ni borrarlos desde la app.
- **Buscar en todas las notas.** Hoy solo se busca dentro de la nota abierta. Un campo
  arriba de la barra lateral que filtre por título y texto, en memoria (nada al disco).
- **Atajos de teclado.** ⌘N nota nueva, ⌘L bloquear ya, ⌘⇧F buscar en todas, ⌘⌫
  eliminar la nota, ⌘\ mostrar u ocultar la barra lateral.
- **Ordenar y fijar notas.** Mostrar la fecha de modificación en cada fila ("hace 2
  horas"; el baúl ya la guarda), ordenar por fecha o por título y fijar notas arriba.
  Fijar cambia el formato del baúl: ver la regla 5 de `AGENTS.md`.

## Copias e importar

- **Exportar una copia del baúl.** Si el archivo se borra o se estropea, se pierde
  todo: el `.bak` está en la misma carpeta. Un botón que guarde una copia cifrada donde
  elija el usuario (USB, iCloud Drive…); sirve también para pasar las notas a otro Mac.
  Va cifrada, así que es seguro tenerla fuera. Pensar también cómo abrir o recuperar
  desde una copia.
- **Importar notas** desde archivos Markdown o de texto (Apple Notes no exporta fácil).
  Los originales siguen en claro en el disco: avisar de que conviene borrarlos.

## Archivos y compartir

Las dos tocan el modelo de amenazas: hay que decidir el diseño antes de programar.

- **Adjuntar archivos a una nota.** Se guardarían cifrados dentro del baúl (ojo con
  el límite de 256 MiB del archivo y con que cada guardado vuelve a cifrarlo todo).
  Abrir un adjunto con otra app obliga a escribirlo en claro en el disco, lo que
  choca con la regla 2 de `AGENTS.md`. Quizá solo se puedan ver dentro de `notes`, o
  exportar a propósito con un aviso.
- **Compartir una nota.** En cuanto sale del baúl, cualquier programa puede leerla;
  el portapapeles tampoco es seguro. Opciones: exportar con un aviso claro, o
  compartir cifrado (p. ej. un archivo protegido con otra contraseña).

## Empaquetar como app

- **`notes.app` con icono**, para tenerla en Aplicaciones y en el Dock sin `cargo run`.
  Firmarla (primero en local, sin cuenta de Apple) con el runtime endurecido, que
  refuerza las protecciones contra depuradores e inyección de código. Es el paso previo
  a Touch ID (ver "A muy largo plazo").

## Por comprobar

- Probar a mano que Escape cierra el formulario de cambio de contraseña.

## A largo plazo

- **VoiceOver sin exponer las notas.** La app se crea sin accesibilidad para que otros
  programas no lean el contenido, así que los lectores de pantalla no pueden usarla.
  Para recuperarlos sin abrir la puerta, gpui-kit tendría que permitir publicar los
  controles sin el texto de los campos (hoy solo lo oculta en los de contraseña).

- **Subcarpetas.** El formato ya guarda la carpeta madre (siempre vacía de momento),
  así que no hace falta otra versión del formato para añadirlas.
- **Arrastrar notas a una carpeta.** Hoy se mueven con ⋯ → "Mover a".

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

- **Touch ID con el llavero de macOS.** La primera vez se abre con la contraseña y la
  clave del baúl se guarda en el llavero protegida con Touch ID
  (`SecAccessControl` con `biometryCurrentSet`); después basta el dedo. Tras reiniciar
  o cambiar las huellas vuelve a pedir la contraseña. macOS solo da la clave a la app
  firmada y con el dedo puesto, así que un agente no la consigue. Requisitos: cuenta
  de desarrollador de Apple (99 $/año), empaquetar `notes` como `.app` firmada con
  runtime endurecido y el permiso del llavero (`keychain-access-groups`, con perfil de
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

## Más adelante (Windows y Linux)

- Ignorar teclas y clics sintéticos con el baúl abierto, entrada segura contra
  registradores de teclas y portapapeles protegido (hoy solo en macOS; fuera de macOS
  copiar desde la app no hace nada).
- Windows: proteger la memoria del proceso (ver "Limitaciones conocidas" en
  `AGENTS.md`).

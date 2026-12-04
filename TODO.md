# TODO

Lista de trabajo de `notes`. Al terminar algo, bórralo de aquí en el mismo commit.

**De momento solo trabajamos en la versión de macOS**, para simplificar. Lo de Windows
y Linux queda al final, en "Más adelante".

## Seguridad (prioritario)

- **La accesibilidad de macOS expone el texto de las notas.** Con el baúl abierto,
  cualquier programa con permiso de Accesibilidad (los agentes que controlan el
  ordenador lo tienen) puede leer el título y el cuerpo de la nota abierta, y también
  escribir en ellos, aunque la ventana esté excluida de las capturas. Los campos de
  contraseña sí salen ocultos.
  - Comprobado: creando la app con `Application::new_inaccessible` solo queda visible
    el marco de la ventana (cerrar, minimizar, título); ni notas, ni títulos, ni
    botones. La app funciona igual con ratón y teclado, pero VoiceOver deja de servir.
  - Alternativa parcial: gpui-kit solo oculta el texto de los campos de tipo
    contraseña (`InputContentType::Password`), y ese tipo tiene efectos secundarios
    (macOS lo trata como contraseña). Ocultar solo el texto exigiría cambiar gpui-kit,
    y aun así la accesibilidad podría pulsar botones y escribir.
- **Pulsaciones de teclado sintéticas** (por comprobar). Un programa con permiso de
  Accesibilidad puede mandar teclas a la ventana aunque no esté delante (así se manejó
  la app al probarla). Podría hacer Cmd+A y Cmd+C en una nota abierta y leer el
  portapapeles. Habría que ver si se pueden distinguir y rechazar los eventos que no
  vienen del teclado real.

## Organización

- **Varios baúles.** Crear otros baúles y elegir cuál abrir desde la pantalla de
  bloqueo. Cada uno con su propia contraseña.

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

## Por comprobar

- Probar a mano que Escape cierra el formulario de cambio de contraseña.

## A largo plazo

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

## Más adelante (Windows y Linux)

- Windows: proteger la memoria del proceso (ver "Limitaciones conocidas" en
  `AGENTS.md`).

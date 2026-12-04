# TODO

Lista de trabajo de `notes`. Al terminar algo, bórralo de aquí en el mismo commit.

**De momento solo trabajamos en la versión de macOS**, para simplificar. Lo de Windows
y Linux queda al final, en "Más adelante".

## Seguridad (prioritario)

- **Registro de teclas (Monitorización de entrada).** Un programa con ese permiso ve todo
  lo que se teclea, incluidas la contraseña y las notas. macOS tiene "entrada segura"
  (`EnableSecureEventInput`), que lo impide mientras está activa; es lo que usan los
  campos de contraseña y la "Entrada de teclado segura" de Terminal. Activarla mientras
  la ventana de `notes` está delante.
- **Portapapeles.** Lo que copias de una nota queda a la vista de cualquier programa.
  Vaciarlo al cabo de unos segundos si sigue teniendo lo copiado desde la app, como
  hacen los gestores de contraseñas.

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

## Más adelante (Windows y Linux)

- Ignorar teclas y clics sintéticos con el baúl abierto (hoy solo en macOS).
- Windows: proteger la memoria del proceso (ver "Limitaciones conocidas" en
  `AGENTS.md`).

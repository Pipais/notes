# TODO

Lista de trabajo de `notes`. Al terminar algo, bórralo de aquí en el mismo commit.

**De momento solo trabajamos en la versión de macOS**, para simplificar. Lo de Windows
y Linux queda al final, en "Más adelante".

## Organización

- **Carpetas dentro del baúl** para agrupar las notas.
  Cambia el formato: hay que subir `VERSION` y seguir leyendo los baúles v1
  (regla 5 de `AGENTS.md`). Los nombres de carpeta se cifran como el resto.
  - Botón para cambiar el nombre de una carpeta.
- **Papelera.** Al eliminar, la nota va a la papelera en lugar de desaparecer; desde
  ahí se puede restaurar o borrar del todo. También cambia el formato: conviene
  hacerlo en la misma subida de versión que las carpetas.
- **Varios baúles.** Crear otros baúles y elegir cuál abrir desde la pantalla de
  bloqueo. Cada uno con su propia contraseña.

## Interfaz

- **Modo oscuro y modo claro**, con opción de seguir al sistema.
- **Botón de nueva nota con icono** en lugar de "+ Nueva".
- **Botón para colapsar la barra lateral.**
- **Buscar una palabra dentro de la nota**, con un botón y resaltando las
  coincidencias.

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

# Novedades

Lo que cambia en cada versión de `notes`. Al publicar una release, el flujo
`.github/workflows/release.yml` copia la sección de esa versión en las notas de la
release (con `scripts/novedades.sh`) y falla si no existe: añádela en el mismo PR que
sube la versión.

## 0.3.0

**Un editor nuevo**
- Título y texto en una sola hoja, con el Markdown aplicado mientras escribes (los
  `#`, `**`… solo se ven en la línea en la que estás). Listas y casillas que siguen
  solas, bloques de código, citas y una barra de formato que se puede esconder.
- Enlaces seguros: solo `https`, `http` y `mailto`, y se abren con ⌘+clic (Ctrl+clic en
  Linux). Las imágenes remotas nunca se cargan.
- «Ver Markdown sin formato» para ver el texto tal cual.
- Seleccionar arrastrando también en notas largas: se desplaza sola al llegar al borde.
- El texto y el historial de deshacer se borran de memoria al cambiar de nota, bloquear
  o salir.

**Escribir y buscar**
- Corrector ortográfico en español e inglés, entero dentro de la app: el texto no sale
  de `notes` ni se escribe en el disco. Subraya y sugiere; nunca corrige solo.
- Pegar una imagen (⌘V) la añade a la nota como adjunto cifrado, sin pasar por el
  disco.
- La búsqueda encuentra también los adjuntos por su nombre, y frases exactas entre
  comillas (`"factura de luz"`).

**Aspecto y uso diario**
- Temas: Clásico, Liquid Glass (vidrio nativo en macOS 26 o posterior) y Papel, en
  claro u oscuro. En macOS, la ventana sigue fuera de las capturas con todos.
- Las carpetas se abren y se cierran con un clic, con una animación suave.
- En macOS, los archivos `.vault` se abren con doble clic desde el Finder.
- «Acerca de notes» (en Ajustes y en el menú notes): versión, licencia y los avisos de
  licencia de las librerías que lleva.

**Fiabilidad**
- ⌘Q (Ctrl+Q en Linux) guarda lo pendiente y borra lo copiado antes de salir.
- Un mismo baúl no se puede abrir en dos ventanas a la vez.
- Si un baúl aparece dañado y su copia `.bak` está bien, la pantalla de bloqueo ofrece
  recuperarlo, sin pisar nunca un baúl sano.

**Red: solo si la activas**
- Aviso de versiones nuevas en Ajustes → Actualizaciones, **apagado por defecto**. Hasta
  que lo actives (o pulses «Comprobar ahora») `notes` no se conecta a nada. Activado,
  pregunta a GitHub una vez al día qué versión es la última; nunca descarga ni instala
  nada.

Linux (Debian 13) sigue siendo una versión preliminar: ver «Qué protege y qué no» en el
README.

## 0.2.0

- Versión preliminar para Debian 13 (Trixie), `amd64` y `arm64`, en paquetes `.deb`. En
  Linux, GNOME y KDE dejan que otros programas de tu usuario registren lo que tecleas y
  manejen la app, y `notes` lo avisa con una franja amarilla.
- Portapapeles protegido y bloqueo al suspender o bloquear la pantalla también en Linux.

## 0.1.0

- Primera versión publicada, para macOS 12 o posterior (Apple Silicon e Intel).

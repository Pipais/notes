# Seguridad

`notes` existe para que un programa con acceso a tu máquina, como un agente de IA, no
pueda leer tus notas. Un fallo que lo permita es el más grave que puede tener, así que
gracias por avisar.

## Cómo avisar de un fallo

**En privado, nunca en un issue público.** Usa el aviso privado de vulnerabilidades de
GitHub: pestaña **Security** del repositorio → **Report a vulnerability**. Solo lo ven
quienes mantienen el proyecto hasta que se publica el arreglo.

Cuenta:

- Qué consigue el ataque (leer notas, la contraseña, los adjuntos, saltarse una
  protección…) y con qué permisos parte el atacante (usuario normal, accesibilidad,
  grabación de pantalla, root…).
- Los pasos para reproducirlo, la versión de `notes` y de macOS, y si usas `notes.app` de
  una release o un binario compilado por ti.

**No mandes baúles ni notas reales**, tuyos ni de nadie. Si hace falta un baúl, crea uno
de prueba con datos inventados y di su contraseña.

## Qué se considera un fallo

Cualquier cosa que contradiga lo que promete el README en "Qué protege y qué no" o
[docs/seguridad.md](docs/seguridad.md). Por ejemplo:

- Leer las notas, sus títulos, los adjuntos o la contraseña a partir de los archivos del
  disco, sin la contraseña.
- Con el baúl abierto y sin ser administrador: leer la memoria de la app, capturar su
  ventana, leer su contenido por accesibilidad, mandarle teclas o clics, registrar lo
  que se teclea mientras está delante, o cargar código en `notes.app`.
- Que el texto en claro de una nota o un adjunto acabe en el disco, en un log o en el
  portapapeles más allá de lo documentado.
- Que el baúl no se bloquee cuando debe (autobloqueo, suspender el Mac, bloquear la
  pantalla).
- Fallos en el formato del baúl o en cómo se usan Argon2id y XChaCha20-Poly1305.

## Qué no se considera un fallo

Los límites que el README y `docs/seguridad.md` ya reconocen, porque ningún programa
puede evitarlos:

- Un atacante con permisos de root o administrador mientras el baúl está abierto.
- Un teclado o ratón virtual instalado como extensión del sistema con tu aprobación.
- Borrar o estropear los archivos del baúl (se puede hacer, pero no leerlo; para eso
  están las copias).
- Lo que está en la lista de "Limitaciones conocidas" de `AGENTS.md`.

Si crees que alguno de estos límites se puede cerrar, también interesa saberlo, pero
puedes contarlo en un issue normal.

## Versiones con soporte

Solo la última release. Los arreglos de seguridad salen como una versión nueva.

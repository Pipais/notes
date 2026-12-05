# TODO

Lista de trabajo de `notes`. Al terminar algo, bórralo de aquí en el mismo commit.

**De momento solo trabajamos en la versión de macOS**, para simplificar. Lo de Windows
y Linux queda al final, en "Más adelante".

## Publicar

En este orden, para que la primera release ya salga con atestación de procedencia (GitHub
solo las da en repositorios públicos y no se pueden añadir a una release ya hecha):

1. **Revisar antes de abrirlo:** el README como portada del proyecto, que no haya nada
   privado en el historial (commits, PR, comentarios; los autores ya usan la dirección
   `noreply` de GitHub) y la licencia (MIT o Apache-2.0).
2. **Pasar el repositorio a público** (GitHub → Settings → General → Danger Zone).
3. **Probar el flujo sin publicar:** Actions → Release → "Run workflow"
   (`gh workflow run release.yml`) y descargar el .zip del artefacto para comprobarlo.
4. **Publicar la `v0.1.0`:** `git tag v0.1.0 && git push origin v0.1.0` (ver "Publicar
   una release" en `AGENTS.md`) y comprobar la descarga con
   `gh attestation verify … --repo Pipais/notes`.

## Archivos

Toca el modelo de amenazas: hay que decidir el diseño antes de programar.

- **Adjuntar archivos a una nota.** Lo propuesto: cada adjunto en su propio archivo
  cifrado con la clave del baúl, con nombre aleatorio, en una carpeta junto al baúl
  (así cada autoguardado no vuelve a cifrar los adjuntos y no se ven sus nombres; sí
  cuántos hay y cuánto ocupan). Imágenes, vistas dentro de `notes`; el resto, solo
  "Guardar una copia…" con aviso de que queda sin cifrar. Nunca abrirlos con otra app:
  obligaría a escribirlos en claro en el disco (regla 2 de `AGENTS.md`). Cambia el
  formato del baúl.

## A largo plazo

- **Diccionario en español para el medidor de contraseñas.** zxcvbn solo trae
  diccionarios en inglés y valora de más las frases en español ("gato azul mesa" sale
  "muy buena"). Habría que añadir una lista de palabras frecuentes en español (unas
  10.000, con licencia compatible) como diccionario propio.

- **VoiceOver sin exponer las notas.** La app se crea sin accesibilidad para que otros
  programas no lean el contenido, así que los lectores de pantalla no pueden usarla.
  Para recuperarlos sin abrir la puerta, gpui-kit tendría que permitir publicar los
  controles sin el texto de los campos (hoy solo lo oculta en los de contraseña).

- **Subcarpetas.** El formato ya guarda la carpeta madre (siempre vacía de momento),
  así que no hace falta otra versión del formato para añadirlas.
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

- **Firmar las releases con Developer ID y notarizarlas.** Con la misma cuenta de
  desarrollador de Apple que pide Touch ID: así macOS no avisa al abrir la `notes.app`
  descargada. Se haría en `.github/workflows/release.yml`, con el certificado y las
  credenciales de notarización como secretos del repositorio, sin quitar el runtime
  endurecido.
- **Touch ID con el llavero de macOS.** La primera vez se abre con la contraseña y la
  clave del baúl se guarda en el llavero protegida con Touch ID
  (`SecAccessControl` con `biometryCurrentSet`); después basta el dedo. Tras reiniciar
  o cambiar las huellas vuelve a pedir la contraseña. macOS solo da la clave a la app
  firmada y con el dedo puesto, así que un agente no la consigue. Requisitos: cuenta
  de desarrollador de Apple (99 $/año), firmar `notes.app` con ella (hoy se firma ad
  hoc con `scripts/empaquetar-macos.sh`) y el permiso del llavero (`keychain-access-groups`, con perfil de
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
- Bloquear al suspender o al bloquear la pantalla: en Linux, `PrepareForSleep` y
  `Lock` de logind (D-Bus); en Windows, `WM_POWERBROADCAST` y
  `WTSRegisterSessionNotification`. El reloj del autobloqueo ya cuenta el tiempo
  suspendido en Linux (`CLOCK_BOOTTIME`); en Windows, comprobar si `Instant` lo cuenta.
- Eliminar un baúl desde la app (mandarlo a la papelera del sistema): hoy solo en
  macOS (`trash.rs`).
- Windows: proteger la memoria del proceso (ver "Limitaciones conocidas" en
  `AGENTS.md`).

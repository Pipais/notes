# Decisiones de seguridad

`notes` existe para que un programa con acceso a tu máquina, como un agente de IA, no
pueda leer tus notas. El resumen de qué protege y qué no está en el
[README](../README.md#qué-protege-y-qué-no); aquí va cada protección en detalle: qué
protege, cómo, qué cuesta y qué no cubre.

Contenido:

- [1. Todo cifrado en el disco](#1-todo-cifrado-en-el-disco)
- [2. La memoria de la app, cerrada a otros programas](#2-la-memoria-de-la-app-cerrada-a-otros-programas)
- [3. Fuera de las capturas de pantalla](#3-fuera-de-las-capturas-de-pantalla)
- [4. Sin accesibilidad](#4-sin-accesibilidad)
- [5. Solo el teclado y el ratón reales, con el baúl abierto](#5-solo-el-teclado-y-el-ratón-reales-con-el-baúl-abierto)
- [6. Entrada segura: nadie más ve lo que tecleas](#6-entrada-segura-nadie-más-ve-lo-que-tecleas)
- [7. Lo que copias no se queda en el portapapeles](#7-lo-que-copias-no-se-queda-en-el-portapapeles)
- [8. Bloqueo automático, también al suspender el Mac](#8-bloqueo-automático-también-al-suspender-el-mac)
- [9. Cambiar la contraseña invalida la anterior de verdad](#9-cambiar-la-contraseña-invalida-la-anterior-de-verdad)
- [10. Contraseñas fuertes: el medidor avisa de las débiles](#10-contraseñas-fuertes-el-medidor-avisa-de-las-débiles)
- [11. El texto en claro nunca toca el disco](#11-el-texto-en-claro-nunca-toca-el-disco)
- [12. Los nombres de los baúles se ven](#12-los-nombres-de-los-baúles-se-ven)
- [13. La app, firmada con el runtime endurecido](#13-la-app-firmada-con-el-runtime-endurecido)
- [14. Adjuntos cifrados aparte, cada uno con su clave](#14-adjuntos-cifrados-aparte-cada-uno-con-su-clave)
- [15. Comprobación de actualizaciones (apagada por defecto)](#15-comprobación-de-actualizaciones-apagada-por-defecto)
- [16. Enlaces seguros en el editor y sin imágenes remotas](#16-enlaces-seguros-en-el-editor-y-sin-imágenes-remotas)
- [17. Abrir archivos `.vault` desde el Finder](#17-abrir-archivos-vault-desde-el-finder)
- [18. Corrector ortográfico 100% en proceso](#18-corrector-ortográfico-100-en-proceso)
- [19. Nota rápida desde cualquier app](#19-nota-rápida-desde-cualquier-app)
- [Excepciones para desarrollo](#excepciones-para-desarrollo)
- [Criptografía](#criptografía)

Cada protección cierra una forma concreta de leer tus notas. Algunas tienen un coste que
se acepta a propósito: el único objetivo de la app es que otro programa no pueda leerlas.

## 1. Todo cifrado en el disco

- **Qué protege:** el archivo del baúl. Es lo primero que vería un agente que lee tus
  archivos, tus copias de seguridad o tu nube.
- **Cómo:** la contraseña se convierte en una clave con Argon2id y todo el contenido
  (notas, títulos y carpetas) se cifra junto con XChaCha20-Poly1305, con relleno para no
  revelar cuánto has escrito. Detalles en [Criptografía](#criptografía).
- **Coste:** si olvidas la contraseña, las notas no se pueden recuperar. No se guarda en
  ningún sitio.

## 2. La memoria de la app, cerrada a otros programas

- **Qué protege:** las notas descifradas mientras el baúl está abierto, que viven en la
  memoria de la app.
- **Cómo:** la app impide que se le adjunte un depurador (`PT_DENY_ATTACH`) y que el
  sistema guarde volcados de su memoria (`RLIMIT_CORE = 0`). Así otro programa del mismo
  usuario no puede leerla. Además, el editor Markdown propio (`markdown_editor/`) guarda
  tanto el texto de la nota abierta como su historial de deshacer/rehacer en buffers
  `Zeroizing`, que se borran de memoria al cambiar de nota, bloquear o cerrar la app (las
  copias efímeras que moldea GPUI en pantalla y los campos auxiliares de `gpui-kit` siguen
  protegidos por el aislamiento de memoria del proceso).
- **Coste:** ninguno en el uso normal.
- **No cubre:** root/administrador (nada puede).

## 3. Fuera de las capturas de pantalla

- **Qué protege:** lo que se ve en la ventana. Los agentes que controlan el ordenador
  "miran" la pantalla haciendo capturas continuas.
- **Cómo:** la ventana se excluye de capturas y grabaciones
  (`NSWindow.sharingType = .none`); en ellas sale vacía, también con el tema Liquid Glass
  (`NSGlassEffectView` y capa transparente).
- **Coste:** tampoco puedes capturar ni compartir la ventana tú.

## 4. Sin accesibilidad

- **Qué protege:** el texto de la ventana. Las APIs de accesibilidad del sistema dejan a
  otro programa leer y escribir los campos de texto aunque la ventana no salga en las
  capturas. Es justo el permiso que piden los agentes que controlan el ordenador. Se
  comprobó: con la accesibilidad activa, se podía leer y modificar la nota abierta.
- **Cómo:** la app se crea sin accesibilidad (`Application::new_inaccessible`). Solo queda
  visible el marco de la ventana (título y botones de cerrar, minimizar y ampliar).
- **Coste:** VoiceOver y los demás lectores de pantalla no pueden usar la app.

## 5. Solo el teclado y el ratón reales, con el baúl abierto

- **Qué protege:** que otro programa use la app por ti. Un programa con permisos para
  inyectar eventos puede mandar teclas y clics a la ventana sin que se note: pulsar en
  una nota, hacer Cmd+A y copiar, y leer el portapapeles, o eliminar notas. Se comprobó
  que funcionaba aunque la app no tuviera accesibilidad.
- **Cómo:** el sistema marca cada evento con el proceso que lo generó; los del teclado y
  el ratón reales vienen del hardware. Con el baúl abierto, la app ignora las teclas y los
  clics que no vienen del hardware y lo avisa en la barra de estado. En la pantalla de
  bloqueo se permiten, para que un gestor de contraseñas pueda escribir la tuya (no dan
  ventaja a un atacante: el archivo cifrado ya está en el disco y, con la contraseña,
  podría descifrarlo sin la app).
- **Coste:** con el baúl abierto no funciona nada que teclee o pulse por ti: gestores de
  contraseñas que escriben solos, expansores de texto, Keyboard Maestro, Control
  Universal, compartir pantalla o control remoto. Karabiner y los teclados y ratones
  físicos sí funcionan.
- **No cubre:** un teclado o ratón virtual instalado como extensión del sistema, que
  llega como hardware (instalarlo exige tu aprobación).

## 6. Entrada segura: nadie más ve lo que tecleas

- **Qué protege:** lo que escribes, empezando por la contraseña. Un registrador de teclas
  vería tanto la contraseña al abrir el baúl como todo lo que escribes en las notas, sin
  necesidad de leer la ventana.
- **Cómo:** mientras la ventana de `notes` está delante, la app activa la entrada segura
  (`EnableSecureEventInput`): las teclas solo llegan a `notes` y los programas con permiso
  de Monitorización de entrada no reciben nada. Es lo mismo que hacen los campos de
  contraseña del sistema y la «Entrada de teclado segura» de Terminal. Se desactiva al
  cambiar a otra app.
- **Coste:** mientras `notes` está delante, las apps que escuchan el teclado no ven lo que
  tecleas: no funcionan las abreviaturas de TextExpander ni los atajos de Keyboard Maestro
  o BetterTouchTool que dependen de ello.
- **No cubre:** root ni un registrador instalado como controlador o extensión del sistema.

## 7. Lo que copias no se queda en el portapapeles

- **Qué protege:** lo que copias de una nota. El portapapeles es común a todo el sistema:
  cualquier programa puede leerlo sin pedir ningún permiso. Sin más, el texto copiado se
  quedaría ahí indefinidamente, se guardaría en los gestores de historial del
  portapapeles y, con el portapapeles universal, viajaría a tu iPhone o tu iPad.
- **Cómo:** la app hace la copia ella misma en lugar de dejársela a los campos de texto,
  sin escribir archivos temporales ni usar programas externos:
  - La marca como solo de este Mac (no viaja a tus otros dispositivos) y como confidencial
    y temporal (el convenio de nspasteboard.org, para que Raycast, Alfred, Maccy, Paste…
    no la guarden).
  - La borra al cabo de un minuto, al bloquear y al cerrar la app, pero solo si el
    portapapeles sigue teniendo lo que copiaste de `notes`: si has copiado otra cosa
    después, no se toca.
- **Coste:** tienes un minuto para pegar; después hay que volver a copiar. Lo copiado no
  llega a tus otros dispositivos.
- **No cubre:** un programa que lea el portapapeles durante ese minuto, ni un gestor de
  historial que no respete la marca confidencial.

## 8. Bloqueo automático, también al suspender el Mac

- **Qué protege:** el baúl abierto y olvidado. Mientras está abierto, las notas están en
  memoria y root podría leerlas; cuanto menos tiempo esté abierto, menos ocasiones hay.
  También el equipo que se queda dormido con el baúl abierto: al despertarlo, tú o quien
  lo tenga delante vería las notas, y mientras duerme su memoria puede acabar en la imagen
  de hibernación del disco.
- **Cómo:**
  - Se bloquea tras un tiempo sin actividad que eliges en Ajustes → Bloqueo automático
    o pulsando el texto de abajo a la derecha: 1, 5 (por defecto), 15 o 30 minutos,
    1 hora, o solo al suspender o bloquear la pantalla.
  - Ese tiempo se guarda **cifrado dentro de cada baúl**, no en un archivo aparte. Un
    archivo de ajustes sin cifrar lo podría editar cualquier programa para alargar el
    tiempo y que el baúl siguiera abierto más rato sin que lo notaras; dentro del baúl,
    nadie puede cambiarlo sin la contraseña. Por eso cada baúl tiene el suyo.
  - Se bloquea en el acto al suspenderse el Mac, bloquearse la pantalla o cambiar a otro
    usuario, mediante las notificaciones del sistema, y la pantalla de bloqueo dice por
    qué. Comprobado: al cerrar la tapa, el baúl se bloqueó 4,5 segundos antes de que el
    Mac se durmiera.
  - El tiempo sin actividad se mide con un reloj que sigue contando mientras el Mac
    duerme, por si se pierde el aviso. Antes se medía con `Instant`, que en macOS se para
    al dormir: con la tapa cerrada, el baúl seguía abierto al despertar aunque hubieran
    pasado días.
  - Al bloquear, el baúl y sus claves se borran de la memoria. (Los campos de texto de
    la interfaz guardan copias que no se pueden borrar; por eso importa que nadie más
    pueda leer esa memoria, punto 2.)
- **Coste:** hay que volver a escribir la contraseña, también al volver de la
  suspensión o del bloqueo de pantalla. Cuanto más largo el tiempo que elijas, más rato
  está el baúl abierto (ver la tabla [«Qué protege y qué no»](../README.md#qué-protege-y-qué-no): con el baúl
  abierto, root puede leerlo).
  "Solo al suspender o bloquear la pantalla" deja el baúl abierto mientras el equipo esté
  encendido y en uso.
- **No cubre:** un equipo que no se suspende ni se bloquea (la tapa cerrada con una
  pantalla externa conectada, o sin contraseña para desbloquear la pantalla); ahí solo
  queda el bloqueo por inactividad. Otro programa del usuario puede enviar un aviso falso
  de pantalla bloqueada y bloquear el baúl: es una molestia, pero no le da acceso a nada.

## 9. Cambiar la contraseña invalida la anterior de verdad

- **Qué protege:** el caso en que la contraseña se ha filtrado. Si solo se cambiara la
  forma de abrir la clave, quien conociera la antigua y tuviera una copia vieja del baúl
  seguiría pudiendo leer las versiones nuevas.
- **Cómo:** al cambiarla se genera una clave maestra nueva, se vuelve a cifrar todo y se
  reemplaza la copia `.bak`, que se abría con la anterior.
- **Coste:** ninguno. Las copias de seguridad que hayas hecho tú (p. ej. Time Machine)
  siguen abriéndose con la contraseña anterior.

## 10. Contraseñas fuertes: el medidor avisa de las débiles

- **Qué protege:** el archivo del baúl copiado. Quien lo tenga puede probar contraseñas
  en su propio equipo todo el tiempo que quiera; solo lo frena Argon2. Contra eso, lo
  único que sirve es una contraseña difícil de adivinar.
- **Cómo:** al crear un baúl y al cambiar la contraseña, una barra de 4 tramos dice si
  la nueva es muy débil, débil, mejorable, buena o muy buena, y qué falla (palabra
  común, año, fila del teclado…). La estimación es de
  [zxcvbn](https://github.com/shssoichiro/zxcvbn-rs) (de Dropbox), que reconoce
  contraseñas filtradas comunes, palabras, nombres, fechas, secuencias y repeticiones.
  Sus diccionarios son casi todos en inglés, así que le añadimos las 30.000 palabras
  más usadas en español (sacadas de Google Books, con y sin tildes), una lista corta de
  palabras típicas de contraseñas y el nombre del baúl: una palabra muy usada vale pocos
  intentos. Además, si quitando los espacios, guiones y puntos todo son palabras,
  fechas o patrones conocidos, se mide también así: un atacante prueba pocos
  separadores, y zxcvbn contaba cada uno como un carácter al azar. Los niveles los fijamos nosotros pensando en un atacante con el archivo y muchas GPU,
  unos 10.000 intentos por segundo contra Argon2: "débil" se adivina en horas,
  "mejorable" en días, "buena" en años y "muy buena" en siglos. Solo avisa: la app no
  impide usar una contraseña débil (sí exige un mínimo de 10 caracteres).
- **Coste:** unos 1,1 MB de diccionarios en la app (800 KB de zxcvbn y 270 KB de la
  lista española) y unos milisegundos por tecla al escribir la contraseña nueva. zxcvbn
  hace copias de la contraseña en memoria que no se borran al terminar, igual que el
  campo de texto; por eso importa que nadie más pueda leer esa memoria (punto 2). Nada
  sale de la app.
- **No cubre:** zxcvbn mide palabra a palabra, no frases hechas: "el gato de la casa
  azul" sale "muy buena" aunque un atacante que pruebe frases comunes la adivinaría
  antes. Tampoco conoce las palabras españolas menos usadas que las 30.000 primeras ni
  otros idiomas. Con el diccionario, tres palabras comunes ya no salen "muy buenas"
  ("gato azul mesa" sale "buena" y "casa perro amor", "mejorable"); para estar seguro,
  usa cuatro o más palabras sin relación entre ellas.

## 11. El texto en claro nunca toca el disco

- **Qué protege:** que las notas acaben sin cifrar en archivos temporales, cachés o
  registros que un agente sí podría leer.
- **Cómo:** la app no escribe nada sin cifrar salvo unos pocos archivos pequeños de
  preferencias junto a los baúles: `apariencia` (modo claro u oscuro), `tema` (tema visual),
  `idioma` (el de la interfaz: `es` o `en`),
  `ortografia` (idioma del corrector: `es+en`, `es`, `en` o `no`), `ultimo-baul` (el nombre
  del último baúl abierto, para que salga elegido al volver), `atajos` (las combinaciones
  de teclas), `barra-lateral` (su ancho) y `actualizaciones` (si activas la comprobación
  de versiones). Las carpetas plegadas, en cambio, van cifradas dentro del baúl: un
  archivo aparte con sus identificadores diría cuántas carpetas tienes y cuándo las tocas.
  También crea un archivo vacío `<baúl>.lock` junto a cada baúl abierto para impedir que
  dos ventanas de `notes` lo abran a la vez y se pisen los cambios.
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

## 12. Los nombres de los baúles se ven

- **Qué se acepta:** cada baúl es un archivo que se llama como el baúl
  (`Trabajo.vault`), así que su nombre, y cuántos baúles tienes, se ven sin abrirlos.
  Su contenido, no.
- **Por qué:** para poder elegir el baúl por su nombre en la pantalla de bloqueo. La
  alternativa, archivos con nombres genéricos y el nombre real cifrado dentro, obligaría
  a recordar cuál es "Baúl 1" y cuál "Baúl 2".
- **Cómo se compensa:** al crear un baúl y al cambiarle el nombre, la app avisa de que
  el nombre se ve sin abrirlo, para que uses uno neutro si importa. Se puede cambiar
  cuando quieras en Ajustes → Baúl…; el contenido no cambia.

## 13. La app, firmada con el runtime endurecido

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
  protección). La firma ad hoc no identifica a nadie: en otro Mac, macOS avisa la
  primera vez que se abre y hay que permitirla a mano (ver
  [Instalar](../README.md#instalar)). Para que no avise haría falta una cuenta de
  desarrollador de Apple y notarizarla.
- **No cubre:** root, ni un programa que sustituya `notes.app` por otra (la carpeta
  Aplicaciones la puede escribir un usuario administrador). Comprueba la firma si
  sospechas: `codesign -dv /Applications/notes.app` debe decir `flags=0x10002(adhoc,runtime)`.

## 14. Adjuntos cifrados aparte, cada uno con su clave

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
  - Las imágenes se descifran solo en memoria para verlas en la app. También puedes pegar
    una imagen directamente con `⌘V`: sus bytes se leen en memoria (`Zeroizing`) y se cifran como adjunto sin escribir ningún archivo temporal
    en el disco (así evitas guardar capturas en claro solo para adjuntarlas). Nunca se
    escribe un adjunto en claro en el disco salvo que pidas "Guardar una copia sin
    cifrar…".
  - La búsqueda global incluye también los nombres de archivo de los adjuntos, siempre en
    memoria sobre los metadatos ya descifrados del baúl abierto (sin índice en el disco ni
    lectura/descifrado del contenido de los adjuntos).
  - Las copias del baúl y las notas compartidas llevan sus adjuntos dentro del mismo
    archivo; al abrirlas se vuelven a separar en su carpeta.
- **Coste:** hasta 50 MB por adjunto (se cifra y descifra entero en memoria). Las
  imágenes que se ven quedan en memoria sin poder borrarse, como el texto de los campos
  (punto 2). Los demás archivos (PDF, etc.) no se pueden ver dentro de `notes`.
- **No cubre:** quien liste la carpeta ve cuántos adjuntos hay y su tamaño aproximado.
  El archivo de un adjunto quitado se borra al guardar: si restauras a mano la copia
  `.bak` anterior, ese adjunto ya no estará. Los de una nota borrada del todo esperan a
  que pase el plazo para deshacerlo (10 s), a otro cambio en el baúl, a bloquearlo o a
  cerrar la app; si la app se cierra de golpe en esos segundos, el archivo se queda en
  la carpeta, cifrado y sin que el baúl lo apunte. Al pegar una imagen desde fuera, la copia
  original sigue en el portapapeles del sistema hasta que copies otra cosa (como ocurre
  con cualquier app, `notes` solo borra lo que copias *desde* ella).

## 15. Comprobación de actualizaciones (apagada por defecto)

- **Qué protege:** tu privacidad de red y la integridad del binario. Por defecto `notes`
  **no se conecta a nada**: mientras no actives «Buscar actualizaciones» en Ajustes (o
  pulses «Comprobar ahora»), nunca abre una conexión de red.
- **Cómo:** si la activas, una vez al día hace una petición HTTPS (`ureq` con el TLS y
  los certificados raíz del sistema, sin redirecciones y con un límite de 64 KiB) a
  `https://api.github.com/repos/Pipais/notes/releases/latest`, enviando solo la versión
  de la app en el `User-Agent` (ningún dato de tus baúles ni de tus notas). Extrae
  únicamente `tag_name` si es una versión estable `X.Y.Z` (ignora borradores,
  prereleases y cualquier URL de la respuesta) y, si es mayor que la instalada, construye
  el enlace fijo `https://github.com/Pipais/notes/releases/tag/vX.Y.Z` con esos tres
  números. Nunca descarga ni instala nada: tú decides cuándo actualizar y compruebas el
  SHA-256 y la atestación.
- **Coste:** añade un cliente HTTPS ligero (`ureq` sobre el TLS nativo del sistema). Si
  activas la búsqueda automática, GitHub ve tu dirección IP y que usas `notes` una vez al
  día. La preferencia se guarda en el archivo sin cifrar `actualizaciones` junto al baúl
  (solo `si`/`no`, la fecha de la última comprobación y la última versión vista).
- **No cubre:** si un programa con acceso a tu carpeta de baúles escribe `si` en
  `actualizaciones`, la app haría la consulta a GitHub igualmente — pero la URL de la API
  y la de la release están fijadas en el código y nunca se envía ningún dato del baúl.

## 16. Enlaces seguros en el editor y sin imágenes remotas

- **Qué protege:** que abrir una nota filtre tu IP o ejecute acciones locales sin que te
  des cuenta. Muchos editores Markdown cargan imágenes remotas (`![alt](https://…)`) en
  cuanto abres el documento (píxeles de seguimiento) o pasan cualquier esquema de URL al
  sistema operativo (`file://`, `shortcuts://`, `javascript:`…).
- **Cómo:**
  - El editor nunca interpreta ni descarga imágenes remotas (`![alt](url)` se muestra como
    texto literal; las imágenes dentro de una nota son siempre adjuntos cifrados locales).
  - Los enlaces `[texto](url)` solo se reconocen como clicables si el esquema es
    `https://`, `http://` o `mailto:`, sin espacios ni caracteres de control; cualquier
    otro esquema queda como texto plano sin estilo.
  - Un clic normal siempre coloca el cursor para editar: un enlace solo se abre con
    `⌘+clic`, y al pasar el ratón encima la barra de estado enseña la URL de destino antes de abrir nada.
- **Coste:** para abrir un enlace hace falta pulsar `⌘` al hacer clic, y las
  imágenes referenciadas por URL externa no se previsualizan dentro de la nota.
- **No cubre:** el destino del sitio web una vez que decides abrir un enlace `https://` o
  `http://` en tu navegador.

## 17. Abrir archivos `.vault` desde el Finder

- **Qué protege:** que un programa local abuse de la asociación de archivos (por ejemplo,
  lanzando `open /tmp/archivo.vault`) para colar copias en tu carpeta de baúles, pisar un
  baúl existente, forzar el bloqueo de uno abierto o pasar URLs arbitrarias a la app.
- **Cómo:**
  - `Info.plist` declara el tipo `io.github.pipais.notes.vault` (extensión `.vault`) en
    macOS. La app acepta únicamente URLs locales `file://` (sin host o `localhost`), sin
    consultas, fragmentos, bytes nulos ni secuencias `%` mal formadas, y solo con extensión
    `.vault`.
  - Si el archivo ya está en la carpeta de baúles (comprobando su ruta canónica), no lo
    duplica: lo selecciona en la pantalla de bloqueo. Si ya está abierto, solo avisa en la
    barra de estado.
  - Si es un archivo externo (una copia exportada o una nota compartida), no lo lee ni lo
    copia al recibir el evento: muestra un aviso con su nombre (sin caracteres de control
    ni marcas bidireccionales) y su ruta, y solo importa la copia cifrada (`0600`, sin
    sobrescribir nunca y validando la cabecera del archivo) cuando pulsas «Añadir copia».
  - Si hay otro baúl abierto, nunca lo bloquea ni lo cambia en silencio: enseña una franja
    discreta para que decidas si quieres bloquearlo y revisar la petición.
- **Coste:** al abrir una copia externa con doble clic hace falta pulsar «Añadir copia»
  (y «Bloquear y revisar» si ya tenías otro baúl abierto).
- **No cubre:** un programa del mismo usuario que ya tenga permiso de escritura sobre tu
  carpeta de baúles puede copiar o borrar archivos cifrados directamente (ver la tabla del
  [README](../README.md#qué-protege-y-qué-no)), aunque nunca puede leerlos sin la
  contraseña.

## 18. Corrector ortográfico 100% en proceso

- **Qué protege:** que el texto de tus notas salga de `notes` hacia el corrector del
  sistema, a un subproceso externo (`hunspell`) o a la red. En macOS, `NSSpellChecker`
  envía el texto por XPC al proceso aparte `AppleSpell` y guarda datos sin cifrar en
  `~/Library/Spelling/` (`LocalDictionary`, `dynamic-counts.dat`), lo que rompería el
  aislamiento del proceso endurecido.
- **Cómo:**
  - `notes` usa `spellbook` (Rust puro, `MPL-2.0`) dentro de su propio proceso, con los
    diccionarios UTF-8 `es_ES` (`rla-es` v2.8, licencia elegida `MPL-2.0`) y `en_US`
    (SCOWL 2020.12.07) comprimidos e incrustados en el binario (cubiertos por la firma de
    `notes.app`, de solo lectura y sin red).
  - La revisión y las sugerencias se ejecutan en un hilo en segundo plano sobre copias
    temporales `Zeroizing<String>` que se borran al terminar. Solo devuelve rangos de bytes
    y nunca modifica una palabra automáticamente: exige hacer clic en una sugerencia.
  - «Ignorar en esta sesión» guarda las palabras únicamente en memoria (`Zeroizing`)
    ligadas al baúl abierto; se borran al bloquear o cerrar la app y nunca se escriben en
    el disco.
  - Solo el idioma elegido se guarda sin cifrar en `ortografia` (`es+en`, `es`, `en` o
    `no`), junto a `apariencia` y `tema`.
- **Coste:** añade ~444 KB de diccionarios comprimidos en el binario y la dependencia
  `spellbook` (más uso directo de `flate2`, ya presente en el árbol). Es un corrector
  ortográfico palabra a palabra (con soporte para separar palabras pegadas como
  `unapalabra` → `una palabra`), no contextual/neuronal: no distingue errores de contexto
  como *haber* / *a ver*. Las palabras ignoradas no persisten tras bloquear.
- **No cubre:** igual que el resto del editor (punto 2), las cadenas efímeras moldeadas
  por GPUI para dibujar el menú de sugerencias siguen protegidas por el aislamiento de
  memoria del proceso. Si otro programa edita `ortografia`, solo cambia el idioma del
  corrector o lo activa/desactiva.

## 19. Nota rápida desde cualquier app

- **Qué protege:** que apuntar algo deprisa no acabe en una app sin cifrar (Notas de
  Apple, un `.txt` en el escritorio) porque abrir `notes` cuesta más.
- **Cómo:**
  - Un atajo en todo el sistema (⌃⌥N de fábrica; se cambia en Ajustes → Atajos de
    teclado) abre una ventana pequeña para escribir. Cada vez es una nota nueva, suelta,
    que se guarda cifrada en el baúl abierto mientras se escribe y al cerrarla. Si el
    baúl está bloqueado, sale la pantalla de bloqueo y la nota rápida se abre al
    desbloquear.
  - El atajo usa `RegisterEventHotKey` de Carbon: **no escucha el teclado** ni pide
    permisos (ni Accesibilidad ni Monitorización de entrada). El sistema avisa a la app
    solo cuando se pulsa esa combinación exacta.
  - La ventana tiene las mismas protecciones que la principal: fuera de las capturas
    (punto 3), sin accesibilidad (punto 4), sin entrada sintética con el baúl abierto
    (punto 5), entrada segura mientras está delante (punto 6), copiar y cortar por el
    portapapeles protegido (punto 7) y cuenta como actividad para el autobloqueo. Al
    bloquear (a mano, por inactividad o al suspender) se guarda y se cierra.
  - Los atajos de la app (⌘N, ⌘V con imágenes…) no actúan desde ella: solo los atiende
    la ventana principal.
- **Coste:** la combinación queda reservada para `notes` mientras está abierta; si otra
  app ya la usa, el panel de atajos lo avisa y hay que elegir otra. La nota rápida usa
  el mismo editor (texto en `Zeroizing`), pero no adjuntos ni carpetas: se ordena
  después desde la ventana principal.
- **No cubre:** otro programa puede pulsar la combinación con teclas sintéticas (el
  sistema no distingue su origen en los atajos globales). Como mucho abre la ventana de
  la nota rápida o la pantalla de bloqueo: con el baúl abierto, lo que teclee después
  se ignora (punto 5) y la ventana empieza vacía, así que no enseña nada.

## Excepciones para desarrollo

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
- Formato del archivo en su versión 6 (la 2 añadió carpetas y papelera; la 3, el tiempo
  de autobloqueo; la 4, el orden de las notas y las fijadas; la 5, los adjuntos; la 6,
  ajustes ampliables, empezando por las carpetas plegadas). Los baúles de versiones
  anteriores se siguen abriendo y pasan a la 6 al guardar; una versión de la app
  anterior a la 6 ya no abre un baúl guardado en la 6.
- Solo librerías de [RustCrypto](https://github.com/RustCrypto); nada de criptografía propia.

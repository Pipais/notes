# notes

Notas cifradas para tu ordenador, pensadas para un mundo en el que das a agentes de IA
acceso completo a tu máquina: ellos pueden leer tus archivos, pero no tus notas.

> Estado: en desarrollo, todavía sin versión publicada. De momento solo para macOS.

## Qué hace

- Notas con título y texto, que se guardan cifradas mientras escribes.
- Carpetas para organizarlas, y una papelera: lo eliminado se puede restaurar durante
  30 días; después se borra del todo.
- Buscar dentro de la nota (Cmd+F).
- Modo claro, oscuro o el del sistema.
- Se bloquea a mano o tras 5 minutos sin actividad, y se puede cambiar la contraseña.

## Qué protege y qué no

| Un programa en tu máquina (p. ej. un agente de IA) que… | ¿Puede leer tus notas? |
|---|---|
| lee archivos del disco | **No.** El baúl está cifrado. |
| lee la memoria de la app mientras está abierta, sin ser administrador | **No**, gracias a las protecciones del sistema operativo. |
| hace capturas de pantalla (macOS, Windows) | **No.** La ventana queda excluida. |
| usa la accesibilidad de macOS, como los agentes que controlan el ordenador | **Hoy sí, con el baúl abierto**: puede leer la nota abierta. Pendiente de arreglar (ver `TODO.md`). |
| controla la terminal en la que trabaja | **No.** `notes` tiene ventana propia. |
| tiene permisos de **root/administrador mientras el baúl está abierto** | **Sí.** Ningún programa puede impedirlo. Cierra el baúl cuando no lo uses. |

## Criptografía

- Contraseña → clave con **Argon2id** (64 MiB, 3 pasadas).
- Esa clave protege una clave maestra aleatoria de 256 bits. Al cambiar la contraseña se
  genera una clave maestra nueva y se reemplaza la copia `.bak`, así que la contraseña
  anterior no sirve para descifrar el baúl a partir de ese momento.
- Todas las notas y carpetas, títulos y nombres incluidos, se cifran juntas con
  **XChaCha20-Poly1305**. La cabecera está autenticada y el contenido se rellena en
  bloques de 4 KiB, para no revelar cuánto has escrito.
- Formato del archivo en su versión 2. Los baúles de la versión 1 se siguen abriendo y
  pasan a la 2 al guardar.
- Lo único que se guarda sin cifrar es la preferencia de modo claro u oscuro (un archivo
  `apariencia` junto al baúl, con una sola palabra).
- Solo librerías de [RustCrypto](https://github.com/RustCrypto); nada de criptografía propia.

## Estructura

- `crates/notes-core`: formato del baúl y cifrado. Sin interfaz ni código de plataforma.
- `crates/notes-app`: aplicación de escritorio con [GPUI](https://www.gpui.rs) y gpui-kit.

## Desarrollo

```sh
cargo test --workspace
cargo run -p notes-app
```

Para probar sin tocar tu baúl, usa `NOTES_VAULT=/ruta/temporal.vault`. El resto de
la guía de desarrollo está en `AGENTS.md`.

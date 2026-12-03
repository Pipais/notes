# notes

Notas cifradas para tu ordenador, pensadas para un mundo en el que das a agentes de IA
acceso completo a tu máquina: ellos pueden leer tus archivos, pero no tus notas.

> Estado: en desarrollo, todavía sin versión publicada.

## Qué protege y qué no

| Un programa en tu máquina (p. ej. un agente de IA) que… | ¿Puede leer tus notas? |
|---|---|
| lee archivos del disco | **No.** El baúl está cifrado. |
| lee la memoria de la app mientras está abierta, sin ser administrador | **No**, gracias a las protecciones del sistema operativo. |
| hace capturas de pantalla (macOS, Windows) | **No.** La ventana queda excluida. |
| controla la terminal en la que trabaja | **No.** `notes` tiene ventana propia. |
| tiene permisos de **root/administrador mientras el baúl está abierto** | **Sí.** Ningún programa puede impedirlo. Cierra el baúl cuando no lo uses. |

## Criptografía

- Contraseña → clave con **Argon2id** (64 MiB, 3 pasadas).
- Esa clave protege una clave maestra aleatoria de 256 bits. Al cambiar la contraseña se
  genera una clave maestra nueva y se reemplaza la copia `.bak`, así que la contraseña
  anterior no sirve para descifrar el baúl a partir de ese momento.
- Todas las notas, títulos incluidos, se cifran juntas con **XChaCha20-Poly1305**.
  La cabecera está autenticada y el contenido se rellena en bloques de 4 KiB.
- Solo librerías de [RustCrypto](https://github.com/RustCrypto); nada de criptografía propia.

## Estructura

- `crates/notes-core`: formato del baúl y cifrado. Sin interfaz ni código de plataforma.
- `crates/notes-app`: aplicación de escritorio con [GPUI](https://www.gpui.rs) y gpui-kit.

## Desarrollo

```sh
cargo test -p notes-core
cargo run -p notes-app
```

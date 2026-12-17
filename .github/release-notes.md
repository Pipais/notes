`notes` @VERSION@ para macOS 12 o posterior (Apple Silicon e Intel) y, como versión
preliminar, Debian 13 (Trixie, `amd64` y `arm64`).

## Novedades

@NOVEDADES@

## macOS

De momento solo se ha probado en macOS 27 con Apple Silicon.

1. Descarga `@ZIP@`.
2. Comprueba que es el que publicó este proyecto:
   ```sh
   shasum -a 256 @ZIP@
   # debe dar: @SHA256_MACOS@
   gh attestation verify @ZIP@ --repo Pipais/notes
   ```
3. Descomprímelo y arrastra `notes.app` a Aplicaciones.
4. La primera vez macOS avisará de que no puede comprobar la app: está firmada en local
   (ad hoc, con el runtime endurecido), sin cuenta de desarrollador de Apple. Ábrela una
   vez, ve a Ajustes del Sistema → Privacidad y seguridad y pulsa «Abrir igualmente».
   Hazlo solo si el paso 2 ha salido bien.

## Debian 13 (Trixie)

**Versión preliminar.** En Debian 13, GNOME y KDE Plasma dejan que cualquier programa de
tu usuario registre lo que tecleas (contraseña incluida) y maneje la app, y GNOME, que
grabe la pantalla: `notes` no puede impedirlo y lo avisa con una franja amarilla. Lee
antes qué protege en Linux:
https://github.com/Pipais/notes#en-debian-13-linux-versión-preliminar

1. Descarga el paquete de tu arquitectura:
   - `amd64` (x86_64): `@DEB_AMD64@`
   - `arm64` (aarch64): `@DEB_ARM64@`
2. Comprueba que es el que publicó este proyecto:
   ```sh
   # amd64:
   sha256sum @DEB_AMD64@
   # debe dar: @SHA256_AMD64@
   gh attestation verify @DEB_AMD64@ --repo Pipais/notes

   # arm64:
   sha256sum @DEB_ARM64@
   # debe dar: @SHA256_ARM64@
   gh attestation verify @DEB_ARM64@ --repo Pipais/notes
   ```
3. Instálalo con `apt` (resuelve automáticamente las librerías necesarias):
   ```sh
   sudo apt install ./@DEB_AMD64@   # o ./@DEB_ARM64@
   ```

Más detalles en el README: «Instalar».

`notes` @VERSION@ para macOS 12 o posterior (Apple Silicon e Intel).

## Novedades

@NOVEDADES@

## Instalar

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

Más detalles en el README: «Instalar».

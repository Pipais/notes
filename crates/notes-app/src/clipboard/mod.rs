//! Copiar desde las notas sin dejar el texto a la vista en el portapapeles.
//!
//! El portapapeles es común a todo el sistema: cualquier programa puede leerlo sin ningún
//! permiso. Lo que copias de una nota quedaría ahí indefinidamente, se guardaría en los
//! gestores de historial del portapapeles y, con el portapapeles universal, viajaría a tus
//! otros dispositivos de Apple. Por eso la app copia ella misma (en vez de dejárselo a los
//! campos de texto) y:
//!
//! - Marca lo copiado como solo de este Mac (`NSPasteboardContentsCurrentHostOnly`): no
//!   pasa al iPhone ni al iPad.
//! - Lo marca como confidencial y temporal (`org.nspasteboard.ConcealedType` y
//!   `TransientType`, el convenio de nspasteboard.org): los gestores de historial que lo
//!   respetan (Raycast, Alfred, Maccy, Paste…) no lo guardan.
//! - Lo borra al cabo de un minuto, al bloquear y al cerrar la app, pero solo si el
//!   portapapeles sigue teniendo lo que se copió desde aquí (si has copiado otra cosa, no
//!   se toca).
//!
//! No cubre: un programa que lea el portapapeles mientras tiene tu texto, en ese minuto, ni
//! un gestor de historial que ignore la marca de confidencialidad.

use std::time::Duration;

/// Tiempo que lo copiado sigue en el portapapeles.
pub const CLEAR_AFTER: Duration = Duration::from_secs(60);

/// Marca de lo copiado desde la app, para borrarlo solo si sigue ahí.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Copied(platform::Mark);

/// Copia `text` al portapapeles con las protecciones de arriba.
pub fn copy(text: &str) -> Option<Copied> {
    platform::write(text).map(Copied)
}

/// Borra el portapapeles si sigue teniendo lo que se copió desde la app.
pub fn clear_if_unchanged(copied: Copied) {
    platform::clear_if_unchanged(copied.0);
}

/// Resultado de leer una imagen del portapapeles de macOS en memoria.
#[cfg(target_os = "macos")]
pub enum ReadImage {
    Found {
        format: gpui_kit::ImageFormat,
        bytes: notes_core::Zeroizing<Vec<u8>>,
    },
    TooLarge(usize),
    None,
}

/// En macOS, respaldo para leer una imagen del portapapeles directamente en memoria
/// (`Zeroizing`) cuando el proveedor publicó además un `public.utf8-plain-text` vacío que
/// hace que `gpui` omita la comprobación de imágenes. Si supera el tamaño máximo devuelve
/// [`ReadImage::TooLarge`] sin copiar los bytes.
#[cfg(target_os = "macos")]
pub fn read_image() -> ReadImage {
    platform::read_image()
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(not(target_os = "macos"))]
mod platform {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Mark;

    pub fn write(_text: &str) -> Option<Mark> {
        // Aún sin implementar fuera de macOS: no se copia nada.
        None
    }

    pub fn clear_if_unchanged(_mark: Mark) {}
}

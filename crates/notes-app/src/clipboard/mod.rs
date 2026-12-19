//! Copiar desde las notas sin dejar el texto a la vista en el portapapeles.
//!
//! El portapapeles es común a todo el sistema: cualquier programa puede leerlo sin ningún
//! permiso (en X11 en cualquier momento; en Wayland mientras tenga el foco, o mediante
//! extensiones/gestores). Lo que copias de una nota quedaría ahí indefinidamente, se
//! guardaría en los gestores de historial del portapapeles y, en macOS con el portapapeles
//! universal, viajaría a tus otros dispositivos de Apple. Por eso la app copia ella misma
//! (en vez de dejárselo a los campos de texto) y:
//!
//! - En macOS:
//!   - Marca lo copiado como solo de este Mac (`NSPasteboardContentsCurrentHostOnly`): no
//!     pasa al iPhone ni al iPad.
//!   - Lo marca como confidencial y temporal (`org.nspasteboard.ConcealedType` y
//!     `TransientType`, el convenio de nspasteboard.org): los gestores de historial que lo
//!     respetan (Raycast, Alfred, Maccy, Paste…) no lo guardan.
//! - En Linux (Wayland y X11):
//!   - Escribe solo en `CLIPBOARD` (nunca en `PRIMARY`).
//!   - Ofrece el tipo MIME `x-kde-passwordManagerHint` con valor `secret` junto a
//!     `text/plain;charset=utf-8`, `UTF8_STRING` y `text/plain`, para que KDE Klipper y los
//!     gestores compatibles no guarden el texto en su historial.
//!   - Mantiene el texto únicamente en memoria (`Zeroizing<Vec<u8>>`), sin archivos
//!     temporales en disco ni procesos externos (`wl-copy`/`xclip`), y lo borra de memoria
//!     en cuanto expira, se reemplaza o se cierra la app (sin cederlo a `CLIPBOARD_MANAGER`).
//!   - En Wayland usa `ext_data_control_manager_v1` (KDE Plasma 6 / wlroots moderno), si no
//!     existe `zwlr_data_control_manager_v1`, y si el compositor no expone protocolos de
//!     control (GNOME/Mutter, Weston) usa `wl_data_device` con una superficie auxiliar 1×1
//!     transparente en RAM (`memfd_create`) que se destruye al instante; en sesiones X11 (o
//!     como último recurso si hay `DISPLAY`) usa `x11rb`.
//! - En ambos sistemas: lo borra al cabo de un minuto, al bloquear y al cerrar la app, pero
//!   solo si el portapapeles sigue teniendo lo que se copió desde aquí (si has copiado otra
//!   cosa, no se toca).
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

/// Lógica común de estado y MIME del portapapeles de Linux (compilada también en tests
/// para verificarla en todas las plataformas).
#[cfg(any(target_os = "linux", test))]
mod selection_core {
    use notes_core::Zeroizing;

    /// Tipos MIME de texto UTF-8 ofrecidos a otras aplicaciones.
    pub const TEXT_MIME_TYPES: [&str; 3] =
        ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

    /// Convenio de KDE Klipper (y gestores compatibles) para no guardar secretos en el historial.
    pub const PASSWORD_MANAGER_HINT_MIME: &str = "x-kde-passwordManagerHint";

    /// Carga estándar de `x-kde-passwordManagerHint`.
    pub const PASSWORD_MANAGER_HINT_VALUE: &[u8] = b"secret";

    /// Todos los tipos MIME anunciados en Wayland (`CLIPBOARD`).
    pub const OFFERED_MIME_TYPES: [&str; 4] = [
        "text/plain;charset=utf-8",
        "UTF8_STRING",
        "text/plain",
        PASSWORD_MANAGER_HINT_MIME,
    ];

    /// Datos que se devuelven al responder a una petición de pegado.
    #[derive(Debug, PartialEq, Eq)]
    pub enum MimePayload<'a> {
        Text(&'a [u8]),
        Hint(&'static [u8]),
    }

    /// Entrada activa en el portapapeles junto a su manejador de plataforma.
    struct ActiveSlot<H> {
        mark: u64,
        text: Zeroizing<Vec<u8>>,
        handle: H,
    }

    /// Estado de propiedad de la selección `CLIPBOARD`.
    ///
    /// Garantiza que:
    /// - Solo se sirven datos del elemento activo actual.
    /// - Un `Cancelled` rezagado de una copia anterior nunca borra una copia más nueva.
    /// - `clear_if_matches` solo limpia si la marca sigue siendo la activa.
    /// - Al descartarse o reemplazarse un elemento, su buffer se pone a cero con `Zeroizing`.
    pub struct SelectionState<H> {
        active: Option<ActiveSlot<H>>,
    }

    impl<H> Default for SelectionState<H> {
        fn default() -> Self {
            Self { active: None }
        }
    }

    impl<H> SelectionState<H> {
        pub fn new() -> Self {
            Self::default()
        }

        /// Reemplaza el elemento activo; devuelve el manejador anterior si había uno.
        pub fn replace(&mut self, mark: u64, text: Zeroizing<Vec<u8>>, handle: H) -> Option<H> {
            let prev = self.active.replace(ActiveSlot { mark, text, handle });
            prev.map(|slot| slot.handle)
        }

        /// Marca activa actual, si seguimos siendo dueños de `CLIPBOARD`.
        pub fn active_mark(&self) -> Option<u64> {
            self.active.as_ref().map(|slot| slot.mark)
        }

        /// Manejador activo actual, si existe.
        #[cfg(target_os = "linux")]
        pub fn active_handle(&self) -> Option<&H> {
            self.active.as_ref().map(|slot| &slot.handle)
        }

        /// Resuelve qué bytes entregar para un tipo MIME concreto.
        ///
        /// Si `expected_mark` es `Some(m)`, exige además que la fuente que pide los datos
        /// siga siendo la activa (evita filtrar datos de una fuente ya cancelada).
        pub fn payload_for(
            &self,
            expected_mark: Option<u64>,
            mime_type: &str,
        ) -> Option<MimePayload<'_>> {
            let slot = self.active.as_ref()?;
            if let Some(mark) = expected_mark
                && slot.mark != mark
            {
                return None;
            }
            if mime_type == PASSWORD_MANAGER_HINT_MIME {
                return Some(MimePayload::Hint(PASSWORD_MANAGER_HINT_VALUE));
            }
            if TEXT_MIME_TYPES.contains(&mime_type) {
                return Some(MimePayload::Text(slot.text.as_slice()));
            }
            None
        }

        /// Procesa la cancelación de una fuente concreta (Wayland `cancelled`).
        ///
        /// Si la fuente cancelada es antigua (porque ya hicimos otra copia después), no
        /// toca el elemento activo actual.
        pub fn on_source_cancelled(&mut self, source_mark: u64) -> Option<H> {
            if self.active.as_ref().is_some_and(|s| s.mark == source_mark) {
                self.active.take().map(|s| s.handle)
            } else {
                None
            }
        }

        /// Limpia y pone a cero el elemento activo solo si coincide con `target_mark`.
        pub fn clear_if_matches(&mut self, target_mark: u64) -> Option<H> {
            if self.active.as_ref().is_some_and(|s| s.mark == target_mark) {
                self.active.take().map(|s| s.handle)
            } else {
                None
            }
        }

        /// Limpia y pone a cero el elemento activo sin comprobar marca (p. ej.
        /// `SelectionClear` en X11 o cierre del hilo).
        pub fn clear_any(&mut self) -> Option<H> {
            self.active.take().map(|s| s.handle)
        }
    }
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod platform {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Mark;

    pub fn write(_text: &str) -> Option<Mark> {
        // Aún sin implementar fuera de macOS y Linux: no se copia nada.
        None
    }

    pub fn clear_if_unchanged(_mark: Mark) {}
}

#[cfg(test)]
mod tests {
    use notes_core::Zeroizing;

    use super::selection_core::{
        MimePayload, OFFERED_MIME_TYPES, PASSWORD_MANAGER_HINT_MIME, PASSWORD_MANAGER_HINT_VALUE,
        SelectionState,
    };

    #[test]
    fn offered_mimes_include_utf8_and_password_manager_hint() {
        assert!(OFFERED_MIME_TYPES.contains(&"text/plain;charset=utf-8"));
        assert!(OFFERED_MIME_TYPES.contains(&"UTF8_STRING"));
        assert!(OFFERED_MIME_TYPES.contains(&"text/plain"));
        assert!(OFFERED_MIME_TYPES.contains(&PASSWORD_MANAGER_HINT_MIME));
    }

    #[test]
    fn payload_serves_secret_hint_and_utf8_text_and_rejects_unknown_mimes() {
        let mut state = SelectionState::new();
        let text = Zeroizing::new("clave-secreta-ñ".as_bytes().to_vec());
        assert!(state.replace(1, text, "h1").is_none());

        assert_eq!(
            state.payload_for(Some(1), PASSWORD_MANAGER_HINT_MIME),
            Some(MimePayload::Hint(PASSWORD_MANAGER_HINT_VALUE))
        );
        assert_eq!(PASSWORD_MANAGER_HINT_VALUE, b"secret");
        assert_eq!(
            state.payload_for(Some(1), "text/plain;charset=utf-8"),
            Some(MimePayload::Text("clave-secreta-ñ".as_bytes()))
        );
        assert_eq!(
            state.payload_for(Some(1), "UTF8_STRING"),
            Some(MimePayload::Text("clave-secreta-ñ".as_bytes()))
        );
        assert_eq!(
            state.payload_for(Some(1), "text/plain"),
            Some(MimePayload::Text("clave-secreta-ñ".as_bytes()))
        );
        assert_eq!(state.payload_for(Some(1), "image/png"), None);
        // Una fuente con marca distinta no recibe nada.
        assert_eq!(state.payload_for(Some(99), "UTF8_STRING"), None);
    }

    #[test]
    fn clear_if_matches_clears_only_unchanged_selection() {
        let mut state = SelectionState::new();
        state.replace(1, Zeroizing::new(b"primero".to_vec()), "h1");

        // Marca antigua o distinta no toca el elemento activo.
        assert_eq!(state.clear_if_matches(999), None);
        assert_eq!(state.active_mark(), Some(1));

        // Marca coincidente limpia y devuelve el manejador.
        assert_eq!(state.clear_if_matches(1), Some("h1"));
        assert_eq!(state.active_mark(), None);
        assert_eq!(state.payload_for(None, "UTF8_STRING"), None);
    }

    #[test]
    fn external_cancel_prevents_clobbering_newer_clipboard() {
        let mut state = SelectionState::new();
        state.replace(1, Zeroizing::new(b"secreto".to_vec()), "h1");

        // Otro programa copió algo nuevo -> el compositor cancela nuestra fuente 1.
        assert_eq!(state.on_source_cancelled(1), Some("h1"));
        assert_eq!(state.active_mark(), None);
        assert_eq!(state.payload_for(Some(1), "UTF8_STRING"), None);

        // Cuando vence el temporizador de 60 s, `clear_if_matches(1)` no debe tocar nada.
        assert_eq!(state.clear_if_matches(1), None);
    }

    #[test]
    fn stale_cancel_from_previous_copy_does_not_wipe_newer_copy() {
        let mut state = SelectionState::new();
        state.replace(1, Zeroizing::new(b"uno".to_vec()), "h1");
        assert_eq!(
            state.replace(2, Zeroizing::new(b"dos".to_vec()), "h2"),
            Some("h1")
        );

        // El compositor entrega tarde `Cancelled` para la fuente 1.
        assert_eq!(state.on_source_cancelled(1), None);
        assert_eq!(state.active_mark(), Some(2));
        assert_eq!(
            state.payload_for(Some(2), "UTF8_STRING"),
            Some(MimePayload::Text(b"dos"))
        );

        // Borrar la marca 1 tampoco afecta a la 2.
        assert_eq!(state.clear_if_matches(1), None);
        assert_eq!(state.active_mark(), Some(2));
    }

    #[test]
    fn clear_any_drops_active_selection_unconditionally() {
        let mut state = SelectionState::new();
        state.replace(7, Zeroizing::new(b"x11-secreto".to_vec()), 42u32);
        assert_eq!(state.clear_any(), Some(42u32));
        assert_eq!(state.active_mark(), None);
        assert_eq!(state.clear_if_matches(7), None);
    }
}

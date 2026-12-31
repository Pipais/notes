//! Ignorar las teclas y los clics que no vienen del teclado y el ratón reales mientras
//! el baúl está abierto.
//!
//! - macOS: un monitor local de eventos descarta las pulsaciones y clics cuyo
//!   `kCGEventSourceUnixProcessID` no sea 0 (hardware) ni el propio proceso, solo mientras
//!   el baúl está abierto (en la pantalla de bloqueo se permiten para los gestores de
//!   contraseñas).
//!
//! En builds de depuración, `NOTES_ALLOW_SYNTHETIC_INPUT=1` desactiva el filtro, para
//! poder probar la interfaz con herramientas que la manejan así.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::i18n::Text;

/// El baúl está abierto: hay que descartar la entrada sintética.
static VAULT_OPEN: AtomicBool = AtomicBool::new(false);
/// Eventos descartados desde la última vez que se consultó.
static IGNORED: AtomicUsize = AtomicUsize::new(0);

/// Solo en builds de desarrollo y con la variable de entorno explícita.
pub fn allowed() -> bool {
    cfg!(debug_assertions) && std::env::var_os("NOTES_ALLOW_SYNTHETIC_INPUT").is_some()
}

/// Instala o comprueba el filtro de entrada sintética. Llamar una vez en el hilo principal
/// al abrir la ventana. Devuelve un aviso si no se pudo proteger.
pub fn install() -> Option<Text> {
    if allowed() {
        return Some(Text::new(
            "Entrada sintética permitida (NOTES_ALLOW_SYNTHETIC_INPUT, solo desarrollo): otros \
             programas pueden pulsar y teclear en la app",
            "Synthetic input allowed (NOTES_ALLOW_SYNTHETIC_INPUT, development only): other \
             programs can click and type in the app",
        ));
    }
    platform::install()
}

pub fn set_vault_open(open: bool) {
    VAULT_OPEN.store(open, Ordering::Relaxed);
}

/// Cuántos eventos se han descartado desde la última llamada.
pub fn take_ignored() -> usize {
    IGNORED.swap(0, Ordering::Relaxed)
}

#[cfg(target_os = "macos")]
mod platform {
    use crate::i18n::Text;
    use std::ptr;
    use std::sync::atomic::Ordering;

    use block2::RcBlock;
    use objc2::encode::{Encoding, RefEncode};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    use super::{IGNORED, VAULT_OPEN};

    /// `CGEventRef`, opaco.
    #[repr(C)]
    struct CGEvent {
        _private: [u8; 0],
    }

    // SAFETY: es la codificación de `CGEventRef` (`^{__CGEvent=}`), la que objc2 comprueba
    // al llamar a `-[NSEvent CGEvent]`.
    unsafe impl RefEncode for CGEvent {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CGEvent", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventGetIntegerValueField(event: *const CGEvent, field: u32) -> i64;
    }

    /// `kCGEventSourceUnixProcessID`: el proceso que generó el evento; 0 para el hardware.
    const SOURCE_PID: u32 = 41;
    /// `NSEventMaskAny`.
    const ALL_EVENTS: u64 = u64::MAX;

    /// Tipos de `NSEvent` que se filtran: botones del ratón (pulsar, soltar, arrastrar) y
    /// teclado (teclas y modificadores).
    fn is_filtered(event_type: usize) -> bool {
        matches!(event_type, 1..=4 | 6 | 7 | 10..=12 | 25..=27)
    }

    pub fn install() -> Option<Text> {
        let own_pid = i64::from(std::process::id());
        let block = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
            if event.is_null() || !VAULT_OPEN.load(Ordering::Relaxed) {
                return event;
            }
            // SAFETY: AppKit nos pasa un `NSEvent` válido durante la llamada.
            let event_type: usize = unsafe { msg_send![event, type] };
            if !is_filtered(event_type) {
                return event;
            }
            // SAFETY: los eventos de teclado y ratón tienen un `CGEvent` asociado (o nulo).
            let cg: *const CGEvent = unsafe { msg_send![event, CGEvent] };
            if cg.is_null() {
                return event;
            }
            // SAFETY: `cg` es un `CGEventRef` válido mientras vive `event`.
            let source_pid = unsafe { CGEventGetIntegerValueField(cg, SOURCE_PID) };
            if source_pid == 0 || source_pid == own_pid {
                event
            } else {
                IGNORED.fetch_add(1, Ordering::Relaxed);
                // Devolver nulo descarta el evento.
                ptr::null_mut()
            }
        });
        // SAFETY: estamos en el hilo principal con NSApp creado. AppKit copia el bloque.
        let monitor: *mut AnyObject = unsafe {
            msg_send![
                class!(NSEvent),
                addLocalMonitorForEventsMatchingMask: ALL_EVENTS,
                handler: &*block
            ]
        };
        if monitor.is_null() {
            return Some(Text::new(
                "No se pudo instalar el filtro de entrada sintética",
                "Could not install the synthetic input filter",
            ));
        }
        // El monitor dura lo que la app: no se retira nunca.
        std::mem::forget(block);
        None
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use crate::i18n::Text;
    pub fn install() -> Option<Text> {
        Some(Text::new(
            "El filtro de entrada sintética aún no existe en este sistema",
            "The synthetic input filter does not exist on this system yet",
        ))
    }
}

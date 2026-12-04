//! Ignorar las teclas y los clics que no vienen del teclado y el ratón reales mientras
//! el baúl está abierto.
//!
//! Un programa con permiso de Accesibilidad puede mandar eventos de teclado y ratón a la
//! ventana aunque no esté delante y sin que se note. Así podría, por ejemplo, pulsar en
//! una nota, hacer Cmd+A y Cmd+C y leer luego el portapapeles, o eliminar notas. Se ha
//! comprobado que funciona aunque la app no tenga accesibilidad (ver `accessibility.rs`).
//!
//! macOS marca cada evento con el proceso que lo generó: el teclado y el ratón reales
//! llegan con el proceso 0; los sintéticos, con el del programa que los mandó. Un monitor
//! local de eventos descarta estos últimos antes de que lleguen a la app.
//!
//! Solo con el baúl abierto. En la pantalla de bloqueo se permiten, para que un gestor de
//! contraseñas pueda escribir la contraseña. Ahí no dan ventaja a un atacante: el archivo
//! cifrado ya está en el disco y, con la contraseña, podría descifrarlo sin la app.
//!
//! Solo se filtran pulsaciones de teclas y botones del ratón, que es lo que puede copiar,
//! escribir o borrar. Mover el ratón, la rueda y los gestos no pueden hacer nada de eso, y
//! el sistema genera algunos por su cuenta (la inercia de la rueda), así que se dejan pasar.
//!
//! Coste: con el baúl abierto no funciona nada que teclee o pulse por ti (gestores de
//! contraseñas que escriben solos, expansores de texto, Keyboard Maestro, Control
//! Universal, compartir pantalla o control remoto).
//!
//! No cubre: un teclado o ratón virtual instalado como extensión del sistema (llega como
//! hardware). Instalarlo exige que el usuario lo apruebe.
//!
//! En builds de depuración, `NOTES_ALLOW_SYNTHETIC_INPUT=1` desactiva el filtro, para
//! poder probar la interfaz con herramientas que la manejan así.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// El baúl está abierto: hay que descartar la entrada sintética.
static VAULT_OPEN: AtomicBool = AtomicBool::new(false);
/// Eventos descartados desde la última vez que se consultó.
static IGNORED: AtomicUsize = AtomicUsize::new(0);

/// Solo en builds de desarrollo y con la variable de entorno explícita.
pub fn allowed() -> bool {
    cfg!(debug_assertions) && std::env::var_os("NOTES_ALLOW_SYNTHETIC_INPUT").is_some()
}

/// Instala el filtro. Llamar una vez, en el hilo principal, con la app ya en marcha.
/// Devuelve un aviso si no se pudo proteger.
pub fn install() -> Option<String> {
    if allowed() {
        return Some(
            "Entrada sintética permitida (NOTES_ALLOW_SYNTHETIC_INPUT, solo desarrollo): otros \
             programas pueden pulsar y teclear en la app"
                .into(),
        );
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

    pub fn install() -> Option<String> {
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
            return Some("No se pudo instalar el filtro de entrada sintética".into());
        }
        // El monitor dura lo que la app: no se retira nunca.
        std::mem::forget(block);
        None
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub fn install() -> Option<String> {
        Some("El filtro de entrada sintética aún no existe en este sistema".into())
    }
}

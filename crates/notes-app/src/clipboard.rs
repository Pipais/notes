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
//! - Lo borra al cabo de un minuto, al bloquear y al cerrar la app, si el portapapeles
//!   sigue teniendo lo que se copió desde aquí (si has copiado otra cosa, no se toca).
//!
//! No cubre: un programa que lea el portapapeles mientras tiene tu texto, en ese minuto.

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

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;

    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    /// El `changeCount` del portapapeles justo después de escribir en él. Si cambia, es que
    /// otro (o el usuario) ha copiado algo después.
    pub type Mark = isize;

    /// `NSPasteboardContentsCurrentHostOnly`.
    const CURRENT_HOST_ONLY: usize = 1;
    /// `NSUTF8StringEncoding`.
    const UTF8: usize = 4;

    /// Un `NSString` nuevo (+1); hay que liberarlo con `release`.
    ///
    /// SAFETY: llamar en el hilo principal.
    unsafe fn ns_string(s: &str) -> *mut AnyObject {
        unsafe {
            let alloc: *mut AnyObject = msg_send![class!(NSString), alloc];
            msg_send![
                alloc,
                initWithBytes: s.as_ptr().cast::<c_void>(),
                length: s.len(),
                encoding: UTF8
            ]
        }
    }

    /// SAFETY: `obj` debe ser un objeto propio (+1) o nulo.
    unsafe fn release(obj: *mut AnyObject) {
        if !obj.is_null() {
            unsafe {
                let _: () = msg_send![obj, release];
            }
        }
    }

    fn pasteboard() -> *mut AnyObject {
        // SAFETY: devuelve el portapapeles general compartido (+0), que siempre existe.
        unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
    }

    pub fn write(text: &str) -> Option<Mark> {
        let pb = pasteboard();
        if pb.is_null() {
            return None;
        }
        // SAFETY: estamos en el hilo principal (la llamada viene de una acción de la
        // interfaz); cada `NSString` creado aquí se libera al final.
        unsafe {
            let _: isize = msg_send![pb, prepareForNewContentsWithOptions: CURRENT_HOST_ONLY];
            let value = ns_string(text);
            let empty = ns_string("");
            let mut ok = !value.is_null() && !empty.is_null();
            for (data, ty) in [
                (value, "public.utf8-plain-text"),
                (empty, "org.nspasteboard.ConcealedType"),
                (empty, "org.nspasteboard.TransientType"),
            ] {
                if !ok {
                    break;
                }
                let ty = ns_string(ty);
                let done: bool = msg_send![pb, setString: data, forType: ty];
                release(ty);
                ok = done;
            }
            release(value);
            release(empty);
            if !ok {
                let _: isize = msg_send![pb, clearContents];
                return None;
            }
            Some(msg_send![pb, changeCount])
        }
    }

    pub fn clear_if_unchanged(mark: Mark) {
        let pb = pasteboard();
        if pb.is_null() {
            return;
        }
        // SAFETY: mensajes simples al portapapeles general, en el hilo principal.
        unsafe {
            let now: isize = msg_send![pb, changeCount];
            if now == mark {
                let _: isize = msg_send![pb, clearContents];
            }
        }
    }
}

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

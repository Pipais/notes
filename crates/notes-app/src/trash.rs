//! Mandar archivos a la Papelera del sistema, para eliminar un baúl.
//!
//! El baúl no se borra del todo: va a la Papelera del sistema (con su copia `.bak` y su
//! carpeta `.adjuntos`), de donde se puede recuperar hasta que se vacíe. Sigue cifrado,
//! así que allí nadie lo lee sin la contraseña.

use std::path::Path;

/// Manda `path` a la Papelera. Si el archivo no existe, no hace nada.
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    platform::move_to_trash(path)
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::path::Path;
    use std::ptr;

    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    pub fn move_to_trash(path: &Path) -> Result<(), String> {
        let path_str = path.to_string_lossy();
        // SAFETY: hilo principal; se crean y usan objetos de Foundation con su ciclo de
        // vida normal (el NSString se libera al final, el resto son +0).
        unsafe {
            let alloc: *mut AnyObject = msg_send![class!(NSString), alloc];
            let ns_path: *mut AnyObject = msg_send![
                alloc,
                initWithBytes: path_str.as_ptr().cast::<c_void>(),
                length: path_str.len(),
                encoding: 4usize // NSUTF8StringEncoding
            ];
            let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: ns_path];
            let manager: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
            let mut error: *mut AnyObject = ptr::null_mut();
            let ok: Bool = msg_send![
                manager,
                trashItemAtURL: url,
                resultingItemURL: ptr::null_mut::<*mut AnyObject>(),
                error: &mut error
            ];
            let _: () = msg_send![ns_path, release];
            if ok.as_bool() {
                Ok(())
            } else {
                Err(crate::i18n::tr(
                    "macOS no pudo moverlo a la Papelera",
                    "macOS could not move it to the Trash",
                )
                .into())
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use std::path::Path;

    pub fn move_to_trash(_path: &Path) -> Result<(), String> {
        Err(crate::i18n::tr(
            "Eliminar un baúl desde la app todavía no está disponible en este sistema",
            "Deleting a vault from the app is not available on this system yet",
        )
        .into())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ignores_missing_paths() {
        let missing =
            std::env::temp_dir().join(format!("notes-trash-no-existe-{}", std::process::id()));
        super::move_to_trash(&missing).unwrap();
        assert!(!missing.exists());
    }
}

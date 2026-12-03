//! Excluir la ventana de capturas de pantalla y grabaciones.
//!
//! - macOS: `NSWindow.sharingType = .none`.
//! - Windows: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` (pendiente).
//! - Linux: no existe un mecanismo equivalente en X11; en Wayland las capturas
//!   ya requieren permiso del usuario a través del portal.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub fn exclude_from_capture(window: &gpui_kit::Window) -> Result<(), String> {
    let handle = HasWindowHandle::window_handle(window).map_err(|e| e.to_string())?;
    match handle.as_raw() {
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(h) => macos::exclude(h.ns_view.as_ptr()),
        other => Err(format!("plataforma aún no soportada: {other:?}")),
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    /// `NSWindowSharingNone`
    const NS_WINDOW_SHARING_NONE: usize = 0;

    pub fn exclude(ns_view: *mut std::ffi::c_void) -> Result<(), String> {
        // SAFETY: GPUI nos da un puntero válido a su NSView mientras la ventana existe,
        // y estamos en el hilo principal (dentro del render/constructor de la vista).
        unsafe {
            let view = ns_view.cast::<AnyObject>();
            let ns_window: *mut AnyObject = msg_send![view, window];
            if ns_window.is_null() {
                return Err("la NSView todavía no está en una NSWindow".into());
            }
            let _: () = msg_send![ns_window, setSharingType: NS_WINDOW_SHARING_NONE];
        }
        Ok(())
    }
}

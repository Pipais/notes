//! Excluir la ventana de capturas de pantalla y grabaciones.
//!
//! - macOS: `NSWindow.sharingType = .none`.
//! - Windows 10 2004+: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::i18n::Text;

/// Excluye la ventana de las capturas. Si no se puede, devuelve el motivo (para el aviso
/// «La ventana puede aparecer en capturas: …»).
pub fn exclude_from_capture(window: &gpui_kit::Window) -> Result<(), Text> {
    // Solo en builds de desarrollo: permite capturas para probar la interfaz.
    if cfg!(debug_assertions) && std::env::var_os("NOTES_ALLOW_CAPTURE").is_some() {
        return Err(Text::new(
            "capturas permitidas (NOTES_ALLOW_CAPTURE, solo desarrollo)",
            "captures allowed (NOTES_ALLOW_CAPTURE, development only)",
        ));
    }
    let handle = HasWindowHandle::window_handle(window)
        .map_err(|e| Text::new(e.to_string(), e.to_string()))?;
    match handle.as_raw() {
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(h) => macos::exclude(h.ns_view.as_ptr()),
        #[cfg(windows)]
        RawWindowHandle::Win32(h) => windows::exclude(h.hwnd.get()),
        other => Err(crate::text!(
            "plataforma no soportada: {other:?}",
            "unsupported platform: {other:?}"
        )),
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    /// `NSWindowSharingNone`
    const NS_WINDOW_SHARING_NONE: usize = 0;

    pub fn exclude(ns_view: *mut std::ffi::c_void) -> Result<(), crate::i18n::Text> {
        // SAFETY: GPUI nos da un puntero válido a su NSView mientras la ventana existe,
        // y estamos en el hilo principal.
        unsafe {
            let view = ns_view.cast::<AnyObject>();
            let ns_window: *mut AnyObject = msg_send![view, window];
            if ns_window.is_null() {
                return Err(crate::i18n::Text::new(
                    "la NSView todavía no está en una NSWindow",
                    "the NSView is not in an NSWindow yet",
                ));
            }
            let _: () = msg_send![ns_window, setSharingType: NS_WINDOW_SHARING_NONE];
        }
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
    };

    pub fn exclude(hwnd: isize) -> Result<(), crate::i18n::Text> {
        // SAFETY: GPUI nos da un HWND válido de nuestra propia ventana.
        let ok = unsafe { SetWindowDisplayAffinity(hwnd as _, WDA_EXCLUDEFROMCAPTURE) };
        if ok == 0 {
            Err(crate::i18n::Text::new(
                "SetWindowDisplayAffinity falló (requiere Windows 10 2004 o posterior)",
                "SetWindowDisplayAffinity failed (requires Windows 10 2004 or later)",
            ))
        } else {
            Ok(())
        }
    }
}

//! Excluir la ventana de capturas de pantalla y grabaciones.
//!
//! - macOS: `NSWindow.sharingType = .none`.
//! - Windows 10 2004+: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`.
//! - Linux: X11 no tiene mecanismo equivalente; en Wayland las capturas ya exigen
//!   permiso del usuario a través del portal.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub fn exclude_from_capture(window: &gpui_kit::Window) -> Result<(), String> {
    // Solo en builds de desarrollo: permite capturas para probar la interfaz.
    if cfg!(debug_assertions) && std::env::var_os("NOTES_ALLOW_CAPTURE").is_some() {
        return Err("capturas permitidas (NOTES_ALLOW_CAPTURE, solo desarrollo)".into());
    }
    let handle = HasWindowHandle::window_handle(window).map_err(|e| e.to_string())?;
    match handle.as_raw() {
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(h) => macos::exclude(h.ns_view.as_ptr()),
        #[cfg(windows)]
        RawWindowHandle::Win32(h) => windows::exclude(h.hwnd.get()),
        RawWindowHandle::Wayland(_) => Ok(()),
        RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => {
            Err("en X11 cualquier programa puede capturar la pantalla; usa Wayland".into())
        }
        other => Err(format!("plataforma no soportada: {other:?}")),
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
        // y estamos en el hilo principal.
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

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
    };

    pub fn exclude(hwnd: isize) -> Result<(), String> {
        // SAFETY: GPUI nos da un HWND válido de nuestra propia ventana.
        let ok = unsafe { SetWindowDisplayAffinity(hwnd as _, WDA_EXCLUDEFROMCAPTURE) };
        if ok == 0 {
            Err("SetWindowDisplayAffinity falló (requiere Windows 10 2004 o posterior)".into())
        } else {
            Ok(())
        }
    }
}

//! Excluir la ventana de capturas de pantalla y grabaciones.
//!
//! - macOS: `NSWindow.sharingType = .none`.
//! - Windows 10 2004+: `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`.
//! - Linux: en Wayland los clientes Wayland no pueden capturar la pantalla, pero GNOME 48
//!   deja grabarla a cualquier programa de la sesión por `org.gnome.Mutter.ScreenCast`, sin
//!   diálogo (solo con el indicador naranja), y no hay forma de excluir una ventana; en X11
//!   o XWayland cualquier programa puede capturar la pantalla y la app lo avisa.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::i18n::Text;

/// Servidor gráfico real de la ventana en Linux, comprobado por su `RawWindowHandle`.
#[cfg(any(target_os = "linux", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinuxDisplay {
    /// Sesión Wayland nativa: los clientes Wayland quedan aislados, pero GNOME y KDE abren
    /// pantalla, teclado y entrada sintética por D-Bus (ver `secure_input.rs`).
    Wayland,
    /// Sesión X11 nativa: sin aislamiento de pantalla, teclado ni entrada sintética.
    X11,
    /// Ventana abierta bajo XWayland en una sesión Wayland: mismos riesgos que X11.
    XWayland,
    /// Sin servidor gráfico nativo conocido (p. ej. modo headless o error de handle).
    Unknown,
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn classify_linux_display(
    handle: Option<RawWindowHandle>,
    wayland_display: Option<&std::ffi::OsStr>,
    xdg_session_type: Option<&std::ffi::OsStr>,
) -> LinuxDisplay {
    match handle {
        Some(RawWindowHandle::Wayland(_)) => LinuxDisplay::Wayland,
        Some(RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)) => {
            if has_wayland_session(wayland_display, xdg_session_type) {
                LinuxDisplay::XWayland
            } else {
                LinuxDisplay::X11
            }
        }
        _ => LinuxDisplay::Unknown,
    }
}

#[cfg(any(target_os = "linux", test))]
fn has_wayland_session(
    wayland_display: Option<&std::ffi::OsStr>,
    xdg_session_type: Option<&std::ffi::OsStr>,
) -> bool {
    let has_display = wayland_display.is_some_and(|v| !v.is_empty());
    let is_wayland_session = xdg_session_type
        .and_then(|v| v.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("wayland"));
    has_display || is_wayland_session
}

#[cfg(target_os = "linux")]
pub fn linux_display(window: &gpui_kit::Window) -> LinuxDisplay {
    let handle = HasWindowHandle::window_handle(window)
        .ok()
        .map(|h| h.as_raw());
    classify_linux_display(
        handle,
        std::env::var_os("WAYLAND_DISPLAY").as_deref(),
        std::env::var_os("XDG_SESSION_TYPE").as_deref(),
    )
}

#[cfg(any(target_os = "linux", test))]
fn linux_capture_warning(display: LinuxDisplay) -> Option<Text> {
    match display {
        LinuxDisplay::Wayland => None,
        LinuxDisplay::X11 => Some(x11_warning()),
        LinuxDisplay::XWayland => Some(Text::new(
            "en XWayland (X11) cualquier programa puede capturar la pantalla; ejecuta notes en \
             Wayland nativo",
            "on XWayland (X11) any program can capture the screen; run notes on native Wayland",
        )),
        LinuxDisplay::Unknown => Some(Text::new(
            "no se pudo comprobar si la ventana usa Wayland o X11",
            "could not check whether the window uses Wayland or X11",
        )),
    }
}

fn x11_warning() -> Text {
    Text::new(
        "en X11 cualquier programa puede capturar la pantalla; usa Wayland",
        "on X11 any program can capture the screen; use Wayland",
    )
}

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
    #[cfg(target_os = "linux")]
    {
        match linux_capture_warning(linux_display(window)) {
            None => Ok(()),
            Some(msg) => Err(msg),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let handle = HasWindowHandle::window_handle(window)
            .map_err(|e| Text::new(e.to_string(), e.to_string()))?;
        match handle.as_raw() {
            #[cfg(target_os = "macos")]
            RawWindowHandle::AppKit(h) => macos::exclude(h.ns_view.as_ptr()),
            #[cfg(windows)]
            RawWindowHandle::Win32(h) => windows::exclude(h.hwnd.get()),
            RawWindowHandle::Wayland(_) => Ok(()),
            RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => Err(x11_warning()),
            other => Err(crate::text!(
                "plataforma no soportada: {other:?}",
                "unsupported platform: {other:?}"
            )),
        }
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

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::num::NonZeroU32;
    use std::ptr::NonNull;

    use raw_window_handle::{WaylandWindowHandle, XcbWindowHandle, XlibWindowHandle};

    use super::*;

    #[test]
    fn classifies_wayland_x11_and_xwayland() {
        let wl = RawWindowHandle::Wayland(WaylandWindowHandle::new(NonNull::dangling()));
        let xcb = RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::new(1).unwrap()));
        let xlib = RawWindowHandle::Xlib(XlibWindowHandle::new(1));

        assert_eq!(
            classify_linux_display(Some(wl), Some(OsStr::new("wayland-0")), None),
            LinuxDisplay::Wayland
        );
        assert_eq!(
            classify_linux_display(Some(wl), None, None),
            LinuxDisplay::Wayland
        );
        assert_eq!(
            classify_linux_display(Some(xcb), None, Some(OsStr::new("x11"))),
            LinuxDisplay::X11
        );
        assert_eq!(
            classify_linux_display(Some(xlib), Some(OsStr::new("")), None),
            LinuxDisplay::X11
        );
        assert_eq!(
            classify_linux_display(Some(xcb), Some(OsStr::new("wayland-0")), None),
            LinuxDisplay::XWayland
        );
        assert_eq!(
            classify_linux_display(Some(xcb), None, Some(OsStr::new("wayland"))),
            LinuxDisplay::XWayland
        );
        assert_eq!(
            classify_linux_display(None, None, None),
            LinuxDisplay::Unknown
        );
    }

    #[test]
    fn linux_capture_warnings_match_backend() {
        assert!(linux_capture_warning(LinuxDisplay::Wayland).is_none());
        assert!(
            linux_capture_warning(LinuxDisplay::X11)
                .unwrap()
                .get()
                .contains("Wayland")
        );
        assert!(
            linux_capture_warning(LinuxDisplay::XWayland)
                .unwrap()
                .get()
                .contains("XWayland")
        );
        assert!(linux_capture_warning(LinuxDisplay::Unknown).is_some());
    }
}

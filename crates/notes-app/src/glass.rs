//! Efecto de vidrio líquido nativo en macOS (`NSGlassEffectView` en macOS 26+).
//!
//! En macOS 26/27+, AppKit expone `NSGlassEffectView` (API pública) para lograr el
//! acabado Liquid Glass real con refracción y bordes especulares detrás de la capa
//! transparente de GPUI. En macOS 12–15, donde esa clase no existe, cae automáticamente
//! a `WindowBackgroundAppearance::Blurred` (`NSVisualEffectView`). En Linux y Windows
//! no añade vistas nativas y el tema aplica su paleta translúcida sobre el render normal.
//!
//! No debilita `capture.rs`: `NSWindow.sharingType = .none` sigue excluyendo la ventana
//! completa de las capturas y grabaciones de pantalla.

use gpui_kit::Window;

/// Geometría del vidrio líquido detrás de la ventana.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GlassMode {
    /// Tema opaco (Clásico, Papel): sin vidrio nativo.
    Off,
    /// Vidrio de ventana completa (pantalla de bloqueo o barra lateral plegada).
    FullWindow,
    /// Vidrio de fondo más cápsula flotante detrás de la barra lateral (estilo Apple Notes).
    WithSidebar { sidebar_width: f64, inset: f64 },
}

/// Estado de las vistas nativas de vidrio líquido adjuntas a la ventana principal.
#[derive(Default)]
pub struct WindowGlass {
    mode: Option<GlassMode>,
    #[cfg(target_os = "macos")]
    views: macos::GlassViews,
}

impl WindowGlass {
    pub fn new() -> Self {
        Self::default()
    }

    /// Aplica o retira las vistas de vidrio nativo según el modo actual.
    ///
    /// Es idempotente: si el modo no ha cambiado, no toca AppKit.
    pub fn sync(&mut self, window: &Window, mode: GlassMode) {
        if self.mode == Some(mode) {
            return;
        }
        self.mode = Some(mode);

        #[cfg(target_os = "macos")]
        macos::sync(window, &mut self.views, mode);

        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }

    /// Si esta máquina ofrece vidrio líquido nativo (`NSGlassEffectView` o vibrancia macOS).
    #[cfg(target_os = "macos")]
    pub fn supported() -> bool {
        true
    }

    #[cfg(not(target_os = "macos"))]
    pub fn supported() -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use gpui_kit::{Window, WindowBackgroundAppearance};
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::GlassMode;

    /// `NSGlassEffectViewStyleRegular`
    const GLASS_STYLE_REGULAR: isize = 0;
    /// `NSGlassEffectViewStyleClear`
    const GLASS_STYLE_CLEAR: isize = 1;
    /// `NSWindowBelow`
    const NS_WINDOW_BELOW: isize = -1;
    /// `NSViewWidthSizable | NSViewHeightSizable`
    const RESIZE_FILL: usize = 2 | 16;
    /// `NSViewMaxXMargin | NSViewHeightSizable`
    const RESIZE_LEFT_BAR: usize = 4 | 16;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        origin: NSPoint,
        size: NSSize,
    }

    unsafe impl Encode for NSPoint {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }

    unsafe impl Encode for NSSize {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }

    unsafe impl Encode for NSRect {
        const ENCODING: Encoding =
            Encoding::Struct("CGRect", &[NSPoint::ENCODING, NSSize::ENCODING]);
    }

    #[derive(Default)]
    pub struct GlassViews {
        backdrop: Option<*mut AnyObject>,
        sidebar: Option<*mut AnyObject>,
    }

    impl GlassViews {
        fn clear(&mut self) {
            // SAFETY: Punteros retenidos por nosotros con `alloc/initWithFrame:` en el hilo
            // principal. Retirarlos de su supervista y liberarlos evita fugas.
            unsafe {
                if let Some(view) = self.sidebar.take() {
                    let _: () = msg_send![view, removeFromSuperview];
                    let _: () = msg_send![view, release];
                }
                if let Some(view) = self.backdrop.take() {
                    let _: () = msg_send![view, removeFromSuperview];
                    let _: () = msg_send![view, release];
                }
            }
        }
    }

    impl Drop for GlassViews {
        fn drop(&mut self) {
            self.clear();
        }
    }

    pub fn sync(window: &Window, views: &mut GlassViews, mode: GlassMode) {
        if mode == GlassMode::Off {
            views.clear();
            window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            return;
        }

        let Some(glass_cls) = AnyClass::get(c"NSGlassEffectView") else {
            // macOS 12–15: no existe `NSGlassEffectView`; usar la vibrancia nativa de GPUI.
            views.clear();
            window.set_background_appearance(WindowBackgroundAppearance::Blurred);
            return;
        };

        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(h) = handle.as_raw() else {
            return;
        };

        // Hacer transparente la capa Metal de GPUI conservando la sombra real de la ventana.
        window.set_background_appearance(WindowBackgroundAppearance::Transparent);

        // SAFETY: `ns_view` es la `GPUIView` viva de la ventana, estamos en el hilo principal
        // y solo usamos selectores públicos de AppKit (`NSView`, `NSWindow`, `NSGlassEffectView`).
        unsafe {
            let gpui_view = h.ns_view.as_ptr().cast::<AnyObject>();
            let ns_window: *mut AnyObject = msg_send![gpui_view, window];
            if ns_window.is_null() {
                return;
            }
            let content_view: *mut AnyObject = msg_send![ns_window, contentView];
            if content_view.is_null() {
                return;
            }
            let bounds: NSRect = msg_send![content_view, bounds];

            let backdrop = match views.backdrop {
                Some(v) => v,
                None => {
                    let v: *mut AnyObject = msg_send![glass_cls, alloc];
                    let v: *mut AnyObject = msg_send![v, initWithFrame: bounds];
                    let _: () = msg_send![v, setCornerRadius: 18.0f64];
                    let _: () = msg_send![v, setAutoresizingMask: RESIZE_FILL];
                    let _: () = msg_send![
                        content_view,
                        addSubview: v,
                        positioned: NS_WINDOW_BELOW,
                        relativeTo: gpui_view
                    ];
                    views.backdrop = Some(v);
                    v
                }
            };

            match mode {
                GlassMode::Off => unreachable!(),
                GlassMode::FullWindow => {
                    let _: () = msg_send![backdrop, setFrame: bounds];
                    let _: () = msg_send![backdrop, setStyle: GLASS_STYLE_REGULAR];
                    if let Some(sb) = views.sidebar {
                        let _: () = msg_send![sb, setHidden: Bool::YES];
                    }
                }
                GlassMode::WithSidebar {
                    sidebar_width,
                    inset,
                } => {
                    let _: () = msg_send![backdrop, setFrame: bounds];
                    let _: () = msg_send![backdrop, setStyle: GLASS_STYLE_CLEAR];
                    let sb_frame = NSRect {
                        origin: NSPoint { x: inset, y: inset },
                        size: NSSize {
                            width: sidebar_width,
                            height: (bounds.size.height - 2.0 * inset).max(60.0),
                        },
                    };
                    let sb = match views.sidebar {
                        Some(v) => {
                            let _: () = msg_send![v, setFrame: sb_frame];
                            let _: () = msg_send![v, setHidden: Bool::NO];
                            v
                        }
                        None => {
                            let v: *mut AnyObject = msg_send![glass_cls, alloc];
                            let v: *mut AnyObject = msg_send![v, initWithFrame: sb_frame];
                            let _: () = msg_send![v, setStyle: GLASS_STYLE_REGULAR];
                            let _: () = msg_send![v, setCornerRadius: 16.0f64];
                            let _: () = msg_send![v, setAutoresizingMask: RESIZE_LEFT_BAR];
                            let _: () = msg_send![
                                content_view,
                                addSubview: v,
                                positioned: NS_WINDOW_BELOW,
                                relativeTo: gpui_view
                            ];
                            views.sidebar = Some(v);
                            v
                        }
                    };
                    let _ = sb;
                }
            }
        }
    }
}

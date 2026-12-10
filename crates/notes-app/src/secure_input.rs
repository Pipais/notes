//! Entrada segura mientras la ventana está delante: otros programas no pueden registrar lo
//! que se teclea.
//!
//! - macOS: activa `EnableSecureEventInput` de Carbon cuando la ventana tiene el foco y la
//!   desactiva al perderlo (dejarla puesta en segundo plano estropearía en todo el sistema
//!   las apps que escuchan el teclado). No cubre root ni controladores del sistema.
//! - Linux en Wayland: no hay forma de protegerlo. GNOME 48 y KDE Plasma 6.3 (Debian 13)
//!   entregan todas las teclas por `org.freedesktop.a11y.KeyboardMonitor` a quien tenga el
//!   nombre de D-Bus del lector de pantalla (`org.gnome.Orca.KeyboardMonitor`), y cualquier
//!   programa de la sesión puede quedárselo un momento; además dejan inyectar teclas y
//!   clics sin permiso (escritorio remoto de Mutter, EIS de KWin). La app lo avisa siempre
//!   (ver `docs/seguridad.md`, apartado 15).
//! - Linux en X11 o XWayland: cualquier cliente X11 puede escuchar todas las teclas; la app
//!   muestra un aviso recomendando Wayland.

/// Estado de la protección contra registradores de teclas.
pub struct SecureInput {
    state: platform::State,
}

impl SecureInput {
    pub fn new(window: &gpui_kit::Window) -> Self {
        Self {
            state: platform::State::new(window),
        }
    }

    /// Aviso inicial independiente del foco (p. ej. sesión X11 en Linux).
    pub fn initial_warning(&self) -> Option<String> {
        self.state.initial_warning()
    }

    /// Activa o desactiva la entrada segura al cambiar el foco. Devuelve un aviso si falla.
    pub fn set(&mut self, on: bool) -> Option<String> {
        self.state.set(on)
    }
}

impl Drop for SecureInput {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[cfg(any(target_os = "linux", test))]
fn linux_warning(display: crate::capture::LinuxDisplay) -> Option<&'static str> {
    use crate::capture::LinuxDisplay;
    match display {
        // Comprobado atacando GNOME 48 y KDE Plasma 6.3: un programa cualquiera escuchó las
        // teclas y manejó la app (y en GNOME empezó a grabar la pantalla). Un solo aviso
        // cubre todo.
        LinuxDisplay::Wayland => Some(
            "Linux (versión preliminar): cualquier programa de tu usuario puede registrar lo \
             que tecleas, contraseña incluida, manejar la app y, en GNOME, grabar la pantalla. \
             No abras el baúl con programas en marcha en los que no confíes",
        ),
        LinuxDisplay::X11 => {
            Some("En X11 otros programas pueden registrar lo que tecleas; usa Wayland")
        }
        LinuxDisplay::XWayland => Some(
            "En XWayland (X11) otros programas pueden registrar lo que tecleas; ejecuta notes en \
             Wayland nativo",
        ),
        LinuxDisplay::Unknown => Some(
            "No se pudo comprobar el servidor gráfico: otros programas podrían registrar lo que \
             tecleas",
        ),
    }
}

#[cfg(target_os = "macos")]
mod platform {
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn EnableSecureEventInput() -> i32;
        fn DisableSecureEventInput() -> i32;
    }

    /// Activa o desactiva la entrada segura sin llamadas repetidas: macOS lleva la cuenta de
    /// cuántas veces se ha activado y hay que desactivarla otras tantas.
    pub struct State {
        enabled: bool,
    }

    impl State {
        pub fn new(_window: &gpui_kit::Window) -> Self {
            Self { enabled: false }
        }

        pub fn initial_warning(&self) -> Option<String> {
            None
        }

        pub fn set(&mut self, on: bool) -> Option<String> {
            if on == self.enabled {
                return None;
            }
            // SAFETY: funciones de Carbon sin argumentos; se pueden llamar desde el hilo
            // principal en cualquier momento.
            let status = unsafe {
                if on {
                    EnableSecureEventInput()
                } else {
                    DisableSecureEventInput()
                }
            };
            if status == 0 {
                self.enabled = on;
                None
            } else {
                Some(format!(
                    "No se pudo cambiar la entrada segura (error {status}): otros programas \
                     podrían registrar lo que tecleas"
                ))
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use crate::capture::{LinuxDisplay, linux_display};

    pub struct State {
        display: LinuxDisplay,
    }

    impl State {
        pub fn new(window: &gpui_kit::Window) -> Self {
            Self {
                display: linux_display(window),
            }
        }

        pub fn initial_warning(&self) -> Option<String> {
            super::linux_warning(self.display).map(str::to_string)
        }

        pub fn set(&mut self, _on: bool) -> Option<String> {
            None
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod platform {
    pub struct State {
        enabled: bool,
    }

    impl State {
        pub fn new(_window: &gpui_kit::Window) -> Self {
            Self { enabled: false }
        }

        pub fn initial_warning(&self) -> Option<String> {
            None
        }

        pub fn set(&mut self, on: bool) -> Option<String> {
            if on == self.enabled {
                return None;
            }
            if on {
                Some(
                    "La protección contra registradores de teclas no existe en este sistema".into(),
                )
            } else {
                self.enabled = false;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::capture::LinuxDisplay;

    use super::linux_warning;

    #[test]
    fn linux_secure_input_warnings_match_backend() {
        assert!(
            linux_warning(LinuxDisplay::Wayland)
                .unwrap()
                .contains("contraseña incluida")
        );
        assert!(
            linux_warning(LinuxDisplay::X11)
                .unwrap()
                .contains("Wayland")
        );
        assert!(
            linux_warning(LinuxDisplay::XWayland)
                .unwrap()
                .contains("XWayland")
        );
        assert!(linux_warning(LinuxDisplay::Unknown).is_some());
    }
}

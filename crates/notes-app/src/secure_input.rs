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

use crate::i18n::Text;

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
    pub fn initial_warning(&self) -> Option<Text> {
        self.state.initial_warning()
    }

    /// Activa o desactiva la entrada segura al cambiar el foco. Devuelve un aviso si falla.
    pub fn set(&mut self, on: bool) -> Option<Text> {
        self.state.set(on)
    }
}

impl Drop for SecureInput {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[cfg(any(target_os = "linux", test))]
fn linux_warning(display: crate::capture::LinuxDisplay) -> Option<Text> {
    use crate::capture::LinuxDisplay;
    Some(match display {
        // Comprobado atacando GNOME 48 y KDE Plasma 6.3: un programa cualquiera escuchó las
        // teclas y manejó la app (y en GNOME empezó a grabar la pantalla). Un solo aviso
        // cubre todo.
        LinuxDisplay::Wayland => Text::new(
            "Linux (versión preliminar): cualquier programa de tu usuario puede registrar lo \
             que tecleas, contraseña incluida, manejar la app y, en GNOME, grabar la pantalla. \
             No abras el baúl con programas en marcha en los que no confíes",
            "Linux (preview): any program running as your user can log what you type, \
             password included, control the app and, on GNOME, record the screen. Do not open \
             the vault while programs you don't trust are running",
        ),
        LinuxDisplay::X11 => Text::new(
            "En X11 otros programas pueden registrar lo que tecleas; usa Wayland",
            "On X11 other programs can log what you type; use Wayland",
        ),
        LinuxDisplay::XWayland => Text::new(
            "En XWayland (X11) otros programas pueden registrar lo que tecleas; ejecuta notes en \
             Wayland nativo",
            "On XWayland (X11) other programs can log what you type; run notes on native \
             Wayland",
        ),
        LinuxDisplay::Unknown => Text::new(
            "No se pudo comprobar el servidor gráfico: otros programas podrían registrar lo que \
             tecleas",
            "Could not check the display server: other programs might log what you type",
        ),
    })
}

#[cfg(target_os = "macos")]
mod platform {
    use crate::i18n::Text;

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

        pub fn initial_warning(&self) -> Option<Text> {
            None
        }

        pub fn set(&mut self, on: bool) -> Option<Text> {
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
                Some(crate::text!(
                    "No se pudo cambiar la entrada segura (error {status}): otros programas \
                     podrían registrar lo que tecleas",
                    "Could not change secure input (error {status}): other programs might log \
                     what you type"
                ))
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use crate::i18n::Text;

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

        pub fn initial_warning(&self) -> Option<Text> {
            super::linux_warning(self.display)
        }

        pub fn set(&mut self, _on: bool) -> Option<Text> {
            None
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod platform {
    use crate::i18n::Text;

    pub struct State {
        enabled: bool,
    }

    impl State {
        pub fn new(_window: &gpui_kit::Window) -> Self {
            Self { enabled: false }
        }

        pub fn initial_warning(&self) -> Option<Text> {
            None
        }

        pub fn set(&mut self, on: bool) -> Option<Text> {
            if on == self.enabled {
                return None;
            }
            if on {
                Some(Text::new(
                    "La protección contra registradores de teclas no existe en este sistema",
                    "Protection against keyloggers does not exist on this system",
                ))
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
                .get()
                .contains("contraseña incluida")
        );
        assert!(
            linux_warning(LinuxDisplay::X11)
                .unwrap()
                .get()
                .contains("Wayland")
        );
        assert!(
            linux_warning(LinuxDisplay::XWayland)
                .unwrap()
                .get()
                .contains("XWayland")
        );
        assert!(linux_warning(LinuxDisplay::Unknown).is_some());
    }
}

//! Entrada segura mientras la ventana está delante: otros programas no pueden registrar lo
//! que se teclea.
//!
//! - macOS: activa `EnableSecureEventInput` de Carbon cuando la ventana tiene el foco y la
//!   desactiva al perderlo (dejarla puesta en segundo plano estropearía en todo el sistema
//!   las apps que escuchan el teclado). No cubre root ni controladores del sistema.

use crate::i18n::Text;

/// Estado de la protección contra registradores de teclas.
pub struct SecureInput {
    state: platform::State,
}

impl SecureInput {
    pub fn new() -> Self {
        Self {
            state: platform::State::new(),
        }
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
        pub fn new() -> Self {
            Self { enabled: false }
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

#[cfg(not(target_os = "macos"))]
mod platform {
    use crate::i18n::Text;

    pub struct State {
        enabled: bool,
    }

    impl State {
        pub fn new() -> Self {
            Self { enabled: false }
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

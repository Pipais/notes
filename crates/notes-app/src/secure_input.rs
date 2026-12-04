//! Entrada segura mientras la ventana está delante: otros programas no pueden registrar lo
//! que se teclea.
//!
//! Un programa con permiso de Monitorización de entrada puede escuchar todas las teclas
//! del sistema (un registrador de teclas). Vería la contraseña al abrir el baúl y todo lo
//! que se escribe en las notas. Con la entrada segura de macOS (`EnableSecureEventInput`),
//! las teclas solo llegan a la app que tiene el foco y los que escuchan no reciben nada.
//! Es lo mismo que hacen los campos de contraseña del sistema y la "Entrada de teclado
//! segura" de Terminal.
//!
//! Se activa cuando la ventana pasa a estar delante y se desactiva cuando deja de estarlo:
//! dejarla puesta en segundo plano estropearía en todo el sistema las apps que escuchan el
//! teclado.
//!
//! Coste: mientras `notes` está delante, las apps que escuchan el teclado no ven lo que
//! tecleas (abreviaturas de TextExpander, atajos de Keyboard Maestro o BetterTouchTool).
//!
//! No cubre: root, ni un registrador instalado como controlador o extensión del sistema.

/// Activa o desactiva la entrada segura, sin llamadas repetidas: macOS lleva la cuenta de
/// cuántas veces se ha activado y hay que desactivarla otras tantas.
pub struct SecureInput {
    enabled: bool,
}

impl SecureInput {
    pub fn new() -> Self {
        Self { enabled: false }
    }

    /// Devuelve un aviso si no se pudo activar.
    pub fn set(&mut self, on: bool) -> Option<String> {
        if on == self.enabled {
            return None;
        }
        match platform::set(on) {
            Ok(()) => {
                self.enabled = on;
                None
            }
            Err(e) => Some(e),
        }
    }
}

impl Drop for SecureInput {
    fn drop(&mut self) {
        self.set(false);
    }
}

#[cfg(target_os = "macos")]
mod platform {
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn EnableSecureEventInput() -> i32;
        fn DisableSecureEventInput() -> i32;
    }

    pub fn set(on: bool) -> Result<(), String> {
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
            Ok(())
        } else {
            Err(format!(
                "No se pudo cambiar la entrada segura (error {status}): otros programas podrían \
                 registrar lo que tecleas"
            ))
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub fn set(on: bool) -> Result<(), String> {
        if on {
            Err("La protección contra registradores de teclas no existe en este sistema".into())
        } else {
            Ok(())
        }
    }
}

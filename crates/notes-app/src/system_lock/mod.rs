//! Bloquear el baúl en cuanto el equipo se suspende, se bloquea la pantalla o se cambia de
//! usuario, y medir el autobloqueo con un reloj que no se para mientras el equipo duerme.
//!
//! El autobloqueo cuenta el tiempo sin usar la app. Medido con `Instant`, que en macOS no
//! avanza mientras el equipo duerme, cerrar la tapa con el baúl abierto lo dejaba abierto al
//! despertar, aunque hubieran pasado días: para ese reloj, no había pasado el tiempo. Ahora:
//!
//! - Al suspenderse el equipo, al bloquearse la pantalla y al cambiar a otro usuario, el
//!   sistema avisa a las apps y `notes` se bloquea en el acto: guarda, borra la clave y las
//!   notas de memoria y vuelve a pedir la contraseña. Así el baúl no está abierto mientras el
//!   equipo duerme (la memoria puede acabar en la imagen de hibernación del disco) ni cuando
//!   alguien lo despierta. En macOS escucha `NSWorkspace` y `com.apple.screenIsLocked`.
//! - Por si se pierde un aviso, el autobloqueo mide con un reloj que sí cuenta el tiempo
//!   dormido ([`Clock`], `CLOCK_MONOTONIC` en macOS): al despertar, si ha pasado el tiempo,
//!   se bloquea igual.
//!
//! Coste: al volver de la suspensión o del bloqueo de pantalla, hay que escribir la
//! contraseña otra vez.
//!
//! No cubre: un equipo que no se suspende ni se bloquea (la tapa cerrada con una pantalla
//! externa, o sin contraseña para desbloquear la pantalla). Ahí sigue mandando el
//! autobloqueo por inactividad.

use std::time::Duration;

use crate::i18n::tr;

/// Por qué se bloquea el baúl sin que lo pida el usuario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum Reason {
    Sleep,
    ScreenLocked,
    SessionSwitched,
}

impl Reason {
    /// Lo que se le cuenta al usuario en la pantalla de bloqueo.
    pub fn message(self) -> &'static str {
        match self {
            #[cfg(target_os = "macos")]
            Reason::Sleep => tr(
                "Se bloqueó al suspenderse el Mac.",
                "Locked when the Mac went to sleep.",
            ),
            #[cfg(not(target_os = "macos"))]
            Reason::Sleep => tr(
                "Se bloqueó al suspenderse el equipo.",
                "Locked when the computer went to sleep.",
            ),
            Reason::ScreenLocked => tr(
                "Se bloqueó al bloquearse la pantalla.",
                "Locked when the screen was locked.",
            ),
            Reason::SessionSwitched => tr(
                "Se bloqueó al cambiar de usuario.",
                "Locked when switching users.",
            ),
        }
    }
}

/// Empieza a escuchar los avisos del sistema. Llamar una vez, en el hilo principal, con la
/// app ya en marcha. Cada aviso llega por el canal; si el sistema no los da, nunca llega
/// ninguno.
pub fn watch() -> async_channel::Receiver<Reason> {
    let (tx, rx) = async_channel::unbounded();
    platform::watch(tx);
    rx
}

/// Un instante de un reloj que sigue contando mientras el equipo duerme (`Instant` no).
#[derive(Clone, Copy, Debug)]
pub struct Clock(Duration);

impl Clock {
    pub fn now() -> Self {
        Self(platform::now())
    }

    pub fn elapsed(&self) -> Duration {
        platform::now().saturating_sub(self.0)
    }
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(not(target_os = "macos"))]
mod platform {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use super::Reason;

    /// Fuera de macOS aún no se escuchan los avisos del sistema (ver `TODO.md`).
    pub fn watch(tx: async_channel::Sender<Reason>) {
        // El canal sigue abierto para que la app no lo tome por cerrado.
        std::mem::forget(tx);
    }

    pub fn now() -> Duration {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_moves_forward() {
        let t = Clock::now();
        std::thread::sleep(Duration::from_millis(20));
        assert!(t.elapsed() >= Duration::from_millis(20));
    }

    #[test]
    fn reason_messages_match_os() {
        #[cfg(target_os = "macos")]
        assert_eq!(Reason::Sleep.message(), "Se bloqueó al suspenderse el Mac.");
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            Reason::Sleep.message(),
            "Se bloqueó al suspenderse el equipo."
        );
        assert_eq!(
            Reason::ScreenLocked.message(),
            "Se bloqueó al bloquearse la pantalla."
        );
        assert_eq!(
            Reason::SessionSwitched.message(),
            "Se bloqueó al cambiar de usuario."
        );
    }
}

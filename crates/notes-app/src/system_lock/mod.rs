//! Bloquear el baúl en cuanto el equipo se suspende, se bloquea la pantalla o se cambia de
//! usuario, y medir el autobloqueo con un reloj que no se para mientras el equipo duerme.
//!
//! El autobloqueo cuenta el tiempo sin usar la app. Medido con `Instant`, que en macOS y en
//! Linux (`CLOCK_MONOTONIC`) no avanza mientras el equipo duerme, cerrar la tapa con el baúl
//! abierto lo dejaba abierto al despertar, aunque hubieran pasado días: para ese reloj, no
//! había pasado el tiempo. Ahora:
//!
//! - Al suspenderse el equipo, al bloquearse la pantalla y al cambiar a otro usuario, el
//!   sistema avisa a las apps y `notes` se bloquea en el acto: guarda, borra la clave y las
//!   notas de memoria y vuelve a pedir la contraseña. Así el baúl no está abierto mientras el
//!   equipo duerme (la memoria puede acabar en la imagen de hibernación del disco) ni cuando
//!   alguien lo despierta.
//!   - En macOS escucha `NSWorkspace` y `com.apple.screenIsLocked`.
//!   - En Linux escucha `systemd-logind` por el bus del sistema (`PrepareForSleep` con un
//!     inhibidor `"delay"` que se libera tras dar margen para guardar y bloquear, `Lock` y el
//!     cambio de la propiedad `Active` en la sesión) y las señales de bloqueo de escritorio en
//!     el bus de sesión (`org.gnome.ScreenSaver` y `org.freedesktop.ScreenSaver`).
//! - Por si se pierde un aviso (o si D-Bus no está disponible), el autobloqueo mide con un
//!   reloj que sí cuenta el tiempo dormido ([`Clock`], `CLOCK_MONOTONIC` en macOS y
//!   `CLOCK_BOOTTIME` en Linux): al despertar, si ha pasado el tiempo, se bloquea igual.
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
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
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

/// Cuántos bloqueos por aviso del sistema ha terminado ya la interfaz. En Linux, al
/// suspender, el inhibidor de `logind` se suelta en cuanto este número sube (el baúl ya
/// está guardado y cerrado), y no tras una espera fija que podría quedarse corta.
static LOCKS_HANDLED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// La interfaz lo llama después de bloquear el baúl por un aviso que llegó de [`watch`].
pub fn lock_handled() {
    LOCKS_HANDLED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn locks_handled() -> u64 {
    LOCKS_HANDLED.load(std::sync::atomic::Ordering::SeqCst)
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

/// Traducción pura de eventos D-Bus de Linux a [`Reason`] (compilada también en tests para
/// verificarla en cualquier sistema operativo).
#[cfg(any(target_os = "linux", test))]
mod linux_events {
    use super::Reason;

    /// `org.freedesktop.login1.Manager.PrepareForSleep(start)`: solo bloquea al entrar en
    /// suspensión (`start == true`); `false` indica reanudación tras despertar.
    pub fn prepare_for_sleep(start: bool) -> Option<Reason> {
        start.then_some(Reason::Sleep)
    }

    /// `ActiveChanged(active)` en `org.gnome.ScreenSaver` u `org.freedesktop.ScreenSaver`:
    /// solo bloquea cuando el salvapantallas/bloqueo se activa (`active == true`).
    pub fn screen_saver_active(active: bool) -> Option<Reason> {
        active.then_some(Reason::ScreenLocked)
    }

    /// Propiedades cambiadas en `org.freedesktop.login1.Session`:
    /// - `Active == false` → cambio de sesión/usuario (`SessionSwitched`).
    /// - `LockedHint == true` → sesión bloqueada (`ScreenLocked`).
    pub fn session_property_change(
        active: Option<bool>,
        locked_hint: Option<bool>,
    ) -> Option<Reason> {
        if active == Some(false) {
            Some(Reason::SessionSwitched)
        } else if locked_hint == Some(true) {
            Some(Reason::ScreenLocked)
        } else {
            None
        }
    }
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod platform {
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    use super::Reason;

    /// Fuera de macOS y Linux aún no se escuchan los avisos del sistema (ver `TODO.md`).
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
    use super::linux_events::{prepare_for_sleep, screen_saver_active, session_property_change};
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

    #[test]
    fn dbus_signal_mapping_handles_all_cases() {
        assert_eq!(prepare_for_sleep(true), Some(Reason::Sleep));
        assert_eq!(prepare_for_sleep(false), None);

        assert_eq!(screen_saver_active(true), Some(Reason::ScreenLocked));
        assert_eq!(screen_saver_active(false), None);

        assert_eq!(
            session_property_change(Some(false), None),
            Some(Reason::SessionSwitched)
        );
        assert_eq!(session_property_change(Some(true), None), None);
        assert_eq!(
            session_property_change(None, Some(true)),
            Some(Reason::ScreenLocked)
        );
        assert_eq!(session_property_change(None, Some(false)), None);
        assert_eq!(session_property_change(None, None), None);
        assert_eq!(
            session_property_change(Some(false), Some(true)),
            Some(Reason::SessionSwitched)
        );
    }
}

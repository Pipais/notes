//! Bloquear el baúl en cuanto el Mac se suspende, se bloquea la pantalla o se cambia de
//! usuario, y medir el autobloqueo con un reloj que no se para mientras el Mac duerme.
//!
//! El autobloqueo cuenta el tiempo sin usar la app. Medido con `Instant`, que en macOS no
//! avanza mientras el Mac duerme, cerrar la tapa con el baúl abierto lo dejaba abierto al
//! despertar, aunque hubieran pasado días: para ese reloj, no había pasado el tiempo. Ahora:
//!
//! - Al suspenderse el Mac, al bloquearse la pantalla y al cambiar a otro usuario, macOS
//!   avisa a las apps y la app se bloquea en el acto: guarda, borra la clave y las notas de
//!   memoria y vuelve a pedir la contraseña. Así el baúl no está abierto mientras el Mac
//!   duerme (la memoria de un Mac dormido puede acabar en la imagen de hibernación del
//!   disco) ni cuando alguien lo despierta.
//! - Por si se pierde un aviso, el autobloqueo mide con un reloj que sí cuenta el tiempo
//!   dormido ([`Clock`]): al despertar, si ha pasado el tiempo, se bloquea igual.
//!
//! Coste: al volver de la suspensión o del bloqueo de pantalla, hay que escribir la
//! contraseña otra vez.
//!
//! No cubre: un Mac que no se suspende ni se bloquea (la tapa cerrada con una pantalla
//! externa, o sin contraseña para desbloquear la pantalla). Ahí sigue mandando el
//! autobloqueo por inactividad.

use std::time::Duration;

/// Por qué se bloquea el baúl sin que lo pida el usuario.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), expect(dead_code))]
pub enum Reason {
    Sleep,
    ScreenLocked,
    SessionSwitched,
}

impl Reason {
    /// Lo que se le cuenta al usuario en la pantalla de bloqueo.
    pub fn message(self) -> &'static str {
        match self {
            Reason::Sleep => "Se bloqueó al suspenderse el Mac.",
            Reason::ScreenLocked => "Se bloqueó al bloquearse la pantalla.",
            Reason::SessionSwitched => "Se bloqueó al cambiar de usuario.",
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

/// Un instante de un reloj que sigue contando mientras el Mac duerme (`Instant` no).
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
mod platform {
    use std::ptr::{self, NonNull};
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    use super::Reason;

    /// `CLOCK_MONOTONIC` de macOS cuenta el tiempo dormido (`CLOCK_UPTIME_RAW`, el de
    /// `Instant`, no).
    pub fn now() -> Duration {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` es un `timespec` válido; `CLOCK_MONOTONIC` siempre existe.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    }

    /// Avisos de `NSWorkspace` (van a su propio centro de notificaciones).
    const WORKSPACE: [(&str, Reason); 2] = [
        ("NSWorkspaceWillSleepNotification", Reason::Sleep),
        (
            "NSWorkspaceSessionDidResignActiveNotification",
            Reason::SessionSwitched,
        ),
    ];
    /// Aviso de pantalla bloqueada: no está documentado, pero es el que usan las apps de
    /// contraseñas. Llega por el centro de notificaciones distribuidas.
    const SCREEN_LOCKED: &str = "com.apple.screenIsLocked";

    /// Un `NSString` (+0, liberado por el autorelease pool).
    ///
    /// SAFETY: llamar en el hilo principal.
    unsafe fn ns_string(s: &str) -> *mut AnyObject {
        unsafe {
            let alloc: *mut AnyObject = msg_send![class!(NSString), alloc];
            let string: *mut AnyObject = msg_send![
                alloc,
                initWithBytes: s.as_ptr().cast::<std::ffi::c_void>(),
                length: s.len(),
                encoding: 4usize // NSUTF8StringEncoding
            ];
            msg_send![string, autorelease]
        }
    }

    /// SAFETY: `center` es un `NSNotificationCenter` válido; hilo principal.
    unsafe fn observe(
        center: *mut AnyObject,
        name: &str,
        reason: Reason,
        tx: &async_channel::Sender<Reason>,
    ) -> bool {
        let tx = tx.clone();
        let block = RcBlock::new(move |_note: NonNull<AnyObject>| {
            // Sin cola: el bloque corre en cuanto llega el aviso y la app se bloquea en la
            // siguiente vuelta del bucle principal, antes de que el Mac se duerma.
            let _ = tx.try_send(reason);
        });
        // SAFETY: el centro copia el bloque y lo guarda mientras vive el observador, que
        // dura lo que la app (no se retira nunca).
        let observer: *mut AnyObject = unsafe {
            msg_send![
                center,
                addObserverForName: ns_string(name),
                object: ptr::null_mut::<AnyObject>(),
                queue: ptr::null_mut::<AnyObject>(),
                usingBlock: &*block
            ]
        };
        !observer.is_null()
    }

    pub fn watch(tx: async_channel::Sender<Reason>) {
        // SAFETY: hilo principal con NSApp creado; los centros son objetos compartidos.
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            let center: *mut AnyObject = msg_send![workspace, notificationCenter];
            for (name, reason) in WORKSPACE {
                observe(center, name, reason, &tx);
            }
            let distributed: *mut AnyObject =
                msg_send![class!(NSDistributedNotificationCenter), defaultCenter];
            observe(distributed, SCREEN_LOCKED, Reason::ScreenLocked, &tx);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use std::time::Duration;

    use super::Reason;

    /// Fuera de macOS aún no se escuchan los avisos del sistema (ver `TODO.md`).
    pub fn watch(tx: async_channel::Sender<Reason>) {
        // El canal sigue abierto para que la app no lo tome por cerrado.
        std::mem::forget(tx);
    }

    /// En Linux, `CLOCK_BOOTTIME` cuenta el tiempo suspendido.
    #[cfg(target_os = "linux")]
    pub fn now() -> Duration {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` es un `timespec` válido; `CLOCK_BOOTTIME` existe en Linux.
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    }

    #[cfg(not(target_os = "linux"))]
    pub fn now() -> Duration {
        use std::sync::OnceLock;
        use std::time::Instant;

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
}

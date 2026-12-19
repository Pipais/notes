//! Bloqueo al suspender, bloquear pantalla o cambiar de usuario en macOS (`NSWorkspace` y `CLOCK_MONOTONIC`).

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

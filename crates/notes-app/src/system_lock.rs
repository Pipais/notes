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

#[cfg(target_os = "linux")]
mod platform {
    use std::collections::HashMap;
    use std::env;
    use std::thread;
    use std::time::Duration;

    use smol::stream::StreamExt;
    use zbus::message::Type as MessageType;
    use zbus::zvariant::{OwnedFd, OwnedObjectPath, OwnedValue, Value};
    use zbus::{Connection, MatchRule, MessageStream};

    use super::Reason;
    use super::linux_events::{prepare_for_sleep, screen_saver_active, session_property_change};

    /// Espera máxima entre enviar `Reason::Sleep` a la interfaz y soltar el inhibidor
    /// `"delay"` de `systemd-logind`.
    ///
    /// El inhibidor se suelta en cuanto la interfaz confirma que ha bloqueado
    /// ([`super::lock_handled`]): normalmente unos milisegundos. Esta espera solo cuenta si
    /// la interfaz está ocupada (p. ej. guardando adjuntos grandes) y queda por debajo del
    /// límite por defecto de `logind` (`InhibitDelayMaxSec=5`), pasado el cual suspendería
    /// de todos modos.
    pub(super) const SLEEP_INHIBITOR_RELEASE_DELAY: Duration = Duration::from_secs(4);

    const LOGIN1_BUS: &str = "org.freedesktop.login1";
    const LOGIN1_PATH: &str = "/org/freedesktop/login1";
    const LOGIN1_MANAGER: &str = "org.freedesktop.login1.Manager";
    const LOGIN1_SESSION: &str = "org.freedesktop.login1.Session";
    const LOGIN1_USER: &str = "org.freedesktop.login1.User";
    const DBUS_PROPERTIES: &str = "org.freedesktop.DBus.Properties";
    const GNOME_SCREENSAVER: &str = "org.gnome.ScreenSaver";
    const FDO_SCREENSAVER: &str = "org.freedesktop.ScreenSaver";

    /// En Linux, `CLOCK_BOOTTIME` cuenta el tiempo suspendido.
    pub fn now() -> Duration {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` es un `timespec` válido; `CLOCK_BOOTTIME` existe en Linux.
        unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) };
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    }

    pub fn watch(tx: async_channel::Sender<Reason>) {
        let tx_thread = tx.clone();
        let spawned = thread::Builder::new()
            .name("notes-system-lock".into())
            .spawn(move || {
                smol::block_on(run_watchers(tx_thread));
            });

        if spawned.is_err() {
            // Sin hilo no llegará ningún aviso; mantener el canal abierto para que la tarea
            // de la interfaz siga esperando (el autobloqueo por inactividad sigue activo).
            std::mem::forget(tx);
        }
    }

    async fn run_watchers(tx: async_channel::Sender<Reason>) {
        let ex = smol::LocalExecutor::new();
        let pid = std::process::id();
        let xdg_session_id = env::var("XDG_SESSION_ID").ok().filter(|s| !s.is_empty());
        // SAFETY: `getuid` no tiene precondiciones ni puede fallar.
        let uid = unsafe { libc::getuid() };

        ex.run(async {
            let mut tasks = Vec::new();

            if let Ok(sys_conn) = Connection::system().await {
                let tx_sys = tx.clone();
                tasks.push(ex.spawn(async move {
                    watch_system_connection(
                        sys_conn,
                        tx_sys,
                        pid,
                        xdg_session_id.as_deref(),
                        uid,
                        SLEEP_INHIBITOR_RELEASE_DELAY,
                    )
                    .await;
                }));
            }

            if let Ok(sess_conn) = Connection::session().await {
                let tx_sess = tx.clone();
                tasks.push(ex.spawn(async move {
                    watch_session_connection(sess_conn, tx_sess).await;
                }));
            }

            for task in tasks {
                task.await;
            }
        })
        .await;

        // Si D-Bus no está disponible (contenedor mínimo, entorno sin bus) o ambos buses se
        // cerraron mientras la app sigue viva, mantenemos el canal abierto en silencio; el
        // autobloqueo con `CLOCK_BOOTTIME` sigue protegiendo el baúl.
        if !tx.is_closed() {
            std::mem::forget(tx);
        }
    }

    async fn acquire_sleep_inhibitor(conn: &Connection) -> Option<OwnedFd> {
        let reply = conn
            .call_method(
                Some(LOGIN1_BUS),
                LOGIN1_PATH,
                Some(LOGIN1_MANAGER),
                "Inhibit",
                &(
                    "sleep",
                    "notes",
                    "Bloquear el baúl antes de suspender",
                    "delay",
                ),
            )
            .await
            .ok()?;
        reply.body().deserialize::<OwnedFd>().ok()
    }

    async fn resolve_session_path(
        conn: &Connection,
        pid: u32,
        xdg_session_id: Option<&str>,
        uid: u32,
    ) -> Option<OwnedObjectPath> {
        // 1. Por PID (sesiones clásicas dentro de `session-*.scope`).
        if let Ok(reply) = conn
            .call_method(
                Some(LOGIN1_BUS),
                LOGIN1_PATH,
                Some(LOGIN1_MANAGER),
                "GetSessionByPID",
                &(pid,),
            )
            .await
            && let Ok(path) = reply.body().deserialize::<OwnedObjectPath>()
        {
            return Some(path);
        }

        // 2. Por `XDG_SESSION_ID` (frecuente en apps lanzadas bajo `systemd --user`).
        if let Some(id) = xdg_session_id
            && let Ok(reply) = conn
                .call_method(
                    Some(LOGIN1_BUS),
                    LOGIN1_PATH,
                    Some(LOGIN1_MANAGER),
                    "GetSession",
                    &(id,),
                )
                .await
            && let Ok(path) = reply.body().deserialize::<OwnedObjectPath>()
        {
            return Some(path);
        }

        // 3. Sesión automática por audit session ID.
        if let Ok(reply) = conn
            .call_method(
                Some(LOGIN1_BUS),
                LOGIN1_PATH,
                Some(LOGIN1_MANAGER),
                "GetSession",
                &("auto",),
            )
            .await
            && let Ok(path) = reply.body().deserialize::<OwnedObjectPath>()
        {
            return Some(path);
        }

        // 4. Sesión gráfica principal del usuario (`org.freedesktop.login1.User.Display`),
        // que funciona incluso cuando la app corre en `user@UID.service` sin `XDG_SESSION_ID`.
        let user_reply = conn
            .call_method(
                Some(LOGIN1_BUS),
                LOGIN1_PATH,
                Some(LOGIN1_MANAGER),
                "GetUser",
                &(uid,),
            )
            .await
            .ok()?;
        let user_path: OwnedObjectPath = user_reply.body().deserialize().ok()?;
        let prop_reply = conn
            .call_method(
                Some(LOGIN1_BUS),
                &user_path,
                Some(DBUS_PROPERTIES),
                "Get",
                &(LOGIN1_USER, "Display"),
            )
            .await
            .ok()?;
        let display_val: OwnedValue = prop_reply.body().deserialize().ok()?;
        let (session_id, session_path): (String, OwnedObjectPath) = display_val.try_into().ok()?;
        if !session_id.is_empty() && session_path.as_str() != "/" {
            Some(session_path)
        } else {
            None
        }
    }

    /// Comprueba con el bus que el emisor único de `msg` es realmente el dueño actual de
    /// `org.freedesktop.login1` (bloquea señales falsificadas tanto broadcast como unicast).
    async fn is_from_login1(conn: &Connection, msg: &zbus::Message) -> bool {
        let header = msg.header();
        let Some(sender) = header.sender() else {
            return false;
        };
        let Ok(reply) = conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &(LOGIN1_BUS,),
            )
            .await
        else {
            return false;
        };
        reply
            .body()
            .deserialize::<String>()
            .is_ok_and(|owner| owner == sender.as_str())
    }

    pub(super) async fn watch_system_connection(
        conn: Connection,
        tx: async_channel::Sender<Reason>,
        pid: u32,
        xdg_session_id: Option<&str>,
        uid: u32,
        sleep_release_delay: Duration,
    ) {
        let ex = smol::LocalExecutor::new();
        ex.run(async {
            let mut tasks = Vec::new();

            // 1. Suspensión: suscribir antes de adquirir el inhibidor para no perder señales.
            // Fijamos `.sender(LOGIN1_BUS)` para que `dbus-daemon` descarte señales broadcast
            // falsificadas por procesos sin privilegios, y verificamos además el dueño real
            // contra señales unicast dirigidas a nuestro nombre único.
            let sleep_rule = MatchRule::builder()
                .msg_type(MessageType::Signal)
                .sender(LOGIN1_BUS)
                .and_then(|b| b.path(LOGIN1_PATH))
                .and_then(|b| b.interface(LOGIN1_MANAGER))
                .and_then(|b| b.member("PrepareForSleep"))
                .map(|b| b.build());

            if let Ok(rule) = sleep_rule
                && let Ok(mut stream) = MessageStream::for_match_rule(rule, &conn, None).await
            {
                let conn_sleep = conn.clone();
                let tx_sleep = tx.clone();
                let mut inhibitor = acquire_sleep_inhibitor(&conn_sleep).await;
                tasks.push(ex.spawn(async move {
                    while let Some(item) = stream.next().await {
                        if tx_sleep.is_closed() {
                            break;
                        }
                        let Ok(msg) = item else {
                            break;
                        };
                        if !is_from_login1(&conn_sleep, &msg).await {
                            continue;
                        }
                        let Ok(start) = msg.body().deserialize::<bool>() else {
                            continue;
                        };
                        if let Some(reason) = prepare_for_sleep(start) {
                            let handled_before = super::locks_handled();
                            let sent = tx_sleep.try_send(reason).is_ok();
                            if inhibitor.is_some() {
                                // Esperar a que la interfaz confirme el bloqueo (como mucho
                                // `sleep_release_delay`) antes de dejar suspender.
                                let deadline = std::time::Instant::now() + sleep_release_delay;
                                while sent
                                    && super::locks_handled() == handled_before
                                    && std::time::Instant::now() < deadline
                                {
                                    smol::Timer::after(Duration::from_millis(10)).await;
                                }
                                if !sent {
                                    smol::Timer::after(sleep_release_delay).await;
                                }
                                // Soltar el FD avisa a logind de que ya puede suspender.
                                inhibitor.take();
                            }
                        } else if inhibitor.is_none() {
                            // Al despertar, volvemos a pedir el inhibidor para la próxima vez.
                            inhibitor = acquire_sleep_inhibitor(&conn_sleep).await;
                        }
                    }
                    drop(inhibitor);
                }));
            }

            // 2. Sesión de `logind`: señal `Lock` y cambios de `Active` / `LockedHint`.
            if let Some(session_path) = resolve_session_path(&conn, pid, xdg_session_id, uid).await
            {
                let lock_rule = MatchRule::builder()
                    .msg_type(MessageType::Signal)
                    .sender(LOGIN1_BUS)
                    .and_then(|b| b.path(session_path.as_ref()))
                    .and_then(|b| b.interface(LOGIN1_SESSION))
                    .and_then(|b| b.member("Lock"))
                    .map(|b| b.build());

                if let Ok(rule) = lock_rule
                    && let Ok(mut stream) = MessageStream::for_match_rule(rule, &conn, None).await
                {
                    let conn_lock = conn.clone();
                    let tx_lock = tx.clone();
                    tasks.push(ex.spawn(async move {
                        while let Some(item) = stream.next().await {
                            if tx_lock.is_closed() {
                                break;
                            }
                            let Ok(msg) = item else {
                                break;
                            };
                            if !is_from_login1(&conn_lock, &msg).await {
                                continue;
                            }
                            let _ = tx_lock.try_send(Reason::ScreenLocked);
                        }
                    }));
                }

                let props_rule = MatchRule::builder()
                    .msg_type(MessageType::Signal)
                    .sender(LOGIN1_BUS)
                    .and_then(|b| b.path(session_path.as_ref()))
                    .and_then(|b| b.interface(DBUS_PROPERTIES))
                    .and_then(|b| b.member("PropertiesChanged"))
                    .and_then(|b| b.add_arg(LOGIN1_SESSION))
                    .map(|b| b.build());

                if let Ok(rule) = props_rule
                    && let Ok(mut stream) = MessageStream::for_match_rule(rule, &conn, None).await
                {
                    let conn_props = conn.clone();
                    let tx_props = tx.clone();
                    tasks.push(ex.spawn(async move {
                        while let Some(item) = stream.next().await {
                            if tx_props.is_closed() {
                                break;
                            }
                            let Ok(msg) = item else {
                                break;
                            };
                            if !is_from_login1(&conn_props, &msg).await {
                                continue;
                            }
                            let Ok((iface, changed, _invalidated)) = msg.body().deserialize::<(
                                String,
                                HashMap<String, OwnedValue>,
                                Vec<String>,
                            )>(
                            ) else {
                                continue;
                            };
                            if iface != LOGIN1_SESSION {
                                continue;
                            }
                            let active = changed.get("Active").and_then(|v| match &**v {
                                Value::Bool(b) => Some(*b),
                                _ => None,
                            });
                            let locked_hint = changed.get("LockedHint").and_then(|v| match &**v {
                                Value::Bool(b) => Some(*b),
                                _ => None,
                            });
                            if let Some(reason) = session_property_change(active, locked_hint) {
                                let _ = tx_props.try_send(reason);
                            }
                        }
                    }));
                }
            }

            for task in tasks {
                task.await;
            }
        })
        .await;
    }

    pub(super) async fn watch_session_connection(
        conn: Connection,
        tx: async_channel::Sender<Reason>,
    ) {
        let ex = smol::LocalExecutor::new();
        ex.run(async {
            let mut tasks = Vec::new();

            // Sin fijar `path` ni `sender`: cubre tanto `/org/freedesktop/ScreenSaver` como
            // `/ScreenSaver` (KDE Plasma 6) y sobrevive a reinicios de GNOME Shell / KWin.
            for interface in [GNOME_SCREENSAVER, FDO_SCREENSAVER] {
                let rule = MatchRule::builder()
                    .msg_type(MessageType::Signal)
                    .interface(interface)
                    .and_then(|b| b.member("ActiveChanged"))
                    .map(|b| b.build());

                if let Ok(rule) = rule
                    && let Ok(mut stream) = MessageStream::for_match_rule(rule, &conn, None).await
                {
                    let tx_ss = tx.clone();
                    tasks.push(ex.spawn(async move {
                        while let Some(item) = stream.next().await {
                            if tx_ss.is_closed() {
                                break;
                            }
                            let Ok(msg) = item else {
                                break;
                            };
                            let Ok(active) = msg.body().deserialize::<bool>() else {
                                continue;
                            };
                            if let Some(reason) = screen_saver_active(active) {
                                let _ = tx_ss.try_send(reason);
                            }
                        }
                    }));
                }
            }

            for task in tasks {
                task.await;
            }
        })
        .await;
    }
}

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

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_dbus_watchers_receive_login1_and_screensaver_signals() {
        use std::collections::HashMap;
        use std::io::{BufRead, BufReader};
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::process::{Child, Command, Stdio};
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};

        use zbus::zvariant::{ObjectPath, OwnedFd as ZOwnedFd, OwnedObjectPath, Value};

        struct BusGuard(Child);
        impl Drop for BusGuard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        // Arranca un bus privado efímero si `dbus-daemon` está instalado (p. ej. Debian/CI).
        let Ok(mut daemon) = Command::new("dbus-daemon")
            .args(["--session", "--print-address=1", "--nofork"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let stdout = daemon.stdout.take().expect("stdout piped");
        let mut reader = BufReader::new(stdout);
        let mut addr = String::new();
        reader.read_line(&mut addr).expect("leer dirección D-Bus");
        let addr = addr.trim().to_string();
        assert!(!addr.is_empty());
        let _bus_guard = BusGuard(daemon);

        const SESSION_PATH: &str = "/org/freedesktop/login1/session/test1";

        struct MockLogin1 {
            /// Extremo de lectura de cada inhibidor entregado; leer EOF prueba que el cliente
            /// soltó el FD de escritura al suspender.
            inhibit_readers: Arc<Mutex<Vec<OwnedFd>>>,
            session_queried: Arc<AtomicBool>,
        }

        #[zbus::interface(name = "org.freedesktop.login1.Manager")]
        impl MockLogin1 {
            fn inhibit(
                &self,
                what: &str,
                who: &str,
                why: &str,
                mode: &str,
            ) -> zbus::fdo::Result<ZOwnedFd> {
                assert_eq!(what, "sleep");
                assert_eq!(who, "notes");
                assert!(!why.is_empty());
                assert_eq!(mode, "delay");
                let mut fds = [0 as libc::c_int; 2];
                // SAFETY: `fds` es un array de 2 enteros válidos.
                assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
                // SAFETY: ambos extremos son descriptores nuevos y válidos.
                let read_end = unsafe { OwnedFd::from_raw_fd(fds[0]) };
                let write_end = unsafe { OwnedFd::from_raw_fd(fds[1]) };
                self.inhibit_readers.lock().unwrap().push(read_end);
                Ok(ZOwnedFd::from(write_end))
            }

            #[zbus(name = "GetSessionByPID")]
            fn get_session_by_pid(&self, _pid: u32) -> zbus::fdo::Result<OwnedObjectPath> {
                self.session_queried.store(true, Ordering::SeqCst);
                Ok(ObjectPath::try_from(SESSION_PATH).unwrap().into())
            }
        }

        fn is_pipe_closed(fd: &OwnedFd) -> bool {
            let mut pfd = libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `pfd` apunta a una estructura válida.
            let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
            rc > 0 && (pfd.revents & libc::POLLHUP) != 0
        }

        smol::block_on(async {
            let inhibit_readers = Arc::new(Mutex::new(Vec::new()));
            let session_queried = Arc::new(AtomicBool::new(false));
            let server = zbus::connection::Builder::address(addr.as_str())
                .unwrap()
                .name("org.freedesktop.login1")
                .unwrap()
                .serve_at(
                    "/org/freedesktop/login1",
                    MockLogin1 {
                        inhibit_readers: inhibit_readers.clone(),
                        session_queried: session_queried.clone(),
                    },
                )
                .unwrap()
                .build()
                .await
                .unwrap();

            let sys_client = zbus::connection::Builder::address(addr.as_str())
                .unwrap()
                .build()
                .await
                .unwrap();
            let sys_client_name = sys_client
                .unique_name()
                .expect("nombre único en el bus")
                .to_string();
            let sess_client = zbus::connection::Builder::address(addr.as_str())
                .unwrap()
                .build()
                .await
                .unwrap();
            let attacker = zbus::connection::Builder::address(addr.as_str())
                .unwrap()
                .build()
                .await
                .unwrap();

            let (tx, rx) = async_channel::unbounded();
            let ex = smol::LocalExecutor::new();

            ex.run(async {
                let tx1 = tx.clone();
                let t_sys = ex.spawn(async move {
                    platform::watch_system_connection(
                        sys_client,
                        tx1,
                        std::process::id(),
                        None,
                        1000,
                        Duration::from_millis(40),
                    )
                    .await;
                });
                let tx2 = tx.clone();
                let t_sess = ex.spawn(async move {
                    platform::watch_session_connection(sess_client, tx2).await;
                });

                // Esperar a que los observadores se suscriban, adquieran el inhibidor y resuelvan la sesión.
                for _ in 0..40 {
                    if !inhibit_readers.lock().unwrap().is_empty()
                        && session_queried.load(Ordering::SeqCst)
                    {
                        break;
                    }
                    smol::Timer::after(Duration::from_millis(15)).await;
                }
                // Pequeño margen para que `AddMatch` termine de registrarse en el daemon.
                smol::Timer::after(Duration::from_millis(50)).await;
                assert_eq!(
                    inhibit_readers.lock().unwrap().len(),
                    1,
                    "debe adquirir el inhibidor de sueño al arrancar"
                );
                assert!(!is_pipe_closed(&inhibit_readers.lock().unwrap()[0]));

                // 0. Ataque de suplantación: un cliente que NO es dueño de `org.freedesktop.login1`
                // intenta falsificar PrepareForSleep(true) (broadcast y unicast), Session.Lock y
                // PropertiesChanged(Active=false). Deben ignorarse y el inhibidor seguir abierto.
                attacker
                    .emit_signal(
                        None::<&str>,
                        "/org/freedesktop/login1",
                        "org.freedesktop.login1.Manager",
                        "PrepareForSleep",
                        &(true,),
                    )
                    .await
                    .unwrap();
                attacker
                    .emit_signal(
                        Some(sys_client_name.as_str()),
                        "/org/freedesktop/login1",
                        "org.freedesktop.login1.Manager",
                        "PrepareForSleep",
                        &(true,),
                    )
                    .await
                    .unwrap();
                attacker
                    .emit_signal(
                        None::<&str>,
                        SESSION_PATH,
                        "org.freedesktop.login1.Session",
                        "Lock",
                        &(),
                    )
                    .await
                    .unwrap();
                let mut spoofed_props: HashMap<&str, Value<'_>> = HashMap::new();
                spoofed_props.insert("Active", Value::Bool(false));
                attacker
                    .emit_signal(
                        None::<&str>,
                        SESSION_PATH,
                        "org.freedesktop.DBus.Properties",
                        "PropertiesChanged",
                        &(
                            "org.freedesktop.login1.Session",
                            spoofed_props,
                            Vec::<&str>::new(),
                        ),
                    )
                    .await
                    .unwrap();
                smol::Timer::after(Duration::from_millis(120)).await;
                assert!(
                    rx.try_recv().is_err(),
                    "las señales falsificadas de otro cliente deben ignorarse"
                );
                assert!(
                    !is_pipe_closed(&inhibit_readers.lock().unwrap()[0]),
                    "una señal falsificada no puede hacer soltar el inhibidor de sueño"
                );

                // 1. PrepareForSleep(true) -> Reason::Sleep + suelta inhibidor tras la demora.
                server
                    .emit_signal(
                        None::<&str>,
                        "/org/freedesktop/login1",
                        "org.freedesktop.login1.Manager",
                        "PrepareForSleep",
                        &(true,),
                    )
                    .await
                    .unwrap();
                assert_eq!(rx.recv().await.unwrap(), Reason::Sleep);

                for _ in 0..30 {
                    if is_pipe_closed(&inhibit_readers.lock().unwrap()[0]) {
                        break;
                    }
                    smol::Timer::after(Duration::from_millis(15)).await;
                }
                assert!(
                    is_pipe_closed(&inhibit_readers.lock().unwrap()[0]),
                    "debe soltar el FD del inhibidor tras dar margen al bloqueo"
                );

                // 2. PrepareForSleep(false) -> readquiere inhibidor sin bloquear.
                server
                    .emit_signal(
                        None::<&str>,
                        "/org/freedesktop/login1",
                        "org.freedesktop.login1.Manager",
                        "PrepareForSleep",
                        &(false,),
                    )
                    .await
                    .unwrap();
                for _ in 0..30 {
                    if inhibit_readers.lock().unwrap().len() >= 2 {
                        break;
                    }
                    smol::Timer::after(Duration::from_millis(15)).await;
                }
                assert_eq!(
                    inhibit_readers.lock().unwrap().len(),
                    2,
                    "debe volver a adquirir el inhibidor al despertar"
                );
                assert!(rx.try_recv().is_err());

                // 3. Session.Lock -> Reason::ScreenLocked.
                server
                    .emit_signal(
                        None::<&str>,
                        SESSION_PATH,
                        "org.freedesktop.login1.Session",
                        "Lock",
                        &(),
                    )
                    .await
                    .unwrap();
                assert_eq!(rx.recv().await.unwrap(), Reason::ScreenLocked);

                // 4. Session PropertiesChanged(Active=false) -> Reason::SessionSwitched.
                let mut changed: HashMap<&str, Value<'_>> = HashMap::new();
                changed.insert("Active", Value::Bool(false));
                server
                    .emit_signal(
                        None::<&str>,
                        SESSION_PATH,
                        "org.freedesktop.DBus.Properties",
                        "PropertiesChanged",
                        &(
                            "org.freedesktop.login1.Session",
                            changed,
                            Vec::<&str>::new(),
                        ),
                    )
                    .await
                    .unwrap();
                assert_eq!(rx.recv().await.unwrap(), Reason::SessionSwitched);

                // 5. org.gnome.ScreenSaver.ActiveChanged(true) -> Reason::ScreenLocked.
                server
                    .emit_signal(
                        None::<&str>,
                        "/org/gnome/ScreenSaver",
                        "org.gnome.ScreenSaver",
                        "ActiveChanged",
                        &(true,),
                    )
                    .await
                    .unwrap();
                assert_eq!(rx.recv().await.unwrap(), Reason::ScreenLocked);

                // 6. org.freedesktop.ScreenSaver.ActiveChanged(true) en /ScreenSaver (KDE).
                server
                    .emit_signal(
                        None::<&str>,
                        "/ScreenSaver",
                        "org.freedesktop.ScreenSaver",
                        "ActiveChanged",
                        &(true,),
                    )
                    .await
                    .unwrap();
                assert_eq!(rx.recv().await.unwrap(), Reason::ScreenLocked);

                drop(rx);
                drop(tx);
                t_sys.cancel().await;
                t_sess.cancel().await;
            })
            .await;
        });
    }
}

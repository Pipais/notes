//! Portapapeles protegido en Linux (`CLIPBOARD` en Wayland y X11 con `x-kde-passwordManagerHint=secret`).

mod wayland;
mod x11;

use std::env;
use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use notes_core::Zeroizing;

/// Tiempo máximo esperando confirmación de copia (incluye adquirir foco en `wl_data_device`).
const COPY_TIMEOUT: Duration = Duration::from_millis(600);
/// Tiempo máximo esperando confirmación de borrado (al cerrar o bloquear, nunca cuelga).
const CLEAR_TIMEOUT: Duration = Duration::from_millis(250);
/// Tiempo máximo para entregar una copia grande por pipe o X11 INCR.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    Wayland,
    X11,
}

/// Marca única de cada copia realizada desde la app y el backend que la sirve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    id: u64,
    backend: Backend,
}

enum Command {
    Copy {
        mark: u64,
        text: Zeroizing<Vec<u8>>,
        reply: mpsc::SyncSender<bool>,
    },
    Clear {
        mark: u64,
        reply: mpsc::SyncSender<()>,
    },
}

/// Conexión con el hilo que sirve el portapapeles. Al soltarla, el hilo lo nota, borra
/// lo que tenga copiado y termina: así una copia que llegó tarde (después de
/// `COPY_TIMEOUT`) no se queda en el portapapeles sin que nada la borre.
struct WorkerHandle {
    tx: Option<mpsc::Sender<Command>>,
    wake_fd: OwnedFd,
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        // Primero cerrar el canal y luego despertar al hilo, para que vea el cierre.
        drop(self.tx.take());
        wake_eventfd(&self.wake_fd);
    }
}

impl WorkerHandle {
    fn new(tx: mpsc::Sender<Command>, wake_fd: OwnedFd) -> Self {
        Self {
            tx: Some(tx),
            wake_fd,
        }
    }

    fn sender(&self) -> Result<&mpsc::Sender<Command>, ()> {
        self.tx.as_ref().ok_or(())
    }

    fn send_copy(&self, mark: u64, text: Zeroizing<Vec<u8>>) -> Result<bool, ()> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.sender()?
            .send(Command::Copy {
                mark,
                text,
                reply: reply_tx,
            })
            .map_err(|_| ())?;
        wake_eventfd(&self.wake_fd);
        reply_rx.recv_timeout(COPY_TIMEOUT).map_err(|_| ())
    }

    fn send_clear(&self, mark: u64) -> Result<(), ()> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.sender()?
            .send(Command::Clear {
                mark,
                reply: reply_tx,
            })
            .map_err(|_| ())?;
        wake_eventfd(&self.wake_fd);
        let _ = reply_rx.recv_timeout(CLEAR_TIMEOUT);
        Ok(())
    }
}

struct Workers {
    wayland: Option<WorkerHandle>,
    x11: Option<WorkerHandle>,
}

static NEXT_MARK: AtomicU64 = AtomicU64::new(1);
static WORKERS: OnceLock<Mutex<Workers>> = OnceLock::new();

fn workers() -> &'static Mutex<Workers> {
    WORKERS.get_or_init(|| {
        Mutex::new(Workers {
            wayland: None,
            x11: None,
        })
    })
}

fn has_env(name: &str) -> bool {
    env::var_os(name).is_some_and(|v| !v.is_empty())
}

fn create_eventfd() -> io::Result<OwnedFd> {
    // SAFETY: `eventfd` con flags estándar devuelve un descriptor nuevo o -1.
    let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fd` es un descriptor válido recién creado y de propiedad exclusiva.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn wake_eventfd(fd: &OwnedFd) {
    let one: u64 = 1;
    // SAFETY: escribe 8 bytes en el eventfd no bloqueante; si falla (p. ej. saturado) ya despertará.
    unsafe {
        let _ = libc::write(
            fd.as_raw_fd(),
            (&raw const one).cast::<libc::c_void>(),
            std::mem::size_of::<u64>(),
        );
    }
}

fn drain_eventfd(fd: &OwnedFd) {
    let mut buf: u64 = 0;
    // SAFETY: lee 8 bytes del eventfd no bloqueante para limpiar la señal pendiente.
    unsafe {
        let _ = libc::read(
            fd.as_raw_fd(),
            (&raw mut buf).cast::<libc::c_void>(),
            std::mem::size_of::<u64>(),
        );
    }
}

fn dup_fd(fd: &OwnedFd) -> io::Result<OwnedFd> {
    // SAFETY: `F_DUPFD_CLOEXEC` duplica un descriptor válido marcando `FD_CLOEXEC`.
    let dup = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if dup < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `dup` es un descriptor nuevo y exclusivo.
    Ok(unsafe { OwnedFd::from_raw_fd(dup) })
}

fn try_copy_on(backend: Backend, mark: u64, text: &str) -> bool {
    let mut payload = Zeroizing::new(Vec::with_capacity(text.len()));
    payload.extend_from_slice(text.as_bytes());

    let mut guard = workers().lock().unwrap_or_else(|e| e.into_inner());
    let slot = match backend {
        Backend::Wayland => &mut guard.wayland,
        Backend::X11 => &mut guard.x11,
    };

    if slot.is_none() {
        *slot = match backend {
            Backend::Wayland => wayland::spawn_worker(),
            Backend::X11 => x11::spawn_worker(),
        };
    }

    let Some(handle) = slot.as_ref() else {
        return false;
    };

    match handle.send_copy(mark, payload) {
        Ok(ok) => ok,
        Err(()) => {
            // El hilo murió o no respondió a tiempo. Soltar la conexión hace que, si
            // aún sigue vivo, borre lo que llegue a copiar y termine (ver
            // `WorkerHandle`); la siguiente copia crea uno nuevo.
            *slot = None;
            false
        }
    }
}

pub fn write(text: &str) -> Option<Mark> {
    let id = NEXT_MARK.fetch_add(1, Ordering::Relaxed);

    // En una sesión Wayland, solo el portapapeles de Wayland. Si falla, no copiar: el
    // de X11 (por XWayland) lo puede leer cualquier programa X11 en cualquier momento,
    // sin foco, que es justo lo que Wayland evita.
    if has_env("WAYLAND_DISPLAY") {
        return try_copy_on(Backend::Wayland, id, text).then_some(Mark {
            id,
            backend: Backend::Wayland,
        });
    }

    if has_env("DISPLAY") && try_copy_on(Backend::X11, id, text) {
        return Some(Mark {
            id,
            backend: Backend::X11,
        });
    }

    None
}

pub fn clear_if_unchanged(mark: Mark) {
    let mut guard = workers().lock().unwrap_or_else(|e| e.into_inner());
    let slot = match mark.backend {
        Backend::Wayland => &mut guard.wayland,
        Backend::X11 => &mut guard.x11,
    };
    if let Some(handle) = slot.as_ref()
        && handle.send_clear(mark.id).is_err()
    {
        *slot = None;
    }
}

/// Escribe en un pipe de transferencia de Wayland sin bloquear indefinidamente el hilo
/// de eventos del portapapeles. Si cabe en el buffer del kernel, termina en la misma
/// llamada; si es grande, un hilo breve completa la escritura y pone el buffer a cero.
fn write_pipe_nonblocking(fd: OwnedFd, bytes: Zeroizing<Vec<u8>>) {
    // SAFETY: consultar y actualizar flags de archivo sobre un descriptor propio válido.
    unsafe {
        let flags = libc::fcntl(fd.as_raw_fd(), libc::F_GETFL);
        if flags >= 0 {
            let _ = libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }

    let mut file = File::from(fd);
    let mut written = 0usize;
    while written < bytes.len() {
        match file.write(&bytes[written..]) {
            Ok(0) => return,
            Ok(n) => written += n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == ErrorKind::WouldBlock => break,
            Err(_) => return,
        }
    }
    if written >= bytes.len() {
        return;
    }

    let _ = thread::Builder::new()
        .name("notes-cb-pipe".into())
        .spawn(move || {
            let deadline = Instant::now() + TRANSFER_TIMEOUT;
            while written < bytes.len() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break;
                }
                let mut pfd = libc::pollfd {
                    fd: file.as_raw_fd(),
                    events: libc::POLLOUT,
                    revents: 0,
                };
                let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
                // SAFETY: `pfd` apunta a una estructura `pollfd` válida.
                let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
                if rc < 0 {
                    if io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }
                if rc == 0 || (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0
                {
                    break;
                }
                match file.write(&bytes[written..]) {
                    Ok(0) => break,
                    Ok(n) => written += n,
                    Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                    Err(err) if err.kind() == ErrorKind::WouldBlock => continue,
                    Err(_) => break,
                }
            }
            // `bytes` es `Zeroizing<Vec<u8>>`: se borra de memoria al salir de ámbito.
        });
}

#[cfg(test)]
mod tests {
    /// Prueba real de extremo a extremo contra un servidor Wayland (p. ej. Sway) o X11
    /// (p. ej. Xvfb) si existe en el entorno; en entornos sin sesión gráfica se omite.
    #[test]
    fn linux_live_clipboard_end_to_end() {
        use std::env;
        use std::io::Write;
        use std::process::{Child, Command, Stdio};
        use std::time::Duration;

        use super::super::selection_core::PASSWORD_MANAGER_HINT_MIME;
        use super::super::{clear_if_unchanged, copy};

        struct ChildGuard(Child);
        impl Drop for ChildGuard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let has_wayland = env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let has_x11 = env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());

        if has_wayland {
            if Command::new("wl-paste").arg("--version").output().is_err()
                || Command::new("wl-copy").arg("--version").output().is_err()
            {
                return;
            }

            // 1. Copia texto UTF-8 y verifica tipos MIME, hint `secret` y que PRIMARY sigue vacío.
            let copied = copy("secreto-wayland-ñ").expect("debe copiar en Wayland");
            let types = Command::new("wl-paste")
                .arg("--list-types")
                .output()
                .expect("wl-paste --list-types");
            assert!(types.status.success());
            let types_str = String::from_utf8_lossy(&types.stdout);
            assert!(
                types_str.lines().any(|l| l == "text/plain;charset=utf-8"),
                "falta text/plain;charset=utf-8 en: {types_str}"
            );
            assert!(
                types_str.lines().any(|l| l == PASSWORD_MANAGER_HINT_MIME),
                "falta x-kde-passwordManagerHint en: {types_str}"
            );

            let hint = Command::new("wl-paste")
                .args(["--no-newline", "--type", PASSWORD_MANAGER_HINT_MIME])
                .output()
                .expect("wl-paste hint");
            assert!(hint.status.success());
            assert_eq!(hint.stdout, b"secret");

            let text = Command::new("wl-paste")
                .arg("--no-newline")
                .output()
                .expect("wl-paste texto");
            assert!(text.status.success());
            assert_eq!(text.stdout, "secreto-wayland-ñ".as_bytes());

            let primary = Command::new("wl-paste")
                .args(["--primary", "--no-newline"])
                .output()
                .expect("wl-paste primary");
            assert!(
                !primary.status.success() || primary.stdout.is_empty(),
                "no debe escribir en PRIMARY: {:?}",
                String::from_utf8_lossy(&primary.stdout)
            );

            // 2. Borrado cuando nadie ha cambiado el portapapeles.
            clear_if_unchanged(copied);
            let after_clear = Command::new("wl-paste")
                .arg("--no-newline")
                .output()
                .expect("wl-paste tras borrar");
            assert!(
                !after_clear.status.success() || after_clear.stdout.is_empty(),
                "debe quedar vacío tras clear_if_unchanged"
            );

            // 3. Si otro programa copia después, clear_if_unchanged NO debe borrar su texto.
            let copied2 = copy("segundo-secreto").expect("segunda copia Wayland");
            let ext_child = Command::new("wl-copy")
                .args(["--foreground", "copiado-externo"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("wl-copy externo");
            let _guard = ChildGuard(ext_child);
            for _ in 0..30 {
                let out = Command::new("wl-paste")
                    .arg("--no-newline")
                    .output()
                    .unwrap();
                if out.status.success() && out.stdout == b"copiado-externo" {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            clear_if_unchanged(copied2);
            let still_ext = Command::new("wl-paste")
                .arg("--no-newline")
                .output()
                .expect("wl-paste externo");
            assert!(still_ext.status.success());
            assert_eq!(still_ext.stdout, b"copiado-externo");
            drop(_guard);

            // 4. Dos copias seguidas sin borrar entre medias: borrar la primera deja intacta la segunda.
            let copy_a = copy("copia-a-wl").expect("copia A Wayland");
            let copy_b = copy("copia-b-wl").expect("copia B Wayland");
            clear_if_unchanged(copy_a);
            let still_b = Command::new("wl-paste")
                .arg("--no-newline")
                .output()
                .expect("wl-paste copia B");
            assert!(still_b.status.success());
            assert_eq!(still_b.stdout, b"copia-b-wl");
            clear_if_unchanged(copy_b);
            let cleared_b = Command::new("wl-paste")
                .arg("--no-newline")
                .output()
                .expect("wl-paste tras borrar B");
            assert!(!cleared_b.status.success() || cleared_b.stdout.is_empty());

            // 5. Texto grande (> 64 KiB, supera el buffer de pipe del kernel).
            let big = "Línea secreta con ñ y €.\n".repeat(6_000);
            let copied_big = copy(&big).expect("copia grande Wayland");
            let big_out = Command::new("wl-paste")
                .arg("--no-newline")
                .output()
                .expect("wl-paste grande");
            assert!(big_out.status.success());
            assert_eq!(big_out.stdout, big.as_bytes());
            clear_if_unchanged(copied_big);
        } else if has_x11 {
            if Command::new("xclip").arg("-version").output().is_err() {
                return;
            }

            // 1. Copia texto UTF-8 y verifica TARGETS, hint `secret` y que PRIMARY sigue vacío.
            let copied = copy("secreto-x11-ñ").expect("debe copiar en X11");
            let targets = Command::new("xclip")
                .args(["-o", "-selection", "clipboard", "-t", "TARGETS"])
                .output()
                .expect("xclip TARGETS");
            assert!(targets.status.success());
            let targets_str = String::from_utf8_lossy(&targets.stdout);
            assert!(
                targets_str.lines().any(|l| l == "UTF8_STRING"),
                "falta UTF8_STRING en: {targets_str}"
            );
            assert!(
                targets_str.lines().any(|l| l == PASSWORD_MANAGER_HINT_MIME),
                "falta x-kde-passwordManagerHint en: {targets_str}"
            );

            let hint = Command::new("xclip")
                .args([
                    "-o",
                    "-selection",
                    "clipboard",
                    "-t",
                    PASSWORD_MANAGER_HINT_MIME,
                ])
                .output()
                .expect("xclip hint");
            assert!(hint.status.success());
            assert_eq!(hint.stdout, b"secret");

            let text = Command::new("xclip")
                .args(["-o", "-selection", "clipboard", "-t", "UTF8_STRING"])
                .output()
                .expect("xclip texto");
            assert!(text.status.success());
            assert_eq!(text.stdout, "secreto-x11-ñ".as_bytes());

            let primary = Command::new("xclip")
                .args(["-o", "-selection", "primary"])
                .output()
                .expect("xclip primary");
            assert!(
                !primary.status.success() || primary.stdout.is_empty(),
                "no debe escribir en PRIMARY"
            );

            // 2. Borrado cuando nadie ha cambiado el portapapeles.
            clear_if_unchanged(copied);
            let after_clear = Command::new("xclip")
                .args(["-o", "-selection", "clipboard"])
                .output()
                .expect("xclip tras borrar");
            assert!(
                !after_clear.status.success() || after_clear.stdout.is_empty(),
                "debe quedar vacío tras clear_if_unchanged"
            );

            // 3. Si otro cliente X11 toma CLIPBOARD, clear_if_unchanged NO lo sobrescribe.
            let copied2 = copy("segundo-x11").expect("segunda copia X11");
            let mut ext = Command::new("xclip")
                .args(["-i", "-selection", "clipboard", "-quiet"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("xclip externo");
            ext.stdin.take().unwrap().write_all(b"externo-x11").unwrap();
            let _guard = ChildGuard(ext);
            for _ in 0..30 {
                let out = Command::new("xclip")
                    .args(["-o", "-selection", "clipboard"])
                    .output()
                    .unwrap();
                if out.status.success() && out.stdout == b"externo-x11" {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            clear_if_unchanged(copied2);
            let still_ext = Command::new("xclip")
                .args(["-o", "-selection", "clipboard"])
                .output()
                .expect("xclip externo");
            assert!(still_ext.status.success());
            assert_eq!(still_ext.stdout, b"externo-x11");
            drop(_guard);

            // 4. Dos copias seguidas sin borrar entre medias: borrar la primera deja intacta la segunda.
            let copy_a = copy("copia-a-x11").expect("copia A X11");
            let copy_b = copy("copia-b-x11").expect("copia B X11");
            clear_if_unchanged(copy_a);
            let still_b = Command::new("xclip")
                .args(["-o", "-selection", "clipboard", "-t", "UTF8_STRING"])
                .output()
                .expect("xclip copia B");
            assert!(still_b.status.success());
            assert_eq!(still_b.stdout, b"copia-b-x11");
            clear_if_unchanged(copy_b);
            let cleared_b = Command::new("xclip")
                .args(["-o", "-selection", "clipboard"])
                .output()
                .expect("xclip tras borrar B");
            assert!(!cleared_b.status.success() || cleared_b.stdout.is_empty());

            // 5. Texto grande (> 300 KiB, ejercita transferencia incremental ICCCM INCR).
            let big = "Bloque X11 con acentos áéíóú y €.\n".repeat(12_000);
            let copied_big = copy(&big).expect("copia grande X11");
            let big_out = Command::new("xclip")
                .args(["-o", "-selection", "clipboard", "-t", "UTF8_STRING"])
                .output()
                .expect("xclip grande");
            assert!(big_out.status.success());
            assert_eq!(big_out.stdout, big.as_bytes());
            clear_if_unchanged(copied_big);
        }
    }
}

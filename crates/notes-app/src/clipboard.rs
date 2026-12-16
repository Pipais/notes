//! Copiar desde las notas sin dejar el texto a la vista en el portapapeles.
//!
//! El portapapeles es común a todo el sistema: cualquier programa puede leerlo sin ningún
//! permiso (en X11 en cualquier momento; en Wayland mientras tenga el foco, o mediante
//! extensiones/gestores). Lo que copias de una nota quedaría ahí indefinidamente, se
//! guardaría en los gestores de historial del portapapeles y, en macOS con el portapapeles
//! universal, viajaría a tus otros dispositivos de Apple. Por eso la app copia ella misma
//! (en vez de dejárselo a los campos de texto) y:
//!
//! - En macOS:
//!   - Marca lo copiado como solo de este Mac (`NSPasteboardContentsCurrentHostOnly`): no
//!     pasa al iPhone ni al iPad.
//!   - Lo marca como confidencial y temporal (`org.nspasteboard.ConcealedType` y
//!     `TransientType`, el convenio de nspasteboard.org): los gestores de historial que lo
//!     respetan (Raycast, Alfred, Maccy, Paste…) no lo guardan.
//! - En Linux (Wayland y X11):
//!   - Escribe solo en `CLIPBOARD` (nunca en `PRIMARY`).
//!   - Ofrece el tipo MIME `x-kde-passwordManagerHint` con valor `secret` junto a
//!     `text/plain;charset=utf-8`, `UTF8_STRING` y `text/plain`, para que KDE Klipper y los
//!     gestores compatibles no guarden el texto en su historial.
//!   - Mantiene el texto únicamente en memoria (`Zeroizing<Vec<u8>>`), sin archivos
//!     temporales en disco ni procesos externos (`wl-copy`/`xclip`), y lo borra de memoria
//!     en cuanto expira, se reemplaza o se cierra la app (sin cederlo a `CLIPBOARD_MANAGER`).
//!   - En Wayland usa `ext_data_control_manager_v1` (KDE Plasma 6 / wlroots moderno), si no
//!     existe `zwlr_data_control_manager_v1`, y si el compositor no expone protocolos de
//!     control (GNOME/Mutter, Weston) usa `wl_data_device` con una superficie auxiliar 1×1
//!     transparente en RAM (`memfd_create`) que se destruye al instante; en sesiones X11 (o
//!     como último recurso si hay `DISPLAY`) usa `x11rb`.
//! - En ambos sistemas: lo borra al cabo de un minuto, al bloquear y al cerrar la app, pero
//!   solo si el portapapeles sigue teniendo lo que se copió desde aquí (si has copiado otra
//!   cosa, no se toca).
//!
//! No cubre: un programa que lea el portapapeles mientras tiene tu texto, en ese minuto, ni
//! un gestor de historial que ignore la marca de confidencialidad.

use std::time::Duration;

/// Tiempo que lo copiado sigue en el portapapeles.
pub const CLEAR_AFTER: Duration = Duration::from_secs(60);

/// Marca de lo copiado desde la app, para borrarlo solo si sigue ahí.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Copied(platform::Mark);

/// Copia `text` al portapapeles con las protecciones de arriba.
pub fn copy(text: &str) -> Option<Copied> {
    platform::write(text).map(Copied)
}

/// Borra el portapapeles si sigue teniendo lo que se copió desde la app.
pub fn clear_if_unchanged(copied: Copied) {
    platform::clear_if_unchanged(copied.0);
}

/// Resultado de leer una imagen del portapapeles de macOS en memoria.
#[cfg(target_os = "macos")]
pub enum ReadImage {
    Found {
        format: gpui_kit::ImageFormat,
        bytes: notes_core::Zeroizing<Vec<u8>>,
    },
    TooLarge(usize),
    None,
}

/// En macOS, respaldo para leer una imagen del portapapeles directamente en memoria
/// (`Zeroizing`) cuando el proveedor publicó además un `public.utf8-plain-text` vacío que
/// hace que `gpui` omita la comprobación de imágenes. Si supera el tamaño máximo devuelve
/// [`ReadImage::TooLarge`] sin copiar los bytes.
#[cfg(target_os = "macos")]
pub fn read_image() -> ReadImage {
    platform::read_image()
}

/// Lógica común de estado y MIME del portapapeles de Linux (compilada también en tests
/// para verificarla en todas las plataformas).
#[cfg(any(target_os = "linux", test))]
mod selection_core {
    use notes_core::Zeroizing;

    /// Tipos MIME de texto UTF-8 ofrecidos a otras aplicaciones.
    pub const TEXT_MIME_TYPES: [&str; 3] =
        ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

    /// Convenio de KDE Klipper (y gestores compatibles) para no guardar secretos en el historial.
    pub const PASSWORD_MANAGER_HINT_MIME: &str = "x-kde-passwordManagerHint";

    /// Carga estándar de `x-kde-passwordManagerHint`.
    pub const PASSWORD_MANAGER_HINT_VALUE: &[u8] = b"secret";

    /// Todos los tipos MIME anunciados en Wayland (`CLIPBOARD`).
    pub const OFFERED_MIME_TYPES: [&str; 4] = [
        "text/plain;charset=utf-8",
        "UTF8_STRING",
        "text/plain",
        PASSWORD_MANAGER_HINT_MIME,
    ];

    /// Datos que se devuelven al responder a una petición de pegado.
    #[derive(Debug, PartialEq, Eq)]
    pub enum MimePayload<'a> {
        Text(&'a [u8]),
        Hint(&'static [u8]),
    }

    /// Entrada activa en el portapapeles junto a su manejador de plataforma.
    struct ActiveSlot<H> {
        mark: u64,
        text: Zeroizing<Vec<u8>>,
        handle: H,
    }

    /// Estado de propiedad de la selección `CLIPBOARD`.
    ///
    /// Garantiza que:
    /// - Solo se sirven datos del elemento activo actual.
    /// - Un `Cancelled` rezagado de una copia anterior nunca borra una copia más nueva.
    /// - `clear_if_matches` solo limpia si la marca sigue siendo la activa.
    /// - Al descartarse o reemplazarse un elemento, su buffer se pone a cero con `Zeroizing`.
    pub struct SelectionState<H> {
        active: Option<ActiveSlot<H>>,
    }

    impl<H> Default for SelectionState<H> {
        fn default() -> Self {
            Self { active: None }
        }
    }

    impl<H> SelectionState<H> {
        pub fn new() -> Self {
            Self::default()
        }

        /// Reemplaza el elemento activo; devuelve el manejador anterior si había uno.
        pub fn replace(&mut self, mark: u64, text: Zeroizing<Vec<u8>>, handle: H) -> Option<H> {
            let prev = self.active.replace(ActiveSlot { mark, text, handle });
            prev.map(|slot| slot.handle)
        }

        /// Marca activa actual, si seguimos siendo dueños de `CLIPBOARD`.
        pub fn active_mark(&self) -> Option<u64> {
            self.active.as_ref().map(|slot| slot.mark)
        }

        /// Manejador activo actual, si existe.
        #[cfg(target_os = "linux")]
        pub fn active_handle(&self) -> Option<&H> {
            self.active.as_ref().map(|slot| &slot.handle)
        }

        /// Resuelve qué bytes entregar para un tipo MIME concreto.
        ///
        /// Si `expected_mark` es `Some(m)`, exige además que la fuente que pide los datos
        /// siga siendo la activa (evita filtrar datos de una fuente ya cancelada).
        pub fn payload_for(
            &self,
            expected_mark: Option<u64>,
            mime_type: &str,
        ) -> Option<MimePayload<'_>> {
            let slot = self.active.as_ref()?;
            if let Some(mark) = expected_mark
                && slot.mark != mark
            {
                return None;
            }
            if mime_type == PASSWORD_MANAGER_HINT_MIME {
                return Some(MimePayload::Hint(PASSWORD_MANAGER_HINT_VALUE));
            }
            if TEXT_MIME_TYPES.contains(&mime_type) {
                return Some(MimePayload::Text(slot.text.as_slice()));
            }
            None
        }

        /// Procesa la cancelación de una fuente concreta (Wayland `cancelled`).
        ///
        /// Si la fuente cancelada es antigua (porque ya hicimos otra copia después), no
        /// toca el elemento activo actual.
        pub fn on_source_cancelled(&mut self, source_mark: u64) -> Option<H> {
            if self.active.as_ref().is_some_and(|s| s.mark == source_mark) {
                self.active.take().map(|s| s.handle)
            } else {
                None
            }
        }

        /// Limpia y pone a cero el elemento activo solo si coincide con `target_mark`.
        pub fn clear_if_matches(&mut self, target_mark: u64) -> Option<H> {
            if self.active.as_ref().is_some_and(|s| s.mark == target_mark) {
                self.active.take().map(|s| s.handle)
            } else {
                None
            }
        }

        /// Limpia y pone a cero el elemento activo sin comprobar marca (p. ej.
        /// `SelectionClear` en X11 o cierre del hilo).
        pub fn clear_any(&mut self) -> Option<H> {
            self.active.take().map(|s| s.handle)
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;

    use gpui_kit::ImageFormat;
    use notes_core::{MAX_ATTACHMENT_BYTES, Zeroizing};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    /// Formatos de imagen admitidos por el visor, en orden de preferencia (PNG antes que TIFF).
    const IMAGE_TYPES: [(&str, ImageFormat); 6] = [
        ("public.png", ImageFormat::Png),
        ("public.jpeg", ImageFormat::Jpeg),
        ("org.webmproject.webp", ImageFormat::Webp),
        ("com.compuserve.gif", ImageFormat::Gif),
        ("com.microsoft.bmp", ImageFormat::Bmp),
        ("public.tiff", ImageFormat::Tiff),
    ];

    /// El `changeCount` del portapapeles justo después de escribir en él. Si cambia, es que
    /// otro (o el usuario) ha copiado algo después.
    pub type Mark = isize;

    /// `NSPasteboardContentsCurrentHostOnly`.
    const CURRENT_HOST_ONLY: usize = 1;
    /// `NSUTF8StringEncoding`.
    const UTF8: usize = 4;

    /// Un `NSString` nuevo (+1); hay que liberarlo con `release`.
    ///
    /// SAFETY: llamar en el hilo principal.
    unsafe fn ns_string(s: &str) -> *mut AnyObject {
        unsafe {
            let alloc: *mut AnyObject = msg_send![class!(NSString), alloc];
            msg_send![
                alloc,
                initWithBytes: s.as_ptr().cast::<c_void>(),
                length: s.len(),
                encoding: UTF8
            ]
        }
    }

    /// SAFETY: `obj` debe ser un objeto propio (+1) o nulo.
    unsafe fn release(obj: *mut AnyObject) {
        if !obj.is_null() {
            unsafe {
                let _: () = msg_send![obj, release];
            }
        }
    }

    fn pasteboard() -> *mut AnyObject {
        // SAFETY: devuelve el portapapeles general compartido (+0), que siempre existe.
        unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
    }

    pub fn write(text: &str) -> Option<Mark> {
        let pb = pasteboard();
        if pb.is_null() {
            return None;
        }
        // SAFETY: estamos en el hilo principal (la llamada viene de una acción de la
        // interfaz); cada `NSString` creado aquí se libera al final.
        unsafe {
            let _: isize = msg_send![pb, prepareForNewContentsWithOptions: CURRENT_HOST_ONLY];
            let value = ns_string(text);
            let empty = ns_string("");
            let mut ok = !value.is_null() && !empty.is_null();
            for (data, ty) in [
                (value, "public.utf8-plain-text"),
                (empty, "org.nspasteboard.ConcealedType"),
                (empty, "org.nspasteboard.TransientType"),
            ] {
                if !ok {
                    break;
                }
                let ty = ns_string(ty);
                let done: bool = msg_send![pb, setString: data, forType: ty];
                release(ty);
                ok = done;
            }
            release(value);
            release(empty);
            if !ok {
                let _: isize = msg_send![pb, clearContents];
                return None;
            }
            Some(msg_send![pb, changeCount])
        }
    }

    pub fn clear_if_unchanged(mark: Mark) {
        let pb = pasteboard();
        if pb.is_null() {
            return;
        }
        // SAFETY: mensajes simples al portapapeles general, en el hilo principal.
        unsafe {
            let now: isize = msg_send![pb, changeCount];
            if now == mark {
                let _: isize = msg_send![pb, clearContents];
            }
        }
    }

    use super::ReadImage;

    pub fn read_image() -> ReadImage {
        let pb = pasteboard();
        if pb.is_null() {
            return ReadImage::None;
        }
        // SAFETY: `pb` es el portapapeles general y la lectura se hace en el hilo principal.
        unsafe { read_image_from(pb, MAX_ATTACHMENT_BYTES) }
    }

    /// SAFETY: `pb` debe ser un `NSPasteboard` válido y no nulo.
    unsafe fn read_image_from(pb: *mut AnyObject, max_bytes: usize) -> ReadImage {
        autoreleasepool(|_| unsafe {
            let types: *mut AnyObject = msg_send![pb, types];
            if types.is_null() {
                return ReadImage::None;
            }
            for (uti, format) in IMAGE_TYPES {
                let ty = ns_string(uti);
                if ty.is_null() {
                    continue;
                }
                let present: bool = msg_send![types, containsObject: ty];
                if !present {
                    release(ty);
                    continue;
                }
                let data: *mut AnyObject = msg_send![pb, dataForType: ty];
                release(ty);
                if data.is_null() {
                    continue;
                }
                let len: usize = msg_send![data, length];
                if len == 0 {
                    continue;
                }
                if len > max_bytes {
                    return ReadImage::TooLarge(len);
                }
                // Reserva exacta para evitar realocaciones que dejen copias sin borrar.
                let mut buf = Zeroizing::new(vec![0u8; len]);
                let _: () =
                    msg_send![data, getBytes: buf.as_mut_ptr().cast::<c_void>(), length: len];
                return ReadImage::Found { format, bytes: buf };
            }
            ReadImage::None
        })
    }

    #[cfg(test)]
    mod mac_tests {
        use super::*;

        #[test]
        fn reads_image_from_private_pasteboard_and_enforces_limit() {
            autoreleasepool(|_| unsafe {
                let name = ns_string(&format!(
                    "io.github.pipais.notes.clipboard-test.{}",
                    std::process::id()
                ));
                let pb: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: name];
                assert!(!pb.is_null());

                let _: isize = msg_send![pb, clearContents];
                assert!(matches!(read_image_from(pb, 64), ReadImage::None));

                let payload: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
                let ns_data: *mut AnyObject = msg_send![
                    class!(NSData),
                    dataWithBytes: payload.as_ptr().cast::<c_void>(),
                    length: payload.len()
                ];
                let png_ty = ns_string("public.png");
                let text_ty = ns_string("public.utf8-plain-text");
                let empty = ns_string("");
                let ok_img: bool = msg_send![pb, setData: ns_data, forType: png_ty];
                let ok_txt: bool = msg_send![pb, setString: empty, forType: text_ty];
                assert!(ok_img && ok_txt);

                // Aunque haya texto vacío, devuelve la imagen PNG intacta.
                match read_image_from(pb, 64) {
                    ReadImage::Found { format, bytes } => {
                        assert_eq!(format, ImageFormat::Png);
                        assert_eq!(&*bytes, payload);
                    }
                    _ => panic!("se esperaba PNG presente"),
                }

                // Si supera `max_bytes`, devuelve `TooLarge(len)` sin copiarla.
                assert!(matches!(
                    read_image_from(pb, 4),
                    ReadImage::TooLarge(n) if n == payload.len()
                ));

                release(png_ty);
                release(text_ty);
                release(empty);
                let _: () = msg_send![pb, releaseGlobally];
                release(name);
            });
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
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
                    if rc == 0
                        || (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0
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

    mod wayland {
        use std::io::ErrorKind;
        use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
        use std::sync::mpsc;
        use std::thread;
        use std::time::{Duration, Instant};

        use notes_core::Zeroizing;
        use wayland_client::globals::{GlobalListContents, registry_queue_init};
        use wayland_client::protocol::{
            wl_buffer, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
            wl_data_source, wl_keyboard, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
        };
        use wayland_client::{
            Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
            event_created_child,
        };
        use wayland_protocols::ext::data_control::v1::client::{
            ext_data_control_device_v1, ext_data_control_manager_v1, ext_data_control_offer_v1,
            ext_data_control_source_v1,
        };
        use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
        use wayland_protocols_wlr::data_control::v1::client::{
            zwlr_data_control_device_v1, zwlr_data_control_manager_v1, zwlr_data_control_offer_v1,
            zwlr_data_control_source_v1,
        };

        use super::super::selection_core::{MimePayload, OFFERED_MIME_TYPES, SelectionState};
        use super::{
            COPY_TIMEOUT, Command, WorkerHandle, create_eventfd, drain_eventfd, dup_fd,
            write_pipe_nonblocking,
        };

        /// Espera máxima para recibir `wl_keyboard.enter` en el modo auxiliar `wl_data_device`.
        const FOCUS_SERIAL_TIMEOUT: Duration = Duration::from_millis(450);

        enum ActiveSource {
            Ext(ext_data_control_source_v1::ExtDataControlSourceV1),
            Wlr(zwlr_data_control_source_v1::ZwlrDataControlSourceV1),
            Core(wl_data_source::WlDataSource),
        }

        impl ActiveSource {
            fn destroy(self) {
                match self {
                    Self::Ext(s) => s.destroy(),
                    Self::Wlr(s) => s.destroy(),
                    Self::Core(s) => s.destroy(),
                }
            }
        }

        enum Mode {
            Ext {
                manager: ext_data_control_manager_v1::ExtDataControlManagerV1,
                device: ext_data_control_device_v1::ExtDataControlDeviceV1,
            },
            Wlr {
                manager: zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
                device: zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
            },
            Core {
                data_device_manager: wl_data_device_manager::WlDataDeviceManager,
                data_device: wl_data_device::WlDataDevice,
                compositor: wl_compositor::WlCompositor,
                shm: wl_shm::WlShm,
                xdg_wm_base: xdg_wm_base::XdgWmBase,
            },
        }

        struct PendingSurface {
            surface: wl_surface::WlSurface,
            xdg_surface: xdg_surface::XdgSurface,
            toplevel: xdg_toplevel::XdgToplevel,
            buffer: wl_buffer::WlBuffer,
            pool: wl_shm_pool::WlShmPool,
            configured: bool,
            focus_serial: Option<u32>,
        }

        impl PendingSurface {
            fn destroy(self) {
                self.toplevel.destroy();
                self.xdg_surface.destroy();
                self.surface.destroy();
                self.buffer.destroy();
                self.pool.destroy();
            }
        }

        struct State {
            mode: Option<Mode>,
            selection: SelectionState<ActiveSource>,
            keyboard: Option<wl_keyboard::WlKeyboard>,
            pending_surface: Option<PendingSurface>,
            finished: bool,
        }

        impl State {
            fn serve_send(&self, source_mark: u64, mime_type: &str, fd: OwnedFd) {
                let Some(payload) = self.selection.payload_for(Some(source_mark), mime_type) else {
                    // `fd` se cierra al salir sin escribir nada.
                    return;
                };
                let bytes = match payload {
                    MimePayload::Hint(hint) => {
                        let mut v = Zeroizing::new(Vec::with_capacity(hint.len()));
                        v.extend_from_slice(hint);
                        v
                    }
                    MimePayload::Text(text) => {
                        let mut v = Zeroizing::new(Vec::with_capacity(text.len()));
                        v.extend_from_slice(text);
                        v
                    }
                };
                write_pipe_nonblocking(fd, bytes);
            }
        }

        impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
            fn event(
                _: &mut Self,
                _: &wl_registry::WlRegistry,
                _: wl_registry::Event,
                _: &GlobalListContents,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<wl_seat::WlSeat, ()> for State {
            fn event(
                state: &mut Self,
                seat: &wl_seat::WlSeat,
                event: wl_seat::Event,
                _: &(),
                _: &Connection,
                qh: &QueueHandle<Self>,
            ) {
                if let wl_seat::Event::Capabilities {
                    capabilities: WEnum::Value(caps),
                } = event
                {
                    if caps.contains(wl_seat::Capability::Keyboard) {
                        if state.keyboard.is_none() {
                            state.keyboard = Some(seat.get_keyboard(qh, ()));
                        }
                    } else if let Some(kb) = state.keyboard.take() {
                        kb.release();
                    }
                }
            }
        }

        impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
            fn event(
                state: &mut Self,
                _: &wl_keyboard::WlKeyboard,
                event: wl_keyboard::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let wl_keyboard::Event::Enter {
                    serial, surface, ..
                } = event
                    && let Some(pending) = state.pending_surface.as_mut()
                    && pending.surface.id() == surface.id()
                {
                    pending.focus_serial = Some(serial);
                }
            }
        }

        impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
            fn event(
                _: &mut Self,
                wm_base: &xdg_wm_base::XdgWmBase,
                event: xdg_wm_base::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let xdg_wm_base::Event::Ping { serial } = event {
                    wm_base.pong(serial);
                }
            }
        }

        impl Dispatch<xdg_surface::XdgSurface, ()> for State {
            fn event(
                state: &mut Self,
                xdg_surface: &xdg_surface::XdgSurface,
                event: xdg_surface::Event,
                _: &(),
                conn: &Connection,
                _: &QueueHandle<Self>,
            ) {
                if let xdg_surface::Event::Configure { serial } = event {
                    xdg_surface.ack_configure(serial);
                    if let Some(pending) = state.pending_surface.as_mut()
                        && pending.xdg_surface.id() == xdg_surface.id()
                        && !pending.configured
                    {
                        pending.configured = true;
                        pending.surface.attach(Some(&pending.buffer), 0, 0);
                        pending.surface.commit();
                        let _ = conn.flush();
                    }
                }
            }
        }

        impl Dispatch<ext_data_control_device_v1::ExtDataControlDeviceV1, ()> for State {
            fn event(
                state: &mut Self,
                _: &ext_data_control_device_v1::ExtDataControlDeviceV1,
                event: ext_data_control_device_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    ext_data_control_device_v1::Event::Selection { id: Some(offer) }
                    | ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                        // Nunca leemos el portapapeles externo: destruimos la oferta para no
                        // acumular objetos Wayland.
                        offer.destroy();
                    }
                    ext_data_control_device_v1::Event::Finished => {
                        state.finished = true;
                    }
                    _ => {}
                }
            }

            event_created_child!(State, ext_data_control_device_v1::ExtDataControlDeviceV1, [
                ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ext_data_control_offer_v1::ExtDataControlOfferV1, ()),
            ]);
        }

        impl Dispatch<ext_data_control_source_v1::ExtDataControlSourceV1, u64> for State {
            fn event(
                state: &mut Self,
                source: &ext_data_control_source_v1::ExtDataControlSourceV1,
                event: ext_data_control_source_v1::Event,
                &source_mark: &u64,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                        state.serve_send(source_mark, &mime_type, fd);
                    }
                    ext_data_control_source_v1::Event::Cancelled => {
                        if let Some(active) = state.selection.on_source_cancelled(source_mark) {
                            active.destroy();
                        } else {
                            source.destroy();
                        }
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<zwlr_data_control_device_v1::ZwlrDataControlDeviceV1, ()> for State {
            fn event(
                state: &mut Self,
                _: &zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
                event: zwlr_data_control_device_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    zwlr_data_control_device_v1::Event::Selection { id: Some(offer) }
                    | zwlr_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                        offer.destroy();
                    }
                    zwlr_data_control_device_v1::Event::Finished => {
                        state.finished = true;
                    }
                    _ => {}
                }
            }

            event_created_child!(State, zwlr_data_control_device_v1::ZwlrDataControlDeviceV1, [
                zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (zwlr_data_control_offer_v1::ZwlrDataControlOfferV1, ()),
            ]);
        }

        impl Dispatch<zwlr_data_control_source_v1::ZwlrDataControlSourceV1, u64> for State {
            fn event(
                state: &mut Self,
                source: &zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
                event: zwlr_data_control_source_v1::Event,
                &source_mark: &u64,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    zwlr_data_control_source_v1::Event::Send { mime_type, fd } => {
                        state.serve_send(source_mark, &mime_type, fd);
                    }
                    zwlr_data_control_source_v1::Event::Cancelled => {
                        if let Some(active) = state.selection.on_source_cancelled(source_mark) {
                            active.destroy();
                        } else {
                            source.destroy();
                        }
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
            fn event(
                _: &mut Self,
                _: &wl_data_device::WlDataDevice,
                event: wl_data_device::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    wl_data_device::Event::Selection { id: Some(offer) }
                    | wl_data_device::Event::Enter {
                        id: Some(offer), ..
                    } => {
                        offer.destroy();
                    }
                    _ => {}
                }
            }

            event_created_child!(State, wl_data_device::WlDataDevice, [
                wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
            ]);
        }

        impl Dispatch<wl_data_source::WlDataSource, u64> for State {
            fn event(
                state: &mut Self,
                source: &wl_data_source::WlDataSource,
                event: wl_data_source::Event,
                &source_mark: &u64,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                match event {
                    wl_data_source::Event::Send { mime_type, fd } => {
                        state.serve_send(source_mark, &mime_type, fd);
                    }
                    wl_data_source::Event::Cancelled => {
                        if let Some(active) = state.selection.on_source_cancelled(source_mark) {
                            active.destroy();
                        } else {
                            source.destroy();
                        }
                    }
                    _ => {}
                }
            }
        }

        delegate_noop!(State: ignore wl_compositor::WlCompositor);
        delegate_noop!(State: ignore wl_surface::WlSurface);
        delegate_noop!(State: ignore wl_shm::WlShm);
        delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
        delegate_noop!(State: ignore wl_buffer::WlBuffer);
        delegate_noop!(State: ignore wl_data_device_manager::WlDataDeviceManager);
        delegate_noop!(State: ignore wl_data_offer::WlDataOffer);
        delegate_noop!(State: ignore xdg_toplevel::XdgToplevel);
        delegate_noop!(State: ignore ext_data_control_manager_v1::ExtDataControlManagerV1);
        delegate_noop!(State: ignore ext_data_control_offer_v1::ExtDataControlOfferV1);
        delegate_noop!(State: ignore zwlr_data_control_manager_v1::ZwlrDataControlManagerV1);
        delegate_noop!(State: ignore zwlr_data_control_offer_v1::ZwlrDataControlOfferV1);

        /// Crea un descriptor anónimo en RAM de 4 bytes (un píxel ARGB8888 transparente)
        /// sin tocar el disco.
        fn create_transparent_pixel_memfd() -> Option<OwnedFd> {
            let name = c"notes-clipboard-pixel";
            // SAFETY: `SYS_memfd_create` crea un archivo anónimo en memoria con `MFD_CLOEXEC`.
            let fd = unsafe {
                libc::syscall(
                    libc::SYS_memfd_create,
                    name.as_ptr(),
                    libc::MFD_CLOEXEC as libc::c_uint,
                )
            };
            if fd < 0 {
                return None;
            }
            // SAFETY: `fd` es un descriptor válido recién creado y exclusivo.
            let owned = unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) };
            // SAFETY: fija el tamaño del memfd a 4 bytes (inicializados a cero = transparente).
            if unsafe { libc::ftruncate(owned.as_raw_fd(), 4) } < 0 {
                return None;
            }
            Some(owned)
        }

        fn init_connection() -> Option<(Connection, EventQueue<State>, State)> {
            let conn = Connection::connect_to_env().ok()?;
            let (globals, mut event_queue) = registry_queue_init::<State>(&conn).ok()?;
            let qh = event_queue.handle();

            let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=9, ()).ok()?;
            let mut state = State {
                mode: None,
                selection: SelectionState::new(),
                keyboard: None,
                pending_surface: None,
                finished: false,
            };

            if let Ok(manager) = globals
                .bind::<ext_data_control_manager_v1::ExtDataControlManagerV1, _, _>(&qh, 1..=1, ())
            {
                let device = manager.get_data_device(&seat, &qh, ());
                state.mode = Some(Mode::Ext { manager, device });
            } else if let Ok(manager) = globals
                .bind::<zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, _, _>(
                &qh,
                1..=2,
                (),
            ) {
                let device = manager.get_data_device(&seat, &qh, ());
                state.mode = Some(Mode::Wlr { manager, device });
            } else {
                let data_device_manager: wl_data_device_manager::WlDataDeviceManager =
                    globals.bind(&qh, 1..=3, ()).ok()?;
                let compositor: wl_compositor::WlCompositor = globals.bind(&qh, 1..=6, ()).ok()?;
                let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).ok()?;
                let xdg_wm_base: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).ok()?;
                let data_device = data_device_manager.get_data_device(&seat, &qh, ());
                state.mode = Some(Mode::Core {
                    data_device_manager,
                    data_device,
                    compositor,
                    shm,
                    xdg_wm_base,
                });
            }

            // Roundtrip inicial para recibir `wl_seat.capabilities` (y crear `wl_keyboard`)
            // y las ofertas iniciales del dispositivo de datos.
            event_queue.roundtrip(&mut state).ok()?;
            Some((conn, event_queue, state))
        }

        fn handle_copy(
            mark: u64,
            text: Zeroizing<Vec<u8>>,
            conn: &Connection,
            event_queue: &mut EventQueue<State>,
            state: &mut State,
        ) -> bool {
            let qh = event_queue.handle();
            match state.mode.as_ref() {
                Some(Mode::Ext { manager, device }) => {
                    let source = manager.create_data_source(&qh, mark);
                    for mime in OFFERED_MIME_TYPES {
                        source.offer(mime.to_string());
                    }
                    // Nunca llamamos a `set_primary_selection`: solo `CLIPBOARD`.
                    device.set_selection(Some(&source));
                    let old = state
                        .selection
                        .replace(mark, text, ActiveSource::Ext(source));
                    if let Some(old) = old {
                        old.destroy();
                    }
                    event_queue.roundtrip(state).is_ok()
                }
                Some(Mode::Wlr { manager, device }) => {
                    let source = manager.create_data_source(&qh, mark);
                    for mime in OFFERED_MIME_TYPES {
                        source.offer(mime.to_string());
                    }
                    device.set_selection(Some(&source));
                    let old = state
                        .selection
                        .replace(mark, text, ActiveSource::Wlr(source));
                    if let Some(old) = old {
                        old.destroy();
                    }
                    event_queue.roundtrip(state).is_ok()
                }
                Some(Mode::Core { .. }) => {
                    copy_via_core_data_device(mark, text, conn, event_queue, state)
                }
                None => false,
            }
        }

        /// Copia en compositores sin protocolo de control (GNOME/Mutter, Weston) usando
        /// `wl_data_device.set_selection` con una superficie auxiliar 1×1 transparente en RAM
        /// para obtener un `serial` válido de `wl_keyboard.enter`.
        fn copy_via_core_data_device(
            mark: u64,
            text: Zeroizing<Vec<u8>>,
            conn: &Connection,
            event_queue: &mut EventQueue<State>,
            state: &mut State,
        ) -> bool {
            if state.keyboard.is_none() {
                return false;
            }
            let Some(memfd) = create_transparent_pixel_memfd() else {
                return false;
            };
            let qh = event_queue.handle();

            let (data_device_manager, data_device, surface, xdg_surface, toplevel, buffer, pool) = {
                let Some(Mode::Core {
                    data_device_manager,
                    data_device,
                    compositor,
                    shm,
                    xdg_wm_base,
                }) = state.mode.as_ref()
                else {
                    return false;
                };
                let pool = shm.create_pool(memfd.as_fd(), 4, &qh, ());
                let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, &qh, ());
                let surface = compositor.create_surface(&qh, ());
                let xdg_surface = xdg_wm_base.get_xdg_surface(&surface, &qh, ());
                let toplevel = xdg_surface.get_toplevel(&qh, ());
                toplevel.set_app_id("io.github.pipais.notes".to_string());
                toplevel.set_title("notes".to_string());
                surface.commit();
                (
                    data_device_manager.clone(),
                    data_device.clone(),
                    surface,
                    xdg_surface,
                    toplevel,
                    buffer,
                    pool,
                )
            };

            state.pending_surface = Some(PendingSurface {
                surface,
                xdg_surface,
                toplevel,
                buffer,
                pool,
                configured: false,
                focus_serial: None,
            });
            if conn.flush().is_err() {
                if let Some(pending) = state.pending_surface.take() {
                    pending.destroy();
                }
                return false;
            }

            let deadline = Instant::now() + FOCUS_SERIAL_TIMEOUT;
            let mut serial = None;
            while Instant::now() < deadline {
                if event_queue.dispatch_pending(state).is_err() {
                    break;
                }
                if let Some(s) = state.pending_surface.as_ref().and_then(|p| p.focus_serial) {
                    serial = Some(s);
                    break;
                }
                if conn.flush().is_err() {
                    break;
                }
                if let Some(guard) = event_queue.prepare_read() {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        drop(guard);
                        break;
                    }
                    let mut pfd = libc::pollfd {
                        fd: guard.connection_fd().as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
                    // SAFETY: `pfd` apunta a una estructura `pollfd` válida.
                    let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
                    if rc > 0 && (pfd.revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP)) != 0
                    {
                        if let Err(err) = guard.read()
                            && !matches!(
                                err,
                                wayland_client::backend::WaylandError::Io(ref io_err)
                                    if io_err.kind() == ErrorKind::WouldBlock
                            )
                        {
                            break;
                        }
                    } else {
                        drop(guard);
                    }
                }
            }

            let pending = state.pending_surface.take();

            let Some(serial) = serial else {
                if let Some(pending) = pending {
                    pending.destroy();
                    let _ = conn.flush();
                }
                return false;
            };

            let source = data_device_manager.create_data_source(&qh, mark);
            for mime in OFFERED_MIME_TYPES {
                source.offer(mime.to_string());
            }
            data_device.set_selection(Some(&source), serial);
            let old = state
                .selection
                .replace(mark, text, ActiveSource::Core(source));

            // Destruimos la superficie auxiliar en cuanto el compositor recibe `set_selection`,
            // devolviendo el foco al instante. `wl_data_source` sigue vivo sirviendo `send`.
            if let Some(pending) = pending {
                pending.destroy();
            }
            if let Some(old) = old {
                old.destroy();
            }
            event_queue.roundtrip(state).is_ok()
        }

        fn handle_clear(mark: u64, event_queue: &mut EventQueue<State>, state: &mut State) {
            // Procesamos primero cualquier `cancelled` ya pendiente en el socket para no
            // tocar nada si otro programa ya sustituyó el portapapeles.
            let _ = event_queue.roundtrip(state);
            if let Some(active) = state.selection.clear_if_matches(mark) {
                // Destruir nuestra fuente activa limpia la selección en el compositor solo si
                // sigue siendo la actual (sin necesitar foco ni arriesgarse a borrar una
                // selección nueva de otro programa).
                active.destroy();
                let _ = event_queue.roundtrip(state);
            }
        }

        pub fn spawn_worker() -> Option<WorkerHandle> {
            let wake_fd = create_eventfd().ok()?;
            let thread_wake = dup_fd(&wake_fd).ok()?;
            let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();
            let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);

            let spawned = thread::Builder::new()
                .name("notes-clipboard-wl".into())
                .spawn(move || {
                    let Some((conn, mut event_queue, mut state)) = init_connection() else {
                        let _ = ready_tx.send(false);
                        return;
                    };
                    let _ = ready_tx.send(true);

                    'serve: loop {
                        loop {
                            let cmd = match cmd_rx.try_recv() {
                                Ok(cmd) => cmd,
                                Err(mpsc::TryRecvError::Empty) => break,
                                // La app soltó la conexión: borrar lo copiado y terminar.
                                Err(mpsc::TryRecvError::Disconnected) => break 'serve,
                            };
                            match cmd {
                                Command::Copy { mark, text, reply } => {
                                    let ok = handle_copy(
                                        mark,
                                        text,
                                        &conn,
                                        &mut event_queue,
                                        &mut state,
                                    );
                                    let _ = reply.send(ok);
                                }
                                Command::Clear { mark, reply } => {
                                    handle_clear(mark, &mut event_queue, &mut state);
                                    let _ = reply.send(());
                                }
                            }
                        }

                        if state.finished || event_queue.dispatch_pending(&mut state).is_err() {
                            break;
                        }
                        if conn.flush().is_err() {
                            break;
                        }

                        if let Some(guard) = event_queue.prepare_read() {
                            let mut fds = [
                                libc::pollfd {
                                    fd: guard.connection_fd().as_raw_fd(),
                                    events: libc::POLLIN,
                                    revents: 0,
                                },
                                libc::pollfd {
                                    fd: thread_wake.as_raw_fd(),
                                    events: libc::POLLIN,
                                    revents: 0,
                                },
                            ];
                            // SAFETY: `fds` es un array válido de 2 `pollfd`.
                            let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
                            if rc < 0 {
                                drop(guard);
                                if std::io::Error::last_os_error().kind() == ErrorKind::Interrupted
                                {
                                    continue;
                                }
                                break;
                            }
                            if (fds[0].revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP))
                                != 0
                            {
                                if let Err(err) = guard.read()
                                    && !matches!(
                                        err,
                                        wayland_client::backend::WaylandError::Io(ref io_err)
                                            if io_err.kind() == ErrorKind::WouldBlock
                                    )
                                {
                                    break;
                                }
                            } else {
                                drop(guard);
                            }
                            if (fds[1].revents & libc::POLLIN) != 0 {
                                drain_eventfd(&thread_wake);
                            }
                        }
                    }

                    if let Some(active) = state.selection.clear_any() {
                        active.destroy();
                        let _ = conn.flush();
                    }
                });

            if spawned.is_err() {
                return None;
            }
            match ready_rx.recv_timeout(COPY_TIMEOUT) {
                Ok(true) => Some(WorkerHandle::new(cmd_tx, wake_fd)),
                _ => None,
            }
        }
    }

    mod x11 {
        use std::collections::HashMap;
        use std::io::ErrorKind;
        use std::os::fd::AsRawFd;
        use std::sync::mpsc;
        use std::thread;
        use std::time::{Duration, Instant};

        use notes_core::Zeroizing;
        use x11rb::CURRENT_TIME;
        use x11rb::connection::{Connection, RequestConnection};
        use x11rb::protocol::Event;
        use x11rb::protocol::xproto::{
            Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt, CreateWindowAux, EventMask,
            PropMode, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, Window,
            WindowClass,
        };
        use x11rb::rust_connection::RustConnection;
        use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

        use super::super::selection_core::{
            MimePayload, PASSWORD_MANAGER_HINT_MIME, SelectionState,
        };
        use super::{
            Command, TRANSFER_TIMEOUT, WorkerHandle, create_eventfd, drain_eventfd, dup_fd,
        };

        const INIT_TIMEOUT: Duration = Duration::from_millis(500);
        const TIMESTAMP_TIMEOUT: Duration = Duration::from_millis(150);

        struct Atoms {
            clipboard: Atom,
            targets: Atom,
            timestamp: Atom,
            utf8_string: Atom,
            text_plain_utf8: Atom,
            text_plain: Atom,
            kde_password_hint: Atom,
            incr: Atom,
            timestamp_prop: Atom,
        }

        struct IncrTransfer {
            property: Atom,
            target: Atom,
            data: Zeroizing<Vec<u8>>,
            offset: usize,
            deadline: Instant,
        }

        struct X11State {
            conn: RustConnection,
            window: Window,
            atoms: Atoms,
            selection: SelectionState<u32>,
            incr: HashMap<(Window, Atom), IncrTransfer>,
        }

        fn intern(conn: &RustConnection, name: &[u8]) -> Option<Atom> {
            Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom)
        }

        fn init_x11() -> Option<X11State> {
            let (conn, screen_num) = RustConnection::connect(None).ok()?;
            let screen = conn.setup().roots.get(screen_num)?;
            let window = conn.generate_id().ok()?;
            let aux = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
            conn.create_window(
                0,
                window,
                screen.root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                0,
                &aux,
            )
            .ok()?;

            let atoms = Atoms {
                clipboard: intern(&conn, b"CLIPBOARD")?,
                targets: intern(&conn, b"TARGETS")?,
                timestamp: intern(&conn, b"TIMESTAMP")?,
                utf8_string: intern(&conn, b"UTF8_STRING")?,
                text_plain_utf8: intern(&conn, b"text/plain;charset=utf-8")?,
                text_plain: intern(&conn, b"text/plain")?,
                kde_password_hint: intern(&conn, PASSWORD_MANAGER_HINT_MIME.as_bytes())?,
                incr: intern(&conn, b"INCR")?,
                timestamp_prop: intern(&conn, b"_NOTES_TIMESTAMP")?,
            };
            conn.flush().ok()?;

            Some(X11State {
                conn,
                window,
                atoms,
                selection: SelectionState::new(),
                incr: HashMap::new(),
            })
        }

        impl X11State {
            fn max_chunk_size(&self) -> usize {
                // Dejamos margen holgado respecto al límite de petición X11.
                self.conn
                    .maximum_request_bytes()
                    .saturating_sub(1024)
                    .clamp(4096, 262_144)
            }

            /// Obtiene una marca de tiempo real del servidor X11 (ICCCM §2.1) mediante una
            /// escritura vacía en una propiedad de nuestra ventana auxiliar.
            fn acquire_server_timestamp(&mut self) -> u32 {
                if self
                    .conn
                    .change_property8(
                        PropMode::APPEND,
                        self.window,
                        self.atoms.timestamp_prop,
                        AtomEnum::STRING,
                        &[],
                    )
                    .is_err()
                    || self.conn.flush().is_err()
                {
                    return CURRENT_TIME;
                }

                let deadline = Instant::now() + TIMESTAMP_TIMEOUT;
                let mut deferred = Vec::new();
                let mut result = CURRENT_TIME;

                while Instant::now() < deadline {
                    match self.conn.poll_for_event() {
                        Ok(Some(Event::PropertyNotify(ev)))
                            if ev.window == self.window && ev.atom == self.atoms.timestamp_prop =>
                        {
                            result = ev.time;
                            break;
                        }
                        Ok(Some(other)) => deferred.push(other),
                        Ok(None) => {
                            let remaining = deadline.saturating_duration_since(Instant::now());
                            if remaining.is_zero() {
                                break;
                            }
                            let mut pfd = libc::pollfd {
                                fd: self.conn.stream().as_raw_fd(),
                                events: libc::POLLIN,
                                revents: 0,
                            };
                            let timeout_ms = remaining.as_millis().min(i32::MAX as u128) as i32;
                            // SAFETY: `pfd` es una estructura `pollfd` válida.
                            let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
                            if rc <= 0 {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }

                for ev in deferred {
                    self.handle_event(ev);
                }
                result
            }

            fn handle_copy(&mut self, mark: u64, text: Zeroizing<Vec<u8>>) -> bool {
                let ts = self.acquire_server_timestamp();
                // Nunca reclamamos `PRIMARY`, solo `CLIPBOARD`.
                if self
                    .conn
                    .set_selection_owner(self.window, self.atoms.clipboard, ts)
                    .is_err()
                {
                    return false;
                }
                let Ok(cookie) = self.conn.get_selection_owner(self.atoms.clipboard) else {
                    return false;
                };
                let Ok(reply) = cookie.reply() else {
                    return false;
                };
                if reply.owner != self.window {
                    return false;
                }
                self.incr.clear();
                self.selection.replace(mark, text, ts);
                let _ = self.conn.flush();
                true
            }

            fn handle_clear(&mut self, mark: u64) {
                self.drain_events();
                let Some(&ts) = self.selection.active_handle() else {
                    return;
                };
                if self.selection.active_mark() != Some(mark) {
                    return;
                }
                let still_owner = self
                    .conn
                    .get_selection_owner(self.atoms.clipboard)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .is_some_and(|r| r.owner == self.window);

                self.selection.clear_if_matches(mark);
                self.incr.clear();
                if still_owner {
                    // Pasar `ts` garantiza por ICCCM que el servidor X ignora el borrado si
                    // otro cliente tomó posesión en un instante posterior.
                    let _ = self
                        .conn
                        .set_selection_owner(x11rb::NONE, self.atoms.clipboard, ts);
                    let _ = self.conn.flush();
                    // Roundtrip breve para asegurar que el servidor procesó el borrado antes
                    // de volver (importante al cerrar la ventana).
                    let _ = self
                        .conn
                        .get_selection_owner(self.atoms.clipboard)
                        .map(|c| c.reply());
                }
            }

            fn mime_for_atom(&self, target: Atom) -> Option<&'static str> {
                if target == self.atoms.utf8_string {
                    Some("UTF8_STRING")
                } else if target == self.atoms.text_plain_utf8 {
                    Some("text/plain;charset=utf-8")
                } else if target == self.atoms.text_plain {
                    Some("text/plain")
                } else if target == self.atoms.kde_password_hint {
                    Some(PASSWORD_MANAGER_HINT_MIME)
                } else {
                    None
                }
            }

            fn handle_selection_request(&mut self, req: SelectionRequestEvent) {
                let prop = if req.property == x11rb::NONE {
                    req.target
                } else {
                    req.property
                };
                let mut written_prop = x11rb::NONE;

                if req.selection == self.atoms.clipboard
                    && let Some(&own_ts) = self.selection.active_handle()
                    && (req.time == CURRENT_TIME
                        || own_ts == CURRENT_TIME
                        || (req.time.wrapping_sub(own_ts) as i32) >= 0)
                {
                    if req.target == self.atoms.targets {
                        let targets = [
                            self.atoms.targets,
                            self.atoms.timestamp,
                            self.atoms.utf8_string,
                            self.atoms.text_plain_utf8,
                            self.atoms.text_plain,
                            self.atoms.kde_password_hint,
                        ];
                        if self
                            .conn
                            .change_property32(
                                PropMode::REPLACE,
                                req.requestor,
                                prop,
                                AtomEnum::ATOM,
                                &targets,
                            )
                            .is_ok()
                        {
                            written_prop = prop;
                        }
                    } else if req.target == self.atoms.timestamp {
                        if self
                            .conn
                            .change_property32(
                                PropMode::REPLACE,
                                req.requestor,
                                prop,
                                AtomEnum::INTEGER,
                                &[own_ts],
                            )
                            .is_ok()
                        {
                            written_prop = prop;
                        }
                    } else if let Some(mime) = self.mime_for_atom(req.target)
                        && let Some(payload) = self.selection.payload_for(None, mime)
                    {
                        let bytes: &[u8] = match payload {
                            MimePayload::Hint(h) => h,
                            MimePayload::Text(t) => t,
                        };
                        let max_chunk = self.max_chunk_size();
                        if bytes.len() <= max_chunk {
                            if self
                                .conn
                                .change_property8(
                                    PropMode::REPLACE,
                                    req.requestor,
                                    prop,
                                    req.target,
                                    bytes,
                                )
                                .is_ok()
                            {
                                written_prop = prop;
                            }
                        } else {
                            // Transferencia incremental ICCCM `INCR` para notas grandes.
                            let mask = ChangeWindowAttributesAux::new()
                                .event_mask(EventMask::PROPERTY_CHANGE);
                            let _ = self.conn.change_window_attributes(req.requestor, &mask);
                            let len_u32 = bytes.len().min(u32::MAX as usize) as u32;
                            if self
                                .conn
                                .change_property32(
                                    PropMode::REPLACE,
                                    req.requestor,
                                    prop,
                                    self.atoms.incr,
                                    &[len_u32],
                                )
                                .is_ok()
                            {
                                let mut copy = Zeroizing::new(Vec::with_capacity(bytes.len()));
                                copy.extend_from_slice(bytes);
                                self.incr.insert(
                                    (req.requestor, prop),
                                    IncrTransfer {
                                        property: prop,
                                        target: req.target,
                                        data: copy,
                                        offset: 0,
                                        deadline: Instant::now() + TRANSFER_TIMEOUT,
                                    },
                                );
                                written_prop = prop;
                            }
                        }
                    }
                }

                let notify = SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: req.time,
                    requestor: req.requestor,
                    selection: req.selection,
                    target: req.target,
                    property: written_prop,
                };
                let _ = self
                    .conn
                    .send_event(false, req.requestor, EventMask::NO_EVENT, notify);
                let _ = self.conn.flush();
            }

            fn handle_incr_delete(&mut self, window: Window, atom: Atom) {
                let max_chunk = self.max_chunk_size();
                let mut finished = false;
                if let Some(transfer) = self.incr.get_mut(&(window, atom)) {
                    if transfer.offset >= transfer.data.len() {
                        let _ = self.conn.change_property8(
                            PropMode::REPLACE,
                            window,
                            transfer.property,
                            transfer.target,
                            &[],
                        );
                        finished = true;
                    } else {
                        let end = (transfer.offset + max_chunk).min(transfer.data.len());
                        let ok = self
                            .conn
                            .change_property8(
                                PropMode::REPLACE,
                                window,
                                transfer.property,
                                transfer.target,
                                &transfer.data[transfer.offset..end],
                            )
                            .is_ok();
                        transfer.offset = end;
                        if !ok {
                            finished = true;
                        }
                    }
                    let _ = self.conn.flush();
                }
                if finished {
                    self.incr.remove(&(window, atom));
                }
            }

            fn prune_expired_incr(&mut self) {
                let now = Instant::now();
                self.incr.retain(|_, t| t.deadline > now);
            }

            fn handle_event(&mut self, event: Event) {
                match event {
                    Event::SelectionRequest(req) => self.handle_selection_request(req),
                    Event::SelectionClear(ev) if ev.selection == self.atoms.clipboard => {
                        self.selection.clear_any();
                        self.incr.clear();
                    }
                    Event::PropertyNotify(ev)
                        if ev.state == x11rb::protocol::xproto::Property::DELETE =>
                    {
                        self.handle_incr_delete(ev.window, ev.atom);
                    }
                    _ => {}
                }
            }

            fn drain_events(&mut self) -> bool {
                loop {
                    match self.conn.poll_for_event() {
                        Ok(Some(ev)) => self.handle_event(ev),
                        Ok(None) => return true,
                        Err(_) => return false,
                    }
                }
            }
        }

        pub fn spawn_worker() -> Option<WorkerHandle> {
            let wake_fd = create_eventfd().ok()?;
            let thread_wake = dup_fd(&wake_fd).ok()?;
            let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();
            let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);

            let spawned = thread::Builder::new()
                .name("notes-clipboard-x11".into())
                .spawn(move || {
                    let Some(mut state) = init_x11() else {
                        let _ = ready_tx.send(false);
                        return;
                    };
                    let _ = ready_tx.send(true);

                    'serve: loop {
                        loop {
                            let cmd = match cmd_rx.try_recv() {
                                Ok(cmd) => cmd,
                                Err(mpsc::TryRecvError::Empty) => break,
                                // La app soltó la conexión: borrar lo copiado y terminar.
                                Err(mpsc::TryRecvError::Disconnected) => break 'serve,
                            };
                            match cmd {
                                Command::Copy { mark, text, reply } => {
                                    let ok = state.handle_copy(mark, text);
                                    let _ = reply.send(ok);
                                }
                                Command::Clear { mark, reply } => {
                                    state.handle_clear(mark);
                                    let _ = reply.send(());
                                }
                            }
                        }

                        state.prune_expired_incr();
                        if !state.drain_events() {
                            break;
                        }
                        if state.conn.flush().is_err() {
                            break;
                        }

                        let timeout_ms = if state.incr.is_empty() { -1 } else { 1000 };
                        let mut fds = [
                            libc::pollfd {
                                fd: state.conn.stream().as_raw_fd(),
                                events: libc::POLLIN,
                                revents: 0,
                            },
                            libc::pollfd {
                                fd: thread_wake.as_raw_fd(),
                                events: libc::POLLIN,
                                revents: 0,
                            },
                        ];
                        // SAFETY: `fds` es un array válido de 2 `pollfd`.
                        let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout_ms) };
                        if rc < 0 {
                            if std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                                continue;
                            }
                            break;
                        }
                        if (fds[0].revents & (libc::POLLERR | libc::POLLHUP)) != 0 {
                            break;
                        }
                        if (fds[1].revents & libc::POLLIN) != 0 {
                            drain_eventfd(&thread_wake);
                        }
                    }

                    state.selection.clear_any();
                    state.incr.clear();
                });

            if spawned.is_err() {
                return None;
            }
            match ready_rx.recv_timeout(INIT_TIMEOUT) {
                Ok(true) => Some(WorkerHandle::new(cmd_tx, wake_fd)),
                _ => None,
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod platform {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Mark;

    pub fn write(_text: &str) -> Option<Mark> {
        // Aún sin implementar fuera de macOS y Linux: no se copia nada.
        None
    }

    pub fn clear_if_unchanged(_mark: Mark) {}
}

#[cfg(test)]
mod tests {
    use notes_core::Zeroizing;

    use super::selection_core::{
        MimePayload, OFFERED_MIME_TYPES, PASSWORD_MANAGER_HINT_MIME, PASSWORD_MANAGER_HINT_VALUE,
        SelectionState,
    };

    #[test]
    fn offered_mimes_include_utf8_and_password_manager_hint() {
        assert!(OFFERED_MIME_TYPES.contains(&"text/plain;charset=utf-8"));
        assert!(OFFERED_MIME_TYPES.contains(&"UTF8_STRING"));
        assert!(OFFERED_MIME_TYPES.contains(&"text/plain"));
        assert!(OFFERED_MIME_TYPES.contains(&PASSWORD_MANAGER_HINT_MIME));
    }

    #[test]
    fn payload_serves_secret_hint_and_utf8_text_and_rejects_unknown_mimes() {
        let mut state = SelectionState::new();
        let text = Zeroizing::new("clave-secreta-ñ".as_bytes().to_vec());
        assert!(state.replace(1, text, "h1").is_none());

        assert_eq!(
            state.payload_for(Some(1), PASSWORD_MANAGER_HINT_MIME),
            Some(MimePayload::Hint(PASSWORD_MANAGER_HINT_VALUE))
        );
        assert_eq!(PASSWORD_MANAGER_HINT_VALUE, b"secret");
        assert_eq!(
            state.payload_for(Some(1), "text/plain;charset=utf-8"),
            Some(MimePayload::Text("clave-secreta-ñ".as_bytes()))
        );
        assert_eq!(
            state.payload_for(Some(1), "UTF8_STRING"),
            Some(MimePayload::Text("clave-secreta-ñ".as_bytes()))
        );
        assert_eq!(
            state.payload_for(Some(1), "text/plain"),
            Some(MimePayload::Text("clave-secreta-ñ".as_bytes()))
        );
        assert_eq!(state.payload_for(Some(1), "image/png"), None);
        // Una fuente con marca distinta no recibe nada.
        assert_eq!(state.payload_for(Some(99), "UTF8_STRING"), None);
    }

    #[test]
    fn clear_if_matches_clears_only_unchanged_selection() {
        let mut state = SelectionState::new();
        state.replace(1, Zeroizing::new(b"primero".to_vec()), "h1");

        // Marca antigua o distinta no toca el elemento activo.
        assert_eq!(state.clear_if_matches(999), None);
        assert_eq!(state.active_mark(), Some(1));

        // Marca coincidente limpia y devuelve el manejador.
        assert_eq!(state.clear_if_matches(1), Some("h1"));
        assert_eq!(state.active_mark(), None);
        assert_eq!(state.payload_for(None, "UTF8_STRING"), None);
    }

    #[test]
    fn external_cancel_prevents_clobbering_newer_clipboard() {
        let mut state = SelectionState::new();
        state.replace(1, Zeroizing::new(b"secreto".to_vec()), "h1");

        // Otro programa copió algo nuevo -> el compositor cancela nuestra fuente 1.
        assert_eq!(state.on_source_cancelled(1), Some("h1"));
        assert_eq!(state.active_mark(), None);
        assert_eq!(state.payload_for(Some(1), "UTF8_STRING"), None);

        // Cuando vence el temporizador de 60 s, `clear_if_matches(1)` no debe tocar nada.
        assert_eq!(state.clear_if_matches(1), None);
    }

    #[test]
    fn stale_cancel_from_previous_copy_does_not_wipe_newer_copy() {
        let mut state = SelectionState::new();
        state.replace(1, Zeroizing::new(b"uno".to_vec()), "h1");
        assert_eq!(
            state.replace(2, Zeroizing::new(b"dos".to_vec()), "h2"),
            Some("h1")
        );

        // El compositor entrega tarde `Cancelled` para la fuente 1.
        assert_eq!(state.on_source_cancelled(1), None);
        assert_eq!(state.active_mark(), Some(2));
        assert_eq!(
            state.payload_for(Some(2), "UTF8_STRING"),
            Some(MimePayload::Text(b"dos"))
        );

        // Borrar la marca 1 tampoco afecta a la 2.
        assert_eq!(state.clear_if_matches(1), None);
        assert_eq!(state.active_mark(), Some(2));
    }

    #[test]
    fn clear_any_drops_active_selection_unconditionally() {
        let mut state = SelectionState::new();
        state.replace(7, Zeroizing::new(b"x11-secreto".to_vec()), 42u32);
        assert_eq!(state.clear_any(), Some(42u32));
        assert_eq!(state.active_mark(), None);
        assert_eq!(state.clear_if_matches(7), None);
    }

    /// Prueba real de extremo a extremo contra un servidor Wayland (p. ej. Sway) o X11
    /// (p. ej. Xvfb) si existe en el entorno; en entornos sin sesión gráfica se omite.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_live_clipboard_end_to_end() {
        use std::env;
        use std::io::Write;
        use std::process::{Child, Command, Stdio};
        use std::time::Duration;

        use super::{clear_if_unchanged, copy};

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

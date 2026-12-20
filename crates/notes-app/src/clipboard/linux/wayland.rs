//! Backend Wayland del portapapeles de Linux (`ext-data-control`, `wlr-data-control` y `wl_data_device`).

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
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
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

    if let Ok(manager) =
        globals.bind::<ext_data_control_manager_v1::ExtDataControlManagerV1, _, _>(&qh, 1..=1, ())
    {
        let device = manager.get_data_device(&seat, &qh, ());
        state.mode = Some(Mode::Ext { manager, device });
    } else if let Ok(manager) =
        globals.bind::<zwlr_data_control_manager_v1::ZwlrDataControlManagerV1, _, _>(&qh, 1..=2, ())
    {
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
        Some(Mode::Core { .. }) => copy_via_core_data_device(mark, text, conn, event_queue, state),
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
            if rc > 0 && (pfd.revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP)) != 0 {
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
                            let ok = handle_copy(mark, text, &conn, &mut event_queue, &mut state);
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
                        if std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                            continue;
                        }
                        break;
                    }
                    if (fds[0].revents & (libc::POLLIN | libc::POLLERR | libc::POLLHUP)) != 0 {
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

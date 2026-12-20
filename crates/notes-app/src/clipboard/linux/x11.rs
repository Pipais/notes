//! Backend X11 del portapapeles de Linux (`CLIPBOARD` con `x11rb` e INCR).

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
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt, CreateWindowAux, EventMask, PropMode,
    SELECTION_NOTIFY_EVENT, SelectionNotifyEvent, SelectionRequestEvent, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

use super::super::selection_core::{MimePayload, PASSWORD_MANAGER_HINT_MIME, SelectionState};
use super::{Command, TRANSFER_TIMEOUT, WorkerHandle, create_eventfd, drain_eventfd, dup_fd};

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
                        .change_property8(PropMode::REPLACE, req.requestor, prop, req.target, bytes)
                        .is_ok()
                    {
                        written_prop = prop;
                    }
                } else {
                    // Transferencia incremental ICCCM `INCR` para notas grandes.
                    let mask =
                        ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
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
            Event::PropertyNotify(ev) if ev.state == x11rb::protocol::xproto::Property::DELETE => {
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

//! Deshacer lo que se acaba de eliminar. La app no pregunta antes de eliminar: en su
//! lugar, durante unos segundos, la barra de estado ofrece «Deshacer».
//!
//! Vale para mandar notas a la papelera, eliminar una carpeta (con sus subcarpetas) y
//! borrar del todo (una nota o la papelera entera). En este último caso los archivos de
//! los adjuntos no se borran hasta que pasa el plazo, se hace otro cambio en el baúl, se
//! bloquea o se cierra la app: mientras, siguen en el disco, cifrados.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;
use notes_core::{DeletedNotes, FolderRemoval, NoteId};

use crate::i18n::tr;
use crate::trf;

use super::{NotesApp, Screen};

/// Cuánto se ofrece deshacer.
const UNDO_TIME: Duration = Duration::from_secs(10);

/// Para que el temporizador de un «Deshacer» viejo no quite uno nuevo.
static NEXT_SERIAL: AtomicU64 = AtomicU64::new(0);

pub(super) enum UndoAction {
    /// Notas mandadas a la papelera; `open`, la que estaba abierta.
    Trashed {
        notes: Vec<NoteId>,
        open: Option<NoteId>,
    },
    /// Una carpeta eliminada con sus subcarpetas (sus notas fueron a la papelera); `open`,
    /// la nota abierta, si estaba dentro.
    Folder {
        removal: FolderRemoval,
        open: Option<NoteId>,
    },
    /// Notas borradas del todo; `open`, la que estaba abierta.
    Deleted {
        notes: DeletedNotes,
        open: Option<NoteId>,
    },
}

pub(super) struct PendingUndo {
    action: UndoAction,
    message: SharedString,
    serial: u64,
    _timer: Task<()>,
}

impl NotesApp {
    /// Ofrece deshacer `action` durante unos segundos, con `message` en la barra de estado.
    /// Lo que hubiera pendiente de antes queda confirmado.
    pub(super) fn offer_undo(
        &mut self,
        action: UndoAction,
        message: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.finish_undo();
        let serial = NEXT_SERIAL.fetch_add(1, Ordering::Relaxed);
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_TIME).await;
            this.update(cx, |this, cx| {
                if let Screen::Unlocked(u) = &this.screen
                    && u.undo.as_ref().is_some_and(|p| p.serial == serial)
                {
                    this.finish_undo();
                    cx.notify();
                }
            })
            .ok();
        });
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.undo = Some(PendingUndo {
            action,
            message: message.into(),
            serial,
            _timer: timer,
        });
        cx.notify();
    }

    /// Confirma lo pendiente de deshacer: lo borrado del todo ya no vuelve (se borran los
    /// archivos de sus adjuntos). Se llama al hacer otro cambio, al bloquear y al cerrar.
    pub(super) fn finish_undo(&mut self) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if let Some(PendingUndo {
            action: UndoAction::Deleted { notes, .. },
            ..
        }) = u.undo.take()
        {
            u.vault.discard(notes);
        }
    }

    /// Deshace lo último que se eliminó, si aún se puede.
    pub(super) fn undo_deletion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(pending) = u.undo.take() else {
            return;
        };
        match pending.action {
            UndoAction::Trashed { notes, open } => {
                let done = if notes.len() == 1 {
                    tr("Nota recuperada", "Note restored")
                } else {
                    tr("Notas recuperadas", "Notes restored")
                };
                let restored =
                    self.change_vault(done, |v| notes.iter().try_for_each(|&id| v.restore(id)), cx);
                if restored && let Some(id) = open {
                    self.open_note(id, window, cx);
                }
            }
            UndoAction::Folder { removal, open } => {
                let done = match removal.folder_count() {
                    0 | 1 => tr("Carpeta recuperada", "Folder restored").to_string(),
                    2 => tr(
                        "Carpeta recuperada con su subcarpeta",
                        "Folder restored with its subfolder",
                    )
                    .to_string(),
                    n => trf!(
                        "Carpeta recuperada con sus {} subcarpetas",
                        "Folder restored with its {} subfolders",
                        n - 1
                    ),
                };
                let restored = self.change_vault(
                    done,
                    |v| {
                        v.undo_delete_folder(removal);
                        Ok(())
                    },
                    cx,
                );
                if restored && let Some(id) = open {
                    self.open_note(id, window, cx);
                }
            }
            UndoAction::Deleted { notes, open } => {
                let done = if notes.len() == 1 {
                    tr(
                        "Nota recuperada en la papelera",
                        "Note restored to the trash",
                    )
                } else {
                    tr(
                        "Notas recuperadas en la papelera",
                        "Notes restored to the trash",
                    )
                };
                let restored = self.change_vault(
                    done,
                    |v| {
                        v.undelete(notes);
                        Ok(())
                    },
                    cx,
                );
                if restored && let Some(id) = open {
                    self.open_note(id, window, cx);
                }
            }
        }
    }

    /// El mensaje y el botón «Deshacer» de la barra de estado, si hay algo que deshacer.
    pub(super) fn render_undo(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Screen::Unlocked(u) = &self.screen else {
            return None;
        };
        let pending = u.undo.as_ref()?;
        Some(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(div().min_w_0().truncate().child(pending.message.clone()))
                .child(
                    Button::new("undo-deletion")
                        .tab_stop(false)
                        .ghost()
                        .xsmall()
                        .label(tr("Deshacer", "Undo"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.undo_deletion(window, cx)),
                        ),
                )
                .into_any_element(),
        )
    }
}

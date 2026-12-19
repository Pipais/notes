//! Editor de la nota abierta, autoguardado, búsqueda en la nota y papelera.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{
    AttachmentId, DeletedNotes, Error as VaultError, FolderId, NoteId, SortOrder, Vault,
};

use crate::i18n::{self, tr};
use crate::markdown_editor::{MarkdownEditor, MarkdownEditorEvent};
use crate::system_lock::Clock;
use crate::trf;

use super::attachments::load_images;
use super::sidebar::{first_note, folder_tree, indented, sort_label};
use super::undo::UndoAction;
use super::{NotesApp, SAVE_DELAY, Screen, TRASH_MAX_AGE, Unlocked, icon_button};

/// Barra para buscar dentro de la nota. Usa el motor de búsqueda del campo de texto
/// (que resalta las coincidencias) con una interfaz propia, en español.
pub(super) struct SearchBar {
    pub(super) input: Entity<InputState>,
    _subs: Vec<Subscription>,
}
/// Hoja de edición de una nota. Se crea de nuevo al cambiar de nota o al bloquear,
/// para que el historial de deshacer y el buffer (`Zeroizing`) se borren de memoria.
pub(super) struct Editor {
    pub(super) id: NoteId,
    /// La nota está en la papelera: se puede leer, pero no editar.
    pub(super) trashed: bool,
    pub(super) doc: Entity<MarkdownEditor>,
    pub(super) dirty: bool,
    /// Imágenes adjuntas ya descifradas, para pintarlas (solo en memoria).
    pub(super) images: HashMap<AttachmentId, Arc<Image>>,
    _subs: Vec<Subscription>,
}

impl NotesApp {
    pub(super) fn open_note(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        self.about = None;
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.password_form = None;
        u.shortcuts_panel = None;
        u.vault_panel = None;
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        let Some(note) = u.vault.get(id) else {
            return;
        };
        let (title_text, body_text) = (note.title().to_string(), note.body().to_string());
        let trashed = note.in_trash();
        let spell_lang = self.spell_lang;
        let ignored_words = u.ignored_words.clone();

        let doc = cx.new(|cx| {
            MarkdownEditor::new(
                &title_text,
                &body_text,
                trashed,
                spell_lang,
                ignored_words,
                cx,
            )
        });
        let subs = vec![cx.subscribe_in(
            &doc,
            window,
            |this, _, ev: &MarkdownEditorEvent, window, cx| match ev {
                MarkdownEditorEvent::Changed => this.on_edit(window, cx),
                MarkdownEditorEvent::HoverLink(url) => this.set_hovered_link(url.as_deref(), cx),
            },
        )];

        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let images = load_images(&u.vault, id);
        u.hovered_link = None;
        u.editor = Some(Editor {
            id,
            trashed,
            doc,
            dirty: false,
            images,
            _subs: subs,
        });
        // Si se estaba buscando, la búsqueda sigue en la nota recién abierta.
        self.run_search(cx);
        cx.notify();
    }

    // ---------- Búsqueda en la nota ----------

    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.password_form.is_some() || u.editor.is_none() {
            return;
        }
        if let Some(search) = &u.search {
            let input = search.input.clone();
            input.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("Buscar en la nota", "Find in note"))
        });
        let subs =
            vec![
                cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
                    InputEvent::Change => this.run_search(cx),
                    // Enter, siguiente coincidencia; Mayús+Enter, la anterior.
                    InputEvent::PressEnter { shift, .. } => this.step_search(!*shift, cx),
                    _ => {}
                }),
            ];
        input.update(cx, |s, cx| s.focus(window, cx));
        u.search = Some(SearchBar { input, _subs: subs });
        cx.notify();
    }

    /// Aplica el texto buscado al cuerpo de la nota y resalta las coincidencias.
    pub(super) fn run_search(&mut self, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let (Some(search), Some(editor)) = (&u.search, &u.editor) else {
            return;
        };
        let query = search.input.read(cx).value().to_string();
        editor.doc.update(cx, |d, cx| {
            if query.is_empty() {
                d.close_search(cx);
            } else {
                d.set_search_query(query, cx);
            }
        });
        cx.notify();
    }

    fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let (Some(_), Some(editor)) = (&u.search, &u.editor) else {
            return;
        };
        editor.doc.update(cx, |d, cx| {
            if forward {
                d.next_search_match(cx);
            } else {
                d.previous_search_match(cx);
            }
        });
        cx.notify();
    }

    pub(super) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.search.take().is_none() {
            return;
        }
        if let Some(editor) = &u.editor {
            editor.doc.update(cx, |d, cx| {
                d.close_search(cx);
                d.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn on_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.last_activity = Clock::now();
        // Una nota de la papelera no se edita. Si su texto cambia igualmente (la
        // accesibilidad de macOS puede escribir en un campo de solo lectura), se descarta
        // volviendo a abrirla.
        if let Screen::Unlocked(u) = &self.screen
            && let Some(editor) = u.editor.as_ref().filter(|e| e.trashed)
        {
            let id = editor.id;
            self.open_note(id, window, cx);
            return;
        }
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(editor) = &mut u.editor else {
            return;
        };
        editor.dirty = true;
        u.status = tr("Sin guardar…", "Not saved yet…").into();
        if u.search.is_some() {
            self.run_search(cx);
        }
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        // Reemplazar la tarea anterior la cancela: solo se guarda tras una pausa al escribir.
        u.pending_save = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| this.flush(cx)).ok();
        }));
        cx.notify();
    }

    /// Copia el contenido de los campos a la nota y guarda el baúl cifrado.
    pub(super) fn flush(&mut self, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.pending_save = None;
        let Some(editor) = &mut u.editor else {
            return;
        };
        // Lo de una nota de la papelera nunca se guarda (ver `on_edit`).
        if !editor.dirty || editor.trashed {
            return;
        }
        let (title, body) = editor.doc.read(cx).split_note();
        editor.dirty = false;

        let result = u
            .vault
            .update(editor.id, title, body)
            .and_then(|()| u.vault.save());
        u.status = match result {
            Ok(()) => tr("Guardado y cifrado", "Saved and encrypted").into(),
            Err(e) => {
                let e = i18n::vault_error(&e);
                trf!("Error al guardar: {e}", "Error saving: {e}").into()
            }
        };
        cx.notify();
    }
    pub(super) fn new_note(
        &mut self,
        folder: Option<FolderId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.password_change_running() {
            return;
        }
        // Una nota nueva no coincide con nada: si no, desaparecería de la lista.
        self.clear_filter(window, cx);
        self.flush(cx);
        if let Some(f) = folder {
            self.expand_folder(f, cx);
            self.selected_folder = Some(f);
        }
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let result = u
            .vault
            .add(String::new(), String::new())
            .and_then(|id| u.vault.move_note(id, folder).map(|()| id))
            .and_then(|id| u.vault.save().map(|()| id));
        match result {
            Ok(id) => {
                self.open_note(id, window, cx);
                if let Screen::Unlocked(u) = &self.screen
                    && let Some(editor) = &u.editor
                {
                    editor.doc.update(cx, |d, cx| d.focus(window, cx));
                }
            }
            Err(e) => {
                let e = i18n::vault_error(&e);
                u.status = trf!(
                    "Error al crear la nota: {e}",
                    "Error creating the note: {e}"
                )
                .into();
                cx.notify();
            }
        }
    }

    pub(super) fn open_id(&self) -> Option<NoteId> {
        match &self.screen {
            Screen::Unlocked(u) => u.editor.as_ref().map(|e| e.id),
            Screen::Locked(_) | Screen::Closing => None,
        }
    }

    /// Cambia el baúl con `change`, lo guarda y deja el resultado en la barra de estado.
    pub(super) fn change_vault(
        &mut self,
        done: impl Into<SharedString>,
        change: impl FnOnce(&mut Vault) -> Result<(), VaultError>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.flush(cx);
        // Otro cambio confirma lo que se podía deshacer (ver undo.rs).
        self.finish_undo();
        let Screen::Unlocked(u) = &mut self.screen else {
            return false;
        };
        let result = change(&mut u.vault).and_then(|()| u.vault.save());
        let ok = result.is_ok();
        u.status = match result {
            Ok(()) => done.into(),
            Err(e) => format!("Error: {}", i18n::vault_error(&e)).into(),
        };
        cx.notify();
        ok
    }

    fn set_hovered_link(&mut self, url: Option<&str>, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let next = url.map(|url| {
            let mod_key = if cfg!(target_os = "macos") {
                "⌘"
            } else {
                "Ctrl"
            };
            SharedString::from(trf!(
                "{mod_key}+clic para abrir {url}",
                "{mod_key}+click to open {url}"
            ))
        });
        if u.hovered_link != next {
            u.hovered_link = next;
            cx.notify();
        }
    }

    fn toggle_raw_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if let Some(editor) = &u.editor {
            let next = !editor.doc.read(cx).raw_mode();
            editor.doc.update(cx, |d, cx| {
                d.set_raw_mode(next, cx);
                d.focus(window, cx);
            });
            u.hovered_link = None;
        }
        cx.notify();
    }

    /// Abre la nota más reciente que no está en la papelera, o ninguna.
    pub(super) fn open_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.editor = None;
        u.hovered_link = None;
        u.pending_save = None;
        match first_note(&u.vault) {
            Some(id) => self.open_note(id, window, cx),
            None => cx.notify(),
        }
    }

    /// Manda la nota abierta a la papelera.
    pub(super) fn trash_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        let done = tr("Nota movida a la papelera", "Note moved to the trash");
        if self.change_vault(done, |v| v.trash(id), cx) {
            self.open_first(window, cx);
            let action = UndoAction::Trashed {
                notes: vec![id],
                open: Some(id),
            };
            self.offer_undo(action, done, cx);
        }
    }

    fn restore_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        if self.change_vault(
            tr("Nota restaurada", "Note restored"),
            |v| v.restore(id),
            cx,
        ) {
            // Volver a abrirla la hace editable.
            self.open_note(id, window, cx);
        }
    }

    /// Borra del todo la nota abierta (solo desde la papelera).
    fn delete_current_forever(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        let mut deleted = None;
        let done = tr("Nota borrada del todo", "Note deleted forever");
        let ok = self.change_vault(
            done,
            |v| {
                deleted = Some(v.delete_undoable(id)?);
                Ok(())
            },
            cx,
        );
        self.after_undoable_delete(ok, deleted, Some(id), done, window, cx);
    }

    pub(super) fn empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = match &self.screen {
            Screen::Unlocked(u) => u.editor.as_ref().filter(|e| e.trashed).map(|e| e.id),
            _ => return,
        };
        let mut deleted = None;
        let done = tr("Papelera vaciada", "Trash emptied");
        let ok = self.change_vault(
            done,
            |v| {
                deleted = Some(v.empty_trash_undoable());
                Ok(())
            },
            cx,
        );
        self.after_undoable_delete(ok, deleted, open, done, window, cx);
    }

    /// Tras borrar del todo: si se guardó, ofrece deshacerlo y, si la nota abierta era
    /// una de ellas, abre otra; si no se pudo guardar, las notas vuelven a su sitio.
    fn after_undoable_delete(
        &mut self,
        saved: bool,
        deleted: Option<DeletedNotes>,
        open: Option<NoteId>,
        done: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(deleted) = deleted.filter(|d| !d.is_empty()) else {
            return;
        };
        if !saved {
            if let Screen::Unlocked(u) = &mut self.screen {
                u.vault.undelete(deleted);
            }
            return;
        }
        let open = open.filter(|id| deleted.ids().contains(id));
        if open.is_some() {
            self.open_first(window, cx);
        }
        let action = UndoAction::Deleted {
            notes: deleted,
            open,
        };
        self.offer_undo(action, done, cx);
    }
    /// Fija la nota abierta arriba de su lista, o la suelta.
    pub(super) fn toggle_pin_current(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let pinned = u.vault.get(id).is_some_and(|n| n.pinned());
        let done = if pinned {
            tr("Nota sin fijar", "Note unpinned")
        } else {
            tr("Nota fijada arriba", "Note pinned to the top")
        };
        self.change_vault(done, |v| v.set_pinned(id, !pinned), cx);
    }

    /// Cambia el orden de la lista; se guarda en el baúl.
    pub(super) fn set_sort_order(&mut self, sort: SortOrder, cx: &mut Context<Self>) {
        let by = sort_label(sort).to_lowercase();
        let done = trf!("Notas ordenadas por {by}", "Notes sorted by {by}");
        self.change_vault(
            done,
            |v| {
                v.set_sort_order(sort);
                Ok(())
            },
            cx,
        );
    }

    fn move_current(&mut self, folder: Option<FolderId>, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        let done = match folder {
            Some(_) => tr("Nota movida de carpeta", "Note moved to another folder"),
            None => tr("Nota sacada de la carpeta", "Note taken out of the folder"),
        };
        if self.change_vault(done, |v| v.move_note(id, folder), cx)
            && let Some(f) = folder
        {
            self.expand_folder(f, cx);
        }
    }
    pub(super) fn render_search_bar(
        &self,
        u: &Unlocked,
        search: &SearchBar,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let query_empty = search.input.read(cx).value().is_empty();
        let (current, total) = u
            .editor
            .as_ref()
            .map(|e| e.doc.read(cx).search_progress())
            .unwrap_or((0, 0));
        let label = if query_empty {
            String::new()
        } else if total > 0 {
            trf!("{current} de {total}", "{current} of {total}")
        } else {
            tr("Sin resultados", "No results").to_string()
        };
        div()
            .h_flex()
            .gap_1()
            .items_center()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_search(window, cx);
                }
            }))
            .child(
                Input::new(&search.input)
                    .small()
                    .w(px(220.))
                    .prefix(Icon::new(IconName::Search).text_color(theme.muted_foreground)),
            )
            .child(
                div()
                    .min_w(px(80.))
                    .pl_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(
                icon_button(
                    "search-prev",
                    IconName::ChevronUp,
                    tr("Anterior", "Previous"),
                )
                .disabled(total == 0)
                .on_click(cx.listener(|this, _, _, cx| this.step_search(false, cx))),
            )
            .child(
                icon_button(
                    "search-next",
                    IconName::ChevronDown,
                    tr("Siguiente", "Next"),
                )
                .disabled(total == 0)
                .on_click(cx.listener(|this, _, _, cx| this.step_search(true, cx))),
            )
            .child(
                icon_button(
                    "search-close",
                    IconName::Close,
                    tr("Cerrar búsqueda", "Close search"),
                )
                .on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx))),
            )
            .into_any_element()
    }

    /// Menú ⋯ con las opciones de la nota abierta.
    pub(super) fn render_note_actions(&self, u: &Unlocked, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let trashed = u.editor.as_ref().is_some_and(|e| e.trashed);
        let raw_mode = u.editor.as_ref().is_some_and(|e| e.doc.read(cx).raw_mode());
        let open_note = u.editor.as_ref().and_then(|e| u.vault.get(e.id));
        let current = open_note.and_then(|n| n.folder());
        let pinned = open_note.is_some_and(|n| n.pinned());
        let folders: Vec<(FolderId, SharedString)> = folder_tree(&u.vault)
            .into_iter()
            .map(|(f, depth)| (f.id(), indented(f.name(), depth)))
            .collect();
        let trash_icon = move || Icon::new(IconName::Trash).text_color(theme.danger);

        icon_button(
            "note-menu",
            IconName::Ellipsis,
            tr("Opciones de la nota", "Note options"),
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
            let on = |f: fn(&mut NotesApp, &mut Window, &mut Context<NotesApp>)| {
                let this = this.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| f(this, window, cx)).ok();
                }
            };
            if trashed {
                return menu
                    .item(
                        PopupMenuItem::new(tr("Ver Markdown sin formato", "Show raw Markdown"))
                            .icon(Icon::new(IconName::FileCode))
                            .checked(raw_mode)
                            .on_click(on(Self::toggle_raw_mode)),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(tr("Restaurar", "Restore"))
                            .icon(Icon::new(IconName::Undo2))
                            .on_click(on(Self::restore_current)),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new(tr("Borrar del todo", "Delete forever"))
                            .icon(trash_icon())
                            .danger()
                            .on_click(on(Self::delete_current_forever)),
                    );
            }
            let mut menu = menu
                .item(if pinned {
                    PopupMenuItem::new(tr("Dejar de fijar", "Unpin"))
                        .icon(Icon::new(IconName::PinOff))
                        .on_click(on(Self::toggle_pin_current))
                } else {
                    PopupMenuItem::new(tr("Fijar arriba", "Pin to the top"))
                        .icon(Icon::new(IconName::Pin))
                        .on_click(on(Self::toggle_pin_current))
                })
                .item(
                    PopupMenuItem::new(tr("Ver Markdown sin formato", "Show raw Markdown"))
                        .icon(Icon::new(IconName::FileCode))
                        .checked(raw_mode)
                        .on_click(on(Self::toggle_raw_mode)),
                )
                .item(
                    PopupMenuItem::new(tr("Adjuntar archivo…", "Attach file…"))
                        .icon(Icon::new(IconName::Paperclip))
                        .on_click(on(Self::attach_files_dialog)),
                )
                .item(
                    PopupMenuItem::new(tr("Compartir…", "Share…"))
                        .icon(Icon::new(IconName::Share2))
                        .on_click(on(Self::open_share_panel)),
                );
            if !folders.is_empty() {
                let folders = folders.clone();
                let this = this.clone();
                menu = menu.submenu_with_icon(
                    Some(Icon::new(IconName::Folder)),
                    tr("Mover a", "Move to"),
                    window,
                    cx,
                    move |sub, _, _| {
                        let move_to = |folder: Option<FolderId>| {
                            let this = this.clone();
                            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                this.update(cx, |this, cx| this.move_current(folder, cx))
                                    .ok();
                            }
                        };
                        let mut sub = sub
                            .item(
                                PopupMenuItem::new(tr("Sin carpeta", "No folder"))
                                    .checked(current.is_none())
                                    .on_click(move_to(None)),
                            )
                            .separator();
                        for (id, name) in &folders {
                            sub = sub.item(
                                PopupMenuItem::new(name.clone())
                                    .checked(current == Some(*id))
                                    .on_click(move_to(Some(*id))),
                            );
                        }
                        sub
                    },
                );
            }
            menu.separator().item(
                PopupMenuItem::new(tr("Eliminar nota", "Delete note"))
                    .icon(trash_icon())
                    .danger()
                    .on_click(on(Self::trash_current)),
            )
        })
        .into_any_element()
    }

    /// Barra minimalista plegable con botones de formato Markdown (oculta por defecto).
    fn render_format_bar(&self, editor: &Editor, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let doc = editor.doc.clone();
        let mac = cfg!(target_os = "macos");

        let btn = |id: &'static str,
                   icon: IconName,
                   label: &'static str,
                   action: fn(&mut MarkdownEditor, &mut Window, &mut Context<MarkdownEditor>)| {
            let doc = doc.clone();
            Button::new(id)
                .tab_stop(false)
                .ghost()
                .xsmall()
                .icon(Icon::new(icon))
                .tooltip(label)
                .accessibility_label(label)
                .on_click(move |_, window, cx| {
                    doc.update(cx, |d, cx| action(d, window, cx));
                })
        };

        let heading_btn = |id: &'static str, icon: IconName, label: &'static str, level: u8| {
            let doc = doc.clone();
            Button::new(id)
                .tab_stop(false)
                .ghost()
                .xsmall()
                .icon(Icon::new(icon))
                .tooltip(label)
                .accessibility_label(label)
                .on_click(move |_, window, cx| {
                    doc.update(cx, |d, cx| d.toggle_heading(level, window, cx));
                })
        };

        let sep = || div().w(px(1.)).h(px(16.)).mx_1().bg(theme.border);

        div()
            .w_full()
            .px_8()
            .pb_1()
            .child(
                div()
                    .max_w(px(740.))
                    .w_full()
                    .mx_auto()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_0p5()
                    .px_1p5()
                    .py_1()
                    .rounded_md()
                    .bg(theme.muted)
                    .border_1()
                    .border_color(theme.border)
                    .child(heading_btn(
                        "fmt-h1",
                        IconName::Heading1,
                        tr("Encabezado 1", "Heading 1"),
                        1,
                    ))
                    .child(heading_btn(
                        "fmt-h2",
                        IconName::Heading2,
                        tr("Encabezado 2", "Heading 2"),
                        2,
                    ))
                    .child(heading_btn(
                        "fmt-h3",
                        IconName::Heading3,
                        tr("Encabezado 3", "Heading 3"),
                        3,
                    ))
                    .child(sep())
                    .child(btn(
                        "fmt-bold",
                        IconName::Bold,
                        if mac {
                            tr("Negrita (⌘B)", "Bold (⌘B)")
                        } else {
                            tr("Negrita (Ctrl+Mayús+B)", "Bold (Ctrl+Shift+B)")
                        },
                        MarkdownEditor::toggle_bold,
                    ))
                    .child(btn(
                        "fmt-italic",
                        IconName::Italic,
                        if mac {
                            tr("Cursiva (⌘I)", "Italic (⌘I)")
                        } else {
                            tr("Cursiva (Ctrl+I)", "Italic (Ctrl+I)")
                        },
                        MarkdownEditor::toggle_italic,
                    ))
                    .child(btn(
                        "fmt-strike",
                        IconName::Strikethrough,
                        if mac {
                            tr("Tachado (⇧⌘X)", "Strikethrough (⇧⌘X)")
                        } else {
                            tr("Tachado (Ctrl+Mayús+X)", "Strikethrough (Ctrl+Shift+X)")
                        },
                        MarkdownEditor::toggle_strike,
                    ))
                    .child(btn(
                        "fmt-code",
                        IconName::Code,
                        if mac {
                            tr("Código en línea (⌘E)", "Inline code (⌘E)")
                        } else {
                            tr("Código en línea (Ctrl+E)", "Inline code (Ctrl+E)")
                        },
                        MarkdownEditor::toggle_inline_code,
                    ))
                    .child(sep())
                    .child(btn(
                        "fmt-bullet",
                        IconName::List,
                        tr("Lista con viñetas", "Bulleted list"),
                        MarkdownEditor::toggle_bullet_list,
                    ))
                    .child(btn(
                        "fmt-ordered",
                        IconName::ListOrdered,
                        tr("Lista numerada", "Numbered list"),
                        MarkdownEditor::toggle_ordered_list,
                    ))
                    .child(btn(
                        "fmt-task",
                        IconName::ListChecks,
                        tr("Lista de tareas", "Task list"),
                        MarkdownEditor::toggle_task_list,
                    ))
                    .child(btn(
                        "fmt-quote",
                        IconName::Quote,
                        tr("Cita", "Quote"),
                        MarkdownEditor::toggle_quote,
                    ))
                    .child(btn(
                        "fmt-codeblock",
                        IconName::SquareCode,
                        tr("Bloque de código", "Code block"),
                        MarkdownEditor::insert_code_block,
                    ))
                    .child(btn(
                        "fmt-link",
                        IconName::Link,
                        if mac {
                            tr("Enlace (⌘K)", "Link (⌘K)")
                        } else {
                            tr("Enlace (Ctrl+K)", "Link (Ctrl+K)")
                        },
                        MarkdownEditor::insert_link,
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_editor(&self, u: &Unlocked, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        match &u.editor {
            Some(editor) => div().v_flex().flex_1().h_full().child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .when(editor.trashed, |d| {
                        let deleted = u.vault.get(editor.id).and_then(|n| n.deleted_at());
                        d.child(
                            div()
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .mx_8()
                                .mb_3()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(theme.muted)
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(trash_notice(deleted))
                                .child(
                                    Button::new("restore")
                                        .tab_stop(false)
                                        .small()
                                        .outline()
                                        .icon(Icon::new(IconName::Undo2))
                                        .label(tr("Restaurar", "Restore"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.restore_current(window, cx)
                                        })),
                                ),
                        )
                    })
                    .when(self.format_bar_open && !editor.trashed, |d| {
                        d.child(self.render_format_bar(editor, cx))
                    })
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(editor.doc.clone()),
                    )
                    .when_some(self.render_attachments(u, editor, cx), |d, att| {
                        d.child(div().px_8().pb_4().child(att))
                    })
                    // Archivos arrastrados desde el Finder: se adjuntan.
                    .drag_over::<ExternalPaths>(|s, _, _, cx| s.bg(cx.theme().muted))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                        this.attach_files(paths.paths().to_vec(), window, cx)
                    })),
            ),
            None => div()
                .v_flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(theme.muted_foreground)
                .child(tr("No hay ninguna nota abierta", "No note is open"))
                .child(
                    Button::new("new-empty")
                        .primary()
                        .label(tr("Crear una nota", "Create a note"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_note(this.current_folder(), window, cx)
                        })),
                ),
        }
    }
}

/// "En la papelera: se borrará del todo dentro de N días".
fn trash_notice(deleted: Option<u64>) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let day = 24 * 60 * 60;
    let left = deleted
        .map(|t| {
            (t + TRASH_MAX_AGE.as_secs())
                .saturating_sub(now)
                .div_ceil(day)
        })
        .unwrap_or(0);
    match left {
        0 => tr(
            "En la papelera: se borrará del todo la próxima vez que abras el baúl",
            "In the trash: it will be deleted forever the next time you open the vault",
        )
        .into(),
        1 => tr(
            "En la papelera: se borrará del todo mañana",
            "In the trash: it will be deleted forever tomorrow",
        )
        .into(),
        n => trf!(
            "En la papelera: se borrará del todo dentro de {n} días",
            "In the trash: it will be deleted forever in {n} days"
        ),
    }
}

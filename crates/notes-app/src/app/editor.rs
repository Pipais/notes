//! Editor de la nota abierta, autoguardado, búsqueda en la nota y papelera.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{
    Input, InputEvent, InputState, Position, Textarea, TextareaState,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{AttachmentId, Error as VaultError, FolderId, NoteId, SortOrder, Vault};

use crate::system_lock::Clock;

use super::attachments::load_images;
use super::sidebar::{first_note, sort_label, sorted_folders};
use super::{NotesApp, SAVE_DELAY, Screen, TRASH_MAX_AGE, Unlocked, icon_button};

/// Barra para buscar dentro de la nota. Usa el motor de búsqueda del campo de texto
/// (que resalta las coincidencias) con una interfaz propia, en español.
pub(super) struct SearchBar {
    pub(super) input: Entity<InputState>,
    _subs: Vec<Subscription>,
}
/// Campos de edición de una nota. Se crean de nuevo al cambiar de nota o al bloquear,
/// para que el historial de deshacer nunca conserve texto de otra nota.
pub(super) struct Editor {
    pub(super) id: NoteId,
    /// La nota está en la papelera: se puede leer, pero no editar.
    pub(super) trashed: bool,
    pub(super) title: Entity<InputState>,
    pub(super) body: Entity<TextareaState>,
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

        let title = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .placeholder("Título")
                .default_value(title_text);
            s.set_readonly(trashed, cx);
            s
        });
        let body = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx)
                .placeholder("Escribe aquí…")
                .default_value(body_text);
            s.set_readonly(trashed, cx);
            s
        });
        let body_for_enter = body.clone();
        let subs = vec![
            cx.subscribe_in(
                &title,
                window,
                move |this, _, ev: &InputEvent, window, cx| {
                    match ev {
                        InputEvent::Change => this.on_edit(window, cx),
                        // Enter en el título baja al principio del cuerpo, como en una
                        // sola hoja.
                        InputEvent::PressEnter { .. } => body_for_enter.update(cx, |s, cx| {
                            s.set_cursor_position(Position::new(0, 0), window, cx)
                        }),
                        _ => {}
                    }
                },
            ),
            cx.subscribe_in(&body, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.on_edit(window, cx);
                }
            }),
        ];

        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let images = load_images(&u.vault, id);
        u.editor = Some(Editor {
            id,
            trashed,
            title,
            body,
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
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar en la nota"));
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
        editor.body.update(cx, |s, cx| {
            if query.is_empty() {
                s.close_search(cx);
            } else {
                // Sin distinguir mayúsculas y minúsculas.
                s.set_search_query(query, true, cx);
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
        editor.body.update(cx, |s, cx| {
            if forward {
                s.next_search_match(cx);
            } else {
                s.previous_search_match(cx);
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
            editor.body.update(cx, |s, cx| {
                s.close_search(cx);
                s.focus(window, cx);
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
        u.status = "Sin guardar…".into();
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
        let title = editor.title.read(cx).value().to_string();
        let body = editor.body.read(cx).value().to_string();
        editor.dirty = false;

        let result = u
            .vault
            .update(editor.id, title, body)
            .and_then(|()| u.vault.save());
        u.status = match result {
            Ok(()) => "Guardado y cifrado".into(),
            Err(e) => format!("Error al guardar: {e}").into(),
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
            self.collapsed_folders.remove(&f);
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
                    editor.title.update(cx, |s, cx| s.focus(window, cx));
                }
            }
            Err(e) => {
                u.status = format!("Error al crear la nota: {e}").into();
                cx.notify();
            }
        }
    }

    /// Retroceso al principio del cuerpo, o flecha arriba en su primera línea, sube al
    /// final del título: título y cuerpo se comportan como una sola hoja.
    fn on_body_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(editor) = &u.editor else {
            return;
        };
        let key = ev.keystroke.key.as_str();
        if !matches!(key, "backspace" | "up") || ev.keystroke.modifiers.modified() {
            return;
        }
        let body = editor.body.read(cx);
        let at_start = body.selected_range().is_empty() && body.cursor() == 0;
        let first_line = body.selected_range().is_empty() && body.cursor_position().line == 0;
        if (key == "backspace" && at_start) || (key == "up" && first_line) {
            let title = editor.title.clone();
            let end = title.read(cx).value().chars().count() as u32;
            title.update(cx, |s, cx| {
                s.set_cursor_position(Position::new(0, end), window, cx)
            });
            cx.stop_propagation();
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
        let Screen::Unlocked(u) = &mut self.screen else {
            return false;
        };
        let result = change(&mut u.vault).and_then(|()| u.vault.save());
        let ok = result.is_ok();
        u.status = match result {
            Ok(()) => done.into(),
            Err(e) => format!("Error: {e}").into(),
        };
        cx.notify();
        ok
    }

    /// Abre la nota más reciente que no está en la papelera, o ninguna.
    pub(super) fn open_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.editor = None;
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
        if self.change_vault("Nota movida a la papelera", |v| v.trash(id), cx) {
            self.open_first(window, cx);
        }
    }

    fn restore_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        if self.change_vault("Nota restaurada", |v| v.restore(id), cx) {
            // Volver a abrirla la hace editable.
            self.open_note(id, window, cx);
        }
    }

    /// Borra del todo la nota abierta (solo desde la papelera).
    fn delete_current_forever(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        if self.change_vault("Nota borrada del todo", |v| v.delete(id), cx) {
            self.open_first(window, cx);
        }
    }

    pub(super) fn empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut count = 0;
        self.change_vault(
            "Papelera vaciada",
            |v| {
                count = v.empty_trash();
                Ok(())
            },
            cx,
        );
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        if count > 0 && u.editor.as_ref().is_some_and(|e| e.trashed) {
            self.open_first(window, cx);
        }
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
            "Nota sin fijar"
        } else {
            "Nota fijada arriba"
        };
        self.change_vault(done, |v| v.set_pinned(id, !pinned), cx);
    }

    /// Cambia el orden de la lista; se guarda en el baúl.
    pub(super) fn set_sort_order(&mut self, sort: SortOrder, cx: &mut Context<Self>) {
        let done = format!("Notas ordenadas por {}", sort_label(sort).to_lowercase());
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
            Some(_) => "Nota movida de carpeta",
            None => "Nota sacada de la carpeta",
        };
        if self.change_vault(done, |v| v.move_note(id, folder), cx)
            && let Some(f) = folder
        {
            self.collapsed_folders.remove(&f);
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
            .map(|e| {
                let matcher = &e.body.read(cx).search_session().matcher;
                (matcher.current(), matcher.len())
            })
            .unwrap_or((None, 0));
        let label = match current {
            _ if query_empty => String::new(),
            Some(ix) => format!("{} de {}", ix + 1, total),
            None => "Sin resultados".to_string(),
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
                icon_button("search-prev", IconName::ChevronUp, "Anterior")
                    .disabled(total == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_search(false, cx))),
            )
            .child(
                icon_button("search-next", IconName::ChevronDown, "Siguiente")
                    .disabled(total == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_search(true, cx))),
            )
            .child(
                icon_button("search-close", IconName::Close, "Cerrar búsqueda")
                    .on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx))),
            )
            .into_any_element()
    }

    /// Menú ⋯ con las opciones de la nota abierta.
    pub(super) fn render_note_actions(&self, u: &Unlocked, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let trashed = u.editor.as_ref().is_some_and(|e| e.trashed);
        let open_note = u.editor.as_ref().and_then(|e| u.vault.get(e.id));
        let current = open_note.and_then(|n| n.folder());
        let pinned = open_note.is_some_and(|n| n.pinned());
        let folders: Vec<(FolderId, SharedString)> = sorted_folders(&u.vault)
            .into_iter()
            .map(|f| (f.id(), f.name().to_string().into()))
            .collect();
        let trash_icon = move || Icon::new(IconName::Trash).text_color(theme.danger);

        icon_button("note-menu", IconName::Ellipsis, "Opciones de la nota")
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
                            PopupMenuItem::new("Restaurar")
                                .icon(Icon::new(IconName::Undo2))
                                .on_click(on(Self::restore_current)),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new("Borrar del todo")
                                .icon(trash_icon())
                                .danger()
                                .on_click(on(Self::delete_current_forever)),
                        );
                }
                let mut menu = menu
                    .item(if pinned {
                        PopupMenuItem::new("Dejar de fijar")
                            .icon(Icon::new(IconName::PinOff))
                            .on_click(on(Self::toggle_pin_current))
                    } else {
                        PopupMenuItem::new("Fijar arriba")
                            .icon(Icon::new(IconName::Pin))
                            .on_click(on(Self::toggle_pin_current))
                    })
                    .item(
                        PopupMenuItem::new("Adjuntar archivo…")
                            .icon(Icon::new(IconName::Paperclip))
                            .on_click(on(Self::attach_files_dialog)),
                    )
                    .item(
                        PopupMenuItem::new("Compartir…")
                            .icon(Icon::new(IconName::Share2))
                            .on_click(on(Self::open_share_panel)),
                    );
                if !folders.is_empty() {
                    let folders = folders.clone();
                    let this = this.clone();
                    menu = menu.submenu_with_icon(
                        Some(Icon::new(IconName::Folder)),
                        "Mover a",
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
                                    PopupMenuItem::new("Sin carpeta")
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
                menu.item(
                    PopupMenuItem::new("Eliminar nota")
                        .icon(trash_icon())
                        .danger()
                        .on_click(on(Self::trash_current)),
                )
            })
            .into_any_element()
    }
    pub(super) fn render_editor(&self, u: &Unlocked, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        match &u.editor {
            // Título y cuerpo son dos campos sin bordes, uno pegado al otro, para que se
            // vean como una sola hoja: la primera línea, grande y en negrita, es el título.
            // (gpui-kit no permite líneas de distinto tamaño en un mismo campo.)
            Some(editor) => div().v_flex().flex_1().h_full().child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .px_8()
                    .pb_4()
                    .when(editor.trashed, |d| {
                        let deleted = u.vault.get(editor.id).and_then(|n| n.deleted_at());
                        d.child(
                            div()
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .gap_3()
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
                                        .label("Restaurar")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.restore_current(window, cx)
                                        })),
                                ),
                        )
                    })
                    .child(
                        Input::new(&editor.title)
                            .appearance(false)
                            .h(px(48.))
                            .line_height(px(36.))
                            .text_2xl()
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .capture_key_down(cx.listener(Self::on_body_key_down))
                            .child(
                                Textarea::new(&editor.body)
                                    .appearance(false)
                                    .h(relative(1.)),
                            ),
                    )
                    .children(self.render_attachments(u, editor, cx))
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
                .child("No hay ninguna nota abierta")
                .child(
                    Button::new("new-empty")
                        .primary()
                        .label("Crear una nota")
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
        0 => "En la papelera: se borrará del todo la próxima vez que abras el baúl".into(),
        1 => "En la papelera: se borrará del todo mañana".into(),
        n => format!("En la papelera: se borrará del todo dentro de {n} días"),
    }
}

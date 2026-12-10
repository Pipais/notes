//! Barra lateral: árbol de carpetas, notas, papelera, filtro y arrastrar.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{Folder, FolderId, Note, NoteId, SortOrder, Vault};

use crate::note_search::{Query, Snippet};

use super::{NotesApp, Screen, Unlocked, icon_button};

/// Lo que se lleva al arrastrar una nota por la barra lateral.
#[derive(Clone)]
pub(super) struct DraggedNote {
    pub(super) id: NoteId,
    title: SharedString,
}

/// La etiqueta que sigue al puntero mientras se arrastra una nota.
struct DragPreview {
    title: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_3()
            .py_1()
            .max_w(px(220.))
            .truncate()
            .rounded_md()
            .text_sm()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .child(self.title.clone())
    }
}

/// Dónde se suelta una nota.
#[derive(Clone, Copy)]
pub(super) enum DropTarget {
    Folder(FolderId),
    /// Sin carpeta.
    Loose,
    Trash,
}
pub(super) struct Renaming {
    pub(super) folder: FolderId,
    pub(super) input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl NotesApp {
    /// Carpeta en la que se crean las notas nuevas: la seleccionada, si sigue existiendo.
    pub(super) fn current_folder(&self) -> Option<FolderId> {
        let Screen::Unlocked(u) = &self.screen else {
            return None;
        };
        self.selected_folder
            .filter(|&f| u.vault.folder(f).is_some())
    }
    /// Una nota soltada en una carpeta, entre las sueltas o en la papelera. Sacarla de la
    /// papelera la restaura; meterla, la elimina (se puede recuperar).
    pub(super) fn drop_note(
        &mut self,
        id: NoteId,
        target: DropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.password_change_running() {
            return;
        }
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(note) = u.vault.get(id) else {
            return;
        };
        let (folder, trashed) = (note.folder(), note.in_trash());
        let was_open = self.open_id() == Some(id);
        let done: String;
        let changed = match target {
            DropTarget::Trash => {
                if trashed {
                    return;
                }
                done = "Nota movida a la papelera".into();
                self.change_vault(done, |v| v.trash(id), cx)
            }
            DropTarget::Folder(f) => {
                if folder == Some(f) && !trashed {
                    return;
                }
                let name = u.vault.folder(f).map(|f| f.name().to_string());
                let name = name.unwrap_or_default();
                done = if trashed {
                    format!("Nota restaurada en «{name}»")
                } else {
                    format!("Nota movida a «{name}»")
                };
                self.collapsed_folders.remove(&f);
                self.change_vault(
                    done,
                    |v| {
                        v.restore(id)?;
                        v.move_note(id, Some(f))
                    },
                    cx,
                )
            }
            DropTarget::Loose => {
                if folder.is_none() && !trashed {
                    return;
                }
                done = if trashed {
                    "Nota restaurada".into()
                } else {
                    "Nota sacada de su carpeta".into()
                };
                self.change_vault(
                    done,
                    |v| {
                        v.restore(id)?;
                        v.move_note(id, None)
                    },
                    cx,
                )
            }
        };
        if !changed {
            return;
        }
        match target {
            // La nota abierta se fue a la papelera: abrir otra.
            DropTarget::Trash if was_open => self.open_first(window, cx),
            // Volver a abrirla la hace editable si venía de la papelera.
            _ if was_open && trashed => self.open_note(id, window, cx),
            _ => {}
        }
    }
    // ---------- Carpetas ----------

    fn toggle_folder(&mut self, id: FolderId, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &self.screen
            && u.renaming.as_ref().is_some_and(|r| r.folder == id)
        {
            return;
        }
        if !self.collapsed_folders.remove(&id) {
            self.collapsed_folders.insert(id);
        }
        cx.notify();
    }

    /// Selecciona una carpeta (y la despliega), o quita la selección si ya lo estaba.
    fn select_folder(&mut self, id: FolderId, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &self.screen
            && u.renaming.as_ref().is_some_and(|r| r.folder == id)
        {
            return;
        }
        if self.selected_folder == Some(id) {
            self.selected_folder = None;
        } else {
            self.selected_folder = Some(id);
            self.collapsed_folders.remove(&id);
        }
        cx.notify();
    }

    fn toggle_trash(&mut self, cx: &mut Context<Self>) {
        self.trash_open = !self.trash_open;
        cx.notify();
    }

    /// Crea una carpeta y deja su nombre listo para escribir.
    pub(super) fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut created = None;
        self.change_vault(
            "Carpeta creada",
            |v| {
                created = Some(v.add_folder("Nueva carpeta".into())?);
                Ok(())
            },
            cx,
        );
        if let Some(id) = created {
            self.selected_folder = Some(id);
            self.start_rename(id, window, cx);
        }
    }

    fn start_rename(&mut self, id: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(name) = u.vault.folder(id).map(|f| f.name().to_string()) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let subs = vec![cx.subscribe_in(
            &input,
            window,
            move |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.finish_rename(id, true, window, cx)
                }
                _ => {}
            },
        )];
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        u.renaming = Some(Renaming {
            folder: id,
            input,
            _subs: subs,
        });
        cx.notify();
    }

    /// Termina de cambiar el nombre: lo guarda si `commit` y no está vacío.
    fn finish_rename(
        &mut self,
        id: FolderId,
        commit: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        // Enter y la pérdida de foco llegan los dos: solo cuenta el primero.
        if u.renaming.as_ref().is_none_or(|r| r.folder != id) {
            return;
        }
        let renaming = u.renaming.take().expect("comprobado arriba");
        let name = renaming.input.read(cx).value().trim().to_string();
        let unchanged = u.vault.folder(id).is_some_and(|f| f.name() == name);
        if commit && !name.is_empty() && !unchanged {
            self.change_vault("Nombre cambiado", |v| v.rename_folder(id, name), cx);
        }
        cx.notify();
    }

    /// Elimina una carpeta; sus notas van a la papelera.
    fn delete_folder(&mut self, id: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let count = match &self.screen {
            Screen::Unlocked(u) => u
                .vault
                .notes()
                .iter()
                .filter(|n| n.folder() == Some(id) && !n.in_trash())
                .count(),
            Screen::Locked(_) | Screen::Closing => return,
        };
        let done = match count {
            0 => "Carpeta eliminada".to_string(),
            1 => "Carpeta eliminada; su nota está en la papelera".to_string(),
            n => format!("Carpeta eliminada; sus {n} notas están en la papelera"),
        };
        if self.change_vault(done, |v| v.delete_folder(id), cx) {
            self.collapsed_folders.remove(&id);
            if self.selected_folder == Some(id) {
                self.selected_folder = None;
            }
            // Si la nota abierta estaba en la carpeta, ahora está en la papelera.
            if let Screen::Unlocked(u) = &self.screen
                && let Some(editor) = &u.editor
                && !editor.trashed
                && u.vault.get(editor.id).is_some_and(|n| n.in_trash())
            {
                self.open_first(window, cx);
            }
        }
    }
    /// Abre la nota de abajo (`down`) o de arriba en la barra lateral, contando solo las
    /// que se ven (no las de carpetas plegadas ni las de la papelera cerrada).
    pub(super) fn step_note(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let order = self.visible_notes(u, cx);
        let current = u
            .editor
            .as_ref()
            .and_then(|e| order.iter().position(|&id| id == e.id));
        let next = match (current, down) {
            (Some(i), true) => order.get(i + 1),
            (Some(i), false) => i.checked_sub(1).and_then(|i| order.get(i)),
            (None, true) => order.first(),
            (None, false) => order.last(),
        };
        if let Some(&id) = next {
            self.open_result(id, window, cx);
        }
    }

    /// Abre una nota; si se está buscando en todas, busca también dentro de ella para
    /// resaltar dónde aparece (la primera palabra buscada).
    fn open_result(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        self.open_note(id, window, cx);
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let text = u.filter.read(cx).value();
        let Some(word) = text.split_whitespace().next().map(str::to_string) else {
            return;
        };
        let filter = u.filter.clone();
        self.open_search(window, cx);
        if let Screen::Unlocked(u) = &self.screen
            && let Some(search) = &u.search
        {
            let input = search.input.clone();
            input.update(cx, |s, cx| s.set_value(word, window, cx));
            self.run_search(cx);
        }
        // El foco vuelve a la búsqueda general, para seguir escribiendo o pasar de nota.
        filter.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Pone el foco en "Buscar en todas las notas" (desplegando la barra lateral).
    pub(super) fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_collapsed = false;
        if let Screen::Unlocked(u) = &self.screen {
            let filter = u.filter.clone();
            filter.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// Vacía la búsqueda general y vuelve el árbol.
    pub(super) fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &self.screen {
            let filter = u.filter.clone();
            if !filter.read(cx).value().is_empty() {
                filter.update(cx, |s, cx| s.set_value("", window, cx));
                cx.notify();
            }
        }
    }

    /// Las notas en el orden en que se ven en la barra lateral (el mismo que `render_tree`).
    fn visible_notes(&self, u: &Unlocked, cx: &App) -> Vec<NoteId> {
        if let Some(query) = filter_query(u, cx) {
            let (found, trashed) = search_notes(u, &query);
            return found.iter().chain(&trashed).map(|n| n.id()).collect();
        }
        let mut order = Vec::new();
        for folder in sorted_folders(&u.vault) {
            let id = folder.id();
            if !self.collapsed_folders.contains(&id) {
                order.extend(
                    sorted_notes(&u.vault, |n| !n.in_trash() && n.folder() == Some(id))
                        .iter()
                        .map(|n| n.id()),
                );
            }
        }
        order.extend(
            sorted_notes(&u.vault, |n| !n.in_trash() && n.folder().is_none())
                .iter()
                .map(|n| n.id()),
        );
        if self.trash_open {
            let mut trashed = sorted_notes(&u.vault, |n| n.in_trash());
            trashed.sort_by_key(|n| std::cmp::Reverse(n.deleted_at()));
            order.extend(trashed.iter().map(|n| n.id()));
        }
        order
    }
    // ---------- Árbol de la barra lateral ----------

    /// Carpetas (desplegables) con sus notas, luego las notas sueltas y al final la
    /// papelera.
    pub(super) fn render_tree(&self, u: &Unlocked, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut ix = 0;
        for (fix, folder) in sorted_folders(&u.vault).into_iter().enumerate() {
            let id = folder.id();
            let notes = sorted_notes(&u.vault, |n| !n.in_trash() && n.folder() == Some(id));
            let open = !self.collapsed_folders.contains(&id);
            rows.push(self.render_folder_row(u, folder, fix, notes.len(), open, cx));
            if open {
                for note in notes {
                    rows.push(self.render_note_row(u, note, ix, true, cx));
                    ix += 1;
                }
            }
        }
        for note in sorted_notes(&u.vault, |n| !n.in_trash() && n.folder().is_none()) {
            rows.push(self.render_note_row(u, note, ix, false, cx));
            ix += 1;
        }
        let mut trashed = sorted_notes(&u.vault, |n| n.in_trash());
        trashed.sort_by_key(|n| std::cmp::Reverse(n.deleted_at()));
        rows.push(self.render_trash_row(trashed.len(), cx));
        if self.trash_open {
            for note in trashed {
                rows.push(self.render_note_row(u, note, ix, true, cx));
                ix += 1;
            }
        }
        rows
    }

    /// Resultados de buscar en todas las notas: las que coinciden y, aparte, las de la
    /// papelera.
    pub(super) fn render_results(
        &self,
        u: &Unlocked,
        query: &Query,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let (found, trashed) = search_notes(u, query);
        let total = found.len() + trashed.len();
        let mut rows = Vec::new();
        let summary = match total {
            0 => "Ninguna nota coincide".to_string(),
            1 => "1 nota".to_string(),
            n => format!("{n} notas"),
        };
        rows.push(
            div()
                .px_3()
                .py_1()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(summary)
                .into_any_element(),
        );
        for (ix, note) in found.iter().chain(&trashed).enumerate() {
            rows.push(self.render_result_row(u, note, query, ix, cx));
        }
        rows
    }

    fn render_result_row(
        &self,
        u: &Unlocked,
        note: &Note,
        query: &Query,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = note.id();
        let open = u.editor.as_ref().is_some_and(|e| e.id == id);
        let title = if note.title().trim().is_empty() {
            "Sin título".to_string()
        } else {
            note.title().to_string()
        };
        let place = if note.in_trash() {
            Some("En la papelera".to_string())
        } else {
            note.folder()
                .and_then(|f| u.vault.folder(f))
                .map(|f| f.name().to_string())
        };
        let snippet = query.snippet(note.body()).map(
            |Snippet {
                 before,
                 matched,
                 after,
             }| {
                let start = before.len();
                let end = start + matched.len();
                let highlight = HighlightStyle {
                    color: Some(theme.foreground),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                };
                StyledText::new(format!("{before}{matched}{after}"))
                    .with_highlights((start < end).then_some((start..end, highlight)))
            },
        );
        div()
            .id(("result", ix))
            .v_flex()
            .gap_0p5()
            .py_1p5()
            .px_3()
            .rounded_md()
            .when(open, |d| d.bg(theme.sidebar_accent))
            .hover(|s| s.bg(theme.sidebar_accent))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.selected_folder = None;
                this.open_result(id, window, cx)
            }))
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .text_sm()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_color(if note.in_trash() {
                                theme.muted_foreground
                            } else {
                                theme.sidebar_foreground
                            })
                            .child(title),
                    )
                    .children(place.map(|p| {
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("· {p}"))
                    })),
            )
            .children(snippet.map(|text| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .line_clamp(2)
                    .child(text)
            }))
            .into_any_element()
    }

    fn render_note_row(
        &self,
        u: &Unlocked,
        note: &Note,
        ix: usize,
        indent: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = note.id();
        let editor = u.editor.as_ref().filter(|e| e.id == id);
        // El título en edición puede ir por delante de lo guardado.
        let title = match editor {
            Some(e) => e.title.read(cx).value().to_string(),
            None => note.title().to_string(),
        };
        let (title, color) = if title.trim().is_empty() {
            ("Sin título".to_string(), theme.muted_foreground)
        } else if note.in_trash() {
            (title, theme.muted_foreground)
        } else {
            (title, theme.sidebar_foreground)
        };
        let accent = theme.sidebar_accent;
        let place = if note.in_trash() {
            DropTarget::Trash
        } else {
            match note.folder() {
                Some(f) => DropTarget::Folder(f),
                None => DropTarget::Loose,
            }
        };
        div()
            .id(("note", ix))
            .v_flex()
            .py_1p5()
            .pr_3()
            .when(indent, |d| d.pl(px(38.)))
            .when(!indent, |d| d.pl_3())
            .rounded_md()
            .text_sm()
            .text_color(color)
            .min_w_0()
            .when(editor.is_some(), |d| d.bg(theme.sidebar_accent))
            .hover(|s| s.bg(theme.sidebar_accent))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.selected_folder = None;
                this.open_note(id, window, cx)
            }))
            // Arrastrar la nota; y soltar otra encima la lleva a donde está esta.
            .on_drag(
                DraggedNote {
                    id,
                    title: title.clone().into(),
                },
                |dragged, _, _, cx| {
                    cx.new(|_| DragPreview {
                        title: dragged.title.clone(),
                    })
                },
            )
            .drag_over::<DraggedNote>(move |s, _, _, _| s.bg(accent))
            .on_drop(cx.listener(move |this, dragged: &DraggedNote, window, cx| {
                this.drop_note(dragged.id, place, window, cx)
            }))
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .items_center()
                    .min_w_0()
                    .when(note.pinned(), |d| {
                        d.child(
                            Icon::new(IconName::Pin)
                                .xsmall()
                                .text_color(theme.muted_foreground),
                        )
                    })
                    .child(div().truncate().child(title)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(crate::dates::relative(note.updated())),
            )
            .into_any_element()
    }

    fn render_folder_row(
        &self,
        u: &Unlocked,
        folder: &Folder,
        fix: usize,
        count: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let danger = theme.danger;
        let id = folder.id();
        let group: SharedString = format!("folder-{fix}").into();
        let renaming = u.renaming.as_ref().filter(|r| r.folder == id);
        let selected = self.selected_folder == Some(id);
        let name = match renaming {
            Some(r) => div()
                .flex_1()
                .child(Input::new(&r.input).small())
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(folder.name().to_string())
                .into_any_element(),
        };
        let this = cx.entity().downgrade();
        let menu = icon_button(
            ("folder-menu", fix),
            IconName::Ellipsis,
            "Opciones de la carpeta",
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let on = |f: fn(&mut NotesApp, FolderId, &mut Window, &mut Context<NotesApp>)| {
                let this = this.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| f(this, id, window, cx)).ok();
                }
            };
            menu.item(
                PopupMenuItem::new("Nueva nota aquí")
                    .icon(Icon::new(IconName::SquarePen))
                    .on_click(on(|this, id, window, cx| {
                        this.new_note(Some(id), window, cx)
                    })),
            )
            .item(PopupMenuItem::new("Cambiar nombre").on_click(on(Self::start_rename)))
            .separator()
            .item(
                PopupMenuItem::new("Eliminar carpeta")
                    .icon(Icon::new(IconName::Trash).text_color(danger))
                    .danger()
                    .on_click(on(Self::delete_folder)),
            )
        });

        let accent = theme.sidebar_accent;
        div()
            .id(("folder", fix))
            .group(group.clone())
            .h_flex()
            .items_center()
            .gap_1p5()
            .h(px(32.))
            .pl_2()
            .pr_1()
            .rounded_md()
            .text_sm()
            .text_color(theme.sidebar_foreground)
            .hover(|s| s.bg(theme.sidebar_accent))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme.sidebar_accent))
            .on_click(cx.listener(move |this, _, _, cx| this.select_folder(id, cx)))
            .drag_over::<DraggedNote>(move |s, _, _, _| s.bg(accent))
            .on_drop(cx.listener(move |this, dragged: &DraggedNote, window, cx| {
                this.drop_note(dragged.id, DropTarget::Folder(id), window, cx)
            }))
            .when(renaming.is_some(), |d| {
                d.on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        this.finish_rename(id, false, window, cx);
                    }
                }))
            })
            .child(
                // La flecha solo pliega y despliega; no cambia la selección.
                div()
                    .id(("folder-chevron", fix))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_folder(id, cx)))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .small()
                        .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                Icon::new(if selected {
                    IconName::FolderOpen
                } else {
                    IconName::Folder
                })
                .small()
                .text_color(if selected {
                    theme.sidebar_foreground
                } else {
                    theme.muted_foreground
                }),
            )
            .child(name)
            .when(renaming.is_none(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .group_hover(group.clone(), |s| s.invisible())
                        .child(count.to_string()),
                )
                .child(
                    // El ⋯ solo se ve al pasar el ratón, pero es transparente y no invisible:
                    // así se puede pulsar también con el teclado o VoiceOver. Su clic no
                    // pliega la carpeta.
                    div()
                        .opacity(0.)
                        .group_hover(group, |s| s.opacity(1.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(menu),
                )
            })
            .into_any_element()
    }

    fn render_trash_row(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let danger = theme.danger;
        let this = cx.entity().downgrade();
        let menu = icon_button("trash-menu", IconName::Ellipsis, "Opciones de la papelera")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let this = this.clone();
                menu.item(
                    PopupMenuItem::new("Vaciar papelera")
                        .icon(Icon::new(IconName::Trash).text_color(danger))
                        .danger()
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| this.empty_trash(window, cx))
                                .ok();
                        }),
                )
            });
        let accent = theme.sidebar_accent;
        div()
            .id("trash-row")
            .group("trash-row")
            .drag_over::<DraggedNote>(move |s, _, _, _| s.bg(accent))
            .on_drop(cx.listener(|this, dragged: &DraggedNote, window, cx| {
                this.drop_note(dragged.id, DropTarget::Trash, window, cx)
            }))
            .h_flex()
            .items_center()
            .gap_1p5()
            .h(px(32.))
            .mt_2()
            .pl_2()
            .pr_1()
            .rounded_md()
            .text_sm()
            .text_color(theme.sidebar_foreground)
            .hover(|s| s.bg(theme.sidebar_accent))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.toggle_trash(cx)))
            .child(
                Icon::new(if self.trash_open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .small()
                .text_color(theme.muted_foreground),
            )
            .child(
                Icon::new(IconName::Trash)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(div().flex_1().child("Papelera"))
            .when(count > 0, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .group_hover("trash-row", |s| s.invisible())
                        .child(count.to_string()),
                )
                .child(
                    div()
                        .opacity(0.)
                        .group_hover("trash-row", |s| s.opacity(1.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(menu),
                )
            })
            .into_any_element()
    }
}

/// Notas que cumplen `keep`: las fijadas primero y luego según el orden del baúl.
pub(super) fn sorted_notes(vault: &Vault, keep: impl Fn(&Note) -> bool) -> Vec<&Note> {
    let mut v: Vec<&Note> = vault.notes().iter().filter(|n| keep(n)).collect();
    match vault.sort_order() {
        SortOrder::Modified => {
            v.sort_by_key(|n| std::cmp::Reverse((n.pinned(), n.updated(), n.created(), n.id())))
        }
        SortOrder::Created => {
            v.sort_by_key(|n| std::cmp::Reverse((n.pinned(), n.created(), n.id())))
        }
        // De la A a la Z sin distinguir mayúsculas; las que no tienen título, al final.
        SortOrder::Title => v.sort_by_cached_key(|n| {
            (
                !n.pinned(),
                n.title().trim().is_empty(),
                n.title().to_lowercase(),
                n.id(),
            )
        }),
    }
    v
}

pub(super) fn sort_label(sort: SortOrder) -> &'static str {
    match sort {
        SortOrder::Modified => "Última modificación",
        SortOrder::Created => "Fecha de creación",
        SortOrder::Title => "Título",
    }
}
/// Lo que hay escrito en "Buscar en todas las notas", si hay algo.
pub(super) fn filter_query(u: &Unlocked, cx: &App) -> Option<Query> {
    Query::new(&u.filter.read(cx).value())
}

/// Notas que coinciden con la búsqueda: las normales (de más reciente a más antigua) y,
/// aparte, las de la papelera (la última eliminada primero).
pub(super) fn search_notes<'a>(u: &'a Unlocked, query: &Query) -> (Vec<&'a Note>, Vec<&'a Note>) {
    let hit = |n: &Note| query.matches(n.title(), n.body());
    let found = sorted_notes(&u.vault, |n| !n.in_trash() && hit(n));
    let mut trashed = sorted_notes(&u.vault, |n| n.in_trash() && hit(n));
    trashed.sort_by_key(|n| std::cmp::Reverse(n.deleted_at()));
    (found, trashed)
}

/// Carpetas por orden alfabético.
pub(super) fn sorted_folders(vault: &Vault) -> Vec<&Folder> {
    let mut v: Vec<&Folder> = vault.folders().iter().collect();
    v.sort_by_cached_key(|f| f.name().to_lowercase());
    v
}

/// La nota más reciente que no está en la papelera.
pub(super) fn first_note(vault: &Vault) -> Option<NoteId> {
    sorted_notes(vault, |n| !n.in_trash())
        .first()
        .map(|n| n.id())
}

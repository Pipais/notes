//! Adjuntos de la nota abierta: añadir, guardar copia, quitar y visor de imágenes.

use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::*;
use notes_core::{AttachmentId, MAX_ATTACHMENT_BYTES, NoteId, Vault, Zeroizing};

use crate::attachments::PastePayload;
use crate::i18n::{self, tr};
use crate::trf;

use super::editor::Editor;
use super::{NotesApp, Screen, Unlocked, icon_button};

impl NotesApp {
    /// Elige archivos para adjuntarlos a la nota abierta.
    pub(super) fn attach_files_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("Adjuntar", "Attach").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.attach_files(paths, window, cx))
                .ok();
        })
        .detach();
    }

    /// Atiende `⌘V` / `Ctrl+V` sobre la nota abierta: si el portapapeles contiene una imagen
    /// (en memoria o como archivo de imagen copiado del gestor), la adjunta cifrada sin
    /// escribir temporales en disco; si contiene texto y el editor tiene el foco, lo pega
    /// directamente para leer el portapapeles una sola vez.
    ///
    /// Devuelve `true` si la pulsación ya quedó atendida.
    pub(super) fn try_paste_into_note(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.password_change_running() {
            return false;
        }
        let Screen::Unlocked(u) = &self.screen else {
            return false;
        };
        let busy = self.about.is_some()
            || u.password_form.is_some()
            || u.shortcuts_panel.is_some()
            || u.vault_panel.is_some()
            || u.import_panel.is_some()
            || u.share_panel.is_some()
            || u.viewer.is_some();
        if busy {
            return false;
        }
        let Some(editor) = &u.editor else {
            return false;
        };
        let aux_focused = [
            u.search.as_ref().map(|s| &s.input),
            u.renaming.as_ref().map(|r| &r.input),
            Some(&u.filter),
        ]
        .into_iter()
        .flatten()
        .any(|input| input.read(cx).focus_handle(cx).is_focused(window));
        if aux_focused {
            return false;
        }
        let doc = editor.doc.clone();
        let trashed = editor.trashed;
        let doc_focused = doc.read(cx).focus_handle(cx).is_focused(window);

        let payload = cx
            .read_from_clipboard()
            .map(crate::attachments::classify_clipboard)
            .unwrap_or(PastePayload::Empty);

        #[cfg(target_os = "macos")]
        let payload = match payload {
            PastePayload::Empty => match crate::clipboard::read_image() {
                crate::clipboard::ReadImage::Found { format, bytes } => {
                    PastePayload::Image { format, bytes }
                }
                crate::clipboard::ReadImage::None => PastePayload::Empty,
                crate::clipboard::ReadImage::TooLarge(len) => {
                    if let Screen::Unlocked(u) = &mut self.screen {
                        u.status = if trashed {
                            restore_to_attach_images().into()
                        } else {
                            image_too_large_message(len).into()
                        };
                        cx.notify();
                    }
                    return true;
                }
            },
            other => other,
        };

        match payload {
            PastePayload::ImagePaths(paths) => {
                self.attach_files(paths, window, cx);
                true
            }
            PastePayload::Image { format, bytes } => {
                self.attach_pasted_image(format, bytes, cx);
                true
            }
            PastePayload::UnsupportedImage => {
                if !trashed && let Screen::Unlocked(u) = &mut self.screen {
                    u.status = tr(
                        "Formato de imagen del portapapeles no compatible",
                        "Unsupported clipboard image format",
                    )
                    .into();
                    cx.notify();
                }
                true
            }
            PastePayload::Text(text) => {
                if doc_focused {
                    doc.update(cx, |d, cx| d.paste_text(&text, window, cx));
                    true
                } else {
                    false
                }
            }
            PastePayload::Empty => false,
        }
    }

    /// Cifra y adjunta a la nota abierta una imagen leída del portapapeles directamente en
    /// memoria (`Zeroizing`), sin escribir ningún archivo sin cifrar en el disco.
    fn attach_pasted_image(
        &mut self,
        format: ImageFormat,
        bytes: Zeroizing<Vec<u8>>,
        cx: &mut Context<Self>,
    ) {
        if self.password_change_running() || bytes.is_empty() {
            return;
        }
        self.flush(cx);
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(editor) = &u.editor else {
            return;
        };
        if editor.trashed {
            u.status = restore_to_attach_images().into();
            cx.notify();
            return;
        }
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            u.status = image_too_large_message(bytes.len()).into();
            cx.notify();
            return;
        }
        let note = editor.id;
        let existing: Vec<String> = u
            .vault
            .get(note)
            .map(|n| {
                n.attachments()
                    .iter()
                    .map(|a| a.name().to_string())
                    .collect()
            })
            .unwrap_or_default();
        let existing_refs: Vec<&str> = existing.iter().map(String::as_str).collect();
        let name = crate::attachments::pasted_image_name(format, &existing_refs);
        let result = u
            .vault
            .add_attachment(note, name, &bytes)
            .and_then(|_| u.vault.save());
        drop(bytes);
        u.status = match result {
            Ok(()) => tr("Imagen pegada y cifrada", "Image pasted and encrypted").into(),
            Err(e) => {
                let e = i18n::vault_error(&e);
                trf!(
                    "Error al adjuntar la imagen: {e}",
                    "Error attaching the image: {e}"
                )
                .into()
            }
        };
        self.reload_images();
        cx.notify();
    }

    /// Adjunta archivos a la nota abierta (desde el diálogo o arrastrados del Finder).
    pub(super) fn attach_files(
        &mut self,
        paths: Vec<PathBuf>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(editor) = &u.editor else {
            return;
        };
        if editor.trashed {
            u.status = tr(
                "Restaura la nota para adjuntarle archivos",
                "Restore the note to attach files to it",
            )
            .into();
            cx.notify();
            return;
        }
        let note = editor.id;
        let mut added = 0;
        let mut problems = Vec::new();
        for path in &paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| tr("archivo", "file").into());
            let result = crate::attachments::read_for_attaching(path).and_then(|data| {
                u.vault
                    .add_attachment(note, name.clone(), &data)
                    .map_err(|e| i18n::vault_error(&e))
            });
            match result {
                Ok(_) => added += 1,
                Err(e) => problems.push(format!("{name}: {e}")),
            }
        }
        let saved = if added > 0 { u.vault.save() } else { Ok(()) };
        u.status = match (saved, problems.is_empty()) {
            (Err(e), _) => {
                let e = i18n::vault_error(&e);
                trf!("Error al guardar: {e}", "Error saving: {e}").into()
            }
            (Ok(()), true) if added == 1 => tr("Archivo adjuntado", "File attached").into(),
            (Ok(()), true) => trf!("{added} archivos adjuntados", "{added} files attached").into(),
            (Ok(()), false) => {
                let problems = problems.join("; ");
                trf!(
                    "Adjuntados {added}; no se pudo con {problems}",
                    "Attached {added}; could not attach {problems}"
                )
                .into()
            }
        };
        self.reload_images();
        cx.notify();
    }

    /// Vuelve a descifrar las imágenes de la nota abierta (tras añadir o quitar).
    pub(super) fn reload_images(&mut self) {
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(editor) = &mut u.editor
        {
            editor.images = load_images(&u.vault, editor.id);
        }
    }

    fn remove_attachment(&mut self, note: NoteId, id: AttachmentId, cx: &mut Context<Self>) {
        if self.change_vault(
            tr("Adjunto quitado", "Attachment removed"),
            |v| v.remove_attachment(note, id),
            cx,
        ) {
            if let Screen::Unlocked(u) = &mut self.screen
                && u.viewer == Some((note, id))
            {
                u.viewer = None;
            }
            self.reload_images();
            cx.notify();
        }
    }

    /// Guarda una copia sin cifrar de un adjunto donde elija el usuario.
    fn save_attachment_copy(
        &mut self,
        note: NoteId,
        id: AttachmentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(name) = u
            .vault
            .get(note)
            .and_then(|n| n.attachments().iter().find(|a| a.id() == id))
            .map(|a| a.name().to_string())
        else {
            return;
        };
        let answer = cx.prompt_for_new_path(&Self::export_dir(), Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = answer.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.finish_save_attachment(note, id, &dest, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_save_attachment(
        &mut self,
        note: NoteId,
        id: AttachmentId,
        dest: &FsPath,
        cx: &mut Context<Self>,
    ) {
        // Si entretanto se bloqueó, no se escribe nada.
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let result = u
            .vault
            .read_attachment(note, id)
            .map_err(|e| i18n::vault_error(&e))
            .and_then(|data| {
                crate::attachments::write_plain_copy(dest, &data).map_err(|e| e.to_string())
            });
        u.status = match result {
            Ok(()) => {
                let dest = dest.display();
                trf!(
                    "Copia sin cifrar guardada en {dest}. Bórrala cuando ya no la necesites.",
                    "Unencrypted copy saved to {dest}. Delete it when you no longer need it."
                )
                .into()
            }
            Err(e) => trf!(
                "No se pudo guardar la copia: {e}",
                "Could not save the copy: {e}"
            )
            .into(),
        };
        cx.notify();
    }

    fn open_viewer(&mut self, note: NoteId, id: AttachmentId, cx: &mut Context<Self>) {
        self.about = None;
        if let Screen::Unlocked(u) = &mut self.screen {
            u.password_form = None;
            u.shortcuts_panel = None;
            u.vault_panel = None;
            u.import_panel = None;
            u.share_panel = None;
            u.viewer = Some((note, id));
            cx.notify();
        }
    }

    pub(super) fn close_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen {
            u.viewer = None;
            if let Some(editor) = &u.editor {
                editor.doc.update(cx, |d, cx| d.focus(window, cx));
            }
            cx.notify();
        }
    }
    /// Franja de adjuntos bajo la nota: una ficha por adjunto, con miniatura si es imagen.
    pub(super) fn render_attachments(
        &self,
        u: &Unlocked,
        editor: &Editor,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let note = u.vault.get(editor.id)?;
        if note.attachments().is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let danger = theme.danger;
        let note_id = editor.id;
        let trashed = editor.trashed;
        let chips = note.attachments().iter().enumerate().map(|(ix, a)| {
            let id = a.id();
            let this = cx.entity().downgrade();
            let menu = icon_button(
                ("att-menu", ix),
                IconName::Ellipsis,
                tr("Opciones del adjunto", "Attachment options"),
            )
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                let for_save = this.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new(save_plain_copy())
                        .icon(Icon::new(IconName::HardDrive))
                        .on_click(move |_, window, cx| {
                            for_save
                                .update(cx, |this, cx| {
                                    this.save_attachment_copy(note_id, id, window, cx)
                                })
                                .ok();
                        }),
                );
                if !trashed {
                    let for_remove = this.clone();
                    menu = menu.separator().item(
                        PopupMenuItem::new(tr("Quitar", "Remove"))
                            .icon(Icon::new(IconName::Trash).text_color(danger))
                            .danger()
                            .on_click(move |_, _, cx| {
                                for_remove
                                    .update(cx, |this, cx| this.remove_attachment(note_id, id, cx))
                                    .ok();
                            }),
                    );
                }
                menu
            });
            let preview = match editor.images.get(&id) {
                Some(image) => div()
                    .id(("att-preview", ix))
                    .size(px(48.))
                    .flex_none()
                    .rounded_md()
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.open_viewer(note_id, id, cx)))
                    .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                    .into_any_element(),
                None => div()
                    .size(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .bg(theme.muted)
                    .child(Icon::new(IconName::File).text_color(theme.muted_foreground))
                    .into_any_element(),
            };
            div()
                .h_flex()
                .gap_2()
                .items_center()
                .p_1p5()
                .pr_1()
                .w(px(230.))
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .child(preview)
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().truncate().child(a.name().to_string()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(crate::attachments::human_size(a.size())),
                        ),
                )
                .child(menu)
        });
        Some(
            div()
                .v_flex()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(trf!(
                            "Adjuntos ({})",
                            "Attachments ({})",
                            note.attachments().len()
                        )),
                )
                .child(div().flex().flex_wrap().gap_2().children(chips))
                .into_any_element(),
        )
    }

    /// Una imagen adjunta en grande, dentro de la app.
    pub(super) fn render_viewer(
        &self,
        u: &Unlocked,
        note: NoteId,
        id: AttachmentId,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let attachment = u
            .vault
            .get(note)
            .and_then(|n| n.attachments().iter().find(|a| a.id() == id));
        let image = u
            .editor
            .as_ref()
            .filter(|e| e.id == note)
            .and_then(|e| e.images.get(&id))
            .cloned();
        let (name, size) = attachment
            .map(|a| {
                (
                    a.name().to_string(),
                    crate::attachments::human_size(a.size()),
                )
            })
            .unwrap_or_default();
        div()
            .v_flex()
            .flex_1()
            .h_full()
            .min_h_0()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_viewer(window, cx);
                }
            }))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .px_6()
                    .py_2()
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(size),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                Button::new("viewer-save")
                                    .tab_stop(false)
                                    .small()
                                    .outline()
                                    .label(save_plain_copy())
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.save_attachment_copy(note, id, window, cx)
                                    })),
                            )
                            .child(
                                icon_button("viewer-close", IconName::Close, tr("Cerrar", "Close"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_viewer(window, cx)
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(
                        image.map(|image| img(image).size_full().object_fit(ObjectFit::Contain)),
                    ),
            )
    }
}

fn image_too_large_message(len: usize) -> String {
    let max = crate::attachments::human_size(MAX_ATTACHMENT_BYTES as u64);
    let size = crate::attachments::human_size(len as u64);
    trf!(
        "La imagen pasa de {max} (tiene {size})",
        "The image is over {max} (it has {size})"
    )
}

fn restore_to_attach_images() -> &'static str {
    tr(
        "Restaura la nota para adjuntarle imágenes",
        "Restore the note to attach images to it",
    )
}

fn save_plain_copy() -> &'static str {
    tr("Guardar una copia sin cifrar…", "Save an unencrypted copy…")
}

/// Descifra en memoria las imágenes adjuntas de una nota, para pintarlas.
pub(super) fn load_images(vault: &Vault, note: NoteId) -> HashMap<AttachmentId, Arc<Image>> {
    let Some(n) = vault.get(note) else {
        return HashMap::new();
    };
    n.attachments()
        .iter()
        .filter_map(|a| {
            let format = crate::attachments::image_format(a.name())?;
            let mut data = vault.read_attachment(note, a.id()).ok()?;
            // Se mueve el búfer a GPUI sin copiarlo (no se puede borrar de memoria después;
            // ver attachments.rs).
            let bytes = std::mem::take(&mut *data);
            Some((a.id(), Arc::new(Image::from_bytes(format, bytes))))
        })
        .collect()
}

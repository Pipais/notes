//! Importar notas desde archivos de texto/Markdown o carpetas y mostrar el resumen.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::*;

use notes_core::FolderId;

use super::{NotesApp, Screen, centered_panel};
use crate::i18n::{self, tr};
use crate::import::DirFolder;
use crate::trf;

pub(super) struct ImportPanel {
    /// Notas importadas.
    pub(super) imported: usize,
    /// Carpetas del baúl creadas para las carpetas elegidas ("Recetas › Postres").
    pub(super) folders: Vec<String>,
    /// Archivos que no se importaron, con el motivo.
    pub(super) skipped: Vec<(PathBuf, String)>,
    /// Lo que se eligió, para enseñarlo en el gestor de archivos.
    pub(super) sources: Vec<PathBuf>,
}

impl NotesApp {
    /// Elige archivos de texto o Markdown, o carpetas, y los añade como notas.
    pub(super) fn import_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some(tr("Importar", "Import").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                this.finish_import_notes(paths, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_import_notes(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Si entretanto se bloqueó, no se importa nada.
        if !matches!(self.screen, Screen::Unlocked(_)) {
            return;
        }
        self.flush(cx);
        self.clear_filter(window, cx);
        let target = self.current_folder();
        let plan = crate::import::plan(&paths);
        let mut skipped = plan.skipped.clone();
        let mut imported = 0;
        let mut folders = Vec::new();
        let mut first = None;
        let mut error = None;
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        // Cada carpeta del disco, una vez: la elegida va dentro de la carpeta elegida en
        // la barra lateral (o en el primer nivel) y sus subcarpetas, dentro de ella.
        let mut created: HashMap<PathBuf, FolderId> = HashMap::new();
        'groups: for group in &plan.groups {
            let mut folder = target;
            let mut path = String::new();
            for DirFolder { dir, name } in &group.folders {
                path = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path} › {name}")
                };
                if let Some(id) = created.get(dir) {
                    folder = Some(*id);
                    continue;
                }
                match u.vault.add_folder(name.clone(), folder) {
                    Ok(id) => {
                        created.insert(dir.clone(), id);
                        folders.push(path.clone());
                        folder = Some(id);
                    }
                    Err(e) => {
                        error = Some(i18n::vault_error(&e));
                        break 'groups;
                    }
                }
            }
            for file in &group.files {
                match crate::import::read(file) {
                    Ok(note) => {
                        let added = u.vault.add(note.title, note.body).and_then(|id| {
                            u.vault.move_note(id, folder)?;
                            Ok(id)
                        });
                        match added {
                            Ok(id) => {
                                imported += 1;
                                first.get_or_insert(id);
                            }
                            Err(e) => skipped.push((file.clone(), i18n::vault_error(&e))),
                        }
                    }
                    Err(reason) => skipped.push((file.clone(), reason)),
                }
            }
        }
        if let Err(e) = u.vault.save() {
            error = Some(i18n::vault_error(&e));
        }
        u.status = match error {
            Some(e) => trf!("Error al importar: {e}", "Import error: {e}").into(),
            None => trf!("Importadas {imported} notas", "Imported {imported} notes").into(),
        };
        if let Some(id) = first {
            self.open_note(id, window, cx);
        }
        self.about = None;
        if let Screen::Unlocked(u) = &mut self.screen {
            u.import_panel = Some(ImportPanel {
                imported,
                folders,
                skipped,
                sources: paths,
            });
        }
        cx.notify();
    }

    fn close_import_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        if let Some(editor) = &u.editor {
            editor.doc.update(cx, |d, cx| d.focus(window, cx));
        }
        cx.notify();
    }
    pub(super) fn render_import_panel(&self, panel: &ImportPanel, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let summary = match panel.imported {
            0 => tr(
                "No se ha importado ninguna nota.",
                "No notes were imported.",
            )
            .to_string(),
            1 => tr("Se ha importado 1 nota.", "1 note was imported.").to_string(),
            n => trf!("Se han importado {n} notas.", "{n} notes were imported."),
        };
        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(460.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Importar notas", "Import notes")),
            )
            .child(div().text_sm().child(summary));
        if !panel.folders.is_empty() {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(trf!(
                        "Carpetas nuevas: {}.",
                        "New folders: {}.",
                        panel.folders.join(", ")
                    )),
            );
        }
        if !panel.skipped.is_empty() {
            let shown = panel.skipped.iter().take(8).map(|(path, reason)| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{name}: {reason}"))
            });
            card = card
                .child(
                    div()
                        .text_sm()
                        .child(tr("No se han importado:", "Not imported:")),
                )
                .child(div().v_flex().gap_1().children(shown));
            if panel.skipped.len() > 8 {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(trf!(
                            "… y {} más.",
                            "… and {} more.",
                            panel.skipped.len() - 8
                        )),
                );
            }
        }
        if panel.imported > 0 {
            card = card.child(
                div()
                    .v_flex()
                    .gap_2()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.warning)
                    .child(div().text_sm().child(tr(
                        "Los archivos originales siguen sin cifrar en el disco, donde cualquier \
                         programa puede leerlos. Las notas ya están en el baúl: si no los \
                         necesitas, bórralos (y vacía la Papelera).",
                        "The original files are still unencrypted on disk, where any program \
                         can read them. The notes are already in the vault: if you don't need \
                         them, delete them (and empty the Trash).",
                    )))
                    .child({
                        let first = panel.sources.first().cloned();
                        div().h_flex().child(
                            Button::new("reveal-sources")
                                .tab_stop(false)
                                .outline()
                                .label(if cfg!(target_os = "macos") {
                                    tr(
                                        "Mostrar los originales en el Finder",
                                        "Show the originals in Finder",
                                    )
                                } else {
                                    tr(
                                        "Mostrar los originales en el gestor de archivos",
                                        "Show the originals in the file manager",
                                    )
                                })
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    if let Some(path) = &first {
                                        cx.reveal_path(path);
                                    }
                                })),
                        )
                    }),
            );
        }
        card = card.child(
            div().h_flex().justify_end().child(
                Button::new("close-import")
                    .tab_stop(false)
                    .primary()
                    .label(tr("Listo", "Done"))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_import_panel(window, cx)),
                    ),
            ),
        );
        centered_panel("import-panel", card).on_key_down(cx.listener(
            |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_import_panel(window, cx);
                }
            },
        ))
    }
}

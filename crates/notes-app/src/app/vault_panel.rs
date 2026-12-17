//! Panel del baúl: cambiar el nombre, guardar copia cifrada o eliminarlo.

use std::path::Path as FsPath;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::*;
use notes_core::Vault;

use crate::vaults;

use super::{NotesApp, Screen, centered_panel, today};

pub(super) struct VaultPanel {
    pub(super) name: Entity<InputState>,
    /// Hay que escribir aquí el nombre del baúl para poder eliminarlo.
    pub(super) confirm: Entity<InputState>,
    /// Resultado del último cambio, y si fue un error.
    pub(super) message: Option<(SharedString, bool)>,
    _subs: Vec<Subscription>,
}

impl NotesApp {
    pub(super) fn open_vault_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        let current = self.current.clone();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Nombre del baúl")
                .default_value(current.clone())
        });
        let confirm =
            cx.new(|cx| InputState::new(window, cx).placeholder(format!("Escribe «{current}»")));
        let subs = vec![
            cx.subscribe_in(&name, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.rename_vault(window, cx);
                }
            }),
            cx.subscribe_in(&confirm, window, |this, _, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::PressEnter { .. } => this.delete_vault(window, cx),
                    // Para activar el botón de eliminar en cuanto el nombre coincide.
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            }),
        ];
        name.update(cx, |s, cx| s.focus(window, cx));
        self.about = None;
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.password_form = None;
        u.shortcuts_panel = None;
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        u.search = None;
        u.vault_panel = Some(VaultPanel {
            name,
            confirm,
            message: None,
            _subs: subs,
        });
        cx.notify();
    }

    fn close_vault_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.vault_panel = None;
        if let Some(editor) = &u.editor {
            editor.doc.update(cx, |d, cx| d.focus(window, cx));
        }
        cx.notify();
    }

    /// Cambia el nombre del baúl abierto: su archivo y su copia `.bak` (ver
    /// `Vault::move_to`). El contenido no cambia.
    fn rename_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(panel) = &mut u.vault_panel else {
            return;
        };
        let typed = panel.name.read(cx).value().to_string();
        if typed.trim() == self.current {
            return;
        }
        let result = self
            .vaults
            .validate_new_name(&typed)
            .map_err(String::from)
            .and_then(|new| {
                u.vault
                    .move_to(self.vaults.path(&new))
                    .map(|()| new)
                    .map_err(|e| format!("No se pudo cambiar el nombre: {e}"))
            });
        panel.message = Some(match result {
            Ok(new) => {
                let _ = self.vaults.remember(&new);
                let old = std::mem::replace(&mut self.current, new.clone());
                panel.confirm.update(cx, |s, cx| {
                    s.set_placeholder(format!("Escribe «{new}»"), window, cx)
                });
                (format!("«{old}» ahora se llama «{new}».").into(), false)
            }
            Err(e) => (e.into(), true),
        });
        cx.notify();
    }

    /// Elimina el baúl abierto: lo bloquea y manda su archivo y su `.bak` a la Papelera
    /// del sistema, cifrados. Hace falta haber escrito su nombre (y, por el filtro de entrada
    /// sintética, con el teclado real).
    fn delete_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(panel) = &u.vault_panel else {
            return;
        };
        if panel.confirm.read(cx).value().trim() != self.current {
            return;
        }
        let path = u.vault.path().to_path_buf();
        let attachments = u.vault.attachments_dir();
        let name = self.current.clone();
        // Bloquear primero: guarda lo pendiente y borra la clave y las notas de memoria.
        self.lock(window, cx);
        let bak = {
            let mut s = path.clone().into_os_string();
            s.push(".bak");
            std::path::PathBuf::from(s)
        };
        let result = crate::trash::move_to_trash(&path)
            .and_then(|()| crate::trash::move_to_trash(&bak))
            .and_then(|()| crate::trash::move_to_trash(&attachments));
        let notice = match result {
            Ok(()) => {
                // El archivo `.lock` está vacío y solo sirve mientras el baúl existe.
                let _ = std::fs::remove_file(Vault::lock_path(&path));
                let names = self.vaults.list();
                self.current = names
                    .first()
                    .cloned()
                    .unwrap_or_else(|| vaults::DEFAULT_NAME.to_string());
                let creating = names.is_empty();
                self.show_lock_screen(creating, window, cx);
                let trash_name = if cfg!(target_os = "macos") {
                    "la Papelera del Mac"
                } else {
                    "la Papelera"
                };
                format!(
                    "«{name}» está en {trash_name}, cifrado. Se puede recuperar desde allí hasta \
                     que la vacíes."
                )
            }
            Err(e) => format!("No se pudo eliminar «{name}»: {e}."),
        };
        if let Screen::Locked(locked) = &mut self.screen {
            locked.notice = Some(notice.into());
        }
        cx.notify();
    }

    // ---------- Copias ----------

    /// Guarda una copia cifrada del baúl abierto donde elija el usuario.
    pub(super) fn export_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let dir = Self::export_dir();
        let suggested = format!("{} copia {}.vault", self.current, today());
        let answer = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = answer.await else {
                return;
            };
            this.update(cx, |this, cx| this.finish_export(&dest, cx))
                .ok();
        })
        .detach();
    }

    fn finish_export(&mut self, dest: &FsPath, cx: &mut Context<Self>) {
        // Si entretanto se bloqueó, no hay nada que copiar.
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let result = u.vault.save_copy(dest);
        if let Some(panel) = &mut u.vault_panel {
            panel.message = Some(match result {
                Ok(()) => (
                    format!("Copia guardada en {}", dest.display()).into(),
                    false,
                ),
                Err(e) => (format!("No se pudo guardar la copia: {e}").into(), true),
            });
        }
        cx.notify();
    }
    pub(super) fn render_vault_panel(&self, panel: &VaultPanel, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let can_delete = panel.confirm.read(cx).value().trim() == self.current;
        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(460.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Baúl «{}»", self.current)),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Nombre"),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&panel.name)))
                    .child(
                        Button::new("rename-vault")
                            .tab_stop(false)
                            .outline()
                            .label("Cambiar nombre")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.rename_vault(window, cx)),
                            ),
                    ),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                "El nombre del baúl se ve sin abrirlo: es el nombre de su archivo. Si no \
                 quieres que se sepa de qué trata, usa uno neutro.",
            ));
        if let Some((message, error)) = &panel.message {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(if *error {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .child(message.clone()),
            );
        }
        card = card
            .child(
                div()
                    .mt_2()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Copia de seguridad"),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                if cfg!(target_os = "macos") {
                    "Guarda una copia cifrada del baúl donde quieras (un USB, iCloud Drive…). \
                     Se abre con la contraseña de ahora; si la cambias después, la copia sigue \
                     abriéndose con la anterior. Para recuperarla, en la pantalla de bloqueo: \
                     desplegable de baúles → Abrir una copia…"
                } else {
                    "Guarda una copia cifrada del baúl donde quieras (un USB, un disco externo, \
                     la nube…). Se abre con la contraseña de ahora; si la cambias después, la \
                     copia sigue abriéndose con la anterior. Para recuperarla, en la pantalla de \
                     bloqueo: desplegable de baúles → Abrir una copia…"
                },
            ))
            .child(
                div().h_flex().child(
                    Button::new("export-vault")
                        .tab_stop(false)
                        .outline()
                        .icon(Icon::new(IconName::HardDrive))
                        .label("Exportar copia…")
                        .on_click(cx.listener(|this, _, window, cx| this.export_copy(window, cx))),
                ),
            );
        card = card.child(
            div()
                .v_flex()
                .gap_2()
                .mt_2()
                .p_4()
                .rounded_lg()
                .border_1()
                .border_color(theme.danger)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.danger)
                        .child("PELIGRO"),
                )
                .child(div().text_sm().child(if cfg!(target_os = "macos") {
                    "Eliminar el baúl lo manda a la Papelera del Mac junto con su copia .bak. \
                     Sigue cifrado, y se puede recuperar desde allí hasta que la vacíes. Para \
                     confirmarlo, escribe su nombre:"
                } else {
                    "Eliminar el baúl lo manda a la Papelera junto con su copia .bak. Sigue \
                     cifrado, y se puede recuperar desde allí hasta que la vacíes. Para \
                     confirmarlo, escribe su nombre:"
                }))
                .child(Input::new(&panel.confirm))
                .child(
                    div().h_flex().justify_end().child(
                        Button::new("delete-vault")
                            .tab_stop(false)
                            .danger()
                            .label("Eliminar baúl")
                            .disabled(!can_delete)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.delete_vault(window, cx)),
                            ),
                    ),
                ),
        );
        card = card.child(
            div().h_flex().justify_end().child(
                Button::new("close-vault-panel")
                    .tab_stop(false)
                    .ghost()
                    .label("Listo")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_vault_panel(window, cx)),
                    ),
            ),
        );
        centered_panel("vault-panel", card).on_key_down(cx.listener(
            |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_vault_panel(window, cx);
                }
            },
        ))
    }
}

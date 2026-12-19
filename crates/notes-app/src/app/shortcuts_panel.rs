//! Atajos de teclado globales y panel para verlos o reasignarlos.

use std::path::Path as FsPath;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::tr;
use crate::shortcuts::{Command, Shortcut, Shortcuts};
use crate::system_lock::Clock;
use crate::trf;

use super::{NotesApp, Screen, centered_panel};

#[derive(Default)]
pub(super) struct ShortcutsPanel {
    /// Orden a la que se le está grabando un atajo: la siguiente pulsación es el nuevo.
    pub(super) recording: Option<Command>,
    /// Aviso tras el último cambio (p. ej. que se le quitó el atajo a otra orden).
    pub(super) message: Option<SharedString>,
}

impl NotesApp {
    /// Atiende una pulsación antes que los campos de texto. Devuelve si era un atajo (o
    /// la combinación que se estaba grabando) para que no llegue a ningún otro sitio.
    pub(super) fn handle_keystroke(
        &mut self,
        k: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let plain =
            !(k.modifiers.platform || k.modifiers.control || k.modifiers.alt || k.modifiers.shift);
        // Esc vuelve atrás en «Acerca de notes», también en la pantalla de bloqueo.
        if plain && k.key == "escape" && self.about.is_some() {
            self.last_activity = Clock::now();
            self.about_back(window, cx);
            return true;
        }
        let Screen::Unlocked(u) = &mut self.screen else {
            return false;
        };
        self.last_activity = Clock::now();
        if let Some(panel) = &mut u.shortcuts_panel {
            if let Some(command) = panel.recording {
                panel.message = None;
                if plain && k.key == "escape" {
                    panel.recording = None;
                } else if plain && matches!(k.key.as_str(), "backspace" | "delete") {
                    panel.recording = None;
                    self.shortcuts.set(command, None);
                    panel.message = save_shortcuts(&self.shortcuts, self.vaults.dir());
                } else if let Some(shortcut) = Shortcut::from_keystroke(k) {
                    panel.recording = None;
                    let taken = self.shortcuts.set(command, Some(shortcut));
                    panel.message = save_shortcuts(&self.shortcuts, self.vaults.dir()).or(taken
                        .filter(|c| c.available())
                        .map(|c| {
                            trf!(
                                "Se lo ha quitado a «{}», que se queda sin atajo.",
                                "It was taken from “{}”, which is left without a shortcut.",
                                c.label()
                            )
                            .into()
                        }));
                } else {
                    panel.message = Some(
                        trf!(
                            "Un atajo tiene que llevar {} además de otra tecla: si no, esa tecla \
                             dejaría de escribirse.",
                            "A shortcut needs {} plus another key: otherwise that key could no \
                             longer be typed.",
                            crate::shortcuts::modifier_names()
                        )
                        .into(),
                    );
                }
                // Acabada la grabación, vuelve el atajo global (quizá con otra combinación).
                if panel.recording.is_none() {
                    self.hotkey_problem = self
                        .global_hotkey
                        .set(self.shortcuts.get(Command::QuickNote))
                        .err()
                        .map(Into::into);
                    if let Some(problem) = &self.hotkey_problem {
                        panel.message = Some(problem.clone());
                    }
                }
                cx.notify();
                return true;
            }
            if plain && k.key == "escape" {
                self.close_shortcuts_panel(window, cx);
                return true;
            }
        }
        // Esc cierra el visor de imágenes, tenga o no el foco.
        if plain && k.key == "escape" && u.viewer.is_some() {
            self.close_viewer(window, cx);
            return true;
        }
        let Some(command) = self.shortcuts.find(k) else {
            let primary = if cfg!(target_os = "macos") {
                k.modifiers.platform && !k.modifiers.control && !k.modifiers.alt
            } else {
                k.modifiers.control && !k.modifiers.platform && !k.modifiers.alt
            };
            if primary && !k.modifiers.shift && k.key == "v" {
                return self.try_paste_into_note(window, cx);
            }
            return false;
        };
        self.run_command(command, window, cx)
    }

    /// Hace lo que pide un atajo. Devuelve `false` si ahora no se puede (y la pulsación
    /// sigue su camino normal).
    fn run_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Screen::Unlocked(u) = &self.screen else {
            return false;
        };
        // Con un formulario o un panel abierto, solo lo que no cambia de nota.
        let busy = self.about.is_some()
            || u.password_form.is_some()
            || u.shortcuts_panel.is_some()
            || u.vault_panel.is_some()
            || u.import_panel.is_some()
            || u.share_panel.is_some()
            || u.viewer.is_some();
        let editing = u.editor.as_ref().map(|e| e.trashed);
        match command {
            Command::Lock => self.lock(window, cx),
            Command::ToggleSidebar => self.toggle_sidebar(cx),
            // Solo llega aquí si el sistema no se quedó con el atajo (otra app lo usa).
            Command::QuickNote => self.open_quick_note(cx),
            _ if busy => return false,
            Command::SearchAll => self.focus_filter(window, cx),
            Command::NewNote => self.new_note(self.current_folder(), window, cx),
            Command::NewFolder => self.new_folder(window, cx),
            Command::PreviousNote => self.step_note(false, window, cx),
            Command::NextNote => self.step_note(true, window, cx),
            Command::FindInNote if editing.is_some() => self.open_search(window, cx),
            Command::DeleteNote if editing == Some(false) => self.trash_current(window, cx),
            Command::FindInNote | Command::DeleteNote => return false,
        }
        true
    }
    pub(super) fn open_shortcuts_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        self.about = None;
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.password_form = None;
        u.vault_panel = None;
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        u.search = None;
        u.shortcuts_panel = Some(ShortcutsPanel {
            recording: None,
            message: self.hotkey_problem.clone(),
        });
        // Que el foco salga del editor: lo que se teclee aquí no debe ir a la nota.
        window.blur(cx);
        cx.notify();
    }

    fn close_shortcuts_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_global_hotkey();
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.shortcuts_panel = None;
        if let Some(editor) = &u.editor {
            editor.doc.update(cx, |d, cx| d.focus(window, cx));
        }
        cx.notify();
    }

    fn record_shortcut(&mut self, command: Command, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(panel) = &mut u.shortcuts_panel
        {
            panel.recording = Some(command);
            panel.message = None;
            // Mientras se graba, el atajo global no se lleva la pulsación.
            let _ = self.global_hotkey.set(None);
            cx.notify();
        }
    }

    /// Registra en el sistema el atajo de la nota rápida. Devuelve el aviso si no se pudo.
    pub(super) fn sync_global_hotkey(&mut self) -> Option<SharedString> {
        self.hotkey_problem = self
            .global_hotkey
            .set(self.shortcuts.get(Command::QuickNote))
            .err()
            .map(Into::into);
        self.hotkey_problem.clone()
    }

    fn reset_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcuts = Shortcuts::default();
        let error =
            save_shortcuts(&self.shortcuts, self.vaults.dir()).or(self.sync_global_hotkey());
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(panel) = &mut u.shortcuts_panel
        {
            panel.recording = None;
            panel.message = error.or(Some(
                tr(
                    "Atajos de fábrica restaurados.",
                    "Default shortcuts restored.",
                )
                .into(),
            ));
        }
        cx.notify();
    }
    pub(super) fn render_shortcuts_panel(
        &self,
        panel: &ShortcutsPanel,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let rows =
            Command::ALL
                .into_iter()
                .filter(|c| c.available())
                .map(|command| {
                    let recording = panel.recording == Some(command);
                    let label = if recording {
                        tr("Pulsa la combinación…", "Press the combination…").to_string()
                    } else {
                        self.shortcuts.get(command).map_or(
                            tr("Sin atajo", "No shortcut").to_string(),
                            Shortcut::display,
                        )
                    };
                    div()
                        .h_flex()
                        .justify_between()
                        .items_center()
                        .gap_4()
                        .child(div().text_sm().child(command.label()))
                        .child(
                            Button::new(SharedString::from(format!("shortcut-{command:?}")))
                                .tab_stop(false)
                                .small()
                                .min_w(px(150.))
                                .map(|b| if recording { b.primary() } else { b.outline() })
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.record_shortcut(command, cx)
                                })),
                        )
                });
        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(460.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Atajos de teclado", "Keyboard shortcuts")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(trf!(
                        "Funcionan también mientras escribes. Pulsa uno para cambiarlo; cada atajo \
                         tiene que llevar {}.",
                        "They also work while you type. Click one to change it; each shortcut \
                         needs {}.",
                        crate::shortcuts::modifier_names()
                    )),
            )
            .child(div().v_flex().gap_2().children(rows));
        if panel.recording.is_some() {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(trf!(
                        "Esc para cancelar · {} para dejarla sin atajo",
                        "Esc to cancel · {} to leave it without a shortcut",
                        crate::shortcuts::clear_key_name()
                    )),
            );
        }
        if let Some(message) = &panel.message {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(theme.warning)
                    .child(message.clone()),
            );
        }
        card = card.child(
            div()
                .h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("reset-shortcuts")
                        .tab_stop(false)
                        .ghost()
                        .label(tr("Restaurar los de fábrica", "Restore defaults"))
                        .on_click(cx.listener(|this, _, _, cx| this.reset_shortcuts(cx))),
                )
                .child(
                    Button::new("close-shortcuts")
                        .tab_stop(false)
                        .primary()
                        .label(tr("Listo", "Done"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_shortcuts_panel(window, cx)
                        })),
                ),
        );
        centered_panel("shortcuts-panel", card)
    }
}

/// Guarda los atajos; si no se puede, devuelve el aviso.
fn save_shortcuts(shortcuts: &Shortcuts, vault_dir: &FsPath) -> Option<SharedString> {
    shortcuts.save(&Shortcuts::path(vault_dir)).err().map(|e| {
        trf!(
            "No se pudieron guardar los atajos: {e}",
            "Could not save the shortcuts: {e}"
        )
        .into()
    })
}

//! Panel de compartir una nota como baúl cifrado o Markdown.

use std::path::Path as FsPath;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::*;
use notes_core::{Error as VaultError, NoteId, Zeroizing};

use crate::i18n::{self, tr};
use crate::password_strength::{self, Strength};
use crate::trf;

use super::{MIN_PASSWORD_CHARS, NotesApp, Screen, centered_panel, password_input, strength_meter};

pub(super) struct SharePanel {
    pub(super) note: NoteId,
    /// Contraseña del baúl que se comparte (no la del tuyo).
    pub(super) password: Entity<InputState>,
    pub(super) confirm: Entity<InputState>,
    pub(super) strength: Option<Strength>,
    /// Argon2 en marcha.
    pub(super) busy: bool,
    /// Resultado del último intento, y si fue un error.
    pub(super) message: Option<(SharedString, bool)>,
    _subs: Vec<Subscription>,
}

impl NotesApp {
    pub(super) fn open_share_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        let Some(note) = self.open_id() else {
            return;
        };
        let password = password_input(
            tr(
                "Contraseña para quien lo reciba",
                "Password for whoever receives it",
            ),
            window,
            cx,
        );
        let confirm = password_input(
            tr("Repite la contraseña", "Repeat the password"),
            window,
            cx,
        );
        let subs = vec![
            cx.subscribe_in(
                &password,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => this.update_share_strength(cx),
                    InputEvent::PressEnter { .. } => this.share_encrypted(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(&confirm, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.share_encrypted(window, cx);
                }
            }),
        ];
        password.update(cx, |s, cx| s.focus(window, cx));
        self.about = None;
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.password_form = None;
        u.shortcuts_panel = None;
        u.vault_panel = None;
        u.import_panel = None;
        u.search = None;
        u.share_panel = Some(SharePanel {
            note,
            password,
            confirm,
            strength: None,
            busy: false,
            message: None,
            _subs: subs,
        });
        cx.notify();
    }

    fn close_share_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.share_panel.as_ref().is_some_and(|p| p.busy) {
            return;
        }
        u.share_panel = None;
        u.viewer = None;
        if let Some(editor) = &u.editor {
            editor.doc.update(cx, |d, cx| d.focus(window, cx));
        }
        cx.notify();
    }

    fn update_share_strength(&mut self, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(panel) = &mut u.share_panel
        {
            let password = panel.password.read(cx).value();
            panel.strength = password_strength::measure(&password, &[&self.current]);
            cx.notify();
        }
    }
    /// Guarda la nota como un baúl cifrado nuevo, con la contraseña del panel.
    fn share_encrypted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(panel) = &mut u.share_panel else {
            return;
        };
        if panel.busy {
            return;
        }
        let password = Zeroizing::new(panel.password.read(cx).value().to_string());
        let confirm = Zeroizing::new(panel.confirm.read(cx).value().to_string());
        let problem = if password.chars().count() < MIN_PASSWORD_CHARS {
            Some(trf!(
                "Usa al menos {MIN_PASSWORD_CHARS} caracteres.",
                "Use at least {MIN_PASSWORD_CHARS} characters."
            ))
        } else if password != confirm {
            Some(
                tr(
                    "Las contraseñas no coinciden.",
                    "The passwords do not match.",
                )
                .to_string(),
            )
        } else {
            None
        };
        if let Some(problem) = problem {
            panel.message = Some((problem.into(), true));
            cx.notify();
            return;
        }
        let Some(title) = u.vault.get(panel.note).map(|n| n.title().to_string()) else {
            return;
        };
        // La nota y sus adjuntos (cifrados), listos para el otro hilo.
        let shared = match u.vault.prepare_share(panel.note) {
            Ok(shared) => shared,
            Err(e) => {
                let e = i18n::vault_error(&e);
                panel.message = Some((
                    trf!("No se pudo preparar: {e}", "Could not prepare it: {e}").into(),
                    true,
                ));
                cx.notify();
                return;
            }
        };
        let suggested = crate::share::file_name(&title, "vault");
        let answer = cx.prompt_for_new_path(&Self::export_dir(), Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = answer.await else {
                return;
            };
            let started = this.update(cx, |this, cx| this.set_share_busy(true, cx));
            if started.is_err() {
                return;
            }
            let path = dest.clone();
            // Argon2 tarda: fuera del hilo de la interfaz. La copia de la nota y la
            // contraseña se borran de memoria al terminar.
            let result = cx
                .background_executor()
                .spawn(async move {
                    let kdf = notes_core::KdfParams::recommended()?;
                    shared.write(&path, password.as_bytes(), kdf)
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.finish_share_encrypted(result, &dest, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn set_share_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(panel) = &mut u.share_panel
        {
            panel.busy = busy;
            panel.message = None;
            cx.notify();
        }
    }

    fn finish_share_encrypted(
        &mut self,
        result: Result<(), VaultError>,
        dest: &FsPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(panel) = &mut u.share_panel else {
            return;
        };
        panel.busy = false;
        panel.message = Some(match result {
            Ok(()) => {
                // La contraseña ya no hace falta en los campos.
                for input in [&panel.password, &panel.confirm] {
                    input.update(cx, |s, cx| s.set_value("", window, cx));
                }
                panel.strength = None;
                let dest = dest.display();
                (
                    trf!(
                        "Guardado en {dest}. Mándalo como quieras y da la contraseña por otro \
                         camino (en persona, por teléfono…). Se abre en notes con «Abrir una \
                         copia…».",
                        "Saved to {dest}. Send it however you like and give the password some \
                         other way (in person, by phone…). It opens in notes with “Open a \
                         copy…”."
                    )
                    .into(),
                    false,
                )
            }
            Err(e) => {
                let e = i18n::vault_error(&e);
                (
                    trf!("No se pudo guardar: {e}", "Could not save: {e}").into(),
                    true,
                )
            }
        });
        cx.notify();
    }

    /// Exporta la nota como Markdown, sin cifrar (el panel ya lo avisa).
    fn share_markdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(panel) = &u.share_panel else {
            return;
        };
        let Some(note) = u.vault.get(panel.note) else {
            return;
        };
        let suggested = crate::share::file_name(note.title(), "md");
        let answer = cx.prompt_for_new_path(&Self::export_dir(), Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = answer.await else {
                return;
            };
            this.update(cx, |this, cx| this.finish_share_markdown(&dest, cx))
                .ok();
        })
        .detach();
    }

    fn finish_share_markdown(&mut self, dest: &FsPath, cx: &mut Context<Self>) {
        // Si entretanto se bloqueó, no se escribe nada.
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(panel) = &mut u.share_panel else {
            return;
        };
        let Some(note) = u.vault.get(panel.note) else {
            return;
        };
        let text = crate::share::markdown(note.title(), note.body());
        panel.message = Some(match crate::share::write_markdown(dest, &text) {
            Ok(()) => {
                let dest = dest.display();
                (
                    trf!(
                        "Exportada sin cifrar a {dest}. Bórrala cuando ya no la necesites.",
                        "Exported unencrypted to {dest}. Delete it when you no longer need it."
                    )
                    .into(),
                    false,
                )
            }
            Err(e) => (
                trf!("No se pudo exportar: {e}", "Could not export: {e}").into(),
                true,
            ),
        });
        cx.notify();
    }
    pub(super) fn render_share_panel(&self, panel: &SharePanel, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let title = match &self.screen {
            Screen::Unlocked(u) => u
                .vault
                .get(panel.note)
                .map(|n| n.title().trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| tr("Sin título", "Untitled").into()),
            Screen::Locked(_) | Screen::Closing => String::new(),
        };
        let mut encrypted = div()
            .v_flex()
            .gap_2()
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(tr(
                "Como baúl cifrado (recomendado)",
                "As an encrypted vault (recommended)",
            )))
            .child(div().text_xs().text_color(theme.muted_foreground).child(tr(
                "Se guarda un archivo .vault con solo esta nota, cifrado con una contraseña \
                 nueva que eliges ahora (no la de tu baúl). Quien lo reciba lo abre en notes \
                 con «Abrir una copia…». Dale la contraseña por otro camino que el archivo.",
                "A .vault file with just this note is saved, encrypted with a new password you \
                 choose now (not your vault's). Whoever receives it opens it in notes with \
                 “Open a copy…”. Give them the password some other way than the file.",
            )))
            .child(Input::new(&panel.password))
            .children(strength_meter(panel.strength.as_ref(), &theme))
            .child(Input::new(&panel.confirm))
            .child(
                div().h_flex().justify_end().child(
                    Button::new("share-vault")
                        .tab_stop(false)
                        .primary()
                        .icon(Icon::new(IconName::Lock))
                        .label(tr("Guardar baúl cifrado…", "Save encrypted vault…"))
                        .loading(panel.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.share_encrypted(window, cx)),
                        ),
                ),
            );
        if let Some((message, error)) = &panel.message {
            encrypted = encrypted.child(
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
        let markdown = div()
            .v_flex()
            .gap_2()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme.warning)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tr("Como Markdown, sin cifrar", "As Markdown, unencrypted")),
            )
            .child(div().text_sm().child(if cfg!(target_os = "macos") {
                tr(
                    "El archivo queda en claro: cualquier programa de tu Mac podrá leerlo, y si \
                     lo mandas por correo o mensajería, también los servicios por los que pase. \
                     Úsalo solo para lo que no te importe que se lea.",
                    "The file is left in plain text: any program on your Mac will be able to \
                     read it, and if you send it by email or messaging, so will the services it \
                     goes through. Use it only for what you don't mind being read.",
                )
            } else {
                tr(
                    "El archivo queda en claro: cualquier programa de tu equipo podrá leerlo, y \
                     si lo mandas por correo o mensajería, también los servicios por los que \
                     pase. Úsalo solo para lo que no te importe que se lea.",
                    "The file is left in plain text: any program on your computer will be able \
                     to read it, and if you send it by email or messaging, so will the services \
                     it goes through. Use it only for what you don't mind being read.",
                )
            }))
            .child(
                div().h_flex().justify_end().child(
                    Button::new("share-markdown")
                        .tab_stop(false)
                        .outline()
                        .label(tr("Exportar como Markdown…", "Export as Markdown…"))
                        .disabled(panel.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.share_markdown(window, cx)),
                        ),
                ),
            );
        let card = div()
            .v_flex()
            .gap_4()
            .w(px(460.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(trf!("Compartir «{title}»", "Share “{title}”")),
            )
            .child(encrypted)
            .child(markdown)
            .child(
                div().h_flex().justify_end().child(
                    Button::new("close-share")
                        .tab_stop(false)
                        .ghost()
                        .label(tr("Listo", "Done"))
                        .disabled(panel.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.close_share_panel(window, cx)),
                        ),
                ),
            );
        centered_panel("share-panel", card).on_key_down(cx.listener(
            |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_share_panel(window, cx);
                }
            },
        ))
    }
}

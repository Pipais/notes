//! Panel de cambio de contraseña del baúl abierto.

use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::*;
use notes_core::{Error as VaultError, NewKeys, Zeroizing};

use crate::password_strength::{self, Strength};

use super::{MIN_PASSWORD_CHARS, NotesApp, Screen, centered_panel, password_input, strength_meter};

pub(super) struct PasswordForm {
    pub(super) current: Entity<InputState>,
    pub(super) new: Entity<InputState>,
    pub(super) confirm: Entity<InputState>,
    pub(super) error: Option<SharedString>,
    /// Fuerza de la contraseña nueva.
    pub(super) strength: Option<Strength>,
    /// Argon2 en marcha. Mientras tanto no se puede cancelar ni cambiar de nota.
    pub(super) busy: bool,
    _subs: Vec<Subscription>,
}

impl NotesApp {
    /// Abre el formulario con campos nuevos (también tras un error, para descartar lo
    /// escrito).
    pub(super) fn open_password_form(
        &mut self,
        error: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush(cx);
        let current = password_input("Contraseña actual", window, cx);
        let new = password_input("Contraseña nueva", window, cx);
        let confirm = password_input("Repite la contraseña nueva", window, cx);
        let on_enter = |this: &mut Self,
                        _: &Entity<InputState>,
                        ev: &InputEvent,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            match ev {
                InputEvent::PressEnter { .. } => this.submit_password_change(window, cx),
                InputEvent::Change => this.update_strength(cx),
                _ => {}
            }
        };
        let subs = vec![
            cx.subscribe_in(&current, window, on_enter),
            cx.subscribe_in(&new, window, on_enter),
            cx.subscribe_in(&confirm, window, on_enter),
        ];
        current.update(cx, |s, cx| s.focus(window, cx));

        self.about = None;
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.shortcuts_panel = None;
        u.vault_panel = None;
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        u.password_form = Some(PasswordForm {
            current,
            new,
            confirm,
            error,
            strength: None,
            busy: false,
            _subs: subs,
        });
        cx.notify();
    }

    /// Vuelve a medir la contraseña nueva (al crear un baúl o al cambiarla) mientras se
    /// escribe (ver password_strength.rs). El nombre del baúl cuenta como palabra fácil.
    pub(super) fn update_strength(&mut self, cx: &mut Context<Self>) {
        match &mut self.screen {
            Screen::Locked(l) if l.creating => {
                let name = l.name.read(cx).value();
                let password = l.password.read(cx).value();
                l.strength = password_strength::measure(&password, &[&name]);
            }
            Screen::Unlocked(u) => {
                if let Some(form) = &mut u.password_form {
                    let password = form.new.read(cx).value();
                    form.strength = password_strength::measure(&password, &[&self.current]);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn close_password_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.password_form.as_ref().is_none_or(|f| f.busy) {
            return;
        }
        u.password_form = None;
        if let Some(editor) = &u.editor {
            editor.doc.update(cx, |d, cx| d.focus(window, cx));
        }
        cx.notify();
    }

    pub(super) fn password_change_running(&self) -> bool {
        matches!(&self.screen, Screen::Unlocked(u)
            if u.password_form.as_ref().is_some_and(|f| f.busy))
    }

    fn submit_password_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(form) = &mut u.password_form else {
            return;
        };
        if form.busy {
            return;
        }
        let current = Zeroizing::new(form.current.read(cx).value().to_string());
        let new = Zeroizing::new(form.new.read(cx).value().to_string());
        let confirm = Zeroizing::new(form.confirm.read(cx).value().to_string());

        let problem: Option<SharedString> = if current.is_empty() {
            Some("Escribe la contraseña actual.".into())
        } else if new.chars().count() < MIN_PASSWORD_CHARS {
            Some(
                format!("La nueva contraseña necesita al menos {MIN_PASSWORD_CHARS} caracteres.")
                    .into(),
            )
        } else if *confirm != *new {
            Some("Las contraseñas nuevas no coinciden.".into())
        } else if *new == *current {
            Some("La contraseña nueva es igual a la actual.".into())
        } else {
            None
        };
        if let Some(problem) = problem {
            form.error = Some(problem);
            cx.notify();
            return;
        }

        form.busy = true;
        form.error = None;
        cx.notify();

        // Identifica este formulario: si se cierra o se sustituye mientras corre Argon2
        // (p. ej. al bloquear), el resultado se descarta.
        let form_id = form.current.entity_id();
        let change = u.vault.begin_password_change();
        let work = cx
            .background_executor()
            .spawn(async move { change.prepare(current.as_bytes(), new.as_bytes()) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                this.finish_password_change(form_id, result, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_password_change(
        &mut self,
        form_id: EntityId,
        result: Result<NewKeys, VaultError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.password_form.as_ref().map(|f| f.current.entity_id()) != Some(form_id) {
            return;
        }
        match result.and_then(|keys| u.vault.finish_password_change(keys)) {
            Ok(()) => {
                u.status = "Contraseña cambiada".into();
                if let Some(form) = &mut u.password_form {
                    form.busy = false;
                }
                self.close_password_form(window, cx);
            }
            Err(VaultError::OldBackupRemains(_)) => {
                u.password_form = None;
                u.status = "Contraseña cambiada".into();
                let bak = format!("{}.bak", u.vault.path().display());
                self.warnings.push(
                    format!(
                        "La contraseña se cambió, pero no se pudo borrar {bak}, que se abre \
                         con la anterior. Bórralo a mano."
                    )
                    .into(),
                );
            }
            Err(e) => {
                let msg = match e {
                    VaultError::WrongPasswordOrCorrupted => {
                        "La contraseña actual no es correcta.".to_string()
                    }
                    other => format!("No se pudo cambiar la contraseña: {other}"),
                };
                self.open_password_form(Some(msg.into()), window, cx);
            }
        }
        cx.notify();
    }
    pub(super) fn render_password_form(&self, form: &PasswordForm, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(380.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Cambiar contraseña"),
            )
            .child(Input::new(&form.current))
            .child(Input::new(&form.new))
            .children(strength_meter(form.strength.as_ref(), &theme))
            .child(Input::new(&form.confirm))
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                if cfg!(target_os = "macos") {
                    "El baúl se vuelve a cifrar con una clave nueva y la contraseña anterior \
                     deja de abrirlo. Las copias de seguridad que hayas hecho por tu cuenta \
                     (p. ej. Time Machine) siguen abriéndose con la anterior."
                } else {
                    "El baúl se vuelve a cifrar con una clave nueva y la contraseña anterior \
                     deja de abrirlo. Las copias de seguridad externas que hayas hecho por tu \
                     cuenta siguen abriéndose con la anterior."
                },
            ));
        if let Some(err) = &form.error {
            card = card.child(div().text_sm().text_color(theme.danger).child(err.clone()));
        }
        card = card.child(
            div()
                .h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("cancel-password")
                        .ghost()
                        .label("Cancelar")
                        .disabled(form.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.close_password_form(window, cx)),
                        ),
                )
                .child(
                    Button::new("change-password")
                        .primary()
                        .label("Cambiar contraseña")
                        .loading(form.busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_password_change(window, cx)
                        })),
                ),
        );

        centered_panel("password-panel", card).on_key_down(cx.listener(
            |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_password_form(window, cx);
                }
            },
        ))
    }
}

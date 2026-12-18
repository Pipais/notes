//! Pantalla de bloqueo: abrir, crear, recuperar desde `.bak` y elegir baúl.

use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{Error as VaultError, Recovery, Vault, Zeroizing};

use crate::glass::WindowGlass;
use crate::password_strength::Strength;
use crate::spellcheck::IgnoredWords;
use crate::synthetic_input;
use crate::system_lock::{self, Clock};
use crate::vaults;

use super::sidebar::first_note;
use super::{
    MIN_PASSWORD_CHARS, NotesApp, PendingVaultOpen, Screen, TRASH_MAX_AGE, Unlocked,
    centered_panel, password_input, sanitize_display, strength_meter,
};

pub(super) struct Locked {
    pub(super) creating: bool,
    /// Baúles que hay, para el desplegable.
    pub(super) names: Vec<String>,
    /// Nombre del baúl nuevo (solo al crear).
    pub(super) name: Entity<InputState>,
    pub(super) password: Entity<InputState>,
    pub(super) confirm: Entity<InputState>,
    pub(super) error: Option<SharedString>,
    /// Por qué se bloqueó solo (suspensión, pantalla bloqueada…).
    pub(super) notice: Option<SharedString>,
    /// Fuerza de la contraseña nueva (solo al crear).
    pub(super) strength: Option<Strength>,
    /// Hay una copia `<baúl>.bak` con cabecera válida.
    pub(super) has_valid_backup: bool,
    /// Ofrecer el botón de recuperación desde `.bak` (archivo dañado o tras fallo al abrir).
    pub(super) offer_recovery: bool,
    /// Modo de recuperación desde `.bak`: prueba el principal y, si falla, restaura `.bak`.
    pub(super) recovering: bool,
    pub(super) busy: bool,
    _subs: Vec<Subscription>,
}

/// Resultado de desbloquear, crear o recuperar un baúl en segundo plano.
enum UnlockOutcome {
    Opened(Vault),
    MainWasValid(Vault),
    RestoredFromBackup(Vault),
}

impl NotesApp {
    pub(super) fn locked_screen(
        creating: bool,
        names: Vec<String>,
        vault_path: Option<&FsPath>,
        error: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Box<Locked> {
        // El primer baúl se llama como el de siempre, salvo que se cambie.
        let first = names.is_empty();
        let health = if creating {
            VaultHealth::default()
        } else {
            vault_path.map(inspect_vault_health).unwrap_or_default()
        };
        let name = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder("Nombre del baúl");
            if first {
                s.default_value(vaults::DEFAULT_NAME)
            } else {
                s
            }
        });
        let password = password_input(
            if creating {
                "Elige una contraseña"
            } else {
                "Contraseña"
            },
            window,
            cx,
        );
        let confirm = password_input("Repite la contraseña", window, cx);
        let on_enter = |this: &mut Self,
                        _: &Entity<InputState>,
                        ev: &InputEvent,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            match ev {
                InputEvent::PressEnter { .. } => this.submit_password(window, cx),
                InputEvent::Change => this.update_strength(cx),
                _ => {}
            }
        };
        let subs = vec![
            cx.subscribe_in(&name, window, on_enter),
            cx.subscribe_in(&password, window, on_enter),
            cx.subscribe_in(&confirm, window, on_enter),
        ];
        if creating && !first {
            name.update(cx, |s, cx| s.focus(window, cx));
        } else {
            password.update(cx, |s, cx| s.focus(window, cx));
        }
        Box::new(Locked {
            creating,
            names,
            name,
            password,
            confirm,
            error: error.or(health.error),
            notice: health.notice,
            strength: None,
            has_valid_backup: health.has_valid_backup,
            offer_recovery: health.damaged && health.has_valid_backup,
            recovering: false,
            busy: false,
            _subs: subs,
        })
    }

    fn set_recovery_mode(&mut self, recovering: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Locked(locked) = &mut self.screen else {
            return;
        };
        if locked.busy || locked.creating {
            return;
        }
        locked.recovering = recovering && locked.has_valid_backup;
        locked.error = None;
        locked.password.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Locked(locked) = &mut self.screen else {
            return;
        };
        if locked.busy {
            return;
        }
        let password = Zeroizing::new(locked.password.read(cx).value().to_string());
        let creating = locked.creating;
        let recovering = !creating && locked.recovering;
        let name = if creating {
            match self
                .vaults
                .validate_new_name(locked.name.read(cx).value().as_ref())
            {
                Ok(name) => name,
                Err(e) => {
                    locked.error = Some(e.into());
                    cx.notify();
                    return;
                }
            }
        } else {
            self.current.clone()
        };

        if password.is_empty() {
            return;
        }
        if creating {
            if password.chars().count() < MIN_PASSWORD_CHARS {
                locked.error =
                    Some(format!("Usa al menos {MIN_PASSWORD_CHARS} caracteres.").into());
                cx.notify();
                return;
            }
            let confirm = Zeroizing::new(locked.confirm.read(cx).value().to_string());
            if *confirm != *password {
                locked.error = Some("Las contraseñas no coinciden.".into());
                cx.notify();
                return;
            }
        }

        locked.busy = true;
        locked.error = None;
        locked.notice = None;
        cx.notify();

        // Argon2 tarda unos cientos de milisegundos: fuera del hilo de la interfaz.
        let path = self.vaults.path(&name);
        let work = cx.background_executor().spawn(async move {
            if creating {
                Vault::create(path, password.as_bytes()).map(UnlockOutcome::Opened)
            } else if recovering {
                Vault::recover_from_backup(path, password.as_bytes()).map(|r| match r {
                    Recovery::MainWasValid(v) => UnlockOutcome::MainWasValid(v),
                    Recovery::RestoredFromBackup(v) => UnlockOutcome::RestoredFromBackup(v),
                })
            } else {
                Vault::open(path, password.as_bytes()).map(UnlockOutcome::Opened)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                this.finish_unlock(result, name, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_unlock(
        &mut self,
        result: Result<UnlockOutcome, VaultError>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(outcome) => {
                let (mut vault, recovery_status) = match outcome {
                    UnlockOutcome::Opened(v) => (v, None),
                    UnlockOutcome::MainWasValid(v) => (
                        v,
                        Some(
                            "El baúl principal estaba sano y se ha abierto sin tocar la copia .bak",
                        ),
                    ),
                    UnlockOutcome::RestoredFromBackup(v) => (
                        v,
                        Some("Baúl restaurado desde la copia de seguridad (.bak)"),
                    ),
                };
                self.last_activity = Clock::now();
                // Se recuerda para la próxima vez; si no se puede, no pasa nada.
                let _ = self.vaults.remember(&name);
                self.current = name;
                if matches!(
                    &self.pending_vault_open,
                    Some(PendingVaultOpen::Existing(n)) if n.to_lowercase() == self.current.to_lowercase()
                ) {
                    self.pending_vault_open = None;
                }
                // Con el baúl abierto, solo vale el teclado y el ratón reales.
                synthetic_input::set_vault_open(true);
                // Lo que lleva más de 30 días en la papelera se borra del todo.
                let purge_status = match vault.purge_trash(TRASH_MAX_AGE.as_secs()) {
                    0 => None,
                    n => Some(match vault.save() {
                        Ok(()) if n == 1 => {
                            "Se ha borrado del todo 1 nota que llevaba 30 días en la papelera"
                                .to_string()
                        }
                        Ok(()) => format!(
                            "Se han borrado del todo {n} notas que llevaban 30 días en la papelera"
                        ),
                        Err(e) => format!("Error al vaciar la papelera: {e}"),
                    }),
                };
                let status: SharedString = match (recovery_status, purge_status) {
                    (Some(r), Some(p)) => format!("{r} · {p}").into(),
                    (Some(r), None) => r.into(),
                    (None, Some(p)) => p.into(),
                    (None, None) => "".into(),
                };
                let first = first_note(&vault);
                self.collapsed_folders = vault.collapsed_folders().iter().copied().collect();
                let filter = cx
                    .new(|cx| InputState::new(window, cx).placeholder("Buscar en todas las notas"));
                let filter_subs = vec![cx.subscribe_in(
                    &filter,
                    window,
                    |this, _, ev: &InputEvent, window, cx| match ev {
                        // Lo que se está escribiendo en la nota abierta cuenta ya.
                        InputEvent::Change => {
                            this.flush(cx);
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.step_note(true, window, cx),
                        _ => {}
                    },
                )];
                self.screen = Screen::Unlocked(Box::new(Unlocked {
                    vault,
                    editor: None,
                    undo: None,
                    collapsed_save: None,
                    status,
                    hovered_link: None,
                    pending_save: None,
                    password_form: None,
                    shortcuts_panel: None,
                    vault_panel: None,
                    import_panel: None,
                    share_panel: None,
                    viewer: None,
                    search: None,
                    renaming: None,
                    filter,
                    _filter_subs: filter_subs,
                    ignored_words: Arc::new(IgnoredWords::new()),
                }));
                if let Some(id) = first {
                    self.open_note(id, window, cx);
                }
                // Se pidió la nota rápida con el baúl bloqueado: ahora sí.
                if self.pending_quick_note {
                    self.open_quick_note(cx);
                }
            }
            Err(e) => {
                let (creating, was_recovering) = match &self.screen {
                    Screen::Locked(l) => (l.creating, l.recovering),
                    _ => (false, false),
                };
                let msg = match &e {
                    VaultError::WrongPasswordOrCorrupted if was_recovering => {
                        "Contraseña incorrecta, o tanto el baúl como la copia .bak están dañados."
                            .to_string()
                    }
                    VaultError::WrongPasswordOrCorrupted => {
                        "Contraseña incorrecta o baúl dañado.".to_string()
                    }
                    VaultError::AlreadyOpen => {
                        "Este baúl ya está abierto en otra ventana de notes. Ciérrala o bloquéala \
                         allí antes de abrirlo aquí."
                            .to_string()
                    }
                    VaultError::UnsupportedVersion(v) => {
                        format!(
                            "Este baúl es de una versión más nueva ({v}). Actualiza notes para abrirlo."
                        )
                    }
                    other => other.to_string(),
                };
                let path = self.vaults.path(&name);
                let can_recover = !creating
                    && !matches!(
                        e,
                        VaultError::AlreadyOpen | VaultError::UnsupportedVersion(_)
                    )
                    && Vault::has_valid_backup(&path);
                // Pantalla nueva: el campo con la contraseña fallida se descarta entero.
                let mut locked = Self::locked_screen(
                    creating,
                    self.vaults.list(),
                    (!creating).then_some(path.as_path()),
                    Some(msg.into()),
                    window,
                    cx,
                );
                if can_recover {
                    locked.offer_recovery = true;
                    locked.recovering = was_recovering;
                }
                self.screen = Screen::Locked(locked);
            }
        }
        cx.notify();
    }

    /// Guarda lo pendiente, suelta el baúl (se borra de memoria) y vuelve a pedir contraseña.
    pub(super) fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Lo escrito en la nota rápida se guarda antes de soltar el baúl.
        self.close_quick_note(cx);
        self.flush(cx);
        self.save_collapsed(cx);
        self.clear_clipboard();
        self.collapsed_folders.clear();
        self.folder_anims.clear();
        self.trash_anim = None;
        self._sidebar_anim = None;
        synthetic_input::set_vault_open(false);
        self.about = None;
        self.show_lock_screen(false, window, cx);
    }

    /// Bloqueo pedido por el sistema: solo si el baúl está abierto, y diciendo por qué.
    pub(super) fn lock_because(
        &mut self,
        reason: system_lock::Reason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.screen, Screen::Unlocked(_)) {
            return;
        }
        self.lock(window, cx);
        if let Screen::Locked(locked) = &mut self.screen {
            locked.notice = Some(reason.message().into());
        }
    }

    pub(super) fn show_lock_screen(
        &mut self,
        creating: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Lo borrado del todo que aún se podía deshacer ya no vuelve.
        self.finish_undo();
        let path = self.vaults.path(&self.current);
        self.screen = Screen::Locked(Self::locked_screen(
            creating,
            self.vaults.list(),
            (!creating).then_some(path.as_path()),
            None,
            window,
            cx,
        ));
        cx.notify();
    }

    /// Elige otro baúl en la pantalla de bloqueo.
    fn select_vault(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(&self.screen, Screen::Locked(l) if !l.busy) {
            self.pending_vault_open = None;
            self.current = name;
            self.show_lock_screen(false, window, cx);
        }
    }

    /// Atiende un archivo `.vault` abierto desde el sistema (p. ej. doble clic en el Finder).
    /// Nunca importa ni bloquea un baúl abierto en silencio: si ya está en la carpeta de la
    /// app y está bloqueada, lo selecciona; si es externo, pide confirmación antes de copiarlo.
    pub(super) fn open_external_vault(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.screen, Screen::Closing) || !path.is_file() {
            return;
        }
        cx.activate(true);
        window.activate_window();
        if let Some(name) = self.vaults.existing_name_for(&path) {
            match &mut self.screen {
                Screen::Unlocked(u) if self.current.to_lowercase() == name.to_lowercase() => {
                    self.pending_vault_open = None;
                    u.status = format!("«{name}» ya está abierto").into();
                }
                Screen::Unlocked(_) => {
                    self.pending_vault_open = Some(PendingVaultOpen::Existing(name));
                }
                Screen::Locked(l) if !l.busy => {
                    if self.current != name || l.creating {
                        self.select_vault(name, window, cx);
                        return;
                    }
                    self.pending_vault_open = None;
                }
                Screen::Locked(_) => {
                    self.pending_vault_open = Some(PendingVaultOpen::Existing(name));
                }
                Screen::Closing => return,
            }
        } else {
            self.pending_vault_open = Some(PendingVaultOpen::External(path));
        }
        cx.notify();
    }

    pub(super) fn dismiss_pending_vault_open(&mut self, cx: &mut Context<Self>) {
        self.pending_vault_open = None;
        cx.notify();
    }

    pub(super) fn lock_for_pending_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() || !matches!(self.screen, Screen::Unlocked(_)) {
            return;
        }
        self.lock(window, cx);
        if let Some(PendingVaultOpen::Existing(name)) = &self.pending_vault_open {
            let name = name.clone();
            self.select_vault(name, window, cx);
        }
    }

    fn apply_pending_vault_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(&self.screen, Screen::Locked(l) if !l.busy) {
            return;
        }
        match self.pending_vault_open.take() {
            Some(PendingVaultOpen::External(path)) => self.finish_import(&path, window, cx),
            Some(PendingVaultOpen::Existing(name)) => self.select_vault(name, window, cx),
            None => {}
        }
    }
    /// Añade a los baúles una copia elegida por el usuario y la deja elegida para abrir.
    fn import_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Abrir".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.finish_import(&src, window, cx))
                .ok();
        })
        .detach();
    }

    fn finish_import(&mut self, src: &FsPath, window: &mut Window, cx: &mut Context<Self>) {
        // Solo desde la pantalla de bloqueo.
        if !matches!(&self.screen, Screen::Locked(l) if !l.busy) {
            return;
        }
        self.pending_vault_open = None;
        match self.vaults.import(src) {
            Ok(name) => {
                self.current = name.clone();
                self.show_lock_screen(false, window, cx);
                if let Screen::Locked(locked) = &mut self.screen {
                    locked.notice = Some(
                        format!("Se ha añadido «{name}» desde la copia. Ábrelo con su contraseña.")
                            .into(),
                    );
                }
            }
            Err(e) => {
                if let Screen::Locked(locked) = &mut self.screen {
                    locked.error = Some(e.into());
                }
            }
        }
        cx.notify();
    }
    pub(super) fn render_locked(
        &self,
        locked: &Locked,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let glass = self.app_theme.is_glass();
        let mac_chrome = cfg!(target_os = "macos") && !window.is_fullscreen();
        let first = locked.names.is_empty();
        let (heading, button) = match (locked.creating, locked.recovering, first) {
            (true, _, true) => ("Crea tu baúl", "Crear baúl"),
            (true, _, false) => ("Crea un baúl nuevo", "Crear baúl"),
            (false, true, _) => ("Recuperar desde copia (.bak)", "Restaurar y abrir"),
            (false, false, _) => ("Baúl bloqueado", "Abrir"),
        };

        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(380.))
            .p_6()
            .rounded(if glass { px(16.) } else { px(8.) })
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .when(glass, |d| d.shadow_lg())
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("notes"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(heading),
            );

        if let Some(prompt) = self.render_pending_vault_prompt(locked, cx) {
            card = card.child(prompt);
        }

        if locked.creating {
            card = card.child(Input::new(&locked.name)).child(
                div().text_xs().text_color(theme.muted_foreground).child(
                    "El nombre del baúl se ve sin abrirlo: es el nombre de su archivo. Si no \
                     quieres que se sepa de qué trata, usa uno neutro.",
                ),
            );
        } else {
            card = card.child(self.render_vault_picker(locked, cx));
        }

        if locked.recovering {
            card = card.child(
                div()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        "Introduce la contraseña del baúl. Si el archivo principal está dañado \
                         y la copia .bak se abre con ella, se restaurará la versión anterior. Si \
                         el baúl principal está sano, se abrirá tal cual sin tocar la copia.",
                    ),
            );
        }

        card = card.child(Input::new(&locked.password));
        if locked.creating {
            card = card
                .children(strength_meter(locked.strength.as_ref(), &theme))
                .child(Input::new(&locked.confirm))
                .child(div().text_xs().text_color(theme.muted_foreground).child(
                    "Si olvidas la contraseña, las notas no se pueden recuperar. \
                     No se guarda en ningún sitio.",
                ));
        }
        if let Some(notice) = &locked.notice
            && !locked.recovering
        {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(notice.clone()),
            );
        }
        if let Some(err) = &locked.error {
            card = card.child(div().text_sm().text_color(theme.danger).child(err.clone()));
        }

        let submit = Button::new("unlock")
            .primary()
            .label(button)
            .loading(locked.busy)
            .on_click(cx.listener(|this, _, window, cx| this.submit_password(window, cx)));
        card = if locked.creating && !first {
            // Crear otro baúl se puede cancelar y volver a los que ya hay.
            card.child(
                div()
                    .h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-new-vault")
                            .ghost()
                            .label("Cancelar")
                            .disabled(locked.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_lock_screen(false, window, cx)
                            })),
                    )
                    .child(submit),
            )
        } else if locked.creating {
            // Primera vez: también se puede empezar desde una copia (p. ej. en otro Mac).
            card.child(submit).child(
                Button::new("import-first")
                    .ghost()
                    .label("Abrir una copia…")
                    .disabled(locked.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.import_vault(window, cx))),
            )
        } else if locked.recovering {
            card.child(
                div()
                    .h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-recovery")
                            .ghost()
                            .label("Cancelar")
                            .disabled(locked.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_recovery_mode(false, window, cx)
                            })),
                    )
                    .child(submit),
            )
        } else if locked.offer_recovery && locked.has_valid_backup {
            card.child(submit).child(
                Button::new("recover-backup")
                    .ghost()
                    .label("Recuperar desde copia (.bak)")
                    .disabled(locked.busy)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.set_recovery_mode(true, window, cx)),
                    ),
            )
        } else {
            card.child(submit)
        };

        let footer = if locked.creating {
            self.vaults.dir().display().to_string()
        } else {
            self.vaults.path(&self.current).display().to_string()
        };
        let bg = if glass && WindowGlass::supported() {
            transparent_black()
        } else {
            theme.muted
        };
        div()
            .v_flex()
            .size_full()
            .bg(bg)
            .when(mac_chrome, |d| {
                d.child(
                    div()
                        .h(px(36.))
                        .w_full()
                        .flex_none()
                        .window_control_area(WindowControlArea::Drag),
                )
            })
            .children(self.render_warnings(&theme))
            .children(self.render_update_banner(cx))
            .child(match &self.about {
                // «Acerca de notes» (menú de macOS) en el sitio de la tarjeta, con los
                // avisos y el resto de la pantalla de bloqueo intactos.
                Some(panel) => centered_panel(
                    "about-locked",
                    div()
                        .p_6()
                        .rounded(if glass { px(16.) } else { px(8.) })
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.background)
                        .when(glass, |d| d.shadow_lg())
                        .child(self.render_about_card(panel, false, cx)),
                ),
                None => div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(card)
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(footer),
                    ),
            })
            .into_any_element()
    }

    /// Confirmación cuando el Finder pide abrir un `.vault` externo (o uno existente que
    /// llegó mientras se desbloqueaba otro).
    fn render_pending_vault_prompt(
        &self,
        locked: &Locked,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pending = self.pending_vault_open.as_ref()?;
        let theme = cx.theme().clone();
        let label = pending.label();
        let (message, detail, action_label) = match pending {
            PendingVaultOpen::External(path) => (
                format!(
                    "¿Añadir una copia cifrada de «{label}» a tus baúles? \
                     El archivo original no se toca."
                ),
                Some(sanitize_display(&path.display().to_string())),
                "Añadir copia",
            ),
            PendingVaultOpen::Existing(_) => (
                format!("Se ha pedido abrir el baúl «{label}»."),
                None,
                "Seleccionar",
            ),
        };
        Some(
            div()
                .v_flex()
                .gap_2()
                .min_w_0()
                .overflow_hidden()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.muted)
                .text_xs()
                .child(div().text_color(theme.foreground).child(message))
                .children(detail.map(|path| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.muted_foreground)
                        .child(path)
                }))
                .child(
                    div()
                        .h_flex()
                        .gap_1p5()
                        .justify_end()
                        .child(
                            Button::new("cancel-pending-vault")
                                .ghost()
                                .xsmall()
                                .label("Cancelar")
                                .disabled(locked.busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.dismiss_pending_vault_open(cx)
                                })),
                        )
                        .child(
                            Button::new("confirm-pending-vault")
                                .primary()
                                .xsmall()
                                .label(action_label)
                                .disabled(locked.busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.apply_pending_vault_open(window, cx)
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Desplegable para elegir el baúl, con la opción de crear uno nuevo.
    fn render_vault_picker(&self, locked: &Locked, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let names = locked.names.clone();
        let current = self.current.clone();
        Button::new("vault-picker")
            .outline()
            .w_full()
            .dropdown_caret(true)
            .disabled(locked.busy)
            .label(self.current.clone())
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                for name in &names {
                    let this = this.clone();
                    let picked = name.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(*name == current)
                            .on_click(move |_, window, cx| {
                                let picked = picked.clone();
                                this.update(cx, |this, cx| this.select_vault(picked, window, cx))
                                    .ok();
                            }),
                    );
                }
                let for_create = this.clone();
                let for_import = this.clone();
                menu.separator()
                    .item(
                        PopupMenuItem::new("Crear baúl nuevo…")
                            .icon(Icon::new(IconName::Plus))
                            .on_click(move |_, window, cx| {
                                for_create
                                    .update(cx, |this, cx| this.show_lock_screen(true, window, cx))
                                    .ok();
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Abrir una copia…")
                            .icon(Icon::new(IconName::FolderOpen))
                            .on_click(move |_, window, cx| {
                                for_import
                                    .update(cx, |this, cx| this.import_vault(window, cx))
                                    .ok();
                            }),
                    )
            })
            .into_any_element()
    }
}

#[derive(Default)]
struct VaultHealth {
    /// El archivo principal parece dañado (cabecera inválida o truncado).
    damaged: bool,
    /// Existe `<baúl>.bak` con cabecera válida de una versión entendida por esta app.
    has_valid_backup: bool,
    notice: Option<SharedString>,
    error: Option<SharedString>,
}

/// Comprueba, sin pedir contraseña, si el archivo del baúl parece sano y si hay una copia
/// `.bak` válida por si hiciera falta recuperarla.
fn inspect_vault_health(path: &FsPath) -> VaultHealth {
    match Vault::check_file(path) {
        Ok(()) => VaultHealth {
            damaged: false,
            has_valid_backup: Vault::has_valid_backup(path),
            notice: None,
            error: None,
        },
        Err(VaultError::UnsupportedVersion(v)) => VaultHealth {
            damaged: false,
            // Nunca ofrecer restaurar `.bak` sobre un baúl de una versión más nueva.
            has_valid_backup: false,
            notice: None,
            error: Some(
                format!(
                    "Este baúl es de una versión más nueva ({v}). Actualiza notes para abrirlo."
                )
                .into(),
            ),
        },
        Err(
            VaultError::NotAVault
            | VaultError::InvalidKdfParams
            | VaultError::WrongPasswordOrCorrupted,
        ) => {
            let has_valid_backup = Vault::has_valid_backup(path);
            if has_valid_backup {
                VaultHealth {
                    damaged: true,
                    has_valid_backup: true,
                    notice: Some(
                        "El archivo del baúl parece dañado, pero existe una copia anterior (.bak) \
                         válida."
                            .into(),
                    ),
                    error: None,
                }
            } else {
                VaultHealth {
                    damaged: true,
                    has_valid_backup: false,
                    notice: None,
                    error: Some(
                        "El archivo del baúl parece dañado y no hay ninguna copia de seguridad \
                         (.bak) válida."
                            .into(),
                    ),
                }
            }
        }
        Err(_) => VaultHealth {
            damaged: false,
            has_valid_backup: Vault::has_valid_backup(path),
            notice: None,
            error: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use notes_core::{KdfParams, Vault};

    use super::inspect_vault_health;

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("notes-app-{label}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn vault_health_detects_damaged_vault_and_valid_backup() {
        let dir = temp_dir("backup-health");
        let path = dir.join("prueba.vault");
        let kdf = KdfParams::with_costs(8, 1, 1).unwrap();
        let mut v = Vault::create_with_params(&path, b"pw", kdf).unwrap();
        v.add("una".into(), String::new()).unwrap();
        v.save().unwrap();
        drop(v);

        // Sano con `.bak` válida: sin avisos, pero sabe que hay copia.
        let healthy = inspect_vault_health(&path);
        assert!(!healthy.damaged);
        assert!(healthy.has_valid_backup);
        assert!(healthy.notice.is_none());
        assert!(healthy.error.is_none());

        // Principal dañado con `.bak` válida: avisa y habilita recuperación.
        fs::write(&path, b"corrupto").unwrap();
        let damaged = inspect_vault_health(&path);
        assert!(damaged.damaged);
        assert!(damaged.has_valid_backup);
        assert!(damaged.notice.is_some());
        assert!(damaged.error.is_none());

        // Principal de una versión futura: error claro y nunca ofrece `.bak`.
        let mut future = fs::read(Vault::backup_path(&path)).unwrap();
        future[8..10].copy_from_slice(&999u16.to_le_bytes());
        fs::write(&path, &future).unwrap();
        let newer = inspect_vault_health(&path);
        assert!(!newer.damaged);
        assert!(!newer.has_valid_backup);
        assert!(newer.error.is_some());

        // Principal dañado y sin `.bak`: error y sin recuperación.
        fs::write(&path, b"corrupto").unwrap();
        fs::remove_file(Vault::backup_path(&path)).unwrap();
        let lost = inspect_vault_health(&path);
        assert!(lost.damaged);
        assert!(!lost.has_valid_backup);
        assert!(lost.error.is_some());

        fs::remove_dir_all(dir).unwrap();
    }
}

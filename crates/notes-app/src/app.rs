//! Vista principal: pantalla de bloqueo y editor de notas.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{Error as VaultError, NoteId, Vault, Zeroizing};

use crate::hardening::Hardening;

/// Tiempo sin actividad tras el que el baúl se bloquea solo.
const AUTO_LOCK: Duration = Duration::from_secs(5 * 60);
/// Espera tras la última pulsación antes de cifrar y guardar.
const SAVE_DELAY: Duration = Duration::from_millis(600);
const MIN_PASSWORD_CHARS: usize = 10;

pub struct NotesApp {
    vault_path: PathBuf,
    screen: Screen,
    last_activity: Instant,
    /// Avisos de seguridad (protecciones que no se pudieron aplicar).
    warnings: Vec<SharedString>,
    _auto_lock: Task<()>,
}

enum Screen {
    Locked(Locked),
    Unlocked(Unlocked),
}

struct Locked {
    creating: bool,
    password: Entity<InputState>,
    confirm: Entity<InputState>,
    error: Option<SharedString>,
    busy: bool,
    _subs: Vec<Subscription>,
}

struct Unlocked {
    vault: Vault,
    editor: Option<Editor>,
    status: SharedString,
    confirm_delete: bool,
    pending_save: Option<Task<()>>,
}

/// Campos de edición de una nota. Se crean de nuevo al cambiar de nota o al bloquear,
/// para que el historial de deshacer nunca conserve texto de otra nota.
struct Editor {
    id: NoteId,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    dirty: bool,
    _subs: Vec<Subscription>,
}

impl NotesApp {
    pub fn new(
        vault_path: PathBuf,
        hardening: Hardening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut warnings: Vec<SharedString> =
            hardening.warnings.into_iter().map(Into::into).collect();
        if let Err(e) = crate::capture::exclude_from_capture(window) {
            warnings.push(format!("La ventana puede aparecer en capturas: {e}").into());
        }

        // Al cerrar la ventana, guardar lo pendiente antes de salir.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| this.flush(cx));
            }
            true
        });

        let auto_lock = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if matches!(this.screen, Screen::Unlocked(_))
                        && this.last_activity.elapsed() >= AUTO_LOCK
                    {
                        this.lock(window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let creating = !vault_path.exists();
        let screen = Screen::Locked(Self::locked_screen(creating, None, window, cx));
        Self {
            vault_path,
            screen,
            last_activity: Instant::now(),
            warnings,
            _auto_lock: auto_lock,
        }
    }

    // ---------- Bloqueo y desbloqueo ----------

    fn locked_screen(
        creating: bool,
        error: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Locked {
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(if creating {
                    "Elige una contraseña"
                } else {
                    "Contraseña"
                })
        });
        let confirm = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Repite la contraseña")
        });
        let on_enter = |this: &mut Self,
                        _: &Entity<InputState>,
                        ev: &InputEvent,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.submit_password(window, cx);
            }
        };
        let subs = vec![
            cx.subscribe_in(&password, window, on_enter),
            cx.subscribe_in(&confirm, window, on_enter),
        ];
        password.update(cx, |s, cx| s.focus(window, cx));
        Locked {
            creating,
            password,
            confirm,
            error,
            busy: false,
            _subs: subs,
        }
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
        cx.notify();

        // Argon2 tarda unos cientos de milisegundos: fuera del hilo de la interfaz.
        let path = self.vault_path.clone();
        let work = cx.background_executor().spawn(async move {
            if creating {
                Vault::create(path, password.as_bytes())
            } else {
                Vault::open(path, password.as_bytes())
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                this.finish_unlock(result, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_unlock(
        &mut self,
        result: Result<Vault, VaultError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(vault) => {
                self.last_activity = Instant::now();
                let first = newest_first(&vault).first().copied();
                self.screen = Screen::Unlocked(Unlocked {
                    vault,
                    editor: None,
                    status: "".into(),
                    confirm_delete: false,
                    pending_save: None,
                });
                if let Some(id) = first {
                    self.open_note(id, window, cx);
                }
            }
            Err(e) => {
                let creating = matches!(&self.screen, Screen::Locked(l) if l.creating);
                let msg = match e {
                    VaultError::WrongPasswordOrCorrupted => {
                        "Contraseña incorrecta o baúl dañado.".to_string()
                    }
                    other => other.to_string(),
                };
                // Pantalla nueva: el campo con la contraseña fallida se descarta entero.
                self.screen =
                    Screen::Locked(Self::locked_screen(creating, Some(msg.into()), window, cx));
            }
        }
        cx.notify();
    }

    /// Guarda lo pendiente, suelta el baúl (se borra de memoria) y vuelve a pedir contraseña.
    fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        self.screen = Screen::Locked(Self::locked_screen(false, None, window, cx));
        cx.notify();
    }

    // ---------- Edición ----------

    fn open_note(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(note) = u.vault.get(id) else {
            return;
        };
        let (title_text, body_text) = (note.title().to_string(), note.body().to_string());

        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Título")
                .default_value(title_text)
        });
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Escribe aquí…")
                .default_value(body_text)
        });
        let body_for_enter = body.clone();
        let subs = vec![
            cx.subscribe_in(
                &title,
                window,
                move |this, _, ev: &InputEvent, window, cx| {
                    match ev {
                        InputEvent::Change => this.on_edit(window, cx),
                        // Enter en el título pasa al cuerpo de la nota.
                        InputEvent::PressEnter { .. } => {
                            body_for_enter.update(cx, |s, cx| s.focus(window, cx))
                        }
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
        u.confirm_delete = false;
        u.editor = Some(Editor {
            id,
            title,
            body,
            dirty: false,
            _subs: subs,
        });
        cx.notify();
    }

    fn on_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.last_activity = Instant::now();
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(editor) = &mut u.editor else {
            return;
        };
        editor.dirty = true;
        u.status = "Sin guardar…".into();
        // Reemplazar la tarea anterior la cancela: solo se guarda tras una pausa al escribir.
        u.pending_save = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| this.flush(cx)).ok();
        }));
        cx.notify();
    }

    /// Copia el contenido de los campos a la nota y guarda el baúl cifrado.
    fn flush(&mut self, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.pending_save = None;
        let Some(editor) = &mut u.editor else {
            return;
        };
        if !editor.dirty {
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

    fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let result = u
            .vault
            .add(String::new(), String::new())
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

    fn delete_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(editor) = &u.editor else {
            return;
        };
        if !u.confirm_delete {
            u.confirm_delete = true;
            cx.notify();
            return;
        }
        let id = editor.id;
        u.editor = None;
        u.pending_save = None;
        u.confirm_delete = false;
        let result = u.vault.delete(id).and_then(|()| u.vault.save());
        u.status = match result {
            Ok(()) => "Nota eliminada".into(),
            Err(e) => format!("Error al eliminar: {e}").into(),
        };
        if let Some(next) = newest_first(&u.vault).first().copied() {
            self.open_note(next, window, cx);
        }
        cx.notify();
    }

    // ---------- Render ----------

    fn render_locked(&self, locked: &Locked, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let (heading, button) = if locked.creating {
            ("Crea tu baúl", "Crear baúl")
        } else {
            ("Baúl bloqueado", "Abrir")
        };

        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(380.))
            .p_6()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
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
            )
            .child(Input::new(&locked.password));

        if locked.creating {
            card = card.child(Input::new(&locked.confirm)).child(
                div().text_xs().text_color(theme.muted_foreground).child(
                    "Si olvidas la contraseña, las notas no se pueden recuperar. \
                         No se guarda en ningún sitio.",
                ),
            );
        }
        if let Some(err) = &locked.error {
            card = card.child(div().text_sm().text_color(theme.danger).child(err.clone()));
        }

        card = card.child(
            Button::new("unlock")
                .primary()
                .label(button)
                .loading(locked.busy)
                .on_click(cx.listener(|this, _, window, cx| this.submit_password(window, cx))),
        );

        div()
            .v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(theme.muted)
            .child(card)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(self.vault_path.display().to_string()),
            )
            .into_any_element()
    }

    fn render_unlocked(&self, u: &Unlocked, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = u.editor.as_ref().map(|e| e.id);

        let list = newest_first(&u.vault)
            .into_iter()
            .enumerate()
            .map(|(ix, id)| {
                let note = u.vault.get(id).expect("id de la lista");
                let title = if Some(id) == selected {
                    // El título en edición puede ir por delante de lo guardado.
                    u.editor
                        .as_ref()
                        .map(|e| e.title.read(cx).value().to_string())
                        .unwrap_or_default()
                } else {
                    note.title().to_string()
                };
                let (title, color) = if title.trim().is_empty() {
                    ("Sin título".to_string(), theme.muted_foreground)
                } else {
                    (title, theme.sidebar_foreground)
                };
                div()
                    .id(("note", ix))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .text_sm()
                    .text_color(color)
                    .truncate()
                    .when(Some(id) == selected, |d| d.bg(theme.sidebar_accent))
                    .hover(|s| s.bg(theme.sidebar_accent))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_note(id, window, cx)),
                    )
                    .child(title)
            });

        let sidebar = div()
            .v_flex()
            .w(px(250.))
            .h_full()
            .flex_none()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .p_3()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Notas"))
                    .child(
                        Button::new("new")
                            .tab_stop(false)
                            .ghost()
                            .small()
                            .label("+ Nueva")
                            .on_click(cx.listener(|this, _, window, cx| this.new_note(window, cx))),
                    ),
            )
            .child(
                div()
                    .id("note-list")
                    .v_flex()
                    .flex_1()
                    .gap_1()
                    .px_2()
                    .overflow_y_scroll()
                    .children(list),
            )
            .child(
                div().p_3().child(
                    Button::new("lock")
                        .tab_stop(false)
                        .outline()
                        .small()
                        .w_full()
                        .label("Bloquear")
                        .on_click(cx.listener(|this, _, window, cx| this.lock(window, cx))),
                ),
            );

        let main = match &u.editor {
            Some(editor) => div()
                .v_flex()
                .flex_1()
                .h_full()
                .p_4()
                .gap_3()
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .items_center()
                        .child(div().flex_1().child(Input::new(&editor.title)))
                        .child(
                            Button::new("delete")
                                .tab_stop(false)
                                .when(u.confirm_delete, |b| b.danger())
                                .when(!u.confirm_delete, |b| b.ghost())
                                .small()
                                .label(if u.confirm_delete {
                                    "¿Eliminar? Confirmar"
                                } else {
                                    "Eliminar"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.delete_current(window, cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(Textarea::new(&editor.body).h(relative(1.))),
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
                        .on_click(cx.listener(|this, _, window, cx| this.new_note(window, cx))),
                ),
        };

        let status_bar = div()
            .h_flex()
            .justify_between()
            .px_4()
            .py_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_t_1()
            .border_color(theme.border)
            .child(u.status.clone())
            .child(format!(
                "Se bloquea tras {} min sin actividad",
                AUTO_LOCK.as_secs() / 60
            ));

        div()
            .v_flex()
            .size_full()
            .child(div().h_flex().flex_1().min_h_0().child(sidebar).child(main))
            .child(status_bar)
            .into_any_element()
    }
}

impl Render for NotesApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let body = match &self.screen {
            Screen::Locked(l) => self.render_locked(l, cx),
            Screen::Unlocked(u) => self.render_unlocked(u, cx),
        };

        div()
            .v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            // Cualquier tecla o clic cuenta como actividad para el autobloqueo.
            .capture_key_down(cx.listener(|this, _, _, _| this.last_activity = Instant::now()))
            .capture_any_mouse_down(
                cx.listener(|this, _, _, _| this.last_activity = Instant::now()),
            )
            .children(self.warnings.iter().map(|w| {
                div()
                    .px_4()
                    .py_1()
                    .text_xs()
                    .bg(theme.warning)
                    .text_color(theme.warning_foreground)
                    .child(w.clone())
            }))
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// Notas de más reciente a más antigua según su creación (estable mientras se edita).
fn newest_first(vault: &Vault) -> Vec<NoteId> {
    let mut v: Vec<_> = vault
        .notes()
        .iter()
        .map(|n| (n.created(), n.id()))
        .collect();
    v.sort_by(|a, b| b.cmp(a));
    v.into_iter().map(|(_, id)| id).collect()
}

//! Nota rápida: una ventana pequeña que abre el atajo global (⌃⌥N de fábrica, ver
//! global_hotkey.rs) para apuntar algo sin buscar la ventana principal. Cada vez es una
//! nota nueva, suelta, con la primera línea como título. Se guarda sola, cifrada en el baúl
//! abierto, mientras se escribe y al cerrarla (Esc, ⌘↩ o el botón de cerrar).
//!
//! Si el baúl está bloqueado, el atajo trae la ventana principal para desbloquearlo y la
//! nota rápida se abre al hacerlo.
//!
//! Tiene las mismas protecciones que la ventana principal: queda fuera de las capturas, la
//! app entera va sin accesibilidad y descarta la entrada sintética, la entrada segura está
//! activa mientras la ventana está delante y copiar o cortar pasan por clipboard.rs. Al
//! bloquear (a mano, por inactividad o al suspender) se guarda y se cierra.

use std::time::Duration;

use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{NoteId, Zeroizing};

use crate::global_hotkey::GlobalHotkey;
use crate::i18n::{self, Text, tr};
use crate::markdown_editor::{MarkdownEditor, MarkdownEditorEvent};
use crate::system_lock::Clock;
use crate::trf;

use super::{NotesApp, Screen};

/// Tamaño de la ventana de la nota rápida.
const WIDTH: f32 = 520.;
const HEIGHT: f32 = 340.;
/// Cuánto se espera sin teclear antes de guardar.
const SAVE_DELAY: Duration = Duration::from_millis(800);

/// Estado de la ventana de nota rápida y de su atajo global del sistema.
pub(super) struct QuickNoteState {
    pub(super) window: Option<(AnyWindowHandle, Entity<QuickNote>)>,
    /// Apertura en curso: la ventana se crea en otra vuelta del bucle de eventos, y mientras
    /// tanto no se pide otra.
    pub(super) opening: Option<Task<()>>,
    /// Si se pidió abrirla con el baúl bloqueado: se abrirá al desbloquear.
    pub(super) pending: bool,
    /// Si la ventana de la nota rápida está delante (entrada segura).
    pub(super) active: bool,
    /// Atajo en todo el sistema y aviso si no se pudo registrar.
    pub(super) hotkey: GlobalHotkey,
    pub(super) hotkey_problem: Option<SharedString>,
    pub(super) _events: Task<()>,
}

pub(super) struct QuickNote {
    app: WeakEntity<NotesApp>,
    doc: Entity<MarkdownEditor>,
    /// La nota del baúl, en cuanto se ha guardado algo.
    note: Option<NoteId>,
    dirty: bool,
    _pending_save: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl QuickNote {
    fn new(
        app: WeakEntity<NotesApp>,
        doc: Entity<MarkdownEditor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subs = vec![
            cx.subscribe_in(&doc, window, |this, _, ev: &MarkdownEditorEvent, _, cx| {
                if let MarkdownEditorEvent::Changed = ev {
                    this.on_edit(cx);
                }
            }),
            // Entrada segura mientras esta ventana está delante (ver secure_input.rs).
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                this.app
                    .update(cx, |app, cx| app.set_quick_note_active(active, cx))
                    .ok();
            }),
        ];
        // El botón rojo de la ventana: guardar antes de cerrar.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| this.finish(cx));
            }
            true
        });
        doc.update(cx, |d, cx| d.focus(window, cx));
        Self {
            app,
            doc,
            note: None,
            dirty: false,
            _pending_save: None,
            _subs: subs,
        }
    }

    fn on_edit(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.touch(cx);
        self._pending_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| this.save(cx)).ok();
        }));
    }

    /// Lo que se teclea aquí también cuenta como actividad para el autobloqueo.
    fn touch(&self, cx: &mut Context<Self>) {
        self.app
            .update(cx, |app, _| app.last_activity = Clock::now())
            .ok();
    }

    /// Guarda lo escrito en el baúl (una nota nueva la primera vez).
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        self._pending_save = None;
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let (title, body) = self.doc.read(cx).split_note();
        let note = self.note;
        self.note = self
            .app
            .update(cx, |app, cx| app.save_quick_note(note, title, body, cx))
            .ok()
            .flatten();
    }

    /// Guarda y avisa a la app de que la ventana se va.
    fn finish(&mut self, cx: &mut Context<Self>) {
        self.save(cx);
        self.app
            .update(cx, |app, cx| app.quick_note_closed(cx))
            .ok();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish(cx);
        window.remove_window();
    }

    /// Copiar y cortar pasan por clipboard.rs, como en la ventana principal.
    fn copy(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let text: Zeroizing<String> = self.doc.read(cx).selected_text();
        if text.is_empty() {
            return;
        }
        let copied = self
            .app
            .update(cx, |app, cx| app.copy_protected(&text, cx))
            .unwrap_or(false);
        if copied && cut {
            window.dispatch_action(Box::new(crate::app::Backspace), cx);
        }
    }
}

impl Render for QuickNote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mac_chrome = cfg!(target_os = "macos") && !window.is_fullscreen();
        div()
            .v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .capture_action(
                cx.listener(|this, _: &super::CopyAction, window, cx| this.copy(false, window, cx)),
            )
            .capture_action(
                cx.listener(|this, _: &super::CutAction, window, cx| this.copy(true, window, cx)),
            )
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.touch(cx)))
            // Esc o ⌘↩ (Ctrl+Intro) guardan y cierran.
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                let primary = if cfg!(target_os = "macos") {
                    k.modifiers.platform
                } else {
                    k.modifiers.control
                };
                let plain = !(k.modifiers.platform
                    || k.modifiers.control
                    || k.modifiers.alt
                    || k.modifiers.shift);
                if (plain && k.key == "escape") || (primary && k.key == "enter") {
                    cx.stop_propagation();
                    this.close(window, cx);
                }
            }))
            .when(mac_chrome, |d| {
                // Espacio para los botones de la ventana y zona para arrastrarla.
                d.child(
                    div()
                        .h(px(32.))
                        .w_full()
                        .flex_none()
                        .h_flex()
                        .justify_center()
                        .items_center()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .window_control_area(WindowControlArea::Drag)
                        .child(tr("Nota rápida", "Quick note")),
                )
            })
            .child(div().flex_1().min_h_0().child(self.doc.clone()))
            .child(
                div()
                    .h_flex()
                    .justify_end()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(if cfg!(target_os = "macos") {
                        tr(
                            "Se guarda sola, cifrada · Esc o ⌘↩ para cerrar",
                            "Saved automatically, encrypted · Esc or ⌘↩ to close",
                        )
                    } else {
                        tr(
                            "Se guarda sola, cifrada · Esc o Ctrl+Intro para cerrar",
                            "Saved automatically, encrypted · Esc or Ctrl+Enter to close",
                        )
                    }),
            )
    }
}

impl NotesApp {
    /// El atajo de la nota rápida: con el baúl abierto, abre (o trae) su ventana; si está
    /// bloqueado, trae la ventana principal para desbloquearlo y la abre después.
    pub(super) fn quick_note_requested(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.activate(true);
        match &self.screen {
            Screen::Unlocked(_) => self.open_quick_note(cx),
            Screen::Locked(_) => {
                self.quick_note.pending = true;
                window.activate_window();
            }
            Screen::Closing => {}
        }
    }

    pub(super) fn open_quick_note(&mut self, cx: &mut Context<Self>) {
        self.quick_note.pending = false;
        if let Some((handle, view)) = &self.quick_note.window {
            let view = view.clone();
            handle
                .update(cx, |_, window, cx| {
                    window.activate_window();
                    view.update(cx, |v, cx| v.doc.update(cx, |d, cx| d.focus(window, cx)));
                })
                .ok();
            return;
        }
        if self.quick_note.opening.is_some() {
            return;
        }
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let (spell_lang, ignored_words) = (self.spell_lang, u.ignored_words.clone());
        let app = cx.entity().downgrade();
        #[cfg(target_os = "macos")]
        let titlebar = TitlebarOptions {
            title: Some(tr("Nota rápida", "Quick note").into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.), px(10.))),
        };
        #[cfg(not(target_os = "macos"))]
        let titlebar = TitlebarOptions {
            title: Some(tr("Nota rápida", "Quick note").into()),
            ..Default::default()
        };
        let options = WindowOptions {
            kind: WindowKind::Floating,
            is_minimizable: false,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(WIDTH), px(HEIGHT)),
                cx,
            ))),
            titlebar: Some(titlebar),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, move |window, cx| {
            let warning = crate::capture::exclude_from_capture(window).err().map(|e| {
                Text::after(
                    "La nota rápida puede aparecer en capturas: ",
                    "The quick note may appear in screen captures: ",
                    &e,
                )
            });
            let doc =
                cx.new(|cx| MarkdownEditor::new("", "", false, spell_lang, ignored_words, cx));
            let view = cx.new(|cx| QuickNote::new(app.clone(), doc, window, cx));
            // Se apunta aquí y no al acabar la tarea: entre medias la app podría bloquearse
            // sin saber que esta ventana existe, y se quedaría abierta. Si ya se ha bloqueado,
            // se cierra: soltar la tarea no siempre llega a tiempo de cancelarla.
            let opened = (window.window_handle(), view.clone());
            app.update(cx, |app, cx| {
                app.quick_note.window = Some(opened);
                if let Some(warning) = warning
                    && !app.warnings.contains(&warning)
                {
                    app.warnings.push(warning);
                }
                if !matches!(app.screen, Screen::Unlocked(_)) {
                    app.close_quick_note(cx);
                }
                cx.notify();
            })
            .ok();
            view
        });
        self.quick_note.opening = Some(cx.spawn(async move |this, cx| {
            let opened = opened.await;
            this.update(cx, |app, cx| {
                app.quick_note.opening = None;
                if let (Err(e), Screen::Unlocked(u)) = (opened, &mut app.screen) {
                    u.status = trf!(
                        "No se pudo abrir la nota rápida: {e}",
                        "Could not open the quick note: {e}"
                    )
                    .into();
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Guarda la nota rápida: la crea la primera vez (suelta) y después la actualiza.
    /// Devuelve su id, o `None` si no hay nada que guardar.
    fn save_quick_note(
        &mut self,
        note: Option<NoteId>,
        title: String,
        body: String,
        cx: &mut Context<Self>,
    ) -> Option<NoteId> {
        let Screen::Unlocked(u) = &mut self.screen else {
            return note;
        };
        // Si se borró desde la ventana principal mientras tanto, se vuelve a crear.
        let existing = note.filter(|id| u.vault.get(*id).is_some_and(|n| !n.in_trash()));
        if existing.is_none() && title.trim().is_empty() && body.trim().is_empty() {
            return None;
        }
        let result = match existing {
            Some(id) => u.vault.update(id, title, body).map(|()| id),
            None => u.vault.add(title, body),
        }
        .and_then(|id| u.vault.save().map(|()| id));
        match result {
            Ok(id) => {
                u.status = tr(
                    "Nota rápida guardada y cifrada",
                    "Quick note saved and encrypted",
                )
                .into();
                cx.notify();
                Some(id)
            }
            Err(e) => {
                let e = i18n::vault_error(&e);
                u.status = trf!(
                    "Error al guardar la nota rápida: {e}",
                    "Error saving the quick note: {e}"
                )
                .into();
                cx.notify();
                existing
            }
        }
    }

    fn quick_note_closed(&mut self, cx: &mut Context<Self>) {
        self.quick_note.window = None;
        self.set_quick_note_active(false, cx);
    }

    fn set_quick_note_active(&mut self, active: bool, cx: &mut Context<Self>) {
        self.quick_note.active = active;
        self.apply_secure_input(cx);
    }

    /// Guarda lo escrito en la nota rápida y cierra su ventana (al bloquear o salir).
    pub(super) fn close_quick_note(&mut self, cx: &mut Context<Self>) {
        // Si aún se estaba abriendo, se cierra sola al crearse (ver `open_quick_note`).
        self.quick_note.opening = None;
        let Some((handle, view)) = self.quick_note.window.take() else {
            return;
        };
        // Sin pasar por `QuickNote::save`, que volvería a entrar en `NotesApp`.
        let (note, dirty, (title, body)) = {
            let v = view.read(cx);
            (v.note, v.dirty, v.doc.read(cx).split_note())
        };
        if dirty {
            let saved = self.save_quick_note(note, title, body, cx);
            view.update(cx, |v, _| {
                v.note = saved;
                v.dirty = false;
                v._pending_save = None;
            });
        }
        self.set_quick_note_active(false, cx);
        // La ventana se cierra después: ahora puede estar ocupada repartiendo este evento.
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        });
    }
}

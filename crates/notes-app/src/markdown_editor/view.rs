//! Vista GPUI del editor Markdown propio (`MarkdownEditor`): estado agrupado, API
//! pública, búsqueda en la nota, parpadeo del cursor y `Render`.
//!
//! El resto vive en submódulos hermanos: `layout.rs` (geometría y moldeado), `paint.rs`
//! (pintado en canvas), `input.rs` (teclado, ratón, arrastre e IME) y `spell.rs`
//! (corrector ortográfico).

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::*;
use notes_core::Zeroizing;

use crate::spellcheck::{IgnoredWords, SpellLang};

use super::buffer::Buffer;
use super::input::DragState;
use super::layout::{EditorLayout, prepaint_editor};
use super::paint::paint_editor;
use super::spell::{SPELLCHECK_DEBOUNCE_MS, SpellState};

const CARET_BLINK_MS: u64 = 530;

/// Eventos emitidos por el editor hacia `NotesApp`.
#[derive(Clone, Debug)]
pub enum MarkdownEditorEvent {
    /// El texto cambió (dispara autoguardado y actualiza la barra lateral).
    Changed,
    /// El ratón entró en un enlace seguro (`Some(url)`) o salió de él (`None`).
    HoverLink(Option<String>),
}

/// Estado de búsqueda dentro de la nota (`⌘F`).
#[derive(Default)]
pub(super) struct SearchState {
    pub(super) query: String,
    pub(super) matches: Vec<Range<usize>>,
    pub(super) active: Option<usize>,
}

/// Estado del parpadeo del cursor.
pub(super) struct BlinkState {
    pub(super) visible: bool,
    pub(super) epoch: usize,
    pub(super) _task: Option<Task<()>>,
}

impl Default for BlinkState {
    fn default() -> Self {
        Self {
            visible: true,
            epoch: 0,
            _task: None,
        }
    }
}

/// Editor Markdown propio con buffer `Zeroizing`, Live Preview e IME nativo.
pub struct MarkdownEditor {
    pub(super) buffer: Buffer,
    /// Versión incremental del texto para invalidar la caché de layout moldeado.
    pub(super) content_rev: u64,
    pub(super) readonly: bool,
    /// Modo «Ver Markdown sin formato»: muestra todas las líneas con su sintaxis visible.
    pub(super) raw_mode: bool,
    pub(super) focus_handle: FocusHandle,
    pub(super) scroll_y: Pixels,
    /// Pedir que el siguiente `prepaint` desplace el scroll para enseñar el cursor.
    pub(super) reveal_caret: bool,
    /// Columna horizontal preferida al pulsar ↑ / ↓.
    pub(super) goal_x: Option<Pixels>,
    pub(super) drag: DragState,
    pub(super) scrollbar_hovered: bool,
    pub(super) hovered_link: Option<String>,
    pub(super) primary_mod_held: bool,
    pub(super) blink: BlinkState,
    pub(super) search: SearchState,
    pub(super) spell: SpellState,
    pub(super) layout: Rc<RefCell<EditorLayout>>,
}

impl EventEmitter<MarkdownEditorEvent> for MarkdownEditor {}

impl Focusable for MarkdownEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Drop for MarkdownEditor {
    fn drop(&mut self) {
        self.drag.flag.set(false);
        self.spell.clear();
        self.layout.borrow_mut().clear();
    }
}

impl MarkdownEditor {
    pub fn new(
        title: &str,
        body: &str,
        readonly: bool,
        spell_lang: SpellLang,
        ignored_words: Arc<IgnoredWords>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut buffer = Buffer::from_note(title, body);
        // Al abrir una nota ya existente, colocar el cursor al inicio.
        buffer.set_cursor(0);
        let doc_len = buffer.len();
        let line_count = buffer.line_ranges().len();
        let mut editor = Self {
            buffer,
            content_rev: 0,
            readonly,
            raw_mode: false,
            focus_handle: cx.focus_handle(),
            scroll_y: px(0.),
            reveal_caret: false,
            goal_x: None,
            drag: DragState::default(),
            scrollbar_hovered: false,
            hovered_link: None,
            primary_mod_held: false,
            blink: BlinkState::default(),
            search: SearchState::default(),
            spell: SpellState::new(spell_lang, ignored_words, doc_len, line_count),
            layout: Rc::new(RefCell::new(EditorLayout::default())),
        };
        editor.schedule_spellcheck(Duration::ZERO, cx);
        editor
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.reset_blink(cx);
        cx.notify();
    }

    pub fn title(&self) -> String {
        self.buffer.title().to_string()
    }

    pub fn split_note(&self) -> (String, String) {
        self.buffer.split_note()
    }

    pub fn selected_text(&self) -> Zeroizing<String> {
        self.buffer.selected_text()
    }

    pub fn raw_mode(&self) -> bool {
        self.raw_mode
    }

    pub fn set_raw_mode(&mut self, raw: bool, cx: &mut Context<Self>) {
        if self.raw_mode != raw {
            self.raw_mode = raw;
            self.close_spell_menu(false, cx);
            self.clear_hovered_link(cx);
            cx.notify();
        }
    }

    // ---------- Formato desde la barra plegable ----------

    fn apply_format(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Buffer) -> bool,
    ) {
        if self.readonly {
            return;
        }
        window.focus(&self.focus_handle, cx);
        if f(&mut self.buffer) {
            self.clear_spell_errors();
            self.mark_edited(window, cx);
        } else {
            self.reset_blink(cx);
            cx.notify();
        }
    }

    pub fn toggle_heading(&mut self, level: u8, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, |b| b.toggle_heading(level));
    }

    pub fn toggle_bold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, |b| b.toggle_wrap("**", "**"));
    }

    pub fn toggle_italic(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, |b| b.toggle_wrap("*", "*"));
    }

    pub fn toggle_strike(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, |b| b.toggle_wrap("~~", "~~"));
    }

    pub fn toggle_inline_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, |b| b.toggle_wrap("`", "`"));
    }

    pub fn toggle_bullet_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, Buffer::toggle_bullet_list);
    }

    pub fn toggle_ordered_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, Buffer::toggle_ordered_list);
    }

    pub fn toggle_task_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, Buffer::toggle_task_list);
    }

    pub fn toggle_quote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, Buffer::toggle_quote);
    }

    pub fn insert_code_block(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, Buffer::insert_code_block);
    }

    pub fn insert_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_format(window, cx, Buffer::insert_link);
    }

    /// Inserta texto pegado sustituyendo la composición IME o la selección actual.
    pub fn paste_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let range = self
            .buffer
            .marked_range()
            .unwrap_or_else(|| self.buffer.selection());
        if self.buffer.replace_range(range, text) {
            self.clear_spell_errors();
            self.mark_edited(window, cx);
        }
    }

    pub(super) fn clear_hovered_link(&mut self, cx: &mut Context<Self>) {
        if self.hovered_link.take().is_some() {
            cx.emit(MarkdownEditorEvent::HoverLink(None));
        }
    }

    // ---------- Búsqueda en la nota (⌘F) ----------

    pub fn set_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.search.query = query;
        self.recompute_search(true);
        cx.notify();
    }

    pub fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search.query.clear();
        self.search.matches.clear();
        self.search.active = None;
        cx.notify();
    }

    pub fn next_search_match(&mut self, cx: &mut Context<Self>) {
        let total = self.search.matches.len();
        if total == 0 {
            return;
        }
        let next = match self.search.active {
            Some(i) => (i + 1) % total,
            None => 0,
        };
        self.jump_to_match(next, cx);
    }

    pub fn previous_search_match(&mut self, cx: &mut Context<Self>) {
        let total = self.search.matches.len();
        if total == 0 {
            return;
        }
        let prev = match self.search.active {
            Some(0) | None => total - 1,
            Some(i) => i - 1,
        };
        self.jump_to_match(prev, cx);
    }

    /// `(coincidencia_actual_1based, total)` para la barra de búsqueda.
    pub fn search_progress(&self) -> (usize, usize) {
        let total = self.search.matches.len();
        let current = self.search.active.map_or(0, |i| i + 1);
        (current, total)
    }

    fn recompute_search(&mut self, jump: bool) {
        if self.search.query.is_empty() {
            self.search.matches.clear();
            self.search.active = None;
            return;
        }
        self.search.matches = self.buffer.find_matches(&self.search.query);
        if self.search.matches.is_empty() {
            self.search.active = None;
            return;
        }
        let head = self.buffer.head();
        let best = self
            .search
            .matches
            .iter()
            .position(|r| r.start >= head)
            .unwrap_or(0);
        self.search.active = Some(best);
        if jump {
            let target = self.search.matches[best].clone();
            self.buffer.set_selection(target.start, target.end);
            self.reveal_caret = true;
        }
    }

    fn jump_to_match(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.search.active = Some(ix);
        if let Some(range) = self.search.matches.get(ix).cloned() {
            self.buffer.set_selection(range.start, range.end);
            self.reveal_caret = true;
        }
        cx.notify();
    }

    // ---------- Notificaciones y parpadeo ----------

    pub(super) fn mark_edited(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.content_rev = self.content_rev.wrapping_add(1);
        self.close_spell_menu(false, cx);
        self.spell.pending_click = None;
        self.spell.suppress_word_at_caret = true;
        self.adjust_spell_errors_on_edit();
        self.schedule_spellcheck(Duration::from_millis(SPELLCHECK_DEBOUNCE_MS), cx);
        self.goal_x = None;
        self.reveal_caret = true;
        self.recompute_search(false);
        self.reset_blink(cx);
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(MarkdownEditorEvent::Changed);
        cx.notify();
    }

    pub(super) fn mark_selection_moved(
        &mut self,
        clear_goal_x: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.mark_selection_moved_with_reveal(clear_goal_x, true, window, cx);
    }

    pub(super) fn mark_selection_moved_with_reveal(
        &mut self,
        clear_goal_x: bool,
        reveal: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.close_spell_menu(false, cx);
        self.spell.suppress_word_at_caret = false;
        if clear_goal_x {
            self.goal_x = None;
        }
        if reveal {
            self.reveal_caret = true;
        }
        self.reset_blink(cx);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn reset_blink(&mut self, cx: &mut Context<Self>) {
        self.blink.visible = true;
        self.blink.epoch = self.blink.epoch.wrapping_add(1);
        let epoch = self.blink.epoch;
        if self.readonly {
            self.blink._task = None;
            return;
        }
        self.blink._task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(CARET_BLINK_MS))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.blink.epoch != epoch {
                            return false;
                        }
                        this.blink.visible = !this.blink.visible;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }
}

impl Render for MarkdownEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let layout_cell = self.layout.clone();
        let link_cursor = self.hovered_link.is_some() && self.primary_mod_held;
        let sb_cursor = self.scrollbar_hovered || self.drag.mode.is_scrollbar();

        let root = div()
            .id("markdown-editor")
            .relative()
            .size_full()
            .overflow_hidden();
        let root = if sb_cursor {
            root.cursor_default()
        } else if link_cursor {
            root.cursor_pointer()
        } else {
            root.cursor_text()
        };

        root.track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::handle_backspace_action))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_hover(cx.listener(Self::on_hover))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(Self::on_secondary_mouse_down),
            )
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        prepaint_editor(&entity, &layout_cell, bounds, window, cx)
                    },
                    move |bounds, entity, window, cx| paint_editor(&entity, bounds, window, cx),
                )
                .size_full(),
            )
            .children(self.render_spell_menu(cx))
    }
}

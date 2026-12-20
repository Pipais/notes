//! Entrada de teclado, ratón, arrastre con autoscroll, barra de desplazamiento e IME
//! (`EntityInputHandler`) del editor Markdown.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::{Backspace, Copy as CopyAction, Cut as CutAction};
use gpui_kit::*;

use super::layout::{edge_autoscroll_delta, px_f32, scroll_y_for_thumb_top, utf16_to_utf8_in_str};
use super::markdown::is_safe_link_url;
use super::view::{MarkdownEditor, MarkdownEditorEvent};

const DRAG_AUTOSCROLL_MS: u64 = 16;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum DragMode {
    #[default]
    None,
    /// Arrastrar carácter a carácter (clic simple).
    Char,
    /// Arrastrar palabra a palabra (doble clic y arrastrar).
    Word(Range<usize>),
    /// Arrastrar línea a línea (triple clic y arrastrar).
    Line(Range<usize>),
    /// Arrastrar el pulgar de la barra de desplazamiento.
    Scrollbar { grab_offset_y: Pixels },
}

impl DragMode {
    pub(super) fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub(super) fn is_selection(&self) -> bool {
        matches!(self, Self::Char | Self::Word(_) | Self::Line(_))
    }

    pub(super) fn is_scrollbar(&self) -> bool {
        matches!(self, Self::Scrollbar { .. })
    }
}

/// Estado del arrastre de selección o de la barra de desplazamiento.
pub(super) struct DragState {
    pub(super) mode: DragMode,
    /// Bandera compartida con el listener de ventana para capturar arrastres desde el
    /// primer fotograma sin coste cuando no se está arrastrando.
    pub(super) flag: Rc<Cell<bool>>,
    pub(super) start_y: Pixels,
    pub(super) pos: Point<Pixels>,
    pub(super) moved: bool,
    pub(super) scroll_epoch: usize,
    pub(super) _scroll_task: Option<Task<()>>,
}

impl Default for DragState {
    fn default() -> Self {
        Self {
            mode: DragMode::None,
            flag: Rc::new(Cell::new(false)),
            start_y: px(0.),
            pos: point(px(0.), px(0.)),
            moved: false,
            scroll_epoch: 0,
            _scroll_task: None,
        }
    }
}

pub(super) fn primary_link_modifier(m: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform && !m.control && !m.alt
    } else {
        m.control && !m.platform && !m.alt
    }
}

impl MarkdownEditor {
    pub(super) fn handle_backspace_action(
        &mut self,
        _: &Backspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.readonly {
            return;
        }
        if self.buffer.backspace() {
            self.mark_edited(window, cx);
        }
    }

    pub(super) fn on_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        let key = ks.key.as_str();
        let m = ks.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.platform && !m.control && !m.alt
        } else {
            m.control && !m.platform && !m.alt
        };
        let word_mod = if cfg!(target_os = "macos") {
            m.alt && !m.platform && !m.control
        } else {
            m.control && !m.platform && !m.alt
        };

        if key == "escape" && self.spell.menu.is_some() {
            self.close_spell_menu(true, cx);
            cx.stop_propagation();
            return;
        }

        // Copiar y cortar pasan siempre por `NotesApp::copy_selection` -> `clipboard.rs`.
        if primary && !m.shift && key == "c" {
            window.dispatch_action(Box::new(CopyAction), cx);
            cx.stop_propagation();
            return;
        }
        if primary && !m.shift && key == "x" {
            window.dispatch_action(Box::new(CutAction), cx);
            cx.stop_propagation();
            return;
        }
        if primary && !m.shift && key == "a" {
            self.buffer.select_all();
            self.mark_selection_moved_with_reveal(true, false, window, cx);
            cx.stop_propagation();
            return;
        }

        // Navegación (funciona también en solo lectura para poder seleccionar y copiar).
        match key {
            "left" => {
                if cfg!(target_os = "macos") && m.platform && !m.control && !m.alt {
                    self.buffer.move_line_start(m.shift);
                } else if word_mod {
                    self.buffer.move_word_left(m.shift);
                } else {
                    self.buffer.move_left(m.shift);
                }
                self.mark_selection_moved(true, window, cx);
                cx.stop_propagation();
                return;
            }
            "right" => {
                if cfg!(target_os = "macos") && m.platform && !m.control && !m.alt {
                    self.buffer.move_line_end(m.shift);
                } else if word_mod {
                    self.buffer.move_word_right(m.shift);
                } else {
                    self.buffer.move_right(m.shift);
                }
                self.mark_selection_moved(true, window, cx);
                cx.stop_propagation();
                return;
            }
            "up" => {
                if cfg!(target_os = "macos") && m.platform && !m.control && !m.alt {
                    self.buffer.move_doc_start(m.shift);
                    self.mark_selection_moved(true, window, cx);
                } else {
                    self.move_vertical(-1, m.shift, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "down" => {
                if cfg!(target_os = "macos") && m.platform && !m.control && !m.alt {
                    self.buffer.move_doc_end(m.shift);
                    self.mark_selection_moved(true, window, cx);
                } else {
                    self.move_vertical(1, m.shift, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "home" => {
                if primary {
                    self.buffer.move_doc_start(m.shift);
                } else {
                    self.buffer.move_line_start(m.shift);
                }
                self.mark_selection_moved(true, window, cx);
                cx.stop_propagation();
                return;
            }
            "end" => {
                if primary {
                    self.buffer.move_doc_end(m.shift);
                } else {
                    self.buffer.move_line_end(m.shift);
                }
                self.mark_selection_moved(true, window, cx);
                cx.stop_propagation();
                return;
            }
            "pageup" | "pagedown" if !m.control && !m.platform && !m.alt => {
                let dir = if key == "pageup" { -1 } else { 1 };
                self.move_page(dir, m.shift, window, cx);
                cx.stop_propagation();
                return;
            }
            _ => {}
        }

        if self.readonly {
            return;
        }

        // Pegar (⌘V / Ctrl+V). `NotesApp::try_paste_into_note` atiende antes las imágenes y
        // delega el texto aquí para no leer el portapapeles dos veces; este respaldo queda por
        // si el evento llega directamente al editor.
        if primary && !m.shift && key == "v" {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                self.paste_text(&text, window, cx);
            }
            cx.stop_propagation();
            return;
        }

        // Deshacer / Rehacer.
        if primary && key == "z" {
            let changed = if m.shift {
                self.buffer.redo()
            } else {
                self.buffer.undo()
            };
            if changed {
                self.clear_spell_errors();
                self.mark_edited(window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if !cfg!(target_os = "macos") && primary && !m.shift && key == "y" {
            if self.buffer.redo() {
                self.clear_spell_errors();
                self.mark_edited(window, cx);
            }
            cx.stop_propagation();
            return;
        }

        // Atajos de formato Markdown: ⌘B, ⌘I, ⌘E, ⇧⌘X, ⌘K.
        if primary && !m.shift {
            let formatted = match key {
                "b" => self.buffer.toggle_wrap("**", "**"),
                "i" => self.buffer.toggle_wrap("*", "*"),
                "e" => self.buffer.toggle_wrap("`", "`"),
                "k" => self.buffer.insert_link(),
                _ => false,
            };
            if formatted {
                self.clear_spell_errors();
                self.mark_edited(window, cx);
                cx.stop_propagation();
                return;
            }
        }
        if primary && m.shift {
            let formatted = match key {
                "x" => self.buffer.toggle_wrap("~~", "~~"),
                // En Linux/Windows, Ctrl+B por defecto pliega la barra lateral; Ctrl+Mayús+B
                // queda disponible para negrita aunque no se cambie aquel atajo.
                "b" if !cfg!(target_os = "macos") => self.buffer.toggle_wrap("**", "**"),
                _ => false,
            };
            if formatted {
                self.clear_spell_errors();
                self.mark_edited(window, cx);
                cx.stop_propagation();
                return;
            }
        }

        // Borrado, Enter y Tab (solo cuando no hay composición IME abierta).
        if self.buffer.marked_range().is_some() {
            return;
        }
        match key {
            "backspace" => {
                let changed = if cfg!(target_os = "macos") && m.platform && !m.control && !m.alt {
                    self.buffer.delete_to_line_start()
                } else if word_mod {
                    self.buffer.delete_word_backward()
                } else {
                    self.buffer.backspace()
                };
                if changed {
                    self.mark_edited(window, cx);
                }
                cx.stop_propagation();
            }
            "delete" => {
                let changed = if word_mod {
                    self.buffer.delete_word_forward()
                } else {
                    self.buffer.delete_forward()
                };
                if changed {
                    self.mark_edited(window, cx);
                }
                cx.stop_propagation();
            }
            "enter" | "return" if !m.platform && !m.control && !m.alt => {
                if self.buffer.insert_newline_smart() {
                    self.mark_edited(window, cx);
                }
                cx.stop_propagation();
            }
            "tab" if !m.platform && !m.control && !m.alt => {
                if self.buffer.indent(m.shift) {
                    self.mark_edited(window, cx);
                }
                // Siempre interceptar Tab para que el foco nunca salte a botones al escribir.
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn move_vertical(
        &mut self,
        dir: i32,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let layout = self.layout.borrow();
        let Some((caret_pos, caret_h)) = layout.caret_rect(self.buffer.head()) else {
            return;
        };
        let target_x = self.goal_x.unwrap_or(caret_pos.x);
        self.goal_x = Some(target_x);

        let target_y = if dir < 0 {
            caret_pos.y - px(6.)
        } else {
            caret_pos.y + caret_h + px(6.)
        };

        let first_top = layout.lines.first().map_or(layout.bounds.origin.y, |l| {
            layout.bounds.origin.y + l.content_y - layout.scroll_y
        });
        let last_bottom = layout.lines.last().map_or(first_top, |l| {
            layout.bounds.origin.y + l.content_y + l.text_height - layout.scroll_y
        });

        let new_offset = if dir < 0 && target_y < first_top {
            0
        } else if dir > 0 && target_y > last_bottom {
            self.buffer.len()
        } else {
            layout.doc_offset_for_point(point(target_x, target_y))
        };
        drop(layout);

        if extend {
            self.buffer.set_selection(self.buffer.anchor(), new_offset);
        } else {
            self.buffer.set_cursor(new_offset);
        }
        self.mark_selection_moved(false, window, cx);
    }

    fn move_page(&mut self, dir: i32, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let layout = self.layout.borrow();
        let page = (layout.bounds.size.height - px(48.)).max(px(100.));
        let Some((caret_pos, _)) = layout.caret_rect(self.buffer.head()) else {
            return;
        };
        let target_x = self.goal_x.unwrap_or(caret_pos.x);
        self.goal_x = Some(target_x);
        let target_y = caret_pos.y + page * dir as f32;
        let new_offset = layout.doc_offset_for_point(point(target_x, target_y));
        drop(layout);

        if extend {
            self.buffer.set_selection(self.buffer.anchor(), new_offset);
        } else {
            self.buffer.set_cursor(new_offset);
        }
        self.mark_selection_moved(false, window, cx);
    }

    pub(super) fn on_secondary_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.spell.pending_click = None;
        self.spell.suppress_word_at_caret = false;
        self.close_spell_menu(false, cx);
        if self.readonly || !self.spell.lang.is_enabled() {
            cx.notify();
            return;
        }
        let hit = self
            .layout
            .borrow()
            .spell_error_at(ev.position, &self.spell.errors, None);
        if let Some(range) = hit {
            self.buffer.set_cursor(range.end);
            self.request_spell_menu(range, cx);
            cx.stop_propagation();
        }
        cx.notify();
    }

    pub(super) fn on_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if cfg!(target_os = "macos") && ev.modifiers.control && ev.click_count == 1 {
            self.on_secondary_mouse_down(ev, window, cx);
            return;
        }
        let was_focused = self.focus_handle.is_focused(window);
        let suppressed_before = self.suppressed_spell_word(was_focused);
        window.focus(&self.focus_handle, cx);
        self.buffer.set_marked_range(None);
        self.spell.pending_click = None;
        let same_as_open = self.spell.menu.as_ref().map(|m| m.range.clone());
        self.close_spell_menu(false, cx);

        // Barra de desplazamiento: arrastrar el pulgar o pulsar el carril para saltar sin
        // perder la selección actual (permite hacer clic, bajar y Mayús+clic).
        let scrollbar = self
            .layout
            .borrow()
            .scrollbar_geometry(self.scrollbar_hovered || self.drag.mode.is_scrollbar());
        if let Some(geom) = scrollbar
            && geom.hit_track.contains(&ev.position)
        {
            let on_thumb = ev.position.y >= geom.thumb.origin.y
                && ev.position.y <= geom.thumb.origin.y + geom.thumb.size.height;
            let grab_offset_y = if on_thumb {
                ev.position.y - geom.thumb.origin.y
            } else {
                let half = geom.thumb.size.height / 2.;
                let next = scroll_y_for_thumb_top(ev.position.y - half, geom);
                self.scroll_y = next;
                self.layout.borrow_mut().scroll_y = next;
                self.reveal_caret = false;
                half
            };
            self.clear_hovered_link(cx);
            self.start_drag(DragMode::Scrollbar { grab_offset_y }, ev.position);
            cx.notify();
            cx.stop_propagation();
            return;
        }

        // ⌘+clic (macOS) o Ctrl+clic (Linux/Windows) sobre un enlace seguro: abrir en el
        // navegador por defecto (funciona también en notas de la papelera y en modo sin formato).
        if primary_link_modifier(ev.modifiers) && ev.click_count == 1 {
            let hit_url = self
                .layout
                .borrow()
                .link_at(ev.position)
                .map(str::to_string);
            if let Some(url) = hit_url
                && is_safe_link_url(&url)
            {
                cx.open_url(&url);
                cx.stop_propagation();
                return;
            }
        }

        // Clic sobre una casilla `- [ ]` / `- [x]`: alternar tarea.
        if !self.readonly && ev.click_count == 1 {
            let hit_checkbox = self.layout.borrow().checkbox_line_at(ev.position);
            if let Some(line_ix) = hit_checkbox {
                if self.buffer.toggle_checkbox_on_line(line_ix) {
                    self.mark_edited(window, cx);
                }
                cx.stop_propagation();
                return;
            }
        }

        let offset = self.layout.borrow().doc_offset_for_point(ev.position);
        let mode = match ev.click_count {
            1 => {
                if ev.modifiers.shift {
                    self.buffer.set_selection(self.buffer.anchor(), offset);
                } else {
                    self.buffer.set_cursor(offset);
                    if !self.readonly
                        && self.spell.lang.is_enabled()
                        && !ev.modifiers.alt
                        && !ev.modifiers.control
                        && !primary_link_modifier(ev.modifiers)
                        && let Some(range) = self.layout.borrow().spell_error_at(
                            ev.position,
                            &self.spell.errors,
                            suppressed_before,
                        )
                    {
                        let just_closed = same_as_open.as_ref() == Some(&range)
                            || self.spell.last_closed.as_ref().is_some_and(|(r, t)| {
                                *r == range && t.elapsed() < Duration::from_millis(80)
                            });
                        if !just_closed {
                            self.spell.pending_click = Some(range);
                        }
                    }
                }
                DragMode::Char
            }
            2 => {
                let word = self.buffer.word_range_at(offset);
                self.buffer.set_selection(word.start, word.end);
                DragMode::Word(word)
            }
            _ => {
                let line = self.buffer.line_range_at(offset);
                self.buffer.set_selection(line.start, line.end);
                DragMode::Line(line)
            }
        };
        self.start_drag(mode, ev.position);
        self.mark_selection_moved_with_reveal(true, false, window, cx);
        cx.stop_propagation();
    }

    fn start_drag(&mut self, mode: DragMode, pos: Point<Pixels>) {
        self.drag.mode = mode;
        self.drag.flag.set(true);
        self.drag.start_y = pos.y;
        self.drag.pos = pos;
        self.drag.moved = false;
        self.drag.scroll_epoch = self.drag.scroll_epoch.wrapping_add(1);
        self.drag._scroll_task = None;
    }

    pub(super) fn stop_drag(&mut self, cx: &mut Context<Self>) {
        let pending_spell = self.spell.pending_click.take();
        if !self.drag.mode.is_active() {
            return;
        }
        let was_scrollbar = self.drag.mode.is_scrollbar();
        let was_moved = self.drag.moved;
        self.drag.mode = DragMode::None;
        self.drag.flag.set(false);
        self.drag.moved = false;
        self.drag.scroll_epoch = self.drag.scroll_epoch.wrapping_add(1);
        self.drag._scroll_task = None;
        if let Some(range) = pending_spell
            && !was_scrollbar
            && !was_moved
            && self.buffer.selection().is_empty()
            && self.buffer.head() >= range.start
            && self.buffer.head() <= range.end
        {
            self.request_spell_menu(range, cx);
        }
        if was_scrollbar {
            cx.notify();
        }
    }

    pub(super) fn on_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let primary_held = primary_link_modifier(ev.modifiers);
        let mod_changed = self.primary_mod_held != primary_held;
        self.primary_mod_held = primary_held;

        // Durante un arrastre, el listener global de ventana (`on_drag_move`) atiende todos
        // los movimientos, incluso cuando el puntero sale fuera del editor.
        if self.drag.mode.is_active() {
            return;
        }

        let (hit_url, over_scrollbar) = {
            let layout = self.layout.borrow();
            let over_sb = layout
                .scrollbar_geometry(self.scrollbar_hovered)
                .is_some_and(|g| g.hit_track.contains(&ev.position));
            let url = if over_sb {
                None
            } else {
                layout.link_at(ev.position).map(str::to_string)
            };
            (url, over_sb)
        };
        let mut dirty = false;
        if over_scrollbar != self.scrollbar_hovered {
            self.scrollbar_hovered = over_scrollbar;
            dirty = true;
        }
        if hit_url != self.hovered_link {
            self.hovered_link = hit_url.clone();
            cx.emit(MarkdownEditorEvent::HoverLink(hit_url));
            dirty = true;
        } else if mod_changed && self.hovered_link.is_some() {
            dirty = true;
        }
        if dirty {
            cx.notify();
        }
    }

    pub(super) fn on_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.drag.mode.is_active() {
            return;
        }
        self.clear_hovered_link(cx);
        if ev.pressed_button != Some(MouseButton::Left) {
            self.stop_drag(cx);
            return;
        }
        self.drag.pos = ev.position;
        if (px_f32(ev.position.y - self.drag.start_y)).abs() >= 2.0 {
            self.drag.moved = true;
        }

        if let DragMode::Scrollbar { grab_offset_y } = self.drag.mode {
            let geom = self.layout.borrow().scrollbar_geometry(true);
            if let Some(geom) = geom {
                let next = scroll_y_for_thumb_top(ev.position.y - grab_offset_y, geom);
                if next != self.scroll_y {
                    self.scroll_y = next;
                    self.layout.borrow_mut().scroll_y = next;
                    self.reveal_caret = false;
                    cx.notify();
                }
            }
            return;
        }

        self.update_selection_for_drag_pos(ev.position, window, cx);
        self.sync_drag_autoscroll(window, cx);
    }

    fn update_selection_for_drag_pos(
        &mut self,
        pos: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // Mientras aún quede scroll en la dirección del arrastre, limitar el punto al borde
        // visible para que la selección avance justo con lo que el usuario ve y no seleccione
        // líneas ocultas por debajo o por encima al soltar.
        let offset = {
            let layout = self.layout.borrow();
            let top = layout.bounds.origin.y;
            let bottom = layout.bounds.origin.y + layout.bounds.size.height;
            let max_scroll = (layout.total_height - layout.bounds.size.height).max(px(0.));
            if pos.y < top && layout.scroll_y <= px(0.) {
                0
            } else if pos.y > bottom && layout.scroll_y >= max_scroll {
                self.buffer.len()
            } else {
                let hit_y = pos.y.clamp(top, (bottom - px(1.)).max(top));
                layout.doc_offset_for_point(point(pos.x, hit_y))
            }
        };
        let (new_anchor, new_head) = match &self.drag.mode {
            DragMode::Char => (self.buffer.anchor(), offset),
            DragMode::Word(origin) => {
                let cur = self.buffer.word_range_at(offset);
                if cur.start < origin.start {
                    (origin.end, cur.start)
                } else {
                    (origin.start, cur.end)
                }
            }
            DragMode::Line(origin) => {
                let cur = self.buffer.line_range_at(offset);
                if cur.start < origin.start {
                    (origin.end, cur.start)
                } else {
                    (origin.start, cur.end)
                }
            }
            DragMode::None | DragMode::Scrollbar { .. } => return,
        };
        if new_anchor != self.buffer.anchor() || new_head != self.buffer.head() {
            self.buffer.set_selection(new_anchor, new_head);
            self.mark_selection_moved_with_reveal(true, false, window, cx);
        }
    }

    fn current_autoscroll_delta(&self) -> f32 {
        if !self.drag.mode.is_selection() {
            return 0.0;
        }
        let bounds = self.layout.borrow().bounds;
        let top = px_f32(bounds.origin.y);
        let bottom = px_f32(bounds.origin.y + bounds.size.height);
        let py = px_f32(self.drag.pos.y);
        let delta = edge_autoscroll_delta(py, top, bottom);
        if delta == 0.0 {
            return 0.0;
        }
        // Fuera del área visible siempre desplaza; dentro de la franja interior solo si el
        // usuario arrastró hacia ese borde (evita mover un clic horizontal en la última línea).
        let outside = py < top || py > bottom;
        if !outside {
            let start_y = px_f32(self.drag.start_y);
            if !self.drag.moved
                || (delta > 0.0 && py < start_y + 2.0)
                || (delta < 0.0 && py > start_y - 2.0)
            {
                return 0.0;
            }
        }
        delta
    }

    fn sync_drag_autoscroll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_autoscroll_delta() == 0.0 {
            if self.drag._scroll_task.is_some() {
                self.drag.scroll_epoch = self.drag.scroll_epoch.wrapping_add(1);
                self.drag._scroll_task = None;
            }
            return;
        }
        if self.drag._scroll_task.is_some() {
            return;
        }
        self.drag.scroll_epoch = self.drag.scroll_epoch.wrapping_add(1);
        let epoch = self.drag.scroll_epoch;
        self.drag._scroll_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(DRAG_AUTOSCROLL_MS))
                    .await;
                let keep_going = this
                    .update_in(cx, |this, window, cx| {
                        if this.drag.scroll_epoch != epoch || !this.drag.mode.is_selection() {
                            return false;
                        }
                        let delta = this.current_autoscroll_delta();
                        if delta == 0.0 {
                            this.drag._scroll_task = None;
                            return false;
                        }
                        let max_scroll = {
                            let layout = this.layout.borrow();
                            (layout.total_height - layout.bounds.size.height).max(px(0.))
                        };
                        let next = (this.scroll_y + px(delta)).clamp(px(0.), max_scroll);
                        let moved = next != this.scroll_y;
                        if moved {
                            this.scroll_y = next;
                            this.layout.borrow_mut().scroll_y = next;
                            this.reveal_caret = false;
                        }
                        let pos = this.drag.pos;
                        this.update_selection_for_drag_pos(pos, window, cx);
                        if moved {
                            cx.notify();
                            true
                        } else {
                            this.drag._scroll_task = None;
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    pub(super) fn on_hover(&mut self, hovered: &bool, _: &mut Window, cx: &mut Context<Self>) {
        if !*hovered {
            let mut dirty = false;
            if self.hovered_link.is_some() {
                self.clear_hovered_link(cx);
                dirty = true;
            }
            if self.scrollbar_hovered {
                self.scrollbar_hovered = false;
                dirty = true;
            }
            if dirty {
                cx.notify();
            }
        }
    }

    pub(super) fn on_modifiers_changed(
        &mut self,
        ev: &ModifiersChangedEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let primary_held = primary_link_modifier(ev.modifiers);
        if self.primary_mod_held != primary_held {
            self.primary_mod_held = primary_held;
            if self.hovered_link.is_some() {
                cx.notify();
            }
        }
    }

    pub(super) fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_drag(cx);
    }

    pub(super) fn on_scroll(
        &mut self,
        ev: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta_y = match ev.delta {
            ScrollDelta::Pixels(p) => p.y,
            ScrollDelta::Lines(l) => px(l.y * 36.0),
        };
        let max_scroll = {
            let layout = self.layout.borrow();
            (layout.total_height - layout.bounds.size.height).max(px(0.))
        };
        let next = (self.scroll_y - delta_y).clamp(px(0.), max_scroll);
        if next != self.scroll_y {
            self.close_spell_menu(false, cx);
            self.scroll_y = next;
            self.layout.borrow_mut().scroll_y = next;
            self.reveal_caret = false;
            self.clear_hovered_link(cx);
            if self.drag.mode.is_selection() {
                let pos = ev.position;
                self.drag.pos = pos;
                self.update_selection_for_drag_pos(pos, window, cx);
            }
            cx.notify();
        }
    }
}

impl EntityInputHandler for MarkdownEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.buffer.range_utf16_to_utf8(range_utf16);
        *adjusted_range = Some(self.buffer.range_utf8_to_utf16(range.clone()));
        Some(self.buffer.text()[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.range_utf8_to_utf16(self.buffer.selection()),
            reversed: self.buffer.selection_reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer
            .marked_range()
            .map(|r| self.buffer.range_utf8_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.marked_range().is_some() {
            self.buffer.set_marked_range(None);
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.readonly {
            return;
        }
        let range = range_utf16
            .map(|r| self.buffer.range_utf16_to_utf8(r))
            .or_else(|| self.buffer.marked_range())
            .unwrap_or_else(|| self.buffer.selection());
        if self.buffer.replace_range(range, new_text) {
            self.mark_edited(window, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.readonly {
            return;
        }
        let range = range_utf16
            .map(|r| self.buffer.range_utf16_to_utf8(r))
            .or_else(|| self.buffer.marked_range())
            .unwrap_or_else(|| self.buffer.selection());

        let rel_sel_utf8 = new_selected_range_utf16.map(|r| {
            let start = utf16_to_utf8_in_str(new_text, r.start);
            let end = utf16_to_utf8_in_str(new_text, r.end);
            start..end
        });
        if self.buffer.replace_for_ime(range, new_text, rel_sel_utf8) {
            self.mark_edited(window, cx);
        } else {
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.buffer.range_utf16_to_utf8(range_utf16);
        let layout = self.layout.borrow();
        let (origin, height) = layout.caret_rect(range.start)?;
        let width = layout
            .caret_rect(range.end)
            .map(|(end_pt, _)| (end_pt.x - origin.x).max(px(2.)))
            .unwrap_or(px(2.));
        Some(Bounds::new(origin, size(width, height)))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let doc_offset = self.layout.borrow().doc_offset_for_point(point);
        Some(self.buffer.utf8_to_utf16(doc_offset))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.buffer.range_utf16_to_utf8(range_utf16);
        self.buffer.set_selection(range.start, range.end);
        self.mark_selection_moved(true, window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.len_utf16())
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        !self.readonly
    }
}

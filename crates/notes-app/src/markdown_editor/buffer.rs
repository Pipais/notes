//! Buffer de texto del editor Markdown con borrado seguro de memoria (`Zeroizing`).
//!
//! Mantiene todo el documento como un único texto UTF-8 (línea 0 = título de la nota,
//! líneas 1.. = cuerpo Markdown), junto con la selección, la composición IME activa y
//! el historial de deshacer/rehacer. Tanto el texto como cada entrada del historial usan
//! `Zeroizing<String>` para borrarse de memoria al cambiar de nota, bloquear o cerrar.

use std::ops::Range;
use std::time::{Duration, Instant};

use notes_core::Zeroizing;

/// Límite de pasos en el historial de deshacer para acotar la memoria ocupada.
const MAX_UNDO_STEPS: usize = 200;
/// Ventana para agrupar pulsaciones seguidas de escritura en un solo paso de deshacer.
const COALESCE_WINDOW: Duration = Duration::from_millis(500);

/// Operación reversible sobre el buffer. Al soltarse borra ambos fragmentos de memoria.
struct EditOp {
    /// Posición inicial en bytes UTF-8 donde se aplicó el cambio.
    start: usize,
    /// Texto que existía antes de la edición.
    removed: Zeroizing<String>,
    /// Texto que se insertó en su lugar.
    inserted: Zeroizing<String>,
    prev_anchor: usize,
    prev_head: usize,
    next_anchor: usize,
    next_head: usize,
    at: Instant,
    /// Solo se agrupan inserciones simples de texto (sin saltos de línea).
    coalesceable: bool,
    /// Marca una preedición IME en curso (p. ej. tecla muerta `´`), que se fundirá con
    /// el carácter definitivo al confirmar para que `⌘Z` nunca deje una tilde suelta.
    is_ime_mark: bool,
}

/// Estado lógico completo del texto editable de una nota.
pub struct Buffer {
    text: Zeroizing<String>,
    /// Extremo fijo de la selección (bytes UTF-8, siempre en frontera de carácter).
    anchor: usize,
    /// Extremo activo / cursor (bytes UTF-8, siempre en frontera de carácter).
    head: usize,
    /// Rango en composición IME (p. ej. tecla muerta `´` antes de `a` en teclado español).
    marked_range: Option<Range<usize>>,
    undo_stack: Vec<EditOp>,
    redo_stack: Vec<EditOp>,
}

impl Buffer {
    /// Construye el documento único a partir de `title` y `body` de una `Note`.
    ///
    /// Correspondencia 1:1 con [`Self::split_note`]:
    /// - `("", "")` -> `""`
    /// - `("Título", "")` -> `"Título"`
    /// - `("Título", "Cuerpo")` -> `"Título\nCuerpo"`
    /// - `("", "Cuerpo")` -> `"\nCuerpo"`
    pub fn from_note(title: &str, body: &str) -> Self {
        let clean_title = title.replace(['\r', '\n'], " ");
        let clean_body = normalize_newlines(body);
        let cap = clean_title.len() + clean_body.len() + 1;
        let mut text = Zeroizing::new(String::with_capacity(cap));
        text.push_str(&clean_title);
        if !clean_body.is_empty() {
            text.push('\n');
            text.push_str(&clean_body);
        }
        Self {
            text,
            anchor: 0,
            head: 0,
            marked_range: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Separa la primera línea (`title`) y el resto (`body`) para guardar en `Vault`.
    pub fn split_note(&self) -> (String, String) {
        match self.text.split_once('\n') {
            Some((title, body)) => (title.to_string(), body.to_string()),
            None => (self.text.as_str().to_string(), String::new()),
        }
    }

    /// Título en vivo (primera línea del documento).
    pub fn title(&self) -> &str {
        self.text
            .split_once('\n')
            .map_or(self.text.as_str(), |(t, _)| t)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn anchor(&self) -> usize {
        self.anchor
    }

    pub fn head(&self) -> usize {
        self.head
    }

    pub fn selection(&self) -> Range<usize> {
        if self.anchor <= self.head {
            self.anchor..self.head
        } else {
            self.head..self.anchor
        }
    }

    pub fn selection_reversed(&self) -> bool {
        self.head < self.anchor
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.head
    }

    pub fn selected_text(&self) -> Zeroizing<String> {
        let range = self.selection();
        Zeroizing::new(self.text[range].to_string())
    }

    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.marked_range.clone()
    }

    pub fn set_marked_range(&mut self, range: Option<Range<usize>>) {
        self.marked_range = range.map(|r| self.clamp_boundary(r.start)..self.clamp_boundary(r.end));
    }

    pub fn set_selection(&mut self, anchor: usize, head: usize) {
        self.anchor = self.clamp_boundary(anchor);
        self.head = self.clamp_boundary(head);
    }

    pub fn set_cursor(&mut self, offset: usize) {
        let offset = self.clamp_boundary(offset);
        self.anchor = offset;
        self.head = offset;
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.head = self.text.len();
    }

    /// Ajusta cualquier índice de byte al límite de carácter UTF-8 más cercano hacia atrás.
    pub fn clamp_boundary(&self, offset: usize) -> usize {
        let mut idx = offset.min(self.text.len());
        while idx > 0 && !self.text.is_char_boundary(idx) {
            idx -= 1;
        }
        idx
    }

    /// Convierte un desplazamiento UTF-8 a unidades UTF-16 (para `EntityInputHandler`).
    pub fn utf8_to_utf16(&self, offset: usize) -> usize {
        let idx = self.clamp_boundary(offset);
        self.text[..idx].encode_utf16().count()
    }

    /// Convierte un desplazamiento en unidades UTF-16 a bytes UTF-8 válidos.
    pub fn utf16_to_utf8(&self, utf16_offset: usize) -> usize {
        let mut units = 0usize;
        for (byte_idx, ch) in self.text.char_indices() {
            if units >= utf16_offset {
                return byte_idx;
            }
            units += ch.len_utf16();
        }
        self.text.len()
    }

    pub fn range_utf8_to_utf16(&self, range: Range<usize>) -> Range<usize> {
        self.utf8_to_utf16(range.start)..self.utf8_to_utf16(range.end)
    }

    pub fn range_utf16_to_utf8(&self, range: Range<usize>) -> Range<usize> {
        self.utf16_to_utf8(range.start)..self.utf16_to_utf8(range.end)
    }

    pub fn len_utf16(&self) -> usize {
        self.text.encode_utf16().count()
    }

    /// Devuelve el rango `(start..end)` (sin `\n`) de cada línea lógica del documento.
    pub fn line_ranges(&self) -> Vec<Range<usize>> {
        let mut ranges = Vec::new();
        let mut start = 0;
        for (idx, b) in self.text.bytes().enumerate() {
            if b == b'\n' {
                ranges.push(start..idx);
                start = idx + 1;
            }
        }
        ranges.push(start..self.text.len());
        ranges
    }

    /// Índice (0-based) de la línea que contiene `offset`.
    pub fn line_index_at(&self, offset: usize) -> usize {
        let idx = self.clamp_boundary(offset);
        self.text.as_bytes()[..idx]
            .iter()
            .filter(|&&b| b == b'\n')
            .count()
    }

    /// Rango `(start..end)` (sin `\n`) de la línea que contiene `offset`.
    pub fn line_range_at(&self, offset: usize) -> Range<usize> {
        let idx = self.clamp_boundary(offset);
        let bytes = self.text.as_bytes();
        let start = bytes[..idx]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |pos| pos + 1);
        let end = bytes[idx..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(self.text.len(), |pos| idx + pos);
        start..end
    }

    /// Rango `(start..end)` de la línea número `line_ix`, si existe.
    pub fn line_range(&self, line_ix: usize) -> Option<Range<usize>> {
        self.line_ranges().into_iter().nth(line_ix)
    }

    /// Rango de la palabra en `offset` (para doble clic).
    pub fn word_range_at(&self, offset: usize) -> Range<usize> {
        let idx = self.clamp_boundary(offset);
        if self.text.is_empty() {
            return 0..0;
        }
        let target = if idx < self.text.len() {
            idx
        } else {
            self.prev_char_boundary(idx)
        };
        let Some(ch) = self.text[target..].chars().next() else {
            return idx..idx;
        };
        let class = char_class(ch);
        let mut start = target;
        while start > 0 {
            let prev = self.prev_char_boundary(start);
            let Some(c) = self.text[prev..start].chars().next() else {
                break;
            };
            if char_class(c) != class {
                break;
            }
            start = prev;
        }
        let mut end = target + ch.len_utf8();
        while end < self.text.len() {
            let Some(c) = self.text[end..].chars().next() else {
                break;
            };
            if char_class(c) != class {
                break;
            }
            end += c.len_utf8();
        }
        start..end
    }

    pub fn prev_char_boundary(&self, offset: usize) -> usize {
        let idx = self.clamp_boundary(offset);
        if idx == 0 {
            return 0;
        }
        self.text[..idx]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    pub fn next_char_boundary(&self, offset: usize) -> usize {
        let idx = self.clamp_boundary(offset);
        if idx >= self.text.len() {
            return self.text.len();
        }
        self.text[idx..]
            .chars()
            .next()
            .map_or(self.text.len(), |c| idx + c.len_utf8())
    }

    pub fn prev_word_boundary(&self, offset: usize) -> usize {
        let mut idx = self.clamp_boundary(offset);
        if idx == 0 {
            return 0;
        }
        // Saltar espacios/puntuación hacia atrás, luego la palabra.
        while idx > 0 {
            let prev = self.prev_char_boundary(idx);
            let ch = self.text[prev..idx].chars().next().unwrap();
            if ch == '\n' {
                return if idx == offset { prev } else { idx };
            }
            if is_word_char(ch) {
                break;
            }
            idx = prev;
        }
        while idx > 0 {
            let prev = self.prev_char_boundary(idx);
            let ch = self.text[prev..idx].chars().next().unwrap();
            if !is_word_char(ch) {
                break;
            }
            idx = prev;
        }
        idx
    }

    pub fn next_word_boundary(&self, offset: usize) -> usize {
        let mut idx = self.clamp_boundary(offset);
        let len = self.text.len();
        if idx >= len {
            return len;
        }
        while idx < len {
            let ch = self.text[idx..].chars().next().unwrap();
            if ch == '\n' {
                return if idx == offset {
                    idx + ch.len_utf8()
                } else {
                    idx
                };
            }
            if is_word_char(ch) {
                break;
            }
            idx += ch.len_utf8();
        }
        while idx < len {
            let ch = self.text[idx..].chars().next().unwrap();
            if !is_word_char(ch) {
                break;
            }
            idx += ch.len_utf8();
        }
        idx
    }

    // ---------- Navegación ----------

    pub fn move_left(&mut self, extend: bool) {
        if !extend && self.has_selection() {
            let start = self.selection().start;
            self.set_cursor(start);
        } else {
            let next = self.prev_char_boundary(self.head);
            self.move_head(next, extend);
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        if !extend && self.has_selection() {
            let end = self.selection().end;
            self.set_cursor(end);
        } else {
            let next = self.next_char_boundary(self.head);
            self.move_head(next, extend);
        }
    }

    pub fn move_word_left(&mut self, extend: bool) {
        let next = self.prev_word_boundary(self.head);
        self.move_head(next, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        let next = self.next_word_boundary(self.head);
        self.move_head(next, extend);
    }

    pub fn move_line_start(&mut self, extend: bool) {
        let start = self.line_range_at(self.head).start;
        self.move_head(start, extend);
    }

    pub fn move_line_end(&mut self, extend: bool) {
        let end = self.line_range_at(self.head).end;
        self.move_head(end, extend);
    }

    pub fn move_doc_start(&mut self, extend: bool) {
        self.move_head(0, extend);
    }

    pub fn move_doc_end(&mut self, extend: bool) {
        let end = self.text.len();
        self.move_head(end, extend);
    }

    fn move_head(&mut self, offset: usize, extend: bool) {
        let offset = self.clamp_boundary(offset);
        self.head = offset;
        if !extend {
            self.anchor = offset;
        }
    }

    // ---------- Edición e historial ----------

    /// Reemplaza `range` con `replacement`, registrando un paso reversible en `undo_stack`.
    /// Devuelve `true` si el texto cambió realmente.
    pub fn replace_range(&mut self, range: Range<usize>, replacement: &str) -> bool {
        self.replace_range_inner(range, replacement, true, false, false)
    }

    /// Reemplaza texto durante composición IME manteniendo `marked_range` activo mientras
    /// `replacement` no esté vacío. Si `mark_selected` es `None`, coloca el cursor al final
    /// del texto marcado (comportamiento de Wayland / `SetMarkedText`).
    pub fn replace_for_ime(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        mark_selected: Option<Range<usize>>,
    ) -> bool {
        let start = self.clamp_boundary(range.start);
        let end = self.clamp_boundary(range.end);
        let normalized = normalize_newlines(replacement);
        let changed = self.replace_range_inner(start..end, &normalized, true, true, true);
        if normalized.is_empty() {
            self.marked_range = None;
        } else {
            let mark_end = start + normalized.len();
            self.marked_range = Some(start..mark_end);
            if let Some(rel) = mark_selected {
                let sel_start = self.clamp_boundary(start + rel.start.min(normalized.len()));
                let sel_end = self.clamp_boundary(start + rel.end.min(normalized.len()));
                self.anchor = sel_start;
                self.head = sel_end;
            } else {
                self.anchor = mark_end;
                self.head = mark_end;
            }
        }
        changed
    }

    fn replace_range_inner(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        record_undo: bool,
        force_new_undo_group: bool,
        is_ime_mark: bool,
    ) -> bool {
        let start = self.clamp_boundary(range.start);
        let end = self.clamp_boundary(range.end.max(start));
        let normalized = normalize_newlines(replacement);
        if start == end && normalized.is_empty() {
            return false;
        }

        let prev_anchor = self.anchor;
        let prev_head = self.head;
        let was_marked = self.marked_range.clone();
        let removed = Zeroizing::new(self.text[start..end].to_string());
        self.text.replace_range(start..end, &normalized);
        let next_pos = start + normalized.len();
        self.anchor = next_pos;
        self.head = next_pos;
        self.marked_range = None;

        if record_undo {
            self.redo_stack.clear();
            let now = Instant::now();
            // Si estamos actualizando o confirmando una composición IME activa en el mismo
            // rango, fundir sobre el paso pendiente para que `⌘Z` deshaga el carácter entero.
            if was_marked.as_ref() == Some(&(start..end))
                && let Some(last) = self.undo_stack.last_mut()
                && last.is_ime_mark
                && last.start == start
                && last.inserted.as_str() == removed.as_str()
            {
                last.inserted = Zeroizing::new(normalized);
                last.next_anchor = next_pos;
                last.next_head = next_pos;
                last.at = now;
                last.is_ime_mark = is_ime_mark;
                last.coalesceable = !is_ime_mark
                    && last.removed.is_empty()
                    && !last.inserted.is_empty()
                    && !last.inserted.contains('\n');
                return true;
            }

            let simple_insert = !is_ime_mark
                && removed.is_empty()
                && !normalized.is_empty()
                && !normalized.contains('\n')
                && normalized.chars().count() <= 2
                && !force_new_undo_group;
            let merged = if simple_insert
                && let Some(last) = self.undo_stack.last_mut()
                && last.coalesceable
                && !last.is_ime_mark
                && last.removed.is_empty()
                && last.start + last.inserted.len() == start
                && now.duration_since(last.at) <= COALESCE_WINDOW
            {
                last.inserted.push_str(&normalized);
                last.next_anchor = next_pos;
                last.next_head = next_pos;
                last.at = now;
                true
            } else {
                false
            };
            if !merged {
                if self.undo_stack.len() >= MAX_UNDO_STEPS {
                    self.undo_stack.remove(0);
                }
                self.undo_stack.push(EditOp {
                    start,
                    removed,
                    inserted: Zeroizing::new(normalized),
                    prev_anchor,
                    prev_head,
                    next_anchor: next_pos,
                    next_head: next_pos,
                    at: now,
                    coalesceable: simple_insert,
                    is_ime_mark,
                });
            }
        }
        true
    }

    pub fn undo(&mut self) -> bool {
        self.marked_range = None;
        let Some(op) = self.undo_stack.pop() else {
            return false;
        };
        let end = (op.start + op.inserted.len()).min(self.text.len());
        self.text.replace_range(op.start..end, &op.removed);
        self.anchor = self.clamp_boundary(op.prev_anchor);
        self.head = self.clamp_boundary(op.prev_head);
        self.redo_stack.push(op);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.marked_range = None;
        let Some(op) = self.redo_stack.pop() else {
            return false;
        };
        let end = (op.start + op.removed.len()).min(self.text.len());
        self.text.replace_range(op.start..end, &op.inserted);
        self.anchor = self.clamp_boundary(op.next_anchor);
        self.head = self.clamp_boundary(op.next_head);
        self.undo_stack.push(op);
        true
    }

    pub fn backspace(&mut self) -> bool {
        if self.has_selection() {
            let sel = self.selection();
            return self.replace_range_inner(sel, "", true, true, false);
        }
        if self.head == 0 {
            return false;
        }
        let prev = self.prev_char_boundary(self.head);
        self.replace_range_inner(prev..self.head, "", true, true, false)
    }

    pub fn delete_word_backward(&mut self) -> bool {
        if self.has_selection() {
            let sel = self.selection();
            return self.replace_range_inner(sel, "", true, true, false);
        }
        if self.head == 0 {
            return false;
        }
        let prev = self.prev_word_boundary(self.head);
        self.replace_range_inner(prev..self.head, "", true, true, false)
    }

    pub fn delete_to_line_start(&mut self) -> bool {
        if self.has_selection() {
            let sel = self.selection();
            return self.replace_range_inner(sel, "", true, true, false);
        }
        let line_start = self.line_range_at(self.head).start;
        if self.head == line_start {
            return self.backspace();
        }
        self.replace_range_inner(line_start..self.head, "", true, true, false)
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.has_selection() {
            let sel = self.selection();
            return self.replace_range_inner(sel, "", true, true, false);
        }
        if self.head >= self.text.len() {
            return false;
        }
        let next = self.next_char_boundary(self.head);
        self.replace_range_inner(self.head..next, "", true, true, false)
    }

    pub fn delete_word_forward(&mut self) -> bool {
        if self.has_selection() {
            let sel = self.selection();
            return self.replace_range_inner(sel, "", true, true, false);
        }
        if self.head >= self.text.len() {
            return false;
        }
        let next = self.next_word_boundary(self.head);
        self.replace_range_inner(self.head..next, "", true, true, false)
    }

    /// Salto de línea inteligente: continúa listas (`- `, `* `, `1. `, `- [ ] `) y citas (`> `),
    /// o limpia el marcador si la línea de lista estaba vacía. En la línea 0 (título) solo
    /// inserta `\n`.
    pub fn insert_newline_smart(&mut self) -> bool {
        if self.has_selection() {
            let sel = self.selection();
            return self.replace_range_inner(sel, "\n", true, true, false);
        }
        let line_ix = self.line_index_at(self.head);
        if line_ix == 0 {
            return self.replace_range_inner(self.head..self.head, "\n", true, true, false);
        }
        let line_range = self.line_range_at(self.head);
        let line = &self.text[line_range.clone()];
        let cursor_col = self.head - line_range.start;

        if let Some(cont) = list_continuation(line)
            && cursor_col >= cont.marker_len
        {
            if line[cont.marker_len..].trim().is_empty() {
                // Segunda pulsación de Enter en un elemento vacío: salir de la lista.
                return self.replace_range_inner(line_range, "", true, true, false);
            }
            let mut ins = String::with_capacity(1 + cont.next_prefix.len());
            ins.push('\n');
            ins.push_str(&cont.next_prefix);
            return self.replace_range_inner(self.head..self.head, &ins, true, true, false);
        }
        self.replace_range_inner(self.head..self.head, "\n", true, true, false)
    }

    /// Indenta o desindenta con `Tab` / `⇧Tab` las líneas tocadas por la selección.
    pub fn indent(&mut self, dedent: bool) -> bool {
        let sel = self.selection();
        let first_line = self.line_index_at(sel.start);
        let last_line = self.line_index_at(sel.end);

        // Si el cursor está en una sola línea (sin selección) y no es lista ni dedent,
        // insertar dos espacios en el cursor salvo que sea la línea 0.
        if !self.has_selection() && !dedent {
            if first_line == 0 {
                return false;
            }
            let lr = self.line_range_at(self.head);
            let line = &self.text[lr.clone()];
            if list_continuation(line).is_none() {
                return self.replace_range_inner(self.head..self.head, "  ", true, true, false);
            }
        }

        let ranges = self.line_ranges();
        let block_start = ranges[first_line].start;
        let block_end = ranges[last_line].end;
        let original = &self.text[block_start..block_end];

        let mut rebuilt = String::with_capacity(original.len() + (last_line - first_line + 1) * 2);
        let mut first_delta: isize = 0;
        let mut total_delta: isize = 0;
        for (i, line) in original.split('\n').enumerate() {
            if i > 0 {
                rebuilt.push('\n');
            }
            let line_ix = first_line + i;
            if line_ix == 0 {
                rebuilt.push_str(line);
                continue;
            }
            if dedent {
                let stripped = if let Some(rest) = line.strip_prefix("  ") {
                    total_delta -= 2;
                    if i == 0 {
                        first_delta = -2;
                    }
                    rest
                } else if let Some(rest) = line.strip_prefix('\t') {
                    total_delta -= 1;
                    if i == 0 {
                        first_delta = -1;
                    }
                    rest
                } else if let Some(rest) = line.strip_prefix(' ') {
                    total_delta -= 1;
                    if i == 0 {
                        first_delta = -1;
                    }
                    rest
                } else {
                    line
                };
                rebuilt.push_str(stripped);
            } else {
                rebuilt.push_str("  ");
                rebuilt.push_str(line);
                total_delta += 2;
                if i == 0 {
                    first_delta = 2;
                }
            }
        }

        if rebuilt == original {
            return false;
        }
        let had_selection = self.has_selection();
        let prev_sel = sel;
        self.replace_range_inner(block_start..block_end, &rebuilt, true, true, false);
        if had_selection {
            let new_start = (prev_sel.start as isize + first_delta).max(block_start as isize);
            let new_end = (prev_sel.end as isize + total_delta).max(new_start);
            self.set_selection(new_start as usize, new_end as usize);
        } else {
            let new_pos = (prev_sel.start as isize + first_delta).max(block_start as isize);
            self.set_cursor(new_pos as usize);
        }
        true
    }

    /// Envuelve o desenvuelve la selección con `prefix`/`suffix` (`**`, `*`, `` ` ``, `~~`).
    /// No actúa sobre la línea 0 (título), que siempre es texto plano.
    pub fn toggle_wrap(&mut self, prefix: &str, suffix: &str) -> bool {
        let sel = self.selection();
        if self.line_index_at(sel.start) == 0 {
            return false;
        }
        let p_len = prefix.len();
        let s_len = suffix.len();

        // Caso 1: los marcadores están justo por fuera de la selección.
        if sel.start >= p_len
            && sel.end + s_len <= self.text.len()
            && self.text.is_char_boundary(sel.start - p_len)
            && self.text.is_char_boundary(sel.end + s_len)
            && &self.text[sel.start - p_len..sel.start] == prefix
            && &self.text[sel.end..sel.end + s_len] == suffix
        {
            let inner = self.text[sel.clone()].to_string();
            let outer = (sel.start - p_len)..(sel.end + s_len);
            let inner_len = inner.len();
            self.replace_range_inner(outer.clone(), &inner, true, true, false);
            self.set_selection(outer.start, outer.start + inner_len);
            return true;
        }

        // Caso 2: los marcadores están incluidos dentro de la selección.
        if sel.len() >= p_len + s_len
            && self.text[sel.clone()].starts_with(prefix)
            && self.text[sel.clone()].ends_with(suffix)
        {
            let inner = self.text[sel.start + p_len..sel.end - s_len].to_string();
            let inner_len = inner.len();
            self.replace_range_inner(sel.clone(), &inner, true, true, false);
            self.set_selection(sel.start, sel.start + inner_len);
            return true;
        }

        // Caso 3: envolver selección (o insertar par vacío dejando el cursor en medio).
        let inner = self.text[sel.clone()].to_string();
        let mut wrapped = String::with_capacity(p_len + inner.len() + s_len);
        wrapped.push_str(prefix);
        wrapped.push_str(&inner);
        wrapped.push_str(suffix);
        self.replace_range_inner(sel.clone(), &wrapped, true, true, false);
        if inner.is_empty() {
            self.set_cursor(sel.start + p_len);
        } else {
            self.set_selection(sel.start + p_len, sel.start + p_len + inner.len());
        }
        true
    }

    /// Inserta plantilla de enlace Markdown (`⌘K`).
    pub fn insert_link(&mut self) -> bool {
        let sel = self.selection();
        if self.line_index_at(sel.start) == 0 {
            return false;
        }
        let inner = self.text[sel.clone()].to_string();
        if inner.is_empty() {
            let tpl = "[](https://)";
            self.replace_range_inner(sel.clone(), tpl, true, true, false);
            self.set_cursor(sel.start + 1);
        } else {
            let wrapped = format!("[{inner}](https://)");
            let url_start = sel.start + 1 + inner.len() + 2;
            let url_end = url_start + "https://".len();
            self.replace_range_inner(sel, &wrapped, true, true, false);
            self.set_selection(url_start, url_end);
        }
        true
    }

    /// Alterna `- [ ] ` ↔ `- [x] ` (o `* [ ] ` ↔ `* [x] `) en la línea `line_ix`.
    pub fn toggle_checkbox_on_line(&mut self, line_ix: usize) -> bool {
        if line_ix == 0 {
            return false;
        }
        let Some(range) = self.line_range(line_ix) else {
            return false;
        };
        let line = &self.text[range.clone()];
        let indent = line.bytes().take_while(|&b| b == b' ').count();
        let rest = &line[indent..];
        let is_bullet = rest.starts_with("- ") || rest.starts_with("* ");
        if !is_bullet || rest.len() < 6 {
            return false;
        }
        let box_pos = range.start + indent + 2;
        let slice = &self.text[box_pos..box_pos + 3];
        let replacement = match slice {
            "[ ]" => "[x]",
            "[x]" | "[X]" => "[ ]",
            _ => return false,
        };
        let prev_anchor = self.anchor;
        let prev_head = self.head;
        let changed =
            self.replace_range_inner(box_pos..box_pos + 3, replacement, true, true, false);
        if changed {
            self.set_selection(prev_anchor, prev_head);
        }
        changed
    }

    /// Búsqueda sin distinguir mayúsculas/minúsculas (soporta UTF-8/tildes) en toda la nota.
    pub fn find_matches(&self, query: &str) -> Vec<Range<usize>> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        if needle.is_empty() {
            return Vec::new();
        }
        // Construir tabla (carácter en minúsculas, rango de bytes en el original).
        let mut lowered: Vec<(char, usize, usize)> = Vec::with_capacity(self.text.len());
        for (start, ch) in self.text.char_indices() {
            let end = start + ch.len_utf8();
            for lc in ch.to_lowercase() {
                lowered.push((lc, start, end));
            }
        }
        let n = needle.len();
        if lowered.len() < n {
            return Vec::new();
        }
        let mut matches = Vec::new();
        let mut i = 0;
        while i + n <= lowered.len() {
            if (0..n).all(|k| lowered[i + k].0 == needle[k]) {
                let start = lowered[i].1;
                let end = lowered[i + n - 1].2;
                matches.push(start..end);
                i += n;
            } else {
                i += 1;
            }
        }
        matches
    }
}

struct ListContinuation {
    marker_len: usize,
    next_prefix: String,
}

fn list_continuation(line: &str) -> Option<ListContinuation> {
    let indent_len = line.bytes().take_while(|&b| b == b' ').count();
    let indent = &line[..indent_len];
    let rest = &line[indent_len..];

    // Lista de tareas: `- [ ] `, `- [x] `, `* [ ] `, `* [X] `.
    for bullet in ["- ", "* "] {
        if let Some(after_bullet) = rest.strip_prefix(bullet)
            && (after_bullet.starts_with("[ ] ")
                || after_bullet.starts_with("[x] ")
                || after_bullet.starts_with("[X] "))
        {
            return Some(ListContinuation {
                marker_len: indent_len + 6,
                next_prefix: format!("{indent}{bullet}[ ] "),
            });
        }
    }

    // Lista con viñetas: `- ` o `* `.
    for bullet in ["- ", "* "] {
        if rest.starts_with(bullet) {
            return Some(ListContinuation {
                marker_len: indent_len + 2,
                next_prefix: format!("{indent}{bullet}"),
            });
        }
    }

    // Lista numerada: `1. `, `12. `.
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len > 0
        && rest[digits_len..].starts_with(". ")
        && let Ok(num) = rest[..digits_len].parse::<u64>()
    {
        return Some(ListContinuation {
            marker_len: indent_len + digits_len + 2,
            next_prefix: format!("{indent}{}. ", num.saturating_add(1)),
        });
    }

    // Cita: `> `.
    if indent_len == 0 && rest.starts_with("> ") {
        return Some(ListContinuation {
            marker_len: 2,
            next_prefix: "> ".into(),
        });
    }

    None
}

fn normalize_newlines(s: &str) -> String {
    if s.contains('\r') {
        s.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        s.to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CharClass {
    Word,
    Space,
    Newline,
    Punct,
}

fn char_class(ch: char) -> CharClass {
    if ch == '\n' {
        CharClass::Newline
    } else if ch.is_whitespace() {
        CharClass::Space
    } else if is_word_char(ch) {
        CharClass::Word
    } else {
        CharClass::Punct
    }
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_split_and_join_roundtrips_all_edge_cases() {
        for (title, body) in [
            ("", ""),
            ("Mi título", ""),
            ("Mi título", "Primera línea"),
            ("", "Solo cuerpo"),
            ("Título", "\nCon salto inicial\ny segunda línea"),
            ("Árbol 🔒", "Texto con ñ y **negrita**\n- [ ] tarea"),
        ] {
            let buf = Buffer::from_note(title, body);
            assert_eq!(buf.split_note(), (title.to_string(), body.to_string()));
            assert_eq!(buf.title(), title);
        }
    }

    #[test]
    fn utf16_utf8_conversion_handles_spanish_accents_and_emoji() {
        let buf = Buffer::from_note("Árbol 🔒 fin", "");
        // 'Á' (2B, 1u16), "rbol " (5B, 5u16), '🔒' (4B, 2u16), " fin" (4B, 4u16)
        assert_eq!(buf.len_utf16(), 1 + 5 + 2 + 4);
        for (byte_idx, _) in buf.text().char_indices() {
            let u16 = buf.utf8_to_utf16(byte_idx);
            assert_eq!(buf.utf16_to_utf8(u16), byte_idx);
        }
        assert_eq!(buf.utf16_to_utf8(buf.len_utf16()), buf.len());
    }

    #[test]
    fn undo_and_redo_restore_text_and_selection() {
        let mut buf = Buffer::from_note("Título", "hola");
        let end = buf.len();
        buf.set_cursor(end);
        assert!(buf.replace_range_inner(end..end, " mundo", true, true, false));
        assert_eq!(buf.text(), "Título\nhola mundo");
        assert!(buf.undo());
        assert_eq!(buf.text(), "Título\nhola");
        assert_eq!(buf.head(), end);
        assert!(buf.redo());
        assert_eq!(buf.text(), "Título\nhola mundo");
    }

    #[test]
    fn smart_enter_continues_and_exits_lists_and_quotes() {
        let mut buf = Buffer::from_note("Lista", "- uno");
        buf.set_cursor(buf.len());
        buf.insert_newline_smart();
        assert_eq!(buf.text(), "Lista\n- uno\n- ");
        // Enter en elemento vacío sale de la lista.
        buf.insert_newline_smart();
        assert_eq!(buf.text(), "Lista\n- uno\n");

        let mut tasks = Buffer::from_note("Tareas", "- [x] hecha");
        tasks.set_cursor(tasks.len());
        tasks.insert_newline_smart();
        assert_eq!(tasks.text(), "Tareas\n- [x] hecha\n- [ ] ");

        let mut ordered = Buffer::from_note("Pasos", "  2. segundo");
        ordered.set_cursor(ordered.len());
        ordered.insert_newline_smart();
        assert_eq!(ordered.text(), "Pasos\n  2. segundo\n  3. ");
    }

    #[test]
    fn toggle_wrap_and_checkbox_and_indent() {
        let mut buf = Buffer::from_note("Título", "texto normal");
        let start = "Título\n".len();
        buf.set_selection(start, start + 5);
        assert!(buf.toggle_wrap("**", "**"));
        assert_eq!(buf.text(), "Título\n**texto** normal");
        assert_eq!(&*buf.selected_text(), "texto");
        // Volver a aplicar quita las marcas.
        assert!(buf.toggle_wrap("**", "**"));
        assert_eq!(buf.text(), "Título\ntexto normal");
        // No envuelve la línea del título.
        buf.set_selection(0, 6);
        assert!(!buf.toggle_wrap("**", "**"));

        let mut tasks = Buffer::from_note("T", "- [ ] comprar pan");
        assert!(tasks.toggle_checkbox_on_line(1));
        assert_eq!(tasks.text(), "T\n- [x] comprar pan");
        assert!(tasks.toggle_checkbox_on_line(1));
        assert_eq!(tasks.text(), "T\n- [ ] comprar pan");

        tasks.set_cursor(tasks.len());
        assert!(tasks.indent(false));
        assert_eq!(tasks.text(), "T\n  - [ ] comprar pan");
        assert!(tasks.indent(true));
        assert_eq!(tasks.text(), "T\n- [ ] comprar pan");
    }

    #[test]
    fn ime_dead_key_composition_folds_into_single_undo_step() {
        let mut buf = Buffer::from_note("T", "hol");
        let end = buf.len();
        buf.set_cursor(end);
        // Tecla muerta `´` en teclado español (Wayland pasa `None` en selección marcada).
        assert!(buf.replace_for_ime(end..end, "´", None));
        assert_eq!(buf.text(), "T\nhol´");
        let marked = buf.marked_range().expect("marked range active");
        assert_eq!(&buf.text()[marked.clone()], "´");
        // Confirmación al pulsar `a` -> `á`.
        assert!(buf.replace_range(marked, "á"));
        assert_eq!(buf.text(), "T\nholá");
        assert!(buf.marked_range().is_none());
        // Un solo Deshacer vuelve directamente a `"hol"` sin dejar la tilde suelta.
        assert!(buf.undo());
        assert_eq!(buf.text(), "T\nhol");
    }

    #[test]
    fn search_matches_case_insensitively_across_title_and_body() {
        let buf = Buffer::from_note("Árbol grande", "Un árbol y otro ÁRBOL.");
        let hits = buf.find_matches("árbol");
        assert_eq!(hits.len(), 3);
        assert_eq!(&buf.text()[hits[0].clone()], "Árbol");
        assert_eq!(&buf.text()[hits[1].clone()], "árbol");
        assert_eq!(&buf.text()[hits[2].clone()], "ÁRBOL");
    }
}

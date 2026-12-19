//! Vista GPUI del editor Markdown propio (`MarkdownEditor`).

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{Backspace, Copy as CopyAction, Cut as CutAction};
use gpui_kit::*;
use notes_core::Zeroizing;

use crate::i18n::tr;
use crate::spellcheck::{self, IgnoredWords, SpellLang};

use super::buffer::Buffer;
use super::markdown::{
    InlineStyle, LineKind, ProjectedLine, classify_document, is_safe_link_url,
    project_line_with_kind,
};

/// Ancho máximo de lectura de la columna centrada (estilo Bear / Obsidian).
const MAX_CONTENT_WIDTH: f32 = 740.0;
const HORIZONTAL_PADDING: f32 = 32.0;
const TOP_PADDING: f32 = 12.0;
const BOTTOM_PADDING: f32 = 120.0;
const CARET_BLINK_MS: u64 = 530;
const DRAG_AUTOSCROLL_MS: u64 = 16;
const SPELLCHECK_DEBOUNCE_MS: u64 = 200;
const MAX_SPELL_SUGGESTIONS: usize = 6;

/// Eventos emitidos por el editor hacia `NotesApp`.
#[derive(Clone, Debug)]
pub enum MarkdownEditorEvent {
    /// El texto cambió (dispara autoguardado y actualiza la barra lateral).
    Changed,
    /// El ratón entró en un enlace seguro (`Some(url)`) o salió de él (`None`).
    HoverLink(Option<String>),
}

#[derive(Clone, Copy)]
struct LineMetrics {
    font_size: Pixels,
    line_height: Pixels,
    weight: FontWeight,
    margin_top: Pixels,
    margin_bottom: Pixels,
    gutter_left: Pixels,
}

struct LayoutLine {
    line_ix: usize,
    raw_range: Range<usize>,
    projected: ProjectedLine,
    metrics: LineMetrics,
    /// Coordenada Y relativa al inicio del contenido (antes del scroll).
    content_y: Pixels,
    /// Altura total ocupada por el bloque de texto (sin márgenes).
    text_height: Pixels,
    /// Coordenada X absoluta donde empieza el texto de la línea.
    text_x: Pixels,
    wrapped: Option<WrappedLine>,
    /// Etiqueta numerada en el margen (`1.`, `2.`) cuando la línea está inactiva.
    ordered_gutter: Option<WrappedLine>,
    /// Caja clicable de la casilla `- [ ]` / `- [x]` en coordenadas de ventana.
    checkbox_bounds: Option<Bounds<Pixels>>,
}

struct CodeBlockRect {
    /// Coordenada Y superior relativa al inicio del contenido (antes del scroll).
    content_top: Pixels,
    /// Coordenada Y inferior relativa al inicio del contenido (antes del scroll).
    content_bottom: Pixels,
    /// Etiqueta de idioma opcional (arriba a la derecha) cuando la apertura está inactiva.
    language_badge: Option<WrappedLine>,
    badge_line_height: Pixels,
}

/// Clave de caché del layout moldeado (sin texto en claro) para evitar remoldear todo el
/// documento en cada píxel de arrastre, desplazamiento o parpadeo del cursor.
#[derive(Clone, PartialEq, Eq)]
struct LayoutKey {
    content_rev: u64,
    spell_rev: u64,
    suppressed_word: Option<(usize, usize)>,
    active_line: Option<usize>,
    marked: Option<(usize, usize)>,
    raw_mode: bool,
    readonly: bool,
    content_left_bits: u32,
    content_width_bits: u32,
    dark_mode: bool,
    palette_bits: [[u32; 4]; 5],
    base_font: SharedString,
    mono_font: SharedString,
}

#[derive(Clone, Copy)]
struct ScrollbarGeometry {
    thumb: Bounds<Pixels>,
    hit_track: Bounds<Pixels>,
    track_top: Pixels,
    track_span: Pixels,
    max_scroll: Pixels,
}

#[derive(Default)]
struct EditorLayout {
    key: Option<LayoutKey>,
    bounds: Bounds<Pixels>,
    content_left: Pixels,
    content_width: Pixels,
    total_height: Pixels,
    scroll_y: Pixels,
    lines: Vec<LayoutLine>,
    code_blocks: Vec<CodeBlockRect>,
}

impl EditorLayout {
    fn clear(&mut self) {
        self.key = None;
        self.lines.clear();
        self.code_blocks.clear();
        self.total_height = px(0.);
    }

    fn line_for_doc_offset(&self, offset: usize) -> Option<&LayoutLine> {
        self.lines
            .iter()
            .find(|l| offset >= l.raw_range.start && offset <= l.raw_range.end)
            .or_else(|| self.lines.last())
    }

    /// Posición `(x, y_en_ventana)` y altura del cursor para un desplazamiento de documento.
    fn caret_rect(&self, doc_offset: usize) -> Option<(Point<Pixels>, Pixels)> {
        let line = self.line_for_doc_offset(doc_offset)?;
        let raw_local = doc_offset
            .saturating_sub(line.raw_range.start)
            .min(line.raw_range.len());
        let disp = line.projected.raw_to_display(raw_local);
        let rel = match &line.wrapped {
            Some(w) => w
                .position_for_index(disp, line.metrics.line_height)
                .unwrap_or_else(|| {
                    let rows = w.wrap_boundaries().len();
                    point(px(0.), line.metrics.line_height * rows as f32)
                }),
            None => point(px(0.), px(0.)),
        };
        let origin = point(
            line.text_x + rel.x,
            self.bounds.origin.y + line.content_y - self.scroll_y + rel.y,
        );
        Some((origin, line.metrics.line_height))
    }

    /// Convierte un punto de ventana en un desplazamiento UTF-8 del documento.
    fn doc_offset_for_point(&self, pos: Point<Pixels>) -> usize {
        let Some(first) = self.lines.first() else {
            return 0;
        };
        let rel_y = pos.y - self.bounds.origin.y + self.scroll_y;
        if rel_y < first.content_y {
            return 0;
        }
        if let Some(last) = self.lines.last()
            && rel_y > last.content_y + last.text_height + last.metrics.margin_bottom
        {
            return last.raw_range.end;
        }
        let target_line = self
            .lines
            .iter()
            .find(|l| rel_y <= l.content_y + l.text_height + l.metrics.margin_bottom)
            .unwrap_or_else(|| self.lines.last().unwrap());

        let local_x = (pos.x - target_line.text_x).max(px(0.));
        let local_y = (rel_y - target_line.content_y)
            .max(px(0.))
            .min((target_line.text_height - px(1.)).max(px(0.)));

        let disp_idx = match &target_line.wrapped {
            Some(w) => match w.closest_index_for_position(
                point(local_x, local_y),
                target_line.metrics.line_height,
            ) {
                Ok(i) | Err(i) => i,
            },
            None => 0,
        };
        let raw_local = target_line.projected.display_to_raw(disp_idx);
        target_line.raw_range.start + raw_local.min(target_line.raw_range.len())
    }

    fn checkbox_line_at(&self, pos: Point<Pixels>) -> Option<usize> {
        self.lines
            .iter()
            .find(|l| l.checkbox_bounds.is_some_and(|b| b.contains(&pos)))
            .map(|l| l.line_ix)
    }

    /// URL del enlace seguro situado exactamente bajo `pos`, si hay alguno.
    fn link_at(&self, pos: Point<Pixels>) -> Option<&str> {
        if !self.bounds.contains(&pos) {
            return None;
        }
        let rel_y = pos.y - self.bounds.origin.y + self.scroll_y;
        let line = self
            .lines
            .iter()
            .find(|l| rel_y >= l.content_y && rel_y < l.content_y + l.text_height)?;
        if line.projected.links.is_empty() || pos.x < line.text_x {
            return None;
        }
        let wrapped = line.wrapped.as_ref()?;
        let local = point(pos.x - line.text_x, rel_y - line.content_y);
        let disp_idx = wrapped
            .index_for_position(local, line.metrics.line_height)
            .ok()?;
        line.projected.link_at_display(disp_idx)
    }

    /// Rango crudo de la palabra subrayada como error ortográfico bajo `pos`, si hay alguna.
    fn spell_error_at(
        &self,
        pos: Point<Pixels>,
        errors: &[Range<usize>],
        suppressed: Option<(usize, usize)>,
    ) -> Option<Range<usize>> {
        if errors.is_empty() || !self.bounds.contains(&pos) {
            return None;
        }
        let rel_y = pos.y - self.bounds.origin.y + self.scroll_y;
        let line = self
            .lines
            .iter()
            .find(|l| rel_y >= l.content_y && rel_y < l.content_y + l.text_height)?;
        if pos.x < line.text_x {
            return None;
        }
        let wrapped = line.wrapped.as_ref()?;
        let local = point(pos.x - line.text_x, rel_y - line.content_y);
        let disp_idx = wrapped
            .index_for_position(local, line.metrics.line_height)
            .ok()?;
        for err in errors {
            if err.end <= line.raw_range.start {
                continue;
            }
            if err.start >= line.raw_range.end {
                break;
            }
            if suppressed == Some((err.start, err.end)) {
                continue;
            }
            let rs = err.start.saturating_sub(line.raw_range.start);
            let re = (err.end.min(line.raw_range.end)).saturating_sub(line.raw_range.start);
            let disp = line.projected.raw_range_to_display(rs..re);
            if disp.start <= disp_idx && disp_idx < disp.end {
                return Some(err.clone());
            }
        }
        None
    }

    /// Rectángulo en coordenadas de ventana para anclar el menú de sugerencias bajo `range`.
    fn range_anchor_bounds(&self, range: &Range<usize>) -> Option<Bounds<Pixels>> {
        let (start_pt, height) = self.caret_rect(range.start)?;
        let width = self
            .caret_rect(range.end)
            .filter(|(end_pt, _)| (px_f32(end_pt.y - start_pt.y)).abs() < 1.0)
            .map(|(end_pt, _)| (end_pt.x - start_pt.x).max(px(16.)))
            .unwrap_or(px(48.));
        let bounds = Bounds::new(start_pt, size(width, height));
        let vis_top = self.bounds.origin.y;
        let vis_bottom = self.bounds.origin.y + self.bounds.size.height;
        (bounds.origin.y + bounds.size.height >= vis_top && bounds.origin.y <= vis_bottom)
            .then_some(bounds)
    }

    fn scrollbar_geometry(&self, active: bool) -> Option<ScrollbarGeometry> {
        let bounds = self.bounds;
        if self.total_height <= bounds.size.height || bounds.size.height <= px(20.) {
            return None;
        }
        let ratio = bounds.size.height / self.total_height;
        let thumb_h = (bounds.size.height * ratio).max(px(28.));
        let max_scroll = (self.total_height - bounds.size.height).max(px(1.));
        let track_top = bounds.origin.y + px(4.);
        let track_span = (bounds.size.height - thumb_h - px(8.)).max(px(0.));
        let thumb_y = track_top + track_span * (self.scroll_y / max_scroll);
        let thumb_w = if active { px(7.) } else { px(5.) };
        let right_margin = if active { px(3.) } else { px(4.) };
        let thumb = Bounds::new(
            point(
                bounds.origin.x + bounds.size.width - thumb_w - right_margin,
                thumb_y,
            ),
            size(thumb_w, thumb_h),
        );
        let hit_w = px(16.);
        let hit_track = Bounds::new(
            point(bounds.origin.x + bounds.size.width - hit_w, bounds.origin.y),
            size(hit_w, bounds.size.height),
        );
        Some(ScrollbarGeometry {
            thumb,
            hit_track,
            track_top,
            track_span,
            max_scroll,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
enum DragMode {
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
    fn is_active(&self) -> bool {
        !matches!(self, Self::None)
    }

    fn is_selection(&self) -> bool {
        matches!(self, Self::Char | Self::Word(_) | Self::Line(_))
    }

    fn is_scrollbar(&self) -> bool {
        matches!(self, Self::Scrollbar { .. })
    }
}

/// Menú flotante de sugerencias ortográficas (se borra con `Zeroizing` al cerrarse).
struct SpellMenu {
    range: Range<usize>,
    word: Zeroizing<String>,
    suggestions: Vec<Zeroizing<String>>,
}

/// Editor Markdown propio con buffer `Zeroizing`, Live Preview e IME nativo.
pub struct MarkdownEditor {
    buffer: Buffer,
    /// Versión incremental del texto para invalidar la caché de layout moldeado.
    content_rev: u64,
    readonly: bool,
    /// Modo «Ver Markdown sin formato»: muestra todas las líneas con su sintaxis visible.
    raw_mode: bool,
    focus_handle: FocusHandle,
    scroll_y: Pixels,
    /// Pedir que el siguiente `prepaint` desplace el scroll para enseñar el cursor.
    reveal_caret: bool,
    /// Columna horizontal preferida al pulsar ↑ / ↓.
    goal_x: Option<Pixels>,
    drag_mode: DragMode,
    /// Bandera compartida con el listener de ventana para capturar arrastres desde el
    /// primer fotograma sin coste cuando no se está arrastrando.
    dragging_flag: Rc<Cell<bool>>,
    drag_start_y: Pixels,
    drag_pos: Point<Pixels>,
    drag_moved: bool,
    drag_scroll_epoch: usize,
    _drag_scroll_task: Option<Task<()>>,
    scrollbar_hovered: bool,
    hovered_link: Option<String>,
    primary_mod_held: bool,
    caret_visible: bool,
    blink_epoch: usize,
    _blink_task: Option<Task<()>>,
    /// Estado de búsqueda dentro de la nota (`⌘F`).
    search_query: String,
    search_matches: Vec<Range<usize>>,
    active_match: Option<usize>,
    /// Corrector ortográfico en proceso (ver `spellcheck.rs`).
    spell_lang: SpellLang,
    ignored_words: Arc<IgnoredWords>,
    spell_errors: Vec<Range<usize>>,
    spell_rev: u64,
    spell_epoch: usize,
    _spell_task: Option<Task<()>>,
    last_doc_len: usize,
    last_line_count: usize,
    /// Oculta el subrayado de la palabra que se está escribiendo hasta salir de ella.
    suppress_word_at_caret: bool,
    pending_spell_click: Option<Range<usize>>,
    spell_menu_epoch: usize,
    _spell_menu_task: Option<Task<()>>,
    spell_menu: Option<SpellMenu>,
    last_closed_spell: Option<(Range<usize>, Instant)>,
    layout: Rc<RefCell<EditorLayout>>,
}

impl EventEmitter<MarkdownEditorEvent> for MarkdownEditor {}

impl Focusable for MarkdownEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Drop for MarkdownEditor {
    fn drop(&mut self) {
        self.dragging_flag.set(false);
        self.spell_menu = None;
        self.spell_errors.clear();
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
        let last_doc_len = buffer.len();
        let last_line_count = buffer.line_ranges().len();
        let mut editor = Self {
            buffer,
            content_rev: 0,
            readonly,
            raw_mode: false,
            focus_handle: cx.focus_handle(),
            scroll_y: px(0.),
            reveal_caret: false,
            goal_x: None,
            drag_mode: DragMode::None,
            dragging_flag: Rc::new(Cell::new(false)),
            drag_start_y: px(0.),
            drag_pos: point(px(0.), px(0.)),
            drag_moved: false,
            drag_scroll_epoch: 0,
            _drag_scroll_task: None,
            scrollbar_hovered: false,
            hovered_link: None,
            primary_mod_held: false,
            caret_visible: true,
            blink_epoch: 0,
            _blink_task: None,
            search_query: String::new(),
            search_matches: Vec::new(),
            active_match: None,
            spell_lang,
            ignored_words,
            spell_errors: Vec::new(),
            spell_rev: 0,
            spell_epoch: 0,
            _spell_task: None,
            last_doc_len,
            last_line_count,
            suppress_word_at_caret: false,
            pending_spell_click: None,
            spell_menu_epoch: 0,
            _spell_menu_task: None,
            spell_menu: None,
            last_closed_spell: None,
            layout: Rc::new(RefCell::new(EditorLayout::default())),
        };
        editor.schedule_spellcheck(Duration::ZERO, cx);
        editor
    }

    pub fn set_spell_lang(&mut self, lang: SpellLang, cx: &mut Context<Self>) {
        if self.spell_lang == lang {
            return;
        }
        self.spell_lang = lang;
        self.close_spell_menu(false, cx);
        if !lang.is_enabled() {
            self.spell_epoch = self.spell_epoch.wrapping_add(1);
            self._spell_task = None;
            self.clear_spell_errors();
            cx.notify();
        } else {
            self.schedule_spellcheck(Duration::ZERO, cx);
        }
    }

    fn clear_spell_errors(&mut self) {
        if !self.spell_errors.is_empty() {
            self.spell_errors.clear();
            self.spell_rev = self.spell_rev.wrapping_add(1);
        }
    }

    fn suppressed_spell_word(&self, focused: bool) -> Option<(usize, usize)> {
        if !self.suppress_word_at_caret
            || self.readonly
            || !focused
            || !self.buffer.selection().is_empty()
        {
            return None;
        }
        let head = self.buffer.head();
        self.spell_errors
            .iter()
            .find(|r| r.start < head && head <= r.end)
            .map(|r| (r.start, r.end))
    }

    fn adjust_spell_errors_on_edit(&mut self) {
        let cur_len = self.buffer.len();
        let delta = cur_len as isize - self.last_doc_len as isize;
        self.last_doc_len = cur_len;
        let cur_lines = self.buffer.line_ranges().len();
        let same_line_count = cur_lines == self.last_line_count;
        self.last_line_count = cur_lines;
        if self.spell_errors.is_empty() {
            return;
        }
        if !same_line_count {
            self.clear_spell_errors();
            return;
        }
        let line_range = self.buffer.line_range_at(self.buffer.head());
        let line_start = line_range.start;
        let old_line_end = (line_range.end as isize - delta).max(line_start as isize) as usize;
        let mut shifted = Vec::with_capacity(self.spell_errors.len());
        for r in self.spell_errors.drain(..) {
            if r.end <= line_start {
                shifted.push(r);
            } else if r.start >= old_line_end {
                let ns = (r.start as isize + delta).max(0) as usize;
                let ne = (r.end as isize + delta).max(ns as isize) as usize;
                if ne <= cur_len {
                    shifted.push(ns..ne);
                }
            }
        }
        self.spell_errors = shifted;
        self.spell_rev = self.spell_rev.wrapping_add(1);
    }

    fn schedule_spellcheck(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.spell_epoch = self.spell_epoch.wrapping_add(1);
        if self.readonly || !self.spell_lang.is_enabled() {
            self._spell_task = None;
            return;
        }
        let epoch = self.spell_epoch;
        let rev = self.content_rev;
        let lang = self.spell_lang;
        let ignored = self.ignored_words.clone();
        self._spell_task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let snapshot = this
                .update(cx, |this, _| {
                    (this.spell_epoch == epoch && this.content_rev == rev)
                        .then(|| Zeroizing::new(this.buffer.text().to_string()))
                })
                .ok()
                .flatten();
            let Some(snapshot) = snapshot else {
                return;
            };
            let errors = cx
                .background_executor()
                .spawn(async move { spellcheck::check_document(&snapshot, lang, &ignored) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.spell_epoch != epoch || this.content_rev != rev {
                    return;
                }
                if this.spell_errors != errors {
                    this.spell_errors = errors;
                    this.spell_rev = this.spell_rev.wrapping_add(1);
                }
                this._spell_task = None;
                cx.notify();
            });
        }));
    }

    fn request_spell_menu(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if self.readonly || !self.spell_lang.is_enabled() {
            return;
        }
        let Some(slice) = self.buffer.text().get(range.clone()) else {
            return;
        };
        let word = Zeroizing::new(slice.to_string());
        let lang = self.spell_lang;
        let rev = self.content_rev;
        self.spell_menu_epoch = self.spell_menu_epoch.wrapping_add(1);
        let epoch = self.spell_menu_epoch;
        let word_for_bg = word.clone();
        self._spell_menu_task = Some(cx.spawn(async move |this, cx| {
            let suggestions = cx
                .background_executor()
                .spawn(
                    async move { spellcheck::suggest(lang, &word_for_bg, MAX_SPELL_SUGGESTIONS) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.spell_menu_epoch != epoch || this.content_rev != rev || this.readonly {
                    return;
                }
                this.spell_menu = Some(SpellMenu {
                    range,
                    word,
                    suggestions,
                });
                this._spell_menu_task = None;
                cx.notify();
            });
        }));
    }

    fn close_spell_menu(&mut self, notify: bool, cx: &mut Context<Self>) {
        self.spell_menu_epoch = self.spell_menu_epoch.wrapping_add(1);
        self._spell_menu_task = None;
        if let Some(menu) = self.spell_menu.take() {
            self.last_closed_spell = Some((menu.range, Instant::now()));
            if notify {
                cx.notify();
            }
        }
    }

    fn apply_spell_suggestion(
        &mut self,
        range: Range<usize>,
        expected: &str,
        replacement: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_spell_menu(false, cx);
        if self.readonly || self.buffer.text().get(range.clone()) != Some(expected) {
            cx.notify();
            return;
        }
        window.focus(&self.focus_handle, cx);
        if self.buffer.replace_word(range, replacement) {
            self.mark_edited(window, cx);
            self.suppress_word_at_caret = false;
            self.schedule_spellcheck(Duration::ZERO, cx);
        }
    }

    fn ignore_spell_word(&mut self, word: &str, cx: &mut Context<Self>) {
        self.close_spell_menu(false, cx);
        self.ignored_words.ignore(word);
        let key = Zeroizing::new(spellcheck::normalize_key(word));
        let text = self.buffer.text();
        let before = self.spell_errors.len();
        self.spell_errors.retain(|r| {
            text.get(r.clone())
                .is_none_or(|s| spellcheck::normalize_key(s) != key.as_str())
        });
        if self.spell_errors.len() != before {
            self.spell_rev = self.spell_rev.wrapping_add(1);
        }
        cx.notify();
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

    fn clear_hovered_link(&mut self, cx: &mut Context<Self>) {
        if self.hovered_link.take().is_some() {
            cx.emit(MarkdownEditorEvent::HoverLink(None));
        }
    }

    // ---------- Búsqueda en la nota (⌘F) ----------

    pub fn set_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.search_query = query;
        self.recompute_search(true);
        cx.notify();
    }

    pub fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search_query.clear();
        self.search_matches.clear();
        self.active_match = None;
        cx.notify();
    }

    pub fn next_search_match(&mut self, cx: &mut Context<Self>) {
        let total = self.search_matches.len();
        if total == 0 {
            return;
        }
        let next = match self.active_match {
            Some(i) => (i + 1) % total,
            None => 0,
        };
        self.jump_to_match(next, cx);
    }

    pub fn previous_search_match(&mut self, cx: &mut Context<Self>) {
        let total = self.search_matches.len();
        if total == 0 {
            return;
        }
        let prev = match self.active_match {
            Some(0) | None => total - 1,
            Some(i) => i - 1,
        };
        self.jump_to_match(prev, cx);
    }

    /// `(coincidencia_actual_1based, total)` para la barra de búsqueda.
    pub fn search_progress(&self) -> (usize, usize) {
        let total = self.search_matches.len();
        let current = self.active_match.map_or(0, |i| i + 1);
        (current, total)
    }

    fn recompute_search(&mut self, jump: bool) {
        if self.search_query.is_empty() {
            self.search_matches.clear();
            self.active_match = None;
            return;
        }
        self.search_matches = self.buffer.find_matches(&self.search_query);
        if self.search_matches.is_empty() {
            self.active_match = None;
            return;
        }
        let head = self.buffer.head();
        let best = self
            .search_matches
            .iter()
            .position(|r| r.start >= head)
            .unwrap_or(0);
        self.active_match = Some(best);
        if jump {
            let target = self.search_matches[best].clone();
            self.buffer.set_selection(target.start, target.end);
            self.reveal_caret = true;
        }
    }

    fn jump_to_match(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.active_match = Some(ix);
        if let Some(range) = self.search_matches.get(ix).cloned() {
            self.buffer.set_selection(range.start, range.end);
            self.reveal_caret = true;
        }
        cx.notify();
    }

    // ---------- Notificaciones y parpadeo ----------

    fn mark_edited(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.content_rev = self.content_rev.wrapping_add(1);
        self.close_spell_menu(false, cx);
        self.pending_spell_click = None;
        self.suppress_word_at_caret = true;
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

    fn mark_selection_moved(
        &mut self,
        clear_goal_x: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.mark_selection_moved_with_reveal(clear_goal_x, true, window, cx);
    }

    fn mark_selection_moved_with_reveal(
        &mut self,
        clear_goal_x: bool,
        reveal: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.close_spell_menu(false, cx);
        self.suppress_word_at_caret = false;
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
        self.caret_visible = true;
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        let epoch = self.blink_epoch;
        if self.readonly {
            self._blink_task = None;
            return;
        }
        self._blink_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(CARET_BLINK_MS))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.blink_epoch != epoch {
                            return false;
                        }
                        this.caret_visible = !this.caret_visible;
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

    // ---------- Acciones de teclado y ratón ----------

    fn handle_backspace_action(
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

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

        if key == "escape" && self.spell_menu.is_some() {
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

    fn on_secondary_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.pending_spell_click = None;
        self.suppress_word_at_caret = false;
        self.close_spell_menu(false, cx);
        if self.readonly || !self.spell_lang.is_enabled() {
            cx.notify();
            return;
        }
        let hit = self
            .layout
            .borrow()
            .spell_error_at(ev.position, &self.spell_errors, None);
        if let Some(range) = hit {
            self.buffer.set_cursor(range.end);
            self.request_spell_menu(range, cx);
            cx.stop_propagation();
        }
        cx.notify();
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos") && ev.modifiers.control && ev.click_count == 1 {
            self.on_secondary_mouse_down(ev, window, cx);
            return;
        }
        let was_focused = self.focus_handle.is_focused(window);
        let suppressed_before = self.suppressed_spell_word(was_focused);
        window.focus(&self.focus_handle, cx);
        self.buffer.set_marked_range(None);
        self.pending_spell_click = None;
        let same_as_open = self.spell_menu.as_ref().map(|m| m.range.clone());
        self.close_spell_menu(false, cx);

        // Barra de desplazamiento: arrastrar el pulgar o pulsar el carril para saltar sin
        // perder la selección actual (permite hacer clic, bajar y Mayús+clic).
        let scrollbar = self
            .layout
            .borrow()
            .scrollbar_geometry(self.scrollbar_hovered || self.drag_mode.is_scrollbar());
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
                        && self.spell_lang.is_enabled()
                        && !ev.modifiers.alt
                        && !ev.modifiers.control
                        && !primary_link_modifier(ev.modifiers)
                        && let Some(range) = self.layout.borrow().spell_error_at(
                            ev.position,
                            &self.spell_errors,
                            suppressed_before,
                        )
                    {
                        let just_closed = same_as_open.as_ref() == Some(&range)
                            || self.last_closed_spell.as_ref().is_some_and(|(r, t)| {
                                *r == range && t.elapsed() < Duration::from_millis(80)
                            });
                        if !just_closed {
                            self.pending_spell_click = Some(range);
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
        self.drag_mode = mode;
        self.dragging_flag.set(true);
        self.drag_start_y = pos.y;
        self.drag_pos = pos;
        self.drag_moved = false;
        self.drag_scroll_epoch = self.drag_scroll_epoch.wrapping_add(1);
        self._drag_scroll_task = None;
    }

    fn stop_drag(&mut self, cx: &mut Context<Self>) {
        let pending_spell = self.pending_spell_click.take();
        if !self.drag_mode.is_active() {
            return;
        }
        let was_scrollbar = self.drag_mode.is_scrollbar();
        let was_moved = self.drag_moved;
        self.drag_mode = DragMode::None;
        self.dragging_flag.set(false);
        self.drag_moved = false;
        self.drag_scroll_epoch = self.drag_scroll_epoch.wrapping_add(1);
        self._drag_scroll_task = None;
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

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let primary_held = primary_link_modifier(ev.modifiers);
        let mod_changed = self.primary_mod_held != primary_held;
        self.primary_mod_held = primary_held;

        // Durante un arrastre, el listener global de ventana (`on_drag_move`) atiende todos
        // los movimientos, incluso cuando el puntero sale fuera del editor.
        if self.drag_mode.is_active() {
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

    fn on_drag_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.drag_mode.is_active() {
            return;
        }
        self.clear_hovered_link(cx);
        if ev.pressed_button != Some(MouseButton::Left) {
            self.stop_drag(cx);
            return;
        }
        self.drag_pos = ev.position;
        if (px_f32(ev.position.y - self.drag_start_y)).abs() >= 2.0 {
            self.drag_moved = true;
        }

        if let DragMode::Scrollbar { grab_offset_y } = self.drag_mode {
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
        let (new_anchor, new_head) = match &self.drag_mode {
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
        if !self.drag_mode.is_selection() {
            return 0.0;
        }
        let bounds = self.layout.borrow().bounds;
        let top = px_f32(bounds.origin.y);
        let bottom = px_f32(bounds.origin.y + bounds.size.height);
        let py = px_f32(self.drag_pos.y);
        let delta = edge_autoscroll_delta(py, top, bottom);
        if delta == 0.0 {
            return 0.0;
        }
        // Fuera del área visible siempre desplaza; dentro de la franja interior solo si el
        // usuario arrastró hacia ese borde (evita mover un clic horizontal en la última línea).
        let outside = py < top || py > bottom;
        if !outside {
            let start_y = px_f32(self.drag_start_y);
            if !self.drag_moved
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
            if self._drag_scroll_task.is_some() {
                self.drag_scroll_epoch = self.drag_scroll_epoch.wrapping_add(1);
                self._drag_scroll_task = None;
            }
            return;
        }
        if self._drag_scroll_task.is_some() {
            return;
        }
        self.drag_scroll_epoch = self.drag_scroll_epoch.wrapping_add(1);
        let epoch = self.drag_scroll_epoch;
        self._drag_scroll_task = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(DRAG_AUTOSCROLL_MS))
                    .await;
                let keep_going = this
                    .update_in(cx, |this, window, cx| {
                        if this.drag_scroll_epoch != epoch || !this.drag_mode.is_selection() {
                            return false;
                        }
                        let delta = this.current_autoscroll_delta();
                        if delta == 0.0 {
                            this._drag_scroll_task = None;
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
                        let pos = this.drag_pos;
                        this.update_selection_for_drag_pos(pos, window, cx);
                        if moved {
                            cx.notify();
                            true
                        } else {
                            this._drag_scroll_task = None;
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

    fn on_hover(&mut self, hovered: &bool, _: &mut Window, cx: &mut Context<Self>) {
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

    fn on_modifiers_changed(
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

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_drag(cx);
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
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
            if self.drag_mode.is_selection() {
                let pos = ev.position;
                self.drag_pos = pos;
                self.update_selection_for_drag_pos(pos, window, cx);
            }
            cx.notify();
        }
    }
    /// Menú flotante de sugerencias ortográficas; no roba el foco al editor para poder
    /// seguir escribiendo o borrar directamente si no se quiere ninguna sugerencia.
    fn render_spell_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.spell_menu.as_ref()?;
        let anchor = self.layout.borrow().range_anchor_bounds(&menu.range)?;
        let theme = cx.theme().clone();
        let range = menu.range.clone();
        let word = menu.word.clone();

        let mut panel = div()
            .id("spell-menu")
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(156.))
            .max_w(px(260.))
            .p_1()
            .rounded_md()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_spell_menu(true, cx)));

        if menu.suggestions.is_empty() {
            panel = panel.child(
                div()
                    .px_2p5()
                    .py_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(tr("Sin sugerencias", "No suggestions")),
            );
        } else {
            let hover_bg = theme.accent;
            for (ix, sug) in menu.suggestions.iter().enumerate() {
                let label = sug.to_string();
                let r = range.clone();
                let expected = word.clone();
                let replacement = sug.clone();
                panel = panel.child(
                    div()
                        .id(("spell-sug", ix))
                        .px_2p5()
                        .py_1()
                        .rounded_sm()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_spell_suggestion(
                                r.clone(),
                                expected.as_str(),
                                replacement.as_str(),
                                window,
                                cx,
                            );
                        }))
                        .child(label),
                );
            }
        }

        let hover_bg = theme.accent;
        let word_to_ignore = word;
        panel = panel.child(div().h(px(1.)).my_1().bg(theme.border)).child(
            div()
                .id("spell-ignore")
                .px_2p5()
                .py_1()
                .rounded_sm()
                .text_xs()
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.ignore_spell_word(word_to_ignore.as_str(), cx);
                }))
                .child(tr("Ignorar en esta sesión", "Ignore this session")),
        );

        Some(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .attach(anchor, Anchor::BottomLeft)
                    .offset(point(px(0.), px(4.)))
                    .child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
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

impl Render for MarkdownEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let layout_cell = self.layout.clone();
        let link_cursor = self.hovered_link.is_some() && self.primary_mod_held;
        let sb_cursor = self.scrollbar_hovered || self.drag_mode.is_scrollbar();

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

fn primary_link_modifier(m: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform && !m.control && !m.alt
    } else {
        m.control && !m.platform && !m.alt
    }
}

fn metrics_for(kind: &LineKind, active: bool) -> LineMetrics {
    match kind {
        LineKind::Title => LineMetrics {
            font_size: px(26.),
            line_height: px(36.),
            weight: FontWeight::BOLD,
            margin_top: px(4.),
            margin_bottom: px(10.),
            gutter_left: px(0.),
        },
        LineKind::Heading { level: 1, .. } => LineMetrics {
            font_size: px(22.),
            line_height: px(32.),
            weight: FontWeight::BOLD,
            margin_top: px(12.),
            margin_bottom: px(4.),
            gutter_left: px(0.),
        },
        LineKind::Heading { level: 2, .. } => LineMetrics {
            font_size: px(18.),
            line_height: px(27.),
            weight: FontWeight::SEMIBOLD,
            margin_top: px(10.),
            margin_bottom: px(3.),
            gutter_left: px(0.),
        },
        LineKind::Heading { .. } => LineMetrics {
            font_size: px(16.),
            line_height: px(24.),
            weight: FontWeight::SEMIBOLD,
            margin_top: px(8.),
            margin_bottom: px(2.),
            gutter_left: px(0.),
        },
        LineKind::Task { indent, .. } => LineMetrics {
            font_size: px(15.),
            line_height: px(24.),
            weight: FontWeight::NORMAL,
            margin_top: px(2.),
            margin_bottom: px(2.),
            gutter_left: if active {
                px(0.)
            } else {
                px(24. + (*indent / 2) as f32 * 18.)
            },
        },
        LineKind::Bullet { indent, .. } => LineMetrics {
            font_size: px(15.),
            line_height: px(24.),
            weight: FontWeight::NORMAL,
            margin_top: px(2.),
            margin_bottom: px(2.),
            gutter_left: if active {
                px(0.)
            } else {
                px(20. + (*indent / 2) as f32 * 18.)
            },
        },
        LineKind::Ordered { indent, .. } => LineMetrics {
            font_size: px(15.),
            line_height: px(24.),
            weight: FontWeight::NORMAL,
            margin_top: px(2.),
            margin_bottom: px(2.),
            gutter_left: if active {
                px(0.)
            } else {
                px(26. + (*indent / 2) as f32 * 18.)
            },
        },
        LineKind::Quote { .. } => LineMetrics {
            font_size: px(15.),
            line_height: px(24.),
            weight: FontWeight::NORMAL,
            margin_top: px(3.),
            margin_bottom: px(3.),
            gutter_left: px(16.),
        },
        LineKind::Divider => LineMetrics {
            font_size: px(15.),
            line_height: px(22.),
            weight: FontWeight::NORMAL,
            margin_top: px(6.),
            margin_bottom: px(6.),
            gutter_left: px(0.),
        },
        LineKind::CodeFenceOpen { language } => LineMetrics {
            font_size: px(13.5),
            line_height: if active {
                px(22.)
            } else if language.is_empty() {
                px(8.)
            } else {
                px(20.)
            },
            weight: FontWeight::NORMAL,
            margin_top: px(8.),
            margin_bottom: px(0.),
            gutter_left: px(14.),
        },
        LineKind::CodeLine => LineMetrics {
            font_size: px(13.5),
            line_height: px(21.),
            weight: FontWeight::NORMAL,
            margin_top: px(0.),
            margin_bottom: px(0.),
            gutter_left: px(14.),
        },
        LineKind::CodeFenceClose => LineMetrics {
            font_size: px(13.5),
            line_height: if active { px(22.) } else { px(8.) },
            weight: FontWeight::NORMAL,
            margin_top: px(0.),
            margin_bottom: px(8.),
            gutter_left: px(14.),
        },
        LineKind::Paragraph => LineMetrics {
            font_size: px(15.),
            line_height: px(24.),
            weight: FontWeight::NORMAL,
            margin_top: px(1.),
            margin_bottom: px(2.),
            gutter_left: px(0.),
        },
    }
}

fn prepaint_editor(
    entity: &Entity<MarkdownEditor>,
    layout_cell: &Rc<RefCell<EditorLayout>>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<MarkdownEditor> {
    let theme = cx.theme().clone();
    let base_font_family = theme.font_family.clone();
    let mono_font_family = theme.mono_font_family.clone();

    let (
        content_rev,
        spell_rev,
        suppressed_word,
        head,
        active_line,
        marked,
        readonly,
        raw_mode,
        mut scroll_y,
        reveal_caret,
    ) = {
        let editor = entity.read(cx);
        let focused = editor.focus_handle.is_focused(window);
        // Solo expandir la línea del ancla (no todas las de una selección multilínea):
        // evita que enlaces largos, marcadores o bloques de código hagan saltar el texto
        // bajo el cursor al arrastrar o pulsar ⌘A.
        let active_line = (!editor.raw_mode && !editor.readonly && focused)
            .then(|| editor.buffer.line_index_at(editor.buffer.anchor()));
        (
            editor.content_rev,
            editor.spell_rev,
            editor.suppressed_spell_word(focused),
            editor.buffer.head(),
            active_line,
            editor.buffer.marked_range(),
            editor.readonly,
            editor.raw_mode,
            editor.scroll_y,
            editor.reveal_caret,
        )
    };

    let avail_w = (bounds.size.width - px(HORIZONTAL_PADDING * 2.)).max(px(120.));
    let content_width = avail_w.min(px(MAX_CONTENT_WIDTH));
    let content_left = bounds.origin.x + (bounds.size.width - content_width) / 2.;

    let key = LayoutKey {
        content_rev,
        spell_rev,
        suppressed_word,
        active_line,
        marked: marked.as_ref().map(|r| (r.start, r.end)),
        raw_mode,
        readonly,
        content_left_bits: px_f32(content_left).to_bits(),
        content_width_bits: px_f32(content_width).to_bits(),
        dark_mode: theme.is_dark(),
        palette_bits: [
            hsla_bits(theme.foreground),
            hsla_bits(theme.muted_foreground),
            hsla_bits(theme.link),
            hsla_bits(theme.muted),
            hsla_bits(theme.danger),
        ],
        base_font: base_font_family.clone(),
        mono_font: mono_font_family.clone(),
    };

    let cache_hit = layout_cell.borrow().key.as_ref() == Some(&key);
    let rebuilt = if cache_hit {
        None
    } else {
        let (text_snapshot, line_ranges, spell_errors) = {
            let editor = entity.read(cx);
            (
                Zeroizing::new(editor.buffer.text().to_string()),
                editor.buffer.line_ranges(),
                editor.spell_errors.clone(),
            )
        };

        let raw_lines: Vec<&str> = line_ranges
            .iter()
            .map(|r| &text_snapshot[r.clone()])
            .collect();
        let kinds = classify_document(&raw_lines);

        let mut lines = Vec::with_capacity(line_ranges.len());
        let mut code_blocks: Vec<CodeBlockRect> = Vec::new();
        let mut open_code_block: Option<(Pixels, Pixels, Option<WrappedLine>, Pixels)> = None;
        let mut y = px(TOP_PADDING);

        for (line_ix, (raw_range, kind)) in line_ranges.into_iter().zip(kinds).enumerate() {
            let raw = &text_snapshot[raw_range.clone()];
            let active = raw_mode || active_line == Some(line_ix);

            let projected = project_line_with_kind(kind, raw, active);
            let metrics = metrics_for(&projected.kind, active);
            y += metrics.margin_top;

            let text_x = content_left + metrics.gutter_left;
            let gutter_right = if projected.kind.is_code_block() {
                px(14.)
            } else {
                px(0.)
            };
            let wrap_width = (content_width - metrics.gutter_left - gutter_right).max(px(60.));

            let wrapped = if projected.display_text.is_empty() {
                None
            } else {
                let line_marked = marked.as_ref().and_then(|m| {
                    let s = m.start.max(raw_range.start);
                    let e = m.end.min(raw_range.end);
                    (s < e).then(|| {
                        projected.raw_range_to_display((s - raw_range.start)..(e - raw_range.start))
                    })
                });
                let line_misspelled: Vec<Range<usize>> = if readonly || spell_errors.is_empty() {
                    Vec::new()
                } else {
                    let mut out = Vec::new();
                    let start_ix = spell_errors.partition_point(|r| r.end <= raw_range.start);
                    for err in &spell_errors[start_ix..] {
                        if err.start >= raw_range.end {
                            break;
                        }
                        if suppressed_word == Some((err.start, err.end)) {
                            continue;
                        }
                        let rs = err.start.max(raw_range.start) - raw_range.start;
                        let re = err.end.min(raw_range.end) - raw_range.start;
                        if rs < re && raw.is_char_boundary(rs) && raw.is_char_boundary(re) {
                            let disp = projected.raw_range_to_display(rs..re);
                            if disp.start < disp.end {
                                out.push(disp);
                            }
                        }
                    }
                    out
                };
                let runs = build_text_runs(
                    &projected,
                    metrics,
                    line_marked,
                    &line_misspelled,
                    &base_font_family,
                    &mono_font_family,
                    &theme,
                );
                window
                    .text_system()
                    .shape_text(
                        projected.display_text.clone().into(),
                        metrics.font_size,
                        &runs,
                        Some(wrap_width),
                        None,
                    )
                    .ok()
                    .and_then(|mut v| v.pop())
            };

            let ordered_gutter = if !active && let LineKind::Ordered { label, .. } = &projected.kind
            {
                let run = TextRun {
                    len: label.len(),
                    font: Font {
                        family: base_font_family.clone(),
                        weight: FontWeight::MEDIUM,
                        ..Default::default()
                    },
                    color: theme.muted_foreground,
                    ..Default::default()
                };
                window
                    .text_system()
                    .shape_text(label.clone().into(), px(14.), &[run], None, None)
                    .ok()
                    .and_then(|mut v| v.pop())
            } else {
                None
            };

            let text_height = wrapped
                .as_ref()
                .map_or(metrics.line_height, |w| w.size(metrics.line_height).height);

            // Agrupar bloques de código cercados contiguos en una única tarjeta redondeada.
            match &projected.kind {
                LineKind::CodeFenceOpen { language } => {
                    if let Some((top, bottom, badge, badge_lh)) = open_code_block.take() {
                        code_blocks.push(CodeBlockRect {
                            content_top: top,
                            content_bottom: bottom,
                            language_badge: badge,
                            badge_line_height: badge_lh,
                        });
                    }
                    let badge = if !active && !language.is_empty() {
                        let run = TextRun {
                            len: language.len(),
                            font: Font {
                                family: mono_font_family.clone(),
                                weight: FontWeight::MEDIUM,
                                ..Default::default()
                            },
                            color: theme.muted_foreground.opacity(0.8),
                            ..Default::default()
                        };
                        window
                            .text_system()
                            .shape_text(language.clone().into(), px(11.5), &[run], None, None)
                            .ok()
                            .and_then(|mut v| v.pop())
                    } else {
                        None
                    };
                    open_code_block = Some((
                        y - px(4.),
                        y + text_height + px(4.),
                        badge,
                        metrics.line_height,
                    ));
                }
                LineKind::CodeLine => {
                    if let Some(block) = &mut open_code_block {
                        block.1 = y + text_height + px(4.);
                    }
                }
                LineKind::CodeFenceClose => {
                    if let Some((top, _, badge, badge_lh)) = open_code_block.take() {
                        code_blocks.push(CodeBlockRect {
                            content_top: top,
                            content_bottom: y + text_height + px(4.),
                            language_badge: badge,
                            badge_line_height: badge_lh,
                        });
                    }
                }
                _ => {
                    if let Some((top, bottom, badge, badge_lh)) = open_code_block.take() {
                        code_blocks.push(CodeBlockRect {
                            content_top: top,
                            content_bottom: bottom,
                            language_badge: badge,
                            badge_line_height: badge_lh,
                        });
                    }
                }
            }

            lines.push(LayoutLine {
                line_ix,
                raw_range,
                projected,
                metrics,
                content_y: y,
                text_height,
                text_x,
                wrapped,
                ordered_gutter,
                checkbox_bounds: None,
            });

            y += text_height + metrics.margin_bottom;
        }

        if let Some((top, bottom, badge, badge_lh)) = open_code_block.take() {
            code_blocks.push(CodeBlockRect {
                content_top: top,
                content_bottom: bottom + px(4.),
                language_badge: badge,
                badge_line_height: badge_lh,
            });
        }

        Some((lines, code_blocks, y + px(BOTTOM_PADDING)))
    };

    {
        let mut layout = layout_cell.borrow_mut();
        if let Some((lines, code_blocks, total_height)) = rebuilt {
            layout.key = Some(key);
            layout.content_left = content_left;
            layout.content_width = content_width;
            layout.total_height = total_height;
            layout.lines = lines;
            layout.code_blocks = code_blocks;
        }
        let max_scroll = (layout.total_height - bounds.size.height).max(px(0.));
        scroll_y = scroll_y.clamp(px(0.), max_scroll);
        layout.bounds = bounds;
        layout.scroll_y = scroll_y;

        if reveal_caret && let Some((caret_pt, caret_h)) = layout.caret_rect(head) {
            let margin = px(32.);
            let top_limit = bounds.origin.y + margin;
            let bottom_limit = bounds.origin.y + bounds.size.height - margin;
            if caret_pt.y < top_limit {
                scroll_y = (scroll_y - (top_limit - caret_pt.y)).clamp(px(0.), max_scroll);
            } else if caret_pt.y + caret_h > bottom_limit {
                scroll_y =
                    (scroll_y + (caret_pt.y + caret_h - bottom_limit)).clamp(px(0.), max_scroll);
            }
            layout.scroll_y = scroll_y;
        }

        // Calcular las cajas clicables de las casillas con el `scroll_y` definitivo.
        for line in &mut layout.lines {
            if !line.projected.active
                && let LineKind::Task { indent, .. } = line.projected.kind
            {
                let box_size = px(15.);
                let bx = content_left + px((indent / 2) as f32 * 18.) + px(2.);
                let by = bounds.origin.y + line.content_y - scroll_y
                    + (line.metrics.line_height - box_size) / 2.;
                line.checkbox_bounds = Some(Bounds::new(point(bx, by), size(box_size, box_size)));
            }
        }
    }

    entity.update(cx, |this, _| {
        this.scroll_y = scroll_y;
        this.reveal_caret = false;
    });

    entity.clone()
}

fn build_text_runs(
    projected: &ProjectedLine,
    metrics: LineMetrics,
    marked: Option<Range<usize>>,
    misspelled: &[Range<usize>],
    base_family: &SharedString,
    mono_family: &SharedString,
    theme: &gpui_kit::component::Theme,
) -> Vec<TextRun> {
    let total = projected.display_text.len();
    if total == 0 {
        return Vec::new();
    }

    // Puntos de corte: fronteras de spans, rango IME y palabras con error ortográfico.
    let mut cuts = vec![0usize, total];
    for span in &projected.spans {
        cuts.push(span.range.start.min(total));
        cuts.push(span.range.end.min(total));
    }
    if let Some(m) = &marked {
        cuts.push(m.start.min(total));
        cuts.push(m.end.min(total));
    }
    for m in misspelled {
        cuts.push(m.start.min(total));
        cuts.push(m.end.min(total));
    }
    cuts.sort_unstable();
    cuts.dedup();

    let is_quote = matches!(projected.kind, LineKind::Quote { .. });
    let is_checked_task = matches!(projected.kind, LineKind::Task { checked: true, .. });
    let code_bg = theme.muted;

    let mut runs = Vec::with_capacity(cuts.len());
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a >= b {
            continue;
        }
        let style = projected
            .spans
            .iter()
            .find(|s| s.range.start <= a && b <= s.range.end)
            .map_or(InlineStyle::default(), |s| s.style);
        let in_marked = marked.as_ref().is_some_and(|m| m.start <= a && b <= m.end);
        let in_misspelled = misspelled.iter().any(|m| m.start <= a && b <= m.end);

        let weight = if style.bold {
            FontWeight::BOLD
        } else {
            metrics.weight
        };
        let font_style = if style.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };
        let family = if style.code {
            mono_family.clone()
        } else {
            base_family.clone()
        };
        let color = if style.syntax {
            theme.muted_foreground.opacity(0.65)
        } else if style.link {
            theme.link
        } else if is_checked_task || is_quote {
            theme.muted_foreground
        } else {
            theme.foreground
        };
        let background_color = if style.code && !style.syntax && !projected.kind.is_code_block() {
            Some(code_bg)
        } else {
            None
        };
        let underline = if in_marked {
            Some(UnderlineStyle {
                thickness: px(1.5),
                color: Some(theme.foreground),
                wavy: false,
            })
        } else if in_misspelled {
            Some(UnderlineStyle {
                thickness: px(1.2),
                color: Some(theme.danger),
                wavy: true,
            })
        } else if style.link {
            Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(theme.link.opacity(0.7)),
                wavy: false,
            })
        } else {
            None
        };
        let strikethrough = style.strike.then(|| StrikethroughStyle {
            thickness: px(1.2),
            color: Some(theme.muted_foreground),
        });

        runs.push(TextRun {
            len: b - a,
            font: Font {
                family,
                weight,
                style: font_style,
                ..Default::default()
            },
            color,
            background_color,
            underline,
            strikethrough,
        });
    }
    runs
}

fn paint_editor(
    entity: &Entity<MarkdownEditor>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let theme = cx.theme().clone();
    let (
        focus_handle,
        sel,
        head,
        readonly,
        caret_visible,
        is_empty,
        scrollbar_active,
        dragging_flag,
        search_matches,
        active_match,
        layout_cell,
    ) = {
        let e = entity.read(cx);
        (
            e.focus_handle.clone(),
            e.buffer.selection(),
            e.buffer.head(),
            e.readonly,
            e.caret_visible,
            e.buffer.is_empty(),
            e.scrollbar_hovered || e.drag_mode.is_scrollbar(),
            e.dragging_flag.clone(),
            e.search_matches.clone(),
            e.active_match,
            e.layout.clone(),
        )
    };

    // Seguir el arrastre a nivel de ventana (en fase Capture) para no perder eventos cuando
    // el puntero sale del editor o pasa sobre otros controles (o fuera de la ventana).
    let flag_move = dragging_flag.clone();
    let weak_move = entity.downgrade();
    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && flag_move.get() {
            let _ = weak_move.update(cx, |this, cx| this.on_drag_move(ev, window, cx));
        }
    });
    let flag_up = dragging_flag;
    let weak_up = entity.downgrade();
    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture && ev.button == MouseButton::Left && flag_up.get() {
            let _ = weak_up.update(cx, |this, cx| this.stop_drag(cx));
        }
    });

    let focused = focus_handle.is_focused(window);
    if !readonly {
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, entity.clone()),
            cx,
        );
    }

    let layout = layout_cell.borrow();
    let scroll_y = layout.scroll_y;
    let vis_top = bounds.origin.y;
    let vis_bottom = bounds.origin.y + bounds.size.height;
    let selection_color = theme.primary.opacity(0.22);
    let match_color = theme.warning.opacity(0.32);
    let active_match_color = theme.warning.opacity(0.68);

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 0) Fondos de bloques de código cercados (` ``` `): una única tarjeta por bloque.
        for block in &layout.code_blocks {
            let block_top = bounds.origin.y + block.content_top - scroll_y;
            let block_bottom = bounds.origin.y + block.content_bottom - scroll_y;
            if block_bottom < vis_top || block_top > vis_bottom {
                continue;
            }
            let card = Bounds::new(
                point(layout.content_left, block_top),
                size(
                    layout.content_width,
                    (block_bottom - block_top).max(px(20.)),
                ),
            );
            window.paint_quad(PaintQuad {
                bounds: card,
                corner_radii: Corners::all(px(8.)),
                background: theme.muted.into(),
                border_widths: Edges::all(px(1.)),
                border_color: theme.border,
                border_style: BorderStyle::Solid,
            });
            if let Some(badge) = &block.language_badge {
                let bx = (layout.content_left + layout.content_width - px(12.) - badge.width())
                    .max(layout.content_left + px(14.));
                let _ = badge.paint(
                    point(bx, block_top + px(4.)),
                    block.badge_line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }

        for line in &layout.lines {
            let line_top = bounds.origin.y + line.content_y - scroll_y;
            let line_bottom = line_top + line.text_height;
            if line_bottom < vis_top || line_top > vis_bottom {
                continue;
            }

            // 1) Coincidencias de búsqueda `⌘F`.
            for (m_ix, m) in search_matches.iter().enumerate() {
                if m.end <= line.raw_range.start || m.start >= line.raw_range.end {
                    continue;
                }
                let rs = m.start.max(line.raw_range.start) - line.raw_range.start;
                let re = m.end.min(line.raw_range.end) - line.raw_range.start;
                let disp = line.projected.raw_range_to_display(rs..re);
                let color = if active_match == Some(m_ix) {
                    active_match_color
                } else {
                    match_color
                };
                paint_range_rects(line, line_top, disp, false, color, window);
            }

            // 2) Selección de texto.
            if !sel.is_empty() && sel.start <= line.raw_range.end && sel.end >= line.raw_range.start
            {
                let rs = sel.start.max(line.raw_range.start) - line.raw_range.start;
                let re = sel.end.min(line.raw_range.end) - line.raw_range.start;
                let disp = line.projected.raw_range_to_display(rs..re);
                let spans_newline = sel.end > line.raw_range.end;
                paint_range_rects(line, line_top, disp, spans_newline, selection_color, window);
            }

            // 3) Decoraciones de bloque (cita, separador, viñeta, número, casilla).
            match &line.projected.kind {
                LineKind::Divider if !line.projected.active => {
                    let rule_y = line_top + line.metrics.line_height / 2.;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(layout.content_left, rule_y),
                            size(layout.content_width, px(1.)),
                        ),
                        theme.border,
                    ));
                }
                LineKind::Quote { .. } => {
                    let bar = Bounds::new(
                        point(layout.content_left + px(2.), line_top + px(3.)),
                        size(px(3.), (line.text_height - px(6.)).max(px(14.))),
                    );
                    window.paint_quad(
                        fill(bar, theme.muted_foreground.opacity(0.45)).corner_radii(px(2.)),
                    );
                }
                LineKind::Bullet { indent, .. } if !line.projected.active => {
                    let dot_size = px(5.);
                    let dx = layout.content_left + px((*indent / 2) as f32 * 18.) + px(6.);
                    let dy = line_top + (line.metrics.line_height - dot_size) / 2.;
                    window.paint_quad(
                        fill(
                            Bounds::new(point(dx, dy), size(dot_size, dot_size)),
                            theme.muted_foreground,
                        )
                        .corner_radii(px(3.)),
                    );
                }
                LineKind::Ordered { indent, .. } if !line.projected.active => {
                    if let Some(num) = &line.ordered_gutter {
                        let gx = layout.content_left + px((*indent / 2) as f32 * 18.) + px(2.);
                        let _ = num.paint(
                            point(gx, line_top),
                            line.metrics.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                }
                LineKind::Task { checked, .. } if !line.projected.active => {
                    if let Some(cb) = line.checkbox_bounds {
                        paint_checkbox(cb, *checked, &theme, window, cx);
                    }
                }
                _ => {}
            }

            // 4) Fondo de código en línea + texto moldeado.
            if let Some(wrapped) = &line.wrapped {
                let origin = point(line.text_x, line_top);
                let _ = wrapped.paint_background(
                    origin,
                    line.metrics.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                let _ = wrapped.paint(
                    origin,
                    line.metrics.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            } else if line.line_ix == 0 && line.raw_range.is_empty() {
                // Placeholder del título en línea 0 vacía.
                paint_placeholder(
                    tr("Título", "Title"),
                    point(line.text_x, line_top),
                    line.metrics.font_size,
                    line.metrics.line_height,
                    FontWeight::BOLD,
                    &theme,
                    window,
                    cx,
                );
            } else if is_empty
                || (line.line_ix == 1 && line.raw_range.is_empty() && layout.lines.len() == 2)
            {
                paint_placeholder(
                    tr("Escribe aquí…", "Write here…"),
                    point(line.text_x, line_top),
                    px(15.),
                    px(24.),
                    FontWeight::NORMAL,
                    &theme,
                    window,
                    cx,
                );
            }
        }

        // Si el documento solo tiene el título (sin salto de línea aún), mostrar pista suave
        // debajo para invitar a empezar el cuerpo.
        if !is_empty
            && layout.lines.len() <= 1
            && let Some(first) = layout.lines.first()
        {
            let hint_y = bounds.origin.y + first.content_y - scroll_y
                + first.text_height
                + first.metrics.margin_bottom
                + px(2.);
            if hint_y < vis_bottom {
                paint_placeholder(
                    tr(
                        "Pulsa Intro para empezar a escribir…",
                        "Press Enter to start writing…",
                    ),
                    point(layout.content_left, hint_y),
                    px(15.),
                    px(24.),
                    FontWeight::NORMAL,
                    &theme,
                    window,
                    cx,
                );
            }
        }

        // 5) Cursor parpadeante.
        if focused
            && !readonly
            && caret_visible
            && let Some((caret_pt, caret_h)) = layout.caret_rect(head)
            && caret_pt.y + caret_h >= vis_top
            && caret_pt.y <= vis_bottom
        {
            let inset = px(2.);
            let caret = Bounds::new(
                point(caret_pt.x, caret_pt.y + inset),
                size(px(2.), (caret_h - inset * 2.).max(px(12.))),
            );
            window.paint_quad(fill(caret, theme.foreground).corner_radii(px(1.)));
        }

        // 6) Barra de desplazamiento discreta y arrastrable si el contenido supera la ventana.
        if let Some(geom) = layout.scrollbar_geometry(scrollbar_active) {
            let alpha = if scrollbar_active { 0.55 } else { 0.32 };
            let radius = if scrollbar_active { px(4.) } else { px(3.) };
            window.paint_quad(
                fill(geom.thumb, theme.muted_foreground.opacity(alpha)).corner_radii(radius),
            );
        }
    });
}

fn paint_checkbox(
    cb: Bounds<Pixels>,
    checked: bool,
    theme: &gpui_kit::component::Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let radius = px(4.);
    if checked {
        window.paint_quad(fill(cb, theme.primary).corner_radii(radius));
        let run = TextRun {
            len: "✓".len(),
            font: Font {
                family: theme.font_family.clone(),
                weight: FontWeight::BOLD,
                ..Default::default()
            },
            color: theme.primary_foreground,
            ..Default::default()
        };
        if let Ok(mut shaped) =
            window
                .text_system()
                .shape_text("✓".into(), px(11.), &[run], None, None)
            && let Some(glyph) = shaped.pop()
        {
            let gx = cb.origin.x + (cb.size.width - glyph.width()) / 2.;
            let gy = cb.origin.y;
            let _ = glyph.paint(
                point(gx, gy),
                cb.size.height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    } else {
        window.paint_quad(PaintQuad {
            bounds: cb,
            corner_radii: Corners::all(radius),
            background: transparent_black().into(),
            border_widths: Edges::all(px(1.5)),
            border_color: theme.muted_foreground.opacity(0.75),
            border_style: BorderStyle::Solid,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_placeholder(
    text: &str,
    origin: Point<Pixels>,
    font_size: Pixels,
    line_height: Pixels,
    weight: FontWeight,
    theme: &gpui_kit::component::Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let run = TextRun {
        len: text.len(),
        font: Font {
            family: theme.font_family.clone(),
            weight,
            ..Default::default()
        },
        color: theme.muted_foreground.opacity(0.55),
        ..Default::default()
    };
    if let Ok(mut shaped) =
        window
            .text_system()
            .shape_text(text.to_string().into(), font_size, &[run], None, None)
        && let Some(line) = shaped.pop()
    {
        let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
    }
}

/// Pinta los rectángulos de selección o coincidencia de búsqueda a lo largo de todas las
/// sub-líneas envueltas (`wrap_boundaries`) de un párrafo.
fn paint_range_rects(
    line: &LayoutLine,
    line_top: Pixels,
    disp_range: Range<usize>,
    spans_newline: bool,
    color: Hsla,
    window: &mut Window,
) {
    let lh = line.metrics.line_height;
    let Some(w) = &line.wrapped else {
        if spans_newline {
            let rect = Bounds::new(point(line.text_x, line_top), size(px(8.), lh));
            window.paint_quad(fill(rect, color).corner_radii(px(2.)));
        }
        return;
    };

    // Calcular los rangos de bytes de cada sub-línea visual envuelta.
    let mut row_starts = Vec::with_capacity(w.wrap_boundaries().len() + 1);
    row_starts.push(0usize);
    for b in w.wrap_boundaries() {
        let glyph = &w.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix];
        row_starts.push(glyph.index);
    }
    let total_len = w.len();

    for (row_ix, &row_start) in row_starts.iter().enumerate() {
        let row_end = row_starts.get(row_ix + 1).copied().unwrap_or(total_len);
        let is_last_row = row_ix + 1 == row_starts.len();

        let hit_start = disp_range.start.max(row_start);
        let hit_end = disp_range.end.min(row_end);
        if hit_start > hit_end || (hit_start == hit_end && !(is_last_row && spans_newline)) {
            continue;
        }

        let row_start_x = w.unwrapped_layout.x_for_index(row_start);
        let x1 = (w.unwrapped_layout.x_for_index(hit_start) - row_start_x).max(px(0.));
        let mut x2 = if hit_end == row_end && !is_last_row {
            (w.unwrapped_layout.x_for_index(row_end) - row_start_x).max(x1)
        } else {
            (w.unwrapped_layout.x_for_index(hit_end) - row_start_x).max(x1)
        };
        if is_last_row && spans_newline {
            x2 += px(7.);
        }
        let width = (x2 - x1).max(px(2.));
        let row_y = line_top + lh * row_ix as f32;
        let rect = Bounds::new(point(line.text_x + x1, row_y), size(width, lh));
        window.paint_quad(fill(rect, color).corner_radii(px(3.)));
    }
}

fn px_f32(p: Pixels) -> f32 {
    p / px(1.)
}

fn hsla_bits(c: Hsla) -> [u32; 4] {
    [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()]
}

fn scroll_y_for_thumb_top(thumb_top_y: Pixels, geom: ScrollbarGeometry) -> Pixels {
    if geom.track_span <= px(0.) {
        return px(0.);
    }
    let frac = ((thumb_top_y - geom.track_top) / geom.track_span).clamp(0.0, 1.0);
    geom.max_scroll * frac
}

/// Desplazamiento vertical (en píxeles por fotograma de ~16 ms) al arrastrar cerca o más
/// allá de los bordes superior o inferior del editor. Negativo sube, positivo baja.
fn edge_autoscroll_delta(pointer_y: f32, top: f32, bottom: f32) -> f32 {
    let height = (bottom - top).max(0.0);
    if height < 16.0 {
        return 0.0;
    }
    let zone = 28.0_f32.min(height * 0.25);
    if pointer_y < top {
        let overshoot = (top - pointer_y).min(240.0);
        -(10.0 + overshoot * 0.18).min(48.0)
    } else if pointer_y < top + zone {
        let t = (top + zone - pointer_y) / zone;
        -(2.0 + t * 8.0)
    } else if pointer_y > bottom {
        let overshoot = (pointer_y - bottom).min(240.0);
        (10.0 + overshoot * 0.18).min(48.0)
    } else if pointer_y > bottom - zone {
        let t = (pointer_y - (bottom - zone)) / zone;
        2.0 + t * 8.0
    } else {
        0.0
    }
}

fn utf16_to_utf8_in_str(s: &str, utf16_offset: usize) -> usize {
    let mut units = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if units >= utf16_offset {
            return byte_idx;
        }
        units += ch.len_utf16();
    }
    s.len()
}

#[cfg(test)]
mod tests {
    use super::edge_autoscroll_delta;

    #[test]
    fn edge_autoscroll_is_zero_in_middle_and_accelerates_outside() {
        assert_eq!(edge_autoscroll_delta(250.0, 100.0, 500.0), 0.0);
        let near_bottom = edge_autoscroll_delta(486.0, 100.0, 500.0);
        let past_bottom = edge_autoscroll_delta(560.0, 100.0, 500.0);
        let far_bottom = edge_autoscroll_delta(900.0, 100.0, 500.0);
        assert!(near_bottom > 0.0 && near_bottom < past_bottom);
        assert!(past_bottom < far_bottom && far_bottom <= 48.0);

        // Simetría hacia arriba.
        assert_eq!(edge_autoscroll_delta(114.0, 100.0, 500.0), -near_bottom);
        assert_eq!(edge_autoscroll_delta(40.0, 100.0, 500.0), -past_bottom);
    }
}

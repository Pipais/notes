//! Corrector ortográfico en el editor Markdown: estado, comprobación asíncrona y menú de
//! sugerencias (con memoria borrable en `Zeroizing`).

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use notes_core::Zeroizing;

use crate::i18n::tr;
use crate::spellcheck::{self, IgnoredWords, SpellLang};

use super::view::MarkdownEditor;

pub(super) const SPELLCHECK_DEBOUNCE_MS: u64 = 200;
const MAX_SPELL_SUGGESTIONS: usize = 6;

/// Menú flotante de sugerencias ortográficas (se borra con `Zeroizing` al cerrarse).
pub(super) struct SpellMenu {
    pub(super) range: Range<usize>,
    pub(super) word: Zeroizing<String>,
    pub(super) suggestions: Vec<Zeroizing<String>>,
}

/// Estado del corrector ortográfico en proceso dentro de un `MarkdownEditor`.
pub(super) struct SpellState {
    pub(super) lang: SpellLang,
    pub(super) ignored_words: Arc<IgnoredWords>,
    pub(super) errors: Vec<Range<usize>>,
    pub(super) rev: u64,
    pub(super) epoch: usize,
    pub(super) _task: Option<Task<()>>,
    pub(super) last_doc_len: usize,
    pub(super) last_line_count: usize,
    /// Oculta el subrayado de la palabra que se está escribiendo hasta salir de ella.
    pub(super) suppress_word_at_caret: bool,
    pub(super) pending_click: Option<Range<usize>>,
    pub(super) menu_epoch: usize,
    pub(super) _menu_task: Option<Task<()>>,
    pub(super) menu: Option<SpellMenu>,
    pub(super) last_closed: Option<(Range<usize>, Instant)>,
}

impl SpellState {
    pub(super) fn new(
        lang: SpellLang,
        ignored_words: Arc<IgnoredWords>,
        doc_len: usize,
        line_count: usize,
    ) -> Self {
        Self {
            lang,
            ignored_words,
            errors: Vec::new(),
            rev: 0,
            epoch: 0,
            _task: None,
            last_doc_len: doc_len,
            last_line_count: line_count,
            suppress_word_at_caret: false,
            pending_click: None,
            menu_epoch: 0,
            _menu_task: None,
            menu: None,
            last_closed: None,
        }
    }

    pub(super) fn clear(&mut self) {
        self.menu = None;
        self.errors.clear();
    }
}

impl MarkdownEditor {
    pub fn set_spell_lang(&mut self, lang: SpellLang, cx: &mut Context<Self>) {
        if self.spell.lang == lang {
            return;
        }
        self.spell.lang = lang;
        self.close_spell_menu(false, cx);
        if !lang.is_enabled() {
            self.spell.epoch = self.spell.epoch.wrapping_add(1);
            self.spell._task = None;
            self.clear_spell_errors();
            cx.notify();
        } else {
            self.schedule_spellcheck(Duration::ZERO, cx);
        }
    }

    pub(super) fn clear_spell_errors(&mut self) {
        if !self.spell.errors.is_empty() {
            self.spell.errors.clear();
            self.spell.rev = self.spell.rev.wrapping_add(1);
        }
    }

    pub(super) fn suppressed_spell_word(&self, focused: bool) -> Option<(usize, usize)> {
        if !self.spell.suppress_word_at_caret
            || self.readonly
            || !focused
            || !self.buffer.selection().is_empty()
        {
            return None;
        }
        let head = self.buffer.head();
        self.spell
            .errors
            .iter()
            .find(|r| r.start < head && head <= r.end)
            .map(|r| (r.start, r.end))
    }

    pub(super) fn adjust_spell_errors_on_edit(&mut self) {
        let cur_len = self.buffer.len();
        let delta = cur_len as isize - self.spell.last_doc_len as isize;
        self.spell.last_doc_len = cur_len;
        let cur_lines = self.buffer.line_ranges().len();
        let same_line_count = cur_lines == self.spell.last_line_count;
        self.spell.last_line_count = cur_lines;
        if self.spell.errors.is_empty() {
            return;
        }
        if !same_line_count {
            self.clear_spell_errors();
            return;
        }
        let line_range = self.buffer.line_range_at(self.buffer.head());
        let line_start = line_range.start;
        let old_line_end = (line_range.end as isize - delta).max(line_start as isize) as usize;
        let mut shifted = Vec::with_capacity(self.spell.errors.len());
        for r in self.spell.errors.drain(..) {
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
        self.spell.errors = shifted;
        self.spell.rev = self.spell.rev.wrapping_add(1);
    }

    pub(super) fn schedule_spellcheck(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.spell.epoch = self.spell.epoch.wrapping_add(1);
        if self.readonly || !self.spell.lang.is_enabled() {
            self.spell._task = None;
            return;
        }
        let epoch = self.spell.epoch;
        let rev = self.content_rev;
        let lang = self.spell.lang;
        let ignored = self.spell.ignored_words.clone();
        self.spell._task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let snapshot = this
                .update(cx, |this, _| {
                    (this.spell.epoch == epoch && this.content_rev == rev)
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
                if this.spell.epoch != epoch || this.content_rev != rev {
                    return;
                }
                if this.spell.errors != errors {
                    this.spell.errors = errors;
                    this.spell.rev = this.spell.rev.wrapping_add(1);
                }
                this.spell._task = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn request_spell_menu(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if self.readonly || !self.spell.lang.is_enabled() {
            return;
        }
        let Some(slice) = self.buffer.text().get(range.clone()) else {
            return;
        };
        let word = Zeroizing::new(slice.to_string());
        let lang = self.spell.lang;
        let rev = self.content_rev;
        self.spell.menu_epoch = self.spell.menu_epoch.wrapping_add(1);
        let epoch = self.spell.menu_epoch;
        let word_for_bg = word.clone();
        self.spell._menu_task = Some(cx.spawn(async move |this, cx| {
            let suggestions = cx
                .background_executor()
                .spawn(
                    async move { spellcheck::suggest(lang, &word_for_bg, MAX_SPELL_SUGGESTIONS) },
                )
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.spell.menu_epoch != epoch || this.content_rev != rev || this.readonly {
                    return;
                }
                this.spell.menu = Some(SpellMenu {
                    range,
                    word,
                    suggestions,
                });
                this.spell._menu_task = None;
                cx.notify();
            });
        }));
    }

    pub(super) fn close_spell_menu(&mut self, notify: bool, cx: &mut Context<Self>) {
        self.spell.menu_epoch = self.spell.menu_epoch.wrapping_add(1);
        self.spell._menu_task = None;
        if let Some(menu) = self.spell.menu.take() {
            self.spell.last_closed = Some((menu.range, Instant::now()));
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
            self.spell.suppress_word_at_caret = false;
            self.schedule_spellcheck(Duration::ZERO, cx);
        }
    }

    fn ignore_spell_word(&mut self, word: &str, cx: &mut Context<Self>) {
        self.close_spell_menu(false, cx);
        self.spell.ignored_words.ignore(word);
        let key = Zeroizing::new(spellcheck::normalize_key(word));
        let text = self.buffer.text();
        let before = self.spell.errors.len();
        self.spell.errors.retain(|r| {
            text.get(r.clone())
                .is_none_or(|s| spellcheck::normalize_key(s) != key.as_str())
        });
        if self.spell.errors.len() != before {
            self.spell.rev = self.spell.rev.wrapping_add(1);
        }
        cx.notify();
    }

    /// Menú flotante de sugerencias ortográficas; no roba el foco al editor para poder
    /// seguir escribiendo o borrar directamente si no se quiere ninguna sugerencia.
    pub(super) fn render_spell_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.spell.menu.as_ref()?;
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

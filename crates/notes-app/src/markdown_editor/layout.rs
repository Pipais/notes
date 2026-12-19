//! Geometría, caché de layout moldeado y utilidades puras del editor Markdown.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use notes_core::Zeroizing;

use super::markdown::{
    InlineStyle, LineKind, ProjectedLine, classify_document, project_line_with_kind,
};
use super::view::MarkdownEditor;

/// Ancho máximo de lectura de la columna centrada (estilo Bear / Obsidian).
pub(super) const MAX_CONTENT_WIDTH: f32 = 740.0;
pub(super) const HORIZONTAL_PADDING: f32 = 32.0;
pub(super) const TOP_PADDING: f32 = 12.0;
pub(super) const BOTTOM_PADDING: f32 = 120.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct LineMetrics {
    pub(super) font_size: Pixels,
    pub(super) line_height: Pixels,
    pub(super) weight: FontWeight,
    pub(super) margin_top: Pixels,
    pub(super) margin_bottom: Pixels,
    pub(super) gutter_left: Pixels,
}

pub(super) struct LayoutLine {
    pub(super) line_ix: usize,
    pub(super) raw_range: Range<usize>,
    pub(super) projected: ProjectedLine,
    pub(super) metrics: LineMetrics,
    /// Coordenada Y relativa al inicio del contenido (antes del scroll).
    pub(super) content_y: Pixels,
    /// Altura total ocupada por el bloque de texto (sin márgenes).
    pub(super) text_height: Pixels,
    /// Coordenada X absoluta donde empieza el texto de la línea.
    pub(super) text_x: Pixels,
    pub(super) wrapped: Option<WrappedLine>,
    /// Etiqueta numerada en el margen (`1.`, `2.`) cuando la línea está inactiva.
    pub(super) ordered_gutter: Option<WrappedLine>,
    /// Caja clicable de la casilla `- [ ]` / `- [x]` en coordenadas de ventana.
    pub(super) checkbox_bounds: Option<Bounds<Pixels>>,
}

pub(super) struct CodeBlockRect {
    /// Coordenada Y superior relativa al inicio del contenido (antes del scroll).
    pub(super) content_top: Pixels,
    /// Coordenada Y inferior relativa al inicio del contenido (antes del scroll).
    pub(super) content_bottom: Pixels,
    /// Etiqueta de idioma opcional (arriba a la derecha) cuando la apertura está inactiva.
    pub(super) language_badge: Option<WrappedLine>,
    pub(super) badge_line_height: Pixels,
}

/// Clave de caché del layout moldeado (sin texto en claro) para evitar remoldear todo el
/// documento en cada píxel de arrastre, desplazamiento o parpadeo del cursor.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct LayoutKey {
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
pub(super) struct ScrollbarGeometry {
    pub(super) thumb: Bounds<Pixels>,
    pub(super) hit_track: Bounds<Pixels>,
    pub(super) track_top: Pixels,
    pub(super) track_span: Pixels,
    pub(super) max_scroll: Pixels,
}

#[derive(Default)]
pub(super) struct EditorLayout {
    pub(super) key: Option<LayoutKey>,
    pub(super) bounds: Bounds<Pixels>,
    pub(super) content_left: Pixels,
    pub(super) content_width: Pixels,
    pub(super) total_height: Pixels,
    pub(super) scroll_y: Pixels,
    pub(super) lines: Vec<LayoutLine>,
    pub(super) code_blocks: Vec<CodeBlockRect>,
}

impl EditorLayout {
    pub(super) fn clear(&mut self) {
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
    pub(super) fn caret_rect(&self, doc_offset: usize) -> Option<(Point<Pixels>, Pixels)> {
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
    pub(super) fn doc_offset_for_point(&self, pos: Point<Pixels>) -> usize {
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

    pub(super) fn checkbox_line_at(&self, pos: Point<Pixels>) -> Option<usize> {
        self.lines
            .iter()
            .find(|l| l.checkbox_bounds.is_some_and(|b| b.contains(&pos)))
            .map(|l| l.line_ix)
    }

    /// URL del enlace seguro situado exactamente bajo `pos`, si hay alguno.
    pub(super) fn link_at(&self, pos: Point<Pixels>) -> Option<&str> {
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
    pub(super) fn spell_error_at(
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
    pub(super) fn range_anchor_bounds(&self, range: &Range<usize>) -> Option<Bounds<Pixels>> {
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

    pub(super) fn scrollbar_geometry(&self, active: bool) -> Option<ScrollbarGeometry> {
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

pub(super) fn metrics_for(kind: &LineKind, active: bool) -> LineMetrics {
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

pub(super) fn prepaint_editor(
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
            editor.spell.rev,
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
                editor.spell.errors.clone(),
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

pub(super) fn px_f32(p: Pixels) -> f32 {
    p / px(1.)
}

pub(super) fn hsla_bits(c: Hsla) -> [u32; 4] {
    [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()]
}

pub(super) fn scroll_y_for_thumb_top(thumb_top_y: Pixels, geom: ScrollbarGeometry) -> Pixels {
    if geom.track_span <= px(0.) {
        return px(0.);
    }
    let frac = ((thumb_top_y - geom.track_top) / geom.track_span).clamp(0.0, 1.0);
    geom.max_scroll * frac
}

/// Desplazamiento vertical (en píxeles por fotograma de ~16 ms) al arrastrar cerca o más
/// allá de los bordes superior o inferior del editor. Negativo sube, positivo baja.
pub(super) fn edge_autoscroll_delta(pointer_y: f32, top: f32, bottom: f32) -> f32 {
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

pub(super) fn utf16_to_utf8_in_str(s: &str, utf16_offset: usize) -> usize {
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
    use gpui_kit::{Bounds, point, px, size};

    use super::super::markdown::LineKind;
    use super::{
        ScrollbarGeometry, edge_autoscroll_delta, metrics_for, scroll_y_for_thumb_top,
        utf16_to_utf8_in_str,
    };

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

    #[test]
    fn scroll_y_for_thumb_top_clamps_to_bounds() {
        let dummy = Bounds::new(point(px(0.), px(0.)), size(px(10.), px(10.)));
        let geom = ScrollbarGeometry {
            thumb: dummy,
            hit_track: dummy,
            track_top: px(10.),
            track_span: px(200.),
            max_scroll: px(800.),
        };
        assert_eq!(scroll_y_for_thumb_top(px(0.), geom), px(0.));
        assert_eq!(scroll_y_for_thumb_top(px(110.), geom), px(400.));
        assert_eq!(scroll_y_for_thumb_top(px(500.), geom), px(800.));

        let zero_span = ScrollbarGeometry {
            track_span: px(0.),
            ..geom
        };
        assert_eq!(scroll_y_for_thumb_top(px(50.), zero_span), px(0.));
    }

    #[test]
    fn utf16_to_utf8_handles_accents_and_surrogate_pairs() {
        let s = "á😀b";
        // 'á' = 1 UTF-16 unit (2 UTF-8 bytes), '😀' = 2 UTF-16 units (4 UTF-8 bytes), 'b' = 1.
        assert_eq!(utf16_to_utf8_in_str(s, 0), 0);
        assert_eq!(utf16_to_utf8_in_str(s, 1), "á".len());
        assert_eq!(utf16_to_utf8_in_str(s, 3), "á😀".len());
        assert_eq!(utf16_to_utf8_in_str(s, 4), s.len());
        assert_eq!(utf16_to_utf8_in_str(s, 99), s.len());
    }

    #[test]
    fn metrics_for_collapses_gutter_on_active_lists_and_expands_fences() {
        let task_inactive = metrics_for(
            &LineKind::Task {
                indent: 2,
                checked: false,
                marker_len: 8,
            },
            false,
        );
        let task_active = metrics_for(
            &LineKind::Task {
                indent: 2,
                checked: false,
                marker_len: 8,
            },
            true,
        );
        assert!(task_inactive.gutter_left > px(0.));
        assert_eq!(task_active.gutter_left, px(0.));

        let fence_inactive = metrics_for(
            &LineKind::CodeFenceOpen {
                language: String::new(),
            },
            false,
        );
        let fence_active = metrics_for(
            &LineKind::CodeFenceOpen {
                language: String::new(),
            },
            true,
        );
        assert!(fence_active.line_height > fence_inactive.line_height);
    }
}

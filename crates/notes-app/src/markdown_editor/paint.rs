//! Pintado en canvas del editor Markdown: bloques de código, selecciones, búsqueda,
//! decoraciones de lista/cita/casillas, texto moldeado, cursor y barra de desplazamiento.

use std::ops::Range;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use crate::i18n::tr;

use super::layout::LayoutLine;
use super::markdown::LineKind;
use super::view::MarkdownEditor;

pub(super) fn paint_editor(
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
            e.blink.visible,
            e.buffer.is_empty(),
            e.scrollbar_hovered || e.drag.mode.is_scrollbar(),
            e.drag.flag.clone(),
            e.search.matches.clone(),
            e.search.active,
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

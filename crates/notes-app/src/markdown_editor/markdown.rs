//! Parser Markdown por línea y proyección Live Preview (estilo Obsidian / Typora).
//!
//! Cada línea lógica del documento se clasifica (`Title`, `Heading`, `Task`, `Bullet`,
//! `Ordered`, `Quote`, `Divider`, `CodeFenceOpen`, `CodeLine`, `CodeFenceClose` o
//! `Paragraph`) y se proyecta a:
//! - Si la línea está **activa** (tiene el cursor o la selección encima, o está activado el
//!   modo «Ver Markdown sin formato»): el texto mostrado coincide 1:1 con el texto crudo,
//!   atenuando los marcadores (`##`, `**`, `*`, `` ` ``, ```` ``` ````…) pero conservando
//!   los tamaños y estilos reales.
//! - Si la línea está **inactiva**: los marcadores se ocultan y el motor guarda tablas
//!   bidireccionales `raw_to_display` / `display_to_raw` para traducir cualquier clic,
//!   selección o coincidencia de búsqueda al byte exacto del documento original.

use std::ops::Range;

/// Tipo de bloque de una línea lógica.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// Línea 0 del documento: siempre el título de la nota.
    Title,
    /// `# `, `## `, `### ` (niveles 1..=3).
    Heading {
        level: u8,
        marker_len: usize,
    },
    /// `- [ ] `, `- [x] `, `* [ ] `, `* [X] `.
    Task {
        indent: usize,
        marker_len: usize,
        checked: bool,
    },
    /// `- ` o `* `.
    Bullet {
        indent: usize,
        marker_len: usize,
    },
    /// `1. `, `2. `, …
    Ordered {
        indent: usize,
        marker_len: usize,
        label: String,
    },
    /// `> `.
    Quote {
        marker_len: usize,
    },
    /// `---`, `***`, `___`.
    Divider,
    /// Apertura de un bloque de código cercado (` ``` ` o ` ```rust `).
    CodeFenceOpen {
        language: String,
    },
    /// Línea de código literal dentro de un bloque cercado.
    CodeLine,
    /// Cierre de un bloque de código cercado (` ``` `).
    CodeFenceClose,
    Paragraph,
}

impl LineKind {
    pub fn is_code_block(&self) -> bool {
        matches!(
            self,
            Self::CodeFenceOpen { .. } | Self::CodeLine | Self::CodeFenceClose
        )
    }
}

/// Estilo de un tramo de texto dentro de la línea.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// Marcador sintáctico visible en la línea activa (`#`, `**`, `*`, `` ` ``, etc.).
    pub syntax: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplaySpan {
    pub range: Range<usize>,
    pub style: InlineStyle,
}

/// Enlace seguro clicable proyectado sobre `display_text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSpan {
    pub display_range: Range<usize>,
    pub url: String,
}

#[derive(Clone, Debug)]
struct RawSegment {
    range: Range<usize>,
    style: InlineStyle,
    hide_when_inactive: bool,
    link_url: Option<String>,
}

/// Resultado de proyectar una línea cruda a texto visual + mapas de offsets.
#[derive(Clone, Debug)]
pub struct ProjectedLine {
    pub kind: LineKind,
    pub active: bool,
    pub display_text: String,
    pub spans: Vec<DisplaySpan>,
    /// Enlaces clicables (solo esquemas seguros `https://`, `http://`, `mailto:`).
    pub links: Vec<LinkSpan>,
    /// Para cada byte `0..=raw.len()`, offset equivalente en `display_text`.
    raw_to_display: Vec<usize>,
    /// Para cada byte `0..=display_text.len()`, offset equivalente en `raw`.
    display_to_raw: Vec<usize>,
}

impl ProjectedLine {
    pub fn raw_to_display(&self, raw_offset: usize) -> usize {
        self.raw_to_display
            .get(raw_offset)
            .copied()
            .unwrap_or(self.display_text.len())
    }

    pub fn display_to_raw(&self, display_offset: usize) -> usize {
        self.display_to_raw
            .get(display_offset)
            .copied()
            .unwrap_or_else(|| self.raw_to_display.len().saturating_sub(1))
    }

    pub fn raw_range_to_display(&self, raw_range: Range<usize>) -> Range<usize> {
        let a = self.raw_to_display(raw_range.start);
        let b = self.raw_to_display(raw_range.end);
        a.min(b)..a.max(b)
    }

    /// URL del enlace seguro que contiene el desplazamiento `display_offset`, si hay alguno.
    pub fn link_at_display(&self, display_offset: usize) -> Option<&str> {
        self.links
            .iter()
            .find(|l| {
                l.display_range.start <= display_offset && display_offset < l.display_range.end
            })
            .map(|l| l.url.as_str())
    }
}

/// Solo se permiten esquemas web y correo (`https://`, `http://`, `mailto:`), sin
/// espacios ni caracteres de control. Rechaza `file://`, `javascript:`, `shortcuts://`, etc.
pub fn is_safe_link_url(url: &str) -> bool {
    if url.is_empty() || url.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
    {
        !rest.is_empty() && !rest.starts_with('/')
    } else if let Some(rest) = lower.strip_prefix("mailto:") {
        !rest.is_empty() && rest.contains('@')
    } else {
        false
    }
}

/// Clasifica todas las líneas del documento teniendo en cuenta bloques de código cercados.
pub fn classify_document(lines: &[&str]) -> Vec<LineKind> {
    let mut out = Vec::with_capacity(lines.len());
    let mut in_code_block = false;
    for (line_ix, raw) in lines.iter().enumerate() {
        if line_ix == 0 {
            out.push(LineKind::Title);
            continue;
        }
        if in_code_block {
            if is_closing_code_fence(raw) {
                in_code_block = false;
                out.push(LineKind::CodeFenceClose);
            } else {
                out.push(LineKind::CodeLine);
            }
            continue;
        }
        if let Some(language) = parse_opening_code_fence(raw) {
            in_code_block = true;
            out.push(LineKind::CodeFenceOpen { language });
            continue;
        }
        out.push(classify_line(line_ix, raw));
    }
    out
}

/// Extrae el lenguaje opcional si `raw` abre un bloque de código (` ``` ` o ` ```rust `).
pub fn parse_opening_code_fence(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
    if ticks < 3 {
        return None;
    }
    let rest = trimmed[ticks..].trim();
    // Un bloque cercado no puede llevar más comillas invertidas en la etiqueta de idioma.
    if rest.contains('`') {
        return None;
    }
    let lang = rest.split_whitespace().next().unwrap_or("").to_string();
    Some(lang)
}

/// Comprueba si `raw` cierra un bloque de código cercado (` ``` ` sin texto adicional).
pub fn is_closing_code_fence(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() >= 3 && trimmed.bytes().all(|b| b == b'`')
}

/// Clasifica el tipo de bloque de una línea fuera de un bloque de código cercado.
pub fn classify_line(line_ix: usize, raw: &str) -> LineKind {
    if line_ix == 0 {
        return LineKind::Title;
    }

    // Separador horizontal: al menos 3 `-`, `*` o `_` (con espacios opcionales).
    if is_divider(raw) {
        return LineKind::Divider;
    }

    // Encabezados `# `, `## `, `### `.
    let hashes = raw.bytes().take_while(|&b| b == b'#').count();
    if (1..=3).contains(&hashes) && raw.as_bytes().get(hashes) == Some(&b' ') {
        return LineKind::Heading {
            level: hashes as u8,
            marker_len: hashes + 1,
        };
    }

    // Cita `> `.
    if raw.starts_with("> ") {
        return LineKind::Quote { marker_len: 2 };
    }

    let indent = raw.bytes().take_while(|&b| b == b' ').count();
    let rest = &raw[indent..];

    // Tarea `- [ ] `, `- [x] `, `* [ ] `, `* [X] `.
    if (rest.starts_with("- ") || rest.starts_with("* ")) && rest.len() >= 6 {
        let box_part = &rest[2..6];
        if box_part == "[ ] " {
            return LineKind::Task {
                indent,
                marker_len: indent + 6,
                checked: false,
            };
        }
        if box_part == "[x] " || box_part == "[X] " {
            return LineKind::Task {
                indent,
                marker_len: indent + 6,
                checked: true,
            };
        }
    }

    // Lista con viñetas `- ` o `* `.
    if rest.starts_with("- ") || rest.starts_with("* ") {
        return LineKind::Bullet {
            indent,
            marker_len: indent + 2,
        };
    }

    // Lista numerada `1. `.
    let digits = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 6 && rest[digits..].starts_with(". ") {
        return LineKind::Ordered {
            indent,
            marker_len: indent + digits + 2,
            label: format!("{}.", &rest[..digits]),
        };
    }

    LineKind::Paragraph
}

/// Proyecta una línea cruda a texto visual usando una clasificación ya calculada.
pub fn project_line_with_kind(kind: LineKind, raw: &str, active: bool) -> ProjectedLine {
    let mut segments = Vec::new();

    match &kind {
        LineKind::Title => {
            if !raw.is_empty() {
                segments.push(RawSegment {
                    range: 0..raw.len(),
                    style: InlineStyle::default(),
                    hide_when_inactive: false,
                    link_url: None,
                });
            }
        }
        LineKind::Divider => {
            if !raw.is_empty() {
                segments.push(RawSegment {
                    range: 0..raw.len(),
                    style: InlineStyle {
                        syntax: true,
                        ..Default::default()
                    },
                    hide_when_inactive: true,
                    link_url: None,
                });
            }
        }
        LineKind::CodeFenceOpen { .. } | LineKind::CodeFenceClose => {
            if !raw.is_empty() {
                segments.push(RawSegment {
                    range: 0..raw.len(),
                    style: InlineStyle {
                        syntax: true,
                        code: true,
                        ..Default::default()
                    },
                    hide_when_inactive: true,
                    link_url: None,
                });
            }
        }
        LineKind::CodeLine => {
            if !raw.is_empty() {
                segments.push(RawSegment {
                    range: 0..raw.len(),
                    style: InlineStyle {
                        code: true,
                        ..Default::default()
                    },
                    hide_when_inactive: false,
                    link_url: None,
                });
            }
        }
        LineKind::Heading { marker_len, .. }
        | LineKind::Task { marker_len, .. }
        | LineKind::Bullet { marker_len, .. }
        | LineKind::Ordered { marker_len, .. }
        | LineKind::Quote { marker_len } => {
            let prefix = *marker_len;
            if prefix > 0 {
                segments.push(RawSegment {
                    range: 0..prefix,
                    style: InlineStyle {
                        syntax: true,
                        ..Default::default()
                    },
                    hide_when_inactive: true,
                    link_url: None,
                });
            }
            let base_style = match &kind {
                LineKind::Task { checked: true, .. } => InlineStyle {
                    strike: true,
                    ..Default::default()
                },
                LineKind::Quote { .. } => InlineStyle {
                    italic: true,
                    ..Default::default()
                },
                _ => InlineStyle::default(),
            };
            parse_inline(raw, prefix, raw.len(), base_style, None, 0, &mut segments);
        }
        LineKind::Paragraph => {
            parse_inline(
                raw,
                0,
                raw.len(),
                InlineStyle::default(),
                None,
                0,
                &mut segments,
            );
        }
    }

    build_projection(kind, raw, active, &segments)
}

#[cfg(test)]
pub fn project_line(line_ix: usize, raw: &str, active: bool) -> ProjectedLine {
    project_line_with_kind(classify_line(line_ix, raw), raw, active)
}

fn build_projection(
    kind: LineKind,
    raw: &str,
    active: bool,
    segments: &[RawSegment],
) -> ProjectedLine {
    let mut display_text = String::with_capacity(raw.len());
    let mut spans: Vec<DisplaySpan> = Vec::with_capacity(segments.len());
    let mut links: Vec<LinkSpan> = Vec::new();
    let mut raw_to_display = vec![0usize; raw.len() + 1];
    let mut display_to_raw = Vec::with_capacity(raw.len() + 1);
    display_to_raw.push(0);

    for seg in segments {
        let visible = active || !seg.hide_when_inactive;
        let disp_start = display_text.len();
        if visible {
            let slice = &raw[seg.range.clone()];
            for (rel_idx, ch) in slice.char_indices() {
                let raw_pos = seg.range.start + rel_idx;
                let disp_pos = display_text.len();
                let ch_len = ch.len_utf8();
                for k in 0..ch_len {
                    raw_to_display[raw_pos + k] = disp_pos;
                }
                display_text.push(ch);
                let new_len = display_text.len();
                display_to_raw[disp_pos] = raw_pos;
                for _ in (disp_pos + 1)..new_len {
                    display_to_raw.push(raw_pos);
                }
                display_to_raw.push(raw_pos + ch_len);
            }
            let disp_end = display_text.len();
            if disp_end > disp_start {
                if let Some(last) = spans.last_mut()
                    && last.style == seg.style
                    && last.range.end == disp_start
                {
                    last.range.end = disp_end;
                } else {
                    spans.push(DisplaySpan {
                        range: disp_start..disp_end,
                        style: seg.style,
                    });
                }
                if let Some(url) = &seg.link_url {
                    if let Some(last_link) = links.last_mut()
                        && last_link.url == *url
                        && last_link.display_range.end == disp_start
                    {
                        last_link.display_range.end = disp_end;
                    } else {
                        links.push(LinkSpan {
                            display_range: disp_start..disp_end,
                            url: url.clone(),
                        });
                    }
                }
            }
        } else {
            for raw_pos in seg.range.clone() {
                raw_to_display[raw_pos] = disp_start;
            }
            if disp_start == 0 {
                display_to_raw[0] = seg.range.end;
            }
        }
    }
    raw_to_display[raw.len()] = display_text.len();
    // Un clic al final visual de la línea coloca el cursor al final real de la línea cruda
    // (detrás de cualquier marcador de cierre oculto como `**`, `---` o ` ``` `).
    if let Some(last) = display_to_raw.last_mut() {
        *last = raw.len();
    }

    ProjectedLine {
        kind,
        active,
        display_text,
        spans,
        links,
        raw_to_display,
        display_to_raw,
    }
}

const MAX_INLINE_DEPTH: usize = 4;

fn parse_inline(
    raw: &str,
    start: usize,
    end: usize,
    base: InlineStyle,
    link_url: Option<&str>,
    depth: usize,
    out: &mut Vec<RawSegment>,
) {
    if start >= end {
        return;
    }
    if depth >= MAX_INLINE_DEPTH {
        push_segment(out, start..end, base, false, link_url);
        return;
    }

    let bytes = raw.as_bytes();
    let mut i = start;
    let mut plain_start = start;

    let flush_plain = |out: &mut Vec<RawSegment>, from: usize, to: usize| {
        if from < to {
            push_segment(out, from..to, base, false, link_url);
        }
    };

    while i < end {
        // 1) Código en línea `` `...` `` (sin formato anidado dentro).
        if bytes[i] == b'`'
            && let Some(close) = find_closing_byte(raw, i + 1, end, b'`')
            && close > i + 1
        {
            flush_plain(out, plain_start, i);
            let syntax = InlineStyle {
                syntax: true,
                code: true,
                ..base
            };
            push_segment(out, i..i + 1, syntax, true, link_url);
            push_segment(
                out,
                i + 1..close,
                InlineStyle { code: true, ..base },
                false,
                link_url,
            );
            push_segment(out, close..close + 1, syntax, true, link_url);
            i = close + 1;
            plain_start = i;
            continue;
        }

        // 2) Enlace Markdown `[etiqueta](url)` (solo si el esquema es seguro; las imágenes
        //    remotas `![alt](url)` nunca se interpretan ni se cargan).
        let is_image_syntax = i > start && bytes[i - 1] == b'!';
        if link_url.is_none()
            && !is_image_syntax
            && bytes[i] == b'['
            && let Some((label_end, url_end)) = parse_link_at(raw, i, end)
        {
            let url = &raw[label_end + 2..url_end];
            if is_safe_link_url(url) {
                flush_plain(out, plain_start, i);
                let syntax = InlineStyle {
                    syntax: true,
                    ..base
                };
                push_segment(out, i..i + 1, syntax, true, None);
                parse_inline(
                    raw,
                    i + 1,
                    label_end,
                    InlineStyle { link: true, ..base },
                    Some(url),
                    depth + 1,
                    out,
                );
                push_segment(out, label_end..url_end + 1, syntax, true, None);
                i = url_end + 1;
                plain_start = i;
                continue;
            }
        }

        // 3) Negrita + cursiva `***...***`.
        if raw[i..end].starts_with("***")
            && let Some(close) = find_closing_delim(raw, i + 3, end, "***")
            && close > i + 3
        {
            flush_plain(out, plain_start, i);
            let syntax = InlineStyle {
                syntax: true,
                bold: true,
                italic: true,
                ..base
            };
            push_segment(out, i..i + 3, syntax, true, link_url);
            parse_inline(
                raw,
                i + 3,
                close,
                InlineStyle {
                    bold: true,
                    italic: true,
                    ..base
                },
                link_url,
                depth + 1,
                out,
            );
            push_segment(out, close..close + 3, syntax, true, link_url);
            i = close + 3;
            plain_start = i;
            continue;
        }

        // 4) Negrita `**...**`.
        if raw[i..end].starts_with("**")
            && let Some(close) = find_closing_delim(raw, i + 2, end, "**")
            && close > i + 2
        {
            flush_plain(out, plain_start, i);
            let syntax = InlineStyle {
                syntax: true,
                bold: true,
                ..base
            };
            push_segment(out, i..i + 2, syntax, true, link_url);
            parse_inline(
                raw,
                i + 2,
                close,
                InlineStyle { bold: true, ..base },
                link_url,
                depth + 1,
                out,
            );
            push_segment(out, close..close + 2, syntax, true, link_url);
            i = close + 2;
            plain_start = i;
            continue;
        }

        // 5) Tachado `~~...~~`.
        if raw[i..end].starts_with("~~")
            && let Some(close) = find_closing_delim(raw, i + 2, end, "~~")
            && close > i + 2
        {
            flush_plain(out, plain_start, i);
            let syntax = InlineStyle {
                syntax: true,
                strike: true,
                ..base
            };
            push_segment(out, i..i + 2, syntax, true, link_url);
            parse_inline(
                raw,
                i + 2,
                close,
                InlineStyle {
                    strike: true,
                    ..base
                },
                link_url,
                depth + 1,
                out,
            );
            push_segment(out, close..close + 2, syntax, true, link_url);
            i = close + 2;
            plain_start = i;
            continue;
        }

        // 6) Cursiva `*...*` (evitar `* ` suelto o `**`).
        if bytes[i] == b'*'
            && !raw[i..end].starts_with("**")
            && i + 1 < end
            && !bytes[i + 1].is_ascii_whitespace()
            && let Some(close) = find_closing_single_star(raw, i + 1, end)
            && close > i + 1
        {
            flush_plain(out, plain_start, i);
            let syntax = InlineStyle {
                syntax: true,
                italic: true,
                ..base
            };
            push_segment(out, i..i + 1, syntax, true, link_url);
            parse_inline(
                raw,
                i + 1,
                close,
                InlineStyle {
                    italic: true,
                    ..base
                },
                link_url,
                depth + 1,
                out,
            );
            push_segment(out, close..close + 1, syntax, true, link_url);
            i = close + 1;
            plain_start = i;
            continue;
        }

        i += raw[i..end].chars().next().map_or(1, char::len_utf8);
    }

    flush_plain(out, plain_start, end);
}

fn push_segment(
    out: &mut Vec<RawSegment>,
    range: Range<usize>,
    style: InlineStyle,
    hide_when_inactive: bool,
    link_url: Option<&str>,
) {
    if range.start >= range.end {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.style == style
        && last.hide_when_inactive == hide_when_inactive
        && last.link_url.as_deref() == link_url
        && last.range.end == range.start
    {
        last.range.end = range.end;
    } else {
        out.push(RawSegment {
            range,
            style,
            hide_when_inactive,
            link_url: link_url.map(str::to_string),
        });
    }
}

fn find_closing_byte(raw: &str, from: usize, end: usize, needle: u8) -> Option<usize> {
    raw.as_bytes()[from..end]
        .iter()
        .position(|&b| b == needle)
        .map(|rel| from + rel)
}

fn find_closing_delim(raw: &str, from: usize, end: usize, delim: &str) -> Option<usize> {
    let slice = &raw[from..end];
    if slice.starts_with(char::is_whitespace) {
        return None;
    }
    let mut offset = 0;
    while let Some(rel) = slice[offset..].find(delim) {
        let mut pos = offset + rel;
        if delim == "**" && slice[pos..].starts_with("***") {
            pos += 1;
        }
        let before = &slice[..pos];
        if !before.is_empty() && !before.ends_with(char::is_whitespace) {
            return Some(from + pos);
        }
        offset = pos + delim.len();
    }
    None
}

fn find_closing_single_star(raw: &str, from: usize, end: usize) -> Option<usize> {
    let bytes = raw.as_bytes();
    let mut i = from;
    while i < end {
        if bytes[i] == b'*' {
            if i + 1 < end && bytes[i + 1] == b'*' {
                i += 2;
                continue;
            }
            if i > from && !bytes[i - 1].is_ascii_whitespace() {
                return Some(i);
            }
        }
        i += raw[i..end].chars().next().map_or(1, char::len_utf8);
    }
    None
}

fn parse_link_at(raw: &str, open_bracket: usize, end: usize) -> Option<(usize, usize)> {
    let bytes = raw.as_bytes();
    let mut i = open_bracket + 1;
    let mut label_end = None;
    while i < end {
        if bytes[i] == b']' {
            label_end = Some(i);
            break;
        }
        if bytes[i] == b'[' {
            return None;
        }
        i += raw[i..end].chars().next().map_or(1, char::len_utf8);
    }
    let label_end = label_end?;
    if label_end == open_bracket + 1 || label_end + 1 >= end || bytes[label_end + 1] != b'(' {
        return None;
    }
    let url_start = label_end + 2;
    // Permitir paréntesis balanceados dentro de la URL (p. ej. enlaces de Wikipedia).
    let mut depth = 0usize;
    let mut close_paren = None;
    let mut j = url_start;
    while j < end {
        match bytes[j] {
            b'(' => depth += 1,
            b')' => {
                if depth == 0 {
                    close_paren = Some(j);
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
        j += 1;
    }
    let close_paren = close_paren?;
    let url = &raw[url_start..close_paren];
    if url.is_empty() || url.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    Some((label_end, close_paren))
}

fn is_divider(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.len() < 3 {
        return false;
    }
    let mut marker = None;
    let mut count = 0usize;
    for b in trimmed.bytes() {
        if b == b' ' {
            continue;
        }
        if !matches!(b, b'-' | b'*' | b'_') {
            return false;
        }
        match marker {
            None => marker = Some(b),
            Some(m) if m != b => return false,
            _ => {}
        }
        count += 1;
    }
    count >= 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_all_block_kinds() {
        assert_eq!(classify_line(0, "# No es H1 en línea 0"), LineKind::Title);
        assert_eq!(
            classify_line(1, "# Encabezado"),
            LineKind::Heading {
                level: 1,
                marker_len: 2
            }
        );
        assert_eq!(
            classify_line(1, "### Sub"),
            LineKind::Heading {
                level: 3,
                marker_len: 4
            }
        );
        assert_eq!(
            classify_line(1, "  - [ ] tarea"),
            LineKind::Task {
                indent: 2,
                marker_len: 8,
                checked: false
            }
        );
        assert_eq!(
            classify_line(1, "- [x] hecha"),
            LineKind::Task {
                indent: 0,
                marker_len: 6,
                checked: true
            }
        );
        assert_eq!(
            classify_line(1, "- punto"),
            LineKind::Bullet {
                indent: 0,
                marker_len: 2
            }
        );
        assert_eq!(
            classify_line(1, "12. paso"),
            LineKind::Ordered {
                indent: 0,
                marker_len: 4,
                label: "12.".into()
            }
        );
        assert_eq!(
            classify_line(1, "> cita"),
            LineKind::Quote { marker_len: 2 }
        );
        assert_eq!(classify_line(1, "---"), LineKind::Divider);
        assert_eq!(classify_line(1, "texto normal"), LineKind::Paragraph);
    }

    #[test]
    fn classifies_fenced_code_blocks_without_formatting_inside() {
        let lines = [
            "Mi nota",
            "```rust",
            "let **x** = 1; // # no es encabezado",
            "```",
            "## Fuera del bloque",
        ];
        let kinds = classify_document(&lines);
        assert_eq!(
            kinds,
            vec![
                LineKind::Title,
                LineKind::CodeFenceOpen {
                    language: "rust".into()
                },
                LineKind::CodeLine,
                LineKind::CodeFenceClose,
                LineKind::Heading {
                    level: 2,
                    marker_len: 3
                },
            ]
        );
        // Dentro del bloque no se interpretan marcas `**` ni `#`.
        let code_proj = project_line_with_kind(kinds[2].clone(), lines[2], false);
        assert_eq!(code_proj.display_text, lines[2]);
        assert!(
            code_proj
                .spans
                .iter()
                .all(|s| s.style.code && !s.style.bold)
        );
    }

    #[test]
    fn validates_safe_link_schemes_and_rejects_dangerous_ones() {
        assert!(is_safe_link_url("https://github.com/Pipais/notes"));
        assert!(is_safe_link_url("http://example.com"));
        assert!(is_safe_link_url("mailto:hola@example.com"));
        assert!(!is_safe_link_url("javascript:alert(1)"));
        assert!(!is_safe_link_url("file:///etc/passwd"));
        assert!(!is_safe_link_url("shortcuts://run-shortcut?name=evil"));
        assert!(!is_safe_link_url("https:///sin-host"));
        assert!(!is_safe_link_url("mailto:sin-arroba"));

        let unsafe_line = project_line(1, "No abrir [trampa](javascript:alert(1)) aquí", false);
        assert!(unsafe_line.links.is_empty());
        assert_eq!(
            unsafe_line.display_text,
            "No abrir [trampa](javascript:alert(1)) aquí"
        );

        // Las imágenes remotas `![alt](url)` nunca se interpretan ni se cargan.
        let img = project_line(1, "Foto ![logo](https://example.com/pixel.png) fin", false);
        assert!(img.links.is_empty());
        assert_eq!(
            img.display_text,
            "Foto ![logo](https://example.com/pixel.png) fin"
        );

        // Enlaces con paréntesis balanceados (p. ej. Wikipedia).
        let wiki = project_line(
            1,
            "Ver [Rust](https://es.wikipedia.org/wiki/Rust_(lenguaje)).",
            false,
        );
        assert_eq!(wiki.display_text, "Ver Rust.");
        let pos = wiki.display_text.find("Rust").unwrap();
        assert_eq!(
            wiki.link_at_display(pos),
            Some("https://es.wikipedia.org/wiki/Rust_(lenguaje)")
        );
    }

    #[test]
    fn live_preview_hides_markers_when_inactive_and_maps_offsets_accurately() {
        let raw = "## Hola **árbol** y `código`";
        let active = project_line(1, raw, true);
        assert_eq!(active.display_text, raw);
        for i in raw.char_indices().map(|(i, _)| i).chain([raw.len()]) {
            assert_eq!(active.raw_to_display(i), i);
            assert_eq!(active.display_to_raw(i), i);
        }

        let inactive = project_line(1, raw, false);
        assert_eq!(inactive.display_text, "Hola árbol y código");
        assert_eq!(inactive.display_to_raw(0), 3);
        let disp_arbol = inactive.display_text.find("árbol").unwrap();
        let raw_arbol = raw.find("árbol").unwrap();
        assert_eq!(inactive.display_to_raw(disp_arbol), raw_arbol);
        assert_eq!(inactive.raw_to_display(raw_arbol), disp_arbol);

        let disp_cod = inactive.display_text.find("código").unwrap();
        let span = inactive
            .spans
            .iter()
            .find(|s| s.range.start <= disp_cod && disp_cod < s.range.end)
            .unwrap();
        assert!(span.style.code);
    }

    #[test]
    fn parses_bold_italic_strike_and_links_without_panicking_on_utf8() {
        let raw = "Mira **negrita con *cursiva***, ~~tachado~~ y [notas](https://example.com) ñ.";
        let p = project_line(1, raw, false);
        assert_eq!(
            p.display_text,
            "Mira negrita con cursiva, tachado y notas ñ."
        );
        let link_pos = p.display_text.find("notas").unwrap();
        assert_eq!(p.link_at_display(link_pos), Some("https://example.com"));
        assert_eq!(p.link_at_display(0), None);
        let link_span = p
            .spans
            .iter()
            .find(|s| s.range.start <= link_pos && link_pos < s.range.end)
            .unwrap();
        assert!(link_span.style.link);
    }
}

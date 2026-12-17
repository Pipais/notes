//! Buscar en todas las notas: qué notas coinciden y el trozo de texto que se enseña.
//!
//! Todo ocurre en memoria, sobre el baúl abierto: no hay índice en el disco ni nada que
//! sobreviva al bloqueo.
//!
//! No distingue mayúsculas ni tildes ("dia" encuentra "Día"). Por defecto divide en
//! palabras y todas deben aparecer (en el título, en el texto o en el nombre de algún
//! adjunto, en cualquier orden). Lo escrito entre comillas (`"factura de luz"`) se busca
//! como frase exacta seguida dentro del mismo campo (título, cuerpo o un adjunto),
//! ignorando saltos de línea y espacios repetidos; una comilla abierta al final cuenta
//! como frase mientras se sigue escribiendo.

use std::cmp::Reverse;

/// Caracteres que se enseñan antes y después de la coincidencia encontrada.
const BEFORE: usize = 20;
const AFTER: usize = 60;

/// Lo que se busca, ya preparado para comparar.
pub struct Query {
    terms: Vec<Term>,
    /// Cuando el usuario escribe varias palabras sin comillas, la frase completa (espacios
    /// colapsados) para priorizar resultados, resaltarla entera y pasarla a `⌘F` si sale
    /// seguida.
    full_phrase: Option<Term>,
}

struct Term {
    raw: String,
    folded: Vec<char>,
    is_phrase: bool,
}

/// Prioridad de una coincidencia: frase completa > frase entre comillas > palabra suelta.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum HitRank {
    FullPhrase = 0,
    QuotedPhrase = 1,
    Word = 2,
}

/// Trozo del texto con la parte encontrada aparte, para resaltarla.
#[derive(Debug, PartialEq, Eq)]
pub struct Snippet {
    pub before: String,
    pub matched: String,
    pub after: String,
}

impl Query {
    /// `None` si no hay nada que buscar (vacío, solo espacios o comillas vacías).
    pub fn new(text: &str) -> Option<Self> {
        let (terms, had_quotes) = parse_terms(text);
        if terms.is_empty() {
            return None;
        }
        let full_phrase = (!had_quotes && terms.len() > 1).then(|| {
            let raw = collapse_whitespace(text);
            let folded = fold(&raw);
            Term {
                raw,
                folded,
                is_phrase: true,
            }
        });
        Some(Self { terms, full_phrase })
    }

    pub fn matches<'a>(
        &self,
        title: &str,
        body: &str,
        attachments: impl IntoIterator<Item = &'a str>,
    ) -> bool {
        let title = fold(title);
        let body = fold(body);
        let attachments: Vec<Vec<char>> = attachments.into_iter().map(fold).collect();
        self.terms.iter().all(|t| {
            find_span(&title, &t.folded).is_some()
                || find_span(&body, &t.folded).is_some()
                || attachments
                    .iter()
                    .any(|name| find_span(name, &t.folded).is_some())
        })
    }

    /// `true` si la consulta tiene varias palabras sin comillas y aparece entera seguida
    /// en el título, el cuerpo o algún adjunto (para mostrar esos resultados primero).
    pub fn matches_full_phrase<'a>(
        &self,
        title: &str,
        body: &str,
        attachments: impl IntoIterator<Item = &'a str>,
    ) -> bool {
        let Some(phrase) = &self.full_phrase else {
            return false;
        };
        find_span(&fold(title), &phrase.folded).is_some()
            || find_span(&fold(body), &phrase.folded).is_some()
            || attachments
                .into_iter()
                .any(|name| find_span(&fold(name), &phrase.folded).is_some())
    }

    /// El texto más útil para prellenar la búsqueda interna (`⌘F`) de una nota ya
    /// abierta: la frase completa (si aparece seguida), si no la primera frase entre
    /// comillas que coincida, y si no la primera palabra que coincida. `None` si la
    /// búsqueda solo coincidió en los adjuntos.
    pub fn in_note_term(&self, title: &str, body: &str) -> Option<&str> {
        let title = fold(title);
        let body = fold(body);
        let in_note = |t: &Term| {
            find_span(&title, &t.folded).is_some() || find_span(&body, &t.folded).is_some()
        };
        if let Some(phrase) = &self.full_phrase
            && in_note(phrase)
        {
            return Some(&phrase.raw);
        }
        self.terms
            .iter()
            .filter(|t| t.is_phrase)
            .chain(self.terms.iter().filter(|t| !t.is_phrase))
            .find(|t| in_note(t))
            .map(|t| t.raw.as_str())
    }

    /// El trozo del texto alrededor de la mejor coincidencia (priorizando la frase entera
    /// si aparece seguida). Si solo aparece en el título o en un adjunto, el principio
    /// del texto, sin resaltar. `None` si el texto está vacío.
    pub fn snippet(&self, body: &str) -> Option<Snippet> {
        if body.chars().all(char::is_whitespace) {
            return None;
        }
        let folded = fold(body);
        Some(build_snippet(
            body,
            self.best_hit(&folded).map(|(_, span)| span),
        ))
    }

    /// El adjunto que mejor coincide con la búsqueda (priorizando el que contenga la
    /// frase entera seguida), con la coincidencia aparte para resaltarla. `None` si
    /// ninguno coincide.
    pub fn matching_attachment<'a>(
        &self,
        attachments: impl IntoIterator<Item = &'a str>,
    ) -> Option<Snippet> {
        let mut best: Option<(HitRank, usize, &str, (usize, usize))> = None;
        for (ix, name) in attachments.into_iter().enumerate() {
            let folded = fold(name);
            let Some((rank, span)) = self.best_hit(&folded) else {
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|&(best_rank, best_ix, _, _)| (rank, ix) < (best_rank, best_ix))
            {
                best = Some((rank, ix, name, span));
            }
        }
        best.map(|(_, _, name, span)| build_snippet(name, Some(span)))
    }

    fn best_hit(&self, folded: &[char]) -> Option<(HitRank, (usize, usize))> {
        if let Some(phrase) = &self.full_phrase
            && let Some(span) = find_span(folded, &phrase.folded)
        {
            return Some((HitRank::FullPhrase, span));
        }
        if let Some(span) = earliest_hit(self.terms.iter().filter(|t| t.is_phrase), folded) {
            return Some((HitRank::QuotedPhrase, span));
        }
        earliest_hit(self.terms.iter().filter(|t| !t.is_phrase), folded)
            .map(|span| (HitRank::Word, span))
    }
}

fn earliest_hit<'a>(
    terms: impl Iterator<Item = &'a Term>,
    folded: &[char],
) -> Option<(usize, usize)> {
    terms
        .filter_map(|t| find_span(folded, &t.folded))
        .min_by_key(|&(at, len)| (at, Reverse(len)))
}

fn parse_terms(text: &str) -> (Vec<Term>, bool) {
    let mut terms = Vec::new();
    let mut had_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '"' {
            had_quotes = true;
            chars.next();
            let mut inside = String::new();
            for ch in chars.by_ref() {
                if ch == '"' {
                    break;
                }
                inside.push(ch);
            }
            let raw = collapse_whitespace(&inside);
            if !raw.is_empty() {
                let folded = fold(&raw);
                let is_phrase = raw.contains(' ');
                terms.push(Term {
                    raw,
                    folded,
                    is_phrase,
                });
            }
        } else {
            let mut word = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() || ch == '"' {
                    break;
                }
                word.push(ch);
                chars.next();
            }
            if !word.is_empty() {
                let folded = fold(&word);
                terms.push(Term {
                    raw: word,
                    folded,
                    is_phrase: false,
                });
            }
        }
    }
    (terms, had_quotes)
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::new();
    for word in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn build_snippet(text: &str, hit: Option<(usize, usize)>) -> Snippet {
    let chars: Vec<char> = text.chars().collect();
    let (start, end, matched) = match hit {
        Some((at, len)) => (at.saturating_sub(BEFORE), at, Some(at..at + len)),
        None => (0, 0, None),
    };
    let piece = |range: std::ops::Range<usize>| -> String {
        chars[range]
            .iter()
            .map(|&c| if c.is_whitespace() { ' ' } else { c })
            .collect()
    };
    let (matched_text, after_start) = match &matched {
        Some(r) => (piece(r.clone()), r.end),
        None => (String::new(), end),
    };
    let after_end = (after_start + AFTER).min(chars.len());
    let mut before = piece(start..end);
    if start > 0 {
        before = format!("…{}", before.trim_start());
    }
    let mut after = piece(after_start..after_end);
    if after_end < chars.len() {
        after = format!("{}…", after.trim_end());
    }
    Snippet {
        before,
        matched: matched_text,
        after,
    }
}

/// Minúsculas, sin tildes y cualquier espacio (incluido salto de línea o espacio fino)
/// convertido en `' '`, carácter a carácter (la misma longitud que el original, para
/// poder recortar el texto original en las mismas posiciones).
fn fold(s: &str) -> Vec<char> {
    s.chars()
        .map(|c| {
            if c.is_whitespace() {
                return ' ';
            }
            let c = c.to_lowercase().next().unwrap_or(c);
            match c {
                'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
                'é' | 'è' | 'ê' | 'ë' => 'e',
                'í' | 'ì' | 'î' | 'ï' => 'i',
                'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
                'ú' | 'ù' | 'û' | 'ü' => 'u',
                'ç' => 'c',
                c => c,
            }
        })
        .collect()
}

/// Busca `needle` (ya plegado y con espacios simples) dentro de `haystack`, devolviendo
/// `(inicio, longitud)` en caracteres del texto original. Cada `' '` de `needle` casa con
/// uno o más espacios seguidos de `haystack`.
fn find_span(haystack: &[char], needle: &[char]) -> Option<(usize, usize)> {
    let &first = needle.first()?;
    if needle.len() > haystack.len() {
        return None;
    }
    for start in 0..=haystack.len() - needle.len() {
        if haystack[start] != first {
            continue;
        }
        let mut h = start;
        let mut n = 0;
        let mut matched = true;
        while n < needle.len() {
            if needle[n] == ' ' {
                if h >= haystack.len() || haystack[h] != ' ' {
                    matched = false;
                    break;
                }
                while h < haystack.len() && haystack[h] == ' ' {
                    h += 1;
                }
            } else {
                if h >= haystack.len() || haystack[h] != needle[n] {
                    matched = false;
                    break;
                }
                h += 1;
            }
            n += 1;
        }
        if matched {
            return Some((start, h - start));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_case_and_accents() {
        let q = Query::new("dia LISBOA").unwrap();
        assert!(q.matches("Billetes", "Tren a Lisboa el día 3", []));
        assert!(Query::new("día").unwrap().matches("", "el dia 3", []));
        assert!(!q.matches("Billetes", "Tren a Oporto el día 3", []));
    }

    #[test]
    fn all_words_anywhere() {
        let q = Query::new("billetes tren").unwrap();
        assert!(q.matches("Billetes", "Tren a Lisboa", []));
        assert!(!q.matches("Billetes", "Avión a Lisboa", []));
        assert!(Query::new("   ").is_none());
        assert!(Query::new("\"\"").is_none());
        assert!(Query::new("\"   \"").is_none());
        assert!(Query::new("\"").is_none());
    }

    #[test]
    fn matches_attachment_names() {
        let q = Query::new("lisboa nomina pdf").unwrap();
        assert!(q.matches("Viaje a Lisboa", "", ["Nómina-enero.pdf"]));
        assert!(q.matches("", "", ["billete-lisboa.txt", "nómina.PDF"]));
        assert!(!q.matches("Viaje a Lisboa", "", ["factura.jpg"]));

        let att = Query::new("nomina")
            .unwrap()
            .matching_attachment(["foto.png", "Nómina-enero.pdf"])
            .unwrap();
        assert_eq!(att.before, "");
        assert_eq!(att.matched, "Nómina");
        assert_eq!(att.after, "-enero.pdf");
        assert_eq!(
            Query::new("lisboa")
                .unwrap()
                .matching_attachment(["foto.png"]),
            None
        );
    }

    #[test]
    fn quoted_phrases_require_contiguous_match() {
        let q = Query::new("\"factura de luz\"").unwrap();
        assert!(q.matches("Factura de luz", "", []));
        assert!(q.matches("", "Ver Factura\nde  luz", []));
        assert!(q.matches("", "", ["Mi factura\u{202F}de luz enero.pdf"]));
        // No cruza campos ni admite palabras separadas o al revés.
        assert!(!q.matches("Factura", "de luz", []));
        assert!(!q.matches("", "Factura azul de luz", []));
        assert!(!q.matches("", "Luz de factura", []));
        assert!(!q.matches("", "", ["factura.pdf", "de luz.pdf"]));

        // Frase entre comillas combinada con palabra suelta.
        let mixed = Query::new("\"factura de luz\" enero").unwrap();
        assert!(mixed.matches("Enero", "", ["factura de luz.pdf"]));
        assert!(!mixed.matches("Febrero", "", ["factura de luz.pdf"]));

        // Comilla sin cerrar mientras se escribe.
        let typing = Query::new("\"captura de").unwrap();
        assert!(typing.matches("", "", ["Captura de pantalla.png"]));
        assert!(!typing.matches("", "", ["Captura pantalla de ayer.png"]));
    }

    #[test]
    fn highlights_and_prefers_full_phrase() {
        let q = Query::new("captura de pantalla").unwrap();
        assert!(q.matches_full_phrase("", "", ["Captura de pantalla 2026.png"]));
        assert!(!q.matches_full_phrase("Captura", "de la pantalla", []));

        let att = q
            .matching_attachment(["captura-vieja.png", "Captura de pantalla 2026.png"])
            .unwrap();
        assert_eq!(att.before, "");
        assert_eq!(att.matched, "Captura de pantalla");
        assert_eq!(att.after, " 2026.png");

        let body = q.snippet("Mira la Captura de pantalla nueva").unwrap();
        assert_eq!(body.before, "Mira la ");
        assert_eq!(body.matched, "Captura de pantalla");
        assert_eq!(body.after, " nueva");

        // En comillas + palabra suelta, prioriza resaltar la frase entre comillas.
        let mixed = Query::new("enero \"factura de luz\"").unwrap();
        let s = mixed.snippet("En enero llegó la Factura de luz").unwrap();
        assert_eq!(s.matched, "Factura de luz");
    }

    #[test]
    fn picks_best_in_note_term() {
        let phrase = Query::new("\"factura de luz\"").unwrap();
        assert_eq!(
            phrase.in_note_term("Factura de luz", ""),
            Some("factura de luz")
        );
        assert_eq!(phrase.in_note_term("Sin texto", ""), None);

        let unquoted = Query::new("factura de luz").unwrap();
        assert_eq!(
            unquoted.in_note_term("", "Llegó la factura de luz"),
            Some("factura de luz")
        );
        assert_eq!(unquoted.in_note_term("Factura", "Luz"), Some("factura"));
        assert_eq!(unquoted.in_note_term("Otros", "Nada"), None);

        let mixed = Query::new("enero \"factura de luz\"").unwrap();
        assert_eq!(
            mixed.in_note_term("Enero", "Ver factura de luz"),
            Some("factura de luz")
        );
    }

    #[test]
    fn snippet_around_the_match() {
        let q = Query::new("lisboa").unwrap();
        let s = q.snippet("Tren a Lisboa\nel día 3").unwrap();
        assert_eq!(s.before, "Tren a ");
        assert_eq!(s.matched, "Lisboa");
        assert_eq!(s.after, " el día 3");

        let long = format!("{}Lisboa{}", "x".repeat(50), "y".repeat(100));
        let s = q.snippet(&long).unwrap();
        assert!(s.before.starts_with('…') && s.after.ends_with('…'));
        assert_eq!(s.matched, "Lisboa");
    }

    #[test]
    fn snippet_when_only_the_title_matches() {
        let q = Query::new("billetes").unwrap();
        let s = q.snippet("Tren a Lisboa").unwrap();
        assert_eq!((s.before.as_str(), s.matched.as_str()), ("", ""));
        assert_eq!(s.after, "Tren a Lisboa");
        assert_eq!(q.snippet("  \n"), None);
    }

    #[test]
    fn keeps_original_text_with_accents() {
        let q = Query::new("camara").unwrap();
        assert_eq!(q.snippet("La Cámara nueva").unwrap().matched, "Cámara");
    }
}

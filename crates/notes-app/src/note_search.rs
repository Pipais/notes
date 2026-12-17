//! Buscar en todas las notas: qué notas coinciden y el trozo de texto que se enseña.
//!
//! Todo ocurre en memoria, sobre el baúl abierto: no hay índice en el disco ni nada que
//! sobreviva al bloqueo.
//!
//! No distingue mayúsculas ni tildes ("dia" encuentra "Día"). Si se escriben varias
//! palabras, tienen que aparecer todas, en el título, en el texto o en el nombre de algún
//! adjunto, en cualquier orden.

/// Caracteres que se enseñan antes y después de la palabra encontrada.
const BEFORE: usize = 20;
const AFTER: usize = 60;

/// Lo que se busca, ya preparado para comparar.
pub struct Query {
    words: Vec<Vec<char>>,
}

/// Trozo del texto con la palabra encontrada aparte, para resaltarla.
#[derive(Debug, PartialEq, Eq)]
pub struct Snippet {
    pub before: String,
    pub matched: String,
    pub after: String,
}

impl Query {
    /// `None` si no hay nada que buscar (vacío o solo espacios).
    pub fn new(text: &str) -> Option<Self> {
        let words: Vec<Vec<char>> = text.split_whitespace().map(fold).collect();
        (!words.is_empty()).then_some(Self { words })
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
        self.words.iter().all(|w| {
            find(&title, w).is_some()
                || find(&body, w).is_some()
                || attachments.iter().any(|name| find(name, w).is_some())
        })
    }

    /// El trozo del texto alrededor de la primera palabra buscada que aparezca en él. Si
    /// solo aparece en el título o en un adjunto, el principio del texto, sin resaltar.
    /// `None` si el texto está vacío.
    pub fn snippet(&self, body: &str) -> Option<Snippet> {
        if body.chars().all(char::is_whitespace) {
            return None;
        }
        let folded = fold(body);
        Some(build_snippet(body, self.first_hit(&folded)))
    }

    /// El primer nombre de adjunto que contiene alguna palabra buscada, con la primera
    /// coincidencia aparte para resaltarla. `None` si ninguno coincide.
    pub fn matching_attachment<'a>(
        &self,
        attachments: impl IntoIterator<Item = &'a str>,
    ) -> Option<Snippet> {
        for name in attachments {
            let folded = fold(name);
            if let Some(hit) = self.first_hit(&folded) {
                return Some(build_snippet(name, Some(hit)));
            }
        }
        None
    }

    fn first_hit(&self, folded: &[char]) -> Option<(usize, usize)> {
        self.words
            .iter()
            .filter_map(|w| find(folded, w).map(|at| (at, w.len())))
            .min()
    }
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

/// Minúsculas y sin tildes, carácter a carácter (la misma longitud que el original, para
/// poder recortar el texto original en las mismas posiciones).
fn fold(s: &str) -> Vec<char> {
    s.chars()
        .map(|c| {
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

fn find(haystack: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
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

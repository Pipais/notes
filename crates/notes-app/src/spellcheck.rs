//! Corrector ortográfico 100% en proceso (español e inglés), sin red ni procesos externos.
//!
//! Usa `spellbook` (compatible con diccionarios Hunspell, licencia MPL-2.0) y dos
//! diccionarios UTF-8 comprimidos con gzip e incrustados en el propio binario (cubiertos
//! por la firma de `notes.app`):
//! - Español (`es_ES`, `rla-es` v2.8, `wooorm/dictionaries@8cfea406`, licencia elegida
//!   `MPL-2.0` de la triple licencia `GPL-3.0+ / LGPL-3.0+ / MPL-1.1+`).
//! - Inglés (`en_US`, SCOWL 2020.12.07, `wooorm/dictionaries@8cfea406`, MIT/BSD/dominio
//!   público).
//!
//! Seguridad: el texto de las notas nunca sale del proceso de `notes` ni se escribe en el
//! disco (a diferencia de `NSSpellChecker`/`AppleSpell` en macOS). Los diccionarios son de
//! solo lectura y las palabras ignoradas viven únicamente en memoria dentro de buffers
//! `Zeroizing` asociados al baúl abierto; se borran al bloquear o cerrar la app.
//!
//! La preferencia de idioma (`ortografia`, junto a `apariencia` y `tema`) solo guarda una
//! clave fija (`es+en`, `es`, `en` o `no`): no revela nada del contenido de las notas.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use flate2::read::GzDecoder;
use notes_core::Zeroizing;
use spellbook::Dictionary;

use crate::i18n::tr;
use crate::markdown_editor::markdown::{LineKind, classify_document, project_line_with_kind};

static ES_AFF_GZ: &[u8] = include_bytes!("../dictionaries/es_ES.aff.gz");
static ES_DIC_GZ: &[u8] = include_bytes!("../dictionaries/es_ES.dic.gz");
static EN_AFF_GZ: &[u8] = include_bytes!("../dictionaries/en_US.aff.gz");
static EN_DIC_GZ: &[u8] = include_bytes!("../dictionaries/en_US.dic.gz");

static ES_DICT: OnceLock<Option<Dictionary>> = OnceLock::new();
static EN_DICT: OnceLock<Option<Dictionary>> = OnceLock::new();

/// Longitud máxima (en caracteres) de una palabra revisada; evita trabajo caro sobre
/// tokens pegados, claves o hashes largos.
const MAX_WORD_CHARS: usize = 64;
/// Límite de palabras ignoradas en una misma sesión.
const MAX_IGNORED_WORDS: usize = 4096;

/// Idioma activo del corrector ortográfico.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpellLang {
    /// Acepta palabras válidas en español o en inglés (por defecto).
    #[default]
    Both,
    Spanish,
    English,
    Off,
}

impl SpellLang {
    pub const ALL: [Self; 4] = [Self::Both, Self::Spanish, Self::English, Self::Off];

    pub fn label(self) -> &'static str {
        match self {
            Self::Both => tr("Español e inglés", "Spanish and English"),
            Self::Spanish => tr("Español", "Spanish"),
            Self::English => tr("Inglés", "English"),
            Self::Off => tr("Desactivado", "Off"),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Both => "es+en",
            Self::Spanish => "es",
            Self::English => "en",
            Self::Off => "no",
        }
    }

    pub fn is_enabled(self) -> bool {
        self != Self::Off
    }

    fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.key() == s.trim())
    }

    /// Lee la preferencia guardada; si no existe o no se entiende, usa español e inglés.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| Self::parse(&s))
            .unwrap_or_default()
    }

    pub fn save(self, path: &Path) -> io::Result<()> {
        std::fs::write(path, self.key())
    }
}

/// Archivo de preferencia del corrector junto a los baúles.
pub fn settings_path(vault_dir: &Path) -> PathBuf {
    vault_dir.join("ortografia")
}

/// Palabras ignoradas en la sesión actual (solo en memoria, borradas al soltar el baúl).
#[derive(Default)]
pub struct IgnoredWords {
    words: Mutex<Vec<Zeroizing<String>>>,
}

impl IgnoredWords {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ignore(&self, word: &str) {
        let key = normalize_key(word);
        if key.is_empty() {
            return;
        }
        let mut guard = self.words.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= MAX_IGNORED_WORDS || guard.iter().any(|w| w.as_str() == key.as_str()) {
            return;
        }
        guard.push(Zeroizing::new(key));
    }

    pub fn contains(&self, word: &str) -> bool {
        let key = Zeroizing::new(normalize_key(word));
        let guard = self.words.lock().unwrap_or_else(|e| e.into_inner());
        guard.iter().any(|w| w.as_str() == key.as_str())
    }
}

fn spanish_dict() -> Option<&'static Dictionary> {
    ES_DICT
        .get_or_init(|| load_dictionary(ES_AFF_GZ, ES_DIC_GZ))
        .as_ref()
}

fn english_dict() -> Option<&'static Dictionary> {
    EN_DICT
        .get_or_init(|| load_dictionary(EN_AFF_GZ, EN_DIC_GZ))
        .as_ref()
}

fn load_dictionary(aff_gz: &[u8], dic_gz: &[u8]) -> Option<Dictionary> {
    let aff = gunzip_utf8(aff_gz)?;
    let dic = gunzip_utf8(dic_gz)?;
    Dictionary::new(
        aff.trim_start_matches('\u{FEFF}'),
        dic.trim_start_matches('\u{FEFF}'),
    )
    .ok()
}

fn gunzip_utf8(bytes: &[u8]) -> Option<String> {
    let mut decoder = GzDecoder::new(bytes);
    let mut out = String::new();
    decoder.read_to_string(&mut out).ok()?;
    Some(out)
}

fn active_dicts(lang: SpellLang) -> Vec<&'static Dictionary> {
    let mut dicts = Vec::with_capacity(2);
    if matches!(lang, SpellLang::Both | SpellLang::Spanish)
        && let Some(d) = spanish_dict()
    {
        dicts.push(d);
    }
    if matches!(lang, SpellLang::Both | SpellLang::English)
        && let Some(d) = english_dict()
    {
        dicts.push(d);
    }
    dicts
}

/// Comprueba una nota Markdown completa y devuelve los rangos UTF-8 ordenados y disjuntos
/// de las palabras con posibles errores ortográficos.
///
/// Omite bloques de código cercados, código en línea, sintaxis Markdown (incluidas las
/// URLs de los enlaces `[texto](url)`), URLs sueltas, correos, rutas, siglas en mayúsculas,
/// identificadores con dígitos/guiones bajos y `camelCase`.
pub fn check_document(text: &str, lang: SpellLang, ignored: &IgnoredWords) -> Vec<Range<usize>> {
    if !lang.is_enabled() || text.is_empty() {
        return Vec::new();
    }
    let dicts = active_dicts(lang);
    if dicts.is_empty() {
        return Vec::new();
    }

    let line_ranges = split_line_ranges(text);
    let raw_lines: Vec<&str> = line_ranges.iter().map(|r| &text[r.clone()]).collect();
    let kinds = classify_document(&raw_lines);

    let mut errors = Vec::new();
    let mut cache: HashMap<&str, bool> = HashMap::new();

    for (line_range, kind) in line_ranges.into_iter().zip(kinds) {
        if kind.is_code_block() || matches!(kind, LineKind::Divider) {
            continue;
        }
        let raw = &text[line_range.clone()];
        // `active = true` conserva índices 1:1 con `raw` y marca `code`/`syntax` (incluidas
        // las URLs de los enlaces Markdown) para saltarlos.
        let projected = project_line_with_kind(kind, raw, true);
        for span in projected.spans {
            if span.style.code || span.style.syntax {
                continue;
            }
            let slice = &raw[span.range.clone()];
            scan_plain_slice(slice, |rel| {
                let word = &slice[rel.clone()];
                let ok = if should_skip_word(word) {
                    true
                } else if let Some(&cached) = cache.get(word) {
                    cached
                } else {
                    let valid = ignored.contains(word) || check_in_dicts(&dicts, word);
                    cache.insert(word, valid);
                    valid
                };
                if !ok {
                    let base = line_range.start + span.range.start;
                    errors.push((base + rel.start)..(base + rel.end));
                }
            });
        }
    }
    errors
}

/// Devuelve hasta `limit` sugerencias para una palabra mal escrita (sin modificar nada por
/// su cuenta). Con ambos idiomas activos, intercala sugerencias de español e inglés para
/// que la correcta quede arriba en cualquiera de los dos idiomas.
pub fn suggest(lang: SpellLang, word: &str, limit: usize) -> Vec<Zeroizing<String>> {
    if !lang.is_enabled() || limit == 0 || word.is_empty() || word.chars().count() > MAX_WORD_CHARS
    {
        return Vec::new();
    }
    let dicts = active_dicts(lang);
    if dicts.is_empty() {
        return Vec::new();
    }
    let norm = Zeroizing::new(normalize_apostrophe(word));
    let mut per_dict: Vec<Vec<String>> = Vec::with_capacity(dicts.len());
    for dict in &dicts {
        let mut raw = Vec::new();
        dict.suggest(&norm, &mut raw);
        // Respaldo para palabras pegadas (`unapalabra` -> `una palabra`) si Hunspell no
        // ofreció la separación. No desplaza una sugerencia a un solo cambio o solo tilde
        // (p. ej. `telefono` -> `teléfono` sigue por delante de `tele fono`).
        if let Some(split) = split_two_words(dict, &norm)
            && !raw.iter().any(|s| s == &split)
        {
            let insert_at = if raw
                .first()
                .is_some_and(|top| is_close_single_word(&norm, top))
            {
                1
            } else {
                0
            };
            raw.insert(insert_at, split);
        }
        per_dict.push(raw);
    }

    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(limit);
    let max_len = per_dict.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..max_len {
        for list in &per_dict {
            if let Some(cand) = list.get(i)
                && cand != word
                && seen.insert(cand.clone())
            {
                out.push(Zeroizing::new(cand.clone()));
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

fn check_in_dicts(dicts: &[&Dictionary], word: &str) -> bool {
    let norm = Zeroizing::new(normalize_apostrophe(word));
    dicts.iter().any(|d| d.check(&norm))
}

/// Intenta dividir una palabra pegada (`unapalabra`) en dos palabras válidas del mismo
/// diccionario, conservando la mayúscula inicial si la tenía.
fn split_two_words(dict: &Dictionary, word: &str) -> Option<String> {
    let char_count = word.chars().count();
    if !(4..=32).contains(&char_count) || word.contains('\'') {
        return None;
    }
    let starts_upper = word.chars().next().is_some_and(char::is_uppercase);
    let lower = word.to_lowercase();
    let indices: Vec<usize> = lower.char_indices().map(|(i, _)| i).collect();
    // Exigir al menos 2 caracteres en cada mitad para evitar cortes absurdos (`a b`).
    for &split_at in &indices[2..indices.len().saturating_sub(1)] {
        let left = &lower[..split_at];
        let right = &lower[split_at..];
        if right.chars().count() < 2 {
            continue;
        }
        if dict.check(left) && dict.check(right) {
            if starts_upper {
                let mut chars = left.chars();
                let first = chars.next().unwrap_or_default().to_uppercase();
                return Some(format!("{first}{} {right}", chars.as_str()));
            }
            return Some(format!("{left} {right}"));
        }
    }
    None
}

/// `true` si `candidate` coincide con `word` ignorando tildes/mayúsculas (p. ej.
/// `telefono` -> `teléfono`) o está a una sola edición de distancia (inserción, borrado,
/// sustitución o transposición adyacente).
fn is_close_single_word(word: &str, candidate: &str) -> bool {
    if candidate.contains(' ') {
        return false;
    }
    let a: Vec<char> = word.chars().flat_map(char::to_lowercase).collect();
    let b: Vec<char> = candidate.chars().flat_map(char::to_lowercase).collect();
    let strip = |c: char| match c {
        'á' | 'à' | 'â' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        c => c,
    };
    if a.len() == b.len() && a.iter().zip(&b).all(|(&x, &y)| strip(x) == strip(y)) {
        return true;
    }
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut edits) = (0usize, 0usize, 0usize);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
        } else {
            edits += 1;
            if edits > 1 {
                return false;
            }
            if a.len() == b.len() && i + 1 < a.len() && a[i] == b[j + 1] && a[i + 1] == b[j] {
                i += 2;
                j += 2;
            } else if a.len() == b.len() {
                i += 1;
                j += 1;
            } else if a.len() > b.len() {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    edits + (a.len() - i) + (b.len() - j) <= 1
}

fn split_line_ranges(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0usize;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            out.push(start..i);
            start = i + 1;
        }
    }
    out.push(start..text.len());
    out
}

/// Recorre un tramo de texto plano y emite el rango de cada palabra candidata, saltando
/// URLs, correos, rutas e identificadores alfanuméricos o con `_`.
fn scan_plain_slice(slice: &str, mut on_word: impl FnMut(Range<usize>)) {
    let mut i = 0usize;
    let bytes = slice.as_bytes();
    while i < bytes.len() {
        // Saltar espacios.
        if let Some(ch) = slice[i..].chars().next() {
            if ch.is_whitespace() {
                i += ch.len_utf8();
                continue;
            }
        } else {
            break;
        }
        let chunk_start = i;
        while i < bytes.len() {
            let Some(ch) = slice[i..].chars().next() else {
                break;
            };
            if ch.is_whitespace() {
                break;
            }
            i += ch.len_utf8();
        }
        let chunk = &slice[chunk_start..i];
        if looks_like_url_email_or_path(chunk) {
            continue;
        }
        // Dentro del bloque, separar tokens continuos de letras, dígitos, `_` y apóstrofos;
        // si el token contiene dígitos o `_` se ignora entero (`abc123`, `snake_case`).
        let mut t = 0usize;
        while t < chunk.len() {
            let ch = chunk[t..].chars().next().unwrap();
            if !is_token_char(ch) {
                t += ch.len_utf8();
                continue;
            }
            let tok_start = t;
            let mut has_digit_or_underscore = false;
            while t < chunk.len() {
                let c = chunk[t..].chars().next().unwrap();
                if !is_token_char(c) {
                    break;
                }
                if c.is_numeric() || c == '_' {
                    has_digit_or_underscore = true;
                }
                t += c.len_utf8();
            }
            if has_digit_or_underscore {
                continue;
            }
            let trimmed = trim_apostrophes(chunk, tok_start..t);
            if !trimmed.is_empty() {
                on_word((chunk_start + trimmed.start)..(chunk_start + trimmed.end));
            }
        }
    }
}

fn is_token_char(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric() || c == '_' || c == '\'' || c == '’'
}

fn trim_apostrophes(s: &str, mut range: Range<usize>) -> Range<usize> {
    while range.start < range.end {
        let ch = s[range.clone()].chars().next().unwrap();
        if ch == '\'' || ch == '’' {
            range.start += ch.len_utf8();
        } else {
            break;
        }
    }
    while range.start < range.end {
        let ch = s[range.clone()].chars().next_back().unwrap();
        if ch == '\'' || ch == '’' {
            range.end -= ch.len_utf8();
        } else {
            break;
        }
    }
    range
}

fn looks_like_url_email_or_path(chunk: &str) -> bool {
    let trimmed =
        chunk.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | ','));
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || lower.starts_with("www.")
        || lower.contains("://")
        || trimmed.contains('@')
        || trimmed.contains('/')
        || trimmed.contains('\\')
}

fn should_skip_word(word: &str) -> bool {
    let mut len = 0usize;
    let mut cased = 0usize;
    let mut all_upper = true;
    let mut saw_lower = false;
    let mut camel_case = false;
    for c in word.chars() {
        len += 1;
        if len > MAX_WORD_CHARS {
            return true;
        }
        if c.is_uppercase() {
            cased += 1;
            if saw_lower {
                camel_case = true;
            }
        } else if c.is_lowercase() {
            cased += 1;
            all_upper = false;
            saw_lower = true;
        }
    }
    len < 2 || camel_case || (cased >= 2 && all_upper)
}

fn normalize_apostrophe(word: &str) -> String {
    if word.contains(['’', 'ʼ']) {
        word.replace(['’', 'ʼ'], "'")
    } else {
        word.to_string()
    }
}

pub fn normalize_key(word: &str) -> String {
    normalize_apostrophe(word).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_both_dictionaries_and_checks_spanish_and_english() {
        let ignored = IgnoredWords::new();
        let text = "Título\n\
            Hola mundo, today I am writing una nota.\n\
            Aquí escribo unapalabra y no la corrigue.\n\
            Also I recieve teh message, don’t worry.\n\
            Siglas PDF, HTML, macOS, snake_case, v2 y https://ejemplo.com/xzy no cuentan.\n\
            Código `noexiste_xyz` y enlace [corrigue](https://noexiste.example/abc).\n\
            ```rust\n\
            let noexiste = 1;\n\
            ```\n";

        let errs = check_document(text, SpellLang::Both, &ignored);
        let words: Vec<&str> = errs.iter().map(|r| &text[r.clone()]).collect();
        assert_eq!(
            words,
            vec!["unapalabra", "corrigue", "recieve", "teh", "corrigue"]
        );

        // Solo español marca palabras inglesas; solo inglés marca palabras españolas.
        let es_only: Vec<&str> =
            check_document("Hola\ntoday corrigue", SpellLang::Spanish, &ignored)
                .into_iter()
                .map(|r| &"Hola\ntoday corrigue"[r])
                .collect();
        assert_eq!(es_only, vec!["today", "corrigue"]);

        let en_only: Vec<&str> =
            check_document("Hello\nmañana recieve", SpellLang::English, &ignored)
                .into_iter()
                .map(|r| &"Hello\nmañana recieve"[r])
                .collect();
        assert_eq!(en_only, vec!["mañana", "recieve"]);

        assert!(check_document(text, SpellLang::Off, &ignored).is_empty());
    }

    #[test]
    fn suggests_corrections_and_word_splits() {
        let s1: Vec<String> = suggest(SpellLang::Both, "corrigue", 6)
            .into_iter()
            .map(|z| z.to_string())
            .collect();
        assert!(s1.iter().any(|s| s == "corrige"), "sugerencias: {s1:?}");

        let s2: Vec<String> = suggest(SpellLang::Both, "unapalabra", 6)
            .into_iter()
            .map(|z| z.to_string())
            .collect();
        assert!(s2.iter().any(|s| s == "una palabra"), "sugerencias: {s2:?}");

        let s3: Vec<String> = suggest(SpellLang::Both, "recieve", 6)
            .into_iter()
            .map(|z| z.to_string())
            .collect();
        assert!(s3.iter().any(|s| s == "receive"), "sugerencias: {s3:?}");

        let s4: Vec<String> = suggest(SpellLang::Spanish, "telefono", 6)
            .into_iter()
            .map(|z| z.to_string())
            .collect();
        assert_eq!(s4.first().map(String::as_str), Some("teléfono"), "{s4:?}");
    }

    #[test]
    fn ignored_words_suppress_errors_case_insensitively() {
        let ignored = IgnoredWords::new();
        let text = "Nota\nUsamos Pipais y pipais.";
        assert_eq!(check_document(text, SpellLang::Both, &ignored).len(), 2);
        ignored.ignore("Pipais");
        assert!(check_document(text, SpellLang::Both, &ignored).is_empty());
    }

    #[test]
    fn lang_preference_roundtrips() {
        let dir = std::env::temp_dir().join(format!("notes-ortografia-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = settings_path(&dir);
        for lang in SpellLang::ALL {
            lang.save(&path).unwrap();
            assert_eq!(SpellLang::load(&path), lang);
        }
        std::fs::write(&path, "fr").unwrap();
        assert_eq!(SpellLang::load(&path), SpellLang::Both);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

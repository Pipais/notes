//! Medidor de fuerza de la contraseña al crear un baúl o al cambiarla.
//!
//! Todo depende de la contraseña: quien copie el archivo del baúl puede probar contraseñas
//! sin límite en su propio equipo, frenado solo por Argon2. El medidor avisa si es débil,
//! pero no impide usarla.
//!
//! La estimación es de zxcvbn (Dropbox): reconoce contraseñas filtradas comunes, palabras,
//! nombres, fechas, filas del teclado, secuencias y repeticiones, y calcula cuántos
//! intentos harían falta para adivinarla. Sus diccionarios están casi todos en inglés, así
//! que se le añaden, por este orden: el nombre del baúl, una lista corta de palabras en
//! español típicas de contraseñas y las palabras más usadas en español (de Google Books;
//! ver `dictionaries/LICENSE-frecuentes-es.txt`). zxcvbn cuenta que un atacante prueba
//! primero las primeras de la lista: una palabra muy usada vale pocos intentos.
//!
//! Los niveles los fijamos nosotros a partir de esos intentos, pensando en un atacante con
//! el archivo y muchas GPU: unos 10.000 intentos por segundo contra Argon2 (64 MiB, 3
//! pasadas). Así, 10⁸ intentos son unas 3 horas; 10¹⁰, unos 12 días; 10¹², unos 3 años; y
//! 10¹⁴, siglos.
//!
//! Todo ocurre en memoria. zxcvbn hace copias internas de la contraseña que no se borran
//! al terminar, como las que ya guarda el campo de texto; la defensa es que nadie más
//! pueda leer la memoria de la app (ver hardening.rs).

use std::collections::HashSet;
use std::sync::LazyLock;

use notes_core::Zeroizing;
use zxcvbn::feedback::{Suggestion, Warning};
use zxcvbn::matching::patterns::MatchPattern;

/// zxcvbn se vuelve lento con textos muy largos. Pasado este tamaño solo se mide el
/// principio, lo que puede subestimar la fuerza pero nunca la exagera.
const MAX_CHARS: usize = 100;

/// Palabras que zxcvbn no conoce (sus diccionarios son en inglés) y que se usan mucho en
/// contraseñas en español.
const SPANISH_WORDS: &[&str] = &[
    "contraseña",
    "contrasena",
    "clave",
    "secreto",
    "notas",
    "nota",
    "baul",
    "baúl",
    "hola",
    "holamundo",
    "amor",
    "teamo",
    "tequiero",
    "españa",
    "espana",
    "madrid",
    "barcelona",
    "mexico",
    "argentina",
    "princesa",
    "familia",
    "futbol",
    "realmadrid",
    "barca",
    "dios",
    "jesus",
    "maria",
    "usuario",
    "entrar",
    "acceso",
    "qwerty",
];

/// Separadores típicos entre las palabras de una frase ("gato azul mesa", "gato-azul").
fn is_separator(c: char) -> bool {
    c.is_whitespace() || "-_.,;:+/".contains(c)
}

/// Intentos que añaden los separadores de una frase hecha de palabras: un atacante prueba
/// unos pocos (espacio, guion, punto, ninguno…). zxcvbn cuenta cada separador como un
/// carácter suelto al azar y valora de más esas frases.
const SEPARATOR_GUESSES_LOG10: f64 = 1.0;

/// Las palabras más usadas en español, de la más a la menos frecuente, una por línea
/// (generada con `scripts/palabras-frecuentes.py`).
const FREQUENT_WORDS: &str = include_str!("../dictionaries/frecuentes-es.txt");

/// El diccionario español completo, sin repetidas: primero `SPANISH_WORDS` y luego las
/// frecuentes. Cada palabra con tilde, diéresis o eñe va seguida de su versión sin ellas
/// ("cántaro", "cantaro"), que es como muchos la teclean.
static DICTIONARY: LazyLock<Vec<String>> = LazyLock::new(|| {
    let mut seen = HashSet::new();
    let mut words = Vec::new();
    for word in SPANISH_WORDS
        .iter()
        .copied()
        .chain(FREQUENT_WORDS.lines().map(str::trim))
        .filter(|w| !w.is_empty())
    {
        let plain = without_accents(word);
        for w in [word.to_lowercase(), plain] {
            if seen.insert(w.clone()) {
                words.push(w);
            }
        }
    }
    words
});

/// La palabra sin tildes, diéresis ni eñes, en minúsculas.
fn without_accents(word: &str) -> String {
    word.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' => 'a',
            'é' => 'e',
            'í' => 'i',
            'ó' => 'o',
            'ú' | 'ü' => 'u',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    VeryWeak,
    Weak,
    Fair,
    Good,
    Strong,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::VeryWeak => "Muy débil",
            Level::Weak => "Débil",
            Level::Fair => "Mejorable",
            Level::Good => "Buena",
            Level::Strong => "Muy buena",
        }
    }

    /// Tramos llenos de la barra, de 4.
    pub fn bars(self) -> usize {
        match self {
            Level::VeryWeak | Level::Weak => 1,
            Level::Fair => 2,
            Level::Good => 3,
            Level::Strong => 4,
        }
    }

    fn from_guesses_log10(log10: f64) -> Self {
        match log10 {
            x if x < 6.0 => Level::VeryWeak,
            x if x < 8.0 => Level::Weak,
            x if x < 10.0 => Level::Fair,
            x if x < 12.0 => Level::Good,
            _ => Level::Strong,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Strength {
    pub level: Level,
    /// Qué falla y cómo mejorarla; solo si no es buena.
    pub hint: Option<String>,
}

/// Mide la contraseña. `context` son palabras que un atacante podría probar primero (el
/// nombre del baúl). `None` si está vacía.
pub fn measure(password: &str, context: &[&str]) -> Option<Strength> {
    if password.is_empty() {
        return None;
    }
    let password = match password.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => &password[..end],
        None => password,
    };
    // zxcvbn da a cada palabra el puesto en que aparece (si se repite, el último): el
    // nombre del baúl va primero y no se repite más abajo.
    let context: Vec<String> = context
        .iter()
        .map(|w| w.trim().to_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let mut inputs: Vec<&str> = Vec::with_capacity(context.len() + DICTIONARY.len());
    inputs.extend(context.iter().map(String::as_str));
    inputs.extend(
        DICTIONARY
            .iter()
            .map(String::as_str)
            .filter(|w| !context.iter().any(|c| c == w)),
    );
    let mut entropy = zxcvbn::zxcvbn(password, &inputs);
    let mut guesses_log10 = entropy.guesses_log10();
    // Si sin los separadores todo son palabras, fechas o patrones que zxcvbn reconoce (nada
    // al azar), se mide también así y vale la estimación más baja. Con algo al azar no:
    // quitar los separadores de "k7-Qp_9z" la haría parecer más débil de lo que es.
    let joined = Zeroizing::new(
        password
            .chars()
            .filter(|&c| !is_separator(c))
            .collect::<String>(),
    );
    if !joined.is_empty() && joined.len() < password.len() {
        let without = zxcvbn::zxcvbn(&joined, &inputs);
        let recognized = without
            .sequence()
            .iter()
            .all(|m| !matches!(m.pattern, MatchPattern::BruteForce));
        let log10 = without.guesses_log10() + SEPARATOR_GUESSES_LOG10;
        if recognized && log10 < guesses_log10 {
            guesses_log10 = log10;
            entropy = without;
        }
    }
    let level = Level::from_guesses_log10(guesses_log10);

    let hint = (level < Level::Good).then(|| {
        let feedback = entropy.feedback();
        // zxcvbn solo avisa de una palabra suelta si es de su diccionario inglés.
        let sole_word = matches!(
            entropy.sequence(),
            [m] if matches!(m.pattern, MatchPattern::Dictionary(_))
        );
        let warning = feedback
            .and_then(|f| f.warning())
            .map(warning_text)
            .or(sole_word.then_some("Una palabra sola se adivina fácil."));
        let suggestion = feedback
            .and_then(|f| f.suggestions().first().copied())
            .map(suggestion_text)
            .unwrap_or("Alárgala con más palabras poco comunes.");
        match warning {
            Some(w) => format!("{w} {suggestion}"),
            None => suggestion.to_string(),
        }
    });
    Some(Strength { level, hint })
}

fn warning_text(w: Warning) -> &'static str {
    match w {
        Warning::StraightRowsOfKeysAreEasyToGuess => "Las filas del teclado se adivinan fácil.",
        Warning::ShortKeyboardPatternsAreEasyToGuess => {
            "Los dibujos cortos en el teclado se adivinan fácil."
        }
        Warning::RepeatsLikeAaaAreEasyToGuess => "Las repeticiones como «aaa» se adivinan fácil.",
        Warning::RepeatsLikeAbcAbcAreOnlySlightlyHarderToGuess => {
            "Repetir un trozo («abcabc») apenas cuesta más de adivinar que el trozo solo."
        }
        Warning::ThisIsATop10Password | Warning::ThisIsATop100Password => {
            "Es de las contraseñas más usadas."
        }
        Warning::ThisIsACommonPassword => "Es una contraseña muy común.",
        Warning::ThisIsSimilarToACommonlyUsedPassword => "Se parece a una contraseña muy usada.",
        Warning::SequencesLikeAbcAreEasyToGuess => {
            "Las secuencias como «abc» o «6543» se adivinan fácil."
        }
        Warning::RecentYearsAreEasyToGuess => "Los años recientes se adivinan fácil.",
        Warning::AWordByItselfIsEasyToGuess => "Una palabra sola se adivina fácil.",
        Warning::DatesAreOftenEasyToGuess => "Las fechas se adivinan fácil.",
        Warning::NamesAndSurnamesByThemselvesAreEasyToGuess
        | Warning::CommonNamesAndSurnamesAreEasyToGuess => {
            "Los nombres y apellidos se adivinan fácil."
        }
    }
}

fn suggestion_text(s: Suggestion) -> &'static str {
    match s {
        Suggestion::UseAFewWordsAvoidCommonPhrases => {
            "Usa varias palabras que no formen una frase hecha."
        }
        Suggestion::NoNeedForSymbolsDigitsOrUppercaseLetters => {
            "No hacen falta símbolos, números ni mayúsculas: basta con más palabras."
        }
        Suggestion::AddAnotherWordOrTwo => "Añade una o dos palabras más, mejor poco comunes.",
        Suggestion::CapitalizationDoesntHelpVeryMuch => "Poner mayúsculas apenas ayuda.",
        Suggestion::AllUppercaseIsAlmostAsEasyToGuessAsAllLowercase => {
            "Todo en mayúsculas es casi igual de fácil que todo en minúsculas."
        }
        Suggestion::ReversedWordsArentMuchHarderToGuess => {
            "Escribir una palabra al revés apenas la hace más difícil."
        }
        Suggestion::PredictableSubstitutionsDontHelpVeryMuch => {
            "Cambios previsibles como «@» por «a» apenas ayudan."
        }
        Suggestion::UseALongerKeyboardPatternWithMoreTurns => "Evita los dibujos en el teclado.",
        Suggestion::AvoidRepeatedWordsAndCharacters => "Evita repetir palabras y caracteres.",
        Suggestion::AvoidSequences => "Evita las secuencias.",
        Suggestion::AvoidRecentYears => "Evita los años recientes.",
        Suggestion::AvoidYearsThatAreAssociatedWithYou => {
            "Evita los años que tengan que ver contigo."
        }
        Suggestion::AvoidDatesAndYearsThatAreAssociatedWithYou => {
            "Evita las fechas y años que tengan que ver contigo."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(p: &str) -> Level {
        measure(p, &["Trabajo"]).unwrap().level
    }

    #[test]
    fn empty_is_not_measured() {
        assert_eq!(measure("", &[]), None);
    }

    #[test]
    fn common_passwords_are_weak() {
        for p in [
            "password1",
            "contraseña",
            "qwertyuiop",
            "1234567890",
            "Trabajo2024",
        ] {
            let s = measure(p, &["Trabajo"]).unwrap();
            assert!(s.level <= Level::Weak, "{p}: {:?}", s.level);
            assert!(s.hint.is_some(), "{p}");
        }
    }

    #[test]
    fn several_uncommon_words_are_strong() {
        assert_eq!(level("tortuga cántaro relámpago brújula"), Level::Strong);
        assert!(
            measure("tortuga cántaro relámpago brújula", &[])
                .unwrap()
                .hint
                .is_none()
        );
    }

    #[test]
    fn spanish_dictionary_loads_with_and_without_accents() {
        assert!(DICTIONARY.len() > 30_000);
        for w in [
            "gato",
            "cántaro",
            "cantaro",
            "españa",
            "espana",
            "contraseña",
        ] {
            assert!(DICTIONARY.iter().any(|d| d == w), "{w}");
        }
        let unique: HashSet<&String> = DICTIONARY.iter().collect();
        assert_eq!(unique.len(), DICTIONARY.len());
    }

    #[test]
    fn common_spanish_phrases_are_not_strong() {
        // Antes del diccionario español, las tres salían "Muy buena".
        assert_eq!(level("gato azul mesa"), Level::Good);
        assert_eq!(level("gato-azul-mesa"), Level::Good);
        assert_eq!(level("casa perro amor"), Level::Fair);
        assert!(measure("casa perro amor", &[]).unwrap().hint.is_some());
    }

    #[test]
    fn a_spanish_word_alone_is_very_weak_with_or_without_accent() {
        for p in ["camión", "camion"] {
            let s = measure(p, &[]).unwrap();
            assert_eq!(s.level, Level::VeryWeak, "{p}");
            assert!(s.hint.unwrap().starts_with("Una palabra sola"), "{p}");
        }
    }

    #[test]
    fn separators_in_random_passwords_still_count() {
        // Sin los separadores quedaría "k7Qp9zLm4", más corta: no se mide así.
        assert_eq!(level("k7-Qp_9z.Lm4"), Level::Strong);
    }

    #[test]
    fn four_common_spanish_words_are_strong() {
        assert_eq!(level("gato azul mesa perro"), Level::Strong);
    }

    #[test]
    fn long_input_is_cut_without_panicking() {
        let long = "ñ".repeat(10_000);
        assert!(measure(&long, &[]).is_some());
    }
}

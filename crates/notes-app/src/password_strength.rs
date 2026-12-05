//! Medidor de fuerza de la contraseña al crear un baúl o al cambiarla.
//!
//! Todo depende de la contraseña: quien copie el archivo del baúl puede probar contraseñas
//! sin límite en su propio equipo, frenado solo por Argon2. El medidor avisa si es débil,
//! pero no impide usarla.
//!
//! La estimación es de zxcvbn (Dropbox): reconoce contraseñas filtradas comunes, palabras,
//! nombres, fechas, filas del teclado, secuencias y repeticiones, y calcula cuántos
//! intentos harían falta para adivinarla. Sus diccionarios están casi todos en inglés, así
//! que se le añade una lista corta de palabras en español típicas de contraseñas y el
//! nombre del baúl.
//!
//! Los niveles los fijamos nosotros a partir de esos intentos, pensando en un atacante con
//! el archivo y muchas GPU: unos 10.000 intentos por segundo contra Argon2 (64 MiB, 3
//! pasadas). Así, 10⁸ intentos son unas 3 horas; 10¹⁰, unos 12 días; 10¹², unos 3 años; y
//! 10¹⁴, siglos.
//!
//! Todo ocurre en memoria. zxcvbn hace copias internas de la contraseña que no se borran
//! al terminar, como las que ya guarda el campo de texto; la defensa es que nadie más
//! pueda leer la memoria de la app (ver hardening.rs).

use zxcvbn::feedback::{Suggestion, Warning};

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
    let mut inputs: Vec<&str> = SPANISH_WORDS.to_vec();
    inputs.extend(context.iter().copied().filter(|w| !w.is_empty()));
    let entropy = zxcvbn::zxcvbn(password, &inputs);
    let level = Level::from_guesses_log10(entropy.guesses_log10());

    let hint = (level < Level::Good).then(|| {
        let feedback = entropy.feedback();
        let warning = feedback.and_then(|f| f.warning()).map(warning_text);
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
    fn long_input_is_cut_without_panicking() {
        let long = "ñ".repeat(10_000);
        assert!(measure(&long, &[]).is_some());
    }
}

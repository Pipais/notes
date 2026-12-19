//! Idioma de la interfaz: español (de fábrica) o inglés.
//!
//! La preferencia se guarda en el archivo `idioma` junto al baúl. Solo contiene una
//! palabra fija (`es` o `en`), nada de las notas, así que puede ir sin cifrar (como
//! `apariencia`).
//!
//! Los textos van en el código por parejas, `tr("español", "English")`, para que cada
//! traducción esté junto a su original y no se quede atrás al cambiarlo. Los mensajes
//! que se guardan para enseñarlos más tarde (los avisos) van en un [`Text`], con los dos
//! idiomas, para que cambien en cuanto se cambia el idioma.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

use gpui_kit::SharedString;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    Spanish,
    English,
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

impl Language {
    pub const ALL: [Language; 2] = [Self::Spanish, Self::English];

    /// Cada idioma con su propio nombre, para encontrarlo sin entender el otro.
    pub fn label(self) -> &'static str {
        match self {
            Self::Spanish => "Español",
            Self::English => "English",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Spanish => "es",
            Self::English => "en",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.key() == s.trim())
    }

    /// Lee la preferencia; si no hay o no se entiende, español.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| Self::parse(&s))
            .unwrap_or_default()
    }

    pub fn save(self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.key())
    }
}

/// El archivo de preferencia de idioma va en la carpeta de los baúles.
pub fn settings_path(vault_dir: &Path) -> PathBuf {
    vault_dir.join("idioma")
}

/// El idioma de la interfaz en este momento.
pub fn current() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::English,
        _ => Language::Spanish,
    }
}

pub fn set(language: Language) {
    CURRENT.store(language as u8, Ordering::Relaxed);
}

/// El texto en el idioma de la interfaz.
pub fn tr(es: &'static str, en: &'static str) -> &'static str {
    match current() {
        Language::Spanish => es,
        Language::English => en,
    }
}

/// `format!` en el idioma de la interfaz: `trf!("hace {n} min", "{n} min ago")`.
#[macro_export]
macro_rules! trf {
    ($es:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        match $crate::i18n::current() {
            $crate::i18n::Language::Spanish => format!($es $(, $arg)*),
            $crate::i18n::Language::English => format!($en $(, $arg)*),
        }
    };
}

/// Un texto en los dos idiomas que se guarda para enseñarlo más tarde: se pinta en el
/// idioma de ese momento.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    es: SharedString,
    en: SharedString,
}

impl Text {
    pub fn new(es: impl Into<SharedString>, en: impl Into<SharedString>) -> Self {
        Self {
            es: es.into(),
            en: en.into(),
        }
    }

    /// «prefijo» + el texto, en cada idioma.
    pub fn after(es: &str, en: &str, rest: &Text) -> Self {
        Self::new(format!("{es}{}", rest.es), format!("{en}{}", rest.en))
    }

    pub fn get(&self) -> SharedString {
        match current() {
            Language::Spanish => self.es.clone(),
            Language::English => self.en.clone(),
        }
    }
}

/// Un [`Text`] con `format!` en cada idioma: `text!("falló: {e}", "failed: {e}")`.
#[macro_export]
macro_rules! text {
    ($es:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        $crate::i18n::Text::new(format!($es $(, $arg)*), format!($en $(, $arg)*))
    };
}

/// Los errores del baúl en el idioma de la interfaz (`notes-core` los escribe en español).
pub fn vault_error(e: &notes_core::Error) -> String {
    use notes_core::Error;
    if current() == Language::Spanish {
        return e.to_string();
    }
    match e {
        Error::Io(e) => format!("I/O error: {e}"),
        Error::NotAVault => "the file is not a notes vault".into(),
        Error::UnsupportedVersion(v) => format!("unsupported vault version: {v}"),
        Error::InvalidKdfParams => "invalid key derivation parameters".into(),
        Error::WrongPasswordOrCorrupted => "wrong password or damaged vault".into(),
        Error::Malformed => "malformed vault contents".into(),
        Error::EmptyPassword => "the password cannot be empty".into(),
        Error::NoteNotFound => "note not found".into(),
        Error::FolderNotFound => "folder not found".into(),
        Error::FolderInsideItself => {
            "a folder cannot go inside itself or one of its subfolders".into()
        }
        Error::AttachmentNotFound => "attachment not found".into(),
        Error::AttachmentTooLarge => "the attachment is too large".into(),
        Error::Rng => "could not get random bytes from the system".into(),
        Error::OldBackupRemains(e) => format!(
            "the password was changed, but a .bak copy that opens with the old one remains \
             ({e})"
        ),
        Error::AlreadyOpen => "the vault is already open in another window".into(),
        _ => e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("notes-idioma-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = settings_path(&dir);
        assert_eq!(Language::load(&path), Language::Spanish);
        for l in Language::ALL {
            l.save(&path).unwrap();
            assert_eq!(Language::load(&path), l);
        }
        std::fs::write(&path, "fr").unwrap();
        assert_eq!(Language::load(&path), Language::Spanish);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn text_keeps_both_languages() {
        let n = 3;
        let t = text!("hace {n} min", "{n} min ago");
        assert_eq!(t, Text::new("hace 3 min", "3 min ago"));
    }
}

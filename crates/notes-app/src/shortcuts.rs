//! Atajos de teclado, que se pueden cambiar en Ajustes → Atajos de teclado.
//!
//! Se atienden antes que los campos de texto (ver `NotesApp::new`), así funcionan también
//! mientras se escribe en una nota. Por eso cada atajo tiene que llevar un modificador
//! (⌘, ⌃ o ⌥ en macOS; Ctrl, Alt o Super en Linux y Windows): sin ellos, una tecla normal
//! dejaría de escribirse.
//!
//! Se guardan en el archivo `atajos`, junto a los baúles, una línea por orden
//! (`nueva-nota=cmd-n` en macOS, `nueva-nota=ctrl-n` en Linux y Windows). No va cifrado ni
//! dentro del baúl: son los mismos para todos los baúles y no dan acceso a nada. Si otro
//! programa lo editara, como mucho cambiaría qué tecla hace qué (por ejemplo, que una
//! combinación mande la nota a la papelera, de donde se recupera). Las teclas sintéticas se
//! ignoran igualmente (ver synthetic_input.rs).

use std::path::{Path, PathBuf};

use gpui_kit::Keystroke;

use crate::i18n::tr;

/// Modificadores válidos, en el estilo del sistema actual, para los avisos de la interfaz.
pub fn modifier_names() -> &'static str {
    if cfg!(target_os = "macos") {
        tr("⌘, ⌃ o ⌥", "⌘, ⌃ or ⌥")
    } else {
        tr("Ctrl, Alt o Super", "Ctrl, Alt or Super")
    }
}

/// Nombre de la tecla para dejar una orden sin atajo en el panel de atajos.
pub fn clear_key_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌫"
    } else {
        tr("Retroceso", "Backspace")
    }
}

/// Lo que se puede hacer con un atajo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    SearchAll,
    NewNote,
    NewFolder,
    PreviousNote,
    NextNote,
    FindInNote,
    DeleteNote,
    ToggleSidebar,
    Lock,
    /// Abre la nota rápida desde cualquier app (ver global_hotkey.rs). Solo en macOS.
    QuickNote,
}

impl Command {
    pub const ALL: [Command; 10] = [
        Command::SearchAll,
        Command::NewNote,
        Command::NewFolder,
        Command::PreviousNote,
        Command::NextNote,
        Command::FindInNote,
        Command::DeleteNote,
        Command::ToggleSidebar,
        Command::Lock,
        Command::QuickNote,
    ];

    /// Si esta orden existe en este sistema (la nota rápida necesita un atajo global).
    pub fn available(self) -> bool {
        self != Command::QuickNote || crate::global_hotkey::GlobalHotkey::supported()
    }

    pub fn label(self) -> &'static str {
        match self {
            Command::SearchAll => tr("Buscar en todas las notas", "Search all notes"),
            Command::NewNote => tr("Nueva nota", "New note"),
            Command::NewFolder => tr("Nueva carpeta", "New folder"),
            Command::PreviousNote => tr("Nota de arriba", "Previous note"),
            Command::NextNote => tr("Nota de abajo", "Next note"),
            Command::FindInNote => tr("Buscar en la nota", "Find in note"),
            Command::DeleteNote => tr("Mandar la nota a la papelera", "Move the note to the trash"),
            Command::ToggleSidebar => tr(
                "Mostrar u ocultar la barra lateral",
                "Show or hide the sidebar",
            ),
            Command::Lock => tr("Bloquear", "Lock"),
            Command::QuickNote => tr(
                "Nota rápida, desde cualquier app",
                "Quick note, from any app",
            ),
        }
    }

    /// Nombre en el archivo `atajos`.
    fn key(self) -> &'static str {
        match self {
            Command::SearchAll => "buscar-en-todas",
            Command::NewNote => "nueva-nota",
            Command::NewFolder => "nueva-carpeta",
            Command::PreviousNote => "nota-anterior",
            Command::NextNote => "nota-siguiente",
            Command::FindInNote => "buscar-en-la-nota",
            Command::DeleteNote => "eliminar-nota",
            Command::ToggleSidebar => "barra-lateral",
            Command::Lock => "bloquear",
            Command::QuickNote => "nota-rapida",
        }
    }

    /// Atajo de fábrica en forma textual, parametrizado por plataforma para poder probarlo.
    fn default_spec(self, macos: bool) -> &'static str {
        if macos {
            match self {
                Command::SearchAll => "cmd-shift-f",
                Command::NewNote => "cmd-n",
                Command::NewFolder => "cmd-shift-n",
                // fn + ⌃ + ↑ / ↓ en un teclado de Mac.
                Command::PreviousNote => "ctrl-pageup",
                Command::NextNote => "ctrl-pagedown",
                Command::FindInNote => "cmd-f",
                // Mandar a la papelera es ⌘⇧⌫ y no ⌘⌫: mientras se escribe, ⌘⌫ borra
                // hasta el principio de la línea.
                Command::DeleteNote => "cmd-shift-backspace",
                // El de macOS para la barra lateral (Finder, Mail). ⌘\ no sirve: en un
                // teclado español la barra invertida ya lleva ⌥.
                Command::ToggleSidebar => "cmd-ctrl-s",
                Command::Lock => "cmd-l",
                // ⌃⌥N: no lo usa macOS ni las apps habituales, y en un teclado español
                // la N no lleva ⌥ para escribir nada.
                Command::QuickNote => "ctrl-alt-n",
            }
        } else {
            match self {
                Command::SearchAll => "ctrl-shift-f",
                Command::NewNote => "ctrl-n",
                Command::NewFolder => "ctrl-shift-n",
                Command::PreviousNote => "ctrl-pageup",
                Command::NextNote => "ctrl-pagedown",
                Command::FindInNote => "ctrl-f",
                // Ctrl+Retroceso borra la palabra anterior mientras se escribe.
                Command::DeleteNote => "ctrl-shift-backspace",
                // Convención habitual en Linux/Windows y sin AltGr en teclado español.
                Command::ToggleSidebar => "ctrl-b",
                Command::Lock => "ctrl-l",
                Command::QuickNote => "ctrl-alt-n",
            }
        }
    }

    /// Atajo de fábrica para el sistema actual.
    fn default_shortcut(self) -> Shortcut {
        Shortcut::parse(self.default_spec(cfg!(target_os = "macos")))
            .expect("los atajos de fábrica son válidos")
    }
}

/// Una combinación de teclas con al menos ⌘/Super, Ctrl o Alt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    cmd: bool,
    ctrl: bool,
    alt: bool,
    shift: bool,
    /// Nombre de la tecla como lo da GPUI, en minúsculas (`n`, `pageup`, `\`).
    key: String,
}

impl Shortcut {
    /// Lee `cmd-shift-n`, `ctrl-shift-f` o `super-l`. Falla si no lleva modificador
    /// principal (⌘/Super, Ctrl o Alt) o si falta la tecla.
    fn parse(s: &str) -> Option<Self> {
        let mut shortcut = Shortcut {
            cmd: false,
            ctrl: false,
            alt: false,
            shift: false,
            key: String::new(),
        };
        // La tecla puede ser `-`: se separa por el último guion que no sea el final.
        let (mods, key) = match s.strip_suffix("--") {
            Some(rest) => (rest, "-"),
            None => s.rsplit_once('-').unwrap_or(("", s)),
        };
        for m in mods.split('-').filter(|m| !m.is_empty()) {
            match m.to_ascii_lowercase().as_str() {
                "cmd" | "super" | "win" => shortcut.cmd = true,
                "ctrl" => shortcut.ctrl = true,
                "alt" => shortcut.alt = true,
                "shift" => shortcut.shift = true,
                _ => return None,
            }
        }
        shortcut.key = key.to_lowercase();
        shortcut.is_valid().then_some(shortcut)
    }

    fn is_valid(&self) -> bool {
        (self.cmd || self.ctrl || self.alt)
            && !self.key.is_empty()
            && !matches!(
                self.key.as_str(),
                "cmd"
                    | "ctrl"
                    | "control"
                    | "alt"
                    | "shift"
                    | "super"
                    | "win"
                    | "platform"
                    | "meta"
                    | "fn"
                    | "function"
                    | "capslock"
            )
    }

    /// La combinación de una pulsación, si sirve como atajo.
    pub fn from_keystroke(k: &Keystroke) -> Option<Self> {
        let shortcut = Shortcut {
            cmd: k.modifiers.platform,
            ctrl: k.modifiers.control,
            alt: k.modifiers.alt,
            shift: k.modifiers.shift,
            key: k.key.to_lowercase(),
        };
        shortcut.is_valid().then_some(shortcut)
    }

    fn unparse(&self) -> String {
        let platform_mod = if cfg!(target_os = "macos") {
            "cmd-"
        } else {
            "super-"
        };
        let mut s = String::new();
        for (on, name) in [
            (self.cmd, platform_mod),
            (self.ctrl, "ctrl-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
        ] {
            if on {
                s.push_str(name);
            }
        }
        s.push_str(&self.key);
        s
    }

    /// Para mostrar, al estilo del sistema: `⌃⇧⌘N` en macOS, `Ctrl+Mayús+N` en Linux/Windows.
    pub fn display(&self) -> String {
        if cfg!(target_os = "macos") {
            self.display_macos()
        } else {
            self.display_standard()
        }
    }

    /// Formato de macOS: `⌃⇧⌘N`, `fn⌃↑`.
    fn display_macos(&self) -> String {
        let mut s = String::new();
        // fn + flecha es lo que se pulsa en un Mac para Re Pág / Av Pág / Inicio / Fin.
        let (fn_key, key) = match self.key.as_str() {
            "pageup" => (true, "↑".to_string()),
            "pagedown" => (true, "↓".to_string()),
            "home" => (true, "←".to_string()),
            "end" => (true, "→".to_string()),
            "up" => (false, "↑".into()),
            "down" => (false, "↓".into()),
            "left" => (false, "←".into()),
            "right" => (false, "→".into()),
            "backspace" => (false, "⌫".into()),
            "delete" => (false, "⌦".into()),
            "enter" => (false, "↩".into()),
            "escape" => (false, "⎋".into()),
            "tab" => (false, "⇥".into()),
            "space" => (false, tr("Espacio", "Space").into()),
            k => (false, k.to_uppercase()),
        };
        if fn_key {
            s.push_str("fn");
        }
        for (on, symbol) in [
            (self.ctrl, "⌃"),
            (self.alt, "⌥"),
            (self.shift, "⇧"),
            (self.cmd, "⌘"),
        ] {
            if on {
                s.push_str(symbol);
            }
        }
        s.push_str(&key);
        s
    }

    /// Formato de Linux y Windows: `Ctrl+Mayús+F`, `Ctrl+RePág`, `Alt+N`, `Super+L` (en
    /// inglés, `Ctrl+Shift+F`, `Ctrl+PgUp`).
    fn display_standard(&self) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(5);
        for (on, label) in [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.cmd, "Super"),
            (self.shift, tr("Mayús", "Shift")),
        ] {
            if on {
                parts.push(label.to_string());
            }
        }
        let key = match self.key.as_str() {
            "pageup" => tr("RePág", "PgUp").to_string(),
            "pagedown" => tr("AvPág", "PgDn").to_string(),
            "home" => tr("Inicio", "Home").to_string(),
            "end" => tr("Fin", "End").to_string(),
            "up" => "↑".to_string(),
            "down" => "↓".to_string(),
            "left" => "←".to_string(),
            "right" => "→".to_string(),
            "backspace" => tr("Retroceso", "Backspace").to_string(),
            "delete" => tr("Supr", "Del").to_string(),
            "enter" => tr("Intro", "Enter").to_string(),
            "escape" => "Esc".to_string(),
            "tab" => "Tab".to_string(),
            "space" => tr("Espacio", "Space").to_string(),
            "insert" => "Insert".to_string(),
            k => k.to_uppercase(),
        };
        parts.push(key);
        parts.join("+")
    }

    /// Nombre de la tecla como lo da GPUI, en minúsculas.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Modificadores: ⌘/Super, Ctrl, Alt y Mayús.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn modifiers(&self) -> (bool, bool, bool, bool) {
        (self.cmd, self.ctrl, self.alt, self.shift)
    }

    /// Si la pulsación es esta combinación. La tecla fn no cuenta: solo cambia qué tecla
    /// llega (fn + ↑ llega como Re Pág).
    fn matches(&self, k: &Keystroke) -> bool {
        Shortcut::from_keystroke(k).is_some_and(|other| &other == self)
    }
}

/// Los atajos de cada orden. Una orden puede quedarse sin atajo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcuts {
    bindings: Vec<(Command, Option<Shortcut>)>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            bindings: Command::ALL
                .iter()
                .map(|&c| (c, Some(c.default_shortcut())))
                .collect(),
        }
    }
}

impl Shortcuts {
    /// Archivo de los atajos en la carpeta de los baúles.
    pub fn path(vault_dir: &Path) -> PathBuf {
        vault_dir.join("atajos")
    }

    /// Lee los atajos; lo que falte o no se entienda queda como de fábrica.
    pub fn load(path: &Path) -> Self {
        let mut shortcuts = Self::default();
        let Ok(text) = std::fs::read_to_string(path) else {
            return shortcuts;
        };
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let Some(command) = Command::ALL.into_iter().find(|c| c.key() == name.trim()) else {
                continue;
            };
            let value = value.trim();
            if value.is_empty() {
                shortcuts.set(command, None);
            } else if let Some(shortcut) = Shortcut::parse(value) {
                shortcuts.set(command, Some(shortcut));
            }
        }
        shortcuts
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let mut text = String::new();
        for (command, shortcut) in &self.bindings {
            text.push_str(command.key());
            text.push('=');
            if let Some(s) = shortcut {
                text.push_str(&s.unparse());
            }
            text.push('\n');
        }
        std::fs::write(path, text)
    }

    pub fn get(&self, command: Command) -> Option<&Shortcut> {
        self.bindings
            .iter()
            .find(|(c, _)| *c == command)
            .and_then(|(_, s)| s.as_ref())
    }

    /// Cambia el atajo de una orden. Si otra orden tenía esa combinación, se la quita y
    /// la devuelve, para avisar.
    pub fn set(&mut self, command: Command, shortcut: Option<Shortcut>) -> Option<Command> {
        let mut taken_from = None;
        if let Some(new) = &shortcut {
            for (c, s) in &mut self.bindings {
                if *c != command && s.as_ref() == Some(new) {
                    *s = None;
                    taken_from = Some(*c);
                }
            }
        }
        if let Some((_, s)) = self.bindings.iter_mut().find(|(c, _)| *c == command) {
            *s = shortcut;
        }
        taken_from
    }

    /// La orden de esta pulsación, si tiene una (y existe en este sistema).
    pub fn find(&self, k: &Keystroke) -> Option<Command> {
        self.bindings
            .iter()
            .filter(|(c, _)| c.available())
            .find(|(_, s)| s.as_ref().is_some_and(|s| s.matches(k)))
            .map(|(c, _)| *c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keystroke(s: &str) -> Keystroke {
        Keystroke::parse(Box::leak(s.to_string().into_boxed_str())).unwrap()
    }

    #[test]
    fn defaults_are_valid_and_unique_on_both_platforms() {
        for macos in [true, false] {
            let mut seen = Vec::new();
            for command in Command::ALL {
                let s = Shortcut::parse(command.default_spec(macos))
                    .expect("atajo de fábrica inválido");
                assert!(
                    !seen.contains(&s),
                    "atajo duplicado para {command:?} (macos={macos})"
                );
                seen.push(s);
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn defaults_are_found() {
        let s = Shortcuts::default();
        assert_eq!(s.find(&keystroke("cmd-n")), Some(Command::NewNote));
        assert_eq!(s.find(&keystroke("ctrl-pagedown")), Some(Command::NextNote));
        // fn no cuenta.
        assert_eq!(
            s.find(&keystroke("ctrl-fn-pageup")),
            Some(Command::PreviousNote)
        );
        assert_eq!(
            s.find(&keystroke("cmd-ctrl-s")),
            Some(Command::ToggleSidebar)
        );
        assert_eq!(Command::ToggleSidebar.default_shortcut().display(), "⌃⌘S");
        assert_eq!(s.find(&keystroke("n")), None);
        assert_eq!(s.find(&keystroke("cmd-backspace")), None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn defaults_are_found() {
        let s = Shortcuts::default();
        assert_eq!(s.find(&keystroke("ctrl-n")), Some(Command::NewNote));
        assert_eq!(s.find(&keystroke("ctrl-shift-f")), Some(Command::SearchAll));
        assert_eq!(s.find(&keystroke("ctrl-shift-n")), Some(Command::NewFolder));
        assert_eq!(
            s.find(&keystroke("ctrl-pageup")),
            Some(Command::PreviousNote)
        );
        assert_eq!(s.find(&keystroke("ctrl-pagedown")), Some(Command::NextNote));
        assert_eq!(s.find(&keystroke("ctrl-f")), Some(Command::FindInNote));
        assert_eq!(
            s.find(&keystroke("ctrl-shift-backspace")),
            Some(Command::DeleteNote)
        );
        assert_eq!(s.find(&keystroke("ctrl-b")), Some(Command::ToggleSidebar));
        assert_eq!(s.find(&keystroke("ctrl-l")), Some(Command::Lock));
        assert_eq!(s.find(&keystroke("n")), None);
        assert_eq!(s.find(&keystroke("ctrl-backspace")), None);
    }

    #[test]
    fn needs_a_modifier() {
        assert!(Shortcut::parse("n").is_none());
        assert!(Shortcut::parse("shift-n").is_none());
        assert!(Shortcut::parse("cmd-shift").is_none());
        assert!(Shortcut::parse("ctrl-super").is_none());
        assert!(Shortcut::parse("alt-n").is_some());
        assert!(Shortcut::parse("super-l").is_some());
        assert!(Shortcut::from_keystroke(&keystroke("shift-a")).is_none());
        assert_eq!(
            Shortcut::from_keystroke(&keystroke("super-l")),
            Shortcut::parse("cmd-l")
        );
        assert_eq!(
            Shortcut::from_keystroke(&keystroke("ctrl-shift-backspace")),
            Shortcut::parse("ctrl-shift-backspace")
        );
    }

    #[test]
    fn display_like_macos() {
        assert_eq!(
            Shortcut::parse(Command::PreviousNote.default_spec(true))
                .unwrap()
                .display_macos(),
            "fn⌃↑"
        );
        assert_eq!(
            Shortcut::parse(Command::NewFolder.default_spec(true))
                .unwrap()
                .display_macos(),
            "⇧⌘N"
        );
        assert_eq!(
            Shortcut::parse(Command::DeleteNote.default_spec(true))
                .unwrap()
                .display_macos(),
            "⇧⌘⌫"
        );
        assert_eq!(
            Shortcut::parse(Command::ToggleSidebar.default_spec(true))
                .unwrap()
                .display_macos(),
            "⌃⌘S"
        );
        assert_eq!(Shortcut::parse("cmd--").unwrap().display_macos(), "⌘-");
    }

    #[test]
    fn display_like_linux() {
        assert_eq!(
            Shortcut::parse(Command::NewNote.default_spec(false))
                .unwrap()
                .display_standard(),
            "Ctrl+N"
        );
        assert_eq!(
            Shortcut::parse(Command::SearchAll.default_spec(false))
                .unwrap()
                .display_standard(),
            "Ctrl+Mayús+F"
        );
        assert_eq!(
            Shortcut::parse(Command::PreviousNote.default_spec(false))
                .unwrap()
                .display_standard(),
            "Ctrl+RePág"
        );
        assert_eq!(
            Shortcut::parse(Command::NextNote.default_spec(false))
                .unwrap()
                .display_standard(),
            "Ctrl+AvPág"
        );
        assert_eq!(
            Shortcut::parse(Command::DeleteNote.default_spec(false))
                .unwrap()
                .display_standard(),
            "Ctrl+Mayús+Retroceso"
        );
        assert_eq!(
            Shortcut::parse(Command::ToggleSidebar.default_spec(false))
                .unwrap()
                .display_standard(),
            "Ctrl+B"
        );
        assert_eq!(
            Shortcut::parse("alt-delete").unwrap().display_standard(),
            "Alt+Supr"
        );
        assert_eq!(
            Shortcut::parse("super-l").unwrap().display_standard(),
            "Super+L"
        );
        assert_eq!(
            Shortcut::parse("ctrl--").unwrap().display_standard(),
            "Ctrl+-"
        );
    }

    #[test]
    fn set_takes_over_conflicts() {
        let mut s = Shortcuts::default();
        let new_note = Command::NewNote.default_shortcut();
        let taken = s.set(Command::Lock, Some(new_note.clone()));
        assert_eq!(taken, Some(Command::NewNote));
        assert_eq!(s.get(Command::NewNote), None);
        assert_eq!(s.get(Command::Lock), Some(&new_note));
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("notes-atajos-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = Shortcuts::path(&dir);
        let mut s = Shortcuts::default();
        s.set(Command::Lock, Shortcut::parse("ctrl-alt-l"));
        s.set(Command::NewFolder, None);
        s.set(Command::ToggleSidebar, Shortcut::parse("super--"));
        s.save(&path).unwrap();
        assert_eq!(Shortcuts::load(&path), s);
        // También entiende `cmd-` y `super-` indistintamente al cargar.
        std::fs::write(&path, "bloquear=cmd-k\nnueva-nota=super-j\n").unwrap();
        let loaded = Shortcuts::load(&path);
        assert_eq!(
            loaded.get(Command::Lock),
            Shortcut::parse("super-k").as_ref()
        );
        assert_eq!(
            loaded.get(Command::NewNote),
            Shortcut::parse("cmd-j").as_ref()
        );
        // Líneas raras o desconocidas no estropean nada.
        std::fs::write(&path, "bloquear=n\nnada=cmd-x\nbasura\n").unwrap();
        assert_eq!(Shortcuts::load(&path), Shortcuts::default());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

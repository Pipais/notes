//! Atajos de teclado, que se pueden cambiar en Ajustes → Atajos de teclado.
//!
//! Se atienden antes que los campos de texto (ver `NotesApp::new`), así funcionan también
//! mientras se escribe en una nota. Por eso cada atajo tiene que llevar ⌘, ⌃ o ⌥: sin
//! ellos, una tecla normal dejaría de escribirse.
//!
//! Se guardan en el archivo `atajos`, junto a los baúles, una línea por orden
//! (`nueva-nota=cmd-n`). No va cifrado ni dentro del baúl: son los mismos para todos los
//! baúles y no dan acceso a nada. Si otro programa lo editara, como mucho cambiaría qué
//! tecla hace qué (por ejemplo, que una combinación mande la nota a la papelera, de donde
//! se recupera). Las teclas sintéticas se ignoran igualmente (ver synthetic_input.rs).

use std::path::{Path, PathBuf};

use gpui_kit::Keystroke;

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
}

impl Command {
    pub const ALL: [Command; 9] = [
        Command::SearchAll,
        Command::NewNote,
        Command::NewFolder,
        Command::PreviousNote,
        Command::NextNote,
        Command::FindInNote,
        Command::DeleteNote,
        Command::ToggleSidebar,
        Command::Lock,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Command::SearchAll => "Buscar en todas las notas",
            Command::NewNote => "Nueva nota",
            Command::NewFolder => "Nueva carpeta",
            Command::PreviousNote => "Nota de arriba",
            Command::NextNote => "Nota de abajo",
            Command::FindInNote => "Buscar en la nota",
            Command::DeleteNote => "Mandar la nota a la papelera",
            Command::ToggleSidebar => "Mostrar u ocultar la barra lateral",
            Command::Lock => "Bloquear",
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
        }
    }

    /// Atajo de fábrica.
    ///
    /// Mandar a la papelera es ⌘⇧⌫ y no ⌘⌫: mientras se escribe, ⌘⌫ borra hasta el
    /// principio de la línea, y atenderlo antes que el campo de texto mandaría notas a la
    /// papelera sin querer.
    fn default_shortcut(self) -> Shortcut {
        let s = match self {
            Command::SearchAll => "cmd-shift-f",
            Command::NewNote => "cmd-n",
            Command::NewFolder => "cmd-shift-n",
            // fn + ⌃ + ↑ / ↓ en un teclado de Mac.
            Command::PreviousNote => "ctrl-pageup",
            Command::NextNote => "ctrl-pagedown",
            Command::FindInNote => "cmd-f",
            Command::DeleteNote => "cmd-shift-backspace",
            // El de macOS para la barra lateral (Finder, Mail). ⌘\ no sirve: en un teclado
            // español la barra invertida ya lleva ⌥.
            Command::ToggleSidebar => "cmd-ctrl-s",
            Command::Lock => "cmd-l",
        };
        Shortcut::parse(s).expect("los atajos de fábrica son válidos")
    }
}

/// Una combinación de teclas con al menos ⌘, ⌃ o ⌥.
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
    /// Lee `cmd-shift-n`. Falla si no lleva ⌘, ⌃ o ⌥, o si falta la tecla.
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
            match m {
                "cmd" => shortcut.cmd = true,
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
                "cmd" | "ctrl" | "alt" | "shift" | "fn" | "function" | "capslock"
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
        let mut s = String::new();
        for (on, name) in [
            (self.cmd, "cmd-"),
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

    /// Para mostrar, al estilo de macOS: `⌃⇧⌘N`, `fn⌃↑`.
    pub fn display(&self) -> String {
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
            "space" => (false, "Espacio".into()),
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

    /// La orden de esta pulsación, si tiene una.
    pub fn find(&self, k: &Keystroke) -> Option<Command> {
        self.bindings
            .iter()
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

    #[test]
    fn needs_a_modifier() {
        assert!(Shortcut::parse("n").is_none());
        assert!(Shortcut::parse("shift-n").is_none());
        assert!(Shortcut::parse("cmd-shift").is_none());
        assert!(Shortcut::parse("alt-n").is_some());
        assert!(Shortcut::from_keystroke(&keystroke("shift-a")).is_none());
    }

    #[test]
    fn display_like_macos() {
        assert_eq!(Command::PreviousNote.default_shortcut().display(), "fn⌃↑");
        assert_eq!(Command::NewFolder.default_shortcut().display(), "⇧⌘N");
        assert_eq!(Command::DeleteNote.default_shortcut().display(), "⇧⌘⌫");
        assert_eq!(Shortcut::parse("cmd--").unwrap().display(), "⌘-");
    }

    #[test]
    fn set_takes_over_conflicts() {
        let mut s = Shortcuts::default();
        let taken = s.set(Command::Lock, Shortcut::parse("cmd-n"));
        assert_eq!(taken, Some(Command::NewNote));
        assert_eq!(s.get(Command::NewNote), None);
        assert_eq!(s.find(&keystroke("cmd-n")), Some(Command::Lock));
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("notes-atajos-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = Shortcuts::path(&dir);
        let mut s = Shortcuts::default();
        s.set(Command::Lock, Shortcut::parse("ctrl-alt-l"));
        s.set(Command::NewFolder, None);
        s.set(Command::ToggleSidebar, Shortcut::parse("cmd--"));
        s.save(&path).unwrap();
        assert_eq!(Shortcuts::load(&path), s);
        // Líneas raras o desconocidas no estropean nada.
        std::fs::write(&path, "bloquear=n\nnada=cmd-x\nbasura\n").unwrap();
        assert_eq!(Shortcuts::load(&path), Shortcuts::default());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

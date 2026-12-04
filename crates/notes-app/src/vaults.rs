//! Varios baúles: cada uno es un archivo `<nombre>.vault` en la carpeta de la app, con su
//! propia contraseña.
//!
//! El nombre del baúl es el del archivo, así que se ve sin abrirlo: cualquier programa que
//! liste la carpeta sabe cuántos baúles hay y cómo se llaman, aunque no lo que contienen.
//! Se decidió así para poder elegir el baúl por su nombre; al crearlo, la app avisa para
//! que se use un nombre neutro si importa.
//!
//! El último baúl abierto se recuerda en `ultimo-baul`, junto a los baúles. Solo contiene
//! su nombre.

use std::io;
use std::path::{Path, PathBuf};

/// Nombre del baúl de siempre (el que había antes de que existieran varios).
pub const DEFAULT_NAME: &str = "notes";
const EXTENSION: &str = "vault";
const LAST_USED_FILE: &str = "ultimo-baul";
const MAX_NAME_CHARS: usize = 50;

/// La carpeta de los baúles.
pub struct VaultDir {
    dir: PathBuf,
    /// Baúl elegido de antemano (`NOTES_VAULT`): manda sobre el último abierto.
    preferred: Option<String>,
}

impl VaultDir {
    /// `preferred` es la ruta de un baúl concreto (`NOTES_VAULT`); su carpeta pasa a ser la
    /// de los baúles.
    pub fn new(dir: PathBuf, preferred: Option<PathBuf>) -> Self {
        match preferred {
            Some(file) => {
                let dir = file
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| PathBuf::from("."));
                let name = file
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| DEFAULT_NAME.into());
                Self {
                    dir,
                    preferred: Some(name),
                }
            }
            None => Self {
                dir,
                preferred: None,
            },
        }
    }

    /// Carpeta de los baúles y de los ajustes.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.{EXTENSION}"))
    }

    /// Nombres de los baúles, por orden alfabético.
    pub fn list(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == EXTENSION))
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        names.sort_by_cached_key(|n| n.to_lowercase());
        names
    }

    /// El baúl que sale elegido al abrir la app: el de `NOTES_VAULT`, el último abierto, el
    /// de siempre o el primero que haya.
    pub fn initial(&self) -> String {
        if let Some(name) = &self.preferred {
            return name.clone();
        }
        let names = self.list();
        let last = std::fs::read_to_string(self.dir.join(LAST_USED_FILE)).ok();
        if let Some(last) = last.map(|s| s.trim().to_string())
            && names.contains(&last)
        {
            return last;
        }
        if names.iter().any(|n| n == DEFAULT_NAME) || names.is_empty() {
            return DEFAULT_NAME.into();
        }
        names[0].clone()
    }

    /// Recuerda el baúl abierto para la próxima vez.
    pub fn remember(&self, name: &str) -> io::Result<()> {
        std::fs::write(self.dir.join(LAST_USED_FILE), name)
    }

    /// Comprueba el nombre de un baúl nuevo y lo devuelve limpio.
    pub fn validate_new_name(&self, name: &str) -> Result<String, &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Escribe un nombre para el baúl.");
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err("El nombre es demasiado largo.");
        }
        if name.starts_with('.')
            || name
                .chars()
                .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
        {
            return Err("El nombre no puede llevar «/», «\\» ni «:», ni empezar por un punto.");
        }
        // Sin distinguir mayúsculas: el disco de macOS tampoco las distingue.
        let lower = name.to_lowercase();
        if self.list().iter().any(|n| n.to_lowercase() == lower) {
            return Err("Ya hay un baúl con ese nombre.");
        }
        Ok(name.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notes-baules-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lists_only_vaults() {
        let dir = temp_dir("lista");
        for f in [
            "notes.vault",
            "Trabajo.vault",
            "notes.vault.bak",
            "apariencia",
            "x.tmp",
        ] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let v = VaultDir::new(dir.clone(), None);
        assert_eq!(v.list(), vec!["notes".to_string(), "Trabajo".to_string()]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn initial_prefers_env_then_last_then_default() {
        let dir = temp_dir("inicial");
        let v = VaultDir::new(dir.clone(), None);
        assert_eq!(v.initial(), DEFAULT_NAME);

        std::fs::write(dir.join("Trabajo.vault"), "").unwrap();
        assert_eq!(v.initial(), "Trabajo");
        std::fs::write(dir.join("notes.vault"), "").unwrap();
        assert_eq!(v.initial(), "notes");

        v.remember("Trabajo").unwrap();
        assert_eq!(v.initial(), "Trabajo");
        // Si el último ya no existe, se vuelve al de siempre.
        v.remember("Borrado").unwrap();
        assert_eq!(v.initial(), "notes");

        let env = VaultDir::new(PathBuf::new(), Some(dir.join("x.vault")));
        assert_eq!(env.initial(), "x");
        assert_eq!(env.dir(), dir.as_path());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn validates_names() {
        let dir = temp_dir("nombres");
        std::fs::write(dir.join("Trabajo.vault"), "").unwrap();
        let v = VaultDir::new(dir.clone(), None);
        assert_eq!(v.validate_new_name("  Viajes  "), Ok("Viajes".to_string()));
        assert!(v.validate_new_name("").is_err());
        assert!(v.validate_new_name("trabajo").is_err());
        assert!(v.validate_new_name("a/b").is_err());
        assert!(v.validate_new_name(".oculto").is_err());
        assert!(v.validate_new_name(&"x".repeat(51)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

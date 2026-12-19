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

use crate::i18n::tr;
use crate::trf;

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

    /// Si `path` apunta a un baúl que ya está en la carpeta de la app, devuelve su nombre
    /// tal como figura en `list()` (para seleccionarlo sin duplicarlo al abrirlo desde fuera).
    pub fn existing_name_for(&self, path: &Path) -> Option<String> {
        let target = std::fs::canonicalize(path).ok()?;
        let dir = std::fs::canonicalize(&self.dir).ok()?;
        if target.parent() != Some(dir.as_path()) {
            return None;
        }
        self.list().into_iter().find(|name| {
            std::fs::canonicalize(self.path(name)).ok().as_deref() == Some(target.as_path())
        })
    }

    /// Añade a la carpeta una copia de un baúl (exportada antes o traída de otro Mac). Se
    /// copia tal cual, cifrada; el original no se toca. Se llama como el archivo, o con un
    /// número detrás si ese nombre ya está cogido. Devuelve el nombre.
    pub fn import(&self, src: &Path) -> Result<String, String> {
        notes_core::Vault::check_file(src).map_err(|_| {
            tr(
                "Ese archivo no es un baúl de notes, o es de una versión más nueva de la app.",
                "That file is not a notes vault, or it is from a newer version of the app.",
            )
            .to_string()
        })?;
        let stem = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let base = if self.validate_new_name(&stem).is_ok() || self.list().contains(&stem) {
            stem
        } else {
            tr("Copia", "Copy").to_string()
        };
        let name = std::iter::once(base.clone())
            .chain((2..100).map(|n| format!("{base} {n}")))
            .find_map(|n| self.validate_new_name(&n).ok())
            .ok_or(tr(
                "No se encontró un nombre libre para la copia.",
                "Could not find a free name for the copy.",
            ))?;
        let bytes = std::fs::read(src).map_err(|e| {
            trf!(
                "No se pudo leer la copia: {e}",
                "Could not read the copy: {e}"
            )
        })?;
        write_new(&self.path(&name), &bytes).map_err(|e| {
            trf!(
                "No se pudo guardar la copia: {e}",
                "Could not save the copy: {e}"
            )
        })?;
        Ok(name)
    }

    /// Comprueba el nombre de un baúl nuevo y lo devuelve limpio.
    pub fn validate_new_name(&self, name: &str) -> Result<String, &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err(tr(
                "Escribe un nombre para el baúl.",
                "Type a name for the vault.",
            ));
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(tr("El nombre es demasiado largo.", "The name is too long."));
        }
        if name.starts_with('.')
            || name
                .chars()
                .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
        {
            return Err(tr(
                "El nombre no puede llevar «/», «\\» ni «:», ni empezar por un punto.",
                "The name cannot contain “/”, “\\” or “:”, or start with a dot.",
            ));
        }
        // Sin distinguir mayúsculas: el disco de macOS tampoco las distingue.
        let lower = name.to_lowercase();
        if self.list().iter().any(|n| n.to_lowercase() == lower) {
            return Err(tr(
                "Ya hay un baúl con ese nombre.",
                "There is already a vault with that name.",
            ));
        }
        Ok(name.to_string())
    }
}

/// Extrae la ruta local de una URL `file://` que apunte a un archivo `.vault` (como las
/// que entrega macOS al hacer doble clic en el Finder). Rechaza otros esquemas, hosts
/// remotos, consultas/fragmentos, secuencias `%` mal formadas, bytes nulos y otras
/// extensiones.
pub fn vault_path_from_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    if rest.contains(['?', '#']) {
        return None;
    }
    let slash = rest.find('/')?;
    let host = &rest[..slash];
    if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    let decoded = percent_decode(&rest[slash..])?;
    #[cfg(windows)]
    let decoded = strip_windows_drive_slash(decoded);
    let path = PathBuf::from(decoded);
    let ext = path.extension()?.to_str()?;
    ext.eq_ignore_ascii_case(EXTENSION).then_some(path)
}

#[cfg(windows)]
fn strip_windows_drive_slash(path: String) -> String {
    let b = path.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        path[1..].to_string()
    } else {
        path
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let byte = if bytes[i] == b'%' {
            let hi = hex_digit(*bytes.get(i + 1)?)?;
            let lo = hex_digit(*bytes.get(i + 2)?)?;
            i += 3;
            (hi << 4) | lo
        } else {
            let b = bytes[i];
            i += 1;
            b
        };
        if byte == 0 {
            return None;
        }
        out.push(byte);
    }
    String::from_utf8(out).ok()
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Crea un archivo nuevo (falla si ya existe) solo legible por el usuario.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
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
            "notes.vault.lock",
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
    fn imports_copies_without_overwriting() {
        let dir = temp_dir("importar");
        let src_dir = temp_dir("importar-origen");
        let src = src_dir.join("Trabajo.vault");
        let mut v = notes_core::Vault::create_with_params(
            &src,
            b"pw",
            notes_core::KdfParams::with_costs(8, 1, 1).unwrap(),
        )
        .unwrap();
        v.add("t".into(), "b".into()).unwrap();
        v.save().unwrap();
        drop(v);

        let vaults = VaultDir::new(dir.clone(), None);
        assert_eq!(vaults.import(&src).unwrap(), "Trabajo");
        // Otra vez: no pisa el anterior, se llama distinto.
        assert_eq!(vaults.import(&src).unwrap(), "Trabajo 2");
        assert_eq!(vaults.list(), vec!["Trabajo", "Trabajo 2"]);
        notes_core::Vault::open(vaults.path("Trabajo 2"), b"pw").unwrap();
        // Lo que no es un baúl, no entra.
        let txt = src_dir.join("nota.vault");
        std::fs::write(&txt, "hola").unwrap();
        assert!(vaults.import(&txt).is_err());
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(src_dir).unwrap();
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

    #[test]
    fn parses_local_vault_urls_only() {
        assert_eq!(
            vault_path_from_url("file:///Users/ana/Mi%20copia%20%281%29.vault"),
            Some(PathBuf::from("/Users/ana/Mi copia (1).vault"))
        );
        assert_eq!(
            vault_path_from_url("file://localhost/tmp/Ba%C3%BAl.VAULT"),
            Some(PathBuf::from("/tmp/Baúl.VAULT"))
        );
        for bad in [
            "https://example.com/a.vault",
            "file://servidor/compartido/a.vault",
            "file:///tmp/nota.txt",
            "file:///tmp/a.vault.bak",
            "file:///tmp/.vault",
            "file:///",
            "file:///tmp/a%20.vault?x=1",
            "file:///tmp/a.vault#frag",
            "file:///tmp/a%ZZ.vault",
            "file:///tmp/a%00.vault",
            "file:///tmp/a%FF.vault",
            "/tmp/a.vault",
        ] {
            assert_eq!(vault_path_from_url(bad), None, "debería rechazar {bad}");
        }
    }

    #[test]
    fn finds_existing_vault_inside_dir_only() {
        let dir = temp_dir("existente");
        let other = temp_dir("externo");
        let inside = dir.join("Trabajo.vault");
        let outside = other.join("Trabajo.vault");
        std::fs::write(&inside, "").unwrap();
        std::fs::write(&outside, "").unwrap();

        let vaults = VaultDir::new(dir.clone(), None);
        assert_eq!(
            vaults.existing_name_for(&inside),
            Some("Trabajo".to_string())
        );
        assert_eq!(vaults.existing_name_for(&outside), None);
        assert_eq!(vaults.existing_name_for(&dir.join("falta.vault")), None);

        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(other).unwrap();
    }
}

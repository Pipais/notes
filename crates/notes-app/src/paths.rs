//! Ubicación de los baúles.
//!
//! - macOS: `~/Library/Application Support/notes/`
//! - Linux: `$XDG_DATA_HOME/notes/` (o `~/.local/share/notes/`)
//! - Windows: `%APPDATA%\notes\`
//!
//! Cada baúl es un archivo `<nombre>.vault` en esa carpeta (ver `vaults.rs`); el de
//! siempre es `notes.vault`. `NOTES_VAULT` permite usar otro archivo (útil para desarrollo
//! y pruebas): su carpeta pasa a ser la de los baúles y sale elegido al abrir.
//!
//! En la misma carpeta van `apariencia` (modo claro u oscuro, ver `appearance.rs`) y
//! `ultimo-baul` (el nombre del último baúl abierto). No contienen nada de las notas.

use std::io;
use std::path::PathBuf;

/// Carpeta de los baúles y, si `NOTES_VAULT` está puesta, el baúl que se pide.
pub fn vaults() -> io::Result<(PathBuf, Option<PathBuf>)> {
    if let Some(p) = std::env::var_os("NOTES_VAULT") {
        return Ok((PathBuf::new(), Some(PathBuf::from(p))));
    }
    let dir = data_dir()?.join("notes");
    create_private_dir(&dir)?;
    Ok((dir, None))
}

fn env_dir(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn not_found(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("{what} no está definida"))
}

#[cfg(target_os = "macos")]
fn data_dir() -> io::Result<PathBuf> {
    Ok(env_dir("HOME")
        .ok_or_else(|| not_found("HOME"))?
        .join("Library/Application Support"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn data_dir() -> io::Result<PathBuf> {
    if let Some(d) = env_dir("XDG_DATA_HOME") {
        return Ok(d);
    }
    Ok(env_dir("HOME")
        .ok_or_else(|| not_found("HOME"))?
        .join(".local/share"))
}

#[cfg(windows)]
fn data_dir() -> io::Result<PathBuf> {
    env_dir("APPDATA").ok_or_else(|| not_found("APPDATA"))
}

#[cfg(unix)]
fn create_private_dir(dir: &std::path::Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn create_private_dir(dir: &std::path::Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)
}

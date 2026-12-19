//! «Acerca de notes»: versión, licencia de `notes` y avisos de licencia de terceros.
//!
//! La licencia de `notes` va incrustada en el binario. Los avisos de terceros los genera
//! cargo-about al empaquetar (`scripts/empaquetar-*.sh`) y se leen del paquete instalado:
//! `notes.app/Contents/Resources/LICENCIAS-TERCEROS.txt` en macOS y
//! `/usr/share/doc/notes/copyright` en Debian. En una compilación de desarrollo no
//! existen. Ninguno de los dos contiene nada del baúl: solo se leen para enseñarlos.

use std::path::{Path, PathBuf};

use gpui_kit::SharedString;

use crate::i18n::tr;
use crate::trf;

/// Licencia de `notes` (MIT), la misma que `LICENSE` en la raíz del repositorio.
pub const NOTES_LICENSE: &str = include_str!("../../../LICENSE");

/// Repositorio del proyecto. Fijo: nunca se construye a partir de datos externos.
pub const REPOSITORY_URL: &str = "https://github.com/Pipais/notes";

/// Columnas a las que se cortan las líneas largas para enseñarlas en monoespaciada.
pub const WRAP_COLUMNS: usize = 90;

/// Tope de lo que se lee de los avisos de terceros (hoy ocupan unos 400 KB).
const MAX_NOTICES_BYTES: u64 = 8 * 1024 * 1024;

/// Versión instalada, la de `crates/notes-app/Cargo.toml`.
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// «© 2026 Pedro Martín Pais», sacado de la línea `Copyright (c) …` de la licencia.
pub fn copyright() -> String {
    NOTES_LICENSE
        .lines()
        .find_map(|l| l.trim().strip_prefix("Copyright (c)"))
        .map(|holder| format!("© {}", holder.trim()))
        .unwrap_or_default()
}

/// Dónde están los avisos de terceros del paquete instalado, si existen.
pub fn third_party_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = third_party_path_for(&exe)?;
    path.is_file().then_some(path)
}

/// Ruta de los avisos de terceros junto al ejecutable `exe`, según el sistema: en
/// macOS, `notes.app/Contents/MacOS/notes` → `Contents/Resources/LICENCIAS-TERCEROS.txt`;
/// en Linux, `/usr/bin/notes` → `/usr/share/doc/notes/copyright`.
fn third_party_path_for(exe: &Path) -> Option<PathBuf> {
    let base = exe.parent()?.parent()?;
    if cfg!(target_os = "macos") {
        Some(base.join("Resources").join("LICENCIAS-TERCEROS.txt"))
    } else if cfg!(target_os = "linux") {
        Some(base.join("share/doc/notes/copyright"))
    } else {
        None
    }
}

/// Lee los avisos de terceros y los corta en líneas para enseñarlos.
pub fn third_party_lines() -> Result<Vec<SharedString>, String> {
    let Some(path) = third_party_path() else {
        return Err(tr(
            "Esta compilación no trae los avisos de licencia de terceros: se añaden al \
             empaquetar notes (notes.app o el paquete .deb).",
            "This build does not include the third-party license notices: they are added \
             when packaging notes (notes.app or the .deb package).",
        )
        .into());
    };
    let size = std::fs::metadata(&path)
        .map_err(|e| {
            trf!(
                "No se pudieron leer los avisos de licencia: {e}",
                "Could not read the license notices: {e}"
            )
        })?
        .len();
    if size > MAX_NOTICES_BYTES {
        return Err(tr(
            "Los avisos de licencia ocupan demasiado para enseñarlos.",
            "The license notices are too long to show.",
        )
        .into());
    }
    let text = std::fs::read_to_string(&path).map_err(|e| {
        trf!(
            "No se pudieron leer los avisos de licencia: {e}",
            "Could not read the license notices: {e}"
        )
    })?;
    Ok(wrap_lines(&text, WRAP_COLUMNS))
}

/// Corta cada línea en trozos de como mucho `width` caracteres, por el último espacio
/// cuando lo hay, para que todas las filas midan lo mismo (`uniform_list`). Conserva las
/// líneas vacías y cambia los tabuladores por cuatro espacios.
pub fn wrap_lines(text: &str, width: usize) -> Vec<SharedString> {
    let width = width.max(1);
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end().replace('\t', "    ");
        let chars: Vec<char> = line.chars().collect();
        if chars.len() <= width {
            out.push(SharedString::from(line));
            continue;
        }
        let mut start = 0;
        while start < chars.len() {
            let rest = &chars[start..];
            if rest.len() <= width {
                out.push(rest.iter().collect::<String>().into());
                break;
            }
            // Corta por el último espacio dentro del ancho; si no hay, a mitad de palabra.
            let cut = rest[..=width]
                .iter()
                .rposition(|c| *c == ' ')
                .filter(|&i| i > 0)
                .unwrap_or(width);
            out.push(
                rest[..cut]
                    .iter()
                    .collect::<String>()
                    .trim_end()
                    .to_string()
                    .into(),
            );
            start += cut;
            while chars.get(start) == Some(&' ') {
                start += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn license_is_mit_with_copyright_holder() {
        assert!(NOTES_LICENSE.starts_with("MIT License"));
        let c = copyright();
        assert!(c.starts_with("© 20"), "{c}");
        assert!(!c.contains("(c)"));
    }

    #[test]
    fn third_party_path_matches_each_package_layout() {
        let path = if cfg!(target_os = "macos") {
            third_party_path_for(Path::new("/Applications/notes.app/Contents/MacOS/notes"))
        } else {
            third_party_path_for(Path::new("/usr/bin/notes"))
        };
        if cfg!(target_os = "macos") {
            assert_eq!(
                path.unwrap(),
                Path::new("/Applications/notes.app/Contents/Resources/LICENCIAS-TERCEROS.txt")
            );
        } else if cfg!(target_os = "linux") {
            assert_eq!(path.unwrap(), Path::new("/usr/share/doc/notes/copyright"));
        } else {
            assert!(path.is_none());
        }
    }

    #[test]
    fn wraps_long_lines_by_spaces_and_keeps_blank_lines() {
        let text = "corta\n\nuna línea bastante larga que no cabe\n\tcon tab";
        let lines = wrap_lines(text, 12);
        let lines: Vec<&str> = lines.iter().map(|s| s.as_ref()).collect();
        assert_eq!(
            lines,
            [
                "corta",
                "",
                "una línea",
                "bastante",
                "larga que no",
                "cabe",
                "    con tab"
            ]
        );
        assert!(lines.iter().all(|l| l.chars().count() <= 12));
    }

    #[test]
    fn wraps_words_longer_than_the_width_and_multibyte_text() {
        let lines = wrap_lines("ñññññññññññ fin", 4);
        let lines: Vec<&str> = lines.iter().map(|s| s.as_ref()).collect();
        assert_eq!(lines, ["ññññ", "ññññ", "ñññ", "fin"]);
    }
}

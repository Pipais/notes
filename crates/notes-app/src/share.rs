//! Compartir una nota fuera de la app.
//!
//! - **Como baúl cifrado** (lo recomendado): un `.vault` con solo esa nota y una
//!   contraseña nueva (ver `Vault::share_note`). Quien lo reciba lo abre en `notes` con
//!   "Abrir una copia…" y la contraseña, que hay que darle por otro camino.
//! - **Como Markdown, sin cifrar**: un `.md` con el título y el texto. Es la única forma de
//!   que la nota salga en claro de la app, y solo cuando el usuario lo pide a propósito y
//!   después de avisarle: cualquier programa podrá leer ese archivo.

use std::io::Write;
use std::path::Path;

use notes_core::Zeroizing;

/// Nombre de archivo a partir del título: sin caracteres que macOS o Windows no admiten,
/// sin espacios sobrantes, sin punto inicial (archivo oculto) y no demasiado largo.
pub fn file_name(title: &str, extension: &str) -> String {
    let clean: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    let short: String = clean.chars().take(60).collect();
    let base = if short.trim().is_empty() {
        crate::i18n::tr("Nota", "Note")
    } else {
        short.trim()
    };
    format!("{base}.{extension}")
}

/// La nota en Markdown: el título como encabezado y el texto debajo.
pub fn markdown(title: &str, body: &str) -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::with_capacity(title.len() + body.len() + 8));
    if !title.trim().is_empty() {
        text.push_str("# ");
        text.push_str(title.trim());
        text.push_str("\n\n");
    }
    text.push_str(body);
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// Escribe el Markdown en `path` (sustituyéndolo si existe), solo legible por el usuario.
pub fn write_markdown(path: &Path, text: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names() {
        assert_eq!(
            file_name("Lista de la compra", "md"),
            "Lista de la compra.md"
        );
        assert_eq!(file_name("a/b: c?", "vault"), "a-b- c-.vault");
        assert_eq!(file_name("  .oculto ", "md"), "oculto.md");
        assert_eq!(file_name("", "md"), "Nota.md");
        assert_eq!(file_name(&"x".repeat(100), "md").len(), 63);
    }

    #[test]
    fn markdown_with_title() {
        assert_eq!(&*markdown("Título", "texto"), "# Título\n\ntexto\n");
        assert_eq!(&*markdown("", "solo texto\n"), "solo texto\n");
    }
}

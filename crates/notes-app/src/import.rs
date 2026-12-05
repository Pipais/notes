//! Importar notas desde archivos de texto o Markdown.
//!
//! Se eligen archivos sueltos o carpetas. Cada archivo `.md`, `.markdown` o `.txt` es una
//! nota. Una carpeta elegida se convierte en una carpeta del baúl, y cada subcarpeta suya
//! con notas, en otra (el baúl tiene un solo nivel, así que quedan una al lado de otra con
//! el nombre de cada una).
//!
//! El título es el primer encabezado de Markdown (`# Título`) si el archivo empieza por
//! uno; si no, el nombre del archivo, y el texto entero va al cuerpo.
//!
//! Los archivos originales no se tocan: siguen en claro en el disco y la app avisa de que
//! conviene borrarlos. El contenido leído solo va a memoria y al baúl, cifrado.

use std::path::{Path, PathBuf};

use notes_core::Zeroizing;

/// Más que esto no parece una nota (y el baúl entero tiene un límite de 256 MiB).
const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// Para no recorrer sin fin una carpeta enorme por error.
const MAX_FILES: usize = 5_000;
const MAX_DEPTH: usize = 8;
const EXTENSIONS: [&str; 3] = ["md", "markdown", "txt"];

/// Una nota leída de un archivo.
pub struct ImportedNote {
    pub title: String,
    pub body: String,
}

/// Qué importar: grupos de archivos, cada uno con la carpeta del baúl que le toca
/// (`None`: la carpeta elegida en la barra lateral, o ninguna).
#[derive(Debug, Default)]
pub struct Plan {
    pub groups: Vec<(Option<String>, Vec<PathBuf>)>,
    /// Lo que se deja fuera y por qué.
    pub skipped: Vec<(PathBuf, String)>,
}

#[cfg(test)]
impl Plan {
    pub fn files(&self) -> usize {
        self.groups.iter().map(|(_, f)| f.len()).sum()
    }
}

/// Reparte lo elegido en grupos. Las carpetas se recorren; los archivos que no son de
/// texto se dejan fuera (los de dentro de carpetas, sin avisar: suele haber de todo).
pub fn plan(paths: &[PathBuf]) -> Plan {
    let mut plan = Plan::default();
    let mut loose = Vec::new();
    let mut total = 0;
    for path in paths {
        if path.is_dir() {
            let mut files = Vec::new();
            walk(path, 0, &mut files, &mut total);
            if files.is_empty() {
                plan.skipped
                    .push((path.clone(), "no tiene archivos de texto".into()));
                continue;
            }
            // Una carpeta del baúl por cada carpeta con notas: primero la elegida y luego
            // sus subcarpetas, por orden.
            let mut by_dir: std::collections::BTreeMap<PathBuf, Vec<PathBuf>> = Default::default();
            for file in files {
                let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
                by_dir.entry(dir).or_default().push(file);
            }
            for (dir, mut files) in by_dir {
                files.sort();
                let name = dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Importadas".into());
                plan.groups.push((Some(name), files));
            }
        } else if is_text_file(path) {
            if total < MAX_FILES {
                loose.push(path.clone());
                total += 1;
            }
        } else {
            plan.skipped.push((
                path.clone(),
                "no es un archivo .md, .markdown ni .txt".into(),
            ));
        }
    }
    if !loose.is_empty() {
        loose.sort();
        plan.groups.insert(0, (None, loose));
    }
    plan
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, total: &mut usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *total >= MAX_FILES {
            return;
        }
        let path = entry.path();
        let hidden = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'));
        // Sin seguir enlaces simbólicos: podrían llevar fuera de lo elegido o dar vueltas.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if hidden || kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            walk(&path, depth + 1, out, total);
        } else if is_text_file(&path) {
            out.push(path);
            *total += 1;
        }
    }
}

fn is_text_file(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
}

/// Lee un archivo y lo convierte en nota.
pub fn read(path: &Path) -> Result<ImportedNote, String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("no se pudo leer: {e}"))?
        .len();
    if len > MAX_FILE_BYTES {
        return Err("es demasiado grande (más de 5 MB)".into());
    }
    let bytes = Zeroizing::new(std::fs::read(path).map_err(|e| format!("no se pudo leer: {e}"))?);
    let text = std::str::from_utf8(&bytes).map_err(|_| "no es texto UTF-8".to_string())?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let markdown = !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("txt"));
    Ok(parse(&stem, text, markdown))
}

/// Título y cuerpo a partir del texto del archivo.
pub fn parse(stem: &str, text: &str, markdown: bool) -> ImportedNote {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Una copia más del texto en claro: que se borre al terminar.
    let text = Zeroizing::new(text.replace("\r\n", "\n"));
    if markdown {
        let trimmed = text.trim_start_matches(['\n', ' ', '\t']);
        if let Some(first) = trimmed.lines().next()
            && first.starts_with('#')
        {
            let title = first.trim_start_matches('#').trim();
            if !title.is_empty() {
                let rest = trimmed[first.len()..].trim_start_matches('\n');
                return ImportedNote {
                    title: title.to_string(),
                    body: rest.trim_end().to_string(),
                };
            }
        }
    }
    ImportedNote {
        title: stem.to_string(),
        body: text.trim_end().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_heading_becomes_title() {
        let n = parse("archivo", "# Lista de la compra\n\n- pan\n- leche\n", true);
        assert_eq!(n.title, "Lista de la compra");
        assert_eq!(n.body, "- pan\n- leche");
        let n = parse("archivo", "\u{feff}## Ideas\r\nuna\r\n", true);
        assert_eq!((n.title.as_str(), n.body.as_str()), ("Ideas", "una"));
    }

    #[test]
    fn otherwise_the_file_name() {
        let n = parse("Diario", "Hoy ha llovido.\n", true);
        assert_eq!(
            (n.title.as_str(), n.body.as_str()),
            ("Diario", "Hoy ha llovido.")
        );
        // En un .txt, un # al principio es texto.
        let n = parse("notas", "# no es título\n", false);
        assert_eq!(
            (n.title.as_str(), n.body.as_str()),
            ("notas", "# no es título")
        );
    }

    #[test]
    fn plans_files_and_folders() {
        let dir = std::env::temp_dir().join(format!("notes-importar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let recetas = dir.join("Recetas");
        std::fs::create_dir_all(recetas.join("postres")).unwrap();
        for (p, t) in [
            (dir.join("suelta.md"), "# Suelta"),
            (dir.join("foto.jpg"), "x"),
            (recetas.join("tortilla.txt"), "huevos"),
            (recetas.join("postres/flan.md"), "# Flan"),
            (recetas.join(".oculto.md"), "no"),
            (recetas.join("imagen.png"), "x"),
        ] {
            std::fs::write(p, t).unwrap();
        }
        let plan = plan(&[dir.join("suelta.md"), dir.join("foto.jpg"), recetas.clone()]);
        assert_eq!(plan.files(), 3);
        assert_eq!(plan.groups[0], (None, vec![dir.join("suelta.md")]));
        // Cada subcarpeta, su propia carpeta del baúl.
        assert_eq!(
            plan.groups[1],
            (Some("Recetas".into()), vec![recetas.join("tortilla.txt")])
        );
        assert_eq!(
            plan.groups[2],
            (
                Some("postres".into()),
                vec![recetas.join("postres/flan.md")]
            )
        );
        assert_eq!(plan.skipped.len(), 1);

        assert_eq!(
            read(&recetas.join("postres/flan.md")).unwrap().title,
            "Flan"
        );
        std::fs::write(dir.join("binario.txt"), [0xff, 0xfe, 0x00]).unwrap();
        assert!(read(&dir.join("binario.txt")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

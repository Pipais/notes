//! Adjuntos en la interfaz: leer archivos para adjuntarlos, reconocer imágenes, mostrar
//! tamaños y guardar una copia sin cifrar.
//!
//! El cifrado lo hace `notes-core` (ver `attachment.rs` allí): cada adjunto va en su
//! propio archivo cifrado junto al baúl. Aquí:
//!
//! - Las imágenes se descifran en memoria para verlas dentro de la app; nunca se escriben
//!   en claro en el disco. La imagen descifrada la guarda GPUI para pintarla y no se
//!   puede borrar de memoria (como el texto de los campos): la defensa es que nadie más
//!   pueda leer la memoria de la app.
//! - Los demás archivos no se abren con otras apps (habría que escribirlos en claro en
//!   el disco): solo se puede guardar una copia, a propósito y avisando de que queda
//!   sin cifrar.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::{ClipboardEntry, ClipboardItem, ImageFormat};
use notes_core::{MAX_ATTACHMENT_BYTES, Zeroizing};

use crate::i18n::tr;
use crate::trf;

/// El formato de imagen según la extensión, si es una que la app sabe mostrar.
pub fn image_format(name: &str) -> Option<ImageFormat> {
    let ext = Path::new(name)
        .extension()?
        .to_string_lossy()
        .to_lowercase();
    match ext.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::Webp),
        "gif" => Some(ImageFormat::Gif),
        "bmp" => Some(ImageFormat::Bmp),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        _ => None,
    }
}

/// Extensión de archivo para un formato de imagen soportado en la app (inversa de
/// [`image_format`]). Excluye formatos vectoriales o no mostrados en el visor.
pub fn image_extension(format: ImageFormat) -> Option<&'static str> {
    match format {
        ImageFormat::Png => Some("png"),
        ImageFormat::Jpeg => Some("jpg"),
        ImageFormat::Webp => Some("webp"),
        ImageFormat::Gif => Some("gif"),
        ImageFormat::Bmp => Some("bmp"),
        ImageFormat::Tiff => Some("tiff"),
        ImageFormat::Svg | ImageFormat::Ico | ImageFormat::Pnm => None,
    }
}

/// Contenido útil extraído del portapapeles al pulsar `⌘V` / `Ctrl+V` sobre una nota.
pub enum PastePayload {
    /// Uno o varios archivos de imagen existentes copiados desde el gestor de archivos.
    ImagePaths(Vec<PathBuf>),
    /// Bytes de imagen en memoria (captura de pantalla o imagen copiada de otra app).
    Image {
        format: ImageFormat,
        bytes: Zeroizing<Vec<u8>>,
    },
    /// Texto plano no vacío.
    Text(String),
    /// Había una imagen en el portapapeles, pero en un formato que el visor no admite.
    UnsupportedImage,
    Empty,
}

/// Clasifica un [`ClipboardItem`] priorizando archivos de imagen (si todos los copiados
/// lo son), luego texto plano no vacío (para no convertir celdas de hoja de cálculo en
/// capturas) y por último bytes de imagen en memoria.
pub fn classify_clipboard(item: ClipboardItem) -> PastePayload {
    classify_entries(item.entries, Path::is_file)
}

fn classify_entries(entries: Vec<ClipboardEntry>, is_file: impl Fn(&Path) -> bool) -> PastePayload {
    let mut text = String::new();
    let mut fallback_image: Option<(ImageFormat, Vec<u8>)> = None;
    let mut saw_unsupported_image = false;

    for entry in entries {
        match entry {
            ClipboardEntry::ExternalPaths(ext) => {
                let paths: Vec<PathBuf> = ext.paths().to_vec();
                let all_images = !paths.is_empty()
                    && paths.iter().all(|p| {
                        is_file(p)
                            && p.file_name()
                                .and_then(|n| image_format(&n.to_string_lossy()))
                                .is_some()
                    });
                if all_images {
                    return PastePayload::ImagePaths(paths);
                }
            }
            ClipboardEntry::String(s) => {
                text.push_str(s.text());
            }
            ClipboardEntry::Image(mut img) => {
                if img.bytes.is_empty() {
                    continue;
                }
                if image_extension(img.format).is_some() {
                    if fallback_image.is_none() {
                        fallback_image = Some((img.format, std::mem::take(&mut img.bytes)));
                    }
                } else {
                    saw_unsupported_image = true;
                }
            }
        }
    }

    if !text.is_empty() {
        return PastePayload::Text(text);
    }
    if let Some((format, bytes)) = fallback_image {
        return PastePayload::Image {
            format,
            bytes: Zeroizing::new(bytes),
        };
    }
    if saw_unsupported_image {
        return PastePayload::UnsupportedImage;
    }
    PastePayload::Empty
}

/// Nombre legible y sin colisiones para una imagen pegada (`imagen-2026-12-17-003512.png`).
/// Evita `:` para que, si se guarda una copia sin cifrar, sirva en macOS, Linux y Windows.
pub fn pasted_image_name(format: ImageFormat, existing: &[&str]) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    pasted_image_name_at(format, now, existing, crate::dates::local_datetime)
}

fn pasted_image_name_at(
    format: ImageFormat,
    secs: u64,
    existing: &[&str],
    datetime: impl Fn(u64) -> (i64, u32, u32, u32, u32, u32),
) -> String {
    let ext = image_extension(format).unwrap_or("bin");
    let (y, m, d, hh, mm, ss) = datetime(secs);
    let base = format!("imagen-{y:04}-{m:02}-{d:02}-{hh:02}{mm:02}{ss:02}");
    let candidate = format!("{base}.{ext}");
    if !existing.contains(&candidate.as_str()) {
        return candidate;
    }
    for n in 2usize.. {
        let numbered = format!("{base}-{n}.{ext}");
        if !existing.contains(&numbered.as_str()) {
            return numbered;
        }
    }
    candidate
}

/// "850 KB", "1,2 MB".
pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else {
        let mb = format!("{:.1} MB", b / KB / KB);
        match crate::i18n::current() {
            crate::i18n::Language::Spanish => mb.replace('.', ","),
            crate::i18n::Language::English => mb,
        }
    }
}

/// Lee un archivo para adjuntarlo, comprobando antes el tamaño. El contenido queda en un
/// búfer que se borra al soltarlo.
pub fn read_for_attaching(path: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| trf!("no se pudo leer: {e}", "could not read: {e}"))?;
    if !meta.is_file() {
        return Err(tr("no es un archivo", "not a file").into());
    }
    if meta.len() > MAX_ATTACHMENT_BYTES as u64 {
        let max = human_size(MAX_ATTACHMENT_BYTES as u64);
        let size = human_size(meta.len());
        return Err(trf!(
            "pasa de {max} (tiene {size})",
            "over {max} (it has {size})"
        ));
    }
    let mut file = std::fs::File::open(path)
        .map_err(|e| trf!("no se pudo abrir: {e}", "could not open: {e}"))?;
    // Capacidad exacta (y uno más para notar si creció): sin realojar copias sin borrar.
    let mut data = Zeroizing::new(Vec::with_capacity(meta.len() as usize + 1));
    std::io::Read::by_ref(&mut file)
        .take(MAX_ATTACHMENT_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| trf!("no se pudo leer: {e}", "could not read: {e}"))?;
    if data.len() > MAX_ATTACHMENT_BYTES {
        return Err(tr("es demasiado grande", "it is too large").into());
    }
    Ok(data)
}

/// Guarda una copia sin cifrar (el usuario lo ha pedido y se le ha avisado), solo
/// legible por él. Sustituye el archivo si existe.
pub fn write_plain_copy(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut f = options.open(path)?;
    f.write_all(data)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_by_extension() {
        assert!(matches!(image_format("Foto.JPG"), Some(ImageFormat::Jpeg)));
        assert!(matches!(image_format("a.png"), Some(ImageFormat::Png)));
        assert!(image_format("billete.pdf").is_none());
        assert!(image_format("sin_extension").is_none());
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(500), "500 B");
        assert_eq!(human_size(850 * 1024), "850 KB");
        assert_eq!(human_size(1_258_291), "1,2 MB");
    }

    #[test]
    fn refuses_big_files() {
        let dir = std::env::temp_dir().join(format!("notes-adjuntar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = dir.join("pequeño.txt");
        std::fs::write(&small, b"hola").unwrap();
        assert_eq!(&*read_for_attaching(&small).unwrap(), b"hola");
        let big = dir.join("grande.bin");
        let f = std::fs::File::create(&big).unwrap();
        f.set_len(MAX_ATTACHMENT_BYTES as u64 + 1).unwrap();
        assert!(read_for_attaching(&big).is_err());
        assert!(read_for_attaching(&dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pasted_image_extensions_and_names() {
        for fmt in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Webp,
            ImageFormat::Gif,
            ImageFormat::Bmp,
            ImageFormat::Tiff,
        ] {
            let ext = image_extension(fmt).expect("formato compatible");
            assert_eq!(image_format(&format!("x.{ext}")), Some(fmt));
        }
        assert_eq!(image_extension(ImageFormat::Svg), None);
        assert_eq!(image_extension(ImageFormat::Ico), None);
        assert_eq!(image_extension(ImageFormat::Pnm), None);

        // 5 de diciembre de 2026, 13:01:01 UTC.
        let ts = 1_796_472_000 + 3661;
        let first = pasted_image_name_at(ImageFormat::Png, ts, &[], crate::dates::utc_datetime);
        assert_eq!(first, "imagen-2026-12-05-130101.png");
        let second = pasted_image_name_at(
            ImageFormat::Png,
            ts,
            &[first.as_str()],
            crate::dates::utc_datetime,
        );
        assert_eq!(second, "imagen-2026-12-05-130101-2.png");
        let third = pasted_image_name_at(
            ImageFormat::Png,
            ts,
            &[first.as_str(), second.as_str()],
            crate::dates::utc_datetime,
        );
        assert_eq!(third, "imagen-2026-12-05-130101-3.png");
    }

    #[test]
    fn classifies_clipboard_entries_by_priority() {
        use gpui_kit::{ClipboardString, ExternalPaths, Image};

        let png = Image::from_bytes(ImageFormat::Png, vec![1, 2, 3, 4]);
        let svg = Image::from_bytes(ImageFormat::Svg, b"<svg/>".to_vec());

        // Imagen sola -> Image.
        match classify_entries(vec![ClipboardEntry::Image(png.clone())], |_| true) {
            PastePayload::Image { format, bytes } => {
                assert_eq!(format, ImageFormat::Png);
                assert_eq!(&*bytes, &[1, 2, 3, 4]);
            }
            _ => panic!("se esperaba Image"),
        }

        // Texto no vacío + imagen -> se prefiere el texto (p. ej. celdas copiadas).
        match classify_entries(
            vec![
                ClipboardEntry::String(ClipboardString::new("hola".into())),
                ClipboardEntry::Image(png.clone()),
            ],
            |_| true,
        ) {
            PastePayload::Text(t) => assert_eq!(t, "hola"),
            _ => panic!("se esperaba Text"),
        }

        // Texto vacío + imagen -> se toma la imagen.
        assert!(matches!(
            classify_entries(
                vec![
                    ClipboardEntry::String(ClipboardString::new(String::new())),
                    ClipboardEntry::Image(png.clone()),
                ],
                |_| true,
            ),
            PastePayload::Image {
                format: ImageFormat::Png,
                ..
            }
        ));

        let ext_paths = |items: &[&str]| ExternalPaths(items.iter().map(PathBuf::from).collect());

        // Todos los archivos externos son imágenes existentes -> ImagePaths.
        let img_paths = ext_paths(&["/tmp/a.png", "/tmp/b.JPG"]);
        match classify_entries(
            vec![
                ClipboardEntry::ExternalPaths(img_paths),
                ClipboardEntry::String(ClipboardString::new("a.png".into())),
            ],
            |_| true,
        ) {
            PastePayload::ImagePaths(paths) => assert_eq!(paths.len(), 2),
            _ => panic!("se esperaba ImagePaths"),
        }

        // Si algún archivo externo no es imagen o no es archivo -> cae a texto.
        let mixed = ext_paths(&["/tmp/a.png", "/tmp/doc.pdf"]);
        match classify_entries(
            vec![
                ClipboardEntry::ExternalPaths(mixed),
                ClipboardEntry::String(ClipboardString::new("doc.pdf".into())),
            ],
            |_| true,
        ) {
            PastePayload::Text(t) => assert_eq!(t, "doc.pdf"),
            _ => panic!("se esperaba Text para rutas mixtas"),
        }
        assert!(matches!(
            classify_entries(
                vec![ClipboardEntry::ExternalPaths(ext_paths(&[
                    "/tmp/carpeta.png"
                ]))],
                |_| false,
            ),
            PastePayload::Empty
        ));

        // Formato de imagen no compatible (SVG) -> UnsupportedImage; vacío -> Empty.
        assert!(matches!(
            classify_entries(vec![ClipboardEntry::Image(svg)], |_| true),
            PastePayload::UnsupportedImage
        ));
        assert!(matches!(
            classify_entries(
                vec![ClipboardEntry::Image(Image::from_bytes(
                    ImageFormat::Png,
                    Vec::new()
                ))],
                |_| true,
            ),
            PastePayload::Empty
        ));
    }
}

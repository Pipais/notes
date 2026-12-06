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
use std::path::Path;

use gpui_kit::ImageFormat;
use notes_core::{MAX_ATTACHMENT_BYTES, Zeroizing};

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

/// "850 KB", "1,2 MB".
pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{:.1} MB", b / KB / KB).replace('.', ",")
    }
}

/// Lee un archivo para adjuntarlo, comprobando antes el tamaño. El contenido queda en un
/// búfer que se borra al soltarlo.
pub fn read_for_attaching(path: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("no se pudo leer: {e}"))?;
    if !meta.is_file() {
        return Err("no es un archivo".into());
    }
    if meta.len() > MAX_ATTACHMENT_BYTES as u64 {
        return Err(format!(
            "pasa de {} (tiene {})",
            human_size(MAX_ATTACHMENT_BYTES as u64),
            human_size(meta.len())
        ));
    }
    let mut file = std::fs::File::open(path).map_err(|e| format!("no se pudo abrir: {e}"))?;
    // Capacidad exacta (y uno más para notar si creció): sin realojar copias sin borrar.
    let mut data = Zeroizing::new(Vec::with_capacity(meta.len() as usize + 1));
    std::io::Read::by_ref(&mut file)
        .take(MAX_ATTACHMENT_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("no se pudo leer: {e}"))?;
    if data.len() > MAX_ATTACHMENT_BYTES {
        return Err("es demasiado grande".into());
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
}

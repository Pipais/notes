use std::fmt;

#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Error de lectura o escritura del archivo.
    Io(std::io::Error),
    /// El archivo no es un baúl de `notes`.
    NotAVault,
    /// El baúl usa una versión del formato que esta versión no entiende.
    UnsupportedVersion(u16),
    /// Los parámetros de Argon2 del archivo están fuera de los límites aceptados.
    InvalidKdfParams,
    /// Contraseña incorrecta, o el archivo ha sido manipulado o está dañado.
    /// No se distinguen a propósito: no hay forma segura de hacerlo.
    WrongPasswordOrCorrupted,
    /// El contenido descifrado no tiene un formato válido.
    Malformed,
    /// La contraseña está vacía.
    EmptyPassword,
    /// No se encontró una nota con ese identificador.
    NoteNotFound,
    /// No se encontró una carpeta con ese identificador.
    FolderNotFound,
    /// Una carpeta no puede ir dentro de sí misma ni de una de sus subcarpetas.
    FolderInsideItself,
    /// No se encontró un adjunto con ese identificador en esa nota.
    AttachmentNotFound,
    /// El adjunto pasa del tamaño máximo (`MAX_ATTACHMENT_BYTES`), o la copia con los
    /// adjuntos dentro pasaría del tamaño máximo de un baúl.
    AttachmentTooLarge,
    /// Fallo del generador de números aleatorios del sistema.
    Rng,
    /// La contraseña **sí** se cambió, pero no se pudo reemplazar ni borrar la copia
    /// `.bak`, que todavía se abre con la contraseña anterior.
    OldBackupRemains(std::io::Error),
    /// El baúl ya está abierto en otra instancia o ventana de `notes`.
    AlreadyOpen,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "error de E/S: {e}"),
            Error::NotAVault => f.write_str("el archivo no es un baúl de notes"),
            Error::UnsupportedVersion(v) => write!(f, "versión de baúl no soportada: {v}"),
            Error::InvalidKdfParams => f.write_str("parámetros de derivación de clave no válidos"),
            Error::WrongPasswordOrCorrupted => f.write_str("contraseña incorrecta o baúl dañado"),
            Error::Malformed => f.write_str("contenido del baúl mal formado"),
            Error::EmptyPassword => f.write_str("la contraseña no puede estar vacía"),
            Error::NoteNotFound => f.write_str("nota no encontrada"),
            Error::FolderNotFound => f.write_str("carpeta no encontrada"),
            Error::FolderInsideItself => {
                f.write_str("una carpeta no puede ir dentro de sí misma ni de sus subcarpetas")
            }
            Error::AttachmentNotFound => f.write_str("adjunto no encontrado"),
            Error::AttachmentTooLarge => f.write_str("el adjunto es demasiado grande"),
            Error::Rng => f.write_str("no se pudieron obtener bytes aleatorios del sistema"),
            Error::OldBackupRemains(e) => write!(
                f,
                "la contraseña se cambió, pero queda una copia .bak que se abre con la \
                 anterior ({e})"
            ),
            Error::AlreadyOpen => f.write_str("el baúl ya está abierto en otra ventana"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) | Error::OldBackupRemains(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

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
    /// Fallo del generador de números aleatorios del sistema.
    Rng,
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
            Error::Rng => f.write_str("no se pudieron obtener bytes aleatorios del sistema"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

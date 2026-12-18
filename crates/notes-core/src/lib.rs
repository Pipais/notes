//! Núcleo de `notes`: formato del baúl y cifrado.
//!
//! # Modelo
//!
//! - De la contraseña se deriva una clave de cifrado de claves (KEK) con **Argon2id**.
//! - La KEK protege una **clave maestra** aleatoria de 256 bits. Cambiar la contraseña
//!   genera también una clave maestra nueva, para que la contraseña anterior y una copia
//!   antigua del baúl no sirvan para descifrar las versiones posteriores.
//! - Todas las notas (títulos incluidos) se serializan juntas y se cifran con
//!   **XChaCha20-Poly1305** bajo la clave maestra. Cifrar el conjunto entero oculta
//!   también cuántas notas hay y cuánto ocupa cada una.
//! - La cabecera (versión y parámetros de Argon2) va como datos asociados (AAD) en ambos
//!   cifrados: cualquier manipulación hace fallar el descifrado.
//!
//! Este crate no hace nada específico de ningún sistema operativo; la protección de la
//! memoria del proceso (no volcados, no depuración, no swap) vive en la aplicación.

mod attachment;
mod codec;
mod crypto;
mod error;
mod format;
mod note;
mod vault;

pub use attachment::{Attachment, AttachmentId, MAX_ATTACHMENT_BYTES};
pub use error::Error;
pub use format::KdfParams;
pub use note::{Folder, FolderId, Note, NoteId, SortOrder};
pub use vault::{
    DeletedNotes, FolderRemoval, NewKeys, PasswordChange, Recovery, SharedNote, Vault,
};
pub use zeroize::Zeroizing;

//! Adjuntos de las notas.
//!
//! Cada adjunto se guarda en su propio archivo, en la carpeta `<baúl>.adjuntos` junto al
//! baúl, cifrado con XChaCha20-Poly1305 bajo una **clave propia** aleatoria. Esa clave, el
//! nombre del archivo original y su tamaño viajan dentro del contenido cifrado del baúl,
//! con la nota. Así:
//!
//! - Cada autoguardado no vuelve a cifrar los adjuntos (pueden ser grandes).
//! - Cambiar la contraseña no obliga a tocarlos: sus claves van dentro del baúl, que sí
//!   se vuelve a cifrar con la clave maestra nueva.
//! - En el disco solo se ve cuántos adjuntos hay y cuánto ocupan, redondeado a bloques de
//!   64 KiB; no sus nombres ni su contenido. El archivo se llama como su identificador
//!   aleatorio.
//!
//! Formato de cada archivo:
//!
//! ```text
//! 24      nonce
//! n       contenido cifrado: el original rellenado con ceros hasta un múltiplo de
//!         64 KiB, más 16 bytes de etiqueta. AAD: "notes-adjunto-v1" e id del adjunto.
//! ```

use std::fmt;

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::Error;
use crate::crypto::{self, KEY_LEN, NONCE_LEN, TAG_LEN};

/// Tamaño máximo de un adjunto. Se cifra y se descifra entero en memoria (nunca en claro
/// en el disco), así que no conviene que sea enorme.
pub const MAX_ATTACHMENT_BYTES: usize = 50 * 1024 * 1024;
/// El relleno oculta el tamaño exacto de cada adjunto.
const PAD_BLOCK: usize = 64 * 1024;
const AAD_PREFIX: &[u8] = b"notes-adjunto-v1";
/// Tamaño máximo de un archivo de adjunto en el disco.
pub(crate) const MAX_FILE_LEN: usize =
    NONCE_LEN + MAX_ATTACHMENT_BYTES.div_ceil(PAD_BLOCK) * PAD_BLOCK + TAG_LEN;

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AttachmentId(pub(crate) [u8; 16]);

impl AttachmentId {
    pub(crate) fn random() -> Result<Self, Error> {
        let mut id = [0u8; 16];
        crypto::fill_random(&mut id)?;
        Ok(Self(id))
    }

    /// Nombre del archivo en la carpeta de adjuntos: el identificador en hexadecimal.
    pub(crate) fn file_name(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl fmt::Debug for AttachmentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AttachmentId({})", self.file_name())
    }
}

/// Un adjunto de una nota. La clave y el nombre se borran de memoria al soltarlo y no
/// aparecen en `Debug`.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct Attachment {
    #[zeroize(skip)]
    pub(crate) id: AttachmentId,
    pub(crate) key: [u8; KEY_LEN],
    /// Tamaño del original, en bytes.
    pub(crate) size: u64,
    /// Cuándo se adjuntó (segundos desde la época Unix).
    pub(crate) added: u64,
    /// Nombre del archivo original.
    pub(crate) name: String,
}

impl Attachment {
    pub fn id(&self) -> AttachmentId {
        self.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn size(&self) -> u64 {
        self.size
    }
    pub fn added(&self) -> u64 {
        self.added
    }

    pub(crate) fn new(name: String, size: usize) -> Result<Self, Error> {
        Ok(Self {
            id: AttachmentId::random()?,
            key: *crypto::random_key()?,
            size: size as u64,
            added: crate::note::now(),
            name,
        })
    }

    fn aad(&self) -> Vec<u8> {
        let mut aad = Vec::with_capacity(AAD_PREFIX.len() + 16);
        aad.extend_from_slice(AAD_PREFIX);
        aad.extend_from_slice(&self.id.0);
        aad
    }

    /// Cifra el contenido del adjunto tal como se guarda en su archivo.
    pub(crate) fn seal(&self, data: &[u8]) -> Result<Vec<u8>, Error> {
        if data.len() > MAX_ATTACHMENT_BYTES {
            return Err(Error::AttachmentTooLarge);
        }
        if data.len() as u64 != self.size {
            return Err(Error::Malformed);
        }
        let padded_len = data.len().div_ceil(PAD_BLOCK).max(1) * PAD_BLOCK;
        // Capacidad exacta: una realocación dejaría una copia del original sin borrar.
        let mut padded = Zeroizing::new(Vec::with_capacity(padded_len));
        padded.extend_from_slice(data);
        padded.resize(padded_len, 0);
        let nonce = crypto::random_nonce()?;
        let sealed = crypto::seal(&self.key, &nonce, &padded, &self.aad())?;
        let mut out = Vec::with_capacity(NONCE_LEN + sealed.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Descifra el contenido de su archivo y le quita el relleno.
    pub(crate) fn open(&self, file: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
        if file.len() < NONCE_LEN + TAG_LEN || file.len() > MAX_FILE_LEN {
            return Err(Error::WrongPasswordOrCorrupted);
        }
        let (nonce, sealed) = file.split_at(NONCE_LEN);
        let nonce: [u8; NONCE_LEN] = nonce.try_into().unwrap();
        let mut plain = crypto::open(&self.key, &nonce, sealed, &self.aad())?;
        let size = usize::try_from(self.size).map_err(|_| Error::Malformed)?;
        if size > plain.len() || plain[size..].iter().any(|&b| b != 0) {
            return Err(Error::Malformed);
        }
        // Al acortar, los bytes del relleno (ceros) quedan en la capacidad; el resto se
        // borra al soltarlo.
        plain.truncate(size);
        Ok(plain)
    }
}

impl fmt::Debug for Attachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attachment")
            .field("id", &self.id)
            .field("size", &self.size)
            .field("name", &"<oculto>")
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_and_open() {
        let data = b"contenido del adjunto";
        let a = Attachment::new("nota.txt".into(), data.len()).unwrap();
        let file = a.seal(data).unwrap();
        // Rellenado a 64 KiB: el tamaño exacto no se ve.
        assert_eq!(file.len(), NONCE_LEN + PAD_BLOCK + TAG_LEN);
        assert_eq!(&*a.open(&file).unwrap(), data);
    }

    #[test]
    fn other_key_or_id_fails() {
        let a = Attachment::new("a".into(), 3).unwrap();
        let file = a.seal(b"abc").unwrap();
        let b = Attachment::new("a".into(), 3).unwrap();
        assert!(b.open(&file).is_err());
        // Misma clave, otro id: el AAD no coincide.
        let mut c = a.clone();
        c.id = AttachmentId::random().unwrap();
        assert!(c.open(&file).is_err());
        let mut tampered = file.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(a.open(&tampered).is_err());
    }

    #[test]
    fn rejects_too_large() {
        let a = Attachment::new("grande".into(), MAX_ATTACHMENT_BYTES + 1).unwrap();
        assert!(matches!(
            a.seal(&vec![0; MAX_ATTACHMENT_BYTES + 1]),
            Err(Error::AttachmentTooLarge)
        ));
    }
}

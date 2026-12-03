use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use zeroize::{Zeroize, ZeroizeOnDrop};

/// Identificador aleatorio de 128 bits.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NoteId(pub(crate) [u8; 16]);

impl NoteId {
    pub(crate) fn random() -> Result<Self, crate::Error> {
        let mut id = [0u8; 16];
        crate::crypto::fill_random(&mut id)?;
        Ok(NoteId(id))
    }
}

impl fmt::Display for NoteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for NoteId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "NoteId({self})")
    }
}

/// Una nota descifrada. Su contenido se borra de memoria al soltarla.
///
/// `Debug` no muestra el título ni el cuerpo para que no acaben en logs por accidente.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct Note {
    #[zeroize(skip)]
    pub(crate) id: NoteId,
    /// Segundos desde la época Unix.
    pub(crate) created: u64,
    pub(crate) updated: u64,
    pub(crate) title: String,
    pub(crate) body: String,
}

impl Note {
    pub fn id(&self) -> NoteId {
        self.id
    }
    pub fn created(&self) -> u64 {
        self.created
    }
    pub fn updated(&self) -> u64 {
        self.updated
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn body(&self) -> &str {
        &self.body
    }
}

impl fmt::Debug for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Note")
            .field("id", &self.id)
            .field("created", &self.created)
            .field("updated", &self.updated)
            .field("title", &"<oculto>")
            .field("body", &"<oculto>")
            .finish()
    }
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

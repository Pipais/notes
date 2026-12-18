use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::attachment::Attachment;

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

/// Identificador aleatorio de 128 bits de una carpeta.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FolderId(pub(crate) [u8; 16]);

impl FolderId {
    pub(crate) fn random() -> Result<Self, crate::Error> {
        let mut id = [0u8; 16];
        crate::crypto::fill_random(&mut id)?;
        Ok(FolderId(id))
    }
}

impl fmt::Debug for FolderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FolderId(")?;
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        write!(f, ")")
    }
}

/// Una carpeta. Su nombre se borra de memoria al soltarla y no aparece en `Debug`.
#[derive(Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct Folder {
    #[zeroize(skip)]
    pub(crate) id: FolderId,
    pub(crate) created: u64,
    /// Carpeta madre, o `None` si está en el primer nivel. Las versiones del formato
    /// anteriores a las subcarpetas ya lo guardaban (siempre `None`).
    #[zeroize(skip)]
    pub(crate) parent: Option<FolderId>,
    pub(crate) name: String,
}

impl Folder {
    pub fn id(&self) -> FolderId {
        self.id
    }
    pub fn created(&self) -> u64 {
        self.created
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Carpeta madre, o `None` si está en el primer nivel.
    pub fn parent(&self) -> Option<FolderId> {
        self.parent
    }
}

impl fmt::Debug for Folder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Folder")
            .field("id", &self.id)
            .field("name", &"<oculto>")
            .finish_non_exhaustive()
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
    /// Carpeta en la que está, o `None` si está suelta.
    #[zeroize(skip)]
    pub(crate) folder: Option<FolderId>,
    /// Cuándo se mandó a la papelera (segundos desde la época Unix), o `None`.
    #[zeroize(skip)]
    pub(crate) deleted: Option<u64>,
    /// Fijada arriba de su lista.
    #[zeroize(skip)]
    pub(crate) pinned: bool,
    pub(crate) title: String,
    pub(crate) body: String,
    /// Adjuntos (ver attachment.rs).
    pub(crate) attachments: Vec<Attachment>,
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
    pub fn folder(&self) -> Option<FolderId> {
        self.folder
    }
    /// Cuándo se mandó a la papelera, si está en ella.
    pub fn deleted_at(&self) -> Option<u64> {
        self.deleted
    }
    pub fn in_trash(&self) -> bool {
        self.deleted.is_some()
    }
    pub fn pinned(&self) -> bool {
        self.pinned
    }
    pub fn attachments(&self) -> &[Attachment] {
        &self.attachments
    }
}

/// Cómo se ordenan las notas en la lista. Se guarda en el baúl.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    /// La última cambiada, primero.
    #[default]
    Modified,
    /// La última creada, primero.
    Created,
    /// Por título, de la A a la Z.
    Title,
}

impl SortOrder {
    pub const ALL: [SortOrder; 3] = [SortOrder::Modified, SortOrder::Created, SortOrder::Title];

    pub(crate) fn to_byte(self) -> u8 {
        match self {
            SortOrder::Modified => 0,
            SortOrder::Created => 1,
            SortOrder::Title => 2,
        }
    }

    pub(crate) fn from_byte(b: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.to_byte() == b)
    }
}

impl fmt::Debug for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Note")
            .field("id", &self.id)
            .field("created", &self.created)
            .field("updated", &self.updated)
            .field("folder", &self.folder)
            .field("deleted", &self.deleted)
            .field("pinned", &self.pinned)
            .field("attachments", &self.attachments.len())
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

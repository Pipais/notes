//! Serialización del contenido en claro (ajustes, carpetas y notas) antes de cifrarlo.
//!
//! Siempre se escribe la versión 5. Las anteriores se siguen leyendo, porque un usuario
//! nunca debe perder un baúl por actualizar. La versión es la de la cabecera del archivo
//! ([`crate::format::VERSION`]).
//!
//! Versión 5:
//!
//! ```text
//! u64     longitud del contenido útil (sin el relleno)
//! u8+4    autobloqueo: 1 y segundos sin actividad (u32), o 0 y ceros si solo se bloquea
//!         al suspender o al bloquear la pantalla
//! u8      orden de las notas: 0 última modificación, 1 creación, 2 título
//! u32     número de carpetas
//! por carpeta:
//!   16    id
//!   u64   creada
//!   u8+16 carpeta madre: 1 e id, o 0 y ceros (reservado para subcarpetas)
//!   u32   longitud del nombre, nombre (UTF-8)
//! u32     número de notas
//! por nota:
//!   16    id
//!   u64   creada
//!   u64   modificada
//!   u8+16 carpeta: 1 e id, o 0 y ceros si está suelta
//!   u8+8  en la papelera: 1 y fecha (u64), o 0 y ceros
//!   u8    fijada: 1 o 0
//!   u32   longitud del título, título (UTF-8)
//!   u32   longitud del cuerpo, cuerpo (UTF-8)
//!   u32   número de adjuntos
//!   por adjunto (ver attachment.rs):
//!     16    id (y nombre de su archivo)
//!     32    clave
//!     u64   tamaño del original
//!     u64   adjuntado
//!     u32   longitud del nombre, nombre (UTF-8)
//! u32     número de adjuntos incluidos (solo en copias y notas compartidas; si no, 0)
//! por adjunto incluido:
//!   16    id
//!   u64   longitud, y el archivo del adjunto tal cual (ya cifrado con su clave)
//! relleno con ceros hasta un múltiplo de PAD_BLOCK
//! ```
//!
//! Versión 4: igual, pero sin adjuntos (ni por nota ni incluidos).
//!
//! Versión 3: igual, pero sin el orden (se toma el de por defecto) ni el campo de fijada
//! (ninguna lo está).
//!
//! Versión 2: como la 3, pero sin el autobloqueo (se toma [`DEFAULT_AUTO_LOCK_SECS`]).
//!
//! Versión 1: como la 2, pero sin carpetas (no hay número de carpetas) y cada nota sin
//! los campos de carpeta y papelera.
//!
//! Los ajustes van dentro del contenido cifrado y no en un archivo aparte para que otro
//! programa no pueda cambiarlos: un archivo sin cifrar se puede editar para alargar el
//! autobloqueo; esto no, sin la contraseña.
//!
//! El relleno evita que el tamaño del archivo revele con precisión cuánto has escrito.
//! El búfer se reserva con el tamaño exacto desde el principio para que nunca se
//! realoje: una realocación dejaría una copia del texto en claro sin borrar.

use zeroize::Zeroizing;

use crate::Error;
use crate::attachment::{Attachment, AttachmentId};
use crate::note::{Folder, FolderId, Note, NoteId, SortOrder};

pub const PAD_BLOCK: usize = 4096;

/// Autobloqueo de los baúles de versiones que no lo guardaban, y de los nuevos.
pub const DEFAULT_AUTO_LOCK_SECS: u32 = 5 * 60;

/// Ajustes del baúl, guardados cifrados con las notas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Segundos sin actividad tras los que la app bloquea el baúl. `None`: solo al
    /// suspender el Mac o bloquear la pantalla.
    pub auto_lock_secs: Option<u32>,
    /// Orden de la lista de notas.
    pub sort: SortOrder,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_lock_secs: Some(DEFAULT_AUTO_LOCK_SECS),
            sort: SortOrder::default(),
        }
    }
}

/// Lo que hay dentro de un baúl.
pub struct Content {
    pub settings: Settings,
    pub folders: Vec<Folder>,
    pub notes: Vec<Note>,
    /// Archivos de adjuntos metidos dentro (copias y notas compartidas), tal como se
    /// guardan en el disco: cifrados con su propia clave.
    pub included: Vec<(AttachmentId, Vec<u8>)>,
}

/// Tamaño mínimo de cada registro en la versión 2: acota las reservas ante datos hostiles.
const AUTO_LOCK_LEN: usize = 1 + 4;
const SETTINGS_LEN: usize = AUTO_LOCK_LEN + 1;
const MIN_FOLDER_LEN: usize = 16 + 8 + 17 + 4;
const MIN_NOTE_LEN: usize = 16 + 8 + 8 + 17 + 9 + 1 + 4 + 4 + 4;
const MIN_NOTE_LEN_V4: usize = 16 + 8 + 8 + 17 + 9 + 1 + 4 + 4;
const MIN_NOTE_LEN_V2: usize = 16 + 8 + 8 + 17 + 9 + 4 + 4;
const MIN_ATTACHMENT_LEN: usize = 16 + 32 + 8 + 8 + 4;
const MIN_INCLUDED_LEN: usize = 16 + 8;
const MIN_NOTE_LEN_V1: usize = 16 + 8 + 8 + 4 + 4;

fn encoded_len(folders: &[Folder], notes: &[Note], included: &[(AttachmentId, &[u8])]) -> usize {
    8 + SETTINGS_LEN
        + 4
        + folders
            .iter()
            .map(|f| MIN_FOLDER_LEN + f.name.len())
            .sum::<usize>()
        + 4
        + notes
            .iter()
            .map(|n| {
                MIN_NOTE_LEN
                    + n.title.len()
                    + n.body.len()
                    + n.attachments
                        .iter()
                        .map(|a| MIN_ATTACHMENT_LEN + a.name.len())
                        .sum::<usize>()
            })
            .sum::<usize>()
        + 4
        + included
            .iter()
            .map(|(_, bytes)| MIN_INCLUDED_LEN + bytes.len())
            .sum::<usize>()
}

/// `included`: archivos de adjuntos que van dentro (solo en copias y notas compartidas).
pub fn encode(
    settings: &Settings,
    folders: &[Folder],
    notes: &[Note],
    included: &[(AttachmentId, &[u8])],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let content_len = encoded_len(folders, notes, included);
    let padded_len = content_len.div_ceil(PAD_BLOCK).max(1) * PAD_BLOCK;
    let mut out = Zeroizing::new(Vec::with_capacity(padded_len));

    let count = |n: usize| u32::try_from(n).map_err(|_| Error::Malformed);
    let put_str = |out: &mut Vec<u8>, s: &str| -> Result<(), Error> {
        let len = u32::try_from(s.len()).map_err(|_| Error::Malformed)?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(s.as_bytes());
        Ok(())
    };
    let put_id = |out: &mut Vec<u8>, id: Option<FolderId>| match id {
        Some(id) => {
            out.push(1);
            out.extend_from_slice(&id.0);
        }
        None => out.extend_from_slice(&[0; 17]),
    };

    out.extend_from_slice(&(content_len as u64).to_le_bytes());
    match settings.auto_lock_secs {
        Some(secs) => {
            out.push(1);
            out.extend_from_slice(&secs.to_le_bytes());
        }
        None => out.extend_from_slice(&[0; AUTO_LOCK_LEN]),
    }
    out.push(settings.sort.to_byte());
    out.extend_from_slice(&count(folders.len())?.to_le_bytes());
    for f in folders {
        out.extend_from_slice(&f.id.0);
        out.extend_from_slice(&f.created.to_le_bytes());
        put_id(&mut out, f.parent);
        put_str(&mut out, &f.name)?;
    }
    out.extend_from_slice(&count(notes.len())?.to_le_bytes());
    for n in notes {
        out.extend_from_slice(&n.id.0);
        out.extend_from_slice(&n.created.to_le_bytes());
        out.extend_from_slice(&n.updated.to_le_bytes());
        put_id(&mut out, n.folder);
        match n.deleted {
            Some(t) => {
                out.push(1);
                out.extend_from_slice(&t.to_le_bytes());
            }
            None => out.extend_from_slice(&[0; 9]),
        }
        out.push(u8::from(n.pinned));
        put_str(&mut out, &n.title)?;
        put_str(&mut out, &n.body)?;
        out.extend_from_slice(&count(n.attachments.len())?.to_le_bytes());
        for a in &n.attachments {
            out.extend_from_slice(&a.id.0);
            out.extend_from_slice(&a.key);
            out.extend_from_slice(&a.size.to_le_bytes());
            out.extend_from_slice(&a.added.to_le_bytes());
            put_str(&mut out, &a.name)?;
        }
    }
    out.extend_from_slice(&count(included.len())?.to_le_bytes());
    for (id, bytes) in included {
        out.extend_from_slice(&id.0);
        out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    debug_assert_eq!(out.len(), content_len);
    out.resize(padded_len, 0);
    debug_assert_eq!(out.capacity(), padded_len, "el búfer no debe realojarse");
    Ok(out)
}

struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        if self.buf.len() < n {
            return Err(Error::Malformed);
        }
        let (head, tail) = self.buf.split_at(n);
        self.buf = tail;
        Ok(head)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn id(&mut self) -> Result<[u8; 16], Error> {
        Ok(self.take(16)?.try_into().unwrap())
    }
    /// Una marca (0 o 1) seguida de `n` bytes, que deben ser ceros si la marca es 0.
    /// Así cada contenido tiene una única codificación posible.
    fn optional(&mut self, n: usize) -> Result<Option<&'a [u8]>, Error> {
        let flag = self.u8()?;
        let bytes = self.take(n)?;
        match flag {
            0 if bytes.iter().all(|&b| b == 0) => Ok(None),
            1 => Ok(Some(bytes)),
            _ => Err(Error::Malformed),
        }
    }
    /// Un byte que solo puede ser 0 o 1.
    fn flag(&mut self) -> Result<bool, Error> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Malformed),
        }
    }
    fn folder_id(&mut self) -> Result<Option<FolderId>, Error> {
        Ok(self.optional(16)?.map(|b| FolderId(b.try_into().unwrap())))
    }
    fn string(&mut self) -> Result<String, Error> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        // Copia directa a un String del tamaño justo; no queda ningún intermedio.
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| Error::Malformed)
    }
    /// Número de registros, comprobando que caben en lo que queda (cada uno ocupa al
    /// menos `min_len` bytes). Acota la reserva de memoria ante datos hostiles.
    fn count(&mut self, min_len: usize) -> Result<usize, Error> {
        let count = self.u32()? as usize;
        if count > self.buf.len() / min_len {
            return Err(Error::Malformed);
        }
        Ok(count)
    }
}

/// Descifrado ya el contenido, lo interpreta según la versión del archivo.
pub fn decode(plain: &[u8], version: u16) -> Result<Content, Error> {
    let mut r = Reader { buf: plain };
    let content_len = usize::try_from(r.u64()?).map_err(|_| Error::Malformed)?;
    if content_len < 8 || content_len > plain.len() || plain[content_len..].iter().any(|&b| b != 0)
    {
        return Err(Error::Malformed);
    }
    let mut r = Reader {
        buf: &plain[8..content_len],
    };
    let content = match version {
        1 => Content {
            settings: Settings::default(),
            folders: Vec::new(),
            notes: decode_notes_v1(&mut r)?,
            included: Vec::new(),
        },
        2 => Content {
            settings: Settings::default(),
            folders: decode_folders(&mut r)?,
            notes: decode_notes(&mut r, 2)?,
            included: Vec::new(),
        },
        3 => Content {
            settings: Settings {
                auto_lock_secs: decode_auto_lock(&mut r)?,
                sort: SortOrder::default(),
            },
            folders: decode_folders(&mut r)?,
            notes: decode_notes(&mut r, 3)?,
            included: Vec::new(),
        },
        4 | 5 => Content {
            settings: Settings {
                auto_lock_secs: decode_auto_lock(&mut r)?,
                sort: SortOrder::from_byte(r.u8()?).ok_or(Error::Malformed)?,
            },
            folders: decode_folders(&mut r)?,
            notes: decode_notes(&mut r, version)?,
            included: if version >= 5 {
                decode_included(&mut r)?
            } else {
                Vec::new()
            },
        },
        v => return Err(Error::UnsupportedVersion(v)),
    };
    if !r.buf.is_empty() {
        return Err(Error::Malformed);
    }
    Ok(content)
}

fn decode_auto_lock(r: &mut Reader<'_>) -> Result<Option<u32>, Error> {
    Ok(r.optional(4)?
        .map(|b| u32::from_le_bytes(b.try_into().unwrap())))
}

fn decode_folders(r: &mut Reader<'_>) -> Result<Vec<Folder>, Error> {
    let count = r.count(MIN_FOLDER_LEN)?;
    let mut folders = Vec::with_capacity(count);
    for _ in 0..count {
        folders.push(Folder {
            id: FolderId(r.id()?),
            created: r.u64()?,
            parent: r.folder_id()?,
            name: r.string()?,
        });
    }
    Ok(folders)
}

/// Notas de la versión 2 en adelante; `with_pin`, desde la 4 (llevan el campo de fijada).
/// Notas de la versión 2 en adelante: la 4 añade el campo de fijada y la 5, los adjuntos.
fn decode_notes(r: &mut Reader<'_>, version: u16) -> Result<Vec<Note>, Error> {
    let with_pin = version >= 4;
    let with_attachments = version >= 5;
    let count = r.count(match version {
        5.. => MIN_NOTE_LEN,
        4 => MIN_NOTE_LEN_V4,
        _ => MIN_NOTE_LEN_V2,
    })?;
    let mut notes = Vec::with_capacity(count);
    for _ in 0..count {
        notes.push(Note {
            id: NoteId(r.id()?),
            created: r.u64()?,
            updated: r.u64()?,
            folder: r.folder_id()?,
            deleted: r
                .optional(8)?
                .map(|b| u64::from_le_bytes(b.try_into().unwrap())),
            pinned: with_pin && r.flag()?,
            title: r.string()?,
            body: r.string()?,
            attachments: if with_attachments {
                decode_attachments(r)?
            } else {
                Vec::new()
            },
        });
    }
    Ok(notes)
}

fn decode_attachments(r: &mut Reader<'_>) -> Result<Vec<Attachment>, Error> {
    let count = r.count(MIN_ATTACHMENT_LEN)?;
    let mut attachments = Vec::with_capacity(count);
    for _ in 0..count {
        let id = AttachmentId(r.id()?);
        let key: [u8; 32] = r.take(32)?.try_into().unwrap();
        attachments.push(Attachment {
            id,
            key,
            size: r.u64()?,
            added: r.u64()?,
            name: r.string()?,
        });
    }
    Ok(attachments)
}

fn decode_included(r: &mut Reader<'_>) -> Result<Vec<(AttachmentId, Vec<u8>)>, Error> {
    let count = r.count(MIN_INCLUDED_LEN)?;
    let mut included = Vec::with_capacity(count);
    for _ in 0..count {
        let id = AttachmentId(r.id()?);
        let len = usize::try_from(r.u64()?).map_err(|_| Error::Malformed)?;
        included.push((id, r.take(len)?.to_vec()));
    }
    Ok(included)
}

fn decode_notes_v1(r: &mut Reader<'_>) -> Result<Vec<Note>, Error> {
    let count = r.count(MIN_NOTE_LEN_V1)?;
    let mut notes = Vec::with_capacity(count);
    for _ in 0..count {
        notes.push(Note {
            id: NoteId(r.id()?),
            created: r.u64()?,
            updated: r.u64()?,
            folder: None,
            deleted: None,
            pinned: false,
            title: r.string()?,
            body: r.string()?,
            attachments: Vec::new(),
        });
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn note(title: &str, body: &str) -> Note {
        Note {
            id: NoteId([7; 16]),
            created: 1,
            updated: 2,
            folder: None,
            deleted: None,
            pinned: false,
            title: title.into(),
            body: body.into(),
            attachments: Vec::new(),
        }
    }

    fn folder(name: &str) -> Folder {
        Folder {
            id: FolderId([9; 16]),
            created: 3,
            parent: None,
            name: name.into(),
        }
    }

    #[test]
    fn empty_roundtrip_is_one_block() {
        let enc = encode(&Settings::default(), &[], &[], &[]).unwrap();
        assert_eq!(enc.len(), PAD_BLOCK);
        let c = decode(&enc, 5).unwrap();
        assert!(c.folders.is_empty() && c.notes.is_empty());
        assert_eq!(c.settings, Settings::default());
    }

    #[test]
    fn folders_and_trash_roundtrip() {
        let f = folder("Viajes");
        let mut a = note("en carpeta", "x");
        a.folder = Some(f.id);
        let mut b = note("en la papelera", "y");
        b.deleted = Some(1_700_000_000);
        let c = note("suelta", "z");
        let enc = encode(
            &Settings::default(),
            std::slice::from_ref(&f),
            &[a.clone(), b.clone(), c.clone()],
            &[],
        )
        .unwrap();
        let content = decode(&enc, 5).unwrap();
        assert_eq!(content.folders, vec![f]);
        assert_eq!(content.notes, vec![a, b, c]);
    }

    /// Contenido v1 escrito a mano, como lo escribía la versión anterior.
    #[test]
    fn decodes_v1() {
        let (title, body) = ("Título", "Cuerpo");
        let content_len = 8 + 4 + 16 + 8 + 8 + 4 + title.len() + 4 + body.len();
        let mut v1 = Vec::new();
        v1.extend_from_slice(&(content_len as u64).to_le_bytes());
        v1.extend_from_slice(&1u32.to_le_bytes());
        v1.extend_from_slice(&[7; 16]);
        v1.extend_from_slice(&1u64.to_le_bytes());
        v1.extend_from_slice(&2u64.to_le_bytes());
        for s in [title, body] {
            v1.extend_from_slice(&(s.len() as u32).to_le_bytes());
            v1.extend_from_slice(s.as_bytes());
        }
        v1.resize(PAD_BLOCK, 0);
        let c = decode(&v1, 1).unwrap();
        assert!(c.folders.is_empty());
        assert_eq!(c.notes, vec![note(title, body)]);
        assert_eq!(c.settings, Settings::default());
    }

    #[test]
    fn settings_roundtrip() {
        for auto_lock_secs in [None, Some(60), Some(3600)] {
            for sort in SortOrder::ALL {
                let settings = Settings {
                    auto_lock_secs,
                    sort,
                };
                let enc = encode(&settings, &[], &[note("t", "b")], &[]).unwrap();
                assert_eq!(decode(&enc, 5).unwrap().settings, settings);
            }
        }
    }

    #[test]
    fn attachments_and_included_roundtrip() {
        let mut n = note("con adjuntos", "x");
        let a = Attachment::new("foto.jpg".into(), 4).unwrap();
        let id = a.id;
        n.attachments.push(a);
        n.attachments
            .push(Attachment::new("otro.pdf".into(), 9).unwrap());
        let blob = vec![7u8; 100];
        let enc = encode(&Settings::default(), &[], &[n.clone()], &[(id, &blob)]).unwrap();
        let c = decode(&enc, 5).unwrap();
        assert_eq!(c.notes, vec![n]);
        assert_eq!(c.included, vec![(id, blob)]);
    }

    #[test]
    fn pinned_roundtrip() {
        let mut a = note("fijada", "x");
        a.pinned = true;
        let b = note("normal", "y");
        let enc = encode(&Settings::default(), &[], &[a.clone(), b.clone()], &[]).unwrap();
        assert_eq!(decode(&enc, 5).unwrap().notes, vec![a, b]);
    }

    /// Contenido de la versión 2 o 3 escrito a mano, como lo escribía el código anterior:
    /// una nota suelta, y en la 3 el autobloqueo.
    fn old_content(version: u16, auto_lock: Option<u32>) -> Vec<u8> {
        let (title, body) = ("t", "b");
        let mut c = Vec::new();
        c.extend_from_slice(&[0; 8]);
        if version == 3 {
            match auto_lock {
                Some(s) => {
                    c.push(1);
                    c.extend_from_slice(&s.to_le_bytes());
                }
                None => c.extend_from_slice(&[0; 5]),
            }
        }
        c.extend_from_slice(&0u32.to_le_bytes()); // carpetas
        c.extend_from_slice(&1u32.to_le_bytes()); // notas
        c.extend_from_slice(&[7; 16]);
        c.extend_from_slice(&1u64.to_le_bytes());
        c.extend_from_slice(&2u64.to_le_bytes());
        c.extend_from_slice(&[0; 17]); // sin carpeta
        c.extend_from_slice(&[0; 9]); // no está en la papelera
        for s in [title, body] {
            c.extend_from_slice(&(s.len() as u32).to_le_bytes());
            c.extend_from_slice(s.as_bytes());
        }
        let len = c.len() as u64;
        c[..8].copy_from_slice(&len.to_le_bytes());
        c.resize(PAD_BLOCK, 0);
        c
    }

    #[test]
    fn decodes_v2_and_v3_with_defaults() {
        let c = decode(&old_content(2, None), 2).unwrap();
        assert_eq!(c.notes, vec![note("t", "b")]);
        assert_eq!(c.settings, Settings::default());

        let c = decode(&old_content(3, Some(900)), 3).unwrap();
        assert_eq!(c.notes, vec![note("t", "b")]);
        assert_eq!(c.settings.auto_lock_secs, Some(900));
        assert_eq!(c.settings.sort, SortOrder::default());
        assert!(!c.notes[0].pinned);
    }

    #[test]
    fn rejects_bad_sort_and_pin_bytes() {
        let mut enc = encode(&Settings::default(), &[], &[note("t", "b")], &[]).unwrap();
        enc[8 + AUTO_LOCK_LEN] = 3;
        assert!(matches!(decode(&enc, 5), Err(Error::Malformed)));
        let mut enc = encode(&Settings::default(), &[], &[note("t", "b")], &[]).unwrap();
        let pin_at = 8 + SETTINGS_LEN + 4 + 4 + 16 + 8 + 8 + 17 + 9;
        enc[pin_at] = 2;
        assert!(matches!(decode(&enc, 5), Err(Error::Malformed)));
    }

    #[test]
    fn rejects_unknown_version() {
        let enc = encode(&Settings::default(), &[], &[], &[]).unwrap();
        assert!(matches!(decode(&enc, 6), Err(Error::UnsupportedVersion(6))));
    }

    #[test]
    fn padding_hides_exact_size() {
        let a = encode(&Settings::default(), &[], &[note("a", "x")], &[]).unwrap();
        let b = encode(
            &Settings::default(),
            &[],
            &[note("a", &"x".repeat(1000))],
            &[],
        )
        .unwrap();
        assert_eq!(a.len(), b.len());
    }

    #[test]
    fn rejects_nonzero_padding() {
        let mut enc = encode(&Settings::default(), &[], &[note("t", "b")], &[]).unwrap();
        *enc.last_mut().unwrap() = 1;
        assert!(matches!(decode(&enc, 5), Err(Error::Malformed)));
    }

    #[test]
    fn rejects_bad_flags() {
        // Marca de carpeta 2 (solo valen 0 y 1).
        let mut enc = encode(&Settings::default(), &[], &[note("t", "b")], &[]).unwrap();
        let flag_at = 8 + SETTINGS_LEN + 4 + 4 + 16 + 8 + 8;
        enc[flag_at] = 2;
        assert!(matches!(decode(&enc, 5), Err(Error::Malformed)));
        // Marca 0 con bytes no nulos detrás: no es la codificación única.
        let mut enc = encode(&Settings::default(), &[], &[note("t", "b")], &[]).unwrap();
        enc[flag_at + 1] = 5;
        assert!(matches!(decode(&enc, 5), Err(Error::Malformed)));
    }

    #[test]
    fn rejects_huge_counts() {
        let at = 8 + SETTINGS_LEN;
        let mut enc = encode(&Settings::default(), &[], &[], &[]).unwrap();
        enc[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&enc, 5).is_err());
        let mut enc = encode(&Settings::default(), &[], &[], &[]).unwrap();
        enc[at + 4..at + 8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&enc, 5).is_err());
    }

    proptest! {
        #[test]
        fn roundtrip(
            names in proptest::collection::vec(any::<String>(), 0..4),
            items in proptest::collection::vec(
                (any::<String>(), any::<String>(), any::<bool>(), proptest::option::of(any::<u64>())),
                0..8,
            ),
            auto_lock_secs in proptest::option::of(any::<u32>()),
        ) {
            let folders: Vec<Folder> = names.iter().map(|n| folder(n)).collect();
            let notes: Vec<Note> = items
                .iter()
                .map(|(t, b, in_folder, deleted)| {
                    let mut n = note(t, b);
                    n.folder = in_folder.then_some(FolderId([9; 16]));
                    n.deleted = *deleted;
                    n
                })
                .collect();
            let settings = Settings {
                auto_lock_secs,
                sort: SortOrder::Title,
            };
            let enc = encode(&settings, &folders, &notes, &[]).unwrap();
            prop_assert_eq!(enc.len() % PAD_BLOCK, 0);
            let c = decode(&enc, 5).unwrap();
            prop_assert_eq!(c.settings, settings);
            prop_assert_eq!(c.folders, folders);
            prop_assert_eq!(c.notes, notes);
        }

        #[test]
        fn decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = decode(&bytes, 1);
            let _ = decode(&bytes, 2);
            let _ = decode(&bytes, 3);
            let _ = decode(&bytes, 4);
            let _ = decode(&bytes, 5);
        }
    }
}

//! Serialización del contenido en claro (carpetas y notas) antes de cifrarlo.
//!
//! Siempre se escribe la versión 2. La 1 se sigue leyendo, porque un usuario nunca debe
//! perder un baúl por actualizar. La versión es la de la cabecera del archivo
//! ([`crate::format::VERSION`]).
//!
//! Versión 2:
//!
//! ```text
//! u64     longitud del contenido útil (sin el relleno)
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
//!   u32   longitud del título, título (UTF-8)
//!   u32   longitud del cuerpo, cuerpo (UTF-8)
//! relleno con ceros hasta un múltiplo de PAD_BLOCK
//! ```
//!
//! Versión 1: igual, pero sin carpetas (no hay número de carpetas) y cada nota sin los
//! campos de carpeta y papelera.
//!
//! El relleno evita que el tamaño del archivo revele con precisión cuánto has escrito.
//! El búfer se reserva con el tamaño exacto desde el principio para que nunca se
//! realoje: una realocación dejaría una copia del texto en claro sin borrar.

use zeroize::Zeroizing;

use crate::Error;
use crate::note::{Folder, FolderId, Note, NoteId};

pub const PAD_BLOCK: usize = 4096;

/// Tamaño mínimo de cada registro en la versión 2: acota las reservas ante datos hostiles.
const MIN_FOLDER_LEN: usize = 16 + 8 + 17 + 4;
const MIN_NOTE_LEN: usize = 16 + 8 + 8 + 17 + 9 + 4 + 4;
const MIN_NOTE_LEN_V1: usize = 16 + 8 + 8 + 4 + 4;

fn encoded_len(folders: &[Folder], notes: &[Note]) -> usize {
    8 + 4
        + folders
            .iter()
            .map(|f| MIN_FOLDER_LEN + f.name.len())
            .sum::<usize>()
        + 4
        + notes
            .iter()
            .map(|n| MIN_NOTE_LEN + n.title.len() + n.body.len())
            .sum::<usize>()
}

pub fn encode(folders: &[Folder], notes: &[Note]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let content_len = encoded_len(folders, notes);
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
        put_str(&mut out, &n.title)?;
        put_str(&mut out, &n.body)?;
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
pub fn decode(plain: &[u8], version: u16) -> Result<(Vec<Folder>, Vec<Note>), Error> {
    let mut r = Reader { buf: plain };
    let content_len = usize::try_from(r.u64()?).map_err(|_| Error::Malformed)?;
    if content_len < 8 || content_len > plain.len() || plain[content_len..].iter().any(|&b| b != 0)
    {
        return Err(Error::Malformed);
    }
    let mut r = Reader {
        buf: &plain[8..content_len],
    };
    let (folders, notes) = match version {
        1 => (Vec::new(), decode_notes_v1(&mut r)?),
        2 => {
            let folders = decode_folders(&mut r)?;
            (folders, decode_notes(&mut r)?)
        }
        v => return Err(Error::UnsupportedVersion(v)),
    };
    if !r.buf.is_empty() {
        return Err(Error::Malformed);
    }
    Ok((folders, notes))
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

fn decode_notes(r: &mut Reader<'_>) -> Result<Vec<Note>, Error> {
    let count = r.count(MIN_NOTE_LEN)?;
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
            title: r.string()?,
            body: r.string()?,
        });
    }
    Ok(notes)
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
            title: r.string()?,
            body: r.string()?,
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
            title: title.into(),
            body: body.into(),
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
        let enc = encode(&[], &[]).unwrap();
        assert_eq!(enc.len(), PAD_BLOCK);
        let (folders, notes) = decode(&enc, 2).unwrap();
        assert!(folders.is_empty() && notes.is_empty());
    }

    #[test]
    fn folders_and_trash_roundtrip() {
        let f = folder("Viajes");
        let mut a = note("en carpeta", "x");
        a.folder = Some(f.id);
        let mut b = note("en la papelera", "y");
        b.deleted = Some(1_700_000_000);
        let c = note("suelta", "z");
        let enc = encode(std::slice::from_ref(&f), &[a.clone(), b.clone(), c.clone()]).unwrap();
        let (folders, notes) = decode(&enc, 2).unwrap();
        assert_eq!(folders, vec![f]);
        assert_eq!(notes, vec![a, b, c]);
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
        let (folders, notes) = decode(&v1, 1).unwrap();
        assert!(folders.is_empty());
        assert_eq!(notes, vec![note(title, body)]);
    }

    #[test]
    fn rejects_unknown_version() {
        let enc = encode(&[], &[]).unwrap();
        assert!(matches!(decode(&enc, 3), Err(Error::UnsupportedVersion(3))));
    }

    #[test]
    fn padding_hides_exact_size() {
        let a = encode(&[], &[note("a", "x")]).unwrap();
        let b = encode(&[], &[note("a", &"x".repeat(1000))]).unwrap();
        assert_eq!(a.len(), b.len());
    }

    #[test]
    fn rejects_nonzero_padding() {
        let mut enc = encode(&[], &[note("t", "b")]).unwrap();
        *enc.last_mut().unwrap() = 1;
        assert!(matches!(decode(&enc, 2), Err(Error::Malformed)));
    }

    #[test]
    fn rejects_bad_flags() {
        // Marca de carpeta 2 (solo valen 0 y 1).
        let mut enc = encode(&[], &[note("t", "b")]).unwrap();
        let flag_at = 8 + 4 + 4 + 16 + 8 + 8;
        enc[flag_at] = 2;
        assert!(matches!(decode(&enc, 2), Err(Error::Malformed)));
        // Marca 0 con bytes no nulos detrás: no es la codificación única.
        let mut enc = encode(&[], &[note("t", "b")]).unwrap();
        enc[flag_at + 1] = 5;
        assert!(matches!(decode(&enc, 2), Err(Error::Malformed)));
    }

    #[test]
    fn rejects_huge_counts() {
        let mut enc = encode(&[], &[]).unwrap();
        enc[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&enc, 2).is_err());
        let mut enc = encode(&[], &[]).unwrap();
        enc[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&enc, 2).is_err());
    }

    proptest! {
        #[test]
        fn roundtrip(
            names in proptest::collection::vec(any::<String>(), 0..4),
            items in proptest::collection::vec(
                (any::<String>(), any::<String>(), any::<bool>(), proptest::option::of(any::<u64>())),
                0..8,
            ),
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
            let enc = encode(&folders, &notes).unwrap();
            prop_assert_eq!(enc.len() % PAD_BLOCK, 0);
            let (f2, n2) = decode(&enc, 2).unwrap();
            prop_assert_eq!(f2, folders);
            prop_assert_eq!(n2, notes);
        }

        #[test]
        fn decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = decode(&bytes, 1);
            let _ = decode(&bytes, 2);
        }
    }
}

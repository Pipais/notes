//! Serialización del contenido en claro (las notas) antes de cifrarlo.
//!
//! ```text
//! u64     longitud del contenido útil (sin el relleno)
//! u32     número de notas
//! por nota:
//!   16    id
//!   u64   creada
//!   u64   modificada
//!   u32   longitud del título, título (UTF-8)
//!   u32   longitud del cuerpo, cuerpo (UTF-8)
//! relleno con ceros hasta un múltiplo de PAD_BLOCK
//! ```
//!
//! El relleno evita que el tamaño del archivo revele con precisión cuánto has escrito.
//! El búfer se reserva con el tamaño exacto desde el principio para que nunca se
//! realoje: una realocación dejaría una copia del texto en claro sin borrar.

use zeroize::Zeroizing;

use crate::Error;
use crate::note::{Note, NoteId};

pub const PAD_BLOCK: usize = 4096;

fn encoded_len(notes: &[Note]) -> usize {
    8 + 4
        + notes
            .iter()
            .map(|n| 16 + 8 + 8 + 4 + n.title.len() + 4 + n.body.len())
            .sum::<usize>()
}

pub fn encode(notes: &[Note]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let content_len = encoded_len(notes);
    let padded_len = content_len.div_ceil(PAD_BLOCK).max(1) * PAD_BLOCK;
    let mut out = Zeroizing::new(Vec::with_capacity(padded_len));

    let count = u32::try_from(notes.len()).map_err(|_| Error::Malformed)?;
    out.extend_from_slice(&(content_len as u64).to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    for n in notes {
        out.extend_from_slice(&n.id.0);
        out.extend_from_slice(&n.created.to_le_bytes());
        out.extend_from_slice(&n.updated.to_le_bytes());
        for s in [&n.title, &n.body] {
            let len = u32::try_from(s.len()).map_err(|_| Error::Malformed)?;
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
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
    fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Result<String, Error> {
        let len = self.u32()? as usize;
        let bytes = self.take(len)?;
        // Copia directa a un String del tamaño justo; no queda ningún intermedio.
        std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| Error::Malformed)
    }
}

pub fn decode(plain: &[u8]) -> Result<Vec<Note>, Error> {
    let mut r = Reader { buf: plain };
    let content_len = usize::try_from(r.u64()?).map_err(|_| Error::Malformed)?;
    if content_len > plain.len() || plain[content_len..].iter().any(|&b| b != 0) {
        return Err(Error::Malformed);
    }
    let mut r = Reader {
        buf: &plain[8..content_len],
    };
    let count = r.u32()? as usize;
    // Cada nota ocupa al menos 40 bytes: acota la reserva ante datos hostiles.
    if count > r.buf.len() / 40 {
        return Err(Error::Malformed);
    }
    let mut notes = Vec::with_capacity(count);
    for _ in 0..count {
        let id = NoteId(r.take(16)?.try_into().unwrap());
        let created = r.u64()?;
        let updated = r.u64()?;
        let title = r.string()?;
        let body = r.string()?;
        notes.push(Note {
            id,
            created,
            updated,
            title,
            body,
        });
    }
    if !r.buf.is_empty() {
        return Err(Error::Malformed);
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
            title: title.into(),
            body: body.into(),
        }
    }

    #[test]
    fn empty_roundtrip_is_one_block() {
        let enc = encode(&[]).unwrap();
        assert_eq!(enc.len(), PAD_BLOCK);
        assert!(decode(&enc).unwrap().is_empty());
    }

    #[test]
    fn padding_hides_exact_size() {
        let a = encode(&[note("a", "x")]).unwrap();
        let b = encode(&[note("a", &"x".repeat(1000))]).unwrap();
        assert_eq!(a.len(), b.len());
    }

    #[test]
    fn rejects_nonzero_padding() {
        let mut enc = encode(&[note("t", "b")]).unwrap();
        *enc.last_mut().unwrap() = 1;
        assert!(matches!(decode(&enc), Err(Error::Malformed)));
    }

    #[test]
    fn rejects_huge_count() {
        let mut enc = encode(&[]).unwrap();
        enc[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&enc).is_err());
    }

    proptest! {
        #[test]
        fn roundtrip(items in proptest::collection::vec((any::<String>(), any::<String>()), 0..8)) {
            let notes: Vec<Note> = items.iter().map(|(t, b)| note(t, b)).collect();
            let enc = encode(&notes).unwrap();
            prop_assert_eq!(enc.len() % PAD_BLOCK, 0);
            prop_assert_eq!(decode(&enc).unwrap(), notes);
        }

        #[test]
        fn decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
            let _ = decode(&bytes);
        }
    }
}

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use zeroize::Zeroize;

use crate::crypto::{self, Key, NONCE_LEN};
use crate::format::{self, KdfParams, MAX_FILE_LEN, PREFIX_LEN};
use crate::note::{self, Note, NoteId};
use crate::{Error, codec};

/// Un baúl abierto. Mientras existe, la clave maestra y las notas están en memoria;
/// al soltarlo se borran.
pub struct Vault {
    path: PathBuf,
    kdf: KdfParams,
    master: Key,
    wrap_nonce: [u8; NONCE_LEN],
    wrapped_key: Vec<u8>,
    notes: Vec<Note>,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("notes", &self.notes.len())
            .finish_non_exhaustive()
    }
}

impl Vault {
    /// Crea un baúl nuevo con los parámetros recomendados. Falla si el archivo ya existe.
    pub fn create(path: impl Into<PathBuf>, password: &[u8]) -> Result<Self, Error> {
        Self::create_with_params(path, password, KdfParams::recommended()?)
    }

    pub fn create_with_params(
        path: impl Into<PathBuf>,
        password: &[u8],
        kdf: KdfParams,
    ) -> Result<Self, Error> {
        if password.is_empty() {
            return Err(Error::EmptyPassword);
        }
        let path = path.into();
        let master = crypto::random_key()?;
        let (wrap_nonce, wrapped_key) = wrap(&master, password, &kdf)?;
        let vault = Vault {
            path,
            kdf,
            master,
            wrap_nonce,
            wrapped_key,
            notes: Vec::new(),
        };
        // `create_new` garantiza que nunca sobrescribimos un baúl existente al crear.
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&vault.path)?;
        drop(file);
        vault.save()?;
        Ok(vault)
    }

    /// Abre y descifra un baúl existente.
    pub fn open(path: impl Into<PathBuf>, password: &[u8]) -> Result<Self, Error> {
        let path = path.into();
        let bytes = read_capped(&path)?;
        let raw = format::parse(&bytes)?;

        let kek = crypto::derive_kek(password, &raw.kdf)?;
        let master_bytes = crypto::open(&kek, &raw.wrap_nonce, raw.wrapped_key, raw.header)?;
        let mut master: Key = Default::default();
        master.copy_from_slice(&master_bytes);

        let plain = crypto::open(&master, &raw.payload_nonce, raw.payload, raw.prefix)?;
        let notes = codec::decode(&plain)?;

        Ok(Vault {
            path,
            kdf: raw.kdf.clone(),
            master,
            wrap_nonce: raw.wrap_nonce,
            wrapped_key: raw.wrapped_key.to_vec(),
            notes,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    pub fn get(&self, id: NoteId) -> Option<&Note> {
        self.notes.iter().find(|n| n.id == id)
    }

    /// Añade una nota en memoria. Llama a [`Vault::save`] para persistirla.
    pub fn add(&mut self, title: String, body: String) -> Result<NoteId, Error> {
        let id = NoteId::random()?;
        let t = note::now();
        self.notes.push(Note {
            id,
            created: t,
            updated: t,
            title,
            body,
        });
        Ok(id)
    }

    /// Sustituye título y cuerpo. El texto anterior se borra de memoria.
    pub fn update(&mut self, id: NoteId, title: String, body: String) -> Result<(), Error> {
        let n = self
            .notes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or(Error::NoteNotFound)?;
        n.title.zeroize();
        n.body.zeroize();
        n.title = title;
        n.body = body;
        n.updated = note::now();
        Ok(())
    }

    pub fn delete(&mut self, id: NoteId) -> Result<(), Error> {
        let i = self
            .notes
            .iter()
            .position(|n| n.id == id)
            .ok_or(Error::NoteNotFound)?;
        // `Note` se borra al soltarse (ZeroizeOnDrop).
        self.notes.remove(i);
        Ok(())
    }

    /// Cambia la contraseña: sal nueva, nueva KEK y la clave maestra se vuelve a envolver.
    /// Las notas no se vuelven a cifrar con otra clave. Guarda inmediatamente.
    pub fn change_password(&mut self, new_password: &[u8]) -> Result<(), Error> {
        if new_password.is_empty() {
            return Err(Error::EmptyPassword);
        }
        let kdf = self.kdf.fresh_salt()?;
        let (wrap_nonce, wrapped_key) = wrap(&self.master, new_password, &kdf)?;
        self.kdf = kdf;
        self.wrap_nonce = wrap_nonce;
        self.wrapped_key = wrapped_key;
        self.save()
    }

    /// Cifra y escribe el baúl de forma atómica, conservando la versión anterior en
    /// `<archivo>.bak`. Cada guardado usa un nonce nuevo.
    pub fn save(&self) -> Result<(), Error> {
        let header = format::encode_header(&self.kdf);
        let mut prefix = Vec::with_capacity(PREFIX_LEN);
        prefix.extend_from_slice(&header);
        prefix.extend_from_slice(&self.wrap_nonce);
        prefix.extend_from_slice(&self.wrapped_key);
        debug_assert_eq!(prefix.len(), PREFIX_LEN);

        let plain = codec::encode(&self.notes)?;
        let payload_nonce = crypto::random_nonce()?;
        let payload = crypto::seal(&self.master, &payload_nonce, &plain, &prefix)?;

        let mut file_bytes = prefix;
        file_bytes.extend_from_slice(&payload_nonce);
        file_bytes.extend_from_slice(&payload);
        write_atomic(&self.path, &file_bytes)
    }
}

fn wrap(
    master: &Key,
    password: &[u8],
    kdf: &KdfParams,
) -> Result<([u8; NONCE_LEN], Vec<u8>), Error> {
    let kek = crypto::derive_kek(password, kdf)?;
    let nonce = crypto::random_nonce()?;
    let header = format::encode_header(kdf);
    let wrapped = crypto::seal(&kek, &nonce, master.as_ref(), &header)?;
    Ok((nonce, wrapped))
}

fn read_capped(path: &Path) -> Result<Vec<u8>, Error> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if len > MAX_FILE_LEN as u64 {
        return Err(Error::WrongPasswordOrCorrupted);
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_FILE_LEN as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE_LEN {
        return Err(Error::WrongPasswordOrCorrupted);
    }
    Ok(bytes)
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Escribe en un temporal, lo sincroniza a disco y lo renombra encima del original.
/// Antes copia el original a `.bak` (también mediante renombrado atómico).
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    let tmp = sibling(path, ".tmp");
    let _ = fs::remove_file(&tmp);
    {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        restrict_permissions(&f)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }

    if fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false) {
        let bak_tmp = sibling(path, ".bak.tmp");
        fs::copy(path, &bak_tmp)?;
        fs::rename(&bak_tmp, sibling(path, ".bak"))?;
    }

    fs::rename(&tmp, path)?;
    sync_parent_dir(path);
    Ok(())
}

#[cfg(unix)]
fn restrict_permissions(f: &File) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    f.set_permissions(fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn restrict_permissions(_f: &File) -> Result<(), Error> {
    Ok(())
}

#[cfg(unix)]
fn sync_parent_dir(path: &Path) {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
        && let Ok(d) = File::open(dir)
    {
        let _ = d.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_parent_dir(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parámetros mínimos para que los tests sean rápidos.
    fn fast() -> KdfParams {
        KdfParams::with_costs(8, 1, 1).unwrap()
    }

    fn tmp_vault(dir: &tempfile::TempDir) -> PathBuf {
        dir.path().join("test.vault")
    }

    #[test]
    fn create_add_save_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"correcta", fast()).unwrap();
        let id = v
            .add("Título secreto".into(), "Cuerpo secreto".into())
            .unwrap();
        v.save().unwrap();
        drop(v);

        let v = Vault::open(&path, b"correcta").unwrap();
        let n = v.get(id).unwrap();
        assert_eq!(n.title(), "Título secreto");
        assert_eq!(n.body(), "Cuerpo secreto");
    }

    #[test]
    fn file_contains_no_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        v.add("MARCADOR_TITULO".into(), "MARCADOR_CUERPO".into())
            .unwrap();
        v.save().unwrap();
        let bytes = fs::read(&path).unwrap();
        for needle in [&b"MARCADOR_TITULO"[..], b"MARCADOR_CUERPO", b"pw"] {
            assert!(!bytes.windows(needle.len()).any(|w| w == needle));
        }
    }

    #[test]
    fn wrong_password_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        Vault::create_with_params(&path, b"buena", fast()).unwrap();
        assert!(matches!(
            Vault::open(&path, b"mala"),
            Err(Error::WrongPasswordOrCorrupted)
        ));
    }

    #[test]
    fn any_bit_flip_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        v.add("t".into(), "b".into()).unwrap();
        v.save().unwrap();
        let original = fs::read(&path).unwrap();

        // Cabecera, clave envuelta, nonces y contenido: todo está autenticado.
        for i in (0..original.len()).step_by(7) {
            let mut bytes = original.clone();
            bytes[i] ^= 0x01;
            fs::write(&path, &bytes).unwrap();
            assert!(Vault::open(&path, b"pw").is_err(), "byte {i} no detectado");
        }
    }

    #[test]
    fn truncation_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let bytes = fs::read(&path).unwrap();
        for len in [0, 9, 40, 110, 140, bytes.len() - 1] {
            fs::write(&path, &bytes[..len]).unwrap();
            assert!(Vault::open(&path, b"pw").is_err(), "longitud {len}");
        }
    }

    #[test]
    fn create_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        Vault::create_with_params(&path, b"pw", fast()).unwrap();
        assert!(matches!(
            Vault::create_with_params(&path, b"otra", fast()),
            Err(Error::Io(_))
        ));
        Vault::open(&path, b"pw").unwrap();
    }

    #[test]
    fn change_password() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"vieja", fast()).unwrap();
        let id = v.add("t".into(), "b".into()).unwrap();
        v.save().unwrap();
        v.change_password(b"nueva").unwrap();
        drop(v);

        assert!(Vault::open(&path, b"vieja").is_err());
        let v = Vault::open(&path, b"nueva").unwrap();
        assert_eq!(v.get(id).unwrap().body(), "b");
    }

    #[test]
    fn update_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let a = v.add("a".into(), "1".into()).unwrap();
        let b = v.add("b".into(), "2".into()).unwrap();
        v.update(a, "a2".into(), "11".into()).unwrap();
        v.delete(b).unwrap();
        assert!(matches!(v.delete(b), Err(Error::NoteNotFound)));
        v.save().unwrap();

        let v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(v.notes().len(), 1);
        assert_eq!(v.get(a).unwrap().title(), "a2");
    }

    #[test]
    fn backup_is_previous_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        v.add("primera".into(), String::new()).unwrap();
        v.save().unwrap();
        v.add("segunda".into(), String::new()).unwrap();
        v.save().unwrap();

        let bak = Vault::open(sibling(&path, ".bak"), b"pw").unwrap();
        assert_eq!(bak.notes().len(), 1);
        assert!(!sibling(&path, ".tmp").exists());
    }

    #[test]
    fn every_save_uses_a_new_nonce() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let a = fs::read(&path).unwrap();
        v.save().unwrap();
        let b = fs::read(&path).unwrap();
        assert_eq!(a[..PREFIX_LEN], b[..PREFIX_LEN]);
        assert_ne!(a[PREFIX_LEN..], b[PREFIX_LEN..]);
    }

    #[test]
    fn rejects_hostile_kdf_params() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[10..14].copy_from_slice(&u32::MAX.to_le_bytes()); // 4 TiB de memoria
        fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            Vault::open(&path, b"pw"),
            Err(Error::InvalidKdfParams)
        ));
    }

    #[test]
    fn empty_password_rejected() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            Vault::create_with_params(tmp_vault(&dir), b"", fast()),
            Err(Error::EmptyPassword)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

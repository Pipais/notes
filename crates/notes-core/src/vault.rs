use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use zeroize::Zeroize;

use std::cell::RefCell;

use zeroize::Zeroizing;

use crate::Error;
use crate::attachment::{self, Attachment, AttachmentId};
use crate::codec::{self, Settings};
use crate::crypto::{self, Key, NONCE_LEN};
use crate::format::{self, KdfParams, MAX_FILE_LEN, PREFIX_LEN};
use crate::note::{self, Folder, FolderId, Note, NoteId, SortOrder};

/// Resultado de [`Vault::recover_from_backup`].
#[derive(Debug)]
pub enum Recovery {
    /// El baúl principal sí se abrió con la contraseña: no se ha tocado `.bak`.
    MainWasValid(Vault),
    /// El baúl principal estaba dañado; se restauró desde `<baúl>.bak` y ya está abierto.
    RestoredFromBackup(Vault),
}

struct DecodedVault {
    kdf: KdfParams,
    master: Key,
    wrap_nonce: [u8; NONCE_LEN],
    wrapped_key: Vec<u8>,
    settings: Settings,
    folders: Vec<Folder>,
    notes: Vec<Note>,
    included: Vec<(AttachmentId, Vec<u8>)>,
}

fn decode_vault_bytes(bytes: &[u8], password: &[u8]) -> Result<DecodedVault, Error> {
    let raw = format::parse(bytes)?;

    let kek = crypto::derive_kek(password, &raw.kdf)?;
    let master_bytes = crypto::open(&kek, &raw.wrap_nonce, raw.wrapped_key, raw.header)?;
    let mut master: Key = Default::default();
    master.copy_from_slice(&master_bytes);

    let plain = crypto::open(&master, &raw.payload_nonce, raw.payload, raw.prefix)?;
    let codec::Content {
        mut settings,
        mut folders,
        mut notes,
        included,
    } = codec::decode(&plain, raw.version)?;
    // Una nota que apunta a una carpeta que no existe queda suelta, y una carpeta cuya
    // madre no existe (o que formaría un ciclo), en el primer nivel: mejor eso que no
    // poder abrir el baúl.
    for n in &mut notes {
        if n.folder.is_some_and(|f| !folders.iter().any(|x| x.id == f)) {
            n.folder = None;
        }
    }
    repair_folder_tree(&mut folders);
    // Las carpetas plegadas que ya no existen no sirven de nada.
    settings
        .collapsed_folders
        .retain(|id| folders.iter().any(|f| f.id == *id));

    // Baúl de una versión anterior: la cabecera (que incluye la versión) autentica la
    // clave envuelta, así que se vuelve a envolver con la cabecera actual. Se usa la
    // KEK ya derivada: no cuesta otro Argon2. El siguiente guardado escribe el archivo
    // en la versión actual.
    let (wrap_nonce, wrapped_key) = if raw.version < format::VERSION {
        let nonce = crypto::random_nonce()?;
        let header = format::encode_header(&raw.kdf);
        (nonce, crypto::seal(&kek, &nonce, master.as_ref(), &header)?)
    } else {
        (raw.wrap_nonce, raw.wrapped_key.to_vec())
    };

    Ok(DecodedVault {
        kdf: raw.kdf,
        master,
        wrap_nonce,
        wrapped_key,
        settings,
        folders,
        notes,
        included,
    })
}

/// Deja las carpetas en un árbol: la que apunta a una madre que no existe, a sí misma o
/// a una de sus subcarpetas (un ciclo) pasa al primer nivel. Un baúl guardado por esta
/// app nunca los tiene; esto es por si el archivo viene de otra versión o de un fallo.
fn repair_folder_tree(folders: &mut [Folder]) {
    for i in 0..folders.len() {
        let id = folders[i].id;
        let mut seen = HashSet::from([id]);
        let mut next = folders[i].parent;
        while let Some(p) = next {
            let Some(parent) = folders.iter().find(|f| f.id == p) else {
                // La madre de esta carpeta, o de una de sus antepasadas, no existe: se
                // arregla aquí si es la suya y, si no, al llegar a esa carpeta.
                if folders[i].parent == Some(p) {
                    folders[i].parent = None;
                }
                break;
            };
            if p == id {
                folders[i].parent = None;
                break;
            }
            if !seen.insert(p) {
                // Un ciclo más arriba que no pasa por esta carpeta: se corta al llegar a
                // una de las suyas.
                break;
            }
            next = parent.parent;
        }
    }
}

/// Un baúl abierto. Mientras existe, la clave maestra y las notas están en memoria;
/// al soltarlo se borran.
pub struct Vault {
    path: PathBuf,
    kdf: KdfParams,
    master: Key,
    wrap_nonce: [u8; NONCE_LEN],
    wrapped_key: Vec<u8>,
    settings: Settings,
    folders: Vec<Folder>,
    notes: Vec<Note>,
    /// Archivos de adjuntos que ya no usa ninguna nota: se borran tras el siguiente
    /// guardado que lo confirme (antes, el archivo del baúl aún los nombra).
    removed_attachments: RefCell<Vec<PathBuf>>,
    /// Bloqueo exclusivo de `<baúl>.lock` mientras el baúl está abierto, para evitar que
    /// dos instancias de `notes` lo abran a la vez y se pisen los cambios.
    _lock: VaultLock,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("path", &self.path)
            .field("folders", &self.folders.len())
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
        if path.exists() {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
        }
        let lock = acquire_lock(&path)?;
        let master = crypto::random_key()?;
        let (wrap_nonce, wrapped_key) = wrap(&master, password, &kdf)?;
        let vault = Vault {
            path,
            kdf,
            master,
            wrap_nonce,
            wrapped_key,
            settings: Settings::default(),
            folders: Vec::new(),
            notes: Vec::new(),
            removed_attachments: RefCell::default(),
            _lock: lock,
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

    /// Abre y descifra un baúl existente, también de una versión anterior del formato.
    pub fn open(path: impl Into<PathBuf>, password: &[u8]) -> Result<Self, Error> {
        let path = path.into();
        // Comprobar antes de bloquear para no crear un `.lock` suelto si el archivo no existe.
        fs::metadata(&path)?;
        let lock = acquire_lock(&path)?;
        let bytes = read_capped(&path)?;
        let decoded = decode_vault_bytes(&bytes, password)?;
        Self::from_decoded(path, decoded, lock)
    }

    /// Intenta recuperar un baúl dañado desde `<baúl>.bak` con `password`.
    ///
    /// Por seguridad, nunca sustituye un baúl sano ni una versión más nueva:
    /// 1. Adquiere el bloqueo de `<baúl>.lock` (falla con [`Error::AlreadyOpen`] si está
    ///    abierto en otra ventana).
    /// 2. Prueba primero a abrir el baúl principal: si se descifra con `password`, lo
    ///    devuelve sin tocar `.bak` ([`Recovery::MainWasValid`]); si es de una versión más
    ///    nueva ([`Error::UnsupportedVersion`]), falla sin sobrescribirlo.
    /// 3. Si el principal no se puede abrir, descifra `<baúl>.bak` con `password`. Solo si
    ///    `.bak` se abre bien, copia sus bytes de forma atómica sobre el principal
    ///    (conservando `.bak`) y devuelve [`Recovery::RestoredFromBackup`].
    pub fn recover_from_backup(
        path: impl Into<PathBuf>,
        password: &[u8],
    ) -> Result<Recovery, Error> {
        let path = path.into();
        let bak = sibling(&path, ".bak");
        // Comprobar antes de bloquear para no dejar un `.lock` si no hay copia `.bak`.
        fs::metadata(&bak)?;
        let lock = acquire_lock(&path)?;

        // Si el archivo principal es válido con esta contraseña, nunca lo pisamos con una
        // copia más vieja (p. ej. si el usuario solo se equivocó al teclear antes).
        if let Ok(main_bytes) = read_capped(&path) {
            match decode_vault_bytes(&main_bytes, password) {
                Ok(decoded) => {
                    let vault = Self::from_decoded(path, decoded, lock)?;
                    return Ok(Recovery::MainWasValid(vault));
                }
                Err(Error::UnsupportedVersion(v)) => return Err(Error::UnsupportedVersion(v)),
                Err(_) => {}
            }
        }

        let bak_bytes = read_capped(&bak)?;
        let decoded = decode_vault_bytes(&bak_bytes, password)?;
        write_replacing(&path, &bak_bytes)?;
        let vault = Self::from_decoded(path, decoded, lock)?;
        Ok(Recovery::RestoredFromBackup(vault))
    }

    fn from_decoded(path: PathBuf, decoded: DecodedVault, lock: VaultLock) -> Result<Self, Error> {
        let vault = Vault {
            path,
            kdf: decoded.kdf,
            master: decoded.master,
            wrap_nonce: decoded.wrap_nonce,
            wrapped_key: decoded.wrapped_key,
            settings: decoded.settings,
            folders: decoded.folders,
            notes: decoded.notes,
            removed_attachments: RefCell::default(),
            _lock: lock,
        };
        // Una copia o una nota compartida trae los adjuntos dentro: se sacan a su
        // carpeta (siguen cifrados con su clave). El siguiente guardado ya no los incluye.
        vault.extract_included(decoded.included)?;
        Ok(vault)
    }

    /// Archivo de bloqueo de un baúl: `<baúl>.lock`, junto al archivo del baúl.
    pub fn lock_path(vault: &Path) -> PathBuf {
        lock_path(vault)
    }

    /// Copia de seguridad anterior de un baúl: `<baúl>.bak`.
    pub fn backup_path(vault: &Path) -> PathBuf {
        sibling(vault, ".bak")
    }

    /// Si existe `<baúl>.bak` con cabecera válida de una versión que esta app entiende.
    pub fn has_valid_backup(vault: &Path) -> bool {
        let bak = Self::backup_path(vault);
        bak.is_file() && Self::check_file(&bak).is_ok()
    }

    /// Carpeta de los adjuntos: `<baúl>.adjuntos`, junto al archivo del baúl.
    pub fn attachments_dir(&self) -> PathBuf {
        attachments_dir(&self.path)
    }

    fn attachment_path(&self, id: AttachmentId) -> PathBuf {
        self.attachments_dir().join(id.file_name())
    }

    fn extract_included(&self, included: Vec<(AttachmentId, Vec<u8>)>) -> Result<(), Error> {
        for (id, bytes) in included {
            let known = self
                .notes
                .iter()
                .any(|n| n.attachments.iter().any(|a| a.id == id));
            let path = self.attachment_path(id);
            if known && !path.exists() {
                create_private_dir(&self.attachments_dir())?;
                write_replacing(&path, &bytes)?;
            }
        }
        Ok(())
    }

    // ---------- Adjuntos ----------

    /// Adjunta `data` a la nota con el nombre `name`. Escribe ya su archivo cifrado;
    /// llama a [`Vault::save`] para que el baúl lo apunte.
    pub fn add_attachment(
        &mut self,
        note: NoteId,
        name: String,
        data: &[u8],
    ) -> Result<AttachmentId, Error> {
        if data.len() > attachment::MAX_ATTACHMENT_BYTES {
            return Err(Error::AttachmentTooLarge);
        }
        self.get(note).ok_or(Error::NoteNotFound)?;
        let att = Attachment::new(name, data.len())?;
        let file = att.seal(data)?;
        create_private_dir(&self.attachments_dir())?;
        write_replacing(&self.attachment_path(att.id), &file)?;
        let id = att.id;
        let n = self.note_mut(note)?;
        n.attachments.push(att);
        n.updated = note::now();
        Ok(id)
    }

    /// Descifra un adjunto en memoria. Nunca se escribe en claro en el disco.
    pub fn read_attachment(
        &self,
        note: NoteId,
        id: AttachmentId,
    ) -> Result<Zeroizing<Vec<u8>>, Error> {
        let att = self
            .get(note)
            .ok_or(Error::NoteNotFound)?
            .attachments
            .iter()
            .find(|a| a.id == id)
            .ok_or(Error::AttachmentNotFound)?;
        let file = read_limited(&self.attachment_path(id), attachment::MAX_FILE_LEN)?;
        att.open(&file)
    }

    /// Quita un adjunto de la nota. Su archivo se borra tras el siguiente guardado.
    pub fn remove_attachment(&mut self, note: NoteId, id: AttachmentId) -> Result<(), Error> {
        let n = self.note_mut(note)?;
        let i = n
            .attachments
            .iter()
            .position(|a| a.id == id)
            .ok_or(Error::AttachmentNotFound)?;
        n.attachments.remove(i);
        n.updated = note::now();
        let path = self.attachment_path(id);
        self.removed_attachments.borrow_mut().push(path);
        Ok(())
    }

    /// Apunta para borrar los archivos de los adjuntos de notas que se van del todo.
    fn forget_attachments_of(&self, notes: &[&Note]) {
        let mut removed = self.removed_attachments.borrow_mut();
        for n in notes {
            for a in &n.attachments {
                removed.push(self.attachment_path(a.id));
            }
        }
    }

    /// Los archivos de los adjuntos de `notes`, tal como están en el disco (cifrados),
    /// para meterlos dentro de una copia. Falla si no caben en un baúl.
    fn included_files(&self, notes: &[&Note]) -> Result<Vec<(AttachmentId, Vec<u8>)>, Error> {
        let mut out = Vec::new();
        let mut total = 0usize;
        for n in notes {
            for a in &n.attachments {
                let bytes = read_limited(&self.attachment_path(a.id), attachment::MAX_FILE_LEN)?;
                total += bytes.len();
                if total > MAX_FILE_LEN / 2 {
                    return Err(Error::AttachmentTooLarge);
                }
                out.push((a.id, bytes));
            }
        }
        Ok(out)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Cambia el nombre (o la carpeta) del archivo del baúl, junto con su copia `.bak`.
    ///
    /// Nunca sobrescribe: si ya hay un archivo con el nombre nuevo, falla sin tocar nada.
    /// Para eso enlaza primero los nombres nuevos (`hard_link` falla si existen) y solo
    /// después quita los viejos. El contenido no cambia: sigue cifrado igual.
    pub fn move_to(&mut self, new_path: impl Into<PathBuf>) -> Result<(), Error> {
        let new_path = new_path.into();
        let (old_dir, new_dir) = (attachments_dir(&self.path), attachments_dir(&new_path));
        if new_path.exists() || (old_dir.exists() && new_dir.exists()) {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
        }
        let new_lock_path = lock_path(&new_path);
        let new_lock = acquire_lock(&new_path)?;
        let rollback_lock = |lock: VaultLock| {
            #[cfg(unix)]
            {
                let _ = fs::remove_file(&new_lock_path);
                drop(lock);
            }
            #[cfg(not(unix))]
            {
                drop(lock);
                let _ = fs::remove_file(&new_lock_path);
            }
        };
        if let Err(e) = fs::hard_link(&self.path, &new_path) {
            rollback_lock(new_lock);
            return Err(e.into());
        }
        let (old_bak, new_bak) = (sibling(&self.path, ".bak"), sibling(&new_path, ".bak"));
        let has_bak = old_bak.exists();
        if has_bak && let Err(e) = fs::hard_link(&old_bak, &new_bak) {
            let _ = fs::remove_file(&new_path);
            rollback_lock(new_lock);
            return Err(e.into());
        }
        // Desde aquí el baúl ya está con su nombre nuevo. Si no se pudiera quitar el
        // viejo, quedaría una copia cifrada con el nombre anterior, nada se pierde.
        // La carpeta de adjuntos se mueve con el baúl.
        if old_dir.exists()
            && let Err(e) = fs::rename(&old_dir, &new_dir)
        {
            let _ = fs::remove_file(&new_path);
            if has_bak {
                let _ = fs::remove_file(&new_bak);
            }
            rollback_lock(new_lock);
            return Err(e.into());
        }
        let old = std::mem::replace(&mut self.path, new_path);
        let removed = fs::remove_file(&old);
        if has_bak {
            let _ = fs::remove_file(&old_bak);
        }
        // Traspasar el bloqueo al archivo nuevo y quitar el `.lock` viejo una vez que el
        // `.vault` anterior ya no existe.
        let old_lock_path = lock_path(&old);
        let old_lock = std::mem::replace(&mut self._lock, new_lock);
        #[cfg(unix)]
        {
            let _ = fs::remove_file(&old_lock_path);
            drop(old_lock);
        }
        #[cfg(not(unix))]
        {
            drop(old_lock);
            let _ = fs::remove_file(&old_lock_path);
        }
        // Los adjuntos pendientes de borrar ahora están en la carpeta nueva.
        for p in self.removed_attachments.borrow_mut().iter_mut() {
            if let Some(name) = p.file_name() {
                *p = new_dir.join(name);
            }
        }
        sync_parent_dir(&self.path);
        removed.map_err(Error::from)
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
            folder: None,
            deleted: None,
            pinned: false,
            title,
            body,
            attachments: Vec::new(),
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

    /// Borra la nota del todo (no pasa por la papelera; ver [`Vault::trash`]).
    pub fn delete(&mut self, id: NoteId) -> Result<(), Error> {
        let i = self
            .notes
            .iter()
            .position(|n| n.id == id)
            .ok_or(Error::NoteNotFound)?;
        self.forget_attachments_of(&[&self.notes[i]]);
        // `Note` se borra al soltarse (ZeroizeOnDrop).
        self.notes.remove(i);
        Ok(())
    }

    /// Borra del todo una nota como [`Vault::delete`], pero sin borrar todavía los
    /// archivos de sus adjuntos: se puede devolver con [`Vault::undelete`] o confirmar
    /// con [`Vault::discard`].
    pub fn delete_undoable(&mut self, id: NoteId) -> Result<DeletedNotes, Error> {
        let i = self
            .notes
            .iter()
            .position(|n| n.id == id)
            .ok_or(Error::NoteNotFound)?;
        Ok(DeletedNotes {
            notes: vec![self.notes.remove(i)],
        })
    }

    /// Vacía la papelera como [`Vault::empty_trash`], pero sin borrar todavía los
    /// archivos de los adjuntos (ver [`Vault::delete_undoable`]).
    pub fn empty_trash_undoable(&mut self) -> DeletedNotes {
        let (notes, kept) = std::mem::take(&mut self.notes)
            .into_iter()
            .partition(|n| n.deleted.is_some());
        self.notes = kept;
        DeletedNotes { notes }
    }

    /// Devuelve al baúl las notas borradas del todo (a la papelera, donde estaban).
    pub fn undelete(&mut self, deleted: DeletedNotes) {
        let DeletedNotes { mut notes } = deleted;
        for n in notes.drain(..) {
            if self.get(n.id).is_none() {
                self.notes.push(n);
            }
        }
    }

    /// Confirma un borrado del todo: borra ya los archivos de sus adjuntos. Llámalo solo
    /// si el baúl se guardó sin esas notas; si no, el archivo del baúl aún los nombra.
    pub fn discard(&self, deleted: DeletedNotes) {
        for n in &deleted.notes {
            for a in &n.attachments {
                let _ = fs::remove_file(self.attachment_path(a.id));
            }
        }
        // Las notas se borran de memoria al soltarse (ZeroizeOnDrop).
    }

    fn note_mut(&mut self, id: NoteId) -> Result<&mut Note, Error> {
        self.notes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or(Error::NoteNotFound)
    }

    // ---------- Ajustes ----------

    /// Segundos sin actividad tras los que la app debe bloquear el baúl, o `None` si solo
    /// se bloquea al suspender o al bloquear la pantalla. Se guarda cifrado dentro del
    /// baúl, así que otro programa no puede cambiarlo. Los baúles anteriores a la versión
    /// 3 del formato tienen el de siempre, 5 minutos.
    pub fn auto_lock_secs(&self) -> Option<u32> {
        self.settings.auto_lock_secs
    }

    /// Cambia el autobloqueo en memoria. Llama a [`Vault::save`] para persistirlo.
    pub fn set_auto_lock_secs(&mut self, secs: Option<u32>) {
        self.settings.auto_lock_secs = secs;
    }

    /// Orden de la lista de notas (los baúles anteriores a la versión 4 del formato, por
    /// última modificación).
    pub fn sort_order(&self) -> SortOrder {
        self.settings.sort
    }

    /// Cambia el orden en memoria. Llama a [`Vault::save`] para persistirlo.
    pub fn set_sort_order(&mut self, sort: SortOrder) {
        self.settings.sort = sort;
    }

    /// Carpetas plegadas en la barra lateral. Van cifradas dentro del baúl (desde la
    /// versión 6 del formato), como el resto de ajustes.
    pub fn collapsed_folders(&self) -> &[FolderId] {
        &self.settings.collapsed_folders
    }

    /// Cambia las carpetas plegadas en memoria (sin repetir y solo las que existen).
    /// Devuelve si ha cambiado algo; llama a [`Vault::save`] para persistirlo.
    pub fn set_collapsed_folders(&mut self, ids: impl IntoIterator<Item = FolderId>) -> bool {
        let mut ids: Vec<FolderId> = ids
            .into_iter()
            .filter(|id| self.folder(*id).is_some())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids == self.settings.collapsed_folders {
            return false;
        }
        self.settings.collapsed_folders = ids;
        true
    }

    /// Fija una nota arriba de su lista, o la suelta. No cambia su fecha de modificación.
    pub fn set_pinned(&mut self, id: NoteId, pinned: bool) -> Result<(), Error> {
        self.note_mut(id)?.pinned = pinned;
        Ok(())
    }

    // ---------- Carpetas ----------

    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    pub fn folder(&self, id: FolderId) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    /// Crea una carpeta en memoria, en el primer nivel (`parent` `None`) o dentro de otra.
    /// Llama a [`Vault::save`] para persistirla.
    pub fn add_folder(
        &mut self,
        name: String,
        parent: Option<FolderId>,
    ) -> Result<FolderId, Error> {
        if parent.is_some_and(|p| self.folder(p).is_none()) {
            return Err(Error::FolderNotFound);
        }
        let id = FolderId::random()?;
        self.folders.push(Folder {
            id,
            created: note::now(),
            parent,
            name,
        });
        Ok(id)
    }

    /// Las subcarpetas de una carpeta, de todos los niveles por debajo (sin ella).
    pub fn subfolders(&self, id: FolderId) -> Vec<FolderId> {
        let mut found: Vec<FolderId> = Vec::new();
        let mut pending = vec![id];
        while let Some(current) = pending.pop() {
            for f in &self.folders {
                // El árbol no tiene ciclos (`repair_folder_tree`, `move_folder`); aun así,
                // no se vuelve a una carpeta ya vista.
                if f.parent == Some(current) && f.id != id && !found.contains(&f.id) {
                    found.push(f.id);
                    pending.push(f.id);
                }
            }
        }
        found
    }

    /// Mueve una carpeta, con sus subcarpetas y notas, dentro de otra o al primer nivel
    /// (`None`). No puede ir dentro de sí misma ni de una de sus subcarpetas.
    pub fn move_folder(&mut self, id: FolderId, parent: Option<FolderId>) -> Result<(), Error> {
        if self.folder(id).is_none() || parent.is_some_and(|p| self.folder(p).is_none()) {
            return Err(Error::FolderNotFound);
        }
        if let Some(p) = parent
            && (p == id || self.subfolders(id).contains(&p))
        {
            return Err(Error::FolderInsideItself);
        }
        let f = self
            .folders
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or(Error::FolderNotFound)?;
        f.parent = parent;
        Ok(())
    }

    /// Cambia el nombre de una carpeta. El nombre anterior se borra de memoria.
    pub fn rename_folder(&mut self, id: FolderId, name: String) -> Result<(), Error> {
        let f = self
            .folders
            .iter_mut()
            .find(|f| f.id == id)
            .ok_or(Error::FolderNotFound)?;
        f.name.zeroize();
        f.name = name;
        Ok(())
    }

    /// Elimina una carpeta con todas sus subcarpetas. Sus notas van a la papelera y
    /// quedan sueltas: si se restauran, ya no tienen carpeta a la que volver. Devuelve
    /// lo necesario para deshacerlo con [`Vault::undo_delete_folder`].
    pub fn delete_folder(&mut self, id: FolderId) -> Result<FolderRemoval, Error> {
        if self.folder(id).is_none() {
            return Err(Error::FolderNotFound);
        }
        let mut gone = self.subfolders(id);
        gone.push(id);
        let at = note::now();
        let mut notes = Vec::new();
        for n in self
            .notes
            .iter_mut()
            .filter(|n| n.folder.is_some_and(|f| gone.contains(&f)))
        {
            notes.push((n.id, n.folder, n.deleted));
            n.folder = None;
            n.deleted.get_or_insert(at);
        }
        let (removed, kept) = std::mem::take(&mut self.folders)
            .into_iter()
            .partition(|f| gone.contains(&f.id));
        self.folders = kept;
        Ok(FolderRemoval {
            folders: removed,
            notes,
            at,
        })
    }

    /// Deshace [`Vault::delete_folder`]: vuelven las carpetas (en el primer nivel si su
    /// madre ya no existe) y sus notas salen de la papelera a su sitio. Una nota que
    /// entretanto se restauró, se movió o se borró del todo se queda como esté.
    pub fn undo_delete_folder(&mut self, removal: FolderRemoval) {
        let FolderRemoval {
            mut folders,
            notes,
            at,
        } = removal;
        for f in folders.drain(..) {
            if self.folder(f.id).is_none() {
                self.folders.push(f);
            }
        }
        repair_folder_tree(&mut self.folders);
        for (id, folder, deleted) in notes {
            let exists = folder.is_none_or(|f| self.folder(f).is_some());
            if let Ok(n) = self.note_mut(id)
                && n.folder.is_none()
                && n.deleted == Some(deleted.unwrap_or(at))
            {
                n.deleted = deleted;
                if exists {
                    n.folder = folder;
                }
            }
        }
    }

    /// Mueve una nota a una carpeta, o la deja suelta con `None`.
    pub fn move_note(&mut self, id: NoteId, folder: Option<FolderId>) -> Result<(), Error> {
        if folder.is_some_and(|f| self.folder(f).is_none()) {
            return Err(Error::FolderNotFound);
        }
        self.note_mut(id)?.folder = folder;
        Ok(())
    }

    // ---------- Papelera ----------

    /// Manda una nota a la papelera. Conserva su carpeta para volver a ella al restaurar.
    pub fn trash(&mut self, id: NoteId) -> Result<(), Error> {
        let t = note::now();
        self.note_mut(id)?.deleted = Some(t);
        Ok(())
    }

    /// Saca una nota de la papelera.
    pub fn restore(&mut self, id: NoteId) -> Result<(), Error> {
        self.note_mut(id)?.deleted = None;
        Ok(())
    }

    /// Borra del todo las notas de la papelera. Devuelve cuántas había.
    pub fn empty_trash(&mut self) -> usize {
        let before = self.notes.len();
        let gone: Vec<&Note> = self.notes.iter().filter(|n| n.deleted.is_some()).collect();
        self.forget_attachments_of(&gone);
        self.notes.retain(|n| n.deleted.is_none());
        before - self.notes.len()
    }

    /// Borra del todo las notas que llevan en la papelera más de `max_age_secs`
    /// segundos. Devuelve cuántas se han borrado.
    pub fn purge_trash(&mut self, max_age_secs: u64) -> usize {
        let limit = note::now().saturating_sub(max_age_secs);
        let before = self.notes.len();
        let old = |n: &Note| n.deleted.is_some_and(|t| t <= limit);
        let gone: Vec<&Note> = self.notes.iter().filter(|n| old(n)).collect();
        self.forget_attachments_of(&gone);
        self.notes.retain(|n| !old(n));
        before - self.notes.len()
    }

    /// Cambia la contraseña de una vez. Equivale a [`Vault::begin_password_change`],
    /// [`PasswordChange::prepare`] y [`Vault::finish_password_change`]; úsalos por
    /// separado para no bloquear la interfaz mientras corre Argon2.
    pub fn change_password(&mut self, current: &[u8], new: &[u8]) -> Result<(), Error> {
        let keys = self.begin_password_change().prepare(current, new)?;
        self.finish_password_change(keys)
    }

    /// Primer paso de un cambio de contraseña. Solo copia datos públicos del baúl, así que
    /// el resultado puede llevarse a otro hilo para la parte lenta.
    pub fn begin_password_change(&self) -> PasswordChange {
        PasswordChange {
            kdf: self.kdf.clone(),
            wrap_nonce: self.wrap_nonce,
            wrapped_key: self.wrapped_key.clone(),
        }
    }

    /// Último paso: instala las claves nuevas, vuelve a cifrar todas las notas y guarda.
    ///
    /// La copia `.bak` se reemplaza por la versión nueva, para que no quede en disco
    /// ninguna copia que se abra con la contraseña anterior.
    ///
    /// Si devuelve un error, la contraseña no ha cambiado (ni en memoria ni en el
    /// archivo), salvo con [`Error::OldBackupRemains`].
    pub fn finish_password_change(&mut self, keys: NewKeys) -> Result<(), Error> {
        // Si la contraseña cambió entre medias, la comprobación de la actual ya no vale.
        if keys.replaces != self.wrapped_key {
            return Err(Error::WrongPasswordOrCorrupted);
        }
        let old = (
            std::mem::replace(&mut self.kdf, keys.kdf),
            std::mem::replace(&mut self.master, keys.master),
            std::mem::replace(&mut self.wrap_nonce, keys.wrap_nonce),
            std::mem::replace(&mut self.wrapped_key, keys.wrapped_key),
        );
        if let Err(e) = self.save() {
            (self.kdf, self.master, self.wrap_nonce, self.wrapped_key) = old;
            return Err(e);
        }
        // El archivo ya está con la contraseña nueva. Mejor quedarse sin copia que con
        // una que se abre con la anterior.
        if let Err(e) = replace_backup(&self.path) {
            match fs::remove_file(sibling(&self.path, ".bak")) {
                Ok(()) => {}
                Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(Error::OldBackupRemains(e)),
            }
        }
        Ok(())
    }

    /// Cifra y escribe el baúl de forma atómica, conservando la versión anterior en
    /// `<archivo>.bak`. Cada guardado usa un nonce nuevo.
    pub fn save(&self) -> Result<(), Error> {
        write_atomic(&self.path, &self.encrypted(&[])?)?;
        // El baúl ya no nombra estos adjuntos: se pueden borrar sus archivos. (La copia
        // .bak, la versión anterior, sí puede nombrarlos: restaurarla los pierde.)
        for path in self.removed_attachments.borrow_mut().drain(..) {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }

    /// Guarda una copia del baúl en `dest`, cifrada igual que el original: se abre con la
    /// misma contraseña. Si `dest` ya existe, lo sustituye (de forma atómica); no crea
    /// `.bak` allí. No cambia el baúl abierto.
    ///
    /// Los adjuntos van dentro del mismo archivo (cifrados con sus claves), para que la
    /// copia esté completa; al abrirla se vuelven a separar.
    pub fn save_copy(&self, dest: &Path) -> Result<(), Error> {
        let all: Vec<&Note> = self.notes.iter().collect();
        let files = self.included_files(&all)?;
        let included: Vec<(AttachmentId, &[u8])> =
            files.iter().map(|(id, b)| (*id, b.as_slice())).collect();
        write_replacing(dest, &self.encrypted(&included)?)
    }

    /// Prepara para compartir una nota: una copia suelta, sin fijar y fuera de la
    /// papelera, con los archivos de sus adjuntos. Lo lento (Argon2) va en
    /// [`SharedNote::write`], que se puede llamar desde otro hilo.
    pub fn prepare_share(&self, id: NoteId) -> Result<SharedNote, Error> {
        let note = self.get(id).ok_or(Error::NoteNotFound)?;
        let included = self.included_files(&[note])?;
        let mut copy = note.clone();
        copy.folder = None;
        copy.deleted = None;
        copy.pinned = false;
        Ok(SharedNote {
            note: copy,
            included,
        })
    }

    /// Comprueba, sin contraseña, que `path` parece un baúl de `notes` (cabecera válida y
    /// de una versión que se sabe leer). No dice nada de si la contraseña lo abrirá.
    pub fn check_file(path: &Path) -> Result<(), Error> {
        let bytes = read_capped(path)?;
        format::parse(&bytes).map(|_| ())
    }

    /// El archivo completo cifrado, con un nonce nuevo y, si hay, los adjuntos dentro.
    fn encrypted(&self, included: &[(AttachmentId, &[u8])]) -> Result<Vec<u8>, Error> {
        seal_vault(
            &self.kdf,
            &self.master,
            &self.wrap_nonce,
            &self.wrapped_key,
            &self.settings,
            &self.folders,
            &self.notes,
            included,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn seal_vault(
    kdf: &KdfParams,
    master: &Key,
    wrap_nonce: &[u8; NONCE_LEN],
    wrapped_key: &[u8],
    settings: &Settings,
    folders: &[Folder],
    notes: &[Note],
    included: &[(AttachmentId, &[u8])],
) -> Result<Vec<u8>, Error> {
    let header = format::encode_header(kdf);
    let mut prefix = Vec::with_capacity(PREFIX_LEN);
    prefix.extend_from_slice(&header);
    prefix.extend_from_slice(wrap_nonce);
    prefix.extend_from_slice(wrapped_key);
    debug_assert_eq!(prefix.len(), PREFIX_LEN);

    let plain = codec::encode(settings, folders, notes, included)?;
    let payload_nonce = crypto::random_nonce()?;
    let payload = crypto::seal(master, &payload_nonce, &plain, &prefix)?;

    let mut file_bytes = prefix;
    file_bytes.extend_from_slice(&payload_nonce);
    file_bytes.extend_from_slice(&payload);
    Ok(file_bytes)
}

/// Lo que hace falta para deshacer [`Vault::delete_folder`]: las carpetas eliminadas (sus
/// nombres se borran de memoria al soltarlas) y dónde estaba cada una de sus notas.
pub struct FolderRemoval {
    folders: Vec<Folder>,
    /// Nota, su carpeta y si ya estaba en la papelera (y desde cuándo).
    notes: Vec<(NoteId, Option<FolderId>, Option<u64>)>,
    /// Cuándo se mandaron sus notas a la papelera.
    at: u64,
}

impl FolderRemoval {
    /// Cuántas carpetas se eliminaron, contando la de arriba.
    pub fn folder_count(&self) -> usize {
        self.folders.len()
    }
}

impl std::fmt::Debug for FolderRemoval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FolderRemoval")
            .field("folders", &self.folders.len())
            .field("notes", &self.notes.len())
            .finish_non_exhaustive()
    }
}

/// Notas borradas del todo que aún se pueden devolver ([`Vault::undelete`]). Mientras
/// existen, los archivos de sus adjuntos siguen en el disco, cifrados; [`Vault::discard`]
/// los borra. Su contenido se borra de memoria al soltarlas, y `Debug` no lo muestra.
pub struct DeletedNotes {
    notes: Vec<Note>,
}

impl DeletedNotes {
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Las notas, para volver a abrir la que estaba abierta al deshacer.
    pub fn ids(&self) -> Vec<NoteId> {
        self.notes.iter().map(|n| n.id).collect()
    }
}

impl std::fmt::Debug for DeletedNotes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeletedNotes")
            .field("notes", &self.notes.len())
            .finish_non_exhaustive()
    }
}

/// Una nota lista para compartir como baúl propio (ver [`Vault::prepare_share`]). Su
/// contenido se borra de memoria al soltarla.
pub struct SharedNote {
    note: Note,
    included: Vec<(AttachmentId, Vec<u8>)>,
}

impl std::fmt::Debug for SharedNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedNote").finish_non_exhaustive()
    }
}

impl SharedNote {
    /// Crea en `dest` un baúl nuevo con solo esta nota y sus adjuntos, con su propia
    /// contraseña y su propia clave maestra: quien lo reciba no puede abrir con ella nada
    /// más. Se abre en `notes` como cualquier copia. Si `dest` existe, lo sustituye.
    ///
    /// Tarda lo que Argon2: llámalo fuera del hilo de la interfaz.
    pub fn write(self, dest: &Path, password: &[u8], kdf: KdfParams) -> Result<(), Error> {
        if password.is_empty() {
            return Err(Error::EmptyPassword);
        }
        let master = crypto::random_key()?;
        let (wrap_nonce, wrapped_key) = wrap(&master, password, &kdf)?;
        let SharedNote { note, included } = self;
        let included: Vec<(AttachmentId, &[u8])> =
            included.iter().map(|(id, b)| (*id, b.as_slice())).collect();
        let bytes = seal_vault(
            &kdf,
            &master,
            &wrap_nonce,
            &wrapped_key,
            &Settings::default(),
            &[],
            &[note],
            &included,
        )?;
        write_replacing(dest, &bytes)
    }
}

/// Cambio de contraseña en curso: copia de la parte pública del baúl. Ver
/// [`Vault::begin_password_change`].
pub struct PasswordChange {
    kdf: KdfParams,
    wrap_nonce: [u8; NONCE_LEN],
    wrapped_key: Vec<u8>,
}

impl std::fmt::Debug for PasswordChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasswordChange").finish_non_exhaustive()
    }
}

impl PasswordChange {
    /// La parte lenta (dos derivaciones con Argon2): comprueba la contraseña actual y
    /// genera una clave maestra nueva envuelta con la contraseña nueva.
    ///
    /// La clave maestra se renueva para que quien conociera la contraseña anterior y
    /// guarde una copia antigua del baúl no pueda descifrar las versiones futuras.
    pub fn prepare(self, current: &[u8], new: &[u8]) -> Result<NewKeys, Error> {
        if new.is_empty() {
            return Err(Error::EmptyPassword);
        }
        let header = format::encode_header(&self.kdf);
        let kek = crypto::derive_kek(current, &self.kdf)?;
        // Solo comprobamos que la contraseña actual abre la clave envuelta.
        crypto::open(&kek, &self.wrap_nonce, &self.wrapped_key, &header)?;

        let kdf = self.kdf.fresh_salt()?;
        let master = crypto::random_key()?;
        let (wrap_nonce, wrapped_key) = wrap(&master, new, &kdf)?;
        Ok(NewKeys {
            kdf,
            master,
            wrap_nonce,
            wrapped_key,
            replaces: self.wrapped_key,
        })
    }
}

/// Claves nuevas listas para [`Vault::finish_password_change`]. Contiene la clave maestra
/// nueva y se borra de memoria al soltarse.
pub struct NewKeys {
    kdf: KdfParams,
    master: Key,
    wrap_nonce: [u8; NONCE_LEN],
    wrapped_key: Vec<u8>,
    /// Clave envuelta contra la que se comprobó la contraseña actual.
    replaces: Vec<u8>,
}

impl std::fmt::Debug for NewKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewKeys").finish_non_exhaustive()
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

/// Bloqueo exclusivo de `<baúl>.lock` mientras el baúl está abierto.
///
/// Se bloquea un archivo hermano dedicado y no el `.vault` directamente porque
/// `write_atomic` sustituye el `.vault` con `rename` (en Unix cambiaría de inodo y otro
/// proceso podría bloquear el nuevo; en Windows fallaría el renombrado). El `.lock` no se
/// borra en `Drop` para evitar la carrera clásica de `flock` al borrar un archivo en uso.
struct VaultLock {
    _file: File,
}

fn lock_path(vault: &Path) -> PathBuf {
    sibling(vault, ".lock")
}

fn acquire_lock(vault: &Path) -> Result<VaultLock, Error> {
    let path = lock_path(vault);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(&path)?;
    match file.try_lock() {
        Ok(()) => Ok(VaultLock { _file: file }),
        Err(std::fs::TryLockError::WouldBlock) => Err(Error::AlreadyOpen),
        Err(std::fs::TryLockError::Error(e)) => Err(Error::Io(e)),
    }
}

/// Carpeta de los adjuntos de un baúl: `<baúl>.adjuntos`.
fn attachments_dir(vault: &Path) -> PathBuf {
    sibling(vault, ".adjuntos")
}

/// Crea la carpeta (si no existe) solo accesible por el usuario.
fn create_private_dir(dir: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir).map_err(Error::from)
    }
}

/// Lee un archivo entero si no pasa de `max` bytes.
fn read_limited(path: &Path, max: usize) -> Result<Vec<u8>, Error> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if len > max as u64 {
        return Err(Error::WrongPasswordOrCorrupted);
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(Error::WrongPasswordOrCorrupted);
    }
    Ok(bytes)
}

/// Escribe `bytes` en `dest` de forma atómica (temporal y renombrado), solo legible por el
/// usuario y sin `.bak`. Sustituye `dest` si existe.
fn write_replacing(dest: &Path, bytes: &[u8]) -> Result<(), Error> {
    // Un nombre que no choque con archivos del usuario en esa carpeta.
    let tmp = sibling(dest, ".notes-tmp");
    let _ = fs::remove_file(&tmp);
    {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        restrict_permissions(&f)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, dest)?;
    sync_parent_dir(dest);
    Ok(())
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
        replace_backup(path)?;
    }

    fs::rename(&tmp, path)?;
    sync_parent_dir(path);
    Ok(())
}

/// Sustituye `.bak` por una copia del archivo actual, de forma atómica.
fn replace_backup(path: &Path) -> std::io::Result<()> {
    let bak_tmp = sibling(path, ".bak.tmp");
    fs::copy(path, &bak_tmp)?;
    fs::rename(&bak_tmp, sibling(path, ".bak"))?;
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
        // Marcadores largos: uno corto (como "pw") aparece a veces por azar en los bytes
        // cifrados y el test fallaría sin motivo.
        let mut v = Vault::create_with_params(&path, b"MARCADOR_CONTRASENA", fast()).unwrap();
        v.add("MARCADOR_TITULO".into(), "MARCADOR_CUERPO".into())
            .unwrap();
        v.save().unwrap();
        let bytes = fs::read(&path).unwrap();
        for needle in [
            &b"MARCADOR_TITULO"[..],
            b"MARCADOR_CUERPO",
            b"MARCADOR_CONTRASENA",
        ] {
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
        v.change_password(b"vieja", b"nueva").unwrap();
        drop(v);

        assert!(Vault::open(&path, b"vieja").is_err());
        let v = Vault::open(&path, b"nueva").unwrap();
        assert_eq!(v.get(id).unwrap().body(), "b");
    }

    #[test]
    fn change_password_requires_current() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"vieja", fast()).unwrap();
        assert!(matches!(
            v.change_password(b"equivocada", b"nueva"),
            Err(Error::WrongPasswordOrCorrupted)
        ));
        assert!(matches!(
            v.change_password(b"vieja", b""),
            Err(Error::EmptyPassword)
        ));
        drop(v);
        Vault::open(&path, b"vieja").unwrap();
    }

    /// Con la contraseña anterior y una copia antigua del archivo se obtiene la clave
    /// maestra antigua; no debe servir para descifrar el baúl tras el cambio.
    #[test]
    fn change_password_rotates_master_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"vieja", fast()).unwrap();
        v.add("secreto".into(), String::new()).unwrap();
        v.save().unwrap();
        let before = fs::read(&path).unwrap();
        v.change_password(b"vieja", b"nueva").unwrap();
        let after = fs::read(&path).unwrap();

        let old = format::parse(&before).unwrap();
        let kek = crypto::derive_kek(b"vieja", &old.kdf).unwrap();
        let old_master = crypto::open(&kek, &old.wrap_nonce, old.wrapped_key, old.header).unwrap();
        let mut old_master_key: Key = Default::default();
        old_master_key.copy_from_slice(&old_master);

        let new = format::parse(&after).unwrap();
        assert!(
            crypto::open(&old_master_key, &new.payload_nonce, new.payload, new.prefix).is_err()
        );
    }

    #[test]
    fn change_password_replaces_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"vieja", fast()).unwrap();
        v.add("t".into(), String::new()).unwrap();
        v.save().unwrap();
        v.change_password(b"vieja", b"nueva").unwrap();

        let bak = sibling(&path, ".bak");
        assert!(Vault::open(&bak, b"vieja").is_err());
        assert_eq!(Vault::open(&bak, b"nueva").unwrap().notes().len(), 1);
        assert!(!sibling(&path, ".bak.tmp").exists());
    }

    #[test]
    fn stale_password_change_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"a", fast()).unwrap();
        let stale = v.begin_password_change().prepare(b"a", b"c").unwrap();
        v.change_password(b"a", b"b").unwrap();
        assert!(matches!(
            v.finish_password_change(stale),
            Err(Error::WrongPasswordOrCorrupted)
        ));
        drop(v);
        Vault::open(&path, b"b").unwrap();
    }

    /// Si no se puede guardar, el baúl en memoria sigue con la contraseña anterior: un
    /// guardado posterior no debe cambiarla sin que el usuario lo sepa.
    #[cfg(unix)]
    #[test]
    fn failed_password_change_keeps_old_password() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"vieja", fast()).unwrap();

        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
        // Root (p. ej. en un contenedor) escribe aunque la carpeta sea de solo lectura: ahí
        // la prueba no puede provocar el fallo de escritura que comprueba.
        if fs::write(dir.path().join("sonda"), b"").is_ok() {
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
            return;
        }
        let result = v.change_password(b"vieja", b"nueva");
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(matches!(result, Err(Error::Io(_))));

        v.save().unwrap();
        drop(v);
        Vault::open(&path, b"vieja").unwrap();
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
        drop(v);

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

    /// Copia el baúl v1 de `tests/fixtures` (creado con la versión anterior del código)
    /// a un directorio temporal, para no modificar el original.
    fn v1_fixture(dir: &tempfile::TempDir) -> PathBuf {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1.vault");
        let dst = dir.path().join("v1.vault");
        fs::copy(src, &dst).unwrap();
        dst
    }

    #[test]
    fn opens_v1_vault_and_upgrades_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = v1_fixture(&dir);
        assert_eq!(fs::read(&path).unwrap()[8..10], 1u16.to_le_bytes());

        let mut v = Vault::open(&path, b"prueba-v1").unwrap();
        assert_eq!(v.notes().len(), 2);
        assert!(v.folders().is_empty());
        let titles: Vec<_> = v.notes().iter().map(|n| n.title().to_string()).collect();
        assert!(titles.contains(&"Nota de la v1".to_string()));
        let second = v
            .notes()
            .iter()
            .find(|n| n.title() == "Segunda nota")
            .unwrap();
        assert_eq!(second.body(), "Con acentos: cámara, año, ü.");
        assert!(
            v.notes()
                .iter()
                .all(|n| n.folder().is_none() && !n.in_trash())
        );

        let f = v.add_folder("Nueva".into(), None).unwrap();
        let id = v.notes()[0].id();
        v.move_note(id, Some(f)).unwrap();
        v.save().unwrap();
        drop(v);

        // Ya está en la versión actual y conserva todo.
        assert_eq!(
            fs::read(&path).unwrap()[8..10],
            format::VERSION.to_le_bytes()
        );
        let v = Vault::open(&path, b"prueba-v1").unwrap();
        assert_eq!(v.notes().len(), 2);
        assert_eq!(v.get(id).unwrap().folder(), Some(f));
        // La copia .bak es la v1 original y se sigue abriendo.
        Vault::open(sibling(&path, ".bak"), b"prueba-v1").unwrap();
    }

    /// Copia el baúl v2 de `tests/fixtures` (creado con el código de la versión 2: una
    /// carpeta "Viajes" con "Billetes", "Suelta" sin carpeta y "Borrada" en la papelera).
    fn v2_fixture(dir: &tempfile::TempDir) -> PathBuf {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v2.vault");
        let dst = dir.path().join("v2.vault");
        fs::copy(src, &dst).unwrap();
        dst
    }

    #[test]
    fn opens_v2_vault_and_upgrades_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = v2_fixture(&dir);
        assert_eq!(fs::read(&path).unwrap()[8..10], 2u16.to_le_bytes());

        let mut v = Vault::open(&path, b"prueba-v2").unwrap();
        assert_eq!(v.auto_lock_secs(), Some(codec::DEFAULT_AUTO_LOCK_SECS));
        assert_eq!(v.folders().len(), 1);
        let viajes = v.folders()[0].id();
        assert_eq!(v.folders()[0].name(), "Viajes");
        let by_title = |v: &Vault, t: &str| v.notes().iter().find(|n| n.title() == t).cloned();
        let billetes = by_title(&v, "Billetes").unwrap();
        assert_eq!(billetes.folder(), Some(viajes));
        assert_eq!(billetes.body(), "Tren a Lisboa el día 3");
        assert!(by_title(&v, "Suelta").unwrap().folder().is_none());
        assert!(by_title(&v, "Borrada").unwrap().in_trash());

        v.set_auto_lock_secs(None);
        v.save().unwrap();
        drop(v);

        // Ya está en la versión actual y conserva todo, más el ajuste nuevo.
        assert_eq!(
            fs::read(&path).unwrap()[8..10],
            format::VERSION.to_le_bytes()
        );
        let v = Vault::open(&path, b"prueba-v2").unwrap();
        assert_eq!(v.auto_lock_secs(), None);
        assert_eq!(v.notes().len(), 3);
        assert_eq!(by_title(&v, "Billetes").unwrap().folder(), Some(viajes));
        // La copia .bak es la v2 original y se sigue abriendo.
        let bak = Vault::open(sibling(&path, ".bak"), b"prueba-v2").unwrap();
        assert_eq!(bak.auto_lock_secs(), Some(codec::DEFAULT_AUTO_LOCK_SECS));
    }

    #[test]
    fn move_to_renames_with_backup_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Viejo.vault");
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        v.add("t".into(), "b".into()).unwrap();
        v.save().unwrap(); // crea el .bak
        assert!(sibling(&path, ".bak").exists());

        // Otro baúl ya ocupa el nombre: no se toca nada.
        let other = dir.path().join("Otro.vault");
        Vault::create_with_params(&other, b"otra", fast()).unwrap();
        assert!(v.move_to(&other).is_err());
        assert_eq!(v.path(), path.as_path());
        assert!(path.exists());
        Vault::open(&other, b"otra").unwrap();

        let new = dir.path().join("Nuevo.vault");
        v.move_to(&new).unwrap();
        assert_eq!(v.path(), new.as_path());
        assert!(!path.exists() && !sibling(&path, ".bak").exists());
        assert!(sibling(&new, ".bak").exists());
        // Se sigue guardando y abriendo con el nombre nuevo.
        v.add("otra".into(), String::new()).unwrap();
        v.save().unwrap();
        drop(v);
        assert_eq!(Vault::open(&new, b"pw").unwrap().notes().len(), 2);
    }

    #[test]
    fn save_copy_opens_with_same_password() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        v.add("copia".into(), "texto".into()).unwrap();
        let dest = dir.path().join("copia.vault");
        v.save_copy(&dest).unwrap();
        assert!(Vault::check_file(&dest).is_ok());
        assert!(!sibling(&dest, ".bak").exists() && !sibling(&dest, ".notes-tmp").exists());
        let copy = Vault::open(&dest, b"pw").unwrap();
        assert_eq!(copy.notes()[0].title(), "copia");
        drop(copy);
        // El original no ha cambiado de sitio y sigue abriéndose.
        assert_eq!(v.path(), path.as_path());
        // Sustituir una copia anterior.
        v.add("otra".into(), String::new()).unwrap();
        v.save_copy(&dest).unwrap();
        assert_eq!(Vault::open(&dest, b"pw").unwrap().notes().len(), 2);
    }

    #[test]
    fn share_note_has_only_that_note_and_its_own_password() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Vault::create_with_params(tmp_vault(&dir), b"mia", fast()).unwrap();
        let f = v.add_folder("Privado".into(), None).unwrap();
        let id = v.add("Compartida".into(), "texto".into()).unwrap();
        v.add("Secreta".into(), "no".into()).unwrap();
        v.move_note(id, Some(f)).unwrap();
        v.set_pinned(id, true).unwrap();

        let dest = dir.path().join("Compartida.vault");
        v.prepare_share(id)
            .unwrap()
            .write(&dest, b"otra", fast())
            .unwrap();
        assert!(Vault::open(&dest, b"mia").is_err());
        let shared = Vault::open(&dest, b"otra").unwrap();
        assert_eq!(shared.notes().len(), 1);
        assert!(shared.folders().is_empty());
        let n = &shared.notes()[0];
        assert_eq!((n.title(), n.body()), ("Compartida", "texto"));
        assert!(n.folder().is_none() && !n.pinned() && !n.in_trash());
        assert!(!sibling(&dest, ".bak").exists() && !sibling(&dest, ".notes-tmp").exists());
    }

    #[test]
    fn check_file_rejects_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("nota.txt");
        fs::write(&other, "hola").unwrap();
        assert!(Vault::check_file(&other).is_err());
        let path = tmp_vault(&dir);
        Vault::create_with_params(&path, b"pw", fast()).unwrap();
        assert!(Vault::check_file(&path).is_ok());
    }

    /// Copia el baúl v3 de `tests/fixtures` (creado con el código de la versión 3:
    /// autobloqueo de 15 minutos, "Tortilla" en la carpeta "Recetas", "Ideas" suelta y
    /// "Vieja" en la papelera).
    fn v3_fixture(dir: &tempfile::TempDir) -> PathBuf {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v3.vault");
        let dst = dir.path().join("v3.vault");
        fs::copy(src, &dst).unwrap();
        dst
    }

    #[test]
    fn opens_v3_vault_and_upgrades_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = v3_fixture(&dir);
        assert_eq!(fs::read(&path).unwrap()[8..10], 3u16.to_le_bytes());

        let mut v = Vault::open(&path, b"prueba-v3").unwrap();
        assert_eq!(v.auto_lock_secs(), Some(900));
        assert_eq!(v.sort_order(), SortOrder::Modified);
        assert_eq!(v.folders()[0].name(), "Recetas");
        let by_title = |v: &Vault, t: &str| v.notes().iter().find(|n| n.title() == t).cloned();
        let tortilla = by_title(&v, "Tortilla").unwrap();
        assert_eq!(tortilla.folder(), Some(v.folders()[0].id()));
        assert_eq!(tortilla.body(), "Huevos, patatas y cebolla");
        assert!(by_title(&v, "Vieja").unwrap().in_trash());
        assert!(v.notes().iter().all(|n| !n.pinned()));

        v.set_pinned(tortilla.id(), true).unwrap();
        v.set_sort_order(SortOrder::Title);
        v.save().unwrap();
        drop(v);

        assert_eq!(
            fs::read(&path).unwrap()[8..10],
            format::VERSION.to_le_bytes()
        );
        let v = Vault::open(&path, b"prueba-v3").unwrap();
        assert_eq!(v.sort_order(), SortOrder::Title);
        assert_eq!(v.auto_lock_secs(), Some(900));
        assert!(by_title(&v, "Tortilla").unwrap().pinned());
        assert!(!by_title(&v, "Ideas").unwrap().pinned());
        // La copia .bak es la v3 original y se sigue abriendo.
        Vault::open(sibling(&path, ".bak"), b"prueba-v3").unwrap();
    }

    #[test]
    fn pinning_keeps_modification_date() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Vault::create_with_params(tmp_vault(&dir), b"pw", fast()).unwrap();
        let id = v.add("t".into(), "b".into()).unwrap();
        let before = v.get(id).unwrap().updated();
        v.set_pinned(id, true).unwrap();
        assert!(v.get(id).unwrap().pinned());
        assert_eq!(v.get(id).unwrap().updated(), before);
    }

    /// Copia el baúl v4 de `tests/fixtures` (creado con el código de la versión 4:
    /// autobloqueo de 30 min, orden por título, "Reunión" fijada en "Trabajo", "Compra"
    /// suelta y "Borrador" en la papelera).
    fn v4_fixture(dir: &tempfile::TempDir) -> PathBuf {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v4.vault");
        let dst = dir.path().join("v4.vault");
        fs::copy(src, &dst).unwrap();
        dst
    }

    #[test]
    fn opens_v4_vault_and_upgrades_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = v4_fixture(&dir);
        assert_eq!(fs::read(&path).unwrap()[8..10], 4u16.to_le_bytes());
        let mut v = Vault::open(&path, b"prueba-v4").unwrap();
        assert_eq!(v.auto_lock_secs(), Some(1800));
        assert_eq!(v.sort_order(), SortOrder::Title);
        let by_title = |v: &Vault, t: &str| v.notes().iter().find(|n| n.title() == t).cloned();
        let reunion = by_title(&v, "Reunión").unwrap();
        assert!(reunion.pinned());
        assert_eq!(
            v.folder(reunion.folder().unwrap()).unwrap().name(),
            "Trabajo"
        );
        assert!(by_title(&v, "Borrador").unwrap().in_trash());
        assert!(v.notes().iter().all(|n| n.attachments().is_empty()));

        v.add_attachment(reunion.id(), "orden.txt".into(), b"1. Presupuesto")
            .unwrap();
        v.save().unwrap();
        drop(v);
        assert_eq!(
            fs::read(&path).unwrap()[8..10],
            format::VERSION.to_le_bytes()
        );
        let v = Vault::open(&path, b"prueba-v4").unwrap();
        let reunion = by_title(&v, "Reunión").unwrap();
        let att = &reunion.attachments()[0];
        assert_eq!(att.name(), "orden.txt");
        assert_eq!(
            &*v.read_attachment(reunion.id(), att.id()).unwrap(),
            b"1. Presupuesto"
        );
        // La copia .bak es la v4 original y se sigue abriendo.
        Vault::open(sibling(&path, ".bak"), b"prueba-v4").unwrap();
    }

    /// Copia el baúl v5 de `tests/fixtures` (creado con el código de la versión 5 con
    /// `save_copy`, así que lleva su adjunto dentro: autobloqueo de 15 min, orden por
    /// creación, "Kioto" fijada en "Viajes › Japón" con el adjunto "plan.txt", "Compra"
    /// suelta y "Borrador" en la papelera).
    fn v5_fixture(dir: &tempfile::TempDir) -> PathBuf {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v5.vault");
        let dst = dir.path().join("v5.vault");
        fs::copy(src, &dst).unwrap();
        dst
    }

    #[test]
    fn opens_v5_vault_and_upgrades_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = v5_fixture(&dir);
        assert_eq!(fs::read(&path).unwrap()[8..10], 5u16.to_le_bytes());
        let mut v = Vault::open(&path, b"prueba-v5").unwrap();
        assert_eq!(v.auto_lock_secs(), Some(900));
        assert_eq!(v.sort_order(), SortOrder::Created);
        assert!(v.collapsed_folders().is_empty());
        let by_title = |v: &Vault, t: &str| v.notes().iter().find(|n| n.title() == t).cloned();
        let kioto = by_title(&v, "Kioto").unwrap();
        assert!(kioto.pinned());
        let japon = v.folder(kioto.folder().unwrap()).unwrap().clone();
        assert_eq!(japon.name(), "Japón");
        let viajes = japon.parent().unwrap();
        assert_eq!(v.folder(viajes).unwrap().name(), "Viajes");
        assert!(by_title(&v, "Borrador").unwrap().in_trash());
        assert!(by_title(&v, "Compra").unwrap().folder().is_none());
        let att = &kioto.attachments()[0];
        assert_eq!(att.name(), "plan.txt");
        assert_eq!(
            &*v.read_attachment(kioto.id(), att.id()).unwrap(),
            b"Dia 1: templos"
        );

        assert!(v.set_collapsed_folders([japon.id()]));
        v.save().unwrap();
        drop(v);
        assert_eq!(
            fs::read(&path).unwrap()[8..10],
            format::VERSION.to_le_bytes()
        );
        let v = Vault::open(&path, b"prueba-v5").unwrap();
        assert_eq!(v.collapsed_folders(), [japon.id()]);
        assert_eq!(v.auto_lock_secs(), Some(900));
        // La copia .bak es la v5 original y se sigue abriendo.
        Vault::open(sibling(&path, ".bak"), b"prueba-v5").unwrap();
    }

    #[test]
    fn collapsed_folders_are_saved_and_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plegadas.vault");
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let a = v.add_folder("A".into(), None).unwrap();
        let b = v.add_folder("B".into(), None).unwrap();
        let c = v.add_folder("C".into(), Some(a)).unwrap();
        // Sin repetir, ordenadas y solo las que existen.
        assert!(v.set_collapsed_folders([c, a, c, FolderId([0xEE; 16])]));
        assert!(!v.set_collapsed_folders([a, c]));
        assert_eq!(v.collapsed_folders().len(), 2);
        v.save().unwrap();
        drop(v);

        let mut v = Vault::open(&path, b"pw").unwrap();
        let mut expected = vec![a, c];
        expected.sort_unstable();
        assert_eq!(v.collapsed_folders(), expected);
        // La carpeta eliminada deja de contar al volver a abrir el baúl.
        v.delete_folder(a).unwrap();
        v.save().unwrap();
        drop(v);
        let v = Vault::open(&path, b"pw").unwrap();
        assert!(v.collapsed_folders().is_empty());
        assert!(v.folder(b).is_some());
    }

    fn files_in(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .map(|e| e.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    #[test]
    fn attachments_are_encrypted_files_and_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let note = v.add("t".into(), "b".into()).unwrap();
        let secret = b"MARCADOR_ADJUNTO secreto";
        let id = v
            .add_attachment(note, "MARCADOR_NOMBRE.txt".into(), secret)
            .unwrap();
        v.save().unwrap();
        let files = files_in(&v.attachments_dir());
        assert_eq!(files.len(), 1);
        // Ni el contenido ni el nombre aparecen en ningún archivo.
        for f in files.iter().chain([&path]) {
            let bytes = fs::read(f).unwrap();
            for needle in [&b"MARCADOR_ADJUNTO"[..], b"MARCADOR_NOMBRE"] {
                assert!(!bytes.windows(needle.len()).any(|w| w == needle));
            }
        }
        drop(v);
        let v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(&*v.read_attachment(note, id).unwrap(), secret);
    }

    #[test]
    fn removed_attachment_files_go_after_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        let b = v.add("b".into(), String::new()).unwrap();
        let ia = v.add_attachment(a, "a".into(), b"aaa").unwrap();
        v.add_attachment(b, "b".into(), b"bbb").unwrap();
        v.save().unwrap();
        assert_eq!(files_in(&v.attachments_dir()).len(), 2);

        v.remove_attachment(a, ia).unwrap();
        // Hasta guardar, el archivo sigue (el baúl en disco aún lo nombra).
        assert_eq!(files_in(&v.attachments_dir()).len(), 2);
        v.save().unwrap();
        assert_eq!(files_in(&v.attachments_dir()).len(), 1);

        // Una nota en la papelera conserva sus adjuntos hasta vaciarla.
        v.trash(b).unwrap();
        v.save().unwrap();
        assert_eq!(files_in(&v.attachments_dir()).len(), 1);
        v.empty_trash();
        v.save().unwrap();
        assert!(files_in(&v.attachments_dir()).is_empty());
    }

    #[test]
    fn attachments_survive_password_change_and_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"vieja", fast()).unwrap();
        let note = v.add("t".into(), String::new()).unwrap();
        let id = v.add_attachment(note, "x".into(), b"datos").unwrap();
        v.save().unwrap();
        v.change_password(b"vieja", b"nueva").unwrap();
        let new = dir.path().join("Otro.vault");
        v.move_to(&new).unwrap();
        assert!(!attachments_dir(&path).exists());
        assert_eq!(files_in(&v.attachments_dir()).len(), 1);
        drop(v);
        let v = Vault::open(&new, b"nueva").unwrap();
        assert_eq!(&*v.read_attachment(note, id).unwrap(), b"datos");
    }

    #[test]
    fn copies_and_shared_notes_carry_their_attachments() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let note = v.add("con adjunto".into(), String::new()).unwrap();
        let id = v.add_attachment(note, "foto.jpg".into(), b"JPEG").unwrap();
        v.save().unwrap();

        // Copia del baúl, llevada a otra carpeta sin su carpeta de adjuntos.
        let other = tempfile::tempdir().unwrap();
        let copy = other.path().join("copia.vault");
        v.save_copy(&copy).unwrap();
        let c = Vault::open(&copy, b"pw").unwrap();
        assert_eq!(&*c.read_attachment(note, id).unwrap(), b"JPEG");
        assert_eq!(files_in(&c.attachments_dir()).len(), 1);

        // Nota compartida.
        let shared = other.path().join("compartida.vault");
        v.prepare_share(note)
            .unwrap()
            .write(&shared, b"otra", fast())
            .unwrap();
        let s = Vault::open(&shared, b"otra").unwrap();
        let n = &s.notes()[0];
        assert_eq!(n.attachments()[0].name(), "foto.jpg");
        assert_eq!(&*s.read_attachment(n.id(), id).unwrap(), b"JPEG");
    }

    #[test]
    fn attachment_size_limit() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Vault::create_with_params(tmp_vault(&dir), b"pw", fast()).unwrap();
        let note = v.add("t".into(), String::new()).unwrap();
        let big = vec![0u8; attachment::MAX_ATTACHMENT_BYTES + 1];
        assert!(matches!(
            v.add_attachment(note, "grande".into(), &big),
            Err(Error::AttachmentTooLarge)
        ));
    }

    #[test]
    fn auto_lock_setting_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        assert_eq!(v.auto_lock_secs(), Some(codec::DEFAULT_AUTO_LOCK_SECS));
        v.set_auto_lock_secs(Some(3600));
        v.save().unwrap();
        drop(v);
        assert_eq!(
            Vault::open(&path, b"pw").unwrap().auto_lock_secs(),
            Some(3600)
        );
    }

    #[test]
    fn change_password_on_v1_vault() {
        let dir = tempfile::tempdir().unwrap();
        let path = v1_fixture(&dir);
        let mut v = Vault::open(&path, b"prueba-v1").unwrap();
        v.change_password(b"prueba-v1", b"nueva").unwrap();
        drop(v);
        assert_eq!(Vault::open(&path, b"nueva").unwrap().notes().len(), 2);
    }

    #[test]
    fn rejects_newer_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let mut bytes = fs::read(&path).unwrap();
        bytes[8..10].copy_from_slice(&(format::VERSION + 1).to_le_bytes());
        fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            Vault::open(&path, b"pw"),
            Err(Error::UnsupportedVersion(_))
        ));
    }

    #[test]
    fn folders_persist() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let f = v.add_folder("Viajes".into(), None).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        let b = v.add("b".into(), String::new()).unwrap();
        v.move_note(a, Some(f)).unwrap();
        v.rename_folder(f, "Vacaciones".into()).unwrap();
        v.save().unwrap();
        drop(v);

        let v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(v.folders().len(), 1);
        assert_eq!(v.folder(f).unwrap().name(), "Vacaciones");
        assert_eq!(v.get(a).unwrap().folder(), Some(f));
        assert_eq!(v.get(b).unwrap().folder(), None);
    }

    #[test]
    fn move_to_missing_folder_fails() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Vault::create_with_params(tmp_vault(&dir), b"pw", fast()).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        let f = v.add_folder("x".into(), None).unwrap();
        v.delete_folder(f).unwrap();
        assert!(matches!(
            v.move_note(a, Some(f)),
            Err(Error::FolderNotFound)
        ));
    }

    #[test]
    fn deleting_folder_sends_notes_to_trash() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Vault::create_with_params(tmp_vault(&dir), b"pw", fast()).unwrap();
        let f = v.add_folder("Viajes".into(), None).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        let b = v.add("b".into(), String::new()).unwrap();
        v.move_note(a, Some(f)).unwrap();
        v.delete_folder(f).unwrap();

        assert!(v.folders().is_empty());
        let a = v.get(a).unwrap();
        assert!(a.in_trash());
        assert_eq!(a.folder(), None);
        assert!(!v.get(b).unwrap().in_trash());
    }

    #[test]
    fn subfolders_persist_and_move() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let viajes = v.add_folder("Viajes".into(), None).unwrap();
        let japon = v.add_folder("Japón".into(), Some(viajes)).unwrap();
        let tokio = v.add_folder("Tokio".into(), Some(japon)).unwrap();
        let recetas = v.add_folder("Recetas".into(), None).unwrap();
        assert!(matches!(
            v.add_folder("x".into(), Some(FolderId([7; 16]))),
            Err(Error::FolderNotFound)
        ));
        v.save().unwrap();
        drop(v);

        let mut v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(v.folder(viajes).unwrap().parent(), None);
        assert_eq!(v.folder(japon).unwrap().parent(), Some(viajes));
        assert_eq!(v.folder(tokio).unwrap().parent(), Some(japon));
        let mut below = v.subfolders(viajes);
        below.sort();
        let mut expected = vec![japon, tokio];
        expected.sort();
        assert_eq!(below, expected);
        assert!(v.subfolders(recetas).is_empty());

        // Ni dentro de sí misma ni de una de sus subcarpetas.
        for target in [viajes, japon, tokio] {
            assert!(matches!(
                v.move_folder(viajes, Some(target)),
                Err(Error::FolderInsideItself)
            ));
        }
        assert!(matches!(
            v.move_folder(viajes, Some(FolderId([7; 16]))),
            Err(Error::FolderNotFound)
        ));
        // Se lleva sus subcarpetas: Tokio sigue dentro de Japón.
        v.move_folder(japon, Some(recetas)).unwrap();
        v.move_folder(recetas, Some(viajes)).unwrap();
        v.move_folder(tokio, None).unwrap();
        v.save().unwrap();
        drop(v);

        let v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(v.folder(recetas).unwrap().parent(), Some(viajes));
        assert_eq!(v.folder(japon).unwrap().parent(), Some(recetas));
        assert_eq!(v.folder(tokio).unwrap().parent(), None);
    }

    #[test]
    fn deleting_a_folder_can_be_undone() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let viajes = v.add_folder("Viajes".into(), None).unwrap();
        let japon = v.add_folder("Japón".into(), Some(viajes)).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        let b = v.add("b".into(), String::new()).unwrap();
        let ya = v.add("ya en la papelera".into(), String::new()).unwrap();
        v.move_note(a, Some(viajes)).unwrap();
        v.move_note(b, Some(japon)).unwrap();
        v.move_note(ya, Some(japon)).unwrap();
        v.trash(ya).unwrap();
        let trashed_at = v.get(ya).unwrap().deleted_at();

        let removal = v.delete_folder(viajes).unwrap();
        assert_eq!(removal.folder_count(), 2);
        assert!(v.folders().is_empty());
        v.save().unwrap();
        v.undo_delete_folder(removal);
        v.save().unwrap();
        drop(v);

        let v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(v.folder(japon).unwrap().parent(), Some(viajes));
        assert_eq!(v.folder(japon).unwrap().name(), "Japón");
        let (a, b, ya) = (v.get(a).unwrap(), v.get(b).unwrap(), v.get(ya).unwrap());
        assert!(!a.in_trash() && a.folder() == Some(viajes));
        assert!(!b.in_trash() && b.folder() == Some(japon));
        // La que ya estaba en la papelera sigue ahí, pero vuelve a saber su carpeta.
        assert_eq!(ya.deleted_at(), trashed_at);
        assert_eq!(ya.folder(), Some(japon));
    }

    #[test]
    fn undoing_a_folder_deletion_respects_later_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Vault::create_with_params(tmp_vault(&dir), b"pw", fast()).unwrap();
        let viajes = v.add_folder("Viajes".into(), None).unwrap();
        let japon = v.add_folder("Japón".into(), Some(viajes)).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        let b = v.add("b".into(), String::new()).unwrap();
        v.move_note(a, Some(japon)).unwrap();
        v.move_note(b, Some(japon)).unwrap();
        let removal = v.delete_folder(japon).unwrap();
        // Entretanto: se borra la carpeta madre, se restaura una nota y otra se borra.
        v.delete_folder(viajes).unwrap();
        v.restore(a).unwrap();
        v.delete(b).unwrap();

        v.undo_delete_folder(removal);
        assert_eq!(v.folder(japon).unwrap().parent(), None);
        assert!(v.folder(viajes).is_none());
        let a = v.get(a).unwrap();
        assert!(!a.in_trash() && a.folder().is_none());
        assert!(v.get(b).is_none());
    }

    #[test]
    fn deleting_forever_can_be_undone_until_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let a = v.add("a".into(), "secreto".into()).unwrap();
        let b = v.add("b".into(), String::new()).unwrap();
        let keep = v.add("fuera".into(), String::new()).unwrap();
        let att = v.add_attachment(a, "foto.png".into(), b"datos").unwrap();
        let file = v.attachment_path(att);
        v.trash(a).unwrap();
        v.trash(b).unwrap();
        v.save().unwrap();

        // Borrar del todo y deshacer: vuelve con su adjunto.
        let deleted = v.delete_undoable(a).unwrap();
        assert_eq!(deleted.ids(), [a]);
        v.save().unwrap();
        assert!(file.exists());
        v.undelete(deleted);
        v.save().unwrap();
        assert!(v.get(a).unwrap().in_trash());
        assert_eq!(&*v.read_attachment(a, att).unwrap(), b"datos");

        // Vaciar la papelera y confirmarlo: el archivo del adjunto se borra.
        let deleted = v.empty_trash_undoable();
        assert_eq!(deleted.len(), 2);
        assert!(v.get(keep).is_some() && v.get(a).is_none());
        v.save().unwrap();
        assert!(file.exists());
        v.discard(deleted);
        assert!(!file.exists());
        drop(v);
        let v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(v.notes().len(), 1);
    }

    #[test]
    fn deleting_folder_deletes_subfolders_and_trashes_their_notes() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Vault::create_with_params(tmp_vault(&dir), b"pw", fast()).unwrap();
        let viajes = v.add_folder("Viajes".into(), None).unwrap();
        let japon = v.add_folder("Japón".into(), Some(viajes)).unwrap();
        let tokio = v.add_folder("Tokio".into(), Some(japon)).unwrap();
        let otra = v.add_folder("Otra".into(), None).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        let b = v.add("b".into(), String::new()).unwrap();
        let c = v.add("c".into(), String::new()).unwrap();
        v.move_note(a, Some(viajes)).unwrap();
        v.move_note(b, Some(tokio)).unwrap();
        v.move_note(c, Some(otra)).unwrap();

        v.delete_folder(japon).unwrap();
        assert!(v.folder(japon).is_none() && v.folder(tokio).is_none());
        assert!(v.folder(viajes).is_some());
        let b = v.get(b).unwrap();
        assert!(b.in_trash() && b.folder().is_none());
        assert!(!v.get(a).unwrap().in_trash());

        v.delete_folder(viajes).unwrap();
        assert_eq!(v.folders().len(), 1);
        assert!(v.get(a).unwrap().in_trash());
        assert_eq!(v.get(c).unwrap().folder(), Some(otra));
    }

    #[test]
    fn broken_folder_tree_is_repaired_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let a = v.add_folder("a".into(), None).unwrap();
        let b = v.add_folder("b".into(), Some(a)).unwrap();
        let c = v.add_folder("c".into(), Some(b)).unwrap();
        let solo = v.add_folder("sola".into(), None).unwrap();
        let huerfana = v.add_folder("huérfana".into(), None).unwrap();
        let bien = v.add_folder("bien".into(), Some(c)).unwrap();
        // Estados imposibles con la API pública, simulando un fallo: un ciclo
        // a → c → b → a, una carpeta dentro de sí misma y otra con la madre borrada.
        v.folders.iter_mut().find(|f| f.id == a).unwrap().parent = Some(c);
        v.folders.iter_mut().find(|f| f.id == solo).unwrap().parent = Some(solo);
        v.folders
            .iter_mut()
            .find(|f| f.id == huerfana)
            .unwrap()
            .parent = Some(FolderId([3; 16]));
        v.save().unwrap();
        drop(v);

        let v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(v.folders().len(), 6);
        assert_eq!(v.folder(solo).unwrap().parent(), None);
        assert_eq!(v.folder(huerfana).unwrap().parent(), None);
        assert_eq!(v.folder(bien).unwrap().parent(), Some(c));
        // El ciclo se corta por una sola carpeta, que pasa al primer nivel.
        let roots = [a, b, c]
            .iter()
            .filter(|&&f| v.folder(f).unwrap().parent().is_none())
            .count();
        assert_eq!(roots, 1);
        // Y desde cualquier carpeta se llega al primer nivel.
        for f in v.folders() {
            let mut steps = 0;
            let mut next = f.parent();
            while let Some(p) = next {
                steps += 1;
                assert!(steps <= v.folders().len());
                next = v.folder(p).unwrap().parent();
            }
        }
    }

    #[test]
    fn trash_restore_and_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let f = v.add_folder("Viajes".into(), None).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        let b = v.add("b".into(), String::new()).unwrap();
        v.move_note(a, Some(f)).unwrap();
        v.trash(a).unwrap();
        v.trash(b).unwrap();
        v.save().unwrap();
        drop(v);

        let mut v = Vault::open(&path, b"pw").unwrap();
        assert!(v.get(a).unwrap().in_trash());
        v.restore(a).unwrap();
        // Vuelve a su carpeta.
        let restored = v.get(a).unwrap();
        assert!(!restored.in_trash());
        assert_eq!(restored.folder(), Some(f));

        assert_eq!(v.empty_trash(), 1);
        assert!(v.get(b).is_none());
        assert!(v.get(a).is_some());
    }

    #[test]
    fn purge_removes_only_old_trash() {
        let dir = tempfile::tempdir().unwrap();
        let mut v = Vault::create_with_params(tmp_vault(&dir), b"pw", fast()).unwrap();
        let old = v.add("vieja".into(), String::new()).unwrap();
        let recent = v.add("reciente".into(), String::new()).unwrap();
        let kept = v.add("fuera".into(), String::new()).unwrap();
        const DAY: u64 = 24 * 60 * 60;
        v.trash(recent).unwrap();
        v.note_mut(old).unwrap().deleted = Some(note::now() - 31 * DAY);

        assert_eq!(v.purge_trash(30 * DAY), 1);
        assert!(v.get(old).is_none());
        assert!(v.get(recent).is_some());
        assert!(v.get(kept).is_some());
    }

    #[test]
    fn note_in_missing_folder_is_loose_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        let a = v.add("a".into(), String::new()).unwrap();
        // Estado imposible con la API pública, simulando un fallo.
        v.note_mut(a).unwrap().folder = Some(FolderId([1; 16]));
        v.save().unwrap();
        drop(v);
        let v = Vault::open(&path, b"pw").unwrap();
        assert_eq!(v.get(a).unwrap().folder(), None);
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
        let lock_mode = fs::metadata(Vault::lock_path(&path))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(lock_mode & 0o777, 0o600);
    }

    #[test]
    fn cannot_open_same_vault_twice_concurrently() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();

        // Mientras está abierto, otro intento falla al instante (incluso con otra clave).
        assert!(matches!(Vault::open(&path, b"pw"), Err(Error::AlreadyOpen)));
        assert!(matches!(
            Vault::open(&path, b"equivocada"),
            Err(Error::AlreadyOpen)
        ));

        // Tras guardar (`rename` atómico del `.vault`), el bloqueo sobre `.lock` sigue firme.
        v.add("nota".into(), "texto".into()).unwrap();
        v.save().unwrap();
        assert!(matches!(Vault::open(&path, b"pw"), Err(Error::AlreadyOpen)));

        // Al cerrarlo (soltarlo), se puede volver a abrir.
        drop(v);
        // Un fallo de contraseña suelta el bloqueo en el acto.
        assert!(matches!(
            Vault::open(&path, b"equivocada"),
            Err(Error::WrongPasswordOrCorrupted)
        ));
        let reopened = Vault::open(&path, b"pw").unwrap();
        assert_eq!(reopened.notes().len(), 1);
        assert!(matches!(Vault::open(&path, b"pw"), Err(Error::AlreadyOpen)));

        // Abrir un archivo inexistente no deja ningún `.lock` suelto.
        let missing = dir.path().join("no-existe.vault");
        assert!(matches!(Vault::open(&missing, b"pw"), Err(Error::Io(_))));
        assert!(!Vault::lock_path(&missing).exists());
    }

    #[test]
    fn move_to_transfers_lock_and_cleans_old_lock() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("uno.vault");
        let new = dir.path().join("dos.vault");
        let mut v = Vault::create_with_params(&old, b"pw", fast()).unwrap();
        assert!(Vault::lock_path(&old).exists());

        v.move_to(&new).unwrap();
        assert!(!Vault::lock_path(&old).exists());
        assert!(Vault::lock_path(&new).exists());
        assert!(matches!(Vault::open(&new, b"pw"), Err(Error::AlreadyOpen)));

        // Si el destino ya existe, falla sin tocar nada ni dejar bloqueo suelto.
        let existing = dir.path().join("tres.vault");
        drop(Vault::create_with_params(&existing, b"otra", fast()).unwrap());
        assert!(matches!(v.move_to(&existing), Err(Error::Io(_))));
        assert_eq!(v.path(), new.as_path());
        assert!(matches!(Vault::open(&new, b"pw"), Err(Error::AlreadyOpen)));

        drop(v);
        assert!(Vault::open(&new, b"pw").is_ok());
    }

    #[test]
    fn recover_restores_from_backup_when_header_or_payload_is_corrupted() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        v.add("en-copia".into(), "guardada".into()).unwrap();
        v.save().unwrap();
        v.add("ultima".into(), "reciente".into()).unwrap();
        v.save().unwrap();
        drop(v);
        assert!(Vault::has_valid_backup(&path));

        // 1. Archivo principal truncado / cabecera dañada.
        fs::write(&path, b"basura").unwrap();
        assert!(Vault::check_file(&path).is_err());
        let recovered = match Vault::recover_from_backup(&path, b"pw").unwrap() {
            Recovery::RestoredFromBackup(v) => v,
            Recovery::MainWasValid(_) => panic!("debería haberse restaurado desde .bak"),
        };
        assert_eq!(recovered.path(), path.as_path());
        assert_eq!(recovered.notes().len(), 1);
        assert_eq!(recovered.notes()[0].title(), "en-copia");
        assert!(Vault::backup_path(&path).exists());
        drop(recovered);
        // El archivo principal ya vuelve a abrirse con normalidad.
        assert_eq!(Vault::open(&path, b"pw").unwrap().notes().len(), 1);

        // 2. Cabecera válida, pero un bit cambiado en el contenido cifrado.
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        fs::write(&path, &bytes).unwrap();
        assert!(Vault::check_file(&path).is_ok());
        assert!(matches!(
            Vault::open(&path, b"pw"),
            Err(Error::WrongPasswordOrCorrupted)
        ));
        let recovered = match Vault::recover_from_backup(&path, b"pw").unwrap() {
            Recovery::RestoredFromBackup(v) => v,
            Recovery::MainWasValid(_) => panic!("debería haberse restaurado desde .bak"),
        };
        assert_eq!(recovered.notes()[0].title(), "en-copia");
    }

    #[test]
    fn recover_keeps_healthy_main_and_rejects_wrong_password_or_newer_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = tmp_vault(&dir);
        let mut v = Vault::create_with_params(&path, b"pw", fast()).unwrap();
        v.add("primera".into(), String::new()).unwrap();
        v.save().unwrap();
        v.add("segunda".into(), String::new()).unwrap();
        v.save().unwrap();
        drop(v);

        // Si el baúl principal está sano, nunca se sobrescribe con la copia más antigua.
        let main = match Vault::recover_from_backup(&path, b"pw").unwrap() {
            Recovery::MainWasValid(v) => v,
            Recovery::RestoredFromBackup(_) => panic!("el principal estaba sano"),
        };
        assert_eq!(main.notes().len(), 2);
        // Mientras está abierto, otro intento falla por bloqueo.
        assert!(matches!(
            Vault::recover_from_backup(&path, b"pw"),
            Err(Error::AlreadyOpen)
        ));
        drop(main);

        // Con contraseña equivocada, no toca ni el principal dañado ni `.bak`.
        fs::write(&path, b"roto").unwrap();
        let bak_before = fs::read(Vault::backup_path(&path)).unwrap();
        assert!(matches!(
            Vault::recover_from_backup(&path, b"otra"),
            Err(Error::WrongPasswordOrCorrupted)
        ));
        assert_eq!(fs::read(&path).unwrap(), b"roto");
        assert_eq!(fs::read(Vault::backup_path(&path)).unwrap(), bak_before);

        // Si el principal es de una versión futura, nunca se pisa con `.bak`.
        let mut future = bak_before.clone();
        future[8..10].copy_from_slice(&(format::VERSION + 1).to_le_bytes());
        fs::write(&path, &future).unwrap();
        assert!(matches!(
            Vault::recover_from_backup(&path, b"pw"),
            Err(Error::UnsupportedVersion(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), future);

        // Con `.bak` dañado o ausente, `has_valid_backup` es falso.
        fs::write(Vault::backup_path(&path), b"roto").unwrap();
        assert!(!Vault::has_valid_backup(&path));
        fs::remove_file(Vault::backup_path(&path)).unwrap();
        assert!(!Vault::has_valid_backup(&path));
    }
}

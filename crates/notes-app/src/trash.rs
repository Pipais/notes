//! Mandar archivos a la Papelera del sistema, para eliminar un baúl.
//!
//! El baúl no se borra del todo: va a la Papelera del sistema (con su copia `.bak` y su
//! carpeta `.adjuntos`), de donde se puede recuperar hasta que se vacíe. Sigue cifrado,
//! así que allí nadie lo lee sin la contraseña.

use std::path::Path;

/// Manda `path` a la Papelera. Si el archivo no existe, no hace nada.
pub fn move_to_trash(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    platform::move_to_trash(path)
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::path::Path;
    use std::ptr;

    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    pub fn move_to_trash(path: &Path) -> Result<(), String> {
        let path_str = path.to_string_lossy();
        // SAFETY: hilo principal; se crean y usan objetos de Foundation con su ciclo de
        // vida normal (el NSString se libera al final, el resto son +0).
        unsafe {
            let alloc: *mut AnyObject = msg_send![class!(NSString), alloc];
            let ns_path: *mut AnyObject = msg_send![
                alloc,
                initWithBytes: path_str.as_ptr().cast::<c_void>(),
                length: path_str.len(),
                encoding: 4usize // NSUTF8StringEncoding
            ];
            let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: ns_path];
            let manager: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
            let mut error: *mut AnyObject = ptr::null_mut();
            let ok: Bool = msg_send![
                manager,
                trashItemAtURL: url,
                resultingItemURL: ptr::null_mut::<*mut AnyObject>(),
                error: &mut error
            ];
            let _: () = msg_send![ns_path, release];
            if ok.as_bool() {
                Ok(())
            } else {
                Err(crate::i18n::tr(
                    "macOS no pudo moverlo a la Papelera",
                    "macOS could not move it to the Trash",
                )
                .into())
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use std::path::Path;

    pub fn move_to_trash(path: &Path) -> Result<(), String> {
        super::freedesktop::move_to_trash(path)
    }
}

#[cfg(not(unix))]
mod platform {
    use std::path::Path;

    pub fn move_to_trash(_path: &Path) -> Result<(), String> {
        Err(crate::i18n::tr(
            "Eliminar un baúl desde la app todavía no está disponible en este sistema",
            "Deleting a vault from the app is not available on this system yet",
        )
        .into())
    }
}

/// Papelera según la especificación de FreeDesktop.org (v1.0).
///
/// Usa `$XDG_DATA_HOME/Trash` (o `$HOME/.local/share/Trash`), crea `files/` e `info/` con
/// permisos `0700`, reserva primero `<nombre>.trashinfo` de forma atómica (`O_CREAT |
/// O_EXCL`) y luego mueve el archivo o carpeta a `files/<nombre>` (con copia y borrado si
/// cruza sistemas de archivos).
#[cfg(all(unix, any(not(target_os = "macos"), test)))]
mod freedesktop {
    use std::ffi::{OsStr, OsString};
    use std::fmt::Write as _;
    use std::fs::{self, DirBuilder, OpenOptions};
    use std::io::{self, Write as _};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};

    use crate::i18n::tr;
    use crate::trf;

    const MAX_COLLISIONS: usize = 10_000;

    #[cfg(not(target_os = "macos"))]
    pub fn move_to_trash(path: &Path) -> Result<(), String> {
        use std::time::{SystemTime, UNIX_EPOCH};

        let trash_dir = trash_dir_from(
            std::env::var_os("XDG_DATA_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let deletion_date = format_deletion_date(now);
        move_to_trash_in(path, &trash_dir, &deletion_date)
    }

    pub(super) fn trash_dir_from(
        xdg_data_home: Option<&OsStr>,
        home: Option<&OsStr>,
    ) -> Result<PathBuf, String> {
        if let Some(data_home) = xdg_data_home
            .filter(|v| !v.is_empty())
            .map(Path::new)
            .filter(|p| p.is_absolute())
        {
            return Ok(data_home.join("Trash"));
        }
        let home = home.filter(|v| !v.is_empty()).ok_or_else(|| {
            tr(
                "No se pudo localizar la Papelera: HOME no está definida",
                "Could not find the Trash: HOME is not set",
            )
            .to_string()
        })?;
        Ok(PathBuf::from(home).join(".local/share/Trash"))
    }

    pub(super) fn format_deletion_date(secs: u64) -> String {
        let (y, m, d, hh, mm, ss) = crate::dates::local_datetime(secs);
        format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}")
    }

    /// Codificación porcentual (RFC 2396) para `Path=` en `.trashinfo`, manteniendo `/`.
    pub(super) fn encode_trash_path(path: &Path) -> String {
        let bytes = path.as_os_str().as_bytes();
        let mut out = String::with_capacity(bytes.len());
        for &b in bytes {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/') {
                out.push(b as char);
            } else {
                let _ = write!(&mut out, "%{b:02X}");
            }
        }
        out
    }

    pub(super) fn move_to_trash_in(
        path: &Path,
        trash_dir: &Path,
        deletion_date: &str,
    ) -> Result<(), String> {
        if fs::symlink_metadata(path).is_err() && !path.exists() {
            return Ok(());
        }
        let abs_path = absolute_path(path)?;
        let base_name = abs_path.file_name().ok_or_else(|| {
            tr(
                "La ruta no tiene un nombre de archivo válido",
                "The path does not have a valid file name",
            )
            .to_string()
        })?;
        let (files_dir, info_dir) = ensure_trash_dirs(trash_dir)?;
        let info_content = format!(
            "[Trash Info]\nPath={}\nDeletionDate={deletion_date}\n",
            encode_trash_path(&abs_path)
        );

        for attempt in 0..MAX_COLLISIONS {
            let candidate = candidate_name(base_name, attempt);
            let dest_path = files_dir.join(&candidate);
            let info_path = trashinfo_path(&info_dir, &candidate);

            // Nunca sobrescribir un archivo huérfano que ya estuviera en `files/`.
            if fs::symlink_metadata(&dest_path).is_ok() {
                continue;
            }

            let mut info_file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&info_path)
            {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(trf!(
                        "No se pudo crear el archivo de información en la Papelera: {e}",
                        "Could not create the info file in the Trash: {e}"
                    ));
                }
            };

            if let Err(e) = info_file
                .write_all(info_content.as_bytes())
                .and_then(|()| info_file.sync_all())
            {
                drop(info_file);
                let _ = fs::remove_file(&info_path);
                return Err(trf!(
                    "No se pudo escribir en la Papelera: {e}",
                    "Could not write to the Trash: {e}"
                ));
            }
            drop(info_file);

            let moved = match fs::rename(&abs_path, &dest_path) {
                Ok(()) => Ok(()),
                Err(e) if is_cross_device(&e) => move_cross_device(&abs_path, &dest_path),
                Err(e) => Err(e),
            };
            match moved {
                Ok(()) => return Ok(()),
                Err(e) => {
                    let _ = fs::remove_file(&info_path);
                    return Err(trf!(
                        "No se pudo mover a la Papelera: {e}",
                        "Could not move it to the Trash: {e}"
                    ));
                }
            }
        }

        Err(tr(
            "No se encontró un nombre libre en la Papelera",
            "Could not find a free name in the Trash",
        )
        .into())
    }

    fn ensure_trash_dirs(trash_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
        if let Some(parent) = trash_dir.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                trf!(
                    "No se pudo preparar la carpeta de la Papelera: {e}",
                    "Could not prepare the Trash folder: {e}"
                )
            })?;
        }
        let files_dir = trash_dir.join("files");
        let info_dir = trash_dir.join("info");
        for dir in [trash_dir, &files_dir, &info_dir] {
            create_private_dir(dir)?;
        }
        Ok((files_dir, info_dir))
    }

    fn create_private_dir(dir: &Path) -> Result<(), String> {
        match DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| {
                trf!(
                    "No se pudieron fijar los permisos de la Papelera: {e}",
                    "Could not set the Trash permissions: {e}"
                )
            }),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if dir.is_dir() {
                    Ok(())
                } else {
                    let dir = dir.display();
                    Err(trf!(
                        "La ruta de la Papelera existe pero no es una carpeta: {dir}",
                        "The Trash path exists but is not a folder: {dir}"
                    ))
                }
            }
            Err(e) => Err(trf!(
                "No se pudo crear la carpeta de la Papelera: {e}",
                "Could not create the Trash folder: {e}"
            )),
        }
    }

    fn absolute_path(path: &Path) -> Result<PathBuf, String> {
        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map_err(|e| {
                    trf!(
                        "No se pudo resolver la ruta actual: {e}",
                        "Could not resolve the current path: {e}"
                    )
                })?
                .join(path)
        };
        let Some(name) = abs.file_name() else {
            return Ok(abs);
        };
        if let Some(parent) = abs.parent()
            && let Ok(canon_parent) = fs::canonicalize(parent)
        {
            return Ok(canon_parent.join(name));
        }
        Ok(abs)
    }

    fn candidate_name(base: &OsStr, attempt: usize) -> OsString {
        if attempt == 0 {
            return base.to_os_string();
        }
        let mut name = base.to_os_string();
        name.push(format!(".{}", attempt + 1));
        name
    }

    fn trashinfo_path(info_dir: &Path, candidate: &OsStr) -> PathBuf {
        let mut name = candidate.to_os_string();
        name.push(".trashinfo");
        info_dir.join(name)
    }

    fn is_cross_device(err: &io::Error) -> bool {
        err.raw_os_error() == Some(libc::EXDEV)
    }

    /// Alternativa cuando `rename` cruza sistemas de archivos: copia preservando permisos
    /// y solo borra el origen si la copia termina bien.
    pub(super) fn move_cross_device(src: &Path, dst: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(src)?;
        if let Err(e) = copy_entry(src, dst) {
            let _ = remove_any(dst);
            return Err(e);
        }
        if meta.file_type().is_dir() {
            fs::remove_dir_all(src)
        } else {
            fs::remove_file(src)
        }
    }

    fn copy_entry(src: &Path, dst: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(src)?;
        let ft = meta.file_type();
        if ft.is_symlink() {
            let target = fs::read_link(src)?;
            std::os::unix::fs::symlink(target, dst)?;
            return Ok(());
        }
        if ft.is_file() {
            let mode = meta.permissions().mode() & 0o777;
            let mut reader = fs::File::open(src)?;
            let mut writer = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(mode)
                .open(dst)?;
            io::copy(&mut reader, &mut writer)?;
            writer.sync_all()?;
            fs::set_permissions(dst, fs::Permissions::from_mode(mode))?;
            return Ok(());
        }
        if ft.is_dir() {
            let orig_mode = meta.permissions().mode() & 0o777;
            // Garantizar escritura al propietario mientras copiamos los hijos.
            DirBuilder::new().mode(orig_mode | 0o700).create(dst)?;
            for entry in fs::read_dir(src)? {
                let entry = entry?;
                copy_entry(&entry.path(), &dst.join(entry.file_name()))?;
            }
            fs::set_permissions(dst, fs::Permissions::from_mode(orig_mode))?;
            return Ok(());
        }
        Err(io::Error::other(tr(
            "tipo de archivo no soportado al mover entre sistemas de archivos",
            "unsupported file type when moving between file systems",
        )))
    }

    fn remove_any(path: &Path) -> io::Result<()> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_dir() => fs::remove_dir_all(path),
            Ok(_) => fs::remove_file(path),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(all(unix, test))]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::freedesktop::*;

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("notes-trash-{label}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolves_xdg_data_home_or_home_fallback() {
        assert_eq!(
            trash_dir_from(
                Some(OsStr::new("/tmp/xdg-data")),
                Some(OsStr::new("/home/u"))
            )
            .unwrap(),
            PathBuf::from("/tmp/xdg-data/Trash")
        );
        // XDG_DATA_HOME vacío o relativo cae a $HOME/.local/share/Trash.
        assert_eq!(
            trash_dir_from(Some(OsStr::new("")), Some(OsStr::new("/home/u"))).unwrap(),
            PathBuf::from("/home/u/.local/share/Trash")
        );
        assert_eq!(
            trash_dir_from(Some(OsStr::new("relativo")), Some(OsStr::new("/home/u"))).unwrap(),
            PathBuf::from("/home/u/.local/share/Trash")
        );
        assert_eq!(
            trash_dir_from(None, Some(OsStr::new("/home/u"))).unwrap(),
            PathBuf::from("/home/u/.local/share/Trash")
        );
        assert!(trash_dir_from(None, None).is_err());
    }

    #[test]
    fn percent_encodes_special_chars_and_preserves_slashes() {
        let encoded = encode_trash_path(std::path::Path::new(
            "/home/usuario/Mi baúl (año 2026) #1 & 100%.vault",
        ));
        assert_eq!(
            encoded,
            "/home/usuario/Mi%20ba%C3%BAl%20%28a%C3%B1o%202026%29%20%231%20%26%20100%25.vault"
        );
    }

    #[test]
    fn moves_file_with_valid_trashinfo_and_0700_dirs() {
        let root = temp_dir("file");
        let trash = root.join("xdg/Trash");
        let src = root.join("Personal.vault");
        fs::write(&src, b"datos-cifrados").unwrap();

        move_to_trash_in(&src, &trash, "2026-12-10T15:30:00").unwrap();

        assert!(!src.exists());
        let trashed = trash.join("files/Personal.vault");
        assert_eq!(fs::read(&trashed).unwrap(), b"datos-cifrados");

        let info_path = trash.join("info/Personal.vault.trashinfo");
        let info = fs::read_to_string(&info_path).unwrap();
        let expected_path =
            encode_trash_path(&fs::canonicalize(&root).unwrap().join("Personal.vault"));
        assert_eq!(
            info,
            format!("[Trash Info]\nPath={expected_path}\nDeletionDate=2026-12-10T15:30:00\n")
        );

        for dir in [&trash, &trash.join("files"), &trash.join("info")] {
            assert_eq!(
                fs::metadata(dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        assert_eq!(
            fs::metadata(&info_path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn moves_attachments_directory_and_handles_collisions() {
        let root = temp_dir("dir-collision");
        let trash = root.join("Trash");

        // Carpeta `<baúl>.adjuntos` con un adjunto cifrado dentro.
        let adj1 = root.join("Mi baúl.vault.adjuntos");
        fs::create_dir_all(&adj1).unwrap();
        fs::write(adj1.join("abc123"), b"adjunto-1").unwrap();
        move_to_trash_in(&adj1, &trash, "2026-12-10T16:00:00").unwrap();
        assert!(!adj1.exists());
        assert_eq!(
            fs::read(trash.join("files/Mi baúl.vault.adjuntos/abc123")).unwrap(),
            b"adjunto-1"
        );

        // Segunda carpeta con el mismo nombre: no debe sobrescribir la primera.
        let adj2 = root.join("Mi baúl.vault.adjuntos");
        fs::create_dir_all(&adj2).unwrap();
        fs::write(adj2.join("def456"), b"adjunto-2").unwrap();
        move_to_trash_in(&adj2, &trash, "2026-12-10T16:05:00").unwrap();
        assert!(!adj2.exists());
        assert_eq!(
            fs::read(trash.join("files/Mi baúl.vault.adjuntos/abc123")).unwrap(),
            b"adjunto-1"
        );
        assert_eq!(
            fs::read(trash.join("files/Mi baúl.vault.adjuntos.2/def456")).unwrap(),
            b"adjunto-2"
        );
        let info2 =
            fs::read_to_string(trash.join("info/Mi baúl.vault.adjuntos.2.trashinfo")).unwrap();
        assert!(info2.contains("Mi%20ba%C3%BAl.vault.adjuntos\n"));
        assert!(info2.contains("DeletionDate=2026-12-10T16:05:00\n"));

        // Archivo huérfano en `files/` sin `.trashinfo`: también se respeta y se salta.
        fs::write(trash.join("files/notas.vault"), b"huerfano").unwrap();
        let src = root.join("notas.vault");
        fs::write(&src, b"nuevo").unwrap();
        move_to_trash_in(&src, &trash, "2026-12-10T16:10:00").unwrap();
        assert_eq!(
            fs::read(trash.join("files/notas.vault")).unwrap(),
            b"huerfano"
        );
        assert_eq!(
            fs::read(trash.join("files/notas.vault.2")).unwrap(),
            b"nuevo"
        );
        assert!(trash.join("info/notas.vault.2.trashinfo").exists());

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ignores_missing_paths() {
        let root = temp_dir("missing");
        let trash = root.join("Trash");
        let missing = root.join("no-existe.vault");

        move_to_trash_in(&missing, &trash, "2026-12-10T17:00:00").unwrap();
        assert!(!trash.exists());
        super::move_to_trash(&missing).unwrap();

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cross_device_fallback_copies_files_and_dirs_preserving_permissions() {
        let root = temp_dir("xdev");

        let file_src = root.join("baul.vault");
        fs::write(&file_src, b"secreto").unwrap();
        fs::set_permissions(&file_src, fs::Permissions::from_mode(0o600)).unwrap();
        let file_dst = root.join("baul-movido.vault");
        move_cross_device(&file_src, &file_dst).unwrap();
        assert!(!file_src.exists());
        assert_eq!(fs::read(&file_dst).unwrap(), b"secreto");
        assert_eq!(
            fs::metadata(&file_dst).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let dir_src = root.join("baul.vault.adjuntos");
        fs::create_dir_all(&dir_src).unwrap();
        fs::set_permissions(&dir_src, fs::Permissions::from_mode(0o700)).unwrap();
        let item = dir_src.join("a1");
        fs::write(&item, b"bytes").unwrap();
        fs::set_permissions(&item, fs::Permissions::from_mode(0o600)).unwrap();
        let dir_dst = root.join("baul-movido.vault.adjuntos");
        move_cross_device(&dir_src, &dir_dst).unwrap();
        assert!(!dir_src.exists());
        assert_eq!(fs::read(dir_dst.join("a1")).unwrap(), b"bytes");
        assert_eq!(
            fs::metadata(&dir_dst).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(dir_dst.join("a1"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn formats_deletion_date_iso8601_local() {
        let s = format_deletion_date(1_796_472_000);
        // Formato YYYY-MM-DDTHH:MM:SS (19 caracteres, sin sufijo Z).
        assert_eq!(s.len(), 19);
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[7..8], "-");
        assert_eq!(&s[10..11], "T");
        assert_eq!(&s[13..14], ":");
        assert_eq!(&s[16..17], ":");
    }
}

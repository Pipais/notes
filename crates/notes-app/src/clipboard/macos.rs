//! Portapapeles protegido en macOS (`NSPasteboard` local y confidencial).

use std::ffi::c_void;

use gpui_kit::ImageFormat;
use notes_core::{MAX_ATTACHMENT_BYTES, Zeroizing};
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

/// Formatos de imagen admitidos por el visor, en orden de preferencia (PNG antes que TIFF).
const IMAGE_TYPES: [(&str, ImageFormat); 6] = [
    ("public.png", ImageFormat::Png),
    ("public.jpeg", ImageFormat::Jpeg),
    ("org.webmproject.webp", ImageFormat::Webp),
    ("com.compuserve.gif", ImageFormat::Gif),
    ("com.microsoft.bmp", ImageFormat::Bmp),
    ("public.tiff", ImageFormat::Tiff),
];

/// El `changeCount` del portapapeles justo después de escribir en él. Si cambia, es que
/// otro (o el usuario) ha copiado algo después.
pub type Mark = isize;

/// `NSPasteboardContentsCurrentHostOnly`.
const CURRENT_HOST_ONLY: usize = 1;
/// `NSUTF8StringEncoding`.
const UTF8: usize = 4;

/// Un `NSString` nuevo (+1); hay que liberarlo con `release`.
///
/// SAFETY: llamar en el hilo principal.
unsafe fn ns_string(s: &str) -> *mut AnyObject {
    unsafe {
        let alloc: *mut AnyObject = msg_send![class!(NSString), alloc];
        msg_send![
            alloc,
            initWithBytes: s.as_ptr().cast::<c_void>(),
            length: s.len(),
            encoding: UTF8
        ]
    }
}

/// SAFETY: `obj` debe ser un objeto propio (+1) o nulo.
unsafe fn release(obj: *mut AnyObject) {
    if !obj.is_null() {
        unsafe {
            let _: () = msg_send![obj, release];
        }
    }
}

fn pasteboard() -> *mut AnyObject {
    // SAFETY: devuelve el portapapeles general compartido (+0), que siempre existe.
    unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
}

pub fn write(text: &str) -> Option<Mark> {
    let pb = pasteboard();
    if pb.is_null() {
        return None;
    }
    // SAFETY: estamos en el hilo principal (la llamada viene de una acción de la
    // interfaz); cada `NSString` creado aquí se libera al final.
    unsafe {
        let _: isize = msg_send![pb, prepareForNewContentsWithOptions: CURRENT_HOST_ONLY];
        let value = ns_string(text);
        let empty = ns_string("");
        let mut ok = !value.is_null() && !empty.is_null();
        for (data, ty) in [
            (value, "public.utf8-plain-text"),
            (empty, "org.nspasteboard.ConcealedType"),
            (empty, "org.nspasteboard.TransientType"),
        ] {
            if !ok {
                break;
            }
            let ty = ns_string(ty);
            let done: bool = msg_send![pb, setString: data, forType: ty];
            release(ty);
            ok = done;
        }
        release(value);
        release(empty);
        if !ok {
            let _: isize = msg_send![pb, clearContents];
            return None;
        }
        Some(msg_send![pb, changeCount])
    }
}

pub fn clear_if_unchanged(mark: Mark) {
    let pb = pasteboard();
    if pb.is_null() {
        return;
    }
    // SAFETY: mensajes simples al portapapeles general, en el hilo principal.
    unsafe {
        let now: isize = msg_send![pb, changeCount];
        if now == mark {
            let _: isize = msg_send![pb, clearContents];
        }
    }
}

use super::ReadImage;

pub fn read_image() -> ReadImage {
    let pb = pasteboard();
    if pb.is_null() {
        return ReadImage::None;
    }
    // SAFETY: `pb` es el portapapeles general y la lectura se hace en el hilo principal.
    unsafe { read_image_from(pb, MAX_ATTACHMENT_BYTES) }
}

/// SAFETY: `pb` debe ser un `NSPasteboard` válido y no nulo.
unsafe fn read_image_from(pb: *mut AnyObject, max_bytes: usize) -> ReadImage {
    autoreleasepool(|_| unsafe {
        let types: *mut AnyObject = msg_send![pb, types];
        if types.is_null() {
            return ReadImage::None;
        }
        for (uti, format) in IMAGE_TYPES {
            let ty = ns_string(uti);
            if ty.is_null() {
                continue;
            }
            let present: bool = msg_send![types, containsObject: ty];
            if !present {
                release(ty);
                continue;
            }
            let data: *mut AnyObject = msg_send![pb, dataForType: ty];
            release(ty);
            if data.is_null() {
                continue;
            }
            let len: usize = msg_send![data, length];
            if len == 0 {
                continue;
            }
            if len > max_bytes {
                return ReadImage::TooLarge(len);
            }
            // Reserva exacta para evitar realocaciones que dejen copias sin borrar.
            let mut buf = Zeroizing::new(vec![0u8; len]);
            let _: () = msg_send![data, getBytes: buf.as_mut_ptr().cast::<c_void>(), length: len];
            return ReadImage::Found { format, bytes: buf };
        }
        ReadImage::None
    })
}

#[cfg(test)]
mod mac_tests {
    use super::*;

    #[test]
    fn reads_image_from_private_pasteboard_and_enforces_limit() {
        autoreleasepool(|_| unsafe {
            let name = ns_string(&format!(
                "io.github.pipais.notes.clipboard-test.{}",
                std::process::id()
            ));
            let pb: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithName: name];
            assert!(!pb.is_null());

            let _: isize = msg_send![pb, clearContents];
            assert!(matches!(read_image_from(pb, 64), ReadImage::None));

            let payload: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
            let ns_data: *mut AnyObject = msg_send![
                class!(NSData),
                dataWithBytes: payload.as_ptr().cast::<c_void>(),
                length: payload.len()
            ];
            let png_ty = ns_string("public.png");
            let text_ty = ns_string("public.utf8-plain-text");
            let empty = ns_string("");
            let ok_img: bool = msg_send![pb, setData: ns_data, forType: png_ty];
            let ok_txt: bool = msg_send![pb, setString: empty, forType: text_ty];
            assert!(ok_img && ok_txt);

            // Aunque haya texto vacío, devuelve la imagen PNG intacta.
            match read_image_from(pb, 64) {
                ReadImage::Found { format, bytes } => {
                    assert_eq!(format, ImageFormat::Png);
                    assert_eq!(&*bytes, payload);
                }
                _ => panic!("se esperaba PNG presente"),
            }

            // Si supera `max_bytes`, devuelve `TooLarge(len)` sin copiarla.
            assert!(matches!(
                read_image_from(pb, 4),
                ReadImage::TooLarge(n) if n == payload.len()
            ));

            release(png_ty);
            release(text_ty);
            release(empty);
            let _: () = msg_send![pb, releaseGlobally];
            release(name);
        });
    }
}

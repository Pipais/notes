//! Atajo de teclado en todo el sistema para la nota rápida (⌃⌥N de fábrica).
//!
//! - macOS: `RegisterEventHotKey` de Carbon. No pide permisos (ni Accesibilidad ni
//!   Monitorización de entrada) porque no escucha el teclado: el sistema avisa a la app
//!   solo cuando se pulsa esa combinación exacta, y ningún otro programa la recibe. Otro
//!   programa sí puede pulsarla con teclas sintéticas: como mucho abre la ventana de la
//!   nota rápida (o la pantalla de bloqueo), y con el baúl abierto lo que teclee después se
//!   ignora igualmente (ver synthetic_input.rs).
//! - Linux y Windows: todavía no. En Wayland, una app no puede registrar atajos globales
//!   por su cuenta (haría falta el portal `GlobalShortcuts`).

use crate::shortcuts::Shortcut;

/// El atajo registrado. Al soltarlo se quita del sistema.
pub struct GlobalHotkey {
    #[cfg(target_os = "macos")]
    registered: Option<macos::Registration>,
}

impl GlobalHotkey {
    /// Prepara el atajo global: cada pulsación manda un aviso por `pressed`. Llamar una
    /// sola vez, en el hilo principal.
    pub fn new(pressed: async_channel::Sender<()>) -> Self {
        #[cfg(target_os = "macos")]
        macos::install(pressed);
        #[cfg(not(target_os = "macos"))]
        drop(pressed);
        Self {
            #[cfg(target_os = "macos")]
            registered: None,
        }
    }

    /// Si este sistema permite un atajo en todo el sistema.
    pub fn supported() -> bool {
        cfg!(target_os = "macos")
    }

    /// Registra `shortcut` (y quita el anterior), o ninguno con `None`. Devuelve un mensaje
    /// si no se pudo, por ejemplo porque otra app ya usa esa combinación.
    pub fn set(&mut self, shortcut: Option<&Shortcut>) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            self.registered = None;
            if let Some(shortcut) = shortcut {
                self.registered = Some(macos::register(shortcut)?);
            }
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = shortcut;
            Ok(())
        }
    }
}

/// Código de tecla virtual de macOS (`kVK_*`, la posición física en un teclado ANSI) de una
/// tecla con el nombre que le da GPUI. Solo letras, números, espacio y F1–F12: en esas, la
/// posición es la misma en un teclado español; en los signos no.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn key_code(key: &str) -> Option<u32> {
    let code = match key {
        "a" => 0x00,
        "s" => 0x01,
        "d" => 0x02,
        "f" => 0x03,
        "h" => 0x04,
        "g" => 0x05,
        "z" => 0x06,
        "x" => 0x07,
        "c" => 0x08,
        "v" => 0x09,
        "b" => 0x0B,
        "q" => 0x0C,
        "w" => 0x0D,
        "e" => 0x0E,
        "r" => 0x0F,
        "y" => 0x10,
        "t" => 0x11,
        "1" => 0x12,
        "2" => 0x13,
        "3" => 0x14,
        "4" => 0x15,
        "6" => 0x16,
        "5" => 0x17,
        "9" => 0x19,
        "7" => 0x1A,
        "8" => 0x1C,
        "0" => 0x1D,
        "o" => 0x1F,
        "u" => 0x20,
        "i" => 0x22,
        "p" => 0x23,
        "l" => 0x25,
        "j" => 0x26,
        "k" => 0x28,
        "n" => 0x2D,
        "m" => 0x2E,
        "space" => 0x31,
        "f1" => 0x7A,
        "f2" => 0x78,
        "f3" => 0x63,
        "f4" => 0x76,
        "f5" => 0x60,
        "f6" => 0x61,
        "f7" => 0x62,
        "f8" => 0x64,
        "f9" => 0x65,
        "f10" => 0x6D,
        "f11" => 0x67,
        "f12" => 0x6F,
        _ => return None,
    };
    Some(code)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    use crate::shortcuts::Shortcut;

    type OSStatus = i32;
    type EventTargetRef = *mut c_void;
    type EventHandlerRef = *mut c_void;
    type EventHandlerCallRef = *mut c_void;
    type EventRef = *mut c_void;
    type EventHotKeyRef = *mut c_void;
    type EventHandlerUPP = extern "C" fn(EventHandlerCallRef, EventRef, *mut c_void) -> OSStatus;

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventHotKeyID {
        signature: u32,
        id: u32,
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> EventTargetRef;
        fn InstallEventHandler(
            target: EventTargetRef,
            handler: EventHandlerUPP,
            num_types: u32,
            list: *const EventTypeSpec,
            user_data: *mut c_void,
            out_ref: *mut EventHandlerRef,
        ) -> OSStatus;
        fn RegisterEventHotKey(
            key_code: u32,
            modifiers: u32,
            id: EventHotKeyID,
            target: EventTargetRef,
            options: u32,
            out_ref: *mut EventHotKeyRef,
        ) -> OSStatus;
        fn UnregisterEventHotKey(hot_key: EventHotKeyRef) -> OSStatus;
    }

    /// `kEventClassKeyboard` ('keyb') y `kEventHotKeyPressed`.
    const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
    const HOT_KEY_PRESSED: u32 = 5;
    /// Firma propia del atajo ('ntes').
    const SIGNATURE: u32 = u32::from_be_bytes(*b"ntes");
    /// `eventHotKeyExistsErr`: otra app ya tiene esa combinación.
    const HOT_KEY_EXISTS: OSStatus = -9878;
    /// Modificadores de Carbon: `cmdKey`, `shiftKey`, `optionKey` y `controlKey`.
    const CMD: u32 = 1 << 8;
    const SHIFT: u32 = 1 << 9;
    const OPTION: u32 = 1 << 11;
    const CONTROL: u32 = 1 << 12;

    static PRESSED: OnceLock<async_channel::Sender<()>> = OnceLock::new();

    extern "C" fn on_hot_key(_: EventHandlerCallRef, _: EventRef, _: *mut c_void) -> OSStatus {
        // Solo hay un atajo: no hace falta mirar cuál es. Si ya hay un aviso pendiente,
        // sobra otro.
        if let Some(tx) = PRESSED.get() {
            let _ = tx.try_send(());
        }
        0
    }

    pub fn install(pressed: async_channel::Sender<()>) {
        if PRESSED.set(pressed).is_err() {
            return;
        }
        let spec = EventTypeSpec {
            event_class: KEYBOARD,
            event_kind: HOT_KEY_PRESSED,
        };
        // SAFETY: en el hilo principal; `spec` vive durante la llamada y el manejador es
        // una función `extern "C"` que dura lo que el proceso.
        unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                on_hot_key,
                1,
                &spec,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
    }

    pub struct Registration(EventHotKeyRef);

    impl Drop for Registration {
        fn drop(&mut self) {
            // SAFETY: la referencia viene de `RegisterEventHotKey` y se quita una sola vez.
            unsafe {
                UnregisterEventHotKey(self.0);
            }
        }
    }

    pub fn register(shortcut: &Shortcut) -> Result<Registration, String> {
        let Some(code) = super::key_code(shortcut.key()) else {
            let keys = shortcut.display();
            return Err(crate::trf!(
                "La nota rápida no puede usar {keys}: elige una letra, un número, el espacio \
                 o una tecla F",
                "The quick note cannot use {keys}: choose a letter, a number, the space bar \
                 or an F key"
            ));
        };
        let (cmd, ctrl, alt, shift) = shortcut.modifiers();
        let modifiers = [(cmd, CMD), (ctrl, CONTROL), (alt, OPTION), (shift, SHIFT)]
            .into_iter()
            .filter(|(on, _)| *on)
            .fold(0, |acc, (_, bit)| acc | bit);
        let id = EventHotKeyID {
            signature: SIGNATURE,
            id: 1,
        };
        let mut hot_key: EventHotKeyRef = std::ptr::null_mut();
        // SAFETY: en el hilo principal, con un destino válido y un puntero de salida propio.
        let status = unsafe {
            RegisterEventHotKey(
                code,
                modifiers,
                id,
                GetApplicationEventTarget(),
                0,
                &mut hot_key,
            )
        };
        match status {
            0 if !hot_key.is_null() => Ok(Registration(hot_key)),
            HOT_KEY_EXISTS => {
                let keys = shortcut.display();
                Err(crate::trf!(
                    "Otra app ya usa {keys} en todo el sistema: elige otra combinación para la \
                     nota rápida",
                    "Another app already uses {keys} system-wide: choose another combination \
                     for the quick note"
                ))
            }
            e => {
                let keys = shortcut.display();
                Err(crate::trf!(
                    "No se pudo activar {keys} para la nota rápida (error {e})",
                    "Could not enable {keys} for the quick note (error {e})"
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::key_code;

    #[test]
    fn letters_digits_and_function_keys_have_codes() {
        let letters = "abcdefghijklmnopqrstuvwxyz";
        let mut codes: Vec<u32> = letters
            .chars()
            .map(|c| key_code(&c.to_string()).unwrap())
            .collect();
        codes.extend((0..10).map(|d| key_code(&d.to_string()).unwrap()));
        codes.extend((1..=12).map(|f| key_code(&format!("f{f}")).unwrap()));
        codes.push(key_code("space").unwrap());
        let mut unique = codes.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), codes.len(), "cada tecla con su código");
        assert_eq!(key_code("n"), Some(0x2D));
        assert_eq!(key_code("ñ"), None);
        assert_eq!(key_code("-"), None);
    }
}

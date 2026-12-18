//! Formato binario del archivo del baúl (versión 6; se siguen leyendo de la 1 a la 5).
//!
//! Todas las versiones tienen la misma disposición de bytes; cambia lo que hay dentro del
//! contenido cifrado (la 2 añade carpetas y papelera, la 3 el autobloqueo, la 4 el orden
//! de las notas y las fijadas, la 5 los adjuntos y la 6 los ajustes ampliables, como las
//! carpetas plegadas; ver `codec.rs` y `attachment.rs`). La versión forma
//! parte de la cabecera autenticada, así que no se puede cambiar sin romper el descifrado.
//!
//! ```text
//! offset  tamaño  campo
//! 0       8       magic "NOTESVLT"
//! 8       2       versión (u16 LE) = 6
//! 10      4       Argon2 m_cost en KiB (u32 LE)
//! 14      4       Argon2 t_cost (u32 LE)
//! 18      4       Argon2 p_cost (u32 LE)
//! 22      16      sal de Argon2
//! ---- fin de la cabecera (AAD de la clave envuelta) ----
//! 38      24      nonce de la clave envuelta
//! 62      48      clave maestra cifrada con la KEK (32 + 16 de etiqueta)
//! ---- fin del prefijo (AAD del contenido) ----
//! 110     24      nonce del contenido
//! 134     n       contenido cifrado con la clave maestra (n >= 16)
//! ```
//!
//! Todos los enteros van en little-endian.

use crate::Error;
use crate::crypto::{KEY_LEN, NONCE_LEN, TAG_LEN};

pub const MAGIC: &[u8; 8] = b"NOTESVLT";
/// Versión que se escribe.
pub const VERSION: u16 = 6;
/// Versión más antigua que se sigue leyendo.
pub const MIN_VERSION: u16 = 1;
pub const SALT_LEN: usize = 16;

pub const HEADER_LEN: usize = 8 + 2 + 4 + 4 + 4 + SALT_LEN; // 38
pub const WRAPPED_KEY_LEN: usize = KEY_LEN + TAG_LEN; // 48
pub const PREFIX_LEN: usize = HEADER_LEN + NONCE_LEN + WRAPPED_KEY_LEN; // 110
pub const MIN_FILE_LEN: usize = PREFIX_LEN + NONCE_LEN + TAG_LEN;

/// Tamaño máximo de archivo que aceptamos abrir (evita agotar memoria con archivos hostiles).
pub const MAX_FILE_LEN: usize = 256 * 1024 * 1024;

/// Parámetros de Argon2id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt: [u8; SALT_LEN],
}

impl KdfParams {
    /// Límites aceptados al leer un archivo. Evitan que un baúl manipulado nos haga
    /// reservar gigas de memoria o tardar horas. Bajar los parámetros no sirve para
    /// atacar: la cabecera está autenticada y cambiarla rompe el descifrado.
    const MIN_M_COST_KIB: u32 = 8;
    const MAX_M_COST_KIB: u32 = 2 * 1024 * 1024; // 2 GiB
    const MAX_T_COST: u32 = 64;
    const MAX_P_COST: u32 = 16;

    /// Parámetros por defecto: 64 MiB, 3 pasadas, 1 hilo (RFC 9106, segunda recomendación
    /// ajustada a un hilo). Unos cientos de milisegundos en un portátil actual.
    pub fn recommended() -> Result<Self, Error> {
        Self::with_costs(64 * 1024, 3, 1)
    }

    /// Parámetros con sal aleatoria nueva y los costes indicados.
    pub fn with_costs(m_cost_kib: u32, t_cost: u32, p_cost: u32) -> Result<Self, Error> {
        let mut salt = [0u8; SALT_LEN];
        crate::crypto::fill_random(&mut salt)?;
        let p = KdfParams {
            m_cost_kib,
            t_cost,
            p_cost,
            salt,
        };
        p.validate()?;
        Ok(p)
    }

    /// Misma configuración de costes con sal nueva.
    pub(crate) fn fresh_salt(&self) -> Result<Self, Error> {
        Self::with_costs(self.m_cost_kib, self.t_cost, self.p_cost)
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        let ok = (1..=Self::MAX_P_COST).contains(&self.p_cost)
            && (1..=Self::MAX_T_COST).contains(&self.t_cost)
            && (Self::MIN_M_COST_KIB..=Self::MAX_M_COST_KIB).contains(&self.m_cost_kib)
            && self.m_cost_kib >= 8 * self.p_cost;
        if ok {
            Ok(())
        } else {
            Err(Error::InvalidKdfParams)
        }
    }
}

pub fn encode_header(kdf: &KdfParams) -> [u8; HEADER_LEN] {
    let mut h = [0u8; HEADER_LEN];
    h[0..8].copy_from_slice(MAGIC);
    h[8..10].copy_from_slice(&VERSION.to_le_bytes());
    h[10..14].copy_from_slice(&kdf.m_cost_kib.to_le_bytes());
    h[14..18].copy_from_slice(&kdf.t_cost.to_le_bytes());
    h[18..22].copy_from_slice(&kdf.p_cost.to_le_bytes());
    h[22..38].copy_from_slice(&kdf.salt);
    h
}

/// Partes de un archivo de baúl ya separadas, aún cifradas.
pub struct RawVault<'a> {
    pub version: u16,
    pub kdf: KdfParams,
    pub prefix: &'a [u8],
    pub header: &'a [u8],
    pub wrap_nonce: [u8; NONCE_LEN],
    pub wrapped_key: &'a [u8],
    pub payload_nonce: [u8; NONCE_LEN],
    pub payload: &'a [u8],
}

pub fn parse(bytes: &[u8]) -> Result<RawVault<'_>, Error> {
    if bytes.len() < 10 || &bytes[0..8] != MAGIC {
        return Err(Error::NotAVault);
    }
    let version = u16::from_le_bytes([bytes[8], bytes[9]]);
    if !(MIN_VERSION..=VERSION).contains(&version) {
        return Err(Error::UnsupportedVersion(version));
    }
    if bytes.len() < MIN_FILE_LEN {
        return Err(Error::WrongPasswordOrCorrupted);
    }
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let kdf = KdfParams {
        m_cost_kib: u32_at(10),
        t_cost: u32_at(14),
        p_cost: u32_at(18),
        salt: bytes[22..38].try_into().unwrap(),
    };
    kdf.validate()?;

    let o = HEADER_LEN;
    Ok(RawVault {
        version,
        kdf,
        prefix: &bytes[..PREFIX_LEN],
        header: &bytes[..HEADER_LEN],
        wrap_nonce: bytes[o..o + NONCE_LEN].try_into().unwrap(),
        wrapped_key: &bytes[o + NONCE_LEN..PREFIX_LEN],
        payload_nonce: bytes[PREFIX_LEN..PREFIX_LEN + NONCE_LEN]
            .try_into()
            .unwrap(),
        payload: &bytes[PREFIX_LEN + NONCE_LEN..],
    })
}

//! Comprobación opcional de nuevas versiones en GitHub Releases.
//!
//! Está **desactivada por defecto**: mientras el usuario no la active en Ajustes, `notes`
//! no abre ninguna conexión de red. Cuando se activa, consulta una vez al día por HTTPS
//! `/repos/Pipais/notes/releases/latest` (sin enviar ningún dato de los baúles ni seguir
//! redirecciones), compara el número de versión con `CARGO_PKG_VERSION` y, si hay una
//! mayor, construye la URL de la release solo a partir de los dígitos `X.Y.Z` (nunca toma
//! enlaces de la respuesta JSON). Tampoco descarga ni instala nada: el usuario actualiza a
//! mano y comprueba el SHA-256 y la atestación.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::i18n::tr;

const LATEST_RELEASE_API: &str = "https://api.github.com/repos/Pipais/notes/releases/latest";
const RELEASE_TAG_BASE_URL: &str = "https://github.com/Pipais/notes/releases/tag/v";
/// Tiempo mínimo entre comprobaciones automáticas (24 horas).
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;
/// Límite del cuerpo JSON leído de GitHub (64 KiB; una release real ocupa ~5–10 KiB).
const MAX_BODY_BYTES: u64 = 64 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const GLOBAL_TIMEOUT: Duration = Duration::from_secs(10);

/// Versión semántica estable `X.Y.Z`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// Versión compilada de esta app (`Cargo.toml`).
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("CARGO_PKG_VERSION debe ser X.Y.Z")
    }

    /// Parsea únicamente una versión estable `X.Y.Z` (opcionalmente con prefijo `v`/`V`).
    /// Rechaza versiones preliminares (`-rc.1`), rutas, espacios o cualquier carácter ajeno.
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s
            .strip_prefix('v')
            .or_else(|| s.strip_prefix('V'))
            .unwrap_or(s);
        let mut parts = s.split('.');
        let major = parse_digits(parts.next()?)?;
        let minor = parse_digits(parts.next()?)?;
        let patch = parse_digits(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
        })
    }

    /// Enlace fijo a la release en GitHub, construido solo con los tres enteros de la versión.
    pub fn release_url(self) -> String {
        format!(
            "{RELEASE_TAG_BASE_URL}{}.{}.{}",
            self.major, self.minor, self.patch
        )
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

fn parse_digits(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

/// Preferencia y caché mínima de la comprobación automática (archivo `actualizaciones`).
///
/// No contiene nada de las notas: solo `si`/`no`, la marca temporal de la última consulta y
/// la última versión vista. Si el archivo no existe o no se entiende, queda desactivado.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpdatePrefs {
    pub enabled: bool,
    pub checked_at: Option<u64>,
    pub latest: Option<Version>,
}

impl UpdatePrefs {
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        Self::decode(&text)
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.encode())
    }

    fn decode(text: &str) -> Self {
        let mut lines = text.lines().map(str::trim);
        let enabled = matches!(lines.next(), Some("si"));
        if !enabled {
            return Self::default();
        }
        let checked_at = lines.next().and_then(|s| s.parse::<u64>().ok());
        let latest = lines.next().and_then(Version::parse);
        Self {
            enabled: true,
            checked_at,
            latest,
        }
    }

    fn encode(&self) -> String {
        if !self.enabled {
            return "no\n".into();
        }
        let mut out = String::from("si\n");
        if let Some(ts) = self.checked_at {
            out.push_str(&ts.to_string());
            out.push('\n');
            if let Some(v) = self.latest {
                out.push_str(&v.to_string());
                out.push('\n');
            }
        }
        out
    }

    /// Si toca volver a consultar a GitHub (activado y han pasado al menos 24 horas).
    pub fn is_due(&self, now: u64) -> bool {
        self.enabled
            && self
                .checked_at
                .is_none_or(|t| now.saturating_sub(t) >= CHECK_INTERVAL_SECS)
    }

    /// Devuelve la versión guardada si está activado y sigue siendo mayor que la instalada.
    pub fn cached_update(&self, current: Version) -> Option<Version> {
        self.enabled
            .then_some(self.latest)
            .flatten()
            .filter(|&v| v > current)
    }
}

/// Resultado de comprobar la última versión en GitHub.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    /// Hay una versión estable mayor que la instalada.
    NewVersion(Version),
    /// Ya está instalada la última versión (o una más reciente en desarrollo).
    UpToDate,
}

/// Archivo de preferencia en la carpeta de los baúles.
pub fn settings_path(vault_dir: &Path) -> PathBuf {
    vault_dir.join("actualizaciones")
}

/// Hora actual en segundos Unix.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Consulta por HTTPS la última release publicada en GitHub (bloqueante: llamar en segundo plano).
pub fn check_now() -> Result<CheckOutcome, String> {
    let latest = fetch_latest()?;
    if latest > Version::current() {
        Ok(CheckOutcome::NewVersion(latest))
    } else {
        Ok(CheckOutcome::UpToDate)
    }
}

fn fetch_latest() -> Result<Version, String> {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .tls_config(tls)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(GLOBAL_TIMEOUT))
        .user_agent(format!("notes/{}", env!("CARGO_PKG_VERSION")))
        .build();
    let agent: ureq::Agent = config.into();

    let mut response = agent
        .get(LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|_| {
            tr(
                "No se pudo conectar con GitHub para comprobar actualizaciones",
                "Could not connect to GitHub to check for updates",
            )
            .to_string()
        })?;

    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_string()
        .map_err(|_| {
            tr(
                "Respuesta inválida al comprobar actualizaciones",
                "Invalid response while checking for updates",
            )
            .to_string()
        })?;

    parse_github_release(&body).ok_or_else(|| {
        tr(
            "No se pudo leer la versión publicada en GitHub",
            "Could not read the version published on GitHub",
        )
        .to_string()
    })
}

/// Extrae `tag_name` del JSON de GitHub ignorando borradores, prereleases y cualquier URL.
fn parse_github_release(body: &str) -> Option<Version> {
    let json: serde_json::Value = serde_json::from_str(body).ok()?;
    if json.get("draft").and_then(serde_json::Value::as_bool) == Some(true)
        || json.get("prerelease").and_then(serde_json::Value::as_bool) == Some(true)
    {
        return None;
    }
    let tag = json.get("tag_name").and_then(serde_json::Value::as_str)?;
    Version::parse(tag)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_strict_semver_and_rejects_malformed_or_prerelease() {
        assert_eq!(
            Version::parse("v0.2.1"),
            Some(Version {
                major: 0,
                minor: 2,
                patch: 1
            })
        );
        assert_eq!(
            Version::parse("1.12.3"),
            Some(Version {
                major: 1,
                minor: 12,
                patch: 3
            })
        );
        assert_eq!(Version::parse("v0.2.1-rc.1"), None);
        assert_eq!(Version::parse("0.2"), None);
        assert_eq!(Version::parse("0.2.1.4"), None);
        assert_eq!(Version::parse("v0.2.1/../../evil"), None);
        assert_eq!(Version::parse("https://evil.example/v9.9.9"), None);
        assert_eq!(Version::parse(""), None);
    }

    #[test]
    fn compares_versions_numerically_and_builds_fixed_release_url() {
        let v020 = Version::parse("0.2.0").unwrap();
        let v021 = Version::parse("0.2.1").unwrap();
        let v0100 = Version::parse("0.10.0").unwrap();
        let v100 = Version::parse("1.0.0").unwrap();
        assert!(v021 > v020);
        assert!(v0100 > v021);
        assert!(v100 > v0100);
        assert_eq!(
            v021.release_url(),
            "https://github.com/Pipais/notes/releases/tag/v0.2.1"
        );
    }

    #[test]
    fn parses_github_release_ignoring_html_url_and_prereleases() {
        let json = r#"{
            "tag_name": "v0.3.0",
            "html_url": "https://attacker.example/phish",
            "draft": false,
            "prerelease": false
        }"#;
        let v = parse_github_release(json).unwrap();
        assert_eq!(v, Version::parse("0.3.0").unwrap());
        assert_eq!(
            v.release_url(),
            "https://github.com/Pipais/notes/releases/tag/v0.3.0"
        );

        let pre = r#"{"tag_name": "v0.4.0", "prerelease": true}"#;
        assert_eq!(parse_github_release(pre), None);

        let draft = r#"{"tag_name": "v0.4.0", "draft": true}"#;
        assert_eq!(parse_github_release(draft), None);

        let poisoned = r#"{"tag_name": "v0.4.0?redirect=https://evil.example"}"#;
        assert_eq!(parse_github_release(poisoned), None);
    }

    #[test]
    fn prefs_default_off_roundtrip_and_daily_schedule() {
        let dir = std::env::temp_dir().join(format!("notes-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = settings_path(&dir);

        // Sin archivo: apagado por defecto y nunca pide comprobar.
        let missing = UpdatePrefs::load(&path);
        assert!(!missing.enabled);
        assert!(!missing.is_due(1_700_000_000));

        // Archivo corrupto o manipulado: apagado.
        std::fs::write(&path, "talvez\n").unwrap();
        assert!(!UpdatePrefs::load(&path).enabled);

        // Activado sin comprobación previa: toca comprobar.
        let mut prefs = UpdatePrefs {
            enabled: true,
            checked_at: None,
            latest: None,
        };
        prefs.save(&path).unwrap();
        let loaded = UpdatePrefs::load(&path);
        assert_eq!(loaded, prefs);
        assert!(loaded.is_due(1_700_000_000));

        // Tras comprobar: no vuelve a comprobar hasta pasadas 24 h.
        prefs.checked_at = Some(1_700_000_000);
        prefs.latest = Version::parse("9.9.9");
        prefs.save(&path).unwrap();
        let loaded = UpdatePrefs::load(&path);
        assert_eq!(loaded, prefs);
        assert!(!loaded.is_due(1_700_000_000 + CHECK_INTERVAL_SECS - 1));
        assert!(loaded.is_due(1_700_000_000 + CHECK_INTERVAL_SECS));
        assert_eq!(
            loaded.cached_update(Version::parse("0.2.0").unwrap()),
            Version::parse("9.9.9")
        );
        // Si ya se actualizó a esa versión, deja de avisar.
        assert_eq!(loaded.cached_update(Version::parse("9.9.9").unwrap()), None);

        // Al desactivar se borra el aviso.
        let off = UpdatePrefs::default();
        off.save(&path).unwrap();
        let loaded = UpdatePrefs::load(&path);
        assert!(!loaded.enabled);
        assert_eq!(loaded.cached_update(Version::parse("0.2.0").unwrap()), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore = "requiere red: consulta https://api.github.com/repos/Pipais/notes/releases/latest"]
    fn live_github_release_check() {
        let latest = fetch_latest().expect("falló la consulta HTTPS a GitHub Releases");
        assert!(latest >= Version::parse("0.2.0").unwrap(), "got {latest}");
        assert!(
            latest
                .release_url()
                .starts_with("https://github.com/Pipais/notes/releases/tag/v")
        );
    }
}

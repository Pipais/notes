//! Modo claro u oscuro.
//!
//! La preferencia se guarda en un archivo `apariencia` junto al baúl. Solo contiene
//! `sistema`, `claro` u `oscuro`: nada de las notas, así que puede ir sin cifrar.

use std::path::{Path, PathBuf};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Window, rgb};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Appearance {
    /// Sigue al sistema, también cuando cambia con la app abierta.
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "Sistema",
            Self::Light => "Claro",
            Self::Dark => "Oscuro",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::System => "sistema",
            Self::Light => "claro",
            Self::Dark => "oscuro",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == s.trim())
    }

    /// Lee la preferencia; si no hay o no se entiende, sigue al sistema.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| Self::parse(&s))
            .unwrap_or_default()
    }

    pub fn save(self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.key())
    }

    pub fn apply(self, window: &mut Window, cx: &mut App) {
        match self {
            Self::System => Theme::sync_system_appearance(Some(window), cx),
            Self::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            Self::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        // Cada cambio de modo recarga los colores de gpui-kit: hay que retocarlos después.
        tune_colors(cx);
    }
}

/// Retoca los colores de los temas de gpui-kit:
///
/// - Oscuro: grises en lugar de casi negro, y la barra lateral más clara que la nota.
/// - Claro: la nota en blanco y la barra lateral algo más oscura.
fn tune_colors(cx: &mut App) {
    Theme::update(cx, |theme| {
        let dark = theme.is_dark();
        // Se edita `colors` directamente: `Theme` tiene otros campos con nombres iguales
        // (p. ej. `list`), que no son colores.
        let c = &mut theme.colors;
        if dark {
            // La nota.
            c.background = gray(0x1f1f1f);
            c.list = gray(0x1f1f1f);
            // La barra lateral, más clara.
            c.sidebar = gray(0x2a2a2a);
            c.sidebar_accent = gray(0x3a3a3a);
            c.sidebar_border = gray(0x353535);
            // Lo que va por encima o alrededor: menús, bordes, botones, pantalla de bloqueo.
            c.popover = gray(0x2c2c2c);
            c.muted = gray(0x2a2a2a);
            c.border = gray(0x353535);
            c.input = gray(0x3d3d3d);
            c.accent = gray(0x353535);
            c.list_hover = gray(0x2a2a2a);
            c.secondary = gray(0x353535);
            c.secondary_hover = gray(0x3d3d3d);
            c.title_bar = gray(0x2a2a2a);
            c.window_border = gray(0x353535);
        } else {
            c.sidebar = gray(0xf0f0f0);
            c.sidebar_accent = gray(0xe0e0e0);
            c.sidebar_border = gray(0xe0e0e0);
        }
    });
}

fn gray(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// El archivo de preferencia va en la carpeta del baúl.
pub fn settings_path(vault_path: &Path) -> PathBuf {
    vault_path.with_file_name("apariencia")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("notes-apariencia-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("apariencia");
        for a in Appearance::ALL {
            a.save(&path).unwrap();
            assert_eq!(Appearance::load(&path), a);
        }
        std::fs::write(&path, "rosa").unwrap();
        assert_eq!(Appearance::load(&path), Appearance::System);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

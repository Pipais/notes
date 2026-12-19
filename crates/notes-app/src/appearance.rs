//! Apariencia (claro/oscuro/sistema) y temas visuales de la aplicación.
//!
//! Las preferencias se guardan en dos archivos de texto plano junto al baúl (`apariencia` y
//! `tema`). Solo contienen una palabra fija (`sistema`, `claro`, `oscuro`, `clasico`,
//! `liquid-glass`, `papel`): nada de las notas, así que pueden ir sin cifrar.

use std::path::{Path, PathBuf};

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{App, Hsla, Window, rgb, rgba, transparent_black};

use crate::i18n::tr;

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
            Self::System => tr("Sistema", "System"),
            Self::Light => tr("Claro", "Light"),
            Self::Dark => tr("Oscuro", "Dark"),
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
}

/// Tema visual de la app, independiente de claro/oscuro.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppTheme {
    /// Tema neutro de fábrica: grises en oscuro, blanco y gris suave en claro.
    #[default]
    Classic,
    /// Cristal líquido estilo Apple (`NSGlassEffectView` nativo en macOS 26+, vibrancia en
    /// macOS 12–15 y acabado translúcido en el resto de plataformas).
    LiquidGlass,
    /// Tonos cálidos crema/sepia en claro y carbón cálido en oscuro.
    Paper,
}

impl AppTheme {
    pub const ALL: [AppTheme; 3] = [Self::Classic, Self::LiquidGlass, Self::Paper];

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => tr("Clásico", "Classic"),
            Self::LiquidGlass => "Liquid Glass",
            Self::Paper => tr("Papel", "Paper"),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Classic => "clasico",
            Self::LiquidGlass => "liquid-glass",
            Self::Paper => "papel",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == s.trim())
    }

    /// Lee el tema guardado; si no existe o no se entiende, usa el clásico.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| Self::parse(&s))
            .unwrap_or_default()
    }

    pub fn save(self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.key())
    }

    pub fn is_glass(self) -> bool {
        self == Self::LiquidGlass
    }
}

/// Aplica el modo claro/oscuro y retoca la paleta del tema elegido.
pub fn apply(appearance: Appearance, app_theme: AppTheme, window: &mut Window, cx: &mut App) {
    match appearance {
        Appearance::System => Theme::sync_system_appearance(Some(window), cx),
        Appearance::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        Appearance::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
    }
    // Cada cambio de modo recarga los colores de gpui-kit: hay que retocarlos después.
    tune_colors(app_theme, cx);
}

/// Retoca los colores de `gpui-kit` para el tema seleccionado.
fn tune_colors(app_theme: AppTheme, cx: &mut App) {
    Theme::update(cx, |theme| {
        let dark = theme.is_dark();
        // Se edita `colors` directamente: `Theme` tiene otros campos con nombres iguales
        // (p. ej. `list`), que no son colores.
        let c = &mut theme.colors;
        match app_theme {
            AppTheme::Classic => {
                if dark {
                    c.background = solid(0x1f1f1f);
                    c.list = solid(0x1f1f1f);
                    c.sidebar = solid(0x2a2a2a);
                    c.sidebar_accent = solid(0x3a3a3a);
                    c.sidebar_border = solid(0x353535);
                    c.popover = solid(0x2c2c2c);
                    c.muted = solid(0x2a2a2a);
                    c.border = solid(0x353535);
                    c.input = solid(0x3d3d3d);
                    c.accent = solid(0x353535);
                    c.list_hover = solid(0x2a2a2a);
                    c.secondary = solid(0x353535);
                    c.secondary_hover = solid(0x3d3d3d);
                    c.title_bar = solid(0x2a2a2a);
                    c.window_border = solid(0x353535);
                } else {
                    c.sidebar = solid(0xf0f0f0);
                    c.sidebar_accent = solid(0xe0e0e0);
                    c.sidebar_border = solid(0xe0e0e0);
                }
                theme.tokens.background = c.background.into();
            }
            AppTheme::LiquidGlass => {
                let native = crate::glass::WindowGlass::supported();
                if dark {
                    // Hoja de nota: translúcida pero con alto contraste para leer y escribir
                    // sin fatiga sobre cualquier fondo de escritorio.
                    c.background = if native {
                        rgba(0x1b1b1fe0).into()
                    } else {
                        solid(0x181a20)
                    };
                    c.list = transparent_black();
                    // En macOS, transparente para dejar pasar el `NSGlassEffectView` nativo.
                    c.sidebar = if native {
                        transparent_black()
                    } else {
                        solid(0x222630)
                    };
                    c.sidebar_accent = rgba(0xffffff1e).into();
                    c.sidebar_border = rgba(0xffffff22).into();
                    c.popover = rgba(0x26262cf4).into();
                    c.muted = rgba(0xffffff12).into();
                    c.border = rgba(0xffffff24).into();
                    c.input = rgba(0xffffff28).into();
                    c.accent = rgba(0xffffff1c).into();
                    c.list_hover = rgba(0xffffff18).into();
                    c.secondary = rgba(0xffffff18).into();
                    c.secondary_hover = rgba(0xffffff24).into();
                    c.title_bar = transparent_black();
                    c.window_border = rgba(0xffffff24).into();
                } else {
                    c.background = if native {
                        rgba(0xffffffe2).into()
                    } else {
                        solid(0xf4f7fb)
                    };
                    c.list = transparent_black();
                    c.sidebar = if native {
                        transparent_black()
                    } else {
                        solid(0xe8eef6)
                    };
                    c.sidebar_accent = rgba(0x00000010).into();
                    c.sidebar_border = rgba(0x00000016).into();
                    c.popover = rgba(0xfbfcfef6).into();
                    c.muted = rgba(0x00000009).into();
                    c.border = rgba(0x00000018).into();
                    c.input = rgba(0x0000001c).into();
                    c.accent = rgba(0x0000000e).into();
                    c.list_hover = rgba(0x0000000c).into();
                    c.secondary = rgba(0x0000000c).into();
                    c.secondary_hover = rgba(0x00000015).into();
                    c.title_bar = transparent_black();
                    c.window_border = rgba(0x00000018).into();
                }
                // `gpui-component` pinta el fondo raíz con `tokens.background`: en macOS ha
                // de ser transparente para no tapar el `NSGlassEffectView` de debajo.
                theme.tokens.background = if native {
                    transparent_black().into()
                } else {
                    c.sidebar.into()
                };
            }
            AppTheme::Paper => {
                if dark {
                    c.background = solid(0x1f1c18);
                    c.foreground = solid(0xefe7dc);
                    c.muted_foreground = solid(0xa89d8f);
                    c.list = solid(0x1f1c18);
                    c.sidebar = solid(0x28241f);
                    c.sidebar_foreground = solid(0xefe7dc);
                    c.sidebar_accent = solid(0x38322b);
                    c.sidebar_border = solid(0x363029);
                    c.popover = solid(0x2c2722);
                    c.popover_foreground = solid(0xefe7dc);
                    c.muted = solid(0x28241f);
                    c.border = solid(0x363029);
                    c.input = solid(0x413a32);
                    c.accent = solid(0x38322b);
                    c.list_hover = solid(0x2c2722);
                    c.secondary = solid(0x363029);
                    c.secondary_hover = solid(0x413a32);
                    c.title_bar = solid(0x28241f);
                    c.window_border = solid(0x363029);
                } else {
                    c.background = solid(0xfbf7ef);
                    c.foreground = solid(0x2b241c);
                    c.muted_foreground = solid(0x706454);
                    c.list = solid(0xfbf7ef);
                    c.sidebar = solid(0xf2ebdd);
                    c.sidebar_foreground = solid(0x2b241c);
                    c.sidebar_accent = solid(0xe5dac6);
                    c.sidebar_border = solid(0xe1d6c1);
                    c.popover = solid(0xfcf9f2);
                    c.popover_foreground = solid(0x2b241c);
                    c.muted = solid(0xf2ebdd);
                    c.border = solid(0xe1d6c1);
                    c.input = solid(0xd9ccb4);
                    c.accent = solid(0xe5dac6);
                    c.list_hover = solid(0xeee5d5);
                    c.secondary = solid(0xeae0ce);
                    c.secondary_hover = solid(0xdfd3bc);
                    c.title_bar = solid(0xf2ebdd);
                    c.window_border = solid(0xe1d6c1);
                }
                theme.tokens.background = c.background.into();
            }
        }
    });
}

fn solid(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// El archivo de preferencia de modo claro/oscuro va en la carpeta de los baúles.
pub fn settings_path(vault_dir: &Path) -> PathBuf {
    vault_dir.join("apariencia")
}

/// El archivo de preferencia de tema visual va en la carpeta de los baúles.
pub fn theme_path(vault_dir: &Path) -> PathBuf {
    vault_dir.join("tema")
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

        let tpath = dir.join("tema");
        for t in AppTheme::ALL {
            t.save(&tpath).unwrap();
            assert_eq!(AppTheme::load(&tpath), t);
        }
        std::fs::write(&tpath, "neon").unwrap();
        assert_eq!(AppTheme::load(&tpath), AppTheme::Classic);

        std::fs::remove_dir_all(&dir).unwrap();
    }
}

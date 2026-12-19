//! Iconos de la app: los de gpui-kit por defecto más los que elegimos aquí.
//!
//! gpui-kit solo incrusta un conjunto básico de iconos. Los demás del catálogo (Lucide)
//! hay que pedirlos uno a uno, para no meter en el binario más de 1.800 SVG.

use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(
    ExtraIcons,
    [
        ArrowUpDown,
        Bold,
        Code,
        ExternalLink,
        FileCode,
        FolderPlus,
        Heading1,
        Heading2,
        Heading3,
        Italic,
        Keyboard,
        Languages,
        Link,
        List,
        ListChecks,
        ListOrdered,
        Lock,
        Monitor,
        Palette,
        Paperclip,
        Pin,
        PinOff,
        Quote,
        RefreshCw,
        Share2,
        Sparkles,
        SpellCheck,
        SquareCode,
        SquarePen,
        Strikethrough,
        Trash,
        Type
    ]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

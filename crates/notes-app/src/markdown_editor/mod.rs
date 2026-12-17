//! Editor Markdown propio sobre GPUI con Live Preview y memoria borrable (`Zeroizing`).
//!
//! - `buffer.rs`: buffer UTF-8 en `Zeroizing<String>`, historial de deshacer/rehacer también
//!   borrable, conversión UTF-16 para IME, navegación, continuación de listas y búsqueda.
//! - `markdown.rs`: clasificación de bloques por línea, estilos en línea y proyección
//!   bidireccional Live Preview (oculta sintaxis fuera de la línea activa).
//! - `view.rs`: entidad GPUI `MarkdownEditor`, `EntityInputHandler`, diseño de líneas de
//!   altura variable en columna centrada (~740 px) y renderizado nativo.

mod buffer;
pub(crate) mod markdown;
mod view;

pub use view::{MarkdownEditor, MarkdownEditorEvent};

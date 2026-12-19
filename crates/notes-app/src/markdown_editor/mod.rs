//! Editor Markdown propio sobre GPUI con Live Preview y memoria borrable (`Zeroizing`).
//!
//! - `buffer.rs`: buffer UTF-8 en `Zeroizing<String>`, historial de deshacer/rehacer también
//!   borrable, conversión UTF-16 para IME, navegación, continuación de listas y búsqueda.
//! - `markdown.rs`: clasificación de bloques por línea, estilos en línea y proyección
//!   bidireccional Live Preview (oculta sintaxis fuera de la línea activa).
//! - `view.rs`: entidad GPUI `MarkdownEditor`, estado agrupado, API pública, búsqueda y `Render`.
//! - `layout.rs`: caché de layout moldeado (`EditorLayout`), métricas, `prepaint` y hit-testing.
//! - `paint.rs`: pintado en canvas (bloques de código, selecciones, decoraciones, cursor y scroll).
//! - `input.rs`: eventos de teclado/ratón, arrastre con autoscroll e `EntityInputHandler` (IME).
//! - `spell.rs`: estado del corrector ortográfico en proceso y menú flotante de sugerencias.

mod buffer;
mod input;
mod layout;
pub(crate) mod markdown;
mod paint;
mod spell;
mod view;

pub use view::{MarkdownEditor, MarkdownEditorEvent};

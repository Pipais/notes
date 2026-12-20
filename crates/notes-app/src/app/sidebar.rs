//! Barra lateral: árbol de carpetas, notas, papelera, filtro y arrastrar.

use std::collections::{HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{Folder, FolderId, Note, NoteId, SortOrder, Vault};

use crate::i18n::{self, tr};
use crate::note_search::{Query, Snippet};
use crate::trf;

use super::undo::UndoAction;
use super::{GLASS_INSET, NotesApp, SIDEBAR_WIDTH, Screen, Unlocked, icon_button};

const FOLDER_ANIM_DURATION: Duration = Duration::from_millis(160);
const FOLDER_ANIM_TICK: Duration = Duration::from_millis(16);
/// Altura fija de una fila de nota en la barra lateral para que la animación de despliegue
/// y plegado coincida exactamente con el tamaño real sin saltos al terminar.
const NOTE_ROW_HEIGHT: f32 = 48.0;
const NOTE_ROW_GAP: f32 = 4.0;
const EMPTY_ROW_HEIGHT: f32 = 28.0;
const FOLDER_ROW_HEIGHT: f32 = 32.0;
/// Límites del ancho de la barra lateral al arrastrar su borde; al editor le quedan al
/// menos `MIN_EDITOR_WIDTH`.
const MIN_SIDEBAR_WIDTH: f32 = 190.0;
const MAX_SIDEBAR_WIDTH: f32 = 480.0;
const MIN_EDITOR_WIDTH: f32 = 360.0;
/// Cuánto se espera tras plegar o desplegar una carpeta antes de guardar el baúl: así
/// varios clics seguidos se guardan una sola vez.
const COLLAPSED_SAVE_DELAY: Duration = Duration::from_secs(1);

/// El ancho de la barra lateral va en un archivo sin cifrar en la carpeta de los baúles,
/// como la apariencia: es igual para todos y no dice nada de las notas.
fn width_path(vault_dir: &Path) -> PathBuf {
    vault_dir.join("barra-lateral")
}

/// Ancho guardado de la barra lateral; si no hay o no se entiende, el de por defecto.
pub(super) fn load_width(vault_dir: &Path) -> f32 {
    std::fs::read_to_string(width_path(vault_dir))
        .ok()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .map_or(SIDEBAR_WIDTH, |w| {
            f32::from(w).clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
        })
}

/// Estado persistente y de animación de la barra lateral.
pub(super) struct SidebarState {
    /// Barra lateral plegada. Se mantiene al bloquear y desbloquear.
    pub(super) collapsed: bool,
    /// Ancho actual y último guardado en su archivo.
    pub(super) width: f32,
    pub(super) saved_width: f32,
    /// Carpetas plegadas (por defecto, todas desplegadas). Se guardan cifradas en el baúl.
    pub(super) collapsed_folders: HashSet<FolderId>,
    /// Carpeta seleccionada: ahí se crean las notas nuevas. Sin ninguna, quedan sueltas.
    pub(super) selected_folder: Option<FolderId>,
    /// Papelera desplegada en la barra lateral.
    pub(super) trash_open: bool,
    /// Animaciones activas de despliegue/plegado de carpetas y papelera (vacías en reposo).
    pub(super) folder_anims: HashMap<FolderId, ToggleAnim>,
    pub(super) trash_anim: Option<ToggleAnim>,
    pub(super) _anim: Option<Task<()>>,
}

impl SidebarState {
    pub(super) fn new(vault_dir: &Path) -> Self {
        let width = load_width(vault_dir);
        Self {
            collapsed: false,
            width,
            saved_width: width,
            collapsed_folders: HashSet::new(),
            selected_folder: None,
            trash_open: false,
            folder_anims: HashMap::new(),
            trash_anim: None,
            _anim: None,
        }
    }

    pub(super) fn load_collapsed(&mut self, vault: &Vault) {
        self.collapsed_folders = vault.collapsed_folders().iter().copied().collect();
    }

    pub(super) fn clear_on_lock(&mut self) {
        self.collapsed_folders.clear();
        self.folder_anims.clear();
        self.trash_anim = None;
        self._anim = None;
    }
}

/// Lo que se arrastra al cambiar el ancho de la barra lateral (el borde).
#[derive(Clone)]
pub(super) struct SidebarEdge;

impl Render for SidebarEdge {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Transición interrumpible `0.0` (plegado) ↔ `1.0` (desplegado) para carpetas y papelera.
#[derive(Clone, Copy, Debug)]
pub(super) struct ToggleAnim {
    from: f32,
    to: f32,
    started: Instant,
}

impl ToggleAnim {
    fn new(from: f32, to: f32, now: Instant) -> Self {
        Self {
            from,
            to,
            started: now,
        }
    }

    fn progress(self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.started).as_secs_f32()
            / FOLDER_ANIM_DURATION.as_secs_f32())
        .clamp(0.0, 1.0);
        // Ease-out cúbica: respuesta inmediata al clic y frenado suave sin rebote.
        let eased = 1.0 - (1.0 - t).powi(3);
        self.from + (self.to - self.from) * eased
    }

    fn finished(self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= FOLDER_ANIM_DURATION
    }
}

/// Lo que se lleva al arrastrar una nota por la barra lateral.
#[derive(Clone)]
pub(super) struct DraggedNote {
    pub(super) id: NoteId,
    title: SharedString,
}

/// Lo que se lleva al arrastrar una carpeta (con sus subcarpetas y notas).
#[derive(Clone)]
pub(super) struct DraggedFolder {
    pub(super) id: FolderId,
    name: SharedString,
}

/// La etiqueta que sigue al puntero mientras se arrastra una nota o una carpeta.
struct DragPreview {
    title: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_3()
            .py_1()
            .max_w(px(220.))
            .truncate()
            .rounded_md()
            .text_sm()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .shadow_md()
            .child(self.title.clone())
    }
}

/// Dónde se suelta una nota.
#[derive(Clone, Copy)]
pub(super) enum DropTarget {
    Folder(FolderId),
    /// Sin carpeta.
    Loose,
    Trash,
}
pub(super) struct Renaming {
    pub(super) folder: FolderId,
    pub(super) input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl NotesApp {
    /// Carpeta en la que se crean las notas nuevas: la seleccionada, si sigue existiendo.
    pub(super) fn current_folder(&self) -> Option<FolderId> {
        let Screen::Unlocked(u) = &self.screen else {
            return None;
        };
        self.sidebar
            .selected_folder
            .filter(|&f| u.vault.folder(f).is_some())
    }
    /// Una nota soltada en una carpeta, entre las sueltas o en la papelera. Sacarla de la
    /// papelera la restaura; meterla, la elimina (se puede recuperar).
    pub(super) fn drop_note(
        &mut self,
        id: NoteId,
        target: DropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel_busy() {
            return;
        }
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(note) = u.vault.get(id) else {
            return;
        };
        let (folder, trashed) = (note.folder(), note.in_trash());
        let was_open = self.open_id() == Some(id);
        let done: String;
        let changed = match target {
            DropTarget::Trash => {
                if trashed {
                    return;
                }
                done = tr("Nota movida a la papelera", "Note moved to the trash").into();
                self.change_vault(done, |v| v.trash(id), cx)
            }
            DropTarget::Folder(f) => {
                if folder == Some(f) && !trashed {
                    return;
                }
                let name = u.vault.folder(f).map(|f| f.name().to_string());
                let name = name.unwrap_or_default();
                done = if trashed {
                    trf!("Nota restaurada en «{name}»", "Note restored to “{name}”")
                } else {
                    trf!("Nota movida a «{name}»", "Note moved to “{name}”")
                };
                self.expand_folder(f, cx);
                self.change_vault(
                    done,
                    |v| {
                        v.restore(id)?;
                        v.move_note(id, Some(f))
                    },
                    cx,
                )
            }
            DropTarget::Loose => {
                if folder.is_none() && !trashed {
                    return;
                }
                done = if trashed {
                    tr("Nota restaurada", "Note restored").into()
                } else {
                    tr("Nota sacada de su carpeta", "Note taken out of its folder").into()
                };
                self.change_vault(
                    done,
                    |v| {
                        v.restore(id)?;
                        v.move_note(id, None)
                    },
                    cx,
                )
            }
        };
        if !changed {
            return;
        }
        if let DropTarget::Trash = target {
            let action = UndoAction::Trashed {
                notes: vec![id],
                open: was_open.then_some(id),
            };
            self.offer_undo(
                action,
                tr("Nota movida a la papelera", "Note moved to the trash"),
                cx,
            );
        }
        match target {
            // La nota abierta se fue a la papelera: abrir otra.
            DropTarget::Trash if was_open => self.open_first(window, cx),
            // Volver a abrirla la hace editable si venía de la papelera.
            _ if was_open && trashed => self.open_note(id, window, cx),
            _ => {}
        }
    }
    /// Una carpeta soltada en otra (`Some`) o en el hueco de la lista (`None`, al primer
    /// nivel), o elegida en su menú «Mover a». No hace nada si ya estaba ahí o si el
    /// destino es ella misma o una de sus subcarpetas.
    pub(super) fn move_folder_to(
        &mut self,
        id: FolderId,
        target: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        if self.panel_busy() {
            return;
        }
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(folder) = u.vault.folder(id) else {
            return;
        };
        if folder.parent() == target
            || target.is_some_and(|t| t == id || u.vault.subfolders(id).contains(&t))
        {
            return;
        }
        let done = match target.and_then(|t| u.vault.folder(t)) {
            Some(t) => trf!("Carpeta movida a «{}»", "Folder moved to “{}”", t.name()),
            None => tr(
                "Carpeta movida al primer nivel",
                "Folder moved to the top level",
            )
            .to_string(),
        };
        if self.change_vault(done, |v| v.move_folder(id, target), cx)
            && let Some(t) = target
        {
            self.expand_folder(t, cx);
        }
    }

    // ---------- Carpetas ----------

    /// Despliega una carpeta y las que la contienen (las que estaban plegadas), animando
    /// su apertura.
    pub(super) fn expand_folder(&mut self, id: FolderId, cx: &mut Context<Self>) {
        let mut chain = vec![id];
        if let Screen::Unlocked(u) = &self.screen {
            chain.extend(ancestors(&u.vault, id));
        }
        for f in chain {
            if self.sidebar.collapsed_folders.remove(&f) {
                self.start_folder_anim(f, false, true, cx);
            }
        }
        self.remember_collapsed(cx);
    }

    /// Apunta en el baúl (cifradas, en memoria) las carpetas plegadas y lo guarda poco
    /// después. Bloquear o cerrar la app guarda lo que quede pendiente.
    fn remember_collapsed(&mut self, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if !u
            .vault
            .set_collapsed_folders(self.sidebar.collapsed_folders.iter().copied())
        {
            return;
        }
        u.collapsed_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COLLAPSED_SAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_collapsed(cx)).ok();
        }));
    }

    /// Guarda el baúl si quedan carpetas plegadas sin guardar.
    pub(super) fn save_collapsed(&mut self, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.collapsed_save.take().is_none() {
            return;
        }
        if let Err(e) = u.vault.save() {
            let e = i18n::vault_error(&e);
            u.status = trf!("Error al guardar: {e}", "Error saving: {e}").into();
            cx.notify();
        }
    }

    /// Cambia el ancho de la barra lateral mientras se arrastra su borde (`x`: dónde
    /// quedaría el borde, desde el de la barra).
    pub(super) fn resize_sidebar(&mut self, x: f32, window: &mut Window, cx: &mut Context<Self>) {
        let inset = if self.app_theme.is_glass() {
            2.0 * GLASS_INSET
        } else {
            0.0
        };
        let room = f32::from(window.viewport_size().width) - inset - MIN_EDITOR_WIDTH;
        let width = x
            .min(room)
            .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH)
            .round();
        if width != self.sidebar.width {
            self.sidebar.width = width;
            self.sync_glass(window);
            cx.notify();
        }
    }

    /// Guarda el ancho de la barra lateral si ha cambiado (al soltar el borde y al
    /// cerrar). Si no se puede, no pasa nada: la próxima vez sale el de antes.
    pub(super) fn save_sidebar_width(&mut self) {
        if self.sidebar.width == self.sidebar.saved_width {
            return;
        }
        let width = self.sidebar.width.round() as u16;
        if std::fs::write(width_path(self.vaults.dir()), width.to_string()).is_ok() {
            self.sidebar.saved_width = self.sidebar.width;
        }
    }

    /// Tirador invisible sobre el borde derecho de la barra lateral: se arrastra para
    /// cambiar su ancho y, con doble clic, vuelve al de por defecto.
    pub(super) fn render_sidebar_handle(&self, glass: bool, cx: &mut Context<Self>) -> AnyElement {
        // En Liquid Glass, en medio del hueco entre la barra y la nota; si no, sobre la
        // línea que las separa.
        let edge = if glass {
            GLASS_INSET + self.sidebar.width + GLASS_INSET / 2.0
        } else {
            self.sidebar.width
        };
        div()
            .id("sidebar-resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(edge - 4.0))
            .w(px(8.0))
            .cursor_col_resize()
            .on_drag(SidebarEdge, |edge, _, _, cx| cx.new(|_| edge.clone()))
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 {
                    this.sidebar.width = SIDEBAR_WIDTH;
                    this.save_sidebar_width();
                    this.sync_glass(window);
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// Abre o cierra una carpeta con un solo clic (igual que la papelera). Al abrirla la
    /// marca como carpeta activa para `⌘N`; al cerrarla limpia esa selección si era suya o
    /// de una de sus subcarpetas (que dejan de verse).
    fn toggle_folder(&mut self, id: FolderId, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        if u.renaming.as_ref().is_some_and(|r| r.folder == id) {
            return;
        }
        let hidden_selection = self
            .sidebar
            .selected_folder
            .is_some_and(|s| s == id || ancestors(&u.vault, s).contains(&id));
        let was_open = !self.sidebar.collapsed_folders.contains(&id);
        let now_open = if was_open {
            self.sidebar.collapsed_folders.insert(id);
            if hidden_selection {
                self.sidebar.selected_folder = None;
            }
            false
        } else {
            self.sidebar.collapsed_folders.remove(&id);
            self.sidebar.selected_folder = Some(id);
            true
        };
        self.start_folder_anim(id, was_open, now_open, cx);
        self.remember_collapsed(cx);
        cx.notify();
    }

    fn toggle_trash(&mut self, cx: &mut Context<Self>) {
        let was_open = self.sidebar.trash_open;
        let now = Instant::now();
        let current = self.trash_progress(was_open, now);
        self.sidebar.trash_open = !was_open;
        let target = if self.sidebar.trash_open { 1.0 } else { 0.0 };
        self.sidebar.trash_anim = Some(ToggleAnim::new(current, target, now));
        self.ensure_sidebar_anim_task(cx);
        cx.notify();
    }

    fn start_folder_anim(
        &mut self,
        id: FolderId,
        was_open: bool,
        now_open: bool,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let current = self.folder_progress(id, was_open, now);
        let target = if now_open { 1.0 } else { 0.0 };
        self.sidebar
            .folder_anims
            .insert(id, ToggleAnim::new(current, target, now));
        self.ensure_sidebar_anim_task(cx);
    }

    fn folder_progress(&self, id: FolderId, open: bool, now: Instant) -> f32 {
        match self.sidebar.folder_anims.get(&id) {
            Some(anim) => anim.progress(now),
            None if open => 1.0,
            None => 0.0,
        }
    }

    fn trash_progress(&self, open: bool, now: Instant) -> f32 {
        match self.sidebar.trash_anim {
            Some(anim) => anim.progress(now),
            None if open => 1.0,
            None => 0.0,
        }
    }

    fn ensure_sidebar_anim_task(&mut self, cx: &mut Context<Self>) {
        if self.sidebar._anim.is_some() {
            return;
        }
        self.sidebar._anim = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FOLDER_ANIM_TICK).await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        let now = Instant::now();
                        this.sidebar.folder_anims.retain(|_, a| !a.finished(now));
                        if this.sidebar.trash_anim.is_some_and(|a| a.finished(now)) {
                            this.sidebar.trash_anim = None;
                        }
                        cx.notify();
                        if this.sidebar.folder_anims.is_empty() && this.sidebar.trash_anim.is_none()
                        {
                            this.sidebar._anim = None;
                            false
                        } else {
                            true
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    /// Crea una carpeta en el primer nivel y deja su nombre listo para escribir.
    pub(super) fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.create_folder(None, window, cx);
    }

    /// Crea una subcarpeta dentro de `parent` y deja su nombre listo para escribir.
    fn new_subfolder(&mut self, parent: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        self.create_folder(Some(parent), window, cx);
    }

    fn create_folder(
        &mut self,
        parent: Option<FolderId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel_busy() {
            return;
        }
        // El nombre se escribe en el árbol, que no se ve mientras se busca.
        self.clear_filter(window, cx);
        let mut created = None;
        let done = if parent.is_some() {
            tr("Subcarpeta creada", "Subfolder created")
        } else {
            tr("Carpeta creada", "Folder created")
        };
        self.change_vault(
            done,
            |v| {
                created = Some(v.add_folder(tr("Nueva carpeta", "New folder").into(), parent)?);
                Ok(())
            },
            cx,
        );
        if let Some(id) = created {
            if let Some(p) = parent {
                self.expand_folder(p, cx);
            }
            self.sidebar.selected_folder = Some(id);
            self.start_rename(id, window, cx);
        }
    }

    fn start_rename(&mut self, id: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(name) = u.vault.folder(id).map(|f| f.name().to_string()) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let subs = vec![cx.subscribe_in(
            &input,
            window,
            move |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    this.finish_rename(id, true, window, cx)
                }
                _ => {}
            },
        )];
        input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        u.renaming = Some(Renaming {
            folder: id,
            input,
            _subs: subs,
        });
        cx.notify();
    }

    /// Termina de cambiar el nombre: lo guarda si `commit` y no está vacío.
    fn finish_rename(
        &mut self,
        id: FolderId,
        commit: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        // Enter y la pérdida de foco llegan los dos: solo cuenta el primero.
        if u.renaming.as_ref().is_none_or(|r| r.folder != id) {
            return;
        }
        let renaming = u.renaming.take().expect("comprobado arriba");
        let name = renaming.input.read(cx).value().trim().to_string();
        let unchanged = u.vault.folder(id).is_some_and(|f| f.name() == name);
        if commit && !name.is_empty() && !unchanged {
            self.change_vault(
                tr("Nombre cambiado", "Name changed"),
                |v| v.rename_folder(id, name),
                cx,
            );
        }
        cx.notify();
    }

    /// Elimina una carpeta con sus subcarpetas; sus notas van a la papelera.
    fn delete_folder(&mut self, id: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let (mut gone, count) = match &self.screen {
            Screen::Unlocked(u) => (u.vault.subfolders(id), notes_inside(&u.vault, id)),
            Screen::Locked(_) | Screen::Closing => return,
        };
        let folder = match gone.len() {
            0 => tr("Carpeta eliminada", "Folder deleted").to_string(),
            1 => tr(
                "Carpeta eliminada con su subcarpeta",
                "Folder deleted with its subfolder",
            )
            .to_string(),
            n => trf!(
                "Carpeta eliminada con sus {n} subcarpetas",
                "Folder deleted with its {n} subfolders"
            ),
        };
        let done = match count {
            0 => folder,
            1 => trf!(
                "{folder}; su nota está en la papelera",
                "{folder}; its note is in the trash"
            ),
            n => trf!(
                "{folder}; sus {n} notas están en la papelera",
                "{folder}; its {n} notes are in the trash"
            ),
        };
        gone.push(id);
        let mut removal = None;
        let deleted = self.change_vault(
            done.clone(),
            |v| {
                removal = Some(v.delete_folder(id)?);
                Ok(())
            },
            cx,
        );
        if deleted {
            for f in &gone {
                self.sidebar.collapsed_folders.remove(f);
                self.sidebar.folder_anims.remove(f);
            }
            if self
                .sidebar
                .selected_folder
                .is_some_and(|s| gone.contains(&s))
            {
                self.sidebar.selected_folder = None;
            }
            // Si se estaba cambiando el nombre de una de ellas, ya no hay nada que guardar.
            if let Screen::Unlocked(u) = &mut self.screen
                && u.renaming
                    .as_ref()
                    .is_some_and(|r| gone.contains(&r.folder))
            {
                u.renaming = None;
            }
            // Si la nota abierta estaba en la carpeta, ahora está en la papelera.
            let open = match &self.screen {
                Screen::Unlocked(u) => u
                    .editor
                    .as_ref()
                    .filter(|e| !e.trashed && u.vault.get(e.id).is_some_and(|n| n.in_trash()))
                    .map(|e| e.id),
                Screen::Locked(_) | Screen::Closing => None,
            };
            if open.is_some() {
                self.open_first(window, cx);
            }
            if let Some(removal) = removal {
                self.offer_undo(UndoAction::Folder { removal, open }, done, cx);
            }
        }
    }
    /// Abre la nota de abajo (`down`) o de arriba en la barra lateral, contando solo las
    /// que se ven (no las de carpetas plegadas ni las de la papelera cerrada).
    pub(super) fn step_note(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let order = self.visible_notes(u, cx);
        let current = u
            .editor
            .as_ref()
            .and_then(|e| order.iter().position(|&id| id == e.id));
        let next = match (current, down) {
            (Some(i), true) => order.get(i + 1),
            (Some(i), false) => i.checked_sub(1).and_then(|i| order.get(i)),
            (None, true) => order.first(),
            (None, false) => order.last(),
        };
        if let Some(&id) = next {
            self.open_result(id, window, cx);
        }
    }

    /// Abre una nota; si se está buscando en todas, busca también dentro de ella para
    /// resaltar dónde aparece (priorizando la frase completa si sale seguida; si solo
    /// coincidió un adjunto, no abre una búsqueda vacía dentro de la nota).
    fn open_result(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        self.open_note(id, window, cx);
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let text = u.filter.read(cx).value();
        let Some(query) = Query::new(&text) else {
            return;
        };
        let filter = u.filter.clone();
        let term = u
            .vault
            .get(id)
            .and_then(|note| query.in_note_term(note.title(), note.body()))
            .map(str::to_string);
        if let Some(term) = term {
            self.open_search(window, cx);
            if let Screen::Unlocked(u) = &self.screen
                && let Some(search) = &u.search
            {
                let input = search.input.clone();
                input.update(cx, |s, cx| s.set_value(term, window, cx));
                self.run_search(cx);
            }
        } else {
            self.close_search(window, cx);
        }
        // El foco vuelve a la búsqueda general, para seguir escribiendo o pasar de nota.
        filter.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Pone el foco en "Buscar en todas las notas" (desplegando la barra lateral).
    pub(super) fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.collapsed = false;
        if let Screen::Unlocked(u) = &self.screen {
            let filter = u.filter.clone();
            filter.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// Vacía la búsqueda general y vuelve el árbol.
    pub(super) fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &self.screen {
            let filter = u.filter.clone();
            if !filter.read(cx).value().is_empty() {
                filter.update(cx, |s, cx| s.set_value("", window, cx));
                cx.notify();
            }
        }
    }

    /// Las notas en el orden en que se ven en la barra lateral (el mismo que `render_tree`).
    fn visible_notes(&self, u: &Unlocked, cx: &App) -> Vec<NoteId> {
        if let Some(query) = filter_query(u, cx) {
            let (found, trashed) = search_notes(u, &query);
            return found.iter().chain(&trashed).map(|n| n.id()).collect();
        }
        let mut order = Vec::new();
        for folder in child_folders(&u.vault, None) {
            self.push_visible_notes(&u.vault, folder.id(), &mut order);
        }
        order.extend(
            sorted_notes(&u.vault, |n| !n.in_trash() && n.folder().is_none())
                .iter()
                .map(|n| n.id()),
        );
        if self.sidebar.trash_open {
            let mut trashed = sorted_notes(&u.vault, |n| n.in_trash());
            trashed.sort_by_key(|n| std::cmp::Reverse(n.deleted_at()));
            order.extend(trashed.iter().map(|n| n.id()));
        }
        order
    }

    /// Añade a `order` las notas que se ven de una carpeta desplegada: primero las de sus
    /// subcarpetas desplegadas y luego las suyas (el orden de `render_folder`).
    fn push_visible_notes(&self, vault: &Vault, id: FolderId, order: &mut Vec<NoteId>) {
        if self.sidebar.collapsed_folders.contains(&id) {
            return;
        }
        for sub in child_folders(vault, Some(id)) {
            self.push_visible_notes(vault, sub.id(), order);
        }
        order.extend(
            sorted_notes(vault, |n| !n.in_trash() && n.folder() == Some(id))
                .iter()
                .map(|n| n.id()),
        );
    }
    // ---------- Árbol de la barra lateral ----------

    /// Carpetas (desplegables, con sus subcarpetas y notas), luego las notas sueltas y al
    /// final la papelera.
    pub(super) fn render_tree(&self, u: &Unlocked, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = Instant::now();
        let mut rows = Vec::new();
        let mut next_ix = 0;
        for folder in child_folders(&u.vault, None) {
            rows.extend(self.render_folder(u, folder, &mut next_ix, now, cx));
        }
        for (nix, note) in sorted_notes(&u.vault, |n| !n.in_trash() && n.folder().is_none())
            .into_iter()
            .enumerate()
        {
            rows.push(self.render_note_row(
                u,
                note,
                ElementId::from(("loose-note", nix)),
                false,
                cx,
            ));
        }
        let mut trashed = sorted_notes(&u.vault, |n| n.in_trash());
        trashed.sort_by_key(|n| std::cmp::Reverse(n.deleted_at()));
        let trash_progress = self.trash_progress(self.sidebar.trash_open, now);
        rows.push(self.render_trash_row(trashed.len(), trash_progress, cx));
        if self.sidebar.trash_open || trash_progress > 0.0 {
            let count = trashed.len();
            let children: Vec<AnyElement> = trashed
                .into_iter()
                .enumerate()
                .map(|(nix, note)| {
                    self.render_note_row(u, note, ElementId::from(("trash-note", nix)), true, cx)
                })
                .collect();
            rows.push(self.render_collapsible_group(
                children,
                folder_body_height(count),
                trash_progress,
                tr("Papelera vacía", "Trash is empty"),
                Some(DropTarget::Trash),
                cx,
            ));
        }
        rows
    }

    /// La fila de una carpeta y, si está desplegada (o animándose), su contenido: sus
    /// subcarpetas (cada una igual, más adentro) y luego sus notas. `next_ix` numera las
    /// carpetas en el orden del árbol, contando también las de las plegadas, para que los
    /// identificadores de los elementos no cambien al plegar una.
    fn render_folder(
        &self,
        u: &Unlocked,
        folder: &Folder,
        next_ix: &mut usize,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let fix = *next_ix;
        *next_ix += 1;
        let id = folder.id();
        let open = !self.sidebar.collapsed_folders.contains(&id);
        let progress = self.folder_progress(id, open, now);
        let count = notes_inside(&u.vault, id);
        let mut rows = vec![self.render_folder_row(u, folder, fix, count, progress, cx)];
        if !(open || progress > 0.0) {
            *next_ix += u.vault.subfolders(id).len();
            return rows;
        }
        let subfolders = child_folders(&u.vault, Some(id));
        let notes = sorted_notes(&u.vault, |n| !n.in_trash() && n.folder() == Some(id));
        let mut children = Vec::new();
        for sub in subfolders {
            children.extend(self.render_folder(u, sub, next_ix, now, cx));
        }
        for (nix, note) in notes.into_iter().enumerate() {
            children.push(self.render_note_row(
                u,
                note,
                ElementId::from(("folder-note", fix * 100_000 + nix)),
                true,
                cx,
            ));
        }
        let full_h = self.folder_body_full_height(&u.vault, id, now);
        rows.push(self.render_collapsible_group(
            children,
            full_h,
            progress,
            tr("Sin notas", "No notes"),
            Some(DropTarget::Folder(id)),
            cx,
        ));
        rows
    }

    /// La carpeta y las que la contienen: soltar en ella una de estas no tiene sentido
    /// (una carpeta no puede ir dentro de sí misma ni de sus subcarpetas).
    fn folder_chain(&self, f: FolderId) -> Vec<FolderId> {
        let mut chain = vec![f];
        if let Screen::Unlocked(u) = &self.screen {
            chain.extend(ancestors(&u.vault, f));
        }
        chain
    }

    /// Alto del contenido de una carpeta desplegada del todo, con el de sus subcarpetas
    /// según lo desplegadas que estén ahora: sirve para animar su apertura sin saltos.
    fn folder_body_full_height(&self, vault: &Vault, id: FolderId, now: Instant) -> f32 {
        let notes = vault
            .notes()
            .iter()
            .filter(|n| !n.in_trash() && n.folder() == Some(id))
            .count();
        let mut rows: Vec<f32> = Vec::new();
        for sub in child_folders(vault, Some(id)) {
            rows.push(FOLDER_ROW_HEIGHT);
            let open = !self.sidebar.collapsed_folders.contains(&sub.id());
            let p = self.folder_progress(sub.id(), open, now);
            if open || p > 0.0 {
                rows.push(self.folder_body_full_height(vault, sub.id(), now) * p.clamp(0.0, 1.0));
            }
        }
        if rows.is_empty() {
            return folder_body_height(notes);
        }
        rows.extend(std::iter::repeat_n(NOTE_ROW_HEIGHT, notes));
        rows.iter().sum::<f32>() + (rows.len() - 1) as f32 * NOTE_ROW_GAP
    }

    /// Contenedor animado con línea guía vertical para lo que hay dentro de una carpeta o
    /// de la papelera. `full_h` es su alto desplegado del todo. En reposo
    /// (`progress >= 1.0`) deja la altura en automático.
    fn render_collapsible_group(
        &self,
        children: Vec<AnyElement>,
        full_h: f32,
        progress: f32,
        empty_label: &'static str,
        drop_target: Option<DropTarget>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let empty = children.is_empty();
        let p = progress.clamp(0.0, 1.0);
        let inner = div()
            .v_flex()
            .gap(px(NOTE_ROW_GAP))
            .ml(px(15.))
            .pl(px(10.))
            .border_l_1()
            .border_color(theme.border.opacity(0.85))
            .when(empty, |d| {
                d.child(
                    div()
                        .h(px(EMPTY_ROW_HEIGHT))
                        .flex()
                        .items_center()
                        .pl_2()
                        .rounded_md()
                        .text_xs()
                        .italic()
                        .text_color(theme.muted_foreground.opacity(0.8))
                        .when_some(drop_target, |d, target| {
                            let accent = theme.sidebar_accent.opacity(0.55);
                            d.drag_over::<DraggedNote>(move |s, _, _, _| s.bg(accent))
                                .on_drop(cx.listener(
                                    move |this, dragged: &DraggedNote, window, cx| {
                                        this.drop_note(dragged.id, target, window, cx)
                                    },
                                ))
                        })
                        .when_some(
                            match drop_target {
                                Some(DropTarget::Folder(f)) => Some(f),
                                _ => None,
                            },
                            |d, f| {
                                let accent = theme.sidebar_accent.opacity(0.55);
                                let chain = self.folder_chain(f);
                                d.drag_over::<DraggedFolder>(move |s, dragged, _, _| {
                                    if chain.contains(&dragged.id) {
                                        s
                                    } else {
                                        s.bg(accent)
                                    }
                                })
                                .on_drop(cx.listener(
                                    move |this, dragged: &DraggedFolder, _, cx| {
                                        this.move_folder_to(dragged.id, Some(f), cx)
                                    },
                                ))
                            },
                        )
                        .child(empty_label),
                )
            })
            .children(children);

        div()
            .when(p < 1.0, |d| {
                d.h(px(full_h * p)).overflow_hidden().opacity(p)
            })
            .child(inner)
            .into_any_element()
    }

    /// Resultados de buscar en todas las notas: las que coinciden y, aparte, las de la
    /// papelera.
    pub(super) fn render_results(
        &self,
        u: &Unlocked,
        query: &Query,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let (found, trashed) = search_notes(u, query);
        let total = found.len() + trashed.len();
        let mut rows = Vec::new();
        let summary = match total {
            0 => tr("Ninguna nota coincide", "No notes match").to_string(),
            1 => tr("1 nota", "1 note").to_string(),
            n => trf!("{n} notas", "{n} notes"),
        };
        rows.push(
            div()
                .px_3()
                .py_1()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(summary)
                .into_any_element(),
        );
        for (ix, note) in found.iter().chain(&trashed).enumerate() {
            rows.push(self.render_result_row(u, note, query, ix, cx));
        }
        rows
    }

    fn render_result_row(
        &self,
        u: &Unlocked,
        note: &Note,
        query: &Query,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = note.id();
        let open = u.editor.as_ref().is_some_and(|e| e.id == id);
        let title = if note.title().trim().is_empty() {
            tr("Sin título", "Untitled").to_string()
        } else {
            note.title().to_string()
        };
        let place = if note.in_trash() {
            Some(tr("En la papelera", "In the trash").to_string())
        } else {
            note.folder().map(|f| folder_path(&u.vault, f))
        };
        let snippet = query
            .snippet(note.body())
            .map(|s| styled_snippet(s, &theme));
        let attachment = query
            .matching_attachment(note.attachments().iter().map(|a| a.name()))
            .map(|s| styled_snippet(s, &theme));
        div()
            .id(("result", ix))
            .v_flex()
            .gap_0p5()
            .py_1p5()
            .px_3()
            .rounded_md()
            .when(open, |d| d.bg(theme.sidebar_accent))
            .hover(|s| s.bg(theme.sidebar_accent))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.sidebar.selected_folder = None;
                this.open_result(id, window, cx)
            }))
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .text_sm()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_color(if note.in_trash() {
                                theme.muted_foreground
                            } else {
                                theme.sidebar_foreground
                            })
                            .child(title),
                    )
                    // La carpeta (con las que la contienen) también se acorta, para que
                    // una ruta larga no deje sin sitio al título.
                    .children(place.map(|p| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!("· {p}"))
                    })),
            )
            .children(snippet.map(|text| {
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .line_clamp(2)
                    .child(text)
            }))
            .children(attachment.map(|text| {
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        div()
                            .flex_none()
                            .child(Icon::new(IconName::Paperclip).xsmall()),
                    )
                    .child(div().min_w_0().truncate().child(text))
            }))
            .into_any_element()
    }

    fn render_note_row(
        &self,
        u: &Unlocked,
        note: &Note,
        row_id: ElementId,
        nested: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = note.id();
        let editor = u.editor.as_ref().filter(|e| e.id == id);
        let active = editor.is_some();
        // El título en edición puede ir por delante de lo guardado.
        let title = match editor {
            Some(e) => e.doc.read(cx).title(),
            None => note.title().to_string(),
        };
        let (title, color) = if title.trim().is_empty() {
            (
                tr("Sin título", "Untitled").to_string(),
                theme.muted_foreground,
            )
        } else if note.in_trash() {
            (title, theme.muted_foreground)
        } else {
            (title, theme.sidebar_foreground)
        };
        let accent = theme.sidebar_accent;
        let hover_bg = if active { accent } else { accent.opacity(0.55) };
        let place = if note.in_trash() {
            DropTarget::Trash
        } else {
            match note.folder() {
                Some(f) => DropTarget::Folder(f),
                None => DropTarget::Loose,
            }
        };
        div()
            .id(row_id)
            .v_flex()
            .justify_center()
            .h(px(NOTE_ROW_HEIGHT))
            .pr_3()
            .when(nested, |d| d.pl_2p5())
            .when(!nested, |d| d.pl_3())
            .rounded_md()
            .text_sm()
            .text_color(color)
            .min_w_0()
            .when(active, |d| d.bg(accent))
            .hover(move |s| s.bg(hover_bg))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.sidebar.selected_folder = None;
                this.open_note(id, window, cx)
            }))
            // Arrastrar la nota; y soltar otra encima la lleva a donde está esta.
            .on_drag(
                DraggedNote {
                    id,
                    title: title.clone().into(),
                },
                |dragged, _, _, cx| {
                    cx.new(|_| DragPreview {
                        title: dragged.title.clone(),
                    })
                },
            )
            .drag_over::<DraggedNote>(move |s, _, _, _| s.bg(accent))
            .on_drop(cx.listener(move |this, dragged: &DraggedNote, window, cx| {
                this.drop_note(dragged.id, place, window, cx)
            }))
            // Una carpeta soltada encima va a donde está la nota (no a la papelera).
            .when(!note.in_trash(), |d| {
                let target = note.folder();
                let chain = target.map(|f| self.folder_chain(f)).unwrap_or_default();
                d.drag_over::<DraggedFolder>(move |s, dragged, _, _| {
                    if chain.contains(&dragged.id) {
                        s
                    } else {
                        s.bg(accent)
                    }
                })
                .on_drop(cx.listener(
                    move |this, dragged: &DraggedFolder, _, cx| {
                        this.move_folder_to(dragged.id, target, cx)
                    },
                ))
            })
            .child(
                div()
                    .h_flex()
                    .gap_1()
                    .items_center()
                    .min_w_0()
                    .when(note.pinned(), |d| {
                        d.child(
                            Icon::new(IconName::Pin)
                                .xsmall()
                                .text_color(theme.muted_foreground),
                        )
                    })
                    .child(div().truncate().child(title)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(crate::dates::relative(note.updated())),
            )
            .into_any_element()
    }

    /// Menú `⋯` de una carpeta: nueva nota, nueva subcarpeta, renombrar, mover y eliminar.
    fn render_folder_menu(
        &self,
        u: &Unlocked,
        folder: &Folder,
        fix: usize,
        danger: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = folder.id();
        // Destinos de «Mover a»: el primer nivel y las carpetas que no son ella ni están
        // dentro de ella.
        let parent = folder.parent();
        let inside = u.vault.subfolders(id);
        let targets: Vec<(FolderId, SharedString)> = folder_tree(&u.vault)
            .into_iter()
            .filter(|(f, _)| f.id() != id && !inside.contains(&f.id()))
            .map(|(f, depth)| (f.id(), indented(f.name(), depth)))
            .collect();
        let this = cx.entity().downgrade();
        icon_button(
            ("folder-menu", fix),
            IconName::Ellipsis,
            tr("Opciones de la carpeta", "Folder options"),
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
            let on = |f: fn(&mut NotesApp, FolderId, &mut Window, &mut Context<NotesApp>)| {
                let this = this.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| f(this, id, window, cx)).ok();
                }
            };
            let mut menu = menu
                .item(
                    PopupMenuItem::new(tr("Nueva nota aquí", "New note here"))
                        .icon(Icon::new(IconName::SquarePen))
                        .on_click(on(|this, id, window, cx| {
                            this.new_note(Some(id), window, cx)
                        })),
                )
                .item(
                    PopupMenuItem::new(tr("Nueva subcarpeta", "New subfolder"))
                        .icon(Icon::new(IconName::FolderPlus))
                        .on_click(on(Self::new_subfolder)),
                )
                .item(
                    PopupMenuItem::new(tr("Cambiar nombre", "Rename"))
                        .on_click(on(Self::start_rename)),
                );
            if parent.is_some() || !targets.is_empty() {
                let targets = targets.clone();
                let this = this.clone();
                menu = menu.submenu_with_icon(
                    Some(Icon::new(IconName::Folder)),
                    tr("Mover a", "Move to"),
                    window,
                    cx,
                    move |sub, _, _| {
                        let move_to = |target: Option<FolderId>| {
                            let this = this.clone();
                            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                this.update(cx, |this, cx| this.move_folder_to(id, target, cx))
                                    .ok();
                            }
                        };
                        let mut sub = sub.item(
                            PopupMenuItem::new(tr("Primer nivel", "Top level"))
                                .checked(parent.is_none())
                                .on_click(move_to(None)),
                        );
                        if !targets.is_empty() {
                            sub = sub.separator();
                        }
                        for (target, name) in &targets {
                            sub = sub.item(
                                PopupMenuItem::new(name.clone())
                                    .checked(parent == Some(*target))
                                    .on_click(move_to(Some(*target))),
                            );
                        }
                        sub
                    },
                );
            }
            menu.separator().item(
                PopupMenuItem::new(tr("Eliminar carpeta", "Delete folder"))
                    .icon(Icon::new(IconName::Trash).text_color(danger))
                    .danger()
                    .on_click(on(Self::delete_folder)),
            )
        })
        .into_any_element()
    }

    fn render_folder_row(
        &self,
        u: &Unlocked,
        folder: &Folder,
        fix: usize,
        count: usize,
        progress: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = folder.id();
        let open = !self.sidebar.collapsed_folders.contains(&id);
        let group: SharedString = format!("folder-{fix}").into();
        let renaming = u.renaming.as_ref().filter(|r| r.folder == id);
        let selected = self.sidebar.selected_folder == Some(id) && open;
        let name = match renaming {
            Some(r) => div()
                .flex_1()
                .child(Input::new(&r.input).small())
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                .child(folder.name().to_string())
                .into_any_element(),
        };
        let menu = self.render_folder_menu(u, folder, fix, theme.danger, cx);

        let accent = theme.sidebar_accent;
        let hover_bg = if selected {
            accent
        } else {
            accent.opacity(0.55)
        };
        let angle = radians(progress.clamp(0.0, 1.0) * FRAC_PI_2);
        let chain = self.folder_chain(id);
        div()
            .id(("folder", fix))
            .group(group.clone())
            .h_flex()
            .items_center()
            .gap_1p5()
            .h(px(FOLDER_ROW_HEIGHT))
            .pl_2()
            .pr_1()
            .rounded_md()
            .text_sm()
            .text_color(theme.sidebar_foreground)
            .when(selected, |d| d.bg(accent))
            .hover(move |s| s.bg(hover_bg))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_folder(id, cx)))
            .drag_over::<DraggedNote>(move |s, _, _, _| s.bg(accent))
            .on_drop(cx.listener(move |this, dragged: &DraggedNote, window, cx| {
                this.drop_note(dragged.id, DropTarget::Folder(id), window, cx)
            }))
            // Arrastrar la carpeta (con lo que tiene dentro) a otra o al hueco de la lista.
            .when(renaming.is_none(), |d| {
                d.on_drag(
                    DraggedFolder {
                        id,
                        name: folder.name().to_string().into(),
                    },
                    |dragged, _, _, cx| {
                        cx.new(|_| DragPreview {
                            title: dragged.name.clone(),
                        })
                    },
                )
            })
            .drag_over::<DraggedFolder>(move |s, dragged, _, _| {
                if chain.contains(&dragged.id) {
                    s
                } else {
                    s.bg(accent)
                }
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedFolder, _, cx| {
                this.move_folder_to(dragged.id, Some(id), cx)
            }))
            .when(renaming.is_some(), |d| {
                d.on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        this.finish_rename(id, false, window, cx);
                    }
                }))
            })
            .child(
                div()
                    .w(px(16.))
                    .h(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .small()
                            .rotate(angle)
                            .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                Icon::new(if open {
                    IconName::FolderOpen
                } else {
                    IconName::Folder
                })
                .small()
                .text_color(if selected {
                    theme.sidebar_foreground
                } else {
                    theme.muted_foreground
                }),
            )
            .child(name)
            .when(renaming.is_none(), |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .group_hover(group.clone(), |s| s.invisible())
                        .child(count.to_string()),
                )
                .child(
                    // El ⋯ solo se ve al pasar el ratón, pero es transparente y no invisible:
                    // así se puede pulsar también con el teclado o VoiceOver. Su clic no
                    // pliega la carpeta.
                    div()
                        .id(("folder-menu-wrap", fix))
                        .opacity(0.)
                        .group_hover(group, |s| s.opacity(1.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(menu),
                )
            })
            .into_any_element()
    }

    fn render_trash_row(&self, count: usize, progress: f32, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let danger = theme.danger;
        let this = cx.entity().downgrade();
        let menu = icon_button(
            "trash-menu",
            IconName::Ellipsis,
            tr("Opciones de la papelera", "Trash options"),
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let this = this.clone();
            menu.item(
                PopupMenuItem::new(tr("Vaciar papelera", "Empty trash"))
                    .icon(Icon::new(IconName::Trash).text_color(danger))
                    .danger()
                    .on_click(move |_, window, cx| {
                        this.update(cx, |this, cx| this.empty_trash(window, cx))
                            .ok();
                    }),
            )
        });
        let accent = theme.sidebar_accent;
        let hover_bg = accent.opacity(0.55);
        let angle = radians(progress.clamp(0.0, 1.0) * FRAC_PI_2);
        div()
            .id("trash-row")
            .group("trash-row")
            .drag_over::<DraggedNote>(move |s, _, _, _| s.bg(accent))
            .on_drop(cx.listener(|this, dragged: &DraggedNote, window, cx| {
                this.drop_note(dragged.id, DropTarget::Trash, window, cx)
            }))
            .h_flex()
            .items_center()
            .gap_1p5()
            .h(px(32.))
            .mt_2()
            .pl_2()
            .pr_1()
            .rounded_md()
            .text_sm()
            .text_color(theme.sidebar_foreground)
            .hover(move |s| s.bg(hover_bg))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.toggle_trash(cx)))
            .child(
                div()
                    .w(px(16.))
                    .h(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .small()
                            .rotate(angle)
                            .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                Icon::new(IconName::Trash)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(div().flex_1().child(tr("Papelera", "Trash")))
            .when(count > 0, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .group_hover("trash-row", |s| s.invisible())
                        .child(count.to_string()),
                )
                .child(
                    div()
                        .id("trash-menu-wrap")
                        .opacity(0.)
                        .group_hover("trash-row", |s| s.opacity(1.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(menu),
                )
            })
            .into_any_element()
    }
}

fn folder_body_height(note_count: usize) -> f32 {
    if note_count == 0 {
        EMPTY_ROW_HEIGHT
    } else {
        let n = note_count as f32;
        n * NOTE_ROW_HEIGHT + (n - 1.0) * NOTE_ROW_GAP
    }
}

/// Notas que cumplen `keep`: las fijadas primero y luego según el orden del baúl.
pub(super) fn sorted_notes(vault: &Vault, keep: impl Fn(&Note) -> bool) -> Vec<&Note> {
    let mut v: Vec<&Note> = vault.notes().iter().filter(|n| keep(n)).collect();
    match vault.sort_order() {
        SortOrder::Modified => {
            v.sort_by_key(|n| std::cmp::Reverse((n.pinned(), n.updated(), n.created(), n.id())))
        }
        SortOrder::Created => {
            v.sort_by_key(|n| std::cmp::Reverse((n.pinned(), n.created(), n.id())))
        }
        // De la A a la Z sin distinguir mayúsculas; las que no tienen título, al final.
        SortOrder::Title => v.sort_by_cached_key(|n| {
            (
                !n.pinned(),
                n.title().trim().is_empty(),
                n.title().to_lowercase(),
                n.id(),
            )
        }),
    }
    v
}

pub(super) fn sort_label(sort: SortOrder) -> &'static str {
    match sort {
        SortOrder::Modified => tr("Última modificación", "Last modified"),
        SortOrder::Created => tr("Fecha de creación", "Date created"),
        SortOrder::Title => tr("Título", "Title"),
    }
}
/// Lo que hay escrito en "Buscar en todas las notas", si hay algo.
pub(super) fn filter_query(u: &Unlocked, cx: &App) -> Option<Query> {
    Query::new(&u.filter.read(cx).value())
}

fn styled_snippet(
    Snippet {
        before,
        matched,
        after,
    }: Snippet,
    theme: &Theme,
) -> StyledText {
    let start = before.len();
    let end = start + matched.len();
    let highlight = HighlightStyle {
        color: Some(theme.foreground),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    };
    StyledText::new(format!("{before}{matched}{after}"))
        .with_highlights((start < end).then_some((start..end, highlight)))
}

/// Notas que coinciden con la búsqueda: las normales (según el orden del baúl,
/// priorizando las que contienen la frase entera seguida) y, aparte, las de la papelera
/// (la última eliminada primero).
pub(super) fn search_notes<'a>(u: &'a Unlocked, query: &Query) -> (Vec<&'a Note>, Vec<&'a Note>) {
    let hit = |n: &Note| {
        query.matches(
            n.title(),
            n.body(),
            n.attachments().iter().map(|a| a.name()),
        )
    };
    let exact = |n: &Note| {
        query.matches_full_phrase(
            n.title(),
            n.body(),
            n.attachments().iter().map(|a| a.name()),
        )
    };
    let mut found = sorted_notes(&u.vault, |n| !n.in_trash() && hit(n));
    found.sort_by_cached_key(|n| !exact(n));
    let mut trashed = sorted_notes(&u.vault, |n| n.in_trash() && hit(n));
    trashed.sort_by_cached_key(|n| (!exact(n), std::cmp::Reverse(n.deleted_at())));
    (found, trashed)
}

/// Las subcarpetas directas de `parent` (con `None`, las del primer nivel), por orden
/// alfabético.
pub(super) fn child_folders(vault: &Vault, parent: Option<FolderId>) -> Vec<&Folder> {
    let mut v: Vec<&Folder> = vault
        .folders()
        .iter()
        .filter(|f| f.parent() == parent)
        .collect();
    v.sort_by_cached_key(|f| f.name().to_lowercase());
    v
}

/// Todas las carpetas en el orden del árbol (cada una seguida de sus subcarpetas), con
/// su nivel: 0 en el primero.
pub(super) fn folder_tree(vault: &Vault) -> Vec<(&Folder, usize)> {
    let mut tree = Vec::new();
    let mut pending: Vec<(&Folder, usize)> = child_folders(vault, None)
        .into_iter()
        .rev()
        .map(|f| (f, 0))
        .collect();
    while let Some((folder, depth)) = pending.pop() {
        tree.push((folder, depth));
        pending.extend(
            child_folders(vault, Some(folder.id()))
                .into_iter()
                .rev()
                .map(|f| (f, depth + 1)),
        );
    }
    tree
}

/// Las carpetas que contienen a `id`, de la madre hacia arriba.
pub(super) fn ancestors(vault: &Vault, id: FolderId) -> Vec<FolderId> {
    let mut chain = Vec::new();
    let mut next = vault.folder(id).and_then(|f| f.parent());
    // El baúl no tiene ciclos (lo arregla al abrirse); el límite es por si acaso.
    while let Some(p) = next
        && chain.len() < vault.folders().len()
    {
        chain.push(p);
        next = vault.folder(p).and_then(|f| f.parent());
    }
    chain
}

/// Dónde está una carpeta: "Viajes › Japón".
pub(super) fn folder_path(vault: &Vault, id: FolderId) -> String {
    let names: Vec<&str> = ancestors(vault, id)
        .into_iter()
        .rev()
        .chain([id])
        .filter_map(|f| vault.folder(f).map(|f| f.name()))
        .collect();
    names.join(" › ")
}

/// Las notas que hay en una carpeta, contando las de sus subcarpetas (sin la papelera).
fn notes_inside(vault: &Vault, id: FolderId) -> usize {
    let mut folders = vault.subfolders(id);
    folders.push(id);
    vault
        .notes()
        .iter()
        .filter(|n| !n.in_trash() && n.folder().is_some_and(|f| folders.contains(&f)))
        .count()
}

/// El nombre de una carpeta sangrado según su nivel, para los menús «Mover a».
pub(super) fn indented(name: &str, depth: usize) -> SharedString {
    format!("{}{name}", "\u{2003}".repeat(depth)).into()
}

/// La nota más reciente que no está en la papelera.
pub(super) fn first_note(vault: &Vault) -> Option<NoteId> {
    sorted_notes(vault, |n| !n.in_trash())
        .first()
        .map(|n| n.id())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use notes_core::{KdfParams, Vault};

    use super::{
        EMPTY_ROW_HEIGHT, FOLDER_ANIM_DURATION, MAX_SIDEBAR_WIDTH, MIN_SIDEBAR_WIDTH, NOTE_ROW_GAP,
        NOTE_ROW_HEIGHT, SIDEBAR_WIDTH, ToggleAnim, ancestors, child_folders, folder_body_height,
        folder_path, folder_tree, indented, load_width, notes_inside, width_path,
    };

    #[test]
    fn sidebar_width_is_read_within_limits() {
        let dir = std::env::temp_dir().join(format!("notes-barra-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::fs::remove_file(width_path(&dir));
        assert_eq!(load_width(&dir), SIDEBAR_WIDTH);
        for (saved, expected) in [
            ("320", 320.0),
            ("50", MIN_SIDEBAR_WIDTH),
            ("9000", MAX_SIDEBAR_WIDTH),
            ("ancho", SIDEBAR_WIDTH),
            ("-5", SIDEBAR_WIDTH),
        ] {
            std::fs::write(width_path(&dir), saved).unwrap();
            assert_eq!(load_width(&dir), expected, "{saved}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folder_tree_orders_subfolders_under_their_parent() {
        let dir = std::env::temp_dir().join(format!("notes-arbol-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut v = Vault::create_with_params(
            dir.join("prueba.vault"),
            b"pw",
            KdfParams::with_costs(8, 1, 1).unwrap(),
        )
        .unwrap();
        let viajes = v.add_folder("Viajes".into(), None).unwrap();
        let recetas = v.add_folder("recetas".into(), None).unwrap();
        let japon = v.add_folder("Japón".into(), Some(viajes)).unwrap();
        let tokio = v.add_folder("Tokio".into(), Some(japon)).unwrap();
        let espana = v.add_folder("España".into(), Some(viajes)).unwrap();
        for (title, folder) in [("a", Some(viajes)), ("b", Some(tokio)), ("c", Some(tokio))] {
            let id = v.add(title.into(), String::new()).unwrap();
            v.move_note(id, folder).unwrap();
        }
        let trashed = v.add("d".into(), String::new()).unwrap();
        v.move_note(trashed, Some(japon)).unwrap();
        v.trash(trashed).unwrap();

        let roots: Vec<&str> = child_folders(&v, None).iter().map(|f| f.name()).collect();
        assert_eq!(roots, ["recetas", "Viajes"]);
        let tree: Vec<(&str, usize)> = folder_tree(&v)
            .into_iter()
            .map(|(f, depth)| (f.name(), depth))
            .collect();
        assert_eq!(
            tree,
            [
                ("recetas", 0),
                ("Viajes", 0),
                ("España", 1),
                ("Japón", 1),
                ("Tokio", 2)
            ]
        );
        assert_eq!(ancestors(&v, tokio), [japon, viajes]);
        assert!(ancestors(&v, recetas).is_empty());
        assert_eq!(folder_path(&v, tokio), "Viajes › Japón › Tokio");
        assert_eq!(folder_path(&v, espana), "Viajes › España");
        // Cuenta las de las subcarpetas, sin la papelera.
        assert_eq!(notes_inside(&v, viajes), 3);
        assert_eq!(notes_inside(&v, japon), 2);
        assert_eq!(notes_inside(&v, recetas), 0);
        assert_eq!(indented("Tokio", 2).as_ref(), "\u{2003}\u{2003}Tokio");
        drop(v);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn toggle_anim_eases_out_and_reverses_without_jumping() {
        let t0 = Instant::now();
        let opening = ToggleAnim::new(0.0, 1.0, t0);
        assert_eq!(opening.progress(t0), 0.0);
        assert!(!opening.finished(t0));

        let mid_t = t0 + FOLDER_ANIM_DURATION / 2;
        let mid = opening.progress(mid_t);
        // Ease-out cúbica a mitad de tiempo: 1 - 0.5^3 = 0.875.
        assert!((mid - 0.875).abs() < 1e-4);

        // Invertir a mitad de camino arranca desde `mid` y llega a `0.0`.
        let closing = ToggleAnim::new(mid, 0.0, mid_t);
        assert!((closing.progress(mid_t) - mid).abs() < 1e-4);
        assert_eq!(closing.progress(mid_t + FOLDER_ANIM_DURATION), 0.0);
        assert!(closing.finished(mid_t + FOLDER_ANIM_DURATION + Duration::from_millis(1)));
    }

    #[test]
    fn folder_body_height_matches_empty_and_multiple_notes() {
        assert_eq!(folder_body_height(0), EMPTY_ROW_HEIGHT);
        assert_eq!(folder_body_height(1), NOTE_ROW_HEIGHT);
        assert_eq!(
            folder_body_height(3),
            3.0 * NOTE_ROW_HEIGHT + 2.0 * NOTE_ROW_GAP
        );
    }
}

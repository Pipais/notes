//! Vista principal: pantalla de bloqueo y editor de notas.

mod about_panel;
mod attachments;
mod editor;
mod import_panel;
mod lock;
mod password;
mod quick_note;
mod share;
mod shortcuts_panel;
mod sidebar;
mod undo;
mod vault_panel;

use std::collections::{HashMap, HashSet};
#[cfg(any(target_os = "linux", test))]
use std::path::Path as FsPath;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{
    Backspace, Copy as CopyAction, Cut as CutAction, Input, InputState, Search,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{AttachmentId, FolderId, NoteId, SortOrder, Vault, Zeroizing};

use crate::appearance::{self, AppTheme, Appearance, settings_path, theme_path};
use crate::auto_lock;
use crate::clipboard::{self, Copied};
use crate::glass::{GlassMode, WindowGlass};
use crate::global_hotkey::GlobalHotkey;
use crate::hardening::Hardening;
use crate::i18n::{self, Language, Text, tr};
use crate::password_strength::{Level, Strength};
use crate::secure_input::SecureInput;
use crate::shortcuts::{Command, Shortcuts};
use crate::spellcheck::{self, IgnoredWords, SpellLang};
use crate::synthetic_input;
use crate::system_lock::{self, Clock};
use crate::trf;
use crate::updates::{self, CheckOutcome, UpdatePrefs, Version};
use crate::vaults::VaultDir;

use self::about_panel::AboutPanel;
use self::editor::{Editor, SearchBar};
use self::import_panel::ImportPanel;
use self::lock::Locked;
use self::password::PasswordForm;
use self::quick_note::QuickNote;
use self::share::SharePanel;
use self::shortcuts_panel::ShortcutsPanel;
use self::sidebar::{
    DraggedFolder, DraggedNote, DropTarget, Renaming, ToggleAnim, filter_query, sort_label,
};
use self::undo::PendingUndo;
use self::vault_panel::VaultPanel;

/// Espera tras la última pulsación antes de cifrar y guardar.
const SAVE_DELAY: Duration = Duration::from_millis(600);
const MIN_PASSWORD_CHARS: usize = 10;
/// Lo que lleva más de este tiempo en la papelera se borra del todo al abrir el baúl.
const TRASH_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Ancho de la barra lateral por defecto (se puede cambiar arrastrando su borde) y margen
/// de la cápsula flotante en Liquid Glass.
const SIDEBAR_WIDTH: f32 = 250.0;
const GLASS_INSET: f32 = 10.0;
/// Frecuencia con la que se comprueba si ya toca consultar actualizaciones (si están activas).
const UPDATE_POLL_INTERVAL: Duration = Duration::from_secs(60 * 60);

pub struct NotesApp {
    /// Carpeta de los baúles (ver vaults.rs).
    vaults: VaultDir,
    /// Nombre del baúl elegido en la pantalla de bloqueo, o del abierto.
    current: String,
    screen: Screen,
    /// Última tecla o clic; con un reloj que cuenta el tiempo dormido (ver system_lock.rs).
    last_activity: Clock,
    /// Avisos de seguridad (protecciones que no se pudieron aplicar).
    warnings: Vec<Text>,
    /// Barra lateral plegada. Se mantiene al bloquear y desbloquear.
    sidebar_collapsed: bool,
    /// Ancho de la barra lateral, y el último guardado en su archivo (ver sidebar.rs).
    sidebar_width: f32,
    saved_sidebar_width: f32,
    /// Barra minimalista de formato en la cabecera de la nota (oculta por defecto).
    format_bar_open: bool,
    /// Carpetas plegadas en la barra lateral (por defecto, todas desplegadas). Se guardan
    /// cifradas en el baúl abierto (ver `remember_collapsed`).
    collapsed_folders: HashSet<FolderId>,
    /// Carpeta seleccionada en la barra lateral: ahí se crean las notas nuevas. Sin
    /// ninguna, las notas nuevas quedan sueltas.
    selected_folder: Option<FolderId>,
    /// Papelera desplegada en la barra lateral.
    trash_open: bool,
    /// Animaciones activas de despliegue/plegado de carpetas y papelera (vacías en reposo).
    folder_anims: HashMap<FolderId, ToggleAnim>,
    trash_anim: Option<ToggleAnim>,
    _sidebar_anim: Option<Task<()>>,
    /// Modo claro, oscuro o el del sistema.
    appearance: Appearance,
    /// Tema visual (Clásico, Liquid Glass, Papel).
    app_theme: AppTheme,
    /// Idioma activo del corrector ortográfico en proceso (ver spellcheck.rs).
    spell_lang: SpellLang,
    /// Vistas nativas de vidrio líquido en macOS (ver glass.rs).
    glass: WindowGlass,
    /// Preferencia y caché de comprobación de nuevas versiones (apagada por defecto).
    updates: UpdatePrefs,
    /// Versión nueva detectada para mostrar el aviso hasta que se descarte.
    available_update: Option<Version>,
    /// Si hay una consulta a GitHub en curso.
    checking_updates: bool,
    /// Panel «Acerca de notes», abierto desde Ajustes o el menú de la app (ver
    /// about_panel.rs). Puede estar abierto también en la pantalla de bloqueo.
    about: Option<AboutPanel>,
    /// Archivo `.vault` recibido desde el sistema (p. ej. doble clic en el Finder), a la
    /// espera de confirmar o bloquear el baúl abierto.
    pending_vault_open: Option<PendingVaultOpen>,
    _open_vaults: Task<()>,
    _auto_lock: Task<()>,
    _system_lock: Task<()>,
    _update_poll: Task<()>,
    /// Atajos de teclado (ver shortcuts.rs).
    shortcuts: Shortcuts,
    _shortcut_interceptor: Subscription,
    _appearance_changed: Subscription,
    /// Entrada segura mientras la ventana está delante (ver secure_input.rs).
    secure_input: SecureInput,
    /// Si la ventana principal o la de la nota rápida están delante (entrada segura).
    main_active: bool,
    quick_note_active: bool,
    /// Ventana de la nota rápida abierta, y si hay que abrirla al desbloquear (ver
    /// quick_note.rs).
    quick_note: Option<(AnyWindowHandle, Entity<QuickNote>)>,
    pending_quick_note: bool,
    /// Atajo de la nota rápida en todo el sistema, y por qué no se pudo registrar.
    global_hotkey: GlobalHotkey,
    hotkey_problem: Option<SharedString>,
    _global_hotkey_events: Task<()>,
    _activation_changed: Subscription,
    /// Lo último copiado desde la app y la tarea que lo borrará (ver clipboard.rs).
    copied: Option<Copied>,
    _clipboard_clear: Option<Task<()>>,
    _on_app_quit: Subscription,
}

/// Petición pendiente de abrir un archivo `.vault` desde el Finder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PendingVaultOpen {
    /// Ya está dentro de la carpeta de baúles: se selecciona sin duplicarlo.
    Existing(String),
    /// Archivo externo: requiere confirmación explícita antes de copiarlo (cifrado).
    External(PathBuf),
}

impl PendingVaultOpen {
    pub(super) fn label(&self) -> String {
        match self {
            Self::Existing(name) => sanitize_display(name),
            Self::External(path) => path
                .file_name()
                .map(|n| sanitize_display(&n.to_string_lossy()))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "baul.vault".into()),
        }
    }
}

enum Screen {
    Locked(Box<Locked>),
    Unlocked(Box<Unlocked>),
    /// La app está cerrándose: el baúl ya se ha guardado y borrado de memoria.
    Closing,
}
/// Paneles mutuamente excluyentes que ocupan el hueco principal en lugar del editor.
/// «Acerca de notes» vive en `NotesApp.about` porque también se abre con el baúl bloqueado.
enum Panel {
    Password(PasswordForm),
    Shortcuts(ShortcutsPanel),
    Vault(VaultPanel),
    Import(ImportPanel),
    Share(SharePanel),
    Viewer {
        note: NoteId,
        attachment: AttachmentId,
    },
}

impl Panel {
    /// Hay un Argon2 en marcha (cambiar contraseña o compartir cifrado). Mientras tanto no
    /// se puede cambiar de panel ni de nota; bloquear el baúl siempre funciona al instante.
    fn is_busy(&self) -> bool {
        match self {
            Self::Password(f) => f.busy,
            Self::Share(p) => p.busy,
            Self::Shortcuts(_) | Self::Vault(_) | Self::Import(_) | Self::Viewer { .. } => false,
        }
    }
}

struct Unlocked {
    vault: Vault,
    editor: Option<Editor>,
    status: SharedString,
    /// Aviso temporal en la barra de estado al pasar el ratón sobre un enlace seguro.
    hovered_link: Option<SharedString>,
    pending_save: Option<Task<()>>,
    /// Panel abierto en lugar del editor (formularios, ajustes, resumen o visor).
    panel: Option<Panel>,
    /// Búsqueda dentro de la nota abierta, si está activa.
    search: Option<SearchBar>,
    /// Carpeta a la que se le está cambiando el nombre.
    renaming: Option<Renaming>,
    /// Buscar en todas las notas: con texto, la barra lateral enseña los resultados en
    /// lugar del árbol (ver note_search.rs).
    filter: Entity<InputState>,
    _filter_subs: Vec<Subscription>,
    /// Palabras ignoradas por el corrector en esta sesión (solo en memoria; se borran al
    /// bloquear o cerrar el baúl).
    ignored_words: Arc<IgnoredWords>,
    /// Lo último eliminado, mientras se puede deshacer (ver undo.rs).
    undo: Option<PendingUndo>,
    /// Guardado pendiente de las carpetas plegadas (ver `remember_collapsed`).
    collapsed_save: Option<Task<()>>,
}

impl Unlocked {
    fn password_form(&self) -> Option<&PasswordForm> {
        match &self.panel {
            Some(Panel::Password(f)) => Some(f),
            _ => None,
        }
    }

    fn password_form_mut(&mut self) -> Option<&mut PasswordForm> {
        match &mut self.panel {
            Some(Panel::Password(f)) => Some(f),
            _ => None,
        }
    }

    fn shortcuts_panel_mut(&mut self) -> Option<&mut ShortcutsPanel> {
        match &mut self.panel {
            Some(Panel::Shortcuts(p)) => Some(p),
            _ => None,
        }
    }

    fn vault_panel(&self) -> Option<&VaultPanel> {
        match &self.panel {
            Some(Panel::Vault(p)) => Some(p),
            _ => None,
        }
    }

    fn vault_panel_mut(&mut self) -> Option<&mut VaultPanel> {
        match &mut self.panel {
            Some(Panel::Vault(p)) => Some(p),
            _ => None,
        }
    }

    fn share_panel(&self) -> Option<&SharePanel> {
        match &self.panel {
            Some(Panel::Share(p)) => Some(p),
            _ => None,
        }
    }

    fn share_panel_mut(&mut self) -> Option<&mut SharePanel> {
        match &mut self.panel {
            Some(Panel::Share(p)) => Some(p),
            _ => None,
        }
    }
}

impl NotesApp {
    pub fn new(
        vaults: VaultDir,
        hardening: Hardening,
        open_vaults_rx: async_channel::Receiver<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut warnings = hardening.warnings;
        // Con el baúl abierto, ignorar teclas y clics sintéticos (ver synthetic_input.rs).
        if let Some(warning) = synthetic_input::install(window) {
            warnings.push(warning);
        }
        if let Err(e) = crate::capture::exclude_from_capture(window) {
            warnings.push(Text::after(
                "La ventana puede aparecer en capturas: ",
                "The window may appear in screen captures: ",
                &e,
            ));
        }
        let secure_input = SecureInput::new(window);
        if let Some(warning) = secure_input.initial_warning() {
            warnings.push(warning);
        }

        // Al cerrar la ventana o salir de la app (⌘Q, menú, Dock o cierre de sesión),
        // guardar lo pendiente, borrar el portapapeles y soltar el baúl de memoria.
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |this, cx| this.prepare_to_quit(cx));
            }
            true
        });
        // `notes → Acerca de notes` en el menú de macOS. Se registra en la app y no en la
        // vista porque GPUI solo manda las acciones del menú a la ventana activa; y se abre
        // con `defer` porque la acción puede llegar mientras la ventana está ocupada
        // repartiéndola, y entonces no se podría actualizar.
        let this = cx.entity().downgrade();
        let handle = window.window_handle();
        App::on_action(cx, move |_: &crate::About, cx| {
            let this = this.clone();
            cx.defer(move |cx| {
                handle
                    .update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| this.open_about(window, cx)).ok();
                    })
                    .ok();
            });
        });
        let on_app_quit = cx.on_app_quit(|this, cx| {
            this.prepare_to_quit(cx);
            async {}
        });

        // Bloquear en cuanto el equipo se suspende, se bloquea la pantalla o se cambia de
        // usuario (ver system_lock.rs).
        let events = system_lock::watch();
        let system_lock = cx.spawn_in(window, async move |this, cx| {
            while let Ok(reason) = events.recv().await {
                let alive =
                    this.update_in(cx, |this, window, cx| this.lock_because(reason, window, cx));
                // El baúl ya está guardado y cerrado: en Linux, esto deja suspender.
                system_lock::lock_handled();
                if alive.is_err() {
                    break;
                }
            }
        });

        // Los atajos se atienden antes que los campos de texto, para que funcionen también
        // mientras se escribe (ver shortcuts.rs).
        let shortcuts = Shortcuts::load(&Shortcuts::path(vaults.dir()));
        let this = cx.entity().downgrade();
        let main_window = window.window_handle();
        let shortcut_interceptor = cx.intercept_keystrokes(move |event, window, cx| {
            // En la nota rápida no: ⌘N o ⌘V actuarían sobre la ventana principal.
            if window.window_handle() != main_window {
                return;
            }
            let handled = this.upgrade().is_some_and(|this| {
                this.update(cx, |this, cx| {
                    this.handle_keystroke(&event.keystroke, window, cx)
                })
            });
            if handled {
                cx.stop_propagation();
            }
        });

        // Nota rápida desde cualquier app (ver global_hotkey.rs y quick_note.rs).
        let (hotkey_tx, hotkey_rx) = async_channel::bounded(1);
        let mut global_hotkey = GlobalHotkey::new(hotkey_tx);
        let hotkey_problem = global_hotkey
            .set(shortcuts.get(Command::QuickNote))
            .err()
            .map(SharedString::from);
        let global_hotkey_events = cx.spawn_in(window, async move |this, cx| {
            while hotkey_rx.recv().await.is_ok() {
                let alive =
                    this.update_in(cx, |this, window, cx| this.quick_note_requested(window, cx));
                if alive.is_err() {
                    break;
                }
            }
        });

        let auto_lock = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    // Avisar si otro programa ha intentado teclear o pulsar en la app.
                    let ignored = synthetic_input::take_ignored();
                    if ignored > 0
                        && let Screen::Unlocked(u) = &mut this.screen
                    {
                        u.status = trf!(
                            "Se han ignorado {ignored} pulsaciones o clics que no venían de tu \
                             teclado o tu ratón",
                            "Ignored {ignored} key presses or clicks that did not come from your \
                             keyboard or mouse"
                        )
                        .into();
                        cx.notify();
                    }
                    // El tiempo lo guarda cada baúl (ver auto_lock.rs).
                    if let Screen::Unlocked(u) = &this.screen
                        && auto_lock::after(u.vault.auto_lock_secs())
                            .is_some_and(|limit| this.last_activity.elapsed() >= limit)
                    {
                        this.lock(window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let appearance = Appearance::load(&settings_path(vaults.dir()));
        let app_theme = AppTheme::load(&theme_path(vaults.dir()));
        let spell_lang = SpellLang::load(&spellcheck::settings_path(vaults.dir()));
        let sidebar_width = sidebar::load_width(vaults.dir());
        appearance::apply(appearance, app_theme, window, cx);
        // Con "Sistema", seguir al sistema también si cambia con la app abierta.
        let appearance_changed = cx.observe_window_appearance(window, |this, window, cx| {
            if this.appearance == Appearance::System {
                appearance::apply(Appearance::System, this.app_theme, window, cx);
                cx.notify();
            }
        });

        // Comprobación opcional de nuevas versiones (apagada por defecto; ver updates.rs).
        let updates = UpdatePrefs::load(&updates::settings_path(vaults.dir()));
        let available_update = updates.cached_update(Version::current());
        if updates.is_due(updates::unix_now()) {
            cx.defer_in(window, |this, window, cx| {
                this.start_update_check(false, window, cx)
            });
        }
        let update_poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(UPDATE_POLL_INTERVAL).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if this.updates.is_due(updates::unix_now()) {
                        this.start_update_check(false, window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        // Entrada segura solo mientras la ventana está delante: en segundo plano estropearía
        // las apps que escuchan el teclado en todo el sistema.
        let activation_changed = cx.observe_window_activation(window, |this, window, cx| {
            this.update_secure_input(window, cx);
        });
        cx.defer_in(window, |this, window, cx| {
            this.update_secure_input(window, cx)
        });

        // Archivos `.vault` abiertos desde el sistema (doble clic en el Finder).
        let open_vaults = cx.spawn_in(window, async move |this, cx| {
            while let Ok(path) = open_vaults_rx.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.open_external_vault(path, window, cx)
                });
                if alive.is_err() {
                    break;
                }
            }
        });

        let current = vaults.initial();
        let current_path = vaults.path(&current);
        let creating = !current_path.exists();
        let screen = Screen::Locked(Self::locked_screen(
            creating,
            vaults.list(),
            (!creating).then_some(current_path.as_path()),
            None,
            window,
            cx,
        ));
        let mut app = Self {
            vaults,
            current,
            screen,
            last_activity: Clock::now(),
            warnings,
            sidebar_collapsed: false,
            sidebar_width,
            saved_sidebar_width: sidebar_width,
            format_bar_open: false,
            collapsed_folders: HashSet::new(),
            selected_folder: None,
            trash_open: false,
            folder_anims: HashMap::new(),
            trash_anim: None,
            _sidebar_anim: None,
            appearance,
            app_theme,
            spell_lang,
            glass: WindowGlass::new(),
            updates,
            available_update,
            checking_updates: false,
            about: None,
            pending_vault_open: None,
            _open_vaults: open_vaults,
            _auto_lock: auto_lock,
            _system_lock: system_lock,
            _update_poll: update_poll,
            shortcuts,
            _shortcut_interceptor: shortcut_interceptor,
            _appearance_changed: appearance_changed,
            secure_input,
            main_active: false,
            quick_note_active: false,
            quick_note: None,
            pending_quick_note: false,
            global_hotkey,
            hotkey_problem,
            _global_hotkey_events: global_hotkey_events,
            _activation_changed: activation_changed,
            copied: None,
            _clipboard_clear: None,
            _on_app_quit: on_app_quit,
        };
        app.sync_glass(window);
        app
    }

    /// Guarda lo pendiente, borra el portapapeles si sigue intacto, desactiva la entrada
    /// segura y borra el baúl de memoria antes de cerrar el proceso. Idempotente: puede
    /// ejecutarse al cerrar la ventana y de nuevo en `on_app_quit`.
    fn prepare_to_quit(&mut self, cx: &mut Context<Self>) {
        self.close_quick_note(cx);
        self.flush(cx);
        self.save_collapsed(cx);
        self.save_sidebar_width();
        self.finish_undo();
        self.clear_clipboard();
        let _ = self.secure_input.set(false);
        synthetic_input::set_vault_open(false);
        self.pending_vault_open = None;
        self.screen = Screen::Closing;
    }
    fn set_appearance(
        &mut self,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance = appearance;
        appearance::apply(self.appearance, self.app_theme, window, cx);
        if let Err(e) = appearance.save(&settings_path(self.vaults.dir()))
            && let Screen::Unlocked(u) = &mut self.screen
        {
            u.status = trf!(
                "No se pudo guardar la apariencia: {e}",
                "Could not save the appearance: {e}"
            )
            .into();
        }
        cx.notify();
    }

    fn set_app_theme(&mut self, app_theme: AppTheme, window: &mut Window, cx: &mut Context<Self>) {
        self.app_theme = app_theme;
        appearance::apply(self.appearance, self.app_theme, window, cx);
        self.sync_glass(window);
        if let Err(e) = app_theme.save(&theme_path(self.vaults.dir()))
            && let Screen::Unlocked(u) = &mut self.screen
        {
            u.status = trf!(
                "No se pudo guardar el tema: {e}",
                "Could not save the theme: {e}"
            )
            .into();
        }
        cx.notify();
    }

    /// Cambia el idioma de la interfaz al momento: los textos, el menú de la app en macOS
    /// y lo que se ve en los campos vacíos que ya existen.
    pub(super) fn set_language(
        &mut self,
        language: Language,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        i18n::set(language);
        let saved = language.save(&i18n::settings_path(self.vaults.dir()));
        crate::set_menus(cx);
        let error: Option<SharedString> = saved.err().map(|e| {
            trf!(
                "No se pudo guardar el idioma: {e}",
                "Could not save the language: {e}"
            )
            .into()
        });
        match &mut self.screen {
            Screen::Unlocked(u) => {
                u.filter.update(cx, |s, cx| {
                    s.set_placeholder(lock::filter_placeholder(), window, cx)
                });
                u.status = error.unwrap_or_default();
            }
            Screen::Locked(l) => {
                let creating = l.creating;
                l.name.update(cx, |s, cx| {
                    s.set_placeholder(tr("Nombre del baúl", "Vault name"), window, cx)
                });
                l.password.update(cx, |s, cx| {
                    s.set_placeholder(lock::password_placeholder(creating), window, cx)
                });
                l.confirm.update(cx, |s, cx| {
                    s.set_placeholder(
                        tr("Repite la contraseña", "Repeat the password"),
                        window,
                        cx,
                    )
                });
                if error.is_some() {
                    l.error = error;
                }
            }
            Screen::Closing => {}
        }
        // Repintar ya (también la nota rápida), sin esperar a otro evento.
        window.refresh();
        cx.refresh_windows();
        cx.notify();
    }

    fn set_spell_lang(&mut self, spell_lang: SpellLang, cx: &mut Context<Self>) {
        self.spell_lang = spell_lang;
        if let Err(e) = spell_lang.save(&spellcheck::settings_path(self.vaults.dir()))
            && let Screen::Unlocked(u) = &mut self.screen
        {
            u.status = trf!(
                "No se pudo guardar la ortografía: {e}",
                "Could not save the spelling setting: {e}"
            )
            .into();
        }
        if let Screen::Unlocked(u) = &self.screen
            && let Some(editor) = &u.editor
        {
            editor
                .doc
                .update(cx, |d, cx| d.set_spell_lang(spell_lang, cx));
        }
        cx.notify();
    }

    /// Mantiene las vistas de vidrio líquido de macOS alineadas con la pantalla actual.
    fn sync_glass(&mut self, window: &Window) {
        let mode = if !self.app_theme.is_glass() {
            GlassMode::Off
        } else {
            match &self.screen {
                Screen::Locked(_) => GlassMode::FullWindow,
                Screen::Unlocked(_) if self.sidebar_collapsed => GlassMode::FullWindow,
                Screen::Unlocked(_) => GlassMode::WithSidebar {
                    sidebar_width: f64::from(self.sidebar_width),
                    inset: f64::from(GLASS_INSET),
                },
                Screen::Closing => GlassMode::Off,
            }
        };
        self.glass.sync(window, mode);
    }

    /// Activa o desactiva la comprobación automática diaria de actualizaciones.
    fn toggle_update_checks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.updates.enabled {
            self.updates = UpdatePrefs::default();
            self.available_update = None;
            if let Err(e) = self
                .updates
                .save(&updates::settings_path(self.vaults.dir()))
            {
                if let Screen::Unlocked(u) = &mut self.screen {
                    u.status = trf!(
                        "No se pudo guardar la preferencia: {e}",
                        "Could not save the setting: {e}"
                    )
                    .into();
                }
            } else if let Screen::Unlocked(u) = &mut self.screen {
                u.status = tr(
                    "Búsqueda automática de actualizaciones desactivada",
                    "Automatic update checks turned off",
                )
                .into();
            }
            cx.notify();
        } else {
            self.updates.enabled = true;
            if let Err(e) = self
                .updates
                .save(&updates::settings_path(self.vaults.dir()))
                && let Screen::Unlocked(u) = &mut self.screen
            {
                u.status = trf!(
                    "No se pudo guardar la preferencia: {e}",
                    "Could not save the setting: {e}"
                )
                .into();
            }
            self.start_update_check(true, window, cx);
        }
    }

    /// Lanza en segundo plano la consulta HTTPS a GitHub Releases.
    fn start_update_check(&mut self, manual: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.checking_updates {
            return;
        }
        self.checking_updates = true;
        if manual && let Screen::Unlocked(u) = &mut self.screen {
            u.status = tr(
                "Comprobando si hay una versión nueva…",
                "Checking for a new version…",
            )
            .into();
        }
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { updates::check_now() })
                .await;
            this.update(cx, |this, cx| this.finish_update_check(manual, result, cx))
                .ok();
        })
        .detach();
    }

    fn finish_update_check(
        &mut self,
        manual: bool,
        result: Result<CheckOutcome, String>,
        cx: &mut Context<Self>,
    ) {
        self.checking_updates = false;
        match result {
            Ok(CheckOutcome::NewVersion(version)) => {
                self.available_update = Some(version);
                if self.updates.enabled {
                    self.updates.checked_at = Some(updates::unix_now());
                    self.updates.latest = Some(version);
                    let _ = self
                        .updates
                        .save(&updates::settings_path(self.vaults.dir()));
                }
                if manual && let Screen::Unlocked(u) = &mut self.screen {
                    u.status = trf!(
                        "Hay una versión nueva ({version})",
                        "A new version is available ({version})"
                    )
                    .into();
                }
            }
            Ok(CheckOutcome::UpToDate) => {
                self.available_update = None;
                if self.updates.enabled {
                    self.updates.checked_at = Some(updates::unix_now());
                    self.updates.latest = Some(Version::current());
                    let _ = self
                        .updates
                        .save(&updates::settings_path(self.vaults.dir()));
                }
                if manual && let Screen::Unlocked(u) = &mut self.screen {
                    let current = Version::current();
                    u.status = trf!(
                        "Estás al día (v{current})",
                        "You are up to date (v{current})"
                    )
                    .into();
                }
            }
            Err(msg) => {
                if manual && let Screen::Unlocked(u) = &mut self.screen {
                    u.status = msg.into();
                }
            }
        }
        cx.notify();
    }

    fn dismiss_update_banner(&mut self, cx: &mut Context<Self>) {
        self.available_update = None;
        cx.notify();
    }

    /// Cambia el tiempo de autobloqueo de este baúl y lo guarda dentro, cifrado.
    fn set_auto_lock(&mut self, secs: Option<u32>, cx: &mut Context<Self>) {
        self.last_activity = Clock::now();
        let choice = auto_lock::label(secs).to_lowercase();
        let done = trf!("Autobloqueo: {choice}", "Auto-lock: {choice}");
        self.change_vault(
            done,
            |vault| {
                vault.set_auto_lock_secs(secs);
                Ok(())
            },
            cx,
        );
    }
    // ---------- Paneles ----------

    /// Si hay algún panel abierto ocupando el lugar del editor (incluido «Acerca de notes»).
    fn has_blocking_panel(&self) -> bool {
        self.about.is_some() || matches!(&self.screen, Screen::Unlocked(u) if u.panel.is_some())
    }

    /// Si hay una operación lenta (Argon2) en curso en el panel activo.
    fn panel_busy(&self) -> bool {
        matches!(&self.screen, Screen::Unlocked(u) if u.panel.as_ref().is_some_and(Panel::is_busy))
    }

    /// Cierra el panel activo de `Unlocked` (si hay) sin tocar la búsqueda de la nota.
    /// Si se estaba en el panel de atajos, vuelve a registrar el atajo global por si
    /// quedó pausado al grabar uno.
    fn dismiss_unlocked_panel(&mut self) {
        let was_shortcuts = match &mut self.screen {
            Screen::Unlocked(u) => matches!(u.panel.take(), Some(Panel::Shortcuts(_))),
            _ => false,
        };
        if was_shortcuts {
            self.sync_global_hotkey();
        }
    }

    /// Abre un panel en `Unlocked`, cerrando «Acerca de notes», cualquier panel anterior y
    /// la barra de búsqueda de la nota.
    fn open_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.about = None;
        self.dismiss_unlocked_panel();
        if let Screen::Unlocked(u) = &mut self.screen {
            u.search = None;
            u.panel = Some(panel);
        }
        cx.notify();
    }

    /// Cierra el panel activo de `Unlocked` (salvo que esté ocupado con Argon2) y devuelve
    /// el foco al editor de la nota abierta.
    fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel_busy() {
            return;
        }
        self.dismiss_unlocked_panel();
        if let Screen::Unlocked(u) = &self.screen
            && let Some(editor) = &u.editor
        {
            editor.doc.update(cx, |d, cx| d.focus(window, cx));
        }
        cx.notify();
    }

    /// Carpeta donde se propone guardar lo que se comparte o exporta: Documentos, o la de inicio.
    fn export_dir() -> PathBuf {
        #[cfg(target_os = "linux")]
        {
            resolve_linux_export_dir(
                std::env::var_os("XDG_DOCUMENTS_DIR").as_deref(),
                std::env::var_os("XDG_CONFIG_HOME").as_deref(),
                std::env::var_os("HOME").as_deref(),
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from)
                .unwrap_or_default();
            let documents = home.join("Documents");
            if documents.is_dir() { documents } else { home }
        }
    }
    // ---------- Portapapeles ----------

    /// Copia (o corta) lo seleccionado en el campo con el foco con las protecciones de
    /// `clipboard.rs`, en lugar de dejar que el campo lo escriba en el portapapeles sin más.
    fn copy_selection(&mut self, cut: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Siempre se intercepta: nada de la app llega al portapapeles por otro camino.
        cx.stop_propagation();
        let Some(text) = self.focused_selection(window, cx) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        if self.copy_protected(&text, cx) && cut {
            // Borrar la selección como lo haría el propio campo.
            window.dispatch_action(Box::new(Backspace), cx);
        }
    }

    /// Copia `text` con las protecciones de `clipboard.rs` (también desde la nota rápida)
    /// y programa su borrado. Devuelve si se copió.
    fn copy_protected(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Screen::Unlocked(u) = &mut self.screen else {
            return false;
        };
        let Some(copied) = clipboard::copy(text) else {
            u.status = tr("No se pudo copiar", "Could not copy").into();
            cx.notify();
            return false;
        };
        let secs = clipboard::CLEAR_AFTER.as_secs();
        u.status = trf!(
            "Copiado. Se borrará del portapapeles en {secs} segundos",
            "Copied. It will be cleared from the clipboard in {secs} seconds"
        )
        .into();
        self.copied = Some(copied);
        // Reemplazar la tarea anterior la cancela: cuenta desde la última copia.
        self._clipboard_clear = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(clipboard::CLEAR_AFTER).await;
            this.update(cx, |this, _| this.clear_clipboard()).ok();
        }));
        cx.notify();
        true
    }

    /// Texto seleccionado en el campo con el foco, si es uno de los de la nota.
    fn focused_selection(&self, window: &Window, cx: &App) -> Option<Zeroizing<String>> {
        let Screen::Unlocked(u) = &self.screen else {
            return None;
        };
        let inputs = [
            u.search.as_ref().map(|s| &s.input),
            u.renaming.as_ref().map(|r| &r.input),
            Some(&u.filter),
            u.vault_panel().map(|p| &p.name),
            u.vault_panel().map(|p| &p.confirm),
        ];
        for input in inputs.into_iter().flatten() {
            let state = input.read(cx);
            if state.focus_handle(cx).is_focused(window) {
                return Some(Zeroizing::new(state.selected_text().to_string()));
            }
        }
        let doc = &u.editor.as_ref()?.doc;
        let state = doc.read(cx);
        state
            .focus_handle(cx)
            .is_focused(window)
            .then(|| state.selected_text())
    }

    /// Borra el portapapeles si sigue teniendo lo que se copió desde la app.
    fn clear_clipboard(&mut self) {
        self._clipboard_clear = None;
        if let Some(copied) = self.copied.take() {
            clipboard::clear_if_unchanged(copied);
        }
    }

    fn update_secure_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.main_active = window.is_window_active();
        self.apply_secure_input(cx);
    }

    /// Entrada segura mientras la ventana principal o la de la nota rápida están delante.
    fn apply_secure_input(&mut self, cx: &mut Context<Self>) {
        let on = self.main_active || self.quick_note_active;
        if let Some(warning) = self.secure_input.set(on)
            && !self.warnings.contains(&warning)
        {
            self.warnings.push(warning);
            cx.notify();
        }
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    fn toggle_format_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.format_bar_open = !self.format_bar_open;
        if let Screen::Unlocked(u) = &self.screen
            && let Some(editor) = &u.editor
        {
            editor.doc.update(cx, |d, cx| d.focus(window, cx));
        }
        cx.notify();
    }
    fn render_warnings(&self, theme: &Theme) -> Vec<AnyElement> {
        self.warnings
            .iter()
            .map(|w| {
                div()
                    .px_4()
                    .py_1()
                    .text_xs()
                    .bg(theme.warning)
                    // Negro sobre amarillo: se lee igual en modo claro y oscuro (el color de texto
                    // de aviso del tema oscuro es amarillo y apenas se distingue).
                    .text_color(gpui_kit::black())
                    .child(w.get())
                    .into_any_element()
            })
            .collect()
    }

    /// Franja discreta cuando se detecta una versión nueva en GitHub Releases.
    fn render_update_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let version = self.available_update?;
        let theme = cx.theme().clone();
        let url = version.release_url();
        Some(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_1p5()
                .bg(theme.muted)
                .border_b_1()
                .border_color(theme.border)
                .text_xs()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            Icon::new(IconName::Sparkles)
                                .xsmall()
                                .text_color(theme.muted_foreground),
                        )
                        .child(trf!(
                            "Hay una versión nueva ({version})",
                            "A new version is available ({version})"
                        )),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(
                            Button::new("open-release")
                                .tab_stop(false)
                                .ghost()
                                .xsmall()
                                .icon(Icon::new(IconName::ExternalLink))
                                .label(tr("Ver release", "View release"))
                                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))),
                        )
                        .child(
                            icon_button(
                                "dismiss-update",
                                IconName::Close,
                                tr("Ocultar aviso", "Dismiss"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss_update_banner(cx))),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Franja discreta cuando el Finder pide abrir un `.vault` mientras hay otro abierto.
    fn render_pending_vault_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.pending_vault_open.as_ref()?;
        let theme = cx.theme().clone();
        let label = pending.label();
        let (text, action) = match pending {
            PendingVaultOpen::Existing(_) => (
                trf!(
                    "Se ha pedido abrir «{label}». Bloquea el baúl actual para cambiar.",
                    "You asked to open “{label}”. Lock the current vault to switch."
                ),
                tr("Bloquear y cambiar", "Lock and switch"),
            ),
            PendingVaultOpen::External(_) => (
                trf!(
                    "Se ha pedido abrir «{label}». Bloquea el baúl actual para añadir una copia.",
                    "You asked to open “{label}”. Lock the current vault to add a copy."
                ),
                tr("Bloquear y revisar", "Lock and review"),
            ),
        };
        let busy = self.panel_busy();
        Some(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_4()
                .py_1p5()
                .bg(theme.muted)
                .border_b_1()
                .border_color(theme.border)
                .text_xs()
                .child(
                    div()
                        .h_flex()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div().flex_none().child(
                                Icon::new(IconName::FolderOpen)
                                    .xsmall()
                                    .text_color(theme.muted_foreground),
                            ),
                        )
                        .child(div().min_w_0().truncate().child(text)),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .child(
                            Button::new("lock-for-pending-vault")
                                .tab_stop(false)
                                .ghost()
                                .xsmall()
                                .disabled(busy)
                                .label(action)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.lock_for_pending_vault(window, cx)
                                })),
                        )
                        .child(
                            icon_button(
                                "dismiss-pending-vault",
                                IconName::Close,
                                tr("Cancelar", "Cancel"),
                            )
                            .on_click(
                                cx.listener(|this, _, _, cx| this.dismiss_pending_vault_open(cx)),
                            ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn render_unlocked(&self, u: &Unlocked, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let glass = self.app_theme.is_glass();
        let mac_chrome = cfg!(target_os = "macos") && !window.is_fullscreen();
        let list = match filter_query(u, cx) {
            Some(query) => self.render_results(u, &query, cx),
            None => self.render_tree(u, cx),
        };

        let sidebar = div()
            .v_flex()
            .w(px(self.sidebar_width))
            .h_full()
            .flex_none()
            .bg(theme.sidebar)
            .when(glass, |d| {
                d.rounded(px(16.)).when(!WindowGlass::supported(), |d| {
                    d.border_1().border_color(theme.sidebar_border)
                })
            })
            .when(!glass, |d| {
                d.border_r_1().border_color(theme.sidebar_border)
            })
            .when(mac_chrome, |d| {
                // Espacio para los semáforos integrados de macOS y zona arrastrable.
                let drag_h = if glass { px(28.) } else { px(36.) };
                d.child(
                    div()
                        .h(drag_h)
                        .w_full()
                        .flex_none()
                        .window_control_area(WindowControlArea::Drag),
                )
            })
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .p_3()
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                icon_button(
                                    "collapse",
                                    IconName::PanelLeftClose,
                                    tr("Ocultar barra lateral", "Hide sidebar"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                            )
                            // El nombre del baúl abierto, para saber siempre en cuál estás.
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(self.current.clone()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                icon_button(
                                    "new-folder",
                                    IconName::FolderPlus,
                                    tr("Nueva carpeta", "New folder"),
                                )
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.new_folder(window, cx)),
                                ),
                            )
                            .child(
                                icon_button(
                                    "new",
                                    IconName::SquarePen,
                                    tr("Nueva nota", "New note"),
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.new_note(this.current_folder(), window, cx)
                                    },
                                )),
                            ),
                    ),
            )
            .child(
                div()
                    .px_3()
                    .pb_2()
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        if ev.keystroke.key == "escape" {
                            this.clear_filter(window, cx);
                            if let Screen::Unlocked(u) = &this.screen
                                && let Some(editor) = &u.editor
                            {
                                editor.doc.update(cx, |d, cx| d.focus(window, cx));
                            }
                        }
                    }))
                    .child(
                        Input::new(&u.filter)
                            .small()
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Search).text_color(theme.muted_foreground)),
                    ),
            )
            .child(
                div()
                    .id("note-list")
                    .v_flex()
                    .flex_1()
                    .gap_1()
                    .px_2()
                    .overflow_y_scroll()
                    // Soltar una nota en el hueco de la lista la deja sin carpeta, y una
                    // carpeta, en el primer nivel (lo que cae sobre una fila lo atiende
                    // esa fila).
                    .on_drop(cx.listener(|this, dragged: &DraggedNote, window, cx| {
                        this.drop_note(dragged.id, DropTarget::Loose, window, cx)
                    }))
                    .on_drop(cx.listener(|this, dragged: &DraggedFolder, _, cx| {
                        this.move_folder_to(dragged.id, None, cx)
                    }))
                    .children(list),
            )
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .p_3()
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                Button::new("password")
                                    .tab_stop(false)
                                    .ghost()
                                    .small()
                                    .flex_1()
                                    .label(tr("Cambiar contraseña", "Change password"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_password_form(None, window, cx)
                                    })),
                            )
                            .child(self.render_settings_menu(
                                u.vault.auto_lock_secs(),
                                u.vault.sort_order(),
                                cx,
                            )),
                    )
                    .child(
                        Button::new("lock")
                            .tab_stop(false)
                            .outline()
                            .small()
                            .w_full()
                            .label(tr("Bloquear", "Lock"))
                            .on_click(cx.listener(|this, _, window, cx| this.lock(window, cx))),
                    ),
            );

        let content = if let Some(panel) = &self.about {
            self.render_about_panel(panel, cx)
        } else if let Some(panel) = &u.panel {
            match panel {
                Panel::Password(form) => self.render_password_form(form, cx),
                Panel::Shortcuts(panel) => self.render_shortcuts_panel(panel, cx),
                Panel::Vault(panel) => self.render_vault_panel(panel, cx),
                Panel::Import(panel) => self.render_import_panel(panel, cx),
                Panel::Share(panel) => self.render_share_panel(panel, cx),
                Panel::Viewer { note, attachment } => self.render_viewer(u, *note, *attachment, cx),
            }
        } else {
            self.render_editor(u, cx)
        };
        let show_note_menu = !self.has_blocking_panel() && u.editor.is_some();
        let toolbar = div()
            .h_flex()
            .justify_between()
            .items_center()
            .h(px(44.))
            .flex_none()
            .px_3()
            .child(
                // Con la barra plegada, lo imprescindible sigue a mano: desplegarla,
                // crear una nota y bloquear. En macOS, deja hueco a los semáforos.
                div().h_flex().gap_1().when(self.sidebar_collapsed, |d| {
                    d.when(mac_chrome, |d| d.pl(if glass { px(70.) } else { px(80.) }))
                        .child(
                            icon_button(
                                "expand",
                                IconName::PanelLeftOpen,
                                tr("Mostrar barra lateral", "Show sidebar"),
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                        )
                        .child(
                            icon_button(
                                "new-collapsed",
                                IconName::SquarePen,
                                tr("Nueva nota", "New note"),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.new_note(this.current_folder(), window, cx)
                                },
                            )),
                        )
                        .child(
                            icon_button("lock-collapsed", IconName::Lock, tr("Bloquear", "Lock"))
                                .on_click(cx.listener(|this, _, window, cx| this.lock(window, cx))),
                        )
                }),
            )
            // Zona libre de la cabecera para arrastrar la ventana en macOS.
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .when(show_note_menu, |d| {
                let trashed = u.editor.as_ref().is_some_and(|e| e.trashed);
                d.child(
                    div()
                        .h_flex()
                        .gap_1()
                        .items_center()
                        .when(!trashed, |d| {
                            let label = if self.format_bar_open {
                                tr("Ocultar barra de formato", "Hide formatting bar")
                            } else {
                                tr("Mostrar barra de formato", "Show formatting bar")
                            };
                            d.child(
                                icon_button("toggle-format-bar", IconName::Type, label)
                                    .selected(self.format_bar_open)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.toggle_format_bar(window, cx)
                                    })),
                            )
                        })
                        .child(match &u.search {
                            Some(search) => self.render_search_bar(u, search, cx),
                            None => icon_button(
                                "search",
                                IconName::Search,
                                tr("Buscar en la nota", "Find in note"),
                            )
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_search(window, cx)),
                            )
                            .into_any_element(),
                        })
                        .child(self.render_note_actions(u, cx)),
                )
            });
        let status_bar = div()
            .h_flex()
            .justify_between()
            .items_center()
            .gap_3()
            .px_4()
            .py_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_t_1()
            .border_color(theme.border)
            .child(match (u.hovered_link.clone(), self.render_undo(cx)) {
                (None, Some(undo)) => div().flex_1().min_w_0().child(undo),
                (link, _) => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(link.unwrap_or_else(|| u.status.clone())),
            })
            .child(self.render_auto_lock_status(u.vault.auto_lock_secs(), cx));

        let mut main = div()
            .v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .when(glass, |d| {
                d.rounded(px(14.))
                    .bg(theme.background)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
            })
            // Cmd+F: los campos de texto no tienen búsqueda propia y dejan subir la acción.
            .on_action(cx.listener(|this, _: &Search, window, cx| this.open_search(window, cx)))
            .children(self.render_warnings(&theme))
            .children(self.render_update_banner(cx))
            .children(self.render_pending_vault_banner(cx))
            .child(toolbar)
            .child(div().flex_1().min_h_0().v_flex().child(content));

        let root = if glass {
            main = main.child(status_bar);
            div()
                .h_flex()
                .size_full()
                .p(px(GLASS_INSET))
                .gap(px(GLASS_INSET))
                .when(!self.sidebar_collapsed, |d| d.child(sidebar))
                .child(main)
        } else {
            div()
                .v_flex()
                .size_full()
                .child(
                    div()
                        .h_flex()
                        .flex_1()
                        .min_h_0()
                        .when(!self.sidebar_collapsed, |d| d.child(sidebar))
                        .child(main),
                )
                .child(status_bar)
        };
        // El tirador para cambiar el ancho va el último, encima de todo lo demás.
        root.relative()
            .when(!self.sidebar_collapsed, |d| {
                d.child(self.render_sidebar_handle(glass, cx))
            })
            .on_drag_move(cx.listener(
                move |this, ev: &DragMoveEvent<sidebar::SidebarEdge>, window, cx| {
                    let inset = if glass { GLASS_INSET } else { 0.0 };
                    let x = f32::from(ev.event.position.x - ev.bounds.left()) - inset;
                    this.resize_sidebar(x, window, cx);
                },
            ))
            .on_drop(cx.listener(|this, _: &sidebar::SidebarEdge, _, _| {
                this.save_sidebar_width();
            }))
            .into_any_element()
    }

    /// Engranaje con los ajustes: apariencia y autobloqueo.
    fn render_settings_menu(
        &self,
        auto_lock: Option<u32>,
        sort_order: SortOrder,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let current = self.appearance;
        let current_theme = self.app_theme;
        let current_spell = self.spell_lang;
        let updates_enabled = self.updates.enabled;
        let checking_updates = self.checking_updates;
        let available_update = self.available_update;
        let appearance_icon = match current {
            Appearance::System => IconName::Monitor,
            Appearance::Light => IconName::Sun,
            Appearance::Dark => IconName::Moon,
        };
        let theme_icon = if current_theme.is_glass() {
            IconName::Sparkles
        } else {
            IconName::Palette
        };
        let this = cx.entity().downgrade();
        let current_language = i18n::current();
        icon_button("settings", IconName::Settings, tr("Ajustes", "Settings"))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, window, cx| {
                let for_appearance = this.clone();
                let for_theme = this.clone();
                let for_lock = this.clone();
                let for_shortcuts = this.clone();
                let for_vault = this.clone();
                let for_import = this.clone();
                let for_sort = this.clone();
                let for_spell = this.clone();
                let for_updates = this.clone();
                let for_about = this.clone();
                let for_language = this.clone();
                menu.submenu_with_icon(
                    Some(Icon::new(appearance_icon)),
                    tr("Apariencia", "Appearance"),
                    window,
                    cx,
                    move |mut sub, _, _| {
                        for appearance in Appearance::ALL {
                            let this = for_appearance.clone();
                            sub = sub.item(
                                PopupMenuItem::new(appearance.label())
                                    .checked(appearance == current)
                                    .on_click(move |_, window, cx| {
                                        this.update(cx, |this, cx| {
                                            this.set_appearance(appearance, window, cx)
                                        })
                                        .ok();
                                    }),
                            );
                        }
                        sub
                    },
                )
                .submenu_with_icon(
                    Some(Icon::new(theme_icon)),
                    tr("Tema", "Theme"),
                    window,
                    cx,
                    move |mut sub, _, _| {
                        for app_theme in AppTheme::ALL {
                            let this = for_theme.clone();
                            sub = sub.item(
                                PopupMenuItem::new(app_theme.label())
                                    .checked(app_theme == current_theme)
                                    .on_click(move |_, window, cx| {
                                        this.update(cx, |this, cx| {
                                            this.set_app_theme(app_theme, window, cx)
                                        })
                                        .ok();
                                    }),
                            );
                        }
                        sub
                    },
                )
                .submenu_with_icon(
                    Some(Icon::new(IconName::Lock)),
                    tr("Bloqueo automático", "Auto-lock"),
                    window,
                    cx,
                    move |sub, _, _| auto_lock_items(sub, &for_lock, auto_lock),
                )
                .submenu_with_icon(
                    Some(Icon::new(IconName::ArrowUpDown)),
                    tr("Ordenar notas", "Sort notes"),
                    window,
                    cx,
                    move |mut sub, _, _| {
                        for sort in SortOrder::ALL {
                            let this = for_sort.clone();
                            sub = sub.item(
                                PopupMenuItem::new(sort_label(sort))
                                    .checked(sort == sort_order)
                                    .on_click(move |_, _, cx| {
                                        this.update(cx, |this, cx| this.set_sort_order(sort, cx))
                                            .ok();
                                    }),
                            );
                        }
                        sub
                    },
                )
                .submenu_with_icon(
                    Some(Icon::new(IconName::SpellCheck)),
                    tr("Ortografía", "Spelling"),
                    window,
                    cx,
                    move |mut sub, _, _| {
                        for lang in SpellLang::ALL {
                            let this = for_spell.clone();
                            sub = sub.item(
                                PopupMenuItem::new(lang.label())
                                    .checked(lang == current_spell)
                                    .on_click(move |_, _, cx| {
                                        this.update(cx, |this, cx| this.set_spell_lang(lang, cx))
                                            .ok();
                                    }),
                            );
                        }
                        sub
                    },
                )
                // «Idioma / Language»: se encuentra sin entender el idioma actual.
                .submenu_with_icon(
                    Some(Icon::new(IconName::Languages)),
                    "Idioma / Language",
                    window,
                    cx,
                    move |mut sub, _, _| {
                        for language in Language::ALL {
                            let this = for_language.clone();
                            sub = sub.item(
                                PopupMenuItem::new(language.label())
                                    .checked(language == current_language)
                                    .on_click(move |_, window, cx| {
                                        this.update(cx, |this, cx| {
                                            this.set_language(language, window, cx)
                                        })
                                        .ok();
                                    }),
                            );
                        }
                        sub
                    },
                )
                .separator()
                .item(
                    PopupMenuItem::new(tr("Importar notas…", "Import notes…"))
                        .icon(Icon::new(IconName::FolderOpen))
                        .on_click(move |_, window, cx| {
                            for_import
                                .update(cx, |this, cx| this.import_notes(window, cx))
                                .ok();
                        }),
                )
                .item(
                    PopupMenuItem::new(tr("Baúl…", "Vault…"))
                        .icon(Icon::new(IconName::Inbox))
                        .on_click(move |_, window, cx| {
                            for_vault
                                .update(cx, |this, cx| this.open_vault_panel(window, cx))
                                .ok();
                        }),
                )
                .item(
                    PopupMenuItem::new(tr("Atajos de teclado…", "Keyboard shortcuts…"))
                        .icon(Icon::new(IconName::Keyboard))
                        .on_click(move |_, window, cx| {
                            for_shortcuts
                                .update(cx, |this, cx| this.open_shortcuts_panel(window, cx))
                                .ok();
                        }),
                )
                .separator()
                .submenu_with_icon(
                    Some(Icon::new(IconName::RefreshCw)),
                    tr("Actualizaciones", "Updates"),
                    window,
                    cx,
                    move |mut sub, _, _| {
                        let toggle = for_updates.clone();
                        let check = for_updates.clone();
                        sub = sub
                            .item(
                                PopupMenuItem::new(trf!(
                                    "Versión {}",
                                    "Version {}",
                                    Version::current()
                                ))
                                .disabled(true),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new(tr(
                                    "Buscar actualizaciones",
                                    "Check for updates",
                                ))
                                .checked(updates_enabled)
                                .on_click(move |_, window, cx| {
                                    toggle
                                        .update(cx, |this, cx| {
                                            this.toggle_update_checks(window, cx)
                                        })
                                        .ok();
                                }),
                            )
                            .item(
                                PopupMenuItem::new(if checking_updates {
                                    tr("Comprobando…", "Checking…")
                                } else {
                                    tr("Comprobar ahora", "Check now")
                                })
                                .disabled(checking_updates)
                                .on_click(move |_, window, cx| {
                                    check
                                        .update(cx, |this, cx| {
                                            this.start_update_check(true, window, cx)
                                        })
                                        .ok();
                                }),
                            );
                        if let Some(version) = available_update {
                            let url = version.release_url();
                            sub = sub.separator().item(
                                PopupMenuItem::new(trf!(
                                    "Ver versión {version}…",
                                    "View version {version}…"
                                ))
                                .icon(Icon::new(IconName::ExternalLink))
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                            );
                        }
                        sub
                    },
                )
                .item(
                    PopupMenuItem::new(tr("Acerca de notes…", "About notes…"))
                        .icon(Icon::new(IconName::Info))
                        .on_click(move |_, window, cx| {
                            for_about
                                .update(cx, |this, cx| this.open_about(window, cx))
                                .ok();
                        }),
                )
            })
            .into_any_element()
    }

    /// El texto de la barra de estado con el autobloqueo; al pulsarlo, se puede cambiar.
    fn render_auto_lock_status(&self, current: Option<u32>, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        Button::new("auto-lock-status")
            .tab_stop(false)
            .ghost()
            .xsmall()
            .dropdown_caret(true)
            .label(auto_lock::status(current))
            .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                auto_lock_items(menu, &this, current)
            })
            .into_any_element()
    }
}

/// Panel centrado en el hueco del editor (formularios y ajustes). Si no cabe, se
/// desplaza en vez de salirse por arriba (pasa con las franjas de aviso o una ventana
/// baja).
fn centered_panel(id: &'static str, card: impl IntoElement) -> Div {
    div().flex_1().h_full().min_h_0().child(
        div().id(id).size_full().overflow_y_scroll().child(
            div()
                .min_h_full()
                .v_flex()
                .items_center()
                .justify_center()
                .py_6()
                .px_4()
                .child(card),
        ),
    )
}
impl Drop for NotesApp {
    fn drop(&mut self) {
        self.clear_clipboard();
    }
}

impl Render for NotesApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_glass(window);
        let theme = cx.theme().clone();
        let root_bg = if self.app_theme.is_glass() && WindowGlass::supported() {
            transparent_black()
        } else {
            theme.background
        };
        let body = match &self.screen {
            Screen::Locked(l) => self.render_locked(l, window, cx),
            Screen::Unlocked(u) => self.render_unlocked(u, window, cx),
            Screen::Closing => div().size_full().bg(theme.muted).into_any_element(),
        };

        div()
            .v_flex()
            .size_full()
            .bg(root_bg)
            .text_color(theme.foreground)
            // Copiar y cortar pasan por clipboard.rs antes de que los campos los atiendan.
            .capture_action(cx.listener(|this, _: &CopyAction, window, cx| {
                this.copy_selection(false, window, cx)
            }))
            .capture_action(
                cx.listener(|this, _: &CutAction, window, cx| {
                    this.copy_selection(true, window, cx)
                }),
            )
            // Cualquier tecla o clic cuenta como actividad para el autobloqueo.
            .capture_key_down(cx.listener(|this, _, _, _| this.last_activity = Clock::now()))
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.last_activity = Clock::now()))
            .child(div().flex_1().min_h_0().child(body))
    }
}
/// La fecha de hoy (UTC) como `2026-12-05`, para el nombre de las copias.
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (year, month, day) = crate::dates::utc_date(secs);
    format!("{year:04}-{month:02}-{day:02}")
}
fn password_input(
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<NotesApp>,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .masked(true)
            .placeholder(placeholder)
    })
}

/// Botón de solo icono, sin borde. El texto sale al pasar el ratón y es lo que lee
/// VoiceOver. Fuera del orden de tabulación, como el resto de botones de la vista.
/// Barra de 4 tramos con el nivel y, si es floja, qué falla. Nada si el campo está vacío.
fn strength_meter(strength: Option<&Strength>, theme: &Theme) -> Option<AnyElement> {
    let strength = strength?;
    let color = match strength.level {
        Level::VeryWeak | Level::Weak => theme.danger,
        Level::Fair => theme.warning,
        Level::Good | Level::Strong => theme.success,
    };
    let filled = strength.level.bars();
    let bars = div().h_flex().gap_1().children((0..4).map(|i| {
        div()
            .flex_1()
            .h(px(4.))
            .rounded_full()
            .bg(if i < filled { color } else { theme.border })
    }));
    let text = match &strength.hint {
        Some(hint) => format!("{} · {hint}", strength.level.label()),
        None => strength.level.label().to_string(),
    };
    Some(
        div()
            .v_flex()
            .gap_1()
            .child(bars)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(text),
            )
            .into_any_element(),
    )
}

/// Las opciones de autobloqueo, con la actual marcada.
fn auto_lock_items(
    mut menu: PopupMenu,
    this: &WeakEntity<NotesApp>,
    current: Option<u32>,
) -> PopupMenu {
    for secs in auto_lock::CHOICES {
        let this = this.clone();
        menu = menu.item(
            PopupMenuItem::new(auto_lock::label(secs))
                .checked(secs == current)
                .on_click(move |_, _, cx| {
                    this.update(cx, |this, cx| this.set_auto_lock(secs, cx))
                        .ok();
                }),
        );
    }
    menu
}

/// Sustituye caracteres de control (saltos de línea, marcas invisibles…) por espacios al
/// enseñar nombres de archivo externos en la interfaz.
pub(super) fn sanitize_display(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn icon_button(id: impl Into<ElementId>, icon: IconName, label: &'static str) -> Button {
    Button::new(id)
        .tab_stop(false)
        .ghost()
        .small()
        .icon(Icon::new(icon))
        .tooltip(label)
        .accessibility_label(label)
}

/// Resuelve la carpeta de documentos en Linux: `XDG_DOCUMENTS_DIR`, `user-dirs.dirs`,
/// `~/Documentos`, `~/Documents` y, por último, `$HOME`.
#[cfg(any(target_os = "linux", test))]
fn resolve_linux_export_dir(
    xdg_documents_dir: Option<&std::ffi::OsStr>,
    xdg_config_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> PathBuf {
    if let Some(dir) = xdg_documents_dir
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
    {
        return dir;
    }
    let home = home
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_default();
    let config_dir = xdg_config_home
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    if let Ok(contents) = std::fs::read_to_string(config_dir.join("user-dirs.dirs"))
        && let Some(dir) = parse_xdg_documents_dir(&contents, &home).filter(|p| p.is_dir())
    {
        return dir;
    }
    for name in ["Documentos", "Documents"] {
        let dir = home.join(name);
        if dir.is_dir() {
            return dir;
        }
    }
    home
}

#[cfg(any(target_os = "linux", test))]
fn parse_xdg_documents_dir(contents: &str, home: &FsPath) -> Option<PathBuf> {
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(raw) = line.strip_prefix("XDG_DOCUMENTS_DIR=") else {
            continue;
        };
        let raw = raw.trim();
        let value = raw
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(raw);
        let unescape = |s: &str| {
            let mut out = String::with_capacity(s.len());
            let mut chars = s.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(next) = chars.next() {
                        out.push(next);
                    }
                } else {
                    out.push(c);
                }
            }
            out
        };
        if value == "$HOME" {
            return Some(home.to_path_buf());
        }
        if let Some(rest) = value.strip_prefix("$HOME/") {
            return Some(home.join(unescape(rest)));
        }
        let path = PathBuf::from(unescape(value));
        if path.is_absolute() {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::resolve_linux_export_dir;

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("notes-app-{label}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn linux_export_dir_prefers_xdg_then_documentos_then_documents_then_home() {
        let root = temp_dir("export-dir");
        let home = root.join("home");
        let xdg_env = root.join("custom-env");
        let xdg_cfg = root.join("config");
        let xdg_file_docs = home.join("Mis documentos");
        let docs_es = home.join("Documentos");
        let docs_en = home.join("Documents");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&xdg_env).unwrap();
        fs::create_dir_all(&xdg_cfg).unwrap();

        // 1. Variable de entorno XDG_DOCUMENTS_DIR.
        assert_eq!(
            resolve_linux_export_dir(
                Some(xdg_env.as_os_str()),
                Some(xdg_cfg.as_os_str()),
                Some(home.as_os_str()),
            ),
            xdg_env
        );

        // 2. user-dirs.dirs cuando existe la carpeta declarada.
        fs::create_dir_all(&xdg_file_docs).unwrap();
        fs::write(
            xdg_cfg.join("user-dirs.dirs"),
            "# Comentario\nXDG_DOCUMENTS_DIR=\"$HOME/Mis documentos\"\n",
        )
        .unwrap();
        assert_eq!(
            resolve_linux_export_dir(None, Some(xdg_cfg.as_os_str()), Some(home.as_os_str())),
            xdg_file_docs
        );

        // 3. ~/Documentos antes que ~/Documents si user-dirs.dirs no aplica.
        fs::remove_dir_all(&xdg_file_docs).unwrap();
        fs::create_dir_all(&docs_es).unwrap();
        fs::create_dir_all(&docs_en).unwrap();
        assert_eq!(
            resolve_linux_export_dir(
                Some(OsStr::new("")),
                Some(xdg_cfg.as_os_str()),
                Some(home.as_os_str()),
            ),
            docs_es
        );

        // 4. ~/Documents si no existe ~/Documentos.
        fs::remove_dir_all(&docs_es).unwrap();
        assert_eq!(
            resolve_linux_export_dir(None, None, Some(home.as_os_str())),
            docs_en
        );

        // 5. Fallback a $HOME.
        fs::remove_dir_all(&docs_en).unwrap();
        assert_eq!(
            resolve_linux_export_dir(None, None, Some(home.as_os_str())),
            home
        );

        fs::remove_dir_all(root).unwrap();
    }
}

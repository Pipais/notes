//! Vista principal: pantalla de bloqueo y editor de notas.

use std::collections::{HashMap, HashSet};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::*;
use gpui_kit::component::input::{
    Backspace, Copy as CopyAction, Cut as CutAction, Input, InputEvent, InputState, Position,
    Search, Textarea, TextareaState,
};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use notes_core::{
    AttachmentId, Error as VaultError, Folder, FolderId, NewKeys, Note, NoteId, Recovery,
    SortOrder, Vault, Zeroizing,
};

use crate::appearance::{Appearance, settings_path};
use crate::auto_lock;
use crate::clipboard::{self, Copied};
use crate::hardening::Hardening;
use crate::note_search::{Query, Snippet};
use crate::password_strength::{self, Level, Strength};
use crate::secure_input::SecureInput;
use crate::shortcuts::{Command, Shortcut, Shortcuts};
use crate::synthetic_input;
use crate::system_lock::{self, Clock};
use crate::vaults::{self, VaultDir};

/// Espera tras la última pulsación antes de cifrar y guardar.
const SAVE_DELAY: Duration = Duration::from_millis(600);
const MIN_PASSWORD_CHARS: usize = 10;
/// Lo que lleva más de este tiempo en la papelera se borra del todo al abrir el baúl.
const TRASH_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub struct NotesApp {
    /// Carpeta de los baúles (ver vaults.rs).
    vaults: VaultDir,
    /// Nombre del baúl elegido en la pantalla de bloqueo, o del abierto.
    current: String,
    screen: Screen,
    /// Última tecla o clic; con un reloj que cuenta el tiempo dormido (ver system_lock.rs).
    last_activity: Clock,
    /// Avisos de seguridad (protecciones que no se pudieron aplicar).
    warnings: Vec<SharedString>,
    /// Barra lateral plegada. Se mantiene al bloquear y desbloquear.
    sidebar_collapsed: bool,
    /// Carpetas plegadas en la barra lateral (por defecto, todas desplegadas).
    collapsed_folders: HashSet<FolderId>,
    /// Carpeta seleccionada en la barra lateral: ahí se crean las notas nuevas. Sin
    /// ninguna, las notas nuevas quedan sueltas.
    selected_folder: Option<FolderId>,
    /// Papelera desplegada en la barra lateral.
    trash_open: bool,
    /// Modo claro, oscuro o el del sistema.
    appearance: Appearance,
    _auto_lock: Task<()>,
    _system_lock: Task<()>,
    /// Atajos de teclado (ver shortcuts.rs).
    shortcuts: Shortcuts,
    _shortcut_interceptor: Subscription,
    _appearance_changed: Subscription,
    /// Entrada segura mientras la ventana está delante (ver secure_input.rs).
    secure_input: SecureInput,
    _activation_changed: Subscription,
    /// Lo último copiado desde la app y la tarea que lo borrará (ver clipboard.rs).
    copied: Option<Copied>,
    _clipboard_clear: Option<Task<()>>,
    _on_app_quit: Subscription,
}

enum Screen {
    Locked(Box<Locked>),
    Unlocked(Box<Unlocked>),
    /// La app está cerrándose: el baúl ya se ha guardado y borrado de memoria.
    Closing,
}

struct Locked {
    creating: bool,
    /// Baúles que hay, para el desplegable.
    names: Vec<String>,
    /// Nombre del baúl nuevo (solo al crear).
    name: Entity<InputState>,
    password: Entity<InputState>,
    confirm: Entity<InputState>,
    error: Option<SharedString>,
    /// Por qué se bloqueó solo (suspensión, pantalla bloqueada…).
    notice: Option<SharedString>,
    /// Fuerza de la contraseña nueva (solo al crear).
    strength: Option<Strength>,
    /// Hay una copia `<baúl>.bak` con cabecera válida.
    has_valid_backup: bool,
    /// Ofrecer el botón de recuperación desde `.bak` (archivo dañado o tras fallo al abrir).
    offer_recovery: bool,
    /// Modo de recuperación desde `.bak`: prueba el principal y, si falla, restaura `.bak`.
    recovering: bool,
    busy: bool,
    _subs: Vec<Subscription>,
}

/// Resultado de desbloquear, crear o recuperar un baúl en segundo plano.
enum UnlockOutcome {
    Opened(Vault),
    MainWasValid(Vault),
    RestoredFromBackup(Vault),
}

struct Unlocked {
    vault: Vault,
    editor: Option<Editor>,
    status: SharedString,
    pending_save: Option<Task<()>>,
    /// Si está abierto, el formulario ocupa el panel principal en lugar del editor.
    password_form: Option<PasswordForm>,
    /// Búsqueda dentro de la nota abierta, si está activa.
    search: Option<SearchBar>,
    /// Carpeta a la que se le está cambiando el nombre.
    renaming: Option<Renaming>,
    /// Panel de atajos de teclado (Ajustes); ocupa el panel principal como el formulario.
    shortcuts_panel: Option<ShortcutsPanel>,
    /// Panel del baúl (Ajustes): cambiarle el nombre o eliminarlo.
    vault_panel: Option<VaultPanel>,
    /// Resultado de importar notas (ver import.rs).
    import_panel: Option<ImportPanel>,
    /// Compartir la nota abierta (ver share.rs).
    share_panel: Option<SharePanel>,
    /// Imagen adjunta vista en grande (nota y adjunto).
    viewer: Option<(NoteId, AttachmentId)>,
    /// Buscar en todas las notas: con texto, la barra lateral enseña los resultados en
    /// lugar del árbol (ver note_search.rs).
    filter: Entity<InputState>,
    _filter_subs: Vec<Subscription>,
}

/// Lo que se lleva al arrastrar una nota por la barra lateral.
#[derive(Clone)]
struct DraggedNote {
    id: NoteId,
    title: SharedString,
}

/// La etiqueta que sigue al puntero mientras se arrastra una nota.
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
enum DropTarget {
    Folder(FolderId),
    /// Sin carpeta.
    Loose,
    Trash,
}

struct SharePanel {
    note: NoteId,
    /// Contraseña del baúl que se comparte (no la del tuyo).
    password: Entity<InputState>,
    confirm: Entity<InputState>,
    strength: Option<Strength>,
    /// Argon2 en marcha.
    busy: bool,
    /// Resultado del último intento, y si fue un error.
    message: Option<(SharedString, bool)>,
    _subs: Vec<Subscription>,
}

struct ImportPanel {
    /// Notas importadas.
    imported: usize,
    /// Carpetas del baúl creadas para las carpetas elegidas.
    folders: Vec<String>,
    /// Archivos que no se importaron, con el motivo.
    skipped: Vec<(PathBuf, String)>,
    /// Lo que se eligió, para enseñarlo en el gestor de archivos.
    sources: Vec<PathBuf>,
}

struct VaultPanel {
    name: Entity<InputState>,
    /// Hay que escribir aquí el nombre del baúl para poder eliminarlo.
    confirm: Entity<InputState>,
    /// Resultado del último cambio, y si fue un error.
    message: Option<(SharedString, bool)>,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
struct ShortcutsPanel {
    /// Orden a la que se le está grabando un atajo: la siguiente pulsación es el nuevo.
    recording: Option<Command>,
    /// Aviso tras el último cambio (p. ej. que se le quitó el atajo a otra orden).
    message: Option<SharedString>,
}

struct Renaming {
    folder: FolderId,
    input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

/// Barra para buscar dentro de la nota. Usa el motor de búsqueda del campo de texto
/// (que resalta las coincidencias) con una interfaz propia, en español.
struct SearchBar {
    input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

struct PasswordForm {
    current: Entity<InputState>,
    new: Entity<InputState>,
    confirm: Entity<InputState>,
    error: Option<SharedString>,
    /// Fuerza de la contraseña nueva.
    strength: Option<Strength>,
    /// Argon2 en marcha. Mientras tanto no se puede cancelar ni cambiar de nota.
    busy: bool,
    _subs: Vec<Subscription>,
}

/// Campos de edición de una nota. Se crean de nuevo al cambiar de nota o al bloquear,
/// para que el historial de deshacer nunca conserve texto de otra nota.
struct Editor {
    id: NoteId,
    /// La nota está en la papelera: se puede leer, pero no editar.
    trashed: bool,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    dirty: bool,
    /// Imágenes adjuntas ya descifradas, para pintarlas (solo en memoria).
    images: HashMap<AttachmentId, Arc<Image>>,
    _subs: Vec<Subscription>,
}

impl NotesApp {
    pub fn new(
        vaults: VaultDir,
        hardening: Hardening,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut warnings: Vec<SharedString> =
            hardening.warnings.into_iter().map(Into::into).collect();
        // Con el baúl abierto, ignorar teclas y clics sintéticos (ver synthetic_input.rs).
        if let Some(warning) = synthetic_input::install(window) {
            warnings.push(warning.into());
        }
        if let Err(e) = crate::capture::exclude_from_capture(window) {
            warnings.push(format!("La ventana puede aparecer en capturas: {e}").into());
        }
        let secure_input = SecureInput::new(window);
        if let Some(warning) = secure_input.initial_warning() {
            warnings.push(warning.into());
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
        let shortcut_interceptor = cx.intercept_keystrokes(move |event, window, cx| {
            let handled = this.upgrade().is_some_and(|this| {
                this.update(cx, |this, cx| {
                    this.handle_keystroke(&event.keystroke, window, cx)
                })
            });
            if handled {
                cx.stop_propagation();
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
                        u.status = format!(
                            "Se han ignorado {ignored} pulsaciones o clics que no venían de tu \
                             teclado o tu ratón"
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
        appearance.apply(window, cx);
        // Con "Sistema", seguir al sistema también si cambia con la app abierta.
        let appearance_changed = cx.observe_window_appearance(window, |this, window, cx| {
            if this.appearance == Appearance::System {
                Appearance::System.apply(window, cx);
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
        Self {
            vaults,
            current,
            screen,
            last_activity: Clock::now(),
            warnings,
            sidebar_collapsed: false,
            collapsed_folders: HashSet::new(),
            selected_folder: None,
            trash_open: false,
            appearance,
            _auto_lock: auto_lock,
            _system_lock: system_lock,
            shortcuts,
            _shortcut_interceptor: shortcut_interceptor,
            _appearance_changed: appearance_changed,
            secure_input,
            _activation_changed: activation_changed,
            copied: None,
            _clipboard_clear: None,
            _on_app_quit: on_app_quit,
        }
    }

    /// Guarda lo pendiente, borra el portapapeles si sigue intacto, desactiva la entrada
    /// segura y borra el baúl de memoria antes de cerrar el proceso. Idempotente: puede
    /// ejecutarse al cerrar la ventana y de nuevo en `on_app_quit`.
    fn prepare_to_quit(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        self.clear_clipboard();
        let _ = self.secure_input.set(false);
        synthetic_input::set_vault_open(false);
        self.screen = Screen::Closing;
    }

    // ---------- Bloqueo y desbloqueo ----------

    fn locked_screen(
        creating: bool,
        names: Vec<String>,
        vault_path: Option<&FsPath>,
        error: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Box<Locked> {
        // El primer baúl se llama como el de siempre, salvo que se cambie.
        let first = names.is_empty();
        let health = if creating {
            VaultHealth::default()
        } else {
            vault_path.map(inspect_vault_health).unwrap_or_default()
        };
        let name = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder("Nombre del baúl");
            if first {
                s.default_value(vaults::DEFAULT_NAME)
            } else {
                s
            }
        });
        let password = password_input(
            if creating {
                "Elige una contraseña"
            } else {
                "Contraseña"
            },
            window,
            cx,
        );
        let confirm = password_input("Repite la contraseña", window, cx);
        let on_enter = |this: &mut Self,
                        _: &Entity<InputState>,
                        ev: &InputEvent,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            match ev {
                InputEvent::PressEnter { .. } => this.submit_password(window, cx),
                InputEvent::Change => this.update_strength(cx),
                _ => {}
            }
        };
        let subs = vec![
            cx.subscribe_in(&name, window, on_enter),
            cx.subscribe_in(&password, window, on_enter),
            cx.subscribe_in(&confirm, window, on_enter),
        ];
        if creating && !first {
            name.update(cx, |s, cx| s.focus(window, cx));
        } else {
            password.update(cx, |s, cx| s.focus(window, cx));
        }
        Box::new(Locked {
            creating,
            names,
            name,
            password,
            confirm,
            error: error.or(health.error),
            notice: health.notice,
            strength: None,
            has_valid_backup: health.has_valid_backup,
            offer_recovery: health.damaged && health.has_valid_backup,
            recovering: false,
            busy: false,
            _subs: subs,
        })
    }

    fn set_recovery_mode(&mut self, recovering: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Locked(locked) = &mut self.screen else {
            return;
        };
        if locked.busy || locked.creating {
            return;
        }
        locked.recovering = recovering && locked.has_valid_backup;
        locked.error = None;
        locked.password.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Locked(locked) = &mut self.screen else {
            return;
        };
        if locked.busy {
            return;
        }
        let password = Zeroizing::new(locked.password.read(cx).value().to_string());
        let creating = locked.creating;
        let recovering = !creating && locked.recovering;
        let name = if creating {
            match self
                .vaults
                .validate_new_name(locked.name.read(cx).value().as_ref())
            {
                Ok(name) => name,
                Err(e) => {
                    locked.error = Some(e.into());
                    cx.notify();
                    return;
                }
            }
        } else {
            self.current.clone()
        };

        if password.is_empty() {
            return;
        }
        if creating {
            if password.chars().count() < MIN_PASSWORD_CHARS {
                locked.error =
                    Some(format!("Usa al menos {MIN_PASSWORD_CHARS} caracteres.").into());
                cx.notify();
                return;
            }
            let confirm = Zeroizing::new(locked.confirm.read(cx).value().to_string());
            if *confirm != *password {
                locked.error = Some("Las contraseñas no coinciden.".into());
                cx.notify();
                return;
            }
        }

        locked.busy = true;
        locked.error = None;
        locked.notice = None;
        cx.notify();

        // Argon2 tarda unos cientos de milisegundos: fuera del hilo de la interfaz.
        let path = self.vaults.path(&name);
        let work = cx.background_executor().spawn(async move {
            if creating {
                Vault::create(path, password.as_bytes()).map(UnlockOutcome::Opened)
            } else if recovering {
                Vault::recover_from_backup(path, password.as_bytes()).map(|r| match r {
                    Recovery::MainWasValid(v) => UnlockOutcome::MainWasValid(v),
                    Recovery::RestoredFromBackup(v) => UnlockOutcome::RestoredFromBackup(v),
                })
            } else {
                Vault::open(path, password.as_bytes()).map(UnlockOutcome::Opened)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                this.finish_unlock(result, name, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_unlock(
        &mut self,
        result: Result<UnlockOutcome, VaultError>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(outcome) => {
                let (mut vault, recovery_status) = match outcome {
                    UnlockOutcome::Opened(v) => (v, None),
                    UnlockOutcome::MainWasValid(v) => (
                        v,
                        Some(
                            "El baúl principal estaba sano y se ha abierto sin tocar la copia .bak",
                        ),
                    ),
                    UnlockOutcome::RestoredFromBackup(v) => (
                        v,
                        Some("Baúl restaurado desde la copia de seguridad (.bak)"),
                    ),
                };
                self.last_activity = Clock::now();
                // Se recuerda para la próxima vez; si no se puede, no pasa nada.
                let _ = self.vaults.remember(&name);
                self.current = name;
                // Con el baúl abierto, solo vale el teclado y el ratón reales.
                synthetic_input::set_vault_open(true);
                // Lo que lleva más de 30 días en la papelera se borra del todo.
                let purge_status = match vault.purge_trash(TRASH_MAX_AGE.as_secs()) {
                    0 => None,
                    n => Some(match vault.save() {
                        Ok(()) if n == 1 => {
                            "Se ha borrado del todo 1 nota que llevaba 30 días en la papelera"
                                .to_string()
                        }
                        Ok(()) => format!(
                            "Se han borrado del todo {n} notas que llevaban 30 días en la papelera"
                        ),
                        Err(e) => format!("Error al vaciar la papelera: {e}"),
                    }),
                };
                let status: SharedString = match (recovery_status, purge_status) {
                    (Some(r), Some(p)) => format!("{r} · {p}").into(),
                    (Some(r), None) => r.into(),
                    (None, Some(p)) => p.into(),
                    (None, None) => "".into(),
                };
                let first = first_note(&vault);
                let filter = cx
                    .new(|cx| InputState::new(window, cx).placeholder("Buscar en todas las notas"));
                let filter_subs = vec![cx.subscribe_in(
                    &filter,
                    window,
                    |this, _, ev: &InputEvent, window, cx| match ev {
                        // Lo que se está escribiendo en la nota abierta cuenta ya.
                        InputEvent::Change => {
                            this.flush(cx);
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => this.step_note(true, window, cx),
                        _ => {}
                    },
                )];
                self.screen = Screen::Unlocked(Box::new(Unlocked {
                    vault,
                    editor: None,
                    status,
                    pending_save: None,
                    password_form: None,
                    shortcuts_panel: None,
                    vault_panel: None,
                    import_panel: None,
                    share_panel: None,
                    viewer: None,
                    search: None,
                    renaming: None,
                    filter,
                    _filter_subs: filter_subs,
                }));
                if let Some(id) = first {
                    self.open_note(id, window, cx);
                }
            }
            Err(e) => {
                let (creating, was_recovering) = match &self.screen {
                    Screen::Locked(l) => (l.creating, l.recovering),
                    _ => (false, false),
                };
                let msg = match &e {
                    VaultError::WrongPasswordOrCorrupted if was_recovering => {
                        "Contraseña incorrecta, o tanto el baúl como la copia .bak están dañados."
                            .to_string()
                    }
                    VaultError::WrongPasswordOrCorrupted => {
                        "Contraseña incorrecta o baúl dañado.".to_string()
                    }
                    VaultError::AlreadyOpen => {
                        "Este baúl ya está abierto en otra ventana de notes. Ciérrala o bloquéala \
                         allí antes de abrirlo aquí."
                            .to_string()
                    }
                    VaultError::UnsupportedVersion(v) => {
                        format!(
                            "Este baúl es de una versión más nueva ({v}). Actualiza notes para abrirlo."
                        )
                    }
                    other => other.to_string(),
                };
                let path = self.vaults.path(&name);
                let can_recover = !creating
                    && !matches!(
                        e,
                        VaultError::AlreadyOpen | VaultError::UnsupportedVersion(_)
                    )
                    && Vault::has_valid_backup(&path);
                // Pantalla nueva: el campo con la contraseña fallida se descarta entero.
                let mut locked = Self::locked_screen(
                    creating,
                    self.vaults.list(),
                    (!creating).then_some(path.as_path()),
                    Some(msg.into()),
                    window,
                    cx,
                );
                if can_recover {
                    locked.offer_recovery = true;
                    locked.recovering = was_recovering;
                }
                self.screen = Screen::Locked(locked);
            }
        }
        cx.notify();
    }

    /// Guarda lo pendiente, suelta el baúl (se borra de memoria) y vuelve a pedir contraseña.
    fn lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        self.clear_clipboard();
        synthetic_input::set_vault_open(false);
        self.show_lock_screen(false, window, cx);
    }

    /// Bloqueo pedido por el sistema: solo si el baúl está abierto, y diciendo por qué.
    fn lock_because(
        &mut self,
        reason: system_lock::Reason,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matches!(self.screen, Screen::Unlocked(_)) {
            return;
        }
        self.lock(window, cx);
        if let Screen::Locked(locked) = &mut self.screen {
            locked.notice = Some(reason.message().into());
        }
    }

    fn show_lock_screen(&mut self, creating: bool, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.vaults.path(&self.current);
        self.screen = Screen::Locked(Self::locked_screen(
            creating,
            self.vaults.list(),
            (!creating).then_some(path.as_path()),
            None,
            window,
            cx,
        ));
        cx.notify();
    }

    /// Elige otro baúl en la pantalla de bloqueo.
    fn select_vault(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(&self.screen, Screen::Locked(l) if !l.busy) {
            self.current = name;
            self.show_lock_screen(false, window, cx);
        }
    }

    // ---------- Cambio de contraseña ----------

    /// Abre el formulario con campos nuevos (también tras un error, para descartar lo
    /// escrito).
    fn open_password_form(
        &mut self,
        error: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush(cx);
        let current = password_input("Contraseña actual", window, cx);
        let new = password_input("Contraseña nueva", window, cx);
        let confirm = password_input("Repite la contraseña nueva", window, cx);
        let on_enter = |this: &mut Self,
                        _: &Entity<InputState>,
                        ev: &InputEvent,
                        window: &mut Window,
                        cx: &mut Context<Self>| {
            match ev {
                InputEvent::PressEnter { .. } => this.submit_password_change(window, cx),
                InputEvent::Change => this.update_strength(cx),
                _ => {}
            }
        };
        let subs = vec![
            cx.subscribe_in(&current, window, on_enter),
            cx.subscribe_in(&new, window, on_enter),
            cx.subscribe_in(&confirm, window, on_enter),
        ];
        current.update(cx, |s, cx| s.focus(window, cx));

        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.shortcuts_panel = None;
        u.vault_panel = None;
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        u.password_form = Some(PasswordForm {
            current,
            new,
            confirm,
            error,
            strength: None,
            busy: false,
            _subs: subs,
        });
        cx.notify();
    }

    /// Vuelve a medir la contraseña nueva (al crear un baúl o al cambiarla) mientras se
    /// escribe (ver password_strength.rs). El nombre del baúl cuenta como palabra fácil.
    fn update_strength(&mut self, cx: &mut Context<Self>) {
        match &mut self.screen {
            Screen::Locked(l) if l.creating => {
                let name = l.name.read(cx).value();
                let password = l.password.read(cx).value();
                l.strength = password_strength::measure(&password, &[&name]);
            }
            Screen::Unlocked(u) => {
                if let Some(form) = &mut u.password_form {
                    let password = form.new.read(cx).value();
                    form.strength = password_strength::measure(&password, &[&self.current]);
                }
            }
            _ => return,
        }
        cx.notify();
    }

    fn close_password_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.password_form.as_ref().is_none_or(|f| f.busy) {
            return;
        }
        u.password_form = None;
        if let Some(editor) = &u.editor {
            editor.body.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    fn password_change_running(&self) -> bool {
        matches!(&self.screen, Screen::Unlocked(u)
            if u.password_form.as_ref().is_some_and(|f| f.busy))
    }

    fn submit_password_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(form) = &mut u.password_form else {
            return;
        };
        if form.busy {
            return;
        }
        let current = Zeroizing::new(form.current.read(cx).value().to_string());
        let new = Zeroizing::new(form.new.read(cx).value().to_string());
        let confirm = Zeroizing::new(form.confirm.read(cx).value().to_string());

        let problem: Option<SharedString> = if current.is_empty() {
            Some("Escribe la contraseña actual.".into())
        } else if new.chars().count() < MIN_PASSWORD_CHARS {
            Some(
                format!("La nueva contraseña necesita al menos {MIN_PASSWORD_CHARS} caracteres.")
                    .into(),
            )
        } else if *confirm != *new {
            Some("Las contraseñas nuevas no coinciden.".into())
        } else if *new == *current {
            Some("La contraseña nueva es igual a la actual.".into())
        } else {
            None
        };
        if let Some(problem) = problem {
            form.error = Some(problem);
            cx.notify();
            return;
        }

        form.busy = true;
        form.error = None;
        cx.notify();

        // Identifica este formulario: si se cierra o se sustituye mientras corre Argon2
        // (p. ej. al bloquear), el resultado se descarta.
        let form_id = form.current.entity_id();
        let change = u.vault.begin_password_change();
        let work = cx
            .background_executor()
            .spawn(async move { change.prepare(current.as_bytes(), new.as_bytes()) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            this.update_in(cx, |this, window, cx| {
                this.finish_password_change(form_id, result, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_password_change(
        &mut self,
        form_id: EntityId,
        result: Result<NewKeys, VaultError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.password_form.as_ref().map(|f| f.current.entity_id()) != Some(form_id) {
            return;
        }
        match result.and_then(|keys| u.vault.finish_password_change(keys)) {
            Ok(()) => {
                u.status = "Contraseña cambiada".into();
                if let Some(form) = &mut u.password_form {
                    form.busy = false;
                }
                self.close_password_form(window, cx);
            }
            Err(VaultError::OldBackupRemains(_)) => {
                u.password_form = None;
                u.status = "Contraseña cambiada".into();
                let bak = format!("{}.bak", u.vault.path().display());
                self.warnings.push(
                    format!(
                        "La contraseña se cambió, pero no se pudo borrar {bak}, que se abre \
                         con la anterior. Bórralo a mano."
                    )
                    .into(),
                );
            }
            Err(e) => {
                let msg = match e {
                    VaultError::WrongPasswordOrCorrupted => {
                        "La contraseña actual no es correcta.".to_string()
                    }
                    other => format!("No se pudo cambiar la contraseña: {other}"),
                };
                self.open_password_form(Some(msg.into()), window, cx);
            }
        }
        cx.notify();
    }

    // ---------- Edición ----------

    fn open_note(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.password_form = None;
        u.shortcuts_panel = None;
        u.vault_panel = None;
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        let Some(note) = u.vault.get(id) else {
            return;
        };
        let (title_text, body_text) = (note.title().to_string(), note.body().to_string());
        let trashed = note.in_trash();

        let title = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .placeholder("Título")
                .default_value(title_text);
            s.set_readonly(trashed, cx);
            s
        });
        let body = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx)
                .placeholder("Escribe aquí…")
                .default_value(body_text);
            s.set_readonly(trashed, cx);
            s
        });
        let body_for_enter = body.clone();
        let subs = vec![
            cx.subscribe_in(
                &title,
                window,
                move |this, _, ev: &InputEvent, window, cx| {
                    match ev {
                        InputEvent::Change => this.on_edit(window, cx),
                        // Enter en el título baja al principio del cuerpo, como en una
                        // sola hoja.
                        InputEvent::PressEnter { .. } => body_for_enter.update(cx, |s, cx| {
                            s.set_cursor_position(Position::new(0, 0), window, cx)
                        }),
                        _ => {}
                    }
                },
            ),
            cx.subscribe_in(&body, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.on_edit(window, cx);
                }
            }),
        ];

        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let images = load_images(&u.vault, id);
        u.editor = Some(Editor {
            id,
            trashed,
            title,
            body,
            dirty: false,
            images,
            _subs: subs,
        });
        // Si se estaba buscando, la búsqueda sigue en la nota recién abierta.
        self.run_search(cx);
        cx.notify();
    }

    // ---------- Búsqueda en la nota ----------

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.password_form.is_some() || u.editor.is_none() {
            return;
        }
        if let Some(search) = &u.search {
            let input = search.input.clone();
            input.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar en la nota"));
        let subs =
            vec![
                cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
                    InputEvent::Change => this.run_search(cx),
                    // Enter, siguiente coincidencia; Mayús+Enter, la anterior.
                    InputEvent::PressEnter { shift, .. } => this.step_search(!*shift, cx),
                    _ => {}
                }),
            ];
        input.update(cx, |s, cx| s.focus(window, cx));
        u.search = Some(SearchBar { input, _subs: subs });
        cx.notify();
    }

    /// Aplica el texto buscado al cuerpo de la nota y resalta las coincidencias.
    fn run_search(&mut self, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let (Some(search), Some(editor)) = (&u.search, &u.editor) else {
            return;
        };
        let query = search.input.read(cx).value().to_string();
        editor.body.update(cx, |s, cx| {
            if query.is_empty() {
                s.close_search(cx);
            } else {
                // Sin distinguir mayúsculas y minúsculas.
                s.set_search_query(query, true, cx);
            }
        });
        cx.notify();
    }

    fn step_search(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let (Some(_), Some(editor)) = (&u.search, &u.editor) else {
            return;
        };
        editor.body.update(cx, |s, cx| {
            if forward {
                s.next_search_match(cx);
            } else {
                s.previous_search_match(cx);
            }
        });
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.search.take().is_none() {
            return;
        }
        if let Some(editor) = &u.editor {
            editor.body.update(cx, |s, cx| {
                s.close_search(cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn on_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.last_activity = Clock::now();
        // Una nota de la papelera no se edita. Si su texto cambia igualmente (la
        // accesibilidad de macOS puede escribir en un campo de solo lectura), se descarta
        // volviendo a abrirla.
        if let Screen::Unlocked(u) = &self.screen
            && let Some(editor) = u.editor.as_ref().filter(|e| e.trashed)
        {
            let id = editor.id;
            self.open_note(id, window, cx);
            return;
        }
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(editor) = &mut u.editor else {
            return;
        };
        editor.dirty = true;
        u.status = "Sin guardar…".into();
        if u.search.is_some() {
            self.run_search(cx);
        }
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        // Reemplazar la tarea anterior la cancela: solo se guarda tras una pausa al escribir.
        u.pending_save = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| this.flush(cx)).ok();
        }));
        cx.notify();
    }

    /// Copia el contenido de los campos a la nota y guarda el baúl cifrado.
    fn flush(&mut self, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.pending_save = None;
        let Some(editor) = &mut u.editor else {
            return;
        };
        // Lo de una nota de la papelera nunca se guarda (ver `on_edit`).
        if !editor.dirty || editor.trashed {
            return;
        }
        let title = editor.title.read(cx).value().to_string();
        let body = editor.body.read(cx).value().to_string();
        editor.dirty = false;

        let result = u
            .vault
            .update(editor.id, title, body)
            .and_then(|()| u.vault.save());
        u.status = match result {
            Ok(()) => "Guardado y cifrado".into(),
            Err(e) => format!("Error al guardar: {e}").into(),
        };
        cx.notify();
    }

    /// Carpeta en la que se crean las notas nuevas: la seleccionada, si sigue existiendo.
    fn current_folder(&self) -> Option<FolderId> {
        let Screen::Unlocked(u) = &self.screen else {
            return None;
        };
        self.selected_folder
            .filter(|&f| u.vault.folder(f).is_some())
    }

    fn new_note(&mut self, folder: Option<FolderId>, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        // Una nota nueva no coincide con nada: si no, desaparecería de la lista.
        self.clear_filter(window, cx);
        self.flush(cx);
        if let Some(f) = folder {
            self.collapsed_folders.remove(&f);
            self.selected_folder = Some(f);
        }
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let result = u
            .vault
            .add(String::new(), String::new())
            .and_then(|id| u.vault.move_note(id, folder).map(|()| id))
            .and_then(|id| u.vault.save().map(|()| id));
        match result {
            Ok(id) => {
                self.open_note(id, window, cx);
                if let Screen::Unlocked(u) = &self.screen
                    && let Some(editor) = &u.editor
                {
                    editor.title.update(cx, |s, cx| s.focus(window, cx));
                }
            }
            Err(e) => {
                u.status = format!("Error al crear la nota: {e}").into();
                cx.notify();
            }
        }
    }

    /// Retroceso al principio del cuerpo, o flecha arriba en su primera línea, sube al
    /// final del título: título y cuerpo se comportan como una sola hoja.
    fn on_body_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(editor) = &u.editor else {
            return;
        };
        let key = ev.keystroke.key.as_str();
        if !matches!(key, "backspace" | "up") || ev.keystroke.modifiers.modified() {
            return;
        }
        let body = editor.body.read(cx);
        let at_start = body.selected_range().is_empty() && body.cursor() == 0;
        let first_line = body.selected_range().is_empty() && body.cursor_position().line == 0;
        if (key == "backspace" && at_start) || (key == "up" && first_line) {
            let title = editor.title.clone();
            let end = title.read(cx).value().chars().count() as u32;
            title.update(cx, |s, cx| {
                s.set_cursor_position(Position::new(0, end), window, cx)
            });
            cx.stop_propagation();
        }
    }

    fn open_id(&self) -> Option<NoteId> {
        match &self.screen {
            Screen::Unlocked(u) => u.editor.as_ref().map(|e| e.id),
            Screen::Locked(_) | Screen::Closing => None,
        }
    }

    /// Cambia el baúl con `change`, lo guarda y deja el resultado en la barra de estado.
    fn change_vault(
        &mut self,
        done: impl Into<SharedString>,
        change: impl FnOnce(&mut Vault) -> Result<(), VaultError>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.flush(cx);
        let Screen::Unlocked(u) = &mut self.screen else {
            return false;
        };
        let result = change(&mut u.vault).and_then(|()| u.vault.save());
        let ok = result.is_ok();
        u.status = match result {
            Ok(()) => done.into(),
            Err(e) => format!("Error: {e}").into(),
        };
        cx.notify();
        ok
    }

    /// Abre la nota más reciente que no está en la papelera, o ninguna.
    fn open_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.editor = None;
        u.pending_save = None;
        match first_note(&u.vault) {
            Some(id) => self.open_note(id, window, cx),
            None => cx.notify(),
        }
    }

    /// Manda la nota abierta a la papelera.
    fn trash_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        if self.change_vault("Nota movida a la papelera", |v| v.trash(id), cx) {
            self.open_first(window, cx);
        }
    }

    fn restore_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        if self.change_vault("Nota restaurada", |v| v.restore(id), cx) {
            // Volver a abrirla la hace editable.
            self.open_note(id, window, cx);
        }
    }

    /// Borra del todo la nota abierta (solo desde la papelera).
    fn delete_current_forever(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        if self.change_vault("Nota borrada del todo", |v| v.delete(id), cx) {
            self.open_first(window, cx);
        }
    }

    fn empty_trash(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut count = 0;
        self.change_vault(
            "Papelera vaciada",
            |v| {
                count = v.empty_trash();
                Ok(())
            },
            cx,
        );
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        if count > 0 && u.editor.as_ref().is_some_and(|e| e.trashed) {
            self.open_first(window, cx);
        }
    }

    /// Una nota soltada en una carpeta, entre las sueltas o en la papelera. Sacarla de la
    /// papelera la restaura; meterla, la elimina (se puede recuperar).
    fn drop_note(
        &mut self,
        id: NoteId,
        target: DropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.password_change_running() {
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
                done = "Nota movida a la papelera".into();
                self.change_vault(done, |v| v.trash(id), cx)
            }
            DropTarget::Folder(f) => {
                if folder == Some(f) && !trashed {
                    return;
                }
                let name = u.vault.folder(f).map(|f| f.name().to_string());
                let name = name.unwrap_or_default();
                done = if trashed {
                    format!("Nota restaurada en «{name}»")
                } else {
                    format!("Nota movida a «{name}»")
                };
                self.collapsed_folders.remove(&f);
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
                    "Nota restaurada".into()
                } else {
                    "Nota sacada de su carpeta".into()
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
        match target {
            // La nota abierta se fue a la papelera: abrir otra.
            DropTarget::Trash if was_open => self.open_first(window, cx),
            // Volver a abrirla la hace editable si venía de la papelera.
            _ if was_open && trashed => self.open_note(id, window, cx),
            _ => {}
        }
    }

    /// Fija la nota abierta arriba de su lista, o la suelta.
    fn toggle_pin_current(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let pinned = u.vault.get(id).is_some_and(|n| n.pinned());
        let done = if pinned {
            "Nota sin fijar"
        } else {
            "Nota fijada arriba"
        };
        self.change_vault(done, |v| v.set_pinned(id, !pinned), cx);
    }

    /// Cambia el orden de la lista; se guarda en el baúl.
    fn set_sort_order(&mut self, sort: SortOrder, cx: &mut Context<Self>) {
        let done = format!("Notas ordenadas por {}", sort_label(sort).to_lowercase());
        self.change_vault(
            done,
            |v| {
                v.set_sort_order(sort);
                Ok(())
            },
            cx,
        );
    }

    fn move_current(&mut self, folder: Option<FolderId>, cx: &mut Context<Self>) {
        let Some(id) = self.open_id() else {
            return;
        };
        let done = match folder {
            Some(_) => "Nota movida de carpeta",
            None => "Nota sacada de la carpeta",
        };
        if self.change_vault(done, |v| v.move_note(id, folder), cx)
            && let Some(f) = folder
        {
            self.collapsed_folders.remove(&f);
        }
    }

    // ---------- Carpetas ----------

    fn toggle_folder(&mut self, id: FolderId, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &self.screen
            && u.renaming.as_ref().is_some_and(|r| r.folder == id)
        {
            return;
        }
        if !self.collapsed_folders.remove(&id) {
            self.collapsed_folders.insert(id);
        }
        cx.notify();
    }

    /// Selecciona una carpeta (y la despliega), o quita la selección si ya lo estaba.
    fn select_folder(&mut self, id: FolderId, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &self.screen
            && u.renaming.as_ref().is_some_and(|r| r.folder == id)
        {
            return;
        }
        if self.selected_folder == Some(id) {
            self.selected_folder = None;
        } else {
            self.selected_folder = Some(id);
            self.collapsed_folders.remove(&id);
        }
        cx.notify();
    }

    fn toggle_trash(&mut self, cx: &mut Context<Self>) {
        self.trash_open = !self.trash_open;
        cx.notify();
    }

    /// Crea una carpeta y deja su nombre listo para escribir.
    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut created = None;
        self.change_vault(
            "Carpeta creada",
            |v| {
                created = Some(v.add_folder("Nueva carpeta".into())?);
                Ok(())
            },
            cx,
        );
        if let Some(id) = created {
            self.selected_folder = Some(id);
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
            self.change_vault("Nombre cambiado", |v| v.rename_folder(id, name), cx);
        }
        cx.notify();
    }

    /// Elimina una carpeta; sus notas van a la papelera.
    fn delete_folder(&mut self, id: FolderId, window: &mut Window, cx: &mut Context<Self>) {
        let count = match &self.screen {
            Screen::Unlocked(u) => u
                .vault
                .notes()
                .iter()
                .filter(|n| n.folder() == Some(id) && !n.in_trash())
                .count(),
            Screen::Locked(_) | Screen::Closing => return,
        };
        let done = match count {
            0 => "Carpeta eliminada".to_string(),
            1 => "Carpeta eliminada; su nota está en la papelera".to_string(),
            n => format!("Carpeta eliminada; sus {n} notas están en la papelera"),
        };
        if self.change_vault(done, |v| v.delete_folder(id), cx) {
            self.collapsed_folders.remove(&id);
            if self.selected_folder == Some(id) {
                self.selected_folder = None;
            }
            // Si la nota abierta estaba en la carpeta, ahora está en la papelera.
            if let Screen::Unlocked(u) = &self.screen
                && let Some(editor) = &u.editor
                && !editor.trashed
                && u.vault.get(editor.id).is_some_and(|n| n.in_trash())
            {
                self.open_first(window, cx);
            }
        }
    }

    fn set_appearance(
        &mut self,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance = appearance;
        appearance.apply(window, cx);
        if let Err(e) = appearance.save(&settings_path(self.vaults.dir()))
            && let Screen::Unlocked(u) = &mut self.screen
        {
            u.status = format!("No se pudo guardar la apariencia: {e}").into();
        }
        cx.notify();
    }

    /// Cambia el tiempo de autobloqueo de este baúl y lo guarda dentro, cifrado.
    fn set_auto_lock(&mut self, secs: Option<u32>, cx: &mut Context<Self>) {
        self.last_activity = Clock::now();
        let done = format!("Autobloqueo: {}", auto_lock::label(secs).to_lowercase());
        self.change_vault(
            done,
            |vault| {
                vault.set_auto_lock_secs(secs);
                Ok(())
            },
            cx,
        );
    }

    // ---------- Cambiar el nombre del baúl o eliminarlo ----------

    fn open_vault_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        let current = self.current.clone();
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Nombre del baúl")
                .default_value(current.clone())
        });
        let confirm =
            cx.new(|cx| InputState::new(window, cx).placeholder(format!("Escribe «{current}»")));
        let subs = vec![
            cx.subscribe_in(&name, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.rename_vault(window, cx);
                }
            }),
            cx.subscribe_in(&confirm, window, |this, _, ev: &InputEvent, window, cx| {
                match ev {
                    InputEvent::PressEnter { .. } => this.delete_vault(window, cx),
                    // Para activar el botón de eliminar en cuanto el nombre coincide.
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            }),
        ];
        name.update(cx, |s, cx| s.focus(window, cx));
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.password_form = None;
        u.shortcuts_panel = None;
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        u.search = None;
        u.vault_panel = Some(VaultPanel {
            name,
            confirm,
            message: None,
            _subs: subs,
        });
        cx.notify();
    }

    fn close_vault_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.vault_panel = None;
        if let Some(editor) = &u.editor {
            editor.body.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// Cambia el nombre del baúl abierto: su archivo y su copia `.bak` (ver
    /// `Vault::move_to`). El contenido no cambia.
    fn rename_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(panel) = &mut u.vault_panel else {
            return;
        };
        let typed = panel.name.read(cx).value().to_string();
        if typed.trim() == self.current {
            return;
        }
        let result = self
            .vaults
            .validate_new_name(&typed)
            .map_err(String::from)
            .and_then(|new| {
                u.vault
                    .move_to(self.vaults.path(&new))
                    .map(|()| new)
                    .map_err(|e| format!("No se pudo cambiar el nombre: {e}"))
            });
        panel.message = Some(match result {
            Ok(new) => {
                let _ = self.vaults.remember(&new);
                let old = std::mem::replace(&mut self.current, new.clone());
                panel.confirm.update(cx, |s, cx| {
                    s.set_placeholder(format!("Escribe «{new}»"), window, cx)
                });
                (format!("«{old}» ahora se llama «{new}».").into(), false)
            }
            Err(e) => (e.into(), true),
        });
        cx.notify();
    }

    /// Elimina el baúl abierto: lo bloquea y manda su archivo y su `.bak` a la Papelera
    /// del sistema, cifrados. Hace falta haber escrito su nombre (y, por el filtro de entrada
    /// sintética, con el teclado real).
    fn delete_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(panel) = &u.vault_panel else {
            return;
        };
        if panel.confirm.read(cx).value().trim() != self.current {
            return;
        }
        let path = u.vault.path().to_path_buf();
        let attachments = u.vault.attachments_dir();
        let name = self.current.clone();
        // Bloquear primero: guarda lo pendiente y borra la clave y las notas de memoria.
        self.lock(window, cx);
        let bak = {
            let mut s = path.clone().into_os_string();
            s.push(".bak");
            std::path::PathBuf::from(s)
        };
        let result = crate::trash::move_to_trash(&path)
            .and_then(|()| crate::trash::move_to_trash(&bak))
            .and_then(|()| crate::trash::move_to_trash(&attachments));
        let notice = match result {
            Ok(()) => {
                // El archivo `.lock` está vacío y solo sirve mientras el baúl existe.
                let _ = std::fs::remove_file(Vault::lock_path(&path));
                let names = self.vaults.list();
                self.current = names
                    .first()
                    .cloned()
                    .unwrap_or_else(|| vaults::DEFAULT_NAME.to_string());
                let creating = names.is_empty();
                self.show_lock_screen(creating, window, cx);
                let trash_name = if cfg!(target_os = "macos") {
                    "la Papelera del Mac"
                } else {
                    "la Papelera"
                };
                format!(
                    "«{name}» está en {trash_name}, cifrado. Se puede recuperar desde allí hasta \
                     que la vacíes."
                )
            }
            Err(e) => format!("No se pudo eliminar «{name}»: {e}."),
        };
        if let Screen::Locked(locked) = &mut self.screen {
            locked.notice = Some(notice.into());
        }
        cx.notify();
    }

    // ---------- Copias ----------

    /// Guarda una copia cifrada del baúl abierto donde elija el usuario.
    fn export_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let dir = Self::export_dir();
        let suggested = format!("{} copia {}.vault", self.current, today());
        let answer = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = answer.await else {
                return;
            };
            this.update(cx, |this, cx| this.finish_export(&dest, cx))
                .ok();
        })
        .detach();
    }

    fn finish_export(&mut self, dest: &FsPath, cx: &mut Context<Self>) {
        // Si entretanto se bloqueó, no hay nada que copiar.
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let result = u.vault.save_copy(dest);
        if let Some(panel) = &mut u.vault_panel {
            panel.message = Some(match result {
                Ok(()) => (
                    format!("Copia guardada en {}", dest.display()).into(),
                    false,
                ),
                Err(e) => (format!("No se pudo guardar la copia: {e}").into(), true),
            });
        }
        cx.notify();
    }

    /// Añade a los baúles una copia elegida por el usuario y la deja elegida para abrir.
    fn import_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Abrir".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(src) = paths.into_iter().next() else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.finish_import(&src, window, cx))
                .ok();
        })
        .detach();
    }

    fn finish_import(&mut self, src: &FsPath, window: &mut Window, cx: &mut Context<Self>) {
        // Solo desde la pantalla de bloqueo.
        if !matches!(&self.screen, Screen::Locked(l) if !l.busy) {
            return;
        }
        match self.vaults.import(src) {
            Ok(name) => {
                self.current = name.clone();
                self.show_lock_screen(false, window, cx);
                if let Screen::Locked(locked) = &mut self.screen {
                    locked.notice = Some(
                        format!("Se ha añadido «{name}» desde la copia. Ábrelo con su contraseña.")
                            .into(),
                    );
                }
            }
            Err(e) => {
                if let Screen::Locked(locked) = &mut self.screen {
                    locked.error = Some(e.into());
                }
            }
        }
        cx.notify();
    }

    // ---------- Adjuntos ----------

    /// Elige archivos para adjuntarlos a la nota abierta.
    fn attach_files_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Adjuntar".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| this.attach_files(paths, window, cx))
                .ok();
        })
        .detach();
    }

    /// Adjunta archivos a la nota abierta (desde el diálogo o arrastrados del Finder).
    fn attach_files(&mut self, paths: Vec<PathBuf>, _: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(editor) = &u.editor else {
            return;
        };
        if editor.trashed {
            u.status = "Restaura la nota para adjuntarle archivos".into();
            cx.notify();
            return;
        }
        let note = editor.id;
        let mut added = 0;
        let mut problems = Vec::new();
        for path in &paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "archivo".into());
            let result = crate::attachments::read_for_attaching(path).and_then(|data| {
                u.vault
                    .add_attachment(note, name.clone(), &data)
                    .map_err(|e| e.to_string())
            });
            match result {
                Ok(_) => added += 1,
                Err(e) => problems.push(format!("{name}: {e}")),
            }
        }
        let saved = if added > 0 { u.vault.save() } else { Ok(()) };
        u.status = match (saved, problems.is_empty()) {
            (Err(e), _) => format!("Error al guardar: {e}").into(),
            (Ok(()), true) if added == 1 => "Archivo adjuntado".into(),
            (Ok(()), true) => format!("{added} archivos adjuntados").into(),
            (Ok(()), false) => {
                format!("Adjuntados {added}; no se pudo con {}", problems.join("; ")).into()
            }
        };
        self.reload_images();
        cx.notify();
    }

    /// Vuelve a descifrar las imágenes de la nota abierta (tras añadir o quitar).
    fn reload_images(&mut self) {
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(editor) = &mut u.editor
        {
            editor.images = load_images(&u.vault, editor.id);
        }
    }

    fn remove_attachment(&mut self, note: NoteId, id: AttachmentId, cx: &mut Context<Self>) {
        if self.change_vault("Adjunto quitado", |v| v.remove_attachment(note, id), cx) {
            if let Screen::Unlocked(u) = &mut self.screen
                && u.viewer == Some((note, id))
            {
                u.viewer = None;
            }
            self.reload_images();
            cx.notify();
        }
    }

    /// Guarda una copia sin cifrar de un adjunto donde elija el usuario.
    fn save_attachment_copy(
        &mut self,
        note: NoteId,
        id: AttachmentId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(name) = u
            .vault
            .get(note)
            .and_then(|n| n.attachments().iter().find(|a| a.id() == id))
            .map(|a| a.name().to_string())
        else {
            return;
        };
        let answer = cx.prompt_for_new_path(&Self::export_dir(), Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = answer.await else {
                return;
            };
            this.update(cx, |this, cx| {
                this.finish_save_attachment(note, id, &dest, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_save_attachment(
        &mut self,
        note: NoteId,
        id: AttachmentId,
        dest: &FsPath,
        cx: &mut Context<Self>,
    ) {
        // Si entretanto se bloqueó, no se escribe nada.
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let result = u
            .vault
            .read_attachment(note, id)
            .map_err(|e| e.to_string())
            .and_then(|data| {
                crate::attachments::write_plain_copy(dest, &data).map_err(|e| e.to_string())
            });
        u.status = match result {
            Ok(()) => format!(
                "Copia sin cifrar guardada en {}. Bórrala cuando ya no la necesites.",
                dest.display()
            )
            .into(),
            Err(e) => format!("No se pudo guardar la copia: {e}").into(),
        };
        cx.notify();
    }

    fn open_viewer(&mut self, note: NoteId, id: AttachmentId, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen {
            u.password_form = None;
            u.shortcuts_panel = None;
            u.vault_panel = None;
            u.import_panel = None;
            u.share_panel = None;
            u.viewer = Some((note, id));
            cx.notify();
        }
    }

    fn close_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen {
            u.viewer = None;
            if let Some(editor) = &u.editor {
                editor.body.update(cx, |s, cx| s.focus(window, cx));
            }
            cx.notify();
        }
    }

    // ---------- Compartir una nota ----------

    fn open_share_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        let Some(note) = self.open_id() else {
            return;
        };
        let password = password_input("Contraseña para quien lo reciba", window, cx);
        let confirm = password_input("Repite la contraseña", window, cx);
        let subs = vec![
            cx.subscribe_in(
                &password,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => this.update_share_strength(cx),
                    InputEvent::PressEnter { .. } => this.share_encrypted(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(&confirm, window, |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.share_encrypted(window, cx);
                }
            }),
        ];
        password.update(cx, |s, cx| s.focus(window, cx));
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.password_form = None;
        u.shortcuts_panel = None;
        u.vault_panel = None;
        u.import_panel = None;
        u.search = None;
        u.share_panel = Some(SharePanel {
            note,
            password,
            confirm,
            strength: None,
            busy: false,
            message: None,
            _subs: subs,
        });
        cx.notify();
    }

    fn close_share_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        if u.share_panel.as_ref().is_some_and(|p| p.busy) {
            return;
        }
        u.share_panel = None;
        u.viewer = None;
        if let Some(editor) = &u.editor {
            editor.body.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    fn update_share_strength(&mut self, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(panel) = &mut u.share_panel
        {
            let password = panel.password.read(cx).value();
            panel.strength = password_strength::measure(&password, &[&self.current]);
            cx.notify();
        }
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

    /// Guarda la nota como un baúl cifrado nuevo, con la contraseña del panel.
    fn share_encrypted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(panel) = &mut u.share_panel else {
            return;
        };
        if panel.busy {
            return;
        }
        let password = Zeroizing::new(panel.password.read(cx).value().to_string());
        let confirm = Zeroizing::new(panel.confirm.read(cx).value().to_string());
        let problem = if password.chars().count() < MIN_PASSWORD_CHARS {
            Some(format!("Usa al menos {MIN_PASSWORD_CHARS} caracteres."))
        } else if password != confirm {
            Some("Las contraseñas no coinciden.".to_string())
        } else {
            None
        };
        if let Some(problem) = problem {
            panel.message = Some((problem.into(), true));
            cx.notify();
            return;
        }
        let Some(title) = u.vault.get(panel.note).map(|n| n.title().to_string()) else {
            return;
        };
        // La nota y sus adjuntos (cifrados), listos para el otro hilo.
        let shared = match u.vault.prepare_share(panel.note) {
            Ok(shared) => shared,
            Err(e) => {
                panel.message = Some((format!("No se pudo preparar: {e}").into(), true));
                cx.notify();
                return;
            }
        };
        let suggested = crate::share::file_name(&title, "vault");
        let answer = cx.prompt_for_new_path(&Self::export_dir(), Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = answer.await else {
                return;
            };
            let started = this.update(cx, |this, cx| this.set_share_busy(true, cx));
            if started.is_err() {
                return;
            }
            let path = dest.clone();
            // Argon2 tarda: fuera del hilo de la interfaz. La copia de la nota y la
            // contraseña se borran de memoria al terminar.
            let result = cx
                .background_executor()
                .spawn(async move {
                    let kdf = notes_core::KdfParams::recommended()?;
                    shared.write(&path, password.as_bytes(), kdf)
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.finish_share_encrypted(result, &dest, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn set_share_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(panel) = &mut u.share_panel
        {
            panel.busy = busy;
            panel.message = None;
            cx.notify();
        }
    }

    fn finish_share_encrypted(
        &mut self,
        result: Result<(), VaultError>,
        dest: &FsPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(panel) = &mut u.share_panel else {
            return;
        };
        panel.busy = false;
        panel.message = Some(match result {
            Ok(()) => {
                // La contraseña ya no hace falta en los campos.
                for input in [&panel.password, &panel.confirm] {
                    input.update(cx, |s, cx| s.set_value("", window, cx));
                }
                panel.strength = None;
                (
                    format!(
                        "Guardado en {}. Mándalo como quieras y da la contraseña por otro \
                         camino (en persona, por teléfono…). Se abre en notes con «Abrir una \
                         copia…».",
                        dest.display()
                    )
                    .into(),
                    false,
                )
            }
            Err(e) => (format!("No se pudo guardar: {e}").into(), true),
        });
        cx.notify();
    }

    /// Exporta la nota como Markdown, sin cifrar (el panel ya lo avisa).
    fn share_markdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let Some(panel) = &u.share_panel else {
            return;
        };
        let Some(note) = u.vault.get(panel.note) else {
            return;
        };
        let suggested = crate::share::file_name(note.title(), "md");
        let answer = cx.prompt_for_new_path(&Self::export_dir(), Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(dest))) = answer.await else {
                return;
            };
            this.update(cx, |this, cx| this.finish_share_markdown(&dest, cx))
                .ok();
        })
        .detach();
    }

    fn finish_share_markdown(&mut self, dest: &FsPath, cx: &mut Context<Self>) {
        // Si entretanto se bloqueó, no se escribe nada.
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(panel) = &mut u.share_panel else {
            return;
        };
        let Some(note) = u.vault.get(panel.note) else {
            return;
        };
        let text = crate::share::markdown(note.title(), note.body());
        panel.message = Some(match crate::share::write_markdown(dest, &text) {
            Ok(()) => (
                format!(
                    "Exportada sin cifrar a {}. Bórrala cuando ya no la necesites.",
                    dest.display()
                )
                .into(),
                false,
            ),
            Err(e) => (format!("No se pudo exportar: {e}").into(), true),
        });
        cx.notify();
    }

    // ---------- Importar notas ----------

    /// Elige archivos de texto o Markdown, o carpetas, y los añade como notas.
    fn import_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Importar".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            this.update_in(cx, |this, window, cx| {
                this.finish_import_notes(paths, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn finish_import_notes(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Si entretanto se bloqueó, no se importa nada.
        if !matches!(self.screen, Screen::Unlocked(_)) {
            return;
        }
        self.flush(cx);
        self.clear_filter(window, cx);
        let target = self.current_folder();
        let plan = crate::import::plan(&paths);
        let mut skipped = plan.skipped.clone();
        let mut imported = 0;
        let mut folders = Vec::new();
        let mut first = None;
        let mut error = None;
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        for (folder_name, files) in &plan.groups {
            let folder = match folder_name {
                Some(name) => match u.vault.add_folder(name.clone()) {
                    Ok(id) => {
                        folders.push(name.clone());
                        Some(id)
                    }
                    Err(e) => {
                        error = Some(e.to_string());
                        break;
                    }
                },
                None => target,
            };
            for file in files {
                match crate::import::read(file) {
                    Ok(note) => {
                        let added = u.vault.add(note.title, note.body).and_then(|id| {
                            u.vault.move_note(id, folder)?;
                            Ok(id)
                        });
                        match added {
                            Ok(id) => {
                                imported += 1;
                                first.get_or_insert(id);
                            }
                            Err(e) => skipped.push((file.clone(), e.to_string())),
                        }
                    }
                    Err(reason) => skipped.push((file.clone(), reason)),
                }
            }
        }
        if let Err(e) = u.vault.save() {
            error = Some(e.to_string());
        }
        u.status = match error {
            Some(e) => format!("Error al importar: {e}").into(),
            None => format!("Importadas {imported} notas").into(),
        };
        if let Some(id) = first {
            self.open_note(id, window, cx);
        }
        if let Screen::Unlocked(u) = &mut self.screen {
            u.import_panel = Some(ImportPanel {
                imported,
                folders,
                skipped,
                sources: paths,
            });
        }
        cx.notify();
    }

    fn close_import_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        if let Some(editor) = &u.editor {
            editor.body.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    // ---------- Atajos de teclado ----------

    /// Atiende una pulsación antes que los campos de texto. Devuelve si era un atajo (o
    /// la combinación que se estaba grabando) para que no llegue a ningún otro sitio.
    fn handle_keystroke(
        &mut self,
        k: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Screen::Unlocked(u) = &mut self.screen else {
            return false;
        };
        self.last_activity = Clock::now();
        let plain =
            !(k.modifiers.platform || k.modifiers.control || k.modifiers.alt || k.modifiers.shift);
        if let Some(panel) = &mut u.shortcuts_panel {
            if let Some(command) = panel.recording {
                panel.message = None;
                if plain && k.key == "escape" {
                    panel.recording = None;
                } else if plain && matches!(k.key.as_str(), "backspace" | "delete") {
                    panel.recording = None;
                    self.shortcuts.set(command, None);
                    panel.message = save_shortcuts(&self.shortcuts, self.vaults.dir());
                } else if let Some(shortcut) = Shortcut::from_keystroke(k) {
                    panel.recording = None;
                    let taken = self.shortcuts.set(command, Some(shortcut));
                    panel.message = save_shortcuts(&self.shortcuts, self.vaults.dir()).or(taken
                        .map(|c| {
                            format!(
                                "Se lo ha quitado a «{}», que se queda sin atajo.",
                                c.label()
                            )
                            .into()
                        }));
                } else {
                    panel.message = Some(
                        format!(
                            "Un atajo tiene que llevar {} además de otra tecla: si no, esa tecla \
                             dejaría de escribirse.",
                            crate::shortcuts::MODIFIER_NAMES
                        )
                        .into(),
                    );
                }
                cx.notify();
                return true;
            }
            if plain && k.key == "escape" {
                self.close_shortcuts_panel(window, cx);
                return true;
            }
        }
        // Esc cierra el visor de imágenes, tenga o no el foco.
        if plain && k.key == "escape" && u.viewer.is_some() {
            self.close_viewer(window, cx);
            return true;
        }
        let Some(command) = self.shortcuts.find(k) else {
            return false;
        };
        self.run_command(command, window, cx)
    }

    /// Hace lo que pide un atajo. Devuelve `false` si ahora no se puede (y la pulsación
    /// sigue su camino normal).
    fn run_command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Screen::Unlocked(u) = &self.screen else {
            return false;
        };
        // Con un formulario o un panel abierto, solo lo que no cambia de nota.
        let busy = u.password_form.is_some()
            || u.shortcuts_panel.is_some()
            || u.vault_panel.is_some()
            || u.import_panel.is_some()
            || u.share_panel.is_some()
            || u.viewer.is_some();
        let editing = u.editor.as_ref().map(|e| e.trashed);
        match command {
            Command::Lock => self.lock(window, cx),
            Command::ToggleSidebar => self.toggle_sidebar(cx),
            _ if busy => return false,
            Command::SearchAll => self.focus_filter(window, cx),
            Command::NewNote => self.new_note(self.current_folder(), window, cx),
            Command::NewFolder => self.new_folder(window, cx),
            Command::PreviousNote => self.step_note(false, window, cx),
            Command::NextNote => self.step_note(true, window, cx),
            Command::FindInNote if editing.is_some() => self.open_search(window, cx),
            Command::DeleteNote if editing == Some(false) => self.trash_current(window, cx),
            Command::FindInNote | Command::DeleteNote => return false,
        }
        true
    }

    /// Abre la nota de abajo (`down`) o de arriba en la barra lateral, contando solo las
    /// que se ven (no las de carpetas plegadas ni las de la papelera cerrada).
    fn step_note(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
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
    /// resaltar dónde aparece (la primera palabra buscada).
    fn open_result(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        self.open_note(id, window, cx);
        let Screen::Unlocked(u) = &self.screen else {
            return;
        };
        let text = u.filter.read(cx).value();
        let Some(word) = text.split_whitespace().next().map(str::to_string) else {
            return;
        };
        let filter = u.filter.clone();
        self.open_search(window, cx);
        if let Screen::Unlocked(u) = &self.screen
            && let Some(search) = &u.search
        {
            let input = search.input.clone();
            input.update(cx, |s, cx| s.set_value(word, window, cx));
            self.run_search(cx);
        }
        // El foco vuelve a la búsqueda general, para seguir escribiendo o pasar de nota.
        filter.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Pone el foco en "Buscar en todas las notas" (desplegando la barra lateral).
    fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_collapsed = false;
        if let Screen::Unlocked(u) = &self.screen {
            let filter = u.filter.clone();
            filter.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// Vacía la búsqueda general y vuelve el árbol.
    fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        for folder in sorted_folders(&u.vault) {
            let id = folder.id();
            if !self.collapsed_folders.contains(&id) {
                order.extend(
                    sorted_notes(&u.vault, |n| !n.in_trash() && n.folder() == Some(id))
                        .iter()
                        .map(|n| n.id()),
                );
            }
        }
        order.extend(
            sorted_notes(&u.vault, |n| !n.in_trash() && n.folder().is_none())
                .iter()
                .map(|n| n.id()),
        );
        if self.trash_open {
            let mut trashed = sorted_notes(&u.vault, |n| n.in_trash());
            trashed.sort_by_key(|n| std::cmp::Reverse(n.deleted_at()));
            order.extend(trashed.iter().map(|n| n.id()));
        }
        order
    }

    fn open_shortcuts_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        self.flush(cx);
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.password_form = None;
        u.vault_panel = None;
        u.import_panel = None;
        u.share_panel = None;
        u.viewer = None;
        u.search = None;
        u.shortcuts_panel = Some(ShortcutsPanel::default());
        // Que el foco salga del editor: lo que se teclee aquí no debe ir a la nota.
        window.blur(cx);
        cx.notify();
    }

    fn close_shortcuts_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        u.shortcuts_panel = None;
        if let Some(editor) = &u.editor {
            editor.body.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    fn record_shortcut(&mut self, command: Command, cx: &mut Context<Self>) {
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(panel) = &mut u.shortcuts_panel
        {
            panel.recording = Some(command);
            panel.message = None;
            cx.notify();
        }
    }

    fn reset_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.shortcuts = Shortcuts::default();
        let error = save_shortcuts(&self.shortcuts, self.vaults.dir());
        if let Screen::Unlocked(u) = &mut self.screen
            && let Some(panel) = &mut u.shortcuts_panel
        {
            panel.recording = None;
            panel.message = error.or(Some("Atajos de fábrica restaurados.".into()));
        }
        cx.notify();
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
        let Screen::Unlocked(u) = &mut self.screen else {
            return;
        };
        let Some(copied) = clipboard::copy(&text) else {
            u.status = "No se pudo copiar".into();
            cx.notify();
            return;
        };
        u.status = format!(
            "Copiado. Se borrará del portapapeles en {} segundos",
            clipboard::CLEAR_AFTER.as_secs()
        )
        .into();
        self.copied = Some(copied);
        // Reemplazar la tarea anterior la cancela: cuenta desde la última copia.
        self._clipboard_clear = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(clipboard::CLEAR_AFTER).await;
            this.update(cx, |this, _| this.clear_clipboard()).ok();
        }));
        if cut {
            // Borrar la selección como lo haría el propio campo.
            window.dispatch_action(Box::new(Backspace), cx);
        }
        cx.notify();
    }

    /// Texto seleccionado en el campo con el foco, si es uno de los de la nota.
    fn focused_selection(&self, window: &Window, cx: &App) -> Option<Zeroizing<String>> {
        let Screen::Unlocked(u) = &self.screen else {
            return None;
        };
        let inputs = [
            u.editor.as_ref().map(|e| &e.title),
            u.search.as_ref().map(|s| &s.input),
            u.renaming.as_ref().map(|r| &r.input),
            Some(&u.filter),
            u.vault_panel.as_ref().map(|p| &p.name),
            u.vault_panel.as_ref().map(|p| &p.confirm),
        ];
        for input in inputs.into_iter().flatten() {
            let state = input.read(cx);
            if state.focus_handle(cx).is_focused(window) {
                return Some(Zeroizing::new(state.selected_text().to_string()));
            }
        }
        let body = &u.editor.as_ref()?.body;
        let state = body.read(cx);
        state
            .focus_handle(cx)
            .is_focused(window)
            .then(|| Zeroizing::new(state.selected_text().to_string()))
    }

    /// Borra el portapapeles si sigue teniendo lo que se copió desde la app.
    fn clear_clipboard(&mut self) {
        self._clipboard_clear = None;
        if let Some(copied) = self.copied.take() {
            clipboard::clear_if_unchanged(copied);
        }
    }

    fn update_secure_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(warning) = self.secure_input.set(window.is_window_active()) {
            let warning: SharedString = warning.into();
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
                cx.notify();
            }
        }
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_collapsed = !self.sidebar_collapsed;
        cx.notify();
    }

    // ---------- Render ----------

    fn render_locked(&self, locked: &Locked, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let first = locked.names.is_empty();
        let (heading, button) = match (locked.creating, locked.recovering, first) {
            (true, _, true) => ("Crea tu baúl", "Crear baúl"),
            (true, _, false) => ("Crea un baúl nuevo", "Crear baúl"),
            (false, true, _) => ("Recuperar desde copia (.bak)", "Restaurar y abrir"),
            (false, false, _) => ("Baúl bloqueado", "Abrir"),
        };

        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(380.))
            .p_6()
            .rounded_lg()
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("notes"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(heading),
            );

        if locked.creating {
            card = card.child(Input::new(&locked.name)).child(
                div().text_xs().text_color(theme.muted_foreground).child(
                    "El nombre del baúl se ve sin abrirlo: es el nombre de su archivo. Si no \
                     quieres que se sepa de qué trata, usa uno neutro.",
                ),
            );
        } else {
            card = card.child(self.render_vault_picker(locked, cx));
        }

        if locked.recovering {
            card = card.child(
                div()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        "Introduce la contraseña del baúl. Si el archivo principal está dañado \
                         y la copia .bak se abre con ella, se restaurará la versión anterior. Si \
                         el baúl principal está sano, se abrirá tal cual sin tocar la copia.",
                    ),
            );
        }

        card = card.child(Input::new(&locked.password));
        if locked.creating {
            card = card
                .children(strength_meter(locked.strength.as_ref(), &theme))
                .child(Input::new(&locked.confirm))
                .child(div().text_xs().text_color(theme.muted_foreground).child(
                    "Si olvidas la contraseña, las notas no se pueden recuperar. \
                     No se guarda en ningún sitio.",
                ));
        }
        if let Some(notice) = &locked.notice
            && !locked.recovering
        {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(notice.clone()),
            );
        }
        if let Some(err) = &locked.error {
            card = card.child(div().text_sm().text_color(theme.danger).child(err.clone()));
        }

        let submit = Button::new("unlock")
            .primary()
            .label(button)
            .loading(locked.busy)
            .on_click(cx.listener(|this, _, window, cx| this.submit_password(window, cx)));
        card = if locked.creating && !first {
            // Crear otro baúl se puede cancelar y volver a los que ya hay.
            card.child(
                div()
                    .h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-new-vault")
                            .ghost()
                            .label("Cancelar")
                            .disabled(locked.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_lock_screen(false, window, cx)
                            })),
                    )
                    .child(submit),
            )
        } else if locked.creating {
            // Primera vez: también se puede empezar desde una copia (p. ej. en otro Mac).
            card.child(submit).child(
                Button::new("import-first")
                    .ghost()
                    .label("Abrir una copia…")
                    .disabled(locked.busy)
                    .on_click(cx.listener(|this, _, window, cx| this.import_vault(window, cx))),
            )
        } else if locked.recovering {
            card.child(
                div()
                    .h_flex()
                    .gap_2()
                    .justify_end()
                    .child(
                        Button::new("cancel-recovery")
                            .ghost()
                            .label("Cancelar")
                            .disabled(locked.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.set_recovery_mode(false, window, cx)
                            })),
                    )
                    .child(submit),
            )
        } else if locked.offer_recovery && locked.has_valid_backup {
            card.child(submit).child(
                Button::new("recover-backup")
                    .ghost()
                    .label("Recuperar desde copia (.bak)")
                    .disabled(locked.busy)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.set_recovery_mode(true, window, cx)),
                    ),
            )
        } else {
            card.child(submit)
        };

        let footer = if locked.creating {
            self.vaults.dir().display().to_string()
        } else {
            self.vaults.path(&self.current).display().to_string()
        };
        div()
            .v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(theme.muted)
            .child(card)
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(footer),
            )
            .into_any_element()
    }

    /// Desplegable para elegir el baúl, con la opción de crear uno nuevo.
    fn render_vault_picker(&self, locked: &Locked, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let names = locked.names.clone();
        let current = self.current.clone();
        Button::new("vault-picker")
            .outline()
            .w_full()
            .dropdown_caret(true)
            .disabled(locked.busy)
            .label(self.current.clone())
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
                for name in &names {
                    let this = this.clone();
                    let picked = name.clone();
                    menu = menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(*name == current)
                            .on_click(move |_, window, cx| {
                                let picked = picked.clone();
                                this.update(cx, |this, cx| this.select_vault(picked, window, cx))
                                    .ok();
                            }),
                    );
                }
                let for_create = this.clone();
                let for_import = this.clone();
                menu.separator()
                    .item(
                        PopupMenuItem::new("Crear baúl nuevo…")
                            .icon(Icon::new(IconName::Plus))
                            .on_click(move |_, window, cx| {
                                for_create
                                    .update(cx, |this, cx| this.show_lock_screen(true, window, cx))
                                    .ok();
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Abrir una copia…")
                            .icon(Icon::new(IconName::FolderOpen))
                            .on_click(move |_, window, cx| {
                                for_import
                                    .update(cx, |this, cx| this.import_vault(window, cx))
                                    .ok();
                            }),
                    )
            })
            .into_any_element()
    }

    fn render_unlocked(&self, u: &Unlocked, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let list = match filter_query(u, cx) {
            Some(query) => self.render_results(u, &query, cx),
            None => self.render_tree(u, cx),
        };

        let sidebar = div()
            .v_flex()
            .w(px(250.))
            .h_full()
            .flex_none()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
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
                                    "Ocultar barra lateral",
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
                                icon_button("new-folder", IconName::FolderPlus, "Nueva carpeta")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.new_folder(window, cx)
                                    })),
                            )
                            .child(
                                icon_button("new", IconName::SquarePen, "Nueva nota").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.new_note(this.current_folder(), window, cx)
                                    }),
                                ),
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
                                editor.body.update(cx, |s, cx| s.focus(window, cx));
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
                    // Soltar una nota en el hueco de la lista la deja sin carpeta (lo que
                    // cae sobre una fila lo atiende esa fila).
                    .on_drop(cx.listener(|this, dragged: &DraggedNote, window, cx| {
                        this.drop_note(dragged.id, DropTarget::Loose, window, cx)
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
                                    .label("Cambiar contraseña")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if !this.password_change_running() {
                                            this.open_password_form(None, window, cx)
                                        }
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
                            .label("Bloquear")
                            .on_click(cx.listener(|this, _, window, cx| this.lock(window, cx))),
                    ),
            );

        let content = if let Some(form) = &u.password_form {
            self.render_password_form(form, cx)
        } else if let Some(panel) = &u.shortcuts_panel {
            self.render_shortcuts_panel(panel, cx)
        } else if let Some(panel) = &u.vault_panel {
            self.render_vault_panel(panel, cx)
        } else if let Some(panel) = &u.import_panel {
            self.render_import_panel(panel, cx)
        } else if let Some(panel) = &u.share_panel {
            self.render_share_panel(panel, cx)
        } else if let Some((note, id)) = u.viewer {
            self.render_viewer(u, note, id, cx)
        } else {
            self.render_editor(u, cx)
        };
        let show_note_menu = u.password_form.is_none()
            && u.shortcuts_panel.is_none()
            && u.vault_panel.is_none()
            && u.import_panel.is_none()
            && u.share_panel.is_none()
            && u.viewer.is_none()
            && u.editor.is_some();
        let toolbar = div()
            .h_flex()
            .justify_between()
            .items_center()
            .h(px(44.))
            .flex_none()
            .px_3()
            .child(
                // Con la barra plegada, lo imprescindible sigue a mano: desplegarla,
                // crear una nota y bloquear.
                div().h_flex().gap_1().when(self.sidebar_collapsed, |d| {
                    d.child(
                        icon_button("expand", IconName::PanelLeftOpen, "Mostrar barra lateral")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                    )
                    .child(
                        icon_button("new-collapsed", IconName::SquarePen, "Nueva nota").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.new_note(this.current_folder(), window, cx)
                            }),
                        ),
                    )
                    .child(
                        icon_button("lock-collapsed", IconName::Lock, "Bloquear")
                            .on_click(cx.listener(|this, _, window, cx| this.lock(window, cx))),
                    )
                }),
            )
            .when(show_note_menu, |d| {
                d.child(
                    div()
                        .h_flex()
                        .gap_1()
                        .items_center()
                        .child(match &u.search {
                            Some(search) => self.render_search_bar(u, search, cx),
                            None => icon_button("search", IconName::Search, "Buscar en la nota")
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.open_search(window, cx)),
                                )
                                .into_any_element(),
                        })
                        .child(self.render_note_actions(u, cx)),
                )
            });
        let main = div()
            .v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            // Cmd+F: los campos de texto no tienen búsqueda propia y dejan subir la acción.
            .on_action(cx.listener(|this, _: &Search, window, cx| this.open_search(window, cx)))
            .child(toolbar)
            .child(div().flex_1().min_h_0().v_flex().child(content));
        let status_bar = div()
            .h_flex()
            .justify_between()
            .px_4()
            .py_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_t_1()
            .border_color(theme.border)
            .child(u.status.clone())
            .child(self.render_auto_lock_status(u.vault.auto_lock_secs(), cx));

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
        let appearance_icon = match current {
            Appearance::System => IconName::Monitor,
            Appearance::Light => IconName::Sun,
            Appearance::Dark => IconName::Moon,
        };
        let this = cx.entity().downgrade();
        icon_button("settings", IconName::Settings, "Ajustes")
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, window, cx| {
                let for_appearance = this.clone();
                let for_lock = this.clone();
                let for_shortcuts = this.clone();
                let for_vault = this.clone();
                let for_import = this.clone();
                let for_sort = this.clone();
                menu.submenu_with_icon(
                    Some(Icon::new(appearance_icon)),
                    "Apariencia",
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
                    Some(Icon::new(IconName::Lock)),
                    "Bloqueo automático",
                    window,
                    cx,
                    move |sub, _, _| auto_lock_items(sub, &for_lock, auto_lock),
                )
                .submenu_with_icon(
                    Some(Icon::new(IconName::ArrowUpDown)),
                    "Ordenar notas",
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
                .separator()
                .item(
                    PopupMenuItem::new("Importar notas…")
                        .icon(Icon::new(IconName::FolderOpen))
                        .on_click(move |_, window, cx| {
                            for_import
                                .update(cx, |this, cx| this.import_notes(window, cx))
                                .ok();
                        }),
                )
                .item(
                    PopupMenuItem::new("Baúl…")
                        .icon(Icon::new(IconName::Inbox))
                        .on_click(move |_, window, cx| {
                            for_vault
                                .update(cx, |this, cx| this.open_vault_panel(window, cx))
                                .ok();
                        }),
                )
                .item(
                    PopupMenuItem::new("Atajos de teclado…")
                        .icon(Icon::new(IconName::Keyboard))
                        .on_click(move |_, window, cx| {
                            for_shortcuts
                                .update(cx, |this, cx| this.open_shortcuts_panel(window, cx))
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

    fn render_search_bar(
        &self,
        u: &Unlocked,
        search: &SearchBar,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let query_empty = search.input.read(cx).value().is_empty();
        let (current, total) = u
            .editor
            .as_ref()
            .map(|e| {
                let matcher = &e.body.read(cx).search_session().matcher;
                (matcher.current(), matcher.len())
            })
            .unwrap_or((None, 0));
        let label = match current {
            _ if query_empty => String::new(),
            Some(ix) => format!("{} de {}", ix + 1, total),
            None => "Sin resultados".to_string(),
        };
        div()
            .h_flex()
            .gap_1()
            .items_center()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_search(window, cx);
                }
            }))
            .child(
                Input::new(&search.input)
                    .small()
                    .w(px(220.))
                    .prefix(Icon::new(IconName::Search).text_color(theme.muted_foreground)),
            )
            .child(
                div()
                    .min_w(px(80.))
                    .pl_1()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(label),
            )
            .child(
                icon_button("search-prev", IconName::ChevronUp, "Anterior")
                    .disabled(total == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_search(false, cx))),
            )
            .child(
                icon_button("search-next", IconName::ChevronDown, "Siguiente")
                    .disabled(total == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.step_search(true, cx))),
            )
            .child(
                icon_button("search-close", IconName::Close, "Cerrar búsqueda")
                    .on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx))),
            )
            .into_any_element()
    }

    /// Menú ⋯ con las opciones de la nota abierta.
    fn render_note_actions(&self, u: &Unlocked, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let trashed = u.editor.as_ref().is_some_and(|e| e.trashed);
        let open_note = u.editor.as_ref().and_then(|e| u.vault.get(e.id));
        let current = open_note.and_then(|n| n.folder());
        let pinned = open_note.is_some_and(|n| n.pinned());
        let folders: Vec<(FolderId, SharedString)> = sorted_folders(&u.vault)
            .into_iter()
            .map(|f| (f.id(), f.name().to_string().into()))
            .collect();
        let trash_icon = move || Icon::new(IconName::Trash).text_color(theme.danger);

        icon_button("note-menu", IconName::Ellipsis, "Opciones de la nota")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, window, cx| {
                let on = |f: fn(&mut NotesApp, &mut Window, &mut Context<NotesApp>)| {
                    let this = this.clone();
                    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        this.update(cx, |this, cx| f(this, window, cx)).ok();
                    }
                };
                if trashed {
                    return menu
                        .item(
                            PopupMenuItem::new("Restaurar")
                                .icon(Icon::new(IconName::Undo2))
                                .on_click(on(Self::restore_current)),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new("Borrar del todo")
                                .icon(trash_icon())
                                .danger()
                                .on_click(on(Self::delete_current_forever)),
                        );
                }
                let mut menu = menu
                    .item(if pinned {
                        PopupMenuItem::new("Dejar de fijar")
                            .icon(Icon::new(IconName::PinOff))
                            .on_click(on(Self::toggle_pin_current))
                    } else {
                        PopupMenuItem::new("Fijar arriba")
                            .icon(Icon::new(IconName::Pin))
                            .on_click(on(Self::toggle_pin_current))
                    })
                    .item(
                        PopupMenuItem::new("Adjuntar archivo…")
                            .icon(Icon::new(IconName::Paperclip))
                            .on_click(on(Self::attach_files_dialog)),
                    )
                    .item(
                        PopupMenuItem::new("Compartir…")
                            .icon(Icon::new(IconName::Share2))
                            .on_click(on(Self::open_share_panel)),
                    );
                if !folders.is_empty() {
                    let folders = folders.clone();
                    let this = this.clone();
                    menu = menu.submenu_with_icon(
                        Some(Icon::new(IconName::Folder)),
                        "Mover a",
                        window,
                        cx,
                        move |sub, _, _| {
                            let move_to = |folder: Option<FolderId>| {
                                let this = this.clone();
                                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                                    this.update(cx, |this, cx| this.move_current(folder, cx))
                                        .ok();
                                }
                            };
                            let mut sub = sub
                                .item(
                                    PopupMenuItem::new("Sin carpeta")
                                        .checked(current.is_none())
                                        .on_click(move_to(None)),
                                )
                                .separator();
                            for (id, name) in &folders {
                                sub = sub.item(
                                    PopupMenuItem::new(name.clone())
                                        .checked(current == Some(*id))
                                        .on_click(move_to(Some(*id))),
                                );
                            }
                            sub
                        },
                    );
                }
                menu.item(
                    PopupMenuItem::new("Eliminar nota")
                        .icon(trash_icon())
                        .danger()
                        .on_click(on(Self::trash_current)),
                )
            })
            .into_any_element()
    }

    // ---------- Árbol de la barra lateral ----------

    /// Carpetas (desplegables) con sus notas, luego las notas sueltas y al final la
    /// papelera.
    fn render_tree(&self, u: &Unlocked, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut ix = 0;
        for (fix, folder) in sorted_folders(&u.vault).into_iter().enumerate() {
            let id = folder.id();
            let notes = sorted_notes(&u.vault, |n| !n.in_trash() && n.folder() == Some(id));
            let open = !self.collapsed_folders.contains(&id);
            rows.push(self.render_folder_row(u, folder, fix, notes.len(), open, cx));
            if open {
                for note in notes {
                    rows.push(self.render_note_row(u, note, ix, true, cx));
                    ix += 1;
                }
            }
        }
        for note in sorted_notes(&u.vault, |n| !n.in_trash() && n.folder().is_none()) {
            rows.push(self.render_note_row(u, note, ix, false, cx));
            ix += 1;
        }
        let mut trashed = sorted_notes(&u.vault, |n| n.in_trash());
        trashed.sort_by_key(|n| std::cmp::Reverse(n.deleted_at()));
        rows.push(self.render_trash_row(trashed.len(), cx));
        if self.trash_open {
            for note in trashed {
                rows.push(self.render_note_row(u, note, ix, true, cx));
                ix += 1;
            }
        }
        rows
    }

    /// Resultados de buscar en todas las notas: las que coinciden y, aparte, las de la
    /// papelera.
    fn render_results(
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
            0 => "Ninguna nota coincide".to_string(),
            1 => "1 nota".to_string(),
            n => format!("{n} notas"),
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
            "Sin título".to_string()
        } else {
            note.title().to_string()
        };
        let place = if note.in_trash() {
            Some("En la papelera".to_string())
        } else {
            note.folder()
                .and_then(|f| u.vault.folder(f))
                .map(|f| f.name().to_string())
        };
        let snippet = query.snippet(note.body()).map(
            |Snippet {
                 before,
                 matched,
                 after,
             }| {
                let start = before.len();
                let end = start + matched.len();
                let highlight = HighlightStyle {
                    color: Some(theme.foreground),
                    font_weight: Some(FontWeight::SEMIBOLD),
                    ..Default::default()
                };
                StyledText::new(format!("{before}{matched}{after}"))
                    .with_highlights((start < end).then_some((start..end, highlight)))
            },
        );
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
                this.selected_folder = None;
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
                    .children(place.map(|p| {
                        div()
                            .flex_none()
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
            .into_any_element()
    }

    fn render_note_row(
        &self,
        u: &Unlocked,
        note: &Note,
        ix: usize,
        indent: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let id = note.id();
        let editor = u.editor.as_ref().filter(|e| e.id == id);
        // El título en edición puede ir por delante de lo guardado.
        let title = match editor {
            Some(e) => e.title.read(cx).value().to_string(),
            None => note.title().to_string(),
        };
        let (title, color) = if title.trim().is_empty() {
            ("Sin título".to_string(), theme.muted_foreground)
        } else if note.in_trash() {
            (title, theme.muted_foreground)
        } else {
            (title, theme.sidebar_foreground)
        };
        let accent = theme.sidebar_accent;
        let place = if note.in_trash() {
            DropTarget::Trash
        } else {
            match note.folder() {
                Some(f) => DropTarget::Folder(f),
                None => DropTarget::Loose,
            }
        };
        div()
            .id(("note", ix))
            .v_flex()
            .py_1p5()
            .pr_3()
            .when(indent, |d| d.pl(px(38.)))
            .when(!indent, |d| d.pl_3())
            .rounded_md()
            .text_sm()
            .text_color(color)
            .min_w_0()
            .when(editor.is_some(), |d| d.bg(theme.sidebar_accent))
            .hover(|s| s.bg(theme.sidebar_accent))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.selected_folder = None;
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

    fn render_folder_row(
        &self,
        u: &Unlocked,
        folder: &Folder,
        fix: usize,
        count: usize,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let danger = theme.danger;
        let id = folder.id();
        let group: SharedString = format!("folder-{fix}").into();
        let renaming = u.renaming.as_ref().filter(|r| r.folder == id);
        let selected = self.selected_folder == Some(id);
        let name = match renaming {
            Some(r) => div()
                .flex_1()
                .child(Input::new(&r.input).small())
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(folder.name().to_string())
                .into_any_element(),
        };
        let this = cx.entity().downgrade();
        let menu = icon_button(
            ("folder-menu", fix),
            IconName::Ellipsis,
            "Opciones de la carpeta",
        )
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let on = |f: fn(&mut NotesApp, FolderId, &mut Window, &mut Context<NotesApp>)| {
                let this = this.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    this.update(cx, |this, cx| f(this, id, window, cx)).ok();
                }
            };
            menu.item(
                PopupMenuItem::new("Nueva nota aquí")
                    .icon(Icon::new(IconName::SquarePen))
                    .on_click(on(|this, id, window, cx| {
                        this.new_note(Some(id), window, cx)
                    })),
            )
            .item(PopupMenuItem::new("Cambiar nombre").on_click(on(Self::start_rename)))
            .separator()
            .item(
                PopupMenuItem::new("Eliminar carpeta")
                    .icon(Icon::new(IconName::Trash).text_color(danger))
                    .danger()
                    .on_click(on(Self::delete_folder)),
            )
        });

        let accent = theme.sidebar_accent;
        div()
            .id(("folder", fix))
            .group(group.clone())
            .h_flex()
            .items_center()
            .gap_1p5()
            .h(px(32.))
            .pl_2()
            .pr_1()
            .rounded_md()
            .text_sm()
            .text_color(theme.sidebar_foreground)
            .hover(|s| s.bg(theme.sidebar_accent))
            .cursor_pointer()
            .when(selected, |d| d.bg(theme.sidebar_accent))
            .on_click(cx.listener(move |this, _, _, cx| this.select_folder(id, cx)))
            .drag_over::<DraggedNote>(move |s, _, _, _| s.bg(accent))
            .on_drop(cx.listener(move |this, dragged: &DraggedNote, window, cx| {
                this.drop_note(dragged.id, DropTarget::Folder(id), window, cx)
            }))
            .when(renaming.is_some(), |d| {
                d.on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        this.finish_rename(id, false, window, cx);
                    }
                }))
            })
            .child(
                // La flecha solo pliega y despliega; no cambia la selección.
                div()
                    .id(("folder-chevron", fix))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_folder(id, cx)))
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .small()
                        .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                Icon::new(if selected {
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
                        .opacity(0.)
                        .group_hover(group, |s| s.opacity(1.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(menu),
                )
            })
            .into_any_element()
    }

    fn render_trash_row(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let danger = theme.danger;
        let this = cx.entity().downgrade();
        let menu = icon_button("trash-menu", IconName::Ellipsis, "Opciones de la papelera")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let this = this.clone();
                menu.item(
                    PopupMenuItem::new("Vaciar papelera")
                        .icon(Icon::new(IconName::Trash).text_color(danger))
                        .danger()
                        .on_click(move |_, window, cx| {
                            this.update(cx, |this, cx| this.empty_trash(window, cx))
                                .ok();
                        }),
                )
            });
        let accent = theme.sidebar_accent;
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
            .hover(|s| s.bg(theme.sidebar_accent))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.toggle_trash(cx)))
            .child(
                Icon::new(if self.trash_open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                })
                .small()
                .text_color(theme.muted_foreground),
            )
            .child(
                Icon::new(IconName::Trash)
                    .small()
                    .text_color(theme.muted_foreground),
            )
            .child(div().flex_1().child("Papelera"))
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
                        .opacity(0.)
                        .group_hover("trash-row", |s| s.opacity(1.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(menu),
                )
            })
            .into_any_element()
    }

    /// Franja de adjuntos bajo la nota: una ficha por adjunto, con miniatura si es imagen.
    fn render_attachments(
        &self,
        u: &Unlocked,
        editor: &Editor,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let note = u.vault.get(editor.id)?;
        if note.attachments().is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let danger = theme.danger;
        let note_id = editor.id;
        let trashed = editor.trashed;
        let chips = note.attachments().iter().enumerate().map(|(ix, a)| {
            let id = a.id();
            let this = cx.entity().downgrade();
            let menu = icon_button(("att-menu", ix), IconName::Ellipsis, "Opciones del adjunto")
                .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                    let for_save = this.clone();
                    let mut menu = menu.item(
                        PopupMenuItem::new("Guardar una copia sin cifrar…")
                            .icon(Icon::new(IconName::HardDrive))
                            .on_click(move |_, window, cx| {
                                for_save
                                    .update(cx, |this, cx| {
                                        this.save_attachment_copy(note_id, id, window, cx)
                                    })
                                    .ok();
                            }),
                    );
                    if !trashed {
                        let for_remove = this.clone();
                        menu = menu.separator().item(
                            PopupMenuItem::new("Quitar")
                                .icon(Icon::new(IconName::Trash).text_color(danger))
                                .danger()
                                .on_click(move |_, _, cx| {
                                    for_remove
                                        .update(cx, |this, cx| {
                                            this.remove_attachment(note_id, id, cx)
                                        })
                                        .ok();
                                }),
                        );
                    }
                    menu
                });
            let preview = match editor.images.get(&id) {
                Some(image) => div()
                    .id(("att-preview", ix))
                    .size(px(48.))
                    .flex_none()
                    .rounded_md()
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.open_viewer(note_id, id, cx)))
                    .child(img(image.clone()).size_full().object_fit(ObjectFit::Cover))
                    .into_any_element(),
                None => div()
                    .size(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .bg(theme.muted)
                    .child(Icon::new(IconName::File).text_color(theme.muted_foreground))
                    .into_any_element(),
            };
            div()
                .h_flex()
                .gap_2()
                .items_center()
                .p_1p5()
                .pr_1()
                .w(px(230.))
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .child(preview)
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_sm().truncate().child(a.name().to_string()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(crate::attachments::human_size(a.size())),
                        ),
                )
                .child(menu)
        });
        Some(
            div()
                .v_flex()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("Adjuntos ({})", note.attachments().len())),
                )
                .child(div().flex().flex_wrap().gap_2().children(chips))
                .into_any_element(),
        )
    }

    /// Una imagen adjunta en grande, dentro de la app.
    fn render_viewer(
        &self,
        u: &Unlocked,
        note: NoteId,
        id: AttachmentId,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let attachment = u
            .vault
            .get(note)
            .and_then(|n| n.attachments().iter().find(|a| a.id() == id));
        let image = u
            .editor
            .as_ref()
            .filter(|e| e.id == note)
            .and_then(|e| e.images.get(&id))
            .cloned();
        let (name, size) = attachment
            .map(|a| {
                (
                    a.name().to_string(),
                    crate::attachments::human_size(a.size()),
                )
            })
            .unwrap_or_default();
        div()
            .v_flex()
            .flex_1()
            .h_full()
            .min_h_0()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_viewer(window, cx);
                }
            }))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .px_6()
                    .py_2()
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(name),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(size),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                Button::new("viewer-save")
                                    .tab_stop(false)
                                    .small()
                                    .outline()
                                    .label("Guardar una copia sin cifrar…")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.save_attachment_copy(note, id, window, cx)
                                    })),
                            )
                            .child(
                                icon_button("viewer-close", IconName::Close, "Cerrar").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.close_viewer(window, cx)
                                    }),
                                ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_6()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(
                        image.map(|image| img(image).size_full().object_fit(ObjectFit::Contain)),
                    ),
            )
    }

    fn render_editor(&self, u: &Unlocked, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        match &u.editor {
            // Título y cuerpo son dos campos sin bordes, uno pegado al otro, para que se
            // vean como una sola hoja: la primera línea, grande y en negrita, es el título.
            // (gpui-kit no permite líneas de distinto tamaño en un mismo campo.)
            Some(editor) => div().v_flex().flex_1().h_full().child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .px_8()
                    .pb_4()
                    .when(editor.trashed, |d| {
                        let deleted = u.vault.get(editor.id).and_then(|n| n.deleted_at());
                        d.child(
                            div()
                                .h_flex()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .mb_3()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(theme.muted)
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(trash_notice(deleted))
                                .child(
                                    Button::new("restore")
                                        .tab_stop(false)
                                        .small()
                                        .outline()
                                        .icon(Icon::new(IconName::Undo2))
                                        .label("Restaurar")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.restore_current(window, cx)
                                        })),
                                ),
                        )
                    })
                    .child(
                        Input::new(&editor.title)
                            .appearance(false)
                            .h(px(48.))
                            .line_height(px(36.))
                            .text_2xl()
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .capture_key_down(cx.listener(Self::on_body_key_down))
                            .child(
                                Textarea::new(&editor.body)
                                    .appearance(false)
                                    .h(relative(1.)),
                            ),
                    )
                    .children(self.render_attachments(u, editor, cx))
                    // Archivos arrastrados desde el Finder: se adjuntan.
                    .drag_over::<ExternalPaths>(|s, _, _, cx| s.bg(cx.theme().muted))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                        this.attach_files(paths.paths().to_vec(), window, cx)
                    })),
            ),
            None => div()
                .v_flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(theme.muted_foreground)
                .child("No hay ninguna nota abierta")
                .child(
                    Button::new("new-empty")
                        .primary()
                        .label("Crear una nota")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_note(this.current_folder(), window, cx)
                        })),
                ),
        }
    }

    fn render_password_form(&self, form: &PasswordForm, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(380.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Cambiar contraseña"),
            )
            .child(Input::new(&form.current))
            .child(Input::new(&form.new))
            .children(strength_meter(form.strength.as_ref(), &theme))
            .child(Input::new(&form.confirm))
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                if cfg!(target_os = "macos") {
                    "El baúl se vuelve a cifrar con una clave nueva y la contraseña anterior \
                     deja de abrirlo. Las copias de seguridad que hayas hecho por tu cuenta \
                     (p. ej. Time Machine) siguen abriéndose con la anterior."
                } else {
                    "El baúl se vuelve a cifrar con una clave nueva y la contraseña anterior \
                     deja de abrirlo. Las copias de seguridad externas que hayas hecho por tu \
                     cuenta siguen abriéndose con la anterior."
                },
            ));
        if let Some(err) = &form.error {
            card = card.child(div().text_sm().text_color(theme.danger).child(err.clone()));
        }
        card = card.child(
            div()
                .h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("cancel-password")
                        .ghost()
                        .label("Cancelar")
                        .disabled(form.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.close_password_form(window, cx)),
                        ),
                )
                .child(
                    Button::new("change-password")
                        .primary()
                        .label("Cambiar contraseña")
                        .loading(form.busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.submit_password_change(window, cx)
                        })),
                ),
        );

        centered_panel("password-panel", card).on_key_down(cx.listener(
            |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_password_form(window, cx);
                }
            },
        ))
    }
}

impl NotesApp {
    fn render_shortcuts_panel(&self, panel: &ShortcutsPanel, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let rows = Command::ALL.into_iter().map(|command| {
            let recording = panel.recording == Some(command);
            let label = if recording {
                "Pulsa la combinación…".to_string()
            } else {
                self.shortcuts
                    .get(command)
                    .map_or("Sin atajo".to_string(), Shortcut::display)
            };
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .gap_4()
                .child(div().text_sm().child(command.label()))
                .child(
                    Button::new(SharedString::from(format!("shortcut-{command:?}")))
                        .tab_stop(false)
                        .small()
                        .min_w(px(150.))
                        .map(|b| if recording { b.primary() } else { b.outline() })
                        .label(label)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.record_shortcut(command, cx)),
                        ),
                )
        });
        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(460.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Atajos de teclado"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "Funcionan también mientras escribes. Pulsa uno para cambiarlo; cada atajo \
                     tiene que llevar {}.",
                        crate::shortcuts::MODIFIER_NAMES
                    )),
            )
            .child(div().v_flex().gap_2().children(rows));
        if panel.recording.is_some() {
            card = card.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!(
                        "Esc para cancelar · {} para dejarla sin atajo",
                        crate::shortcuts::CLEAR_KEY_NAME
                    )),
            );
        }
        if let Some(message) = &panel.message {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(theme.warning)
                    .child(message.clone()),
            );
        }
        card = card.child(
            div()
                .h_flex()
                .gap_2()
                .justify_end()
                .child(
                    Button::new("reset-shortcuts")
                        .tab_stop(false)
                        .ghost()
                        .label("Restaurar los de fábrica")
                        .on_click(cx.listener(|this, _, _, cx| this.reset_shortcuts(cx))),
                )
                .child(
                    Button::new("close-shortcuts")
                        .tab_stop(false)
                        .primary()
                        .label("Listo")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_shortcuts_panel(window, cx)
                        })),
                ),
        );
        centered_panel("shortcuts-panel", card)
    }
}

impl NotesApp {
    fn render_share_panel(&self, panel: &SharePanel, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let title = match &self.screen {
            Screen::Unlocked(u) => u
                .vault
                .get(panel.note)
                .map(|n| n.title().trim().to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "Sin título".into()),
            Screen::Locked(_) | Screen::Closing => String::new(),
        };
        let mut encrypted = div()
            .v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Como baúl cifrado (recomendado)"),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                "Se guarda un archivo .vault con solo esta nota, cifrado con una contraseña \
                 nueva que eliges ahora (no la de tu baúl). Quien lo reciba lo abre en notes \
                 con «Abrir una copia…». Dale la contraseña por otro camino que el archivo.",
            ))
            .child(Input::new(&panel.password))
            .children(strength_meter(panel.strength.as_ref(), &theme))
            .child(Input::new(&panel.confirm))
            .child(
                div().h_flex().justify_end().child(
                    Button::new("share-vault")
                        .tab_stop(false)
                        .primary()
                        .icon(Icon::new(IconName::Lock))
                        .label("Guardar baúl cifrado…")
                        .loading(panel.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.share_encrypted(window, cx)),
                        ),
                ),
            );
        if let Some((message, error)) = &panel.message {
            encrypted = encrypted.child(
                div()
                    .text_sm()
                    .text_color(if *error {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .child(message.clone()),
            );
        }
        let markdown = div()
            .v_flex()
            .gap_2()
            .p_4()
            .rounded_lg()
            .border_1()
            .border_color(theme.warning)
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Como Markdown, sin cifrar"),
            )
            .child(div().text_sm().child(if cfg!(target_os = "macos") {
                "El archivo queda en claro: cualquier programa de tu Mac podrá leerlo, y si lo \
                 mandas por correo o mensajería, también los servicios por los que pase. Úsalo \
                 solo para lo que no te importe que se lea."
            } else {
                "El archivo queda en claro: cualquier programa de tu equipo podrá leerlo, y si lo \
                 mandas por correo o mensajería, también los servicios por los que pase. Úsalo \
                 solo para lo que no te importe que se lea."
            }))
            .child(
                div().h_flex().justify_end().child(
                    Button::new("share-markdown")
                        .tab_stop(false)
                        .outline()
                        .label("Exportar como Markdown…")
                        .disabled(panel.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.share_markdown(window, cx)),
                        ),
                ),
            );
        let card = div()
            .v_flex()
            .gap_4()
            .w(px(460.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Compartir «{title}»")),
            )
            .child(encrypted)
            .child(markdown)
            .child(
                div().h_flex().justify_end().child(
                    Button::new("close-share")
                        .tab_stop(false)
                        .ghost()
                        .label("Listo")
                        .disabled(panel.busy)
                        .on_click(
                            cx.listener(|this, _, window, cx| this.close_share_panel(window, cx)),
                        ),
                ),
            );
        centered_panel("share-panel", card).on_key_down(cx.listener(
            |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_share_panel(window, cx);
                }
            },
        ))
    }

    fn render_import_panel(&self, panel: &ImportPanel, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let summary = match panel.imported {
            0 => "No se ha importado ninguna nota.".to_string(),
            1 => "Se ha importado 1 nota.".to_string(),
            n => format!("Se han importado {n} notas."),
        };
        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(460.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Importar notas"),
            )
            .child(div().text_sm().child(summary));
        if !panel.folders.is_empty() {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(format!("Carpetas nuevas: {}.", panel.folders.join(", "))),
            );
        }
        if !panel.skipped.is_empty() {
            let shown = panel.skipped.iter().take(8).map(|(path, reason)| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{name}: {reason}"))
            });
            card = card
                .child(div().text_sm().child("No se han importado:"))
                .child(div().v_flex().gap_1().children(shown));
            if panel.skipped.len() > 8 {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("… y {} más.", panel.skipped.len() - 8)),
                );
            }
        }
        if panel.imported > 0 {
            card = card.child(
                div()
                    .v_flex()
                    .gap_2()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.warning)
                    .child(div().text_sm().child(
                        "Los archivos originales siguen sin cifrar en el disco, donde cualquier \
                         programa puede leerlos. Las notas ya están en el baúl: si no los \
                         necesitas, bórralos (y vacía la Papelera).",
                    ))
                    .child({
                        let first = panel.sources.first().cloned();
                        div().h_flex().child(
                            Button::new("reveal-sources")
                                .tab_stop(false)
                                .outline()
                                .label(if cfg!(target_os = "macos") {
                                    "Mostrar los originales en el Finder"
                                } else {
                                    "Mostrar los originales en el gestor de archivos"
                                })
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    if let Some(path) = &first {
                                        cx.reveal_path(path);
                                    }
                                })),
                        )
                    }),
            );
        }
        card = card.child(
            div().h_flex().justify_end().child(
                Button::new("close-import")
                    .tab_stop(false)
                    .primary()
                    .label("Listo")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_import_panel(window, cx)),
                    ),
            ),
        );
        centered_panel("import-panel", card).on_key_down(cx.listener(
            |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_import_panel(window, cx);
                }
            },
        ))
    }

    fn render_vault_panel(&self, panel: &VaultPanel, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let can_delete = panel.confirm.read(cx).value().trim() == self.current;
        let mut card = div()
            .v_flex()
            .gap_3()
            .w(px(460.))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Baúl «{}»", self.current)),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Nombre"),
            )
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&panel.name)))
                    .child(
                        Button::new("rename-vault")
                            .tab_stop(false)
                            .outline()
                            .label("Cambiar nombre")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.rename_vault(window, cx)),
                            ),
                    ),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                "El nombre del baúl se ve sin abrirlo: es el nombre de su archivo. Si no \
                 quieres que se sepa de qué trata, usa uno neutro.",
            ));
        if let Some((message, error)) = &panel.message {
            card = card.child(
                div()
                    .text_sm()
                    .text_color(if *error {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    })
                    .child(message.clone()),
            );
        }
        card = card
            .child(
                div()
                    .mt_2()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("Copia de seguridad"),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                if cfg!(target_os = "macos") {
                    "Guarda una copia cifrada del baúl donde quieras (un USB, iCloud Drive…). \
                     Se abre con la contraseña de ahora; si la cambias después, la copia sigue \
                     abriéndose con la anterior. Para recuperarla, en la pantalla de bloqueo: \
                     desplegable de baúles → Abrir una copia…"
                } else {
                    "Guarda una copia cifrada del baúl donde quieras (un USB, un disco externo, \
                     la nube…). Se abre con la contraseña de ahora; si la cambias después, la \
                     copia sigue abriéndose con la anterior. Para recuperarla, en la pantalla de \
                     bloqueo: desplegable de baúles → Abrir una copia…"
                },
            ))
            .child(
                div().h_flex().child(
                    Button::new("export-vault")
                        .tab_stop(false)
                        .outline()
                        .icon(Icon::new(IconName::HardDrive))
                        .label("Exportar copia…")
                        .on_click(cx.listener(|this, _, window, cx| this.export_copy(window, cx))),
                ),
            );
        card = card.child(
            div()
                .v_flex()
                .gap_2()
                .mt_2()
                .p_4()
                .rounded_lg()
                .border_1()
                .border_color(theme.danger)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.danger)
                        .child("PELIGRO"),
                )
                .child(div().text_sm().child(if cfg!(target_os = "macos") {
                    "Eliminar el baúl lo manda a la Papelera del Mac junto con su copia .bak. \
                     Sigue cifrado, y se puede recuperar desde allí hasta que la vacíes. Para \
                     confirmarlo, escribe su nombre:"
                } else {
                    "Eliminar el baúl lo manda a la Papelera junto con su copia .bak. Sigue \
                     cifrado, y se puede recuperar desde allí hasta que la vacíes. Para \
                     confirmarlo, escribe su nombre:"
                }))
                .child(Input::new(&panel.confirm))
                .child(
                    div().h_flex().justify_end().child(
                        Button::new("delete-vault")
                            .tab_stop(false)
                            .danger()
                            .label("Eliminar baúl")
                            .disabled(!can_delete)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.delete_vault(window, cx)),
                            ),
                    ),
                ),
        );
        card = card.child(
            div().h_flex().justify_end().child(
                Button::new("close-vault-panel")
                    .tab_stop(false)
                    .ghost()
                    .label("Listo")
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_vault_panel(window, cx)),
                    ),
            ),
        );
        centered_panel("vault-panel", card).on_key_down(cx.listener(
            |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_vault_panel(window, cx);
                }
            },
        ))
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

/// Guarda los atajos; si no se puede, devuelve el aviso.
fn save_shortcuts(shortcuts: &Shortcuts, vault_dir: &FsPath) -> Option<SharedString> {
    shortcuts
        .save(&Shortcuts::path(vault_dir))
        .err()
        .map(|e| format!("No se pudieron guardar los atajos: {e}").into())
}

impl Drop for NotesApp {
    fn drop(&mut self) {
        self.clear_clipboard();
    }
}

impl Render for NotesApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let body = match &self.screen {
            Screen::Locked(l) => self.render_locked(l, cx),
            Screen::Unlocked(u) => self.render_unlocked(u, cx),
            Screen::Closing => div().size_full().bg(theme.muted).into_any_element(),
        };

        div()
            .v_flex()
            .size_full()
            .bg(theme.background)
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
            .children(self.warnings.iter().map(|w| {
                div()
                    .px_4()
                    .py_1()
                    .text_xs()
                    .bg(theme.warning)
                    // Negro sobre amarillo: se lee igual en modo claro y oscuro (el color de texto
                    // de aviso del tema oscuro es amarillo y apenas se distingue).
                    .text_color(gpui_kit::black())
                    .child(w.clone())
            }))
            .child(div().flex_1().min_h_0().child(body))
    }
}

/// Notas que cumplen `keep`: las fijadas primero y luego según el orden del baúl.
fn sorted_notes(vault: &Vault, keep: impl Fn(&Note) -> bool) -> Vec<&Note> {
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

fn sort_label(sort: SortOrder) -> &'static str {
    match sort {
        SortOrder::Modified => "Última modificación",
        SortOrder::Created => "Fecha de creación",
        SortOrder::Title => "Título",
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

/// Descifra en memoria las imágenes adjuntas de una nota, para pintarlas.
fn load_images(vault: &Vault, note: NoteId) -> HashMap<AttachmentId, Arc<Image>> {
    let Some(n) = vault.get(note) else {
        return HashMap::new();
    };
    n.attachments()
        .iter()
        .filter_map(|a| {
            let format = crate::attachments::image_format(a.name())?;
            let mut data = vault.read_attachment(note, a.id()).ok()?;
            // Se mueve el búfer a GPUI sin copiarlo (no se puede borrar de memoria después;
            // ver attachments.rs).
            let bytes = std::mem::take(&mut *data);
            Some((a.id(), Arc::new(Image::from_bytes(format, bytes))))
        })
        .collect()
}

/// Lo que hay escrito en "Buscar en todas las notas", si hay algo.
fn filter_query(u: &Unlocked, cx: &App) -> Option<Query> {
    Query::new(&u.filter.read(cx).value())
}

/// Notas que coinciden con la búsqueda: las normales (de más reciente a más antigua) y,
/// aparte, las de la papelera (la última eliminada primero).
fn search_notes<'a>(u: &'a Unlocked, query: &Query) -> (Vec<&'a Note>, Vec<&'a Note>) {
    let hit = |n: &Note| query.matches(n.title(), n.body());
    let found = sorted_notes(&u.vault, |n| !n.in_trash() && hit(n));
    let mut trashed = sorted_notes(&u.vault, |n| n.in_trash() && hit(n));
    trashed.sort_by_key(|n| std::cmp::Reverse(n.deleted_at()));
    (found, trashed)
}

/// Carpetas por orden alfabético.
fn sorted_folders(vault: &Vault) -> Vec<&Folder> {
    let mut v: Vec<&Folder> = vault.folders().iter().collect();
    v.sort_by_cached_key(|f| f.name().to_lowercase());
    v
}

/// La nota más reciente que no está en la papelera.
fn first_note(vault: &Vault) -> Option<NoteId> {
    sorted_notes(vault, |n| !n.in_trash())
        .first()
        .map(|n| n.id())
}

/// "En la papelera: se borrará del todo dentro de N días".
fn trash_notice(deleted: Option<u64>) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let day = 24 * 60 * 60;
    let left = deleted
        .map(|t| {
            (t + TRASH_MAX_AGE.as_secs())
                .saturating_sub(now)
                .div_ceil(day)
        })
        .unwrap_or(0);
    match left {
        0 => "En la papelera: se borrará del todo la próxima vez que abras el baúl".into(),
        1 => "En la papelera: se borrará del todo mañana".into(),
        n => format!("En la papelera: se borrará del todo dentro de {n} días"),
    }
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

#[derive(Default)]
struct VaultHealth {
    /// El archivo principal parece dañado (cabecera inválida o truncado).
    damaged: bool,
    /// Existe `<baúl>.bak` con cabecera válida de una versión entendida por esta app.
    has_valid_backup: bool,
    notice: Option<SharedString>,
    error: Option<SharedString>,
}

/// Comprueba, sin pedir contraseña, si el archivo del baúl parece sano y si hay una copia
/// `.bak` válida por si hiciera falta recuperarla.
fn inspect_vault_health(path: &FsPath) -> VaultHealth {
    match Vault::check_file(path) {
        Ok(()) => VaultHealth {
            damaged: false,
            has_valid_backup: Vault::has_valid_backup(path),
            notice: None,
            error: None,
        },
        Err(VaultError::UnsupportedVersion(v)) => VaultHealth {
            damaged: false,
            // Nunca ofrecer restaurar `.bak` sobre un baúl de una versión más nueva.
            has_valid_backup: false,
            notice: None,
            error: Some(
                format!(
                    "Este baúl es de una versión más nueva ({v}). Actualiza notes para abrirlo."
                )
                .into(),
            ),
        },
        Err(
            VaultError::NotAVault
            | VaultError::InvalidKdfParams
            | VaultError::WrongPasswordOrCorrupted,
        ) => {
            let has_valid_backup = Vault::has_valid_backup(path);
            if has_valid_backup {
                VaultHealth {
                    damaged: true,
                    has_valid_backup: true,
                    notice: Some(
                        "El archivo del baúl parece dañado, pero existe una copia anterior (.bak) \
                         válida."
                            .into(),
                    ),
                    error: None,
                }
            } else {
                VaultHealth {
                    damaged: true,
                    has_valid_backup: false,
                    notice: None,
                    error: Some(
                        "El archivo del baúl parece dañado y no hay ninguna copia de seguridad \
                         (.bak) válida."
                            .into(),
                    ),
                }
            }
        }
        Err(_) => VaultHealth {
            damaged: false,
            has_valid_backup: Vault::has_valid_backup(path),
            notice: None,
            error: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use notes_core::{KdfParams, Vault};

    use super::{inspect_vault_health, resolve_linux_export_dir};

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

    #[test]
    fn vault_health_detects_damaged_vault_and_valid_backup() {
        let dir = temp_dir("backup-health");
        let path = dir.join("prueba.vault");
        let kdf = KdfParams::with_costs(8, 1, 1).unwrap();
        let mut v = Vault::create_with_params(&path, b"pw", kdf).unwrap();
        v.add("una".into(), String::new()).unwrap();
        v.save().unwrap();
        drop(v);

        // Sano con `.bak` válida: sin avisos, pero sabe que hay copia.
        let healthy = inspect_vault_health(&path);
        assert!(!healthy.damaged);
        assert!(healthy.has_valid_backup);
        assert!(healthy.notice.is_none());
        assert!(healthy.error.is_none());

        // Principal dañado con `.bak` válida: avisa y habilita recuperación.
        fs::write(&path, b"corrupto").unwrap();
        let damaged = inspect_vault_health(&path);
        assert!(damaged.damaged);
        assert!(damaged.has_valid_backup);
        assert!(damaged.notice.is_some());
        assert!(damaged.error.is_none());

        // Principal de una versión futura: error claro y nunca ofrece `.bak`.
        let mut future = fs::read(Vault::backup_path(&path)).unwrap();
        future[8..10].copy_from_slice(&999u16.to_le_bytes());
        fs::write(&path, &future).unwrap();
        let newer = inspect_vault_health(&path);
        assert!(!newer.damaged);
        assert!(!newer.has_valid_backup);
        assert!(newer.error.is_some());

        // Principal dañado y sin `.bak`: error y sin recuperación.
        fs::write(&path, b"corrupto").unwrap();
        fs::remove_file(Vault::backup_path(&path)).unwrap();
        let lost = inspect_vault_health(&path);
        assert!(lost.damaged);
        assert!(!lost.has_valid_backup);
        assert!(lost.error.is_some());

        fs::remove_dir_all(dir).unwrap();
    }
}

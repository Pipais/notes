//! `notes`: notas cifradas que ni un agente de IA con acceso a tu máquina puede leer.

mod about;
mod accessibility;
mod app;
mod appearance;
mod assets;
mod attachments;
mod auto_lock;
mod capture;
mod clipboard;
mod dates;
mod glass;
mod global_hotkey;
mod hardening;
mod i18n;
mod import;
mod markdown_editor;
mod note_search;
mod password_strength;
mod paths;
mod secure_input;
mod share;
mod shortcuts;
mod spellcheck;
mod synthetic_input;
mod system_lock;
mod trash;
mod updates;
mod vaults;

use gpui_kit::*;

gpui_kit::actions!(notes, [Quit, About]);

/// Identificador de aplicación para escritorios Linux (`.desktop` e icono en Wayland/X11).
const APP_ID: &str = "io.github.pipais.notes";

fn main() {
    // Lo primero, antes de que exista ningún secreto en memoria.
    let mut hardening = hardening::harden_process();
    if accessibility::allowed() {
        hardening.warnings.push(i18n::Text::new(
            "Accesibilidad activada (NOTES_ALLOW_ACCESSIBILITY, solo desarrollo): otros \
             programas pueden leer las notas",
            "Accessibility enabled (NOTES_ALLOW_ACCESSIBILITY, development only): other \
             programs can read the notes",
        ));
    }

    let vaults = match paths::vaults() {
        Ok((dir, preferred)) => vaults::VaultDir::new(dir, preferred),
        Err(e) => {
            eprintln!("notes: no se pudo preparar la carpeta del baúl: {e}");
            std::process::exit(1);
        }
    };
    // El idioma, antes de pintar nada (el archivo `idioma` va junto a los baúles).
    i18n::set(i18n::Language::load(&i18n::settings_path(vaults.dir())));

    // Sin accesibilidad, para que otros programas no lean las notas (ver accessibility.rs).
    let app = accessibility::application().with_assets(assets::AppAssets);
    #[cfg(target_os = "linux")]
    let app = {
        let mut env = GraphicalEnvironment::detect();
        // Si hay sesión Wayland, impedir que caiga a XWayland (X11) en silencio.
        if std::env::var_os("ZED_HEADLESS").is_none()
            && env.wayland_display.as_ref().is_some_and(|v| !v.is_empty())
        {
            env.x11_display = None;
            app.with_windowing(WindowingRequest::Windowed(env))
        } else {
            app
        }
    };

    // Se registra antes de `app.run` para no perder los archivos `.vault` recibidos al
    // arrancar la app con doble clic desde el Finder.
    let (open_tx, open_rx) = async_channel::bounded(16);
    app.on_open_urls(move |urls| {
        for url in urls {
            if let Some(path) = vaults::vault_path_from_url(&url) {
                let _ = open_tx.try_send(path);
            }
        }
    });

    app.run(move |cx| {
        gpui_kit::init(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        #[cfg(target_os = "macos")]
        {
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            set_menus(cx);
        }
        #[cfg(not(target_os = "macos"))]
        cx.bind_keys([KeyBinding::new("ctrl-q", Quit, None)]);

        // Cerrar la ventana cierra la app (en macOS, por defecto, seguiría viva). La de la
        // nota rápida no cuenta: al cerrar la principal, se cierra también.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        #[cfg(target_os = "macos")]
        let titlebar = Some(TitlebarOptions {
            title: Some("notes".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(18.), px(18.))),
        });
        #[cfg(not(target_os = "macos"))]
        let titlebar = Some(TitlebarOptions {
            title: Some("notes".into()),
            ..Default::default()
        });

        let options = WindowOptions {
            app_id: Some(APP_ID.into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(980.), px(660.)),
                cx,
            ))),
            titlebar,
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| app::NotesApp::new(vaults, hardening, open_rx, window, cx))
        })
        .expect("no se pudo abrir la ventana");
        cx.activate(true);
    });
}

/// El menú de la app en macOS, en el idioma de la interfaz (se rehace al cambiarlo).
pub fn set_menus(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.set_menus(vec![Menu {
        name: "notes".into(),
        items: vec![
            MenuItem::action(i18n::tr("Acerca de notes", "About notes"), About),
            MenuItem::separator(),
            MenuItem::action(i18n::tr("Salir de notes", "Quit notes"), Quit),
        ],
        disabled: false,
    }]);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

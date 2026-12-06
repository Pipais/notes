//! `notes`: notas cifradas que ni un agente de IA con acceso a tu máquina puede leer.

mod accessibility;
mod app;
mod appearance;
mod assets;
mod attachments;
mod auto_lock;
mod capture;
mod clipboard;
mod dates;
mod hardening;
mod import;
mod note_search;
mod password_strength;
mod paths;
mod secure_input;
mod share;
mod shortcuts;
mod synthetic_input;
mod system_lock;
mod trash;
mod vaults;

use gpui_kit::*;

fn main() {
    // Lo primero, antes de que exista ningún secreto en memoria.
    let mut hardening = hardening::harden_process();
    if accessibility::allowed() {
        hardening.warnings.push(
            "Accesibilidad activada (NOTES_ALLOW_ACCESSIBILITY, solo desarrollo): otros \
             programas pueden leer las notas"
                .into(),
        );
    }

    let vaults = match paths::vaults() {
        Ok((dir, preferred)) => vaults::VaultDir::new(dir, preferred),
        Err(e) => {
            eprintln!("notes: no se pudo preparar la carpeta del baúl: {e}");
            std::process::exit(1);
        }
    };

    // Sin accesibilidad, para que otros programas no lean las notas (ver accessibility.rs).
    accessibility::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // Con el baúl abierto, ignorar teclas y clics sintéticos (ver synthetic_input.rs).
            if let Some(warning) = synthetic_input::install() {
                hardening.warnings.push(warning);
            }

            // Cerrar la ventana cierra la app (en macOS, por defecto, seguiría viva).
            cx.on_window_closed(|cx, _| cx.quit()).detach();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(980.), px(660.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("notes".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };

            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| app::NotesApp::new(vaults, hardening, window, cx))
            })
            .expect("no se pudo abrir la ventana");
            cx.activate(true);
        });
}

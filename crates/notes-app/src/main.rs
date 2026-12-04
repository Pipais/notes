//! `notes`: notas cifradas que ni un agente de IA con acceso a tu máquina puede leer.

mod app;
mod appearance;
mod assets;
mod capture;
mod hardening;
mod paths;

use gpui_kit::*;

fn main() {
    // Lo primero, antes de que exista ningún secreto en memoria.
    let hardening = hardening::harden_process();

    let vault_path = match paths::vault_path() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("notes: no se pudo preparar la carpeta del baúl: {e}");
            std::process::exit(1);
        }
    };

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);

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
                cx.new(|cx| app::NotesApp::new(vault_path, hardening, window, cx))
            })
            .expect("no se pudo abrir la ventana");
            cx.activate(true);
        });
}

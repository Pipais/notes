//! Prueba de concepto de GPUI para `notes`.
//!
//! Comprueba tres cosas antes de comprometernos con GPUI:
//! 1. que compila y arranca en macOS sin Xcode completo;
//! 2. que gpui-kit ofrece un campo de contraseña y un editor multilínea usables;
//! 3. que podemos llegar a la ventana nativa para excluirla de las capturas de pantalla.

mod capture;

use gpui_kit::component::button::*;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::label::Label;
use gpui_kit::component::*;
use gpui_kit::*;

struct Spike {
    password: Entity<InputState>,
    body: Entity<TextareaState>,
    status: SharedString,
}

impl Spike {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Contraseña del baúl")
        });
        let body = cx.new(|cx| TextareaState::new(window, cx).placeholder("Escribe una nota…"));

        let status = match capture::exclude_from_capture(window) {
            Ok(()) => "Ventana excluida de las capturas de pantalla".into(),
            Err(e) => format!("No se pudo excluir de capturas: {e}").into(),
        };

        Self {
            password,
            body,
            status,
        }
    }
}

impl Render for Spike {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .v_flex()
            .gap_3()
            .p_4()
            .size_full()
            .child(Label::new("notes · prueba de GPUI"))
            .child(Input::new(&self.password))
            .child(Textarea::new(&self.body).h(px(320.)))
            .child(
                Button::new("count")
                    .primary()
                    .label("Contar caracteres")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let n = this.body.read(cx).value().chars().count();
                        this.status = format!("La nota tiene {n} caracteres").into();
                        cx.notify();
                    })),
            )
            .child(Label::new(self.status.clone()))
    }
}

fn main() {
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
            cx.new(|cx| Spike::new(window, cx))
        })
        .expect("no se pudo abrir la ventana");
    });
}

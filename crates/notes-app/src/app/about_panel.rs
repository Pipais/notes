//! Panel «Acerca de notes»: versión, licencia y avisos de licencia de terceros.
//!
//! Se abre desde Ajustes y, en macOS, desde el menú `notes → Acerca de notes`, también
//! con el baúl bloqueado (no enseña nada del baúl). La lógica está en `crate::about`.

use std::rc::Rc;

use gpui_kit::component::button::*;
use gpui_kit::component::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::about;
use crate::i18n::tr;
use crate::trf;

use super::{NotesApp, Screen, centered_panel};

/// Alto de cada línea de texto de las licencias (monoespaciada, `text_xs`).
const LINE_HEIGHT: f32 = 16.0;
/// Alto del recuadro con el texto de una licencia en la pantalla de bloqueo (con el baúl
/// abierto ocupa todo el alto disponible).
const TEXT_HEIGHT: f32 = 400.0;
/// Ancho de la tarjeta con el texto: caben `about::WRAP_COLUMNS` columnas monoespaciadas.
const TEXT_CARD_WIDTH: f32 = 700.0;

pub(super) enum AboutPanel {
    /// Versión, autor y botones.
    Summary,
    /// Texto de una licencia, cortado en líneas del mismo alto.
    Text {
        title: &'static str,
        lines: Rc<[SharedString]>,
    },
    /// No se pudieron enseñar los avisos de terceros (p. ej. compilación de desarrollo).
    Missing(SharedString),
}

impl NotesApp {
    /// Abre el panel. Con el baúl abierto cierra los demás paneles, como el resto.
    pub(super) fn open_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.password_change_running() {
            return;
        }
        if let Screen::Unlocked(_) = &self.screen {
            self.flush(cx);
        }
        if let Screen::Unlocked(u) = &mut self.screen {
            u.password_form = None;
            u.shortcuts_panel = None;
            u.vault_panel = None;
            u.import_panel = None;
            u.share_panel = None;
            u.viewer = None;
            u.search = None;
        }
        self.about = Some(AboutPanel::Summary);
        // Que el foco salga del editor: lo que se teclee aquí no debe ir a la nota.
        window.blur(cx);
        cx.notify();
    }

    /// Cierra el panel y devuelve el foco a la nota o al campo de la contraseña.
    pub(super) fn close_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.about = None;
        match &self.screen {
            Screen::Unlocked(u) => {
                if let Some(editor) = &u.editor {
                    editor.doc.update(cx, |d, cx| d.focus(window, cx));
                }
            }
            Screen::Locked(l) => l.password.update(cx, |s, cx| s.focus(window, cx)),
            Screen::Closing => {}
        }
        cx.notify();
    }

    /// Desde el texto de una licencia, vuelve al resumen; desde el resumen, cierra.
    pub(super) fn about_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.about {
            Some(AboutPanel::Summary) | None => self.close_about(window, cx),
            Some(_) => {
                self.about = Some(AboutPanel::Summary);
                cx.notify();
            }
        }
    }

    fn show_notes_license(&mut self, cx: &mut Context<Self>) {
        self.about = Some(AboutPanel::Text {
            title: tr("Licencia de notes", "notes license"),
            lines: about::wrap_lines(about::NOTES_LICENSE, about::WRAP_COLUMNS).into(),
        });
        cx.notify();
    }

    fn show_third_party(&mut self, cx: &mut Context<Self>) {
        self.about = Some(match about::third_party_lines() {
            Ok(lines) => AboutPanel::Text {
                title: tr("Licencias de terceros", "Third-party licenses"),
                lines: lines.into(),
            },
            Err(message) => AboutPanel::Missing(message.into()),
        });
        cx.notify();
    }

    /// La tarjeta del panel, sin colocar: con el baúl abierto va en el hueco del editor y
    /// en la pantalla de bloqueo, en lugar de la tarjeta de la contraseña. Con `fill`, el
    /// texto de una licencia ocupa todo el alto que le deje su contenedor.
    pub(super) fn render_about_card(
        &self,
        panel: &AboutPanel,
        fill: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let done = Button::new("about-done")
            .tab_stop(false)
            .primary()
            .label(tr("Listo", "Done"))
            .on_click(cx.listener(|this, _, window, cx| this.close_about(window, cx)));
        let back = Button::new("about-back")
            .tab_stop(false)
            .ghost()
            .small()
            .icon(Icon::new(IconName::ChevronLeft))
            .label(tr("Acerca de notes", "About notes"))
            .on_click(cx.listener(|this, _, window, cx| this.about_back(window, cx)));
        let footer = |left: Option<Button>| {
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .child(div().children(left))
                .child(done)
        };

        match panel {
            AboutPanel::Summary => {
                let link_button = |id: &'static str, label: &'static str| {
                    Button::new(id)
                        .tab_stop(false)
                        .outline()
                        .small()
                        .label(label)
                };
                div()
                    .v_flex()
                    .gap_3()
                    .w(px(420.))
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
                            .child(trf!("Versión {}", "Version {}", about::version())),
                    )
                    .child(div().text_sm().child(tr(
                        "Notas cifradas que otros programas, como un agente de IA, no pueden \
                         leer.",
                        "Encrypted notes that other programs, such as an AI agent, cannot read.",
                    )))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(trf!(
                                "{} · Licencia MIT",
                                "{} · MIT License",
                                about::copyright()
                            )),
                    )
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                link_button("about-license", tr("Licencia", "License")).on_click(
                                    cx.listener(|this, _, _, cx| this.show_notes_license(cx)),
                                ),
                            )
                            .child(
                                link_button(
                                    "about-third-party",
                                    tr("Licencias de terceros", "Third-party licenses"),
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.show_third_party(cx))),
                            )
                            .child(
                                link_button("about-repo", tr("Código en GitHub", "Code on GitHub"))
                                    .icon(Icon::new(IconName::ExternalLink))
                                    .on_click(|_, _, cx| cx.open_url(about::REPOSITORY_URL)),
                            ),
                    )
                    .child(footer(None))
            }
            AboutPanel::Text { title, lines } => {
                let lines = lines.clone();
                let count = lines.len();
                let list = uniform_list("about-license-text", count, move |range, _, _| {
                    range
                        .map(|i| {
                            div()
                                .h(px(LINE_HEIGHT))
                                .whitespace_nowrap()
                                .child(lines[i].clone())
                        })
                        .collect()
                })
                .size_full();
                div()
                    .v_flex()
                    .gap_3()
                    .w(px(TEXT_CARD_WIDTH))
                    .max_w_full()
                    .when(fill, |d| d.flex_1().min_h_0())
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(*title),
                    )
                    .child(
                        div()
                            .map(|d| {
                                if fill {
                                    d.flex_1().min_h_0()
                                } else {
                                    d.h(px(TEXT_HEIGHT))
                                }
                            })
                            .p_3()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.muted)
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .line_height(px(LINE_HEIGHT))
                            .overflow_hidden()
                            .child(list),
                    )
                    .child(footer(Some(back)))
            }
            AboutPanel::Missing(message) => div()
                .v_flex()
                .gap_3()
                .w(px(420.))
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(tr("Licencias de terceros", "Third-party licenses")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(message.clone()),
                )
                .child(footer(Some(back))),
        }
    }

    /// El panel en el hueco del editor, con el baúl abierto. El texto de una licencia
    /// ocupa todo el alto, para que «Listo» se vea siempre aunque la ventana sea baja.
    pub(super) fn render_about_panel(&self, panel: &AboutPanel, cx: &mut Context<Self>) -> Div {
        match panel {
            AboutPanel::Text { .. } => div()
                .flex_1()
                .h_full()
                .min_h_0()
                .v_flex()
                .items_center()
                .py_6()
                .px_4()
                .child(self.render_about_card(panel, true, cx)),
            _ => centered_panel("about-panel", self.render_about_card(panel, false, cx)),
        }
    }
}

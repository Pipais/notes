//! Sin accesibilidad: que otros programas no puedan leer ni escribir las notas a través
//! de las APIs de accesibilidad del sistema.
//!
//! Con la accesibilidad activa, gpui-kit publica el texto de los campos (salvo los de
//! contraseña). Cualquier programa con permiso de Accesibilidad, que es justo el que
//! piden los agentes que controlan el ordenador, podría leer la nota abierta y escribir
//! en ella aunque la ventana esté excluida de las capturas. Por eso la app se crea sin
//! accesibilidad: solo queda visible el marco de la ventana (título y botones de cerrar,
//! minimizar y ampliar).
//!
//! Coste: VoiceOver y los demás lectores de pantalla no pueden usar la app.
//!
//! En builds de depuración, `NOTES_ALLOW_ACCESSIBILITY=1` la vuelve a activar, para poder
//! probar la interfaz con herramientas que la manejan por accesibilidad.

use gpui_kit::Application;

/// Solo en builds de desarrollo y con la variable de entorno explícita.
pub fn allowed() -> bool {
    cfg!(debug_assertions) && std::env::var_os("NOTES_ALLOW_ACCESSIBILITY").is_some()
}

pub fn application() -> Application {
    if allowed() {
        gpui_kit::application()
    } else {
        Application::new_inaccessible(gpui_kit::platform::current_platform(false))
    }
}

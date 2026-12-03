//! Endurecimiento del proceso: que otros programas del mismo usuario no puedan leer
//! nuestra memoria ni obtener un volcado de ella.
//!
//! | Medida                          | macOS | Linux | Windows |
//! |---------------------------------|-------|-------|---------|
//! | Sin volcados de memoria (core)  | sí    | sí    | —       |
//! | Impedir que se adjunte depurador| sí (`PT_DENY_ATTACH`) | sí (`PR_SET_DUMPABLE=0`, que además protege `/proc/<pid>/mem`) | pendiente |
//!
//! Nada de esto detiene a root/administrador: es una limitación del sistema, no de la app.
//!
//! En builds de depuración, `NOTES_ALLOW_DEBUGGER=1` desactiva el bloqueo del depurador.

/// Resultado del endurecimiento, para mostrarlo en la interfaz.
#[derive(Clone, Debug, Default)]
pub struct Hardening {
    pub warnings: Vec<String>,
}

pub fn harden_process() -> Hardening {
    let mut h = Hardening::default();

    #[cfg(unix)]
    disable_core_dumps(&mut h);

    let allow_debugger =
        cfg!(debug_assertions) && std::env::var_os("NOTES_ALLOW_DEBUGGER").is_some();
    if allow_debugger {
        h.warnings
            .push("Depurador permitido (NOTES_ALLOW_DEBUGGER, solo desarrollo)".into());
    } else {
        deny_debugger(&mut h);
    }

    h
}

#[cfg(unix)]
fn disable_core_dumps(h: &mut Hardening) {
    let zero = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: llamada al sistema con un puntero a una estructura válida.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &zero) } != 0 {
        h.warnings
            .push("No se pudieron desactivar los volcados de memoria".into());
    }
}

#[cfg(target_os = "macos")]
fn deny_debugger(h: &mut Hardening) {
    // SAFETY: PT_DENY_ATTACH no usa los demás argumentos.
    if unsafe { libc::ptrace(libc::PT_DENY_ATTACH, 0, std::ptr::null_mut(), 0) } != 0 {
        h.warnings.push("No se pudo bloquear el depurador".into());
    }
}

#[cfg(target_os = "linux")]
fn deny_debugger(h: &mut Hardening) {
    // Con DUMPABLE=0, /proc/<pid>/mem pasa a ser de root y ptrace del mismo usuario falla.
    // SAFETY: prctl con argumentos enteros.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        h.warnings.push("No se pudo bloquear el depurador".into());
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn deny_debugger(h: &mut Hardening) {
    h.warnings
        .push("Protección de memoria aún no implementada en este sistema".into());
}

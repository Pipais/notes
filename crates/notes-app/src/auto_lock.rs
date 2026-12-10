//! Tiempos de autobloqueo que se pueden elegir.
//!
//! El elegido se guarda cifrado dentro de cada baúl (`Vault::auto_lock_secs`), no en un
//! archivo aparte: así otro programa no puede alargarlo para que el baúl siga abierto más
//! tiempo. Sea cual sea, el baúl se bloquea también al suspender el equipo o al bloquear la
//! pantalla (ver system_lock.rs).

use std::time::Duration;

/// Opciones del menú, en segundos. `None`: solo al suspender o al bloquear la pantalla.
pub const CHOICES: [Option<u32>; 6] = [
    Some(60),
    Some(5 * 60),
    Some(15 * 60),
    Some(30 * 60),
    Some(60 * 60),
    None,
];

/// Por debajo de esto no se bloquea, aunque el baúl diga otra cosa: con menos, no daría
/// tiempo a usarlo.
const MIN_SECS: u32 = 60;

/// Cuánto tiempo sin actividad hasta bloquear, o `None` si no se bloquea por inactividad.
pub fn after(secs: Option<u32>) -> Option<Duration> {
    secs.map(|s| Duration::from_secs(u64::from(s.max(MIN_SECS))))
}

/// Texto de la opción en el menú.
pub fn label(secs: Option<u32>) -> String {
    match secs {
        None => "Solo al suspender o bloquear la pantalla".into(),
        Some(s) => {
            let minutes = s.max(MIN_SECS) / 60;
            match minutes {
                60 => "1 hora".into(),
                1 => "1 minuto".into(),
                m => format!("{m} minutos"),
            }
        }
    }
}

/// Texto de la barra de estado.
pub fn status(secs: Option<u32>) -> String {
    match secs {
        None => "Se bloquea al suspender o bloquear la pantalla".into(),
        Some(s) => {
            let minutes = s.max(MIN_SECS) / 60;
            if minutes == 60 {
                "Se bloquea tras 1 hora sin actividad".into()
            } else {
                format!("Se bloquea tras {minutes} min sin actividad")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_and_durations() {
        assert_eq!(label(Some(60)), "1 minuto");
        assert_eq!(label(Some(900)), "15 minutos");
        assert_eq!(label(Some(3600)), "1 hora");
        assert_eq!(status(Some(300)), "Se bloquea tras 5 min sin actividad");
        assert_eq!(after(None), None);
        // Un valor absurdo guardado en el baúl no bloquea al instante.
        assert_eq!(after(Some(0)), Some(Duration::from_secs(60)));
    }
}

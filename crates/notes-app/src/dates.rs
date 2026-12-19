//! Fechas en la lista de notas: "hace 5 min", "ayer", "3 dic" ("5 min ago",
//! "yesterday", "Dec 3" en inglés).

use std::time::{SystemTime, UNIX_EPOCH};

use crate::i18n::{self, Language};

const MONTHS: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
];

const MONTHS_EN: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Cuándo fue `secs` (segundos desde la época Unix), contado desde ahora y en la hora
/// local.
pub fn relative(secs: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    relative_to(secs, now, local_date, i18n::current())
}

/// `date` da (año, mes 1-12, día) de un instante; aparte para poder probarlo.
fn relative_to(
    secs: u64,
    now: u64,
    date: impl Fn(u64) -> (i64, u32, u32),
    language: Language,
) -> String {
    let english = language == Language::English;
    let ago = now.saturating_sub(secs);
    let (y, m, d) = date(secs);
    let today = date(now);
    if ago < 60 {
        return if english { "now" } else { "ahora" }.into();
    }
    if (y, m, d) == today {
        return match (ago < 3600, english) {
            (true, false) => format!("hace {} min", ago / 60),
            (true, true) => format!("{} min ago", ago / 60),
            (false, false) => format!("hace {} h", ago / 3600),
            (false, true) => format!("{} h ago", ago / 3600),
        };
    }
    if (y, m, d) == date(now.saturating_sub(86_400)) {
        return if english { "yesterday" } else { "ayer" }.into();
    }
    let i = (m.clamp(1, 12) - 1) as usize;
    match (y == today.0, english) {
        (true, false) => format!("{d} {}", MONTHS[i]),
        (true, true) => format!("{} {d}", MONTHS_EN[i]),
        (false, false) => format!("{d} {} {y}", MONTHS[i]),
        (false, true) => format!("{} {d}, {y}", MONTHS_EN[i]),
    }
}

/// Año, mes y día en la hora local.
fn local_date(secs: u64) -> (i64, u32, u32) {
    let (y, m, d, _, _, _) = local_datetime(secs);
    (y, m, d)
}

/// Año, mes, día, hora, minuto y segundo en la hora local.
#[cfg(unix)]
pub fn local_datetime(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let Ok(t) = libc::time_t::try_from(secs) else {
        return utc_datetime(secs);
    };
    // SAFETY: `tm` es una estructura de C que se rellena entera; `localtime_r` es la
    // versión segura entre hilos.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&t, &mut tm).is_null() };
    if !ok {
        return utc_datetime(secs);
    }
    (
        i64::from(tm.tm_year) + 1900,
        (tm.tm_mon + 1) as u32,
        tm.tm_mday as u32,
        tm.tm_hour as u32,
        tm.tm_min as u32,
        tm.tm_sec.clamp(0, 59) as u32,
    )
}

/// Año, mes, día, hora, minuto y segundo en la hora local (UTC fuera de Unix).
#[cfg(not(unix))]
pub fn local_datetime(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    utc_datetime(secs)
}

/// Fecha y hora civil en UTC.
pub fn utc_datetime(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let (y, m, d) = utc_date(secs);
    let day_secs = (secs % 86_400) as u32;
    (
        y,
        m,
        d,
        day_secs / 3600,
        (day_secs % 3600) / 60,
        day_secs % 60,
    )
}

/// Fecha civil en UTC (algoritmo de Howard Hinnant).
pub fn utc_date(secs: u64) -> (i64, u32, u32) {
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_dates() {
        assert_eq!(utc_date(0), (1970, 1, 1));
        // 5 de diciembre de 2026, 12:00 UTC.
        assert_eq!(utc_date(1_796_472_000), (2026, 12, 5));
        assert_eq!(utc_date(951_782_400), (2000, 2, 29));
        assert_eq!(utc_datetime(1_796_472_000 + 3661), (2026, 12, 5, 13, 1, 1));
    }

    #[test]
    fn relative_texts() {
        let now = 1_796_472_000; // 5 dic 2026, 12:00 UTC
        let r = |secs| relative_to(secs, now, utc_date, Language::Spanish);
        assert_eq!(r(now - 30), "ahora");
        assert_eq!(r(now - 5 * 60), "hace 5 min");
        assert_eq!(r(now - 2 * 3600), "hace 2 h");
        assert_eq!(r(now - 20 * 3600), "ayer");
        assert_eq!(r(now - 3 * 86_400), "2 dic");
        assert_eq!(r(now - 400 * 86_400), "31 oct 2025");

        let en = |secs| relative_to(secs, now, utc_date, Language::English);
        assert_eq!(en(now - 30), "now");
        assert_eq!(en(now - 5 * 60), "5 min ago");
        assert_eq!(en(now - 2 * 3600), "2 h ago");
        assert_eq!(en(now - 20 * 3600), "yesterday");
        assert_eq!(en(now - 3 * 86_400), "Dec 2");
        assert_eq!(en(now - 400 * 86_400), "Oct 31, 2025");
    }
}

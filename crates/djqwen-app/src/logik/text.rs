//! Zahlen und Zeiten, wie man sie auf Deutsch liest.

/// Minuten und Sekunden, etwa „3:07“; ab einer Stunde „1:02:03“.
pub fn zeit(sekunden: f64) -> String {
    let s = sekunden.max(0.0) as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Gesamtlänge in Worten, etwa „42 Minuten“ oder „1 Std. 12 Min.“.
pub fn dauer_lang(sekunden: f64) -> String {
    let minuten = (sekunden.max(0.0) / 60.0).round() as u64;
    match (minuten / 60, minuten % 60) {
        (0, 1) => "1 Minute".into(),
        (0, m) => format!("{m} Minuten"),
        (h, m) => format!("{h} Std. {m} Min."),
    }
}

/// Zahl mit Tausenderpunkten.
pub fn tausender(n: usize) -> String {
    let s = n.to_string();
    let mut aus = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            aus.push('.');
        }
        aus.push(c);
    }
    aus
}

/// „1 Album“, „3 Alben“.
pub fn anzahl(n: usize, eins: &str, viele: &str) -> String {
    format!("{} {}", tausender(n), if n == 1 { eins } else { viele })
}

/// Kommazahl mit deutschem Komma.
pub fn komma(wert: f64, stellen: usize) -> String {
    format!("{wert:.stellen$}").replace('.', ",")
}

/// Speichergröße, etwa „1,4 GB“.
pub fn groesse(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{} GB", komma(b / 1e9, 1))
    } else if b >= 1e6 {
        format!("{} MB", komma(b / 1e6, 0))
    } else if bytes > 0 {
        format!("{} kB", komma((b / 1e3).max(1.0), 0))
    } else {
        "leer".into()
    }
}

/// Wie lange etwas her ist; beide Zeiten in Unix-Sekunden.
pub fn vor_wann(damals: u64, jetzt: u64) -> String {
    let s = jetzt.saturating_sub(damals);
    match s {
        0..90 => "gerade eben".into(),
        90..3600 => format!("vor {} Minuten", s / 60),
        3600..7200 => "vor einer Stunde".into(),
        7200..86_400 => format!("vor {} Stunden", s / 3600),
        86_400..172_800 => "gestern".into(),
        _ => format!("vor {} Tagen", s / 86_400),
    }
}

/// Titelname für Meldungen, gekürzt.
pub fn kurz_titel(t: &djqwen_modell::Titel) -> String {
    let name = super::katalog::titelname(t);
    match name.char_indices().nth(40) {
        Some((i, _)) => format!("{}…", name[..i].trim_end()),
        None => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schreibweisen() {
        assert_eq!(zeit(187.4), "3:07");
        assert_eq!(zeit(3723.0), "1:02:03");
        assert_eq!(zeit(-3.0), "0:00");
        assert_eq!(dauer_lang(2520.0), "42 Minuten");
        assert_eq!(dauer_lang(4320.0), "1 Std. 12 Min.");
        assert_eq!(tausender(50_000), "50.000");
        assert_eq!(tausender(999), "999");
        assert_eq!(tausender(1_234_567), "1.234.567");
        assert_eq!(anzahl(1, "Album", "Alben"), "1 Album");
        assert_eq!(komma(-9.25, 1), "-9,2");
        assert_eq!(groesse(1_400_000_000), "1,4 GB");
        assert_eq!(groesse(0), "leer");
        assert_eq!(vor_wann(100, 130), "gerade eben");
        assert_eq!(vor_wann(0, 7300), "vor 2 Stunden");
    }
}

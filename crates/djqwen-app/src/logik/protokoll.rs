//! Kleine, rotierende Protokolldatei. Nur feste Texte und Codestellen: nie Zugangsdaten,
//! Adressen oder Liedtitel (höchstens als [`kennung`]).

use std::fs::{File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// Darüber wird die Datei zur Seite gelegt; die vorige fällt weg.
const HOECHSTENS: u64 = 128 * 1024;

static DATEI: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Adresse oder Titel unkenntlich, aber wiedererkennbar.
pub fn kennung(text: &str) -> String {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    format!("#{:08x}", h.finish() as u32)
}

fn oeffnen(pfad: &Path) -> std::io::Result<File> {
    if std::fs::metadata(pfad).is_ok_and(|m| m.len() > HOECHSTENS) {
        std::fs::rename(pfad, pfad.with_extension("log.1"))?;
    }
    OpenOptions::new().create(true).append(true).open(pfad)
}

pub fn datei() -> Option<PathBuf> {
    DATEI.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Eine Zeile anhängen. Scheitert das Schreiben, geht es ohne weiter.
pub fn notiz(text: &str) {
    let datei = DATEI.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(pfad) = datei.as_deref() else { return };
    let zeit = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Ok(mut f) = oeffnen(pfad) {
        let _ = writeln!(f, "{zeit} {text}");
    }
}

/// Protokoll anlegen und jede Panik festhalten, gleich in welchem Faden.
pub fn einrichten(pfad: PathBuf) {
    if let Some(ordner) = pfad.parent() {
        let _ = std::fs::create_dir_all(ordner);
    }
    *DATEI.lock().unwrap_or_else(PoisonError::into_inner) = Some(pfad);
    std::panic::set_hook(Box::new(|p| {
        let ort = p
            .location()
            .map(|o| format!("{}:{}", o.file(), o.line()))
            .unwrap_or_default();
        // Zusammengesetzte Meldungen könnten Namen enthalten, feste Texte nicht.
        let was = p.payload().downcast_ref::<&str>().copied().unwrap_or("");
        let zeile = format!("Panik bei {ort} {was}");
        notiz(&zeile);
        let _ = writeln!(std::io::stderr(), "{zeile}");
    }));
}

/// `f` ausführen; eine Panik beendet nur diesen Aufruf, nicht die App. Gehört um jeden
/// Rückruf, den AppKit oder eine Warteschlange aufruft.
pub fn abfangen<R>(wo: &str, f: impl FnOnce() -> R) -> Option<R> {
    let r = catch_unwind(AssertUnwindSafe(f));
    if r.is_err() {
        notiz(&format!("Panik abgefangen in {wo}"));
    }
    r.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faengt_paniken_bleibt_klein_und_verraet_nichts() {
        let tmp = tempfile::tempdir().unwrap();
        let datei = tmp.path().join("logs/djqwen.log");
        einrichten(datei.clone());
        assert_eq!(abfangen("hier", || 1), Some(1));
        let geheim = String::from("http://geheim.example");
        assert_eq!(abfangen("dort", || panic!("{geheim}")), None::<()>);
        for _ in 0..3000 {
            notiz("eine Zeile, die den Platz füllt, bis gewechselt wird");
        }
        assert!(std::fs::metadata(&datei).unwrap().len() <= HOECHSTENS + 100);
        let alt = std::fs::read_to_string(datei.with_extension("log.1")).unwrap();
        assert!(alt.contains("Panik abgefangen in dort") && !alt.contains("geheim"));
        assert!(!kennung(&geheim).contains("geheim"));
        let _ = std::panic::take_hook();
        *DATEI.lock().unwrap() = None;
    }
}

//! Der macOS-Schlüsselbund und die wenigen Angaben, die aus der alten DjQwen-App
//! übernommen werden können. Werte erscheinen nie in Meldungen.

use djqwen_app::logik::anschluss::Tresor;
use objc2::AllocAnyThread;
use objc2_foundation::{NSString, NSUserDefaults};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};

const ALTE_APP: &str = "com.gho.djqwen";
const NICHT_DA: i32 = -25300;

/// Jede Fassung hat ihren eigenen Dienst.
fn dienst() -> String {
    super::steuerung::fassung().dienst
}

pub struct Schluesselbund;

impl Tresor for Schluesselbund {
    fn holen(&self, konto: &str) -> Result<Option<String>, String> {
        match get_generic_password(&dienst(), konto) {
            Ok(b) => Ok(String::from_utf8(b).ok()),
            Err(e) if e.code() == NICHT_DA => Ok(None),
            Err(e) => Err(format!(
                "Der Schlüsselbund verweigert den Zugriff (Fehler {}).",
                e.code()
            )),
        }
    }

    fn ablegen(&self, konto: &str, wert: &str) -> Result<(), String> {
        set_generic_password(&dienst(), konto, wert.as_bytes()).map_err(|e| {
            format!(
                "Das ließ sich nicht im Schlüsselbund speichern (Fehler {}).",
                e.code()
            )
        })
    }

    fn entfernen(&self, konto: &str) -> Result<(), String> {
        match delete_generic_password(&dienst(), konto) {
            Err(e) if e.code() != NICHT_DA => Err(format!(
                "Der Eintrag im Schlüsselbund blieb stehen (Fehler {}).",
                e.code()
            )),
            _ => Ok(()),
        }
    }
}

/// Die Jellyfin-Adresse aus den Einstellungen der alten App, falls es eine gibt.
pub fn alte_adresse() -> Option<String> {
    let d = NSUserDefaults::initWithSuiteName(
        NSUserDefaults::alloc(),
        Some(&NSString::from_str(ALTE_APP)),
    )?;
    let a = d
        .stringForKey(&NSString::from_str("jellyfin.url"))?
        .to_string();
    let a = a.trim();
    (!a.is_empty()).then(|| a.to_owned())
}

/// Den API-Schlüssel der alten App lesen. macOS fragt dabei womöglich nach; das
/// blockiert, gehört also in den Hintergrund.
pub fn alter_schluessel() -> Result<String, String> {
    match get_generic_password(ALTE_APP, "jellyfin-api-key") {
        Ok(b) => String::from_utf8(b)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| "Der gespeicherte Schlüssel ist leer.".to_owned()),
        Err(e) if e.code() == NICHT_DA => {
            Err("In der alten App ist kein Schlüssel gespeichert.".into())
        }
        Err(_) => Err("Den Schlüssel durfte ich nicht lesen. Trag ihn selbst ein.".into()),
    }
}

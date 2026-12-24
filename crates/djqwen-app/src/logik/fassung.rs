//! Vorschau und fertige Fassung teilen sich nichts: Ordner und Schlüsselbund-Dienst
//! folgen aus der Bündelkennung.

use djqwen_ton::Ausgabe;

/// Kennung der Vorschau; auch ohne Bündel (nacktes Programm) gilt sie.
pub const VORSCHAU: &str = "com.gho.djqwen.vorschau";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fassung {
    /// Unter `Library/Application Support`.
    pub daten: String,
    /// Unter `Library/Caches`.
    pub cache: String,
    /// Dienst im Schlüsselbund.
    pub dienst: String,
    /// Name der Protokolldatei unter `Library/Logs/DjQwen`.
    pub protokoll: &'static str,
}

impl Fassung {
    pub fn aus(kennung: Option<&str>) -> Self {
        let kennung = kennung.filter(|k| !k.is_empty()).unwrap_or(VORSCHAU);
        let vorschau = kennung == VORSCHAU;
        Self {
            // Die Vorschau behält ihren bisherigen Ordner.
            daten: if vorschau {
                "DjQwenVorschau".into()
            } else {
                kennung.into()
            },
            cache: kennung.into(),
            dienst: kennung.into(),
            protokoll: if vorschau {
                "vorschau.log"
            } else {
                "djqwen.log"
            },
        }
    }
}

/// Wohin der Ton geht: Prüfläufe sind am Gerät stumm, gleich wie laut der Rechner steht.
/// Die Lautstärke des Systems rührt niemand an.
pub fn ausgabe(pruefbetrieb: bool) -> Ausgabe {
    if pruefbetrieb {
        Ausgabe::GeraetLautlos
    } else {
        Ausgabe::Geraet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prueflaeufe_sind_lautlos() {
        assert_eq!(ausgabe(true), Ausgabe::GeraetLautlos);
        assert_eq!(ausgabe(false), Ausgabe::Geraet);
    }

    #[test]
    fn vorschau_bleibt_und_die_endfassung_teilt_nichts() {
        let v = Fassung::aus(None);
        assert_eq!(v, Fassung::aus(Some(VORSCHAU)));
        assert_eq!(
            (v.daten.as_str(), v.dienst.as_str()),
            ("DjQwenVorschau", VORSCHAU)
        );
        let f = Fassung::aus(Some("com.gho.djqwen2"));
        assert_eq!(f.daten, "com.gho.djqwen2");
        assert!(f.daten != v.daten && f.cache != v.cache && f.dienst != v.dienst);
    }
}

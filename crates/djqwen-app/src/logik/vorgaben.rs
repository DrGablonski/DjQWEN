//! Die Einstellungen, die zwischen zwei Starts bleiben. Keine Zugangsdaten.

use serde::{Deserialize, Serialize};

/// Kürzeste und längste wählbare Mischung in Sekunden.
pub const MIX_GRENZEN: (f64, f64) = (2.0, 16.0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vorgaben {
    pub automatisch: bool,
    pub dauer_mix: f64,
    pub ansagen: bool,
    /// Wie oft angesagt wird (0..1).
    pub gerede: f64,
    pub energie: f64,
    pub neugier: f64,
    pub lautstaerke: f64,
    /// Name der Systemstimme; leer = von selbst.
    pub stimme: String,
    pub ki: bool,
    pub ki_adresse: String,
    pub ki_modell: String,
    /// Fehlende Cover und Songtexte im Netz suchen.
    pub netzsuche: bool,
    /// Die Mediathek im Hintergrund analysieren.
    pub anhoeren: bool,
    /// Stand der Vorgaben; ältere werden beim Lesen angepasst.
    pub fassung: u32,
}

/// Ab dieser Fassung ist die Netzsuche von Haus aus an.
const FASSUNG: u32 = 1;

impl Default for Vorgaben {
    fn default() -> Self {
        Self {
            automatisch: true,
            dauer_mix: super::uebergang::DAUER_MIX,
            ansagen: false,
            gerede: 0.25,
            energie: 0.5,
            neugier: 0.35,
            lautstaerke: 0.7,
            stimme: String::new(),
            ki: false,
            ki_adresse: String::new(),
            ki_modell: String::new(),
            netzsuche: true,
            anhoeren: true,
            fassung: FASSUNG,
        }
    }
}

impl Vorgaben {
    pub fn aus_json(text: Option<&str>) -> Self {
        let mut v: Self = text
            .and_then(|t| {
                let mut v: Self = serde_json::from_str(t).ok()?;
                // Früher war „aus“ die Vorgabe, ohne dass jemand es so gewählt hätte.
                if !t.contains("\"fassung\"") {
                    v.netzsuche = true;
                }
                v.fassung = FASSUNG;
                Some(v)
            })
            .unwrap_or_default();
        let anteil = |x: f64| {
            if x.is_finite() {
                x.clamp(0.0, 1.0)
            } else {
                0.5
            }
        };
        v.gerede = anteil(v.gerede);
        v.energie = anteil(v.energie);
        v.neugier = anteil(v.neugier);
        v.lautstaerke = anteil(v.lautstaerke);
        v.dauer_mix = if v.dauer_mix.is_finite() {
            v.dauer_mix.clamp(MIX_GRENZEN.0, MIX_GRENZEN.1)
        } else {
            super::uebergang::DAUER_MIX
        };
        v
    }

    pub fn json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hin_und_zurueck_und_unsinn() {
        let alt = Vorgaben::aus_json(Some(r#"{"netzsuche": false}"#));
        assert!(alt.netzsuche, "neue Vorgabe");
        let v = Vorgaben {
            netzsuche: false,
            stimme: "Anna".into(),
            ..Vorgaben::default()
        };
        assert_eq!(Vorgaben::aus_json(Some(&v.json())), v);
        assert_eq!(Vorgaben::aus_json(Some("kaputt")), Vorgaben::default());
        let v = Vorgaben::aus_json(Some(r#"{"dauer_mix": 900, "lautstaerke": -3}"#));
        assert_eq!((v.dauer_mix, v.lautstaerke), (MIX_GRENZEN.1, 0.0));
    }
}

//! Für `--serverprobe`: die Zugangszeile von der Standardeingabe lesen und Ausgaben
//! schwärzen. Adresse, Benutzername und Passwort verlassen dieses Modul nur an die
//! Verbinden-Seite.

use djqwen_modell::QuellenArt;

pub struct Zugangszeile {
    pub adresse: String,
    pub benutzer: String,
    pub passwort: String,
    /// Ohne Angabe wird erst Jellyfin, dann Navidrome versucht.
    pub art: Option<QuellenArt>,
}

impl Zugangszeile {
    /// Die Fehlermeldung nennt nie etwas aus der Zeile.
    pub fn lesen(zeile: &str) -> Result<Self, &'static str> {
        const FORM: &str =
            "Erwartet eine JSON-Zeile mit adresse, benutzer und passwort auf der Standardeingabe.";
        let w: serde_json::Value = serde_json::from_str(zeile.trim()).map_err(|_| FORM)?;
        let feld = |name: &str| w.get(name).and_then(|v| v.as_str()).ok_or(FORM);
        let art = match w.get("art").and_then(|v| v.as_str()) {
            Some("jellyfin") => Some(QuellenArt::Jellyfin),
            Some("navidrome") => Some(QuellenArt::Navidrome),
            _ => None,
        };
        let z = Self {
            adresse: feld("adresse")?.trim().to_owned(),
            benutzer: feld("benutzer")?.trim().to_owned(),
            passwort: feld("passwort")?.to_owned(),
            art,
        };
        if z.adresse.is_empty() || z.benutzer.is_empty() {
            return Err(FORM);
        }
        Ok(z)
    }

    pub fn schwaerzer(&self) -> Schwaerzer {
        let ohne_schema = self
            .adresse
            .split_once("://")
            .map_or(self.adresse.as_str(), |(_, r)| r);
        let rechner = ohne_schema.split('/').next().unwrap_or_default();
        let nur_name = rechner.rsplit_once(':').map_or(rechner, |(n, _)| n);
        let mut weg: Vec<String> = [
            self.adresse.as_str(),
            ohne_schema,
            rechner,
            nur_name,
            &self.benutzer,
            &self.passwort,
        ]
        .into_iter()
        .filter(|s| s.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect();
        // Lange zuerst, sonst bleiben Reste stehen.
        weg.sort_by_key(|s| std::cmp::Reverse(s.len()));
        weg.dedup();
        Schwaerzer(weg)
    }
}

#[derive(Clone, Default)]
pub struct Schwaerzer(Vec<String>);

impl Schwaerzer {
    pub fn schwaerzen(&self, text: &str) -> String {
        // Adressen samt Anfrageteil (darin stehen bei Subsonic Name und Kennzeichen).
        let mut t = text
            .split(' ')
            .map(|w| if w.contains("://") { "<Adresse>" } else { w })
            .collect::<Vec<_>>()
            .join(" ");
        for geheim in &self.0 {
            // Ohne Rücksicht auf Groß- und Kleinschreibung.
            while let Some(i) = t.to_lowercase().find(geheim.as_str()) {
                match t.get(i..i + geheim.len()) {
                    Some(_) => t.replace_range(i..i + geheim.len(), "***"),
                    // Kleinschreibung hat die Längen verschoben: lieber alles weg.
                    None => return "***".into(),
                }
            }
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nichts_aus_der_zugangszeile_erscheint() {
        let z = Zugangszeile::lesen(
            r#"{"adresse":"http://Musik.example.org:4533","benutzer":"Kim Muster","passwort":"sehr geheim"}"#,
        )
        .unwrap();
        let s = z.schwaerzer();
        let aus = s.schwaerzen(
            "Fehler bei http://x/rest?u=kim&t=1 (musik.example.org) für kim muster: sehr geheim",
        );
        assert_eq!(aus, "Fehler bei <Adresse> (***) für ***: ***");
        assert!(Zugangszeile::lesen("{\"passwort\":\"sehr geheim\"}").is_err());
    }
}

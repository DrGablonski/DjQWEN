//! Musikquellen (Navidrome, Jellyfin, Ordner), ladender Tonstrom, Mediathek,
//! Cover und Liedtexte. Alle Aufrufe blockieren und gehören in Hintergrundthreads.

mod adresse;
mod aehnlich;
mod auslese;
mod bilder;
mod doppelte;
mod jellyfin;
mod liedtexte;
mod mediathek;
mod netz;
mod ordner;
mod strom;
mod subsonic;

use std::path::Path;
use std::sync::Arc;

use djqwen_modell::{Fehler, Geheimnis, Musikquelle, QuellenArt, Zugang};

pub use adresse::{adressen, art_erkennen, finden as adresse_finden, jellyfin_kennung};
pub use bilder::{Coverlager, hauptfarben};
pub use jellyfin::Jellyfin;
pub use liedtexte::{Liedtextlager, lrc_lesen};
pub use mediathek::{EIGENE_VORSILBE, Mediathek};
pub use ordner::Ordner;
pub use strom::{Netzstrom, STROM_GRENZE, Stromlager, Stromschluessel, nachrangig};
pub use subsonic::Navidrome;

/// Ergebnis einer Anmeldung. `zugang` ist das, was die App speichern soll:
/// die vollständige Adresse und bei Jellyfin das Token statt des Passworts.
pub struct Verbindung {
    pub quelle: Arc<dyn Musikquelle>,
    pub zugang: Zugang,
}

/// Verbindet und prüft die Anmeldung; `cache` ist der Cacheordner der App.
pub fn anmelden(zugang: &Zugang, cache: &Path) -> Result<Verbindung, Fehler> {
    let mut z = zugang.clone();
    if matches!(z.art, QuellenArt::Jellyfin | QuellenArt::Navidrome) {
        z.adresse = adresse::finden(&zugang.adresse, z.art)?;
    }
    let lager = Stromlager::neu(&cache.join("strom"), STROM_GRENZE);
    let quelle: Arc<dyn Musikquelle> = match z.art {
        QuellenArt::Navidrome => {
            let q = Navidrome::neu(&z.adresse, &z.benutzer, z.geheimnis.clone(), lager)?;
            q.pruefen()?;
            Arc::new(q)
        }
        QuellenArt::Jellyfin => {
            let q = Jellyfin::neu(&z.adresse, &z.benutzer, z.geheimnis.clone(), cache, lager)?;
            q.pruefen()?;
            if let Some(token) = q.schluessel() {
                z.geheimnis = token;
            }
            Arc::new(q)
        }
        QuellenArt::Ordner => {
            let q = Ordner::neu(Path::new(&z.adresse));
            q.pruefen()?;
            Arc::new(q)
        }
        QuellenArt::Beispiel => {
            return Err(Fehler::Unlesbar(
                "Die Beispiele haben keine Musikquelle.".into(),
            ));
        }
    };
    Ok(Verbindung { quelle, zugang: z })
}

pub fn verbinden(zugang: &Zugang, cache: &Path) -> Result<Arc<dyn Musikquelle>, Fehler> {
    anmelden(zugang, cache).map(|v| v.quelle)
}

/// Legt die Quelle ohne jeden Netzzugriff an (Start ohne Netz): bereits geladene
/// Titel spielen aus dem Cache. Die Adresse muss aus [`anmelden`] stammen.
pub fn ohne_pruefung(zugang: &Zugang, cache: &Path) -> Result<Arc<dyn Musikquelle>, Fehler> {
    let lager = Stromlager::neu(&cache.join("strom"), STROM_GRENZE);
    let z = zugang;
    let erste = || {
        adressen(&z.adresse)?
            .into_iter()
            .next()
            .ok_or(Fehler::NichtErreichbar("Die Adresse ist ungültig.".into()))
    };
    let geheimnis: Geheimnis = z.geheimnis.clone();
    Ok(match z.art {
        QuellenArt::Navidrome => {
            Arc::new(Navidrome::neu(&erste()?, &z.benutzer, geheimnis, lager)?)
        }
        QuellenArt::Jellyfin => Arc::new(Jellyfin::neu(
            &erste()?,
            &z.benutzer,
            geheimnis,
            cache,
            lager,
        )?),
        QuellenArt::Ordner => Arc::new(Ordner::neu(Path::new(&z.adresse))),
        QuellenArt::Beispiel => return anmelden(z, cache).map(|v| v.quelle),
    })
}

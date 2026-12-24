//! Schnittstelle zu Musikservern und Ordnern.

use std::fmt;
use std::io::{Read, Seek};

use crate::{Album, Liedtext, Playlist, QuellenArt, Titel};

/// Passwort oder Schlüssel. Erscheint nie in Ausgaben.
#[derive(Clone, PartialEq, Eq)]
pub enum Geheimnis {
    Keins,
    Passwort(String),
    /// Zugangsschlüssel des Servers (Jellyfin: API-Schlüssel oder Sitzungstoken).
    Schluessel(String),
}

impl fmt::Debug for Geheimnis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Keins => "Keins",
            Self::Passwort(_) => "Passwort(…)",
            Self::Schluessel(_) => "Schluessel(…)",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zugang {
    pub art: QuellenArt,
    /// Serveradresse oder Ordnerpfad.
    pub adresse: String,
    pub benutzer: String,
    pub geheimnis: Geheimnis,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fehler {
    /// Server oder Datei nicht erreichbar.
    NichtErreichbar(String),
    /// Benutzer, Passwort oder Schlüssel stimmen nicht.
    Abgelehnt,
    NichtGefunden,
    /// Unerwartete Antwort oder kaputte Datei.
    Unlesbar(String),
    Abgebrochen,
    /// Der neue Stand hätte den vorhandenen Bestand (weitgehend) gelöscht und wurde nicht
    /// übernommen; der Text ist für die Oberfläche.
    Verlust(String),
}

impl fmt::Display for Fehler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NichtErreichbar(s) => write!(f, "Nicht erreichbar: {s}"),
            Self::Abgelehnt => f.write_str("Benutzername oder Passwort stimmt nicht."),
            Self::NichtGefunden => f.write_str("Nicht gefunden."),
            Self::Unlesbar(s) => write!(f, "Unerwartete Antwort: {s}"),
            Self::Abgebrochen => f.write_str("Abgebrochen."),
            Self::Verlust(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Fehler {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Fortschritt {
    pub fertig: usize,
    /// 0 = noch unbekannt.
    pub gesamt: usize,
}

/// Alles, was eine Quelle beisteuert.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lieferung {
    pub titel: Vec<Titel>,
    pub alben: Vec<Album>,
    pub playlists: Vec<Playlist>,
}

/// Eine Musikbibliothek (Jellyfin) oder ein Musikordner (Navidrome) eines Servers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bibliothek {
    pub id: String,
    pub name: String,
    /// Anzahl der Titel.
    pub anzahl: usize,
    /// Ohne eigene Auswahl wird sie geladen (klingt nicht nach Hörbuch oder Podcast).
    pub vorschlag: bool,
}

/// Was an den Server gemeldet wird, damit Zähler und „Zuletzt gehört“ stimmen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Meldung {
    Begonnen,
    /// Lange genug gehört (halber Titel oder vier Minuten).
    Gehoert,
    Beendet {
        position: f64,
    },
}

/// Lesbarer, springbarer Datenstrom einer Tondatei. Lesen darf auf Netzdaten warten.
pub trait Tonstrom: Read + Seek + Send + Sync {
    /// Länge in Byte, falls bekannt.
    fn laenge(&self) -> Option<u64>;
}

impl Tonstrom for std::fs::File {
    fn laenge(&self) -> Option<u64> {
        self.metadata().ok().map(|m| m.len())
    }
}

impl<T: AsRef<[u8]> + Send + Sync> Tonstrom for std::io::Cursor<T> {
    fn laenge(&self) -> Option<u64> {
        Some(self.get_ref().as_ref().len() as u64)
    }
}

/// Ein Musikserver oder Ordner. Alle Aufrufe blockieren und gehören in einen
/// Hintergrundthread. Ids sind hier die rohen Ids der Quelle ohne Vorsilbe.
pub trait Musikquelle: Send + Sync {
    fn art(&self) -> QuellenArt;

    /// Verbindung und Anmeldung prüfen.
    fn pruefen(&self) -> Result<ServerInfo, Fehler>;

    /// Alles laden. `weiter` erhält den Stand und liefert `false`, um abzubrechen.
    fn alles_laden(&self, weiter: &dyn Fn(Fortschritt) -> bool) -> Result<Lieferung, Fehler>;

    /// Originaldatei öffnen; Netzquellen laden beim Lesen nach.
    fn oeffnen(&self, titel: &Titel) -> Result<Box<dyn Tonstrom>, Fehler>;

    /// Bilddaten des Covers in etwa dieser Kantenlänge; `None` = die Quelle hat keins.
    fn cover(&self, album: &Album, kante: u32) -> Result<Option<Vec<u8>>, Fehler>;

    fn liedtext(&self, titel: &Titel) -> Result<Option<Liedtext>, Fehler>;

    fn melden(&self, titel: &Titel, meldung: Meldung) -> Result<(), Fehler>;

    fn favorit(&self, titel: &Titel, an: bool) -> Result<(), Fehler>;

    /// Wählbare Bibliotheken; leer, wenn die Quelle keine kennt.
    fn bibliotheken(&self) -> Result<Vec<Bibliothek>, Fehler> {
        Ok(Vec::new())
    }

    /// Ids der zu ladenden Bibliotheken; `None` = die Vorschläge. Gilt ab dem
    /// nächsten [`Musikquelle::alles_laden`].
    fn bibliotheken_waehlen(&self, _auswahl: Option<&[String]>) {}

    /// Ließ sich beim letzten [`Musikquelle::alles_laden`] ein Teil nicht lesen?
    fn teile_fehlten(&self) -> bool {
        false
    }

    /// Format dessen, was [`Musikquelle::oeffnen`] wirklich liefert; weicht vom
    /// Titel ab, wenn der Server umwandelt.
    fn stromformat(&self, titel: &Titel) -> String {
        titel.format.clone()
    }
}

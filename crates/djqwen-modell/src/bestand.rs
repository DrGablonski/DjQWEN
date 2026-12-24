//! Titel, Alben und Playlists, unabhängig von ihrer Quelle.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::hauptkuenstler;

/// Eindeutige Kennung in der Form `<quelle>:<id der quelle>`, etwa `navidrome:4f2a`.
pub type Kennung = Arc<str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QuellenArt {
    Jellyfin,
    Navidrome,
    Ordner,
    /// Eingebaute Beispiele für Vorschau und Tests; ohne Ton.
    Beispiel,
}

impl QuellenArt {
    pub fn name(self) -> &'static str {
        match self {
            Self::Jellyfin => "Jellyfin",
            Self::Navidrome => "Navidrome",
            Self::Ordner => "Ordner",
            Self::Beispiel => "Beispiel",
        }
    }

    pub fn vorsilbe(self) -> &'static str {
        match self {
            Self::Jellyfin => "jellyfin",
            Self::Navidrome => "navidrome",
            Self::Ordner => "ordner",
            Self::Beispiel => "beispiel",
        }
    }

    pub fn kennung(self, roh: &str) -> Kennung {
        format!("{}:{roh}", self.vorsilbe()).into()
    }

    /// Quelle und rohe Id einer Kennung.
    pub fn zerlegen(kennung: &str) -> Option<(Self, &str)> {
        let (vorn, roh) = kennung.split_once(':')?;
        let art = [
            Self::Jellyfin,
            Self::Navidrome,
            Self::Ordner,
            Self::Beispiel,
        ]
        .into_iter()
        .find(|a| a.vorsilbe() == vorn)?;
        (!roh.is_empty()).then_some((art, roh))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Titel {
    pub id: Kennung,
    pub titel: String,
    /// Interpret dieses Titels (kann vom Albumkünstler abweichen).
    pub kuenstler: String,
    pub album: String,
    pub album_id: Option<Kennung>,
    pub nummer: Option<u32>,
    pub scheibe: Option<u32>,
    pub jahr: Option<u16>,
    pub genres: Vec<String>,
    /// Länge in Sekunden; 0 = unbekannt.
    pub dauer: f64,
    /// Dateiendung ohne Punkt, etwa `flac`; hilft dem Dekoder.
    pub format: String,
    pub favorit: bool,
    pub gespielt: u32,
    /// Vom Server oder aus Tags; die eigene Analyse hat Vorrang.
    pub bpm: Option<f64>,
    /// Lautheit in LUFS, falls die Quelle sie kennt.
    pub lufs: Option<f64>,
}

impl Titel {
    pub fn quelle(&self) -> Option<QuellenArt> {
        QuellenArt::zerlegen(&self.id).map(|(a, _)| a)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Album {
    pub id: Kennung,
    pub titel: String,
    pub kuenstler: String,
    pub jahr: Option<u16>,
    pub genres: Vec<String>,
    /// Schlüssel, mit dem die Quelle das Cover ausliefert; `None` = die Quelle hat keins.
    pub cover: Option<String>,
    /// MusicBrainz-Id der Veröffentlichung, falls getaggt.
    pub mbid: Option<String>,
    /// Titel in Albumreihenfolge.
    pub titel_ids: Vec<Kennung>,
    /// Unterscheidet Fassungen gleichen Namens, etwa „MP3“ oder „14 Titel“.
    pub zusatz: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    pub id: Kennung,
    pub name: String,
    pub titel_ids: Vec<Kennung>,
}

/// Der ganze Musikbestand als unveränderliche Momentaufnahme mit Nachschlagetabellen.
#[derive(Debug, Default)]
pub struct Bestand {
    pub titel: Vec<Arc<Titel>>,
    pub alben: Vec<Arc<Album>>,
    pub playlists: Vec<Arc<Playlist>>,
    nach_titel: HashMap<Kennung, usize>,
    nach_album: HashMap<Kennung, usize>,
}

impl Bestand {
    /// Doppelte Kennungen werden übergangen (die erste gewinnt).
    pub fn neu(titel: Vec<Titel>, alben: Vec<Album>, playlists: Vec<Playlist>) -> Self {
        let mut b = Self::default();
        for t in titel {
            if !b.nach_titel.contains_key(&t.id) {
                b.nach_titel.insert(t.id.clone(), b.titel.len());
                b.titel.push(Arc::new(t));
            }
        }
        for a in alben {
            if !b.nach_album.contains_key(&a.id) {
                b.nach_album.insert(a.id.clone(), b.alben.len());
                b.alben.push(Arc::new(a));
            }
        }
        b.playlists = playlists.into_iter().map(Arc::new).collect();
        b
    }

    pub fn titel(&self, id: &str) -> Option<&Arc<Titel>> {
        self.nach_titel.get(id).map(|&i| &self.titel[i])
    }

    pub fn album(&self, id: &str) -> Option<&Arc<Album>> {
        self.nach_album.get(id).map(|&i| &self.alben[i])
    }

    pub fn album_von(&self, t: &Titel) -> Option<&Arc<Album>> {
        t.album_id.as_deref().and_then(|id| self.album(id))
    }

    pub fn ist_leer(&self) -> bool {
        self.titel.is_empty()
    }

    /// Alle Künstler mit Anzahl ihrer Titel: Gäste zählen beim Hauptkünstler, Groß- und
    /// Kleinschreibung trennt nicht.
    pub fn kuenstler(&self) -> Vec<(String, usize)> {
        let mut zahl: HashMap<String, (&str, usize)> = HashMap::new();
        for t in &self.titel {
            let name = hauptkuenstler(&t.kuenstler);
            zahl.entry(name.to_lowercase()).or_insert((name, 0)).1 += 1;
        }
        let mut liste: Vec<(String, usize)> =
            zahl.into_values().map(|(n, z)| (n.to_owned(), z)).collect();
        liste.sort_by_cached_key(|(n, _)| (n.to_lowercase(), n.clone()));
        liste
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kennungen_lassen_sich_zerlegen() {
        let k = QuellenArt::Navidrome.kennung("a:b");
        assert_eq!(
            QuellenArt::zerlegen(&k),
            Some((QuellenArt::Navidrome, "a:b"))
        );
        assert_eq!(QuellenArt::zerlegen("unbekannt:1"), None);
        assert_eq!(QuellenArt::zerlegen("ordner:"), None);
    }

    #[test]
    fn nachschlagen_und_kuenstler() {
        let t = |id: &str, k: &str| Titel {
            id: id.into(),
            kuenstler: k.into(),
            album_id: Some("ordner:a".into()),
            ..Titel::default()
        };
        let b = Bestand::neu(
            vec![
                t("ordner:1", "beta"),
                t("ordner:2", "Alpha"),
                t("ordner:1", "x"),
            ],
            vec![Album {
                id: "ordner:a".into(),
                ..Album::default()
            }],
            vec![],
        );
        assert_eq!(b.titel.len(), 2);
        assert_eq!(b.titel("ordner:1").unwrap().kuenstler, "beta");
        assert!(b.album_von(&b.titel[0]).is_some());
        assert_eq!(b.kuenstler(), vec![("Alpha".into(), 1), ("beta".into(), 1)]);
    }
}

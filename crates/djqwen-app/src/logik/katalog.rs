//! Der Bestand samt Analysen, für die Oberfläche aufbereitet: Suchschlüssel, Künstler,
//! Alben und Sortierung. Wird als Ganzes gebaut (im Hintergrund) und ausgetauscht.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use djqwen_modell::{Album, Analyse, Bestand, Kennung, Playlist, Titel, Tonart, hauptkuenstler};

pub const OHNE_KUENSTLER: &str = "Unbekannter Künstler";
pub const OHNE_ALBUM: &str = "Unbekanntes Album";

/// Spalten, nach denen sich eine Titelliste ordnen lässt.
pub const SPALTEN: [&str; 13] = [
    "titel",
    "kuenstler",
    "album",
    "nummer",
    "jahr",
    "genre",
    "dauer",
    "bpm",
    "tonart",
    "format",
    "gespielt",
    "favorit",
    "quelle",
];

pub struct Interpret {
    pub name: String,
    /// Titel des Künstlers, nach Album und Nummer.
    pub titel: Vec<u32>,
    pub alben: Vec<u32>,
}

/// Treffer der Suche als Stellen in [`Katalog::interpreten`], `bestand.alben` und
/// `bestand.titel`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Treffer {
    pub interpreten: Vec<u32>,
    pub alben: Vec<u32>,
    pub titel: Vec<u32>,
}

#[derive(Default)]
pub struct Katalog {
    pub bestand: Arc<Bestand>,
    /// Neue Ergebnisse kommen im Betrieb dazu (ohne Wellenform).
    analysen: RwLock<HashMap<Kennung, Arc<Analyse>>>,
    index: HashMap<Kennung, u32>,
    album_index: HashMap<Kennung, u32>,
    /// Je Titel kleingeschrieben: Titel, Interpret, Album.
    schluessel: Vec<[String; 3]>,
    album_schluessel: Vec<[String; 2]>,
    /// Alben in Anzeigereihenfolge: Künstler, Jahr, Titel.
    pub alben_sortiert: Vec<u32>,
    pub interpreten: Vec<Interpret>,
    interpret_index: HashMap<String, u32>,
    /// Entsteht im Hintergrund; bis dahin wird wörtlich gesucht.
    suchindex: OnceLock<djqwen_dj::Index>,
}

/// So viele Treffer je Art holt die tippfehlertolerante Suche.
const BESTE: usize = 501;

fn oder<'a>(text: &'a str, ersatz: &'a str) -> &'a str {
    if text.trim().is_empty() { ersatz } else { text }
}

pub fn titelname(t: &Titel) -> &str {
    oder(&t.titel, "Ohne Titel")
}

pub fn kuenstlername(t: &Titel) -> &str {
    oder(&t.kuenstler, OHNE_KUENSTLER)
}

pub fn albumname(t: &Titel) -> &str {
    oder(&t.album, OHNE_ALBUM)
}

/// Künstler samt dem, was gleichnamige Fassungen unterscheidet.
pub fn album_zeile(a: &Album) -> String {
    let mut zeile = album_kuenstler(a).to_owned();
    if let Some(j) = a.jahr {
        zeile = format!("{zeile} · {j}");
    }
    if !a.zusatz.is_empty() {
        zeile = format!("{zeile} · {}", a.zusatz);
    }
    zeile
}

pub fn album_titel(a: &Album) -> &str {
    oder(&a.titel, OHNE_ALBUM)
}

pub fn album_kuenstler(a: &Album) -> &str {
    oder(&a.kuenstler, OHNE_KUENSTLER)
}

/// Enthält der Schlüssel alle Wörter der Suche?
fn trifft(worte: &[String], teile: &[String]) -> bool {
    worte.iter().all(|w| teile.iter().any(|t| t.contains(w)))
}

impl Katalog {
    pub fn neu(bestand: Arc<Bestand>, analysen: HashMap<Kennung, Arc<Analyse>>) -> Self {
        let mut index = HashMap::with_capacity(bestand.titel.len());
        let mut schluessel = Vec::with_capacity(bestand.titel.len());
        for (i, t) in bestand.titel.iter().enumerate() {
            index.insert(t.id.clone(), i as u32);
            schluessel.push([
                titelname(t).to_lowercase(),
                kuenstlername(t).to_lowercase(),
                albumname(t).to_lowercase(),
            ]);
        }
        let mut album_index = HashMap::with_capacity(bestand.alben.len());
        let mut album_schluessel = Vec::with_capacity(bestand.alben.len());
        for (i, a) in bestand.alben.iter().enumerate() {
            album_index.insert(a.id.clone(), i as u32);
            album_schluessel.push([
                album_titel(a).to_lowercase(),
                album_kuenstler(a).to_lowercase(),
            ]);
        }
        let mut alben_sortiert: Vec<u32> = (0..bestand.alben.len() as u32).collect();
        alben_sortiert.sort_by(|&a, &b| {
            let (x, y) = (&album_schluessel[a as usize], &album_schluessel[b as usize]);
            x[1].cmp(&y[1])
                .then_with(|| {
                    bestand.alben[a as usize]
                        .jahr
                        .cmp(&bestand.alben[b as usize].jahr)
                })
                .then_with(|| x[0].cmp(&y[0]))
        });

        let mut klein_nach: HashMap<String, usize> = HashMap::new();
        let mut interpreten: Vec<Interpret> = Vec::new();
        // Gäste zählen beim Hauptkünstler, Groß- und Kleinschreibung trennt nicht.
        let mut eintrag = |name: &str, liste: &mut Vec<Interpret>| -> usize {
            let name = hauptkuenstler(name);
            *klein_nach.entry(name.to_lowercase()).or_insert_with(|| {
                liste.push(Interpret {
                    name: name.to_owned(),
                    titel: Vec::new(),
                    alben: Vec::new(),
                });
                liste.len() - 1
            })
        };
        // Angezeigt wird die häufigste Schreibweise.
        let mut schreibweisen: HashMap<(usize, &str), usize> = HashMap::new();
        for (i, t) in bestand.titel.iter().enumerate() {
            let k = eintrag(kuenstlername(t), &mut interpreten);
            interpreten[k].titel.push(i as u32);
            *schreibweisen
                .entry((k, hauptkuenstler(kuenstlername(t))))
                .or_default() += 1;
        }
        let mut haeufigste: HashMap<usize, (usize, &str)> = HashMap::new();
        for ((k, name), n) in schreibweisen {
            let beste = haeufigste.entry(k).or_insert((n, name));
            // Bei Gleichstand die Schreibweise mit den großen Buchstaben.
            if n > beste.0 || (n == beste.0 && name < beste.1) {
                *beste = (n, name);
            }
        }
        for (k, (_, name)) in haeufigste {
            interpreten[k].name = name.to_owned();
        }
        for &a in &alben_sortiert {
            let album = &bestand.alben[a as usize];
            let k = eintrag(album_kuenstler(album), &mut interpreten);
            interpreten[k].alben.push(a);
        }
        for k in &mut interpreten {
            // Gastauftritte: auch Alben anderer, auf denen der Künstler zu hören ist.
            for &t in &k.titel {
                if let Some(a) = bestand.titel[t as usize]
                    .album_id
                    .as_ref()
                    .and_then(|id| album_index.get(id))
                    && !k.alben.contains(a)
                {
                    k.alben.push(*a);
                }
            }
            k.titel.sort_by(|&a, &b| {
                let (x, y) = (&bestand.titel[a as usize], &bestand.titel[b as usize]);
                schluessel[a as usize][2]
                    .cmp(&schluessel[b as usize][2])
                    .then_with(|| (x.scheibe, x.nummer).cmp(&(y.scheibe, y.nummer)))
            });
        }
        interpreten.sort_by_cached_key(|k| k.name.to_lowercase());
        let interpret_index = interpreten
            .iter()
            .enumerate()
            .map(|(i, k)| (k.name.to_lowercase(), i as u32))
            .collect();

        Self {
            bestand,
            analysen: RwLock::new(analysen),
            index,
            album_index,
            schluessel,
            album_schluessel,
            alben_sortiert,
            interpreten,
            interpret_index,
            suchindex: OnceLock::new(),
        }
    }

    /// Derselbe Katalog mit geändertem Favoriten (für die Beispiele ohne Datenbank).
    pub fn mit_favorit(&self, id: &str, an: bool) -> Self {
        let titel = self
            .bestand
            .titel
            .iter()
            .map(|t| {
                let mut t = Titel::clone(t);
                if &*t.id == id {
                    t.favorit = an;
                }
                t
            })
            .collect();
        self.neu_aus(titel, self.playlisten())
    }

    /// Derselbe Katalog mit anderen Playlists (für die Beispiele ohne Datenbank).
    pub fn mit_playlists(&self, playlists: Vec<Playlist>) -> Self {
        let titel = self.bestand.titel.iter().map(|t| Titel::clone(t)).collect();
        self.neu_aus(titel, playlists)
    }

    pub fn playlisten(&self) -> Vec<Playlist> {
        self.bestand
            .playlists
            .iter()
            .map(|p| Playlist::clone(p))
            .collect()
    }

    fn neu_aus(&self, titel: Vec<Titel>, playlists: Vec<Playlist>) -> Self {
        let alben = self.bestand.alben.iter().map(|a| Album::clone(a)).collect();
        Self::neu(
            Arc::new(Bestand::neu(titel, alben, playlists)),
            self.analysen
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        )
    }

    pub fn anzahl(&self) -> usize {
        self.bestand.titel.len()
    }

    pub fn ist_leer(&self) -> bool {
        self.bestand.ist_leer()
    }

    pub fn stelle(&self, id: &str) -> Option<u32> {
        self.index.get(id).copied()
    }

    pub fn album_stelle(&self, id: &str) -> Option<u32> {
        self.album_index.get(id).copied()
    }

    pub fn titel(&self, id: &str) -> Option<&Arc<Titel>> {
        self.stelle(id).map(|i| &self.bestand.titel[i as usize])
    }

    pub fn titel_an(&self, stelle: u32) -> &Arc<Titel> {
        &self.bestand.titel[stelle as usize]
    }

    pub fn album(&self, id: &str) -> Option<&Arc<Album>> {
        self.album_stelle(id)
            .map(|i| &self.bestand.alben[i as usize])
    }

    pub fn album_an(&self, stelle: u32) -> &Arc<Album> {
        &self.bestand.alben[stelle as usize]
    }

    pub fn playlist(&self, id: &str) -> Option<&Arc<Playlist>> {
        self.bestand.playlists.iter().find(|p| &*p.id == id)
    }

    pub fn interpret(&self, name: &str) -> Option<&Interpret> {
        self.interpret_index
            .get(&hauptkuenstler(name).to_lowercase())
            .map(|&i| &self.interpreten[i as usize])
    }

    pub fn analyse(&self, id: &str) -> Option<Arc<Analyse>> {
        self.analysen
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
    }

    /// Ein neues Analyseergebnis übernehmen, ohne den Katalog neu zu bauen.
    pub fn analyse_setzen(&self, id: &Kennung, mut analyse: Analyse) {
        analyse.welle = Vec::new();
        self.analysen
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), Arc::new(analyse));
    }

    /// Schläge je Minute, falls bekannt: die eigene Analyse hat Vorrang.
    pub fn bpm(&self, t: &Titel) -> Option<f64> {
        self.analyse(&t.id)
            .map(|a| a.bpm)
            .filter(|b| *b > 0.0)
            .or(t.bpm)
            .filter(|b| b.is_finite() && *b > 0.0)
    }

    pub fn tonart(&self, t: &Titel) -> Option<Tonart> {
        self.analyse(&t.id).and_then(|a| a.tonart)
    }

    /// Titel eines Albums in Albumreihenfolge.
    pub fn titel_von_album(&self, id: &str) -> Vec<u32> {
        let Some(a) = self.album(id) else {
            return Vec::new();
        };
        let mut liste: Vec<u32> = a.titel_ids.iter().filter_map(|t| self.stelle(t)).collect();
        liste.sort_by_key(|&i| {
            let t = self.titel_an(i);
            (t.scheibe.unwrap_or(1), t.nummer.unwrap_or(u32::MAX))
        });
        liste
    }

    pub fn titel_von_playlist(&self, id: &str) -> Vec<u32> {
        self.playlist(id).map_or_else(Vec::new, |p| {
            p.titel_ids.iter().filter_map(|t| self.stelle(t)).collect()
        })
    }

    pub fn gesamtdauer(&self, titel: &[u32]) -> f64 {
        titel.iter().map(|&i| self.titel_an(i).dauer.max(0.0)).sum()
    }

    pub fn kennungen(&self, titel: &[u32]) -> Vec<Kennung> {
        titel.iter().map(|&i| self.titel_an(i).id.clone()).collect()
    }

    fn worte(text: &str) -> Vec<String> {
        text.to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    }

    /// Die Titel aus `zeilen`, in denen alle Suchwörter vorkommen.
    pub fn filtern(&self, zeilen: &mut Vec<u32>, text: &str) {
        let worte = Self::worte(text);
        if !worte.is_empty() {
            zeilen.retain(|&i| trifft(&worte, &self.schluessel[i as usize]));
        }
    }

    /// Titel, Alben und Künstler zur Eingabe; Namenstreffer stehen vorn.
    /// Das Suchverzeichnis anlegen (im Hintergrund; bei 50 000 Titeln spürbar).
    pub fn index_bauen(&self) {
        self.suchindex
            .get_or_init(|| djqwen_dj::Index::neu(self.bestand.clone()));
    }

    pub fn index(&self) -> Option<&djqwen_dj::Index> {
        self.suchindex.get()
    }

    /// Titel, Alben und Künstler zur Eingabe: zuerst die besten Treffer trotz
    /// Tippfehlern, danach alles, was die Wörter wörtlich enthält.
    pub fn suchen(&self, text: &str) -> Treffer {
        let woertlich = self.woertlich(text);
        let Some(index) = self.suchindex.get() else {
            return woertlich;
        };
        let nah = djqwen_dj::suchen(index, text, BESTE);
        let zusammen = |vorn: Vec<u32>, rest: Vec<u32>| {
            let da: HashSet<u32> = vorn.iter().copied().collect();
            let mut alle = vorn;
            alle.extend(rest.into_iter().filter(|i| !da.contains(i)));
            alle
        };
        let interpreten = if woertlich.interpreten.is_empty() {
            nah.kuenstler
                .iter()
                .filter_map(|(n, _)| self.interpret_index.get(&n.to_lowercase()).copied())
                .collect()
        } else {
            woertlich.interpreten
        };
        Treffer {
            interpreten,
            alben: zusammen(
                nah.alben
                    .iter()
                    .filter_map(|a| self.album_stelle(&a.id))
                    .collect(),
                woertlich.alben,
            ),
            titel: zusammen(
                nah.titel
                    .iter()
                    .filter_map(|t| self.stelle(&t.id))
                    .collect(),
                woertlich.titel,
            ),
        }
    }

    fn woertlich(&self, text: &str) -> Treffer {
        let worte = Self::worte(text);
        if worte.is_empty() {
            return Treffer::default();
        }
        let klein = text.trim().to_lowercase();
        let mut interpreten: Vec<u32> = (0..self.interpreten.len() as u32)
            .filter(|&i| {
                let n = self.interpreten[i as usize].name.to_lowercase();
                worte.iter().all(|w| n.contains(w))
            })
            .collect();
        interpreten.sort_by_key(|&i| {
            !self.interpreten[i as usize]
                .name
                .to_lowercase()
                .starts_with(&klein)
        });
        let mut alben: Vec<u32> = self
            .alben_sortiert
            .iter()
            .copied()
            .filter(|&i| trifft(&worte, &self.album_schluessel[i as usize]))
            .collect();
        alben.sort_by_key(|&i| !self.album_schluessel[i as usize][0].starts_with(&klein));
        let mut vorn = Vec::new();
        let mut hinten = Vec::new();
        for (i, s) in self.schluessel.iter().enumerate() {
            if !trifft(&worte, s) {
                continue;
            }
            if worte.iter().all(|w| s[0].contains(w)) {
                vorn.push(i as u32);
            } else {
                hinten.push(i as u32);
            }
        }
        vorn.append(&mut hinten);
        Treffer {
            interpreten,
            alben,
            titel: vorn,
        }
    }

    fn vergleich(&self, spalte: &str, a: u32, b: u32) -> Ordering {
        let (x, y) = (self.titel_an(a), self.titel_an(b));
        let (s, t) = (&self.schluessel[a as usize], &self.schluessel[b as usize]);
        match spalte {
            "titel" => s[0].cmp(&t[0]),
            "kuenstler" => s[1].cmp(&t[1]),
            "album" => s[2].cmp(&t[2]),
            "nummer" => (x.scheibe, x.nummer).cmp(&(y.scheibe, y.nummer)),
            "jahr" => x.jahr.cmp(&y.jahr),
            "genre" => x.genres.first().cmp(&y.genres.first()),
            "dauer" => x.dauer.total_cmp(&y.dauer),
            "bpm" => self
                .bpm(x)
                .unwrap_or(0.0)
                .total_cmp(&self.bpm(y).unwrap_or(0.0)),
            "tonart" => {
                let k = |t: &Titel| self.tonart(t).map(|t| (t.rad, !t.moll));
                k(x).cmp(&k(y))
            }
            "format" => x.format.cmp(&y.format),
            "gespielt" => x.gespielt.cmp(&y.gespielt),
            "favorit" => x.favorit.cmp(&y.favorit),
            "quelle" => x
                .quelle()
                .map(|q| q.name())
                .cmp(&y.quelle().map(|q| q.name())),
            _ => Ordering::Equal,
        }
    }

    /// Nach einer Spalte ordnen; bei Gleichstand bleibt die bisherige Reihenfolge.
    pub fn sortieren(&self, zeilen: &mut [u32], spalte: &str, aufwaerts: bool) {
        zeilen.sort_by(|&a, &b| {
            let o = self.vergleich(spalte, a, b);
            if aufwaerts { o } else { o.reverse() }
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::logik::beispiel;

    pub(crate) fn gross(n: usize) -> Katalog {
        let (b, a) = beispiel::grosser_bestand(n);
        Katalog::neu(Arc::new(b), a)
    }

    #[test]
    fn suche_verzeiht_tippfehler_sobald_das_verzeichnis_steht() {
        let k = super::super::beispiel::katalog();
        assert!(k.suchen("Zitronenlimu").titel.is_empty());
        k.index_bauen();
        let t = k.suchen("Zitronenlimu");
        assert!(!t.titel.is_empty());
        // Wortteile findet weiterhin die wörtliche Suche.
        assert!(!k.suchen("itronen").titel.is_empty());
    }

    #[test]
    fn suche_findet_titel_alben_und_kuenstler() {
        let k = beispiel::katalog();
        let t = k.suchen("Zitrone");
        assert_eq!(t.titel.len(), 1);
        assert_eq!(&*k.titel_an(t.titel[0]).titel, "Zitronenlimo");
        let t = k.suchen("lindqvist");
        assert_eq!(t.interpreten.len(), 1);
        assert_eq!(t.alben.len(), 1);
        assert_eq!(t.titel.len(), 5);
        assert_eq!(k.suchen("   "), Treffer::default());
        // Wörter dürfen über Titel und Künstler verteilt sein.
        assert_eq!(k.suchen("limo mara").titel.len(), 1);
    }

    #[test]
    fn kuenstler_und_alben() {
        let k = beispiel::katalog();
        assert_eq!(k.interpreten.len(), 12);
        let i = k.interpret("MARA LINDQVIST").unwrap();
        assert_eq!(i.titel.len(), 5);
        assert_eq!(i.alben.len(), 1);
        let album = k.album_an(i.alben[0]).id.clone();
        assert_eq!(k.titel_von_album(&album), i.titel);
    }

    #[test]
    fn gaeste_stehen_beim_hauptkuenstler() {
        let t = |n: u32, k: &str| Titel {
            id: format!("ordner:{n}").into(),
            kuenstler: k.into(),
            ..Titel::default()
        };
        let b = Bestand::neu(
            vec![
                t(1, "Alice In Chains"),
                t(2, "Alice in Chains"),
                t(3, "Alice In Chains feat. Jemand"),
                t(4, "Earth, Wind & Fire"),
            ],
            vec![],
            vec![],
        );
        assert_eq!(b.kuenstler().len(), 2);
        let k = Katalog::neu(Arc::new(b), HashMap::new());
        assert_eq!(k.interpreten.len(), 2);
        let i = k.interpret("alice in chains ft. X").unwrap();
        assert_eq!((i.name.as_str(), i.titel.len()), ("Alice In Chains", 3));
        // Am Titel bleibt der volle Name.
        assert_eq!(k.titel_an(2).kuenstler, "Alice In Chains feat. Jemand");
    }

    #[test]
    fn fehlende_angaben_brechen_nichts() {
        let b = Bestand::neu(
            vec![Titel {
                id: "ordner:1".into(),
                ..Titel::default()
            }],
            vec![],
            vec![],
        );
        let k = Katalog::neu(Arc::new(b), HashMap::new());
        assert_eq!(k.interpreten[0].name, OHNE_KUENSTLER);
        let t = k.titel("ordner:1").unwrap();
        assert_eq!(k.bpm(t), None);
        assert_eq!(k.tonart(t), None);
        assert_eq!(k.suchen("unbekannt").titel, vec![0]);
    }

    #[test]
    fn fuenfzigtausend_titel_bleiben_fluessig() {
        let k = gross(50_000);
        let beginn = std::time::Instant::now();
        let t = k.suchen("a");
        assert!(t.titel.len() > 10_000);
        let suche = beginn.elapsed();
        let mut zeilen: Vec<u32> = (0..k.anzahl() as u32).collect();
        let beginn = std::time::Instant::now();
        for spalte in SPALTEN {
            k.sortieren(&mut zeilen, spalte, true);
        }
        let je = beginn.elapsed() / SPALTEN.len() as u32;
        // Großzügig: Debug-Bau und ein ausgelasteter Rechner.
        assert!(suche.as_millis() < 600, "Suche {suche:?}");
        assert!(je.as_millis() < 900, "Sortieren {je:?}");
    }
}

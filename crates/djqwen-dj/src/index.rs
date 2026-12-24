//! Einmal je Bestand vorbereitete Tabellen, damit Auswahl und Suche schnell bleiben.

use std::collections::HashMap;
use std::sync::Arc;

use djqwen_modell::{Bestand, Titel};

use crate::text::{falten, hauptkuenstler, kennzahl, songname};

pub(crate) struct Name {
    pub roh: String,
    pub gefaltet: String,
    pub woerter: Vec<u32>,
}

pub(crate) struct Merkmal {
    /// Gleicher Song in anderer Fassung hat dieselbe Zahl.
    pub song: u64,
    pub titel: Name,
    pub kuenstler: u32,
    pub album: u32,
    pub genres: Vec<u32>,
    /// Grob aus den Genres geschätzt, falls die Analyse fehlt.
    pub energie: f32,
}

/// Suchindex über einen [`Bestand`]; nach jedem Neuladen neu bauen.
pub struct Index {
    pub(crate) bestand: Arc<Bestand>,
    pub(crate) merkmale: Vec<Merkmal>,
    pub(crate) woerter: Vec<String>,
    pub(crate) kuenstler: Vec<Name>,
    pub(crate) kuenstler_zahl: Vec<usize>,
    pub(crate) genres: Vec<Name>,
    /// Gleiche Reihenfolge wie `bestand.alben`: Titel und Künstler.
    pub(crate) alben: Vec<(Name, Name)>,
    /// Albumnamen der Titel (auch ohne Albumeintrag).
    pub(crate) albumnamen: Vec<Name>,
    pub(crate) stellen: HashMap<Arc<str>, usize>,
}

#[derive(Default)]
struct Sammler {
    woerter: Vec<String>,
    nummern: HashMap<String, u32>,
}

impl Sammler {
    fn wort(&mut self, w: &str) -> u32 {
        if let Some(&n) = self.nummern.get(w) {
            return n;
        }
        let n = self.woerter.len() as u32;
        self.woerter.push(w.to_owned());
        self.nummern.insert(w.to_owned(), n);
        n
    }

    fn name(&mut self, roh: &str) -> Name {
        let gefaltet = falten(roh);
        let mut woerter: Vec<u32> = gefaltet
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(|w| self.wort(w))
            .collect();
        // „AC/DC“ soll auch als „acdc“ gefunden werden.
        if (2..=3).contains(&woerter.len()) && gefaltet.len() <= 12 {
            woerter.push(self.wort(&gefaltet.replace(' ', "")));
        }
        Name {
            roh: roh.to_owned(),
            gefaltet,
            woerter,
        }
    }

    /// Nummer eines Eintrags in einer Namenstabelle, die nach `schluessel` eindeutig ist.
    fn eintrag(
        &mut self,
        tabelle: &mut Vec<Name>,
        nummern: &mut HashMap<String, u32>,
        schluessel: String,
        roh: &str,
    ) -> u32 {
        if let Some(&n) = nummern.get(&schluessel) {
            return n;
        }
        let n = tabelle.len() as u32;
        tabelle.push(self.name(roh));
        nummern.insert(schluessel, n);
        n
    }
}

pub(crate) fn genre_energie(genre: &str) -> Option<f32> {
    const TABELLE: [(&str, f32); 22] = [
        ("thrash", 0.95),
        ("death", 0.95),
        ("punk", 0.85),
        ("hardcore", 0.9),
        ("metal", 0.85),
        ("drum", 0.85),
        ("techno", 0.8),
        ("dance", 0.75),
        ("hard", 0.75),
        ("electro", 0.7),
        ("rock", 0.65),
        ("hip", 0.6),
        ("rap", 0.6),
        ("pop", 0.55),
        ("reggae", 0.45),
        ("country", 0.45),
        ("soul", 0.45),
        ("folk", 0.3),
        ("jazz", 0.3),
        ("klassik", 0.25),
        ("classical", 0.25),
        ("ambient", 0.1),
    ];
    TABELLE
        .iter()
        .find(|(n, _)| genre.contains(n))
        .map(|&(_, e)| e)
}

impl Index {
    pub fn neu(bestand: Arc<Bestand>) -> Self {
        let mut s = Sammler::default();
        let (mut kuenstler, mut genres, mut albumnamen) = (Vec::new(), Vec::new(), Vec::new());
        let (mut kn, mut gn, mut an) = (HashMap::new(), HashMap::new(), HashMap::new());
        let mut kuenstler_zahl: Vec<usize> = Vec::new();
        let mut merkmale = Vec::with_capacity(bestand.titel.len());
        let mut stellen = HashMap::with_capacity(bestand.titel.len());
        for (i, t) in bestand.titel.iter().enumerate() {
            let haupt = hauptkuenstler(&t.kuenstler);
            let song = kennzahl(&format!("{haupt}\u{1}{}", songname(&t.titel)));
            let name = djqwen_modell::hauptkuenstler(&t.kuenstler);
            let k = s.eintrag(&mut kuenstler, &mut kn, haupt, name);
            kuenstler_zahl.resize(kuenstler.len(), 0);
            kuenstler_zahl[k as usize] += 1;
            let album = s.eintrag(&mut albumnamen, &mut an, falten(&t.album), &t.album);
            let ids: Vec<u32> = t
                .genres
                .iter()
                .map(|g| s.eintrag(&mut genres, &mut gn, falten(g), g))
                .collect();
            let geschaetzt: Vec<f32> = ids
                .iter()
                .filter_map(|&g| genre_energie(&genres[g as usize].gefaltet))
                .collect();
            let energie = if geschaetzt.is_empty() {
                0.5
            } else {
                geschaetzt.iter().sum::<f32>() / geschaetzt.len() as f32
            };
            merkmale.push(Merkmal {
                song,
                titel: s.name(&t.titel),
                kuenstler: k,
                album,
                genres: ids,
                energie,
            });
            stellen.insert(t.id.clone(), i);
        }
        let alben = bestand
            .alben
            .iter()
            .map(|a| (s.name(&a.titel), s.name(&a.kuenstler)))
            .collect();
        Self {
            merkmale,
            woerter: s.woerter,
            kuenstler,
            kuenstler_zahl,
            genres,
            alben,
            albumnamen,
            stellen,
            bestand,
        }
    }

    pub fn bestand(&self) -> &Arc<Bestand> {
        &self.bestand
    }

    pub(crate) fn merkmal(&self, t: &Titel) -> Option<&Merkmal> {
        self.stellen.get(&t.id).map(|&i| &self.merkmale[i])
    }
}

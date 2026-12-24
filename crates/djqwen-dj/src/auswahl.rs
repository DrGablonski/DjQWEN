//! Wahl des nächsten Titels nach Tempo, Tonart, Energie und Vertrautheit.

use std::collections::HashSet;
use std::sync::Arc;

use djqwen_modell::{Analyse, Titel};
use serde::{Deserialize, Serialize};

use crate::Analysen;
use crate::index::{Index, Merkmal};
use crate::text::{falten, hauptkuenstler, streuen};
use crate::wunsch::gross;

/// So viele zuletzt gespielte Titel werden höchstens gesperrt.
const SPERRE: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Regler {
    /// 0 = ruhig, 1 = wild.
    pub energie: f64,
    /// 0 = vertraut, 1 = neu.
    pub neugier: f64,
}

impl Default for Regler {
    fn default() -> Self {
        Self {
            energie: 0.5,
            neugier: 0.35,
        }
    }
}

/// Harte Einschränkungen aus Wünschen („nur noch …“, „nicht so viel …“).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub nur_genres: Vec<String>,
    pub nur_kuenstler: Vec<String>,
    pub ohne_genres: Vec<String>,
    pub ohne_kuenstler: Vec<String>,
    /// Von–bis, jeweils einschließlich.
    pub jahre: Option<(u16, u16)>,
}

/// Woran die Wahl anknüpft.
#[derive(Clone, Copy)]
pub struct Lage<'a> {
    pub vorher: Option<&'a Arc<Titel>>,
    /// Gespielt, neuester Titel zuletzt.
    pub verlauf: &'a [Arc<Titel>],
    /// Schon eingereiht; kommt nicht noch einmal.
    pub geplant: &'a [Arc<Titel>],
    pub regler: Regler,
    pub filter: &'a Filter,
    pub startwert: u64,
}

/// Namen, deren Wörter alle im Suchbegriff-Ziel vorkommen („Metal“ trifft „Thrash Metal“).
fn treffende(tabelle: &[crate::index::Name], begriffe: &[String]) -> Vec<bool> {
    let begriffe: Vec<String> = begriffe.iter().map(|b| falten(b)).collect();
    tabelle
        .iter()
        .map(|n| {
            begriffe.iter().any(|b| {
                !b.is_empty()
                    && (n.gefaltet == *b
                        || b.split(' ').all(|w| n.gefaltet.split(' ').any(|x| x == w)))
            })
        })
        .collect()
}

pub(crate) struct Sieb {
    nur_genres: Option<Vec<bool>>,
    nur_kuenstler: Option<Vec<bool>>,
    ohne_genres: Vec<bool>,
    ohne_kuenstler: Vec<bool>,
    jahre: Option<(u16, u16)>,
}

impl Sieb {
    pub fn neu(index: &Index, f: &Filter) -> Self {
        let nur = |t: &[crate::index::Name], b: &[String]| (!b.is_empty()).then(|| treffende(t, b));
        Self {
            nur_genres: nur(&index.genres, &f.nur_genres),
            nur_kuenstler: nur(&index.kuenstler, &f.nur_kuenstler),
            ohne_genres: treffende(&index.genres, &f.ohne_genres),
            ohne_kuenstler: treffende(&index.kuenstler, &f.ohne_kuenstler),
            jahre: f.jahre,
        }
    }

    pub fn passt(&self, m: &Merkmal, t: &Titel) -> bool {
        let k = m.kuenstler as usize;
        if self.ohne_kuenstler[k] || self.nur_kuenstler.as_ref().is_some_and(|n| !n[k]) {
            return false;
        }
        if m.genres.iter().any(|&g| self.ohne_genres[g as usize]) {
            return false;
        }
        if let Some(n) = &self.nur_genres
            && !m.genres.iter().any(|&g| n[g as usize])
        {
            return false;
        }
        match self.jahre {
            Some((von, bis)) => t.jahr.is_some_and(|j| (von..=bis).contains(&j)),
            None => true,
        }
    }
}

fn tempo(t: &Titel, a: Option<&Analyse>) -> Option<f64> {
    a.map(|a| a.bpm)
        .filter(|&b| b > 0.0)
        .or(t.bpm)
        .filter(|&b| b.is_finite() && b > 0.0)
}

/// `neu` auf die Oktave von `alt` falten: halbes und doppeltes Tempo passen.
pub(crate) fn gefaltet(alt: f64, neu: f64) -> f64 {
    [neu * 0.5, neu, neu * 2.0]
        .into_iter()
        .min_by(|a, b| (a - alt).abs().total_cmp(&(b - alt).abs()))
        .unwrap_or(neu)
}

struct Basis<'a> {
    titel: &'a Titel,
    merkmal: Option<&'a Merkmal>,
    analyse: Option<Arc<Analyse>>,
}

fn werten(
    basis: Option<&Basis>,
    m: &Merkmal,
    t: &Titel,
    analyse: Option<&Analyse>,
    regler: Regler,
    juengste: &[u32],
) -> f64 {
    let mut wert = 0.0;
    let regel = regler.energie.clamp(0.0, 1.0);
    let energie = analyse.map_or(f64::from(m.energie), |a| a.energie);
    let mut ziel = regel;
    if let Some(b) = basis {
        let vorher = b
            .analyse
            .as_ref()
            .map(|a| a.energie)
            .or(b.merkmal.map(|m| f64::from(m.energie)))
            .unwrap_or(0.5);
        ziel = 0.7 * regel + 0.3 * vorher;
        if let (Some(alt), Some(neu)) = (tempo(b.titel, b.analyse.as_deref()), tempo(t, analyse)) {
            let wunsch = alt * (1.0 + (regel - 0.5) * 0.16);
            let weit = (gefaltet(wunsch, neu) - wunsch).abs() / wunsch;
            wert += 1.2 - (weit * 9.0).min(2.4);
        }
        if let (Some(a), Some(x)) = (
            b.analyse.as_ref().and_then(|a| a.tonart),
            analyse.and_then(|a| a.tonart),
        ) {
            wert += if a == x {
                0.6
            } else if a.passt_zu(x) {
                0.45
            } else {
                -0.2
            };
        }
        if let Some(bm) = b.merkmal
            && m.genres.iter().any(|g| bm.genres.contains(g))
        {
            wert += 0.9;
        }
        if let (Some(a), Some(x)) = (b.titel.jahr, t.jahr) {
            wert += 0.3 - f64::from(a.abs_diff(x).min(30)) / 50.0;
        }
    }
    wert -= (energie - ziel).abs() * 2.5;
    let vertraut = if t.favorit { 0.6 } else { 0.0 }
        + 0.4 * (f64::from(t.gespielt.min(20)) + 1.0).ln() / 21f64.ln();
    let neugier = regler.neugier.clamp(0.0, 1.0);
    wert += (0.5 - neugier) * 2.4 * vertraut;
    if t.gespielt == 0 {
        wert += neugier * 0.4;
    }
    wert -= 0.5 * juengste.iter().filter(|&&k| k == m.kuenstler).count() as f64;
    wert
}

impl Index {
    /// Die besten `anzahl` Titel, bester zuerst.
    ///
    /// Sperren (gleicher Künstler direkt hintereinander, kürzlich gespielt) werden nur
    /// gelockert, wenn sonst nichts übrig bliebe; der Filter bleibt hart.
    pub fn besten(&self, lage: &Lage, analysen: Analysen, anzahl: usize) -> Vec<Arc<Titel>> {
        let basis = lage.vorher.map(|t| Basis {
            titel: t,
            merkmal: self.merkmal(t),
            analyse: analysen(&t.id),
        });
        let sperre = SPERRE.min(self.merkmale.len() / 2);
        let kuerzlich = &lage.verlauf[lage.verlauf.len().saturating_sub(sperre)..];
        let songs = |liste: &[Arc<Titel>]| -> HashSet<u64> {
            liste
                .iter()
                .filter_map(|t| self.merkmal(t))
                .map(|m| m.song)
                .collect()
        };
        let gespielt = songs(kuerzlich);
        let mut belegt = songs(lage.geplant);
        belegt.extend(basis.as_ref().and_then(|b| b.merkmal).map(|m| m.song));
        let juengste: Vec<u32> = lage
            .verlauf
            .iter()
            .rev()
            .take(4)
            .chain(lage.geplant.iter().rev().take(4))
            .filter_map(|t| self.merkmal(t))
            .map(|m| m.kuenstler)
            .collect();
        let nachbar = basis.as_ref().and_then(|b| b.merkmal).map(|m| m.kuenstler);
        let sieb = Sieb::neu(self, lage.filter);

        // (Stufe der Sperre, Wert, Stelle); kleinere Stufe gewinnt immer.
        let mut liste: Vec<(u8, f64, usize)> = Vec::with_capacity(self.merkmale.len());
        for (i, (m, t)) in self.merkmale.iter().zip(&self.bestand.titel).enumerate() {
            if belegt.contains(&m.song) || !sieb.passt(m, t) {
                continue;
            }
            let stufe = if gespielt.contains(&m.song) {
                2
            } else {
                u8::from(nachbar == Some(m.kuenstler))
            };
            let analyse = analysen(&t.id);
            let zufall = (streuen(lage.startwert ^ (i as u64).wrapping_mul(0x2545_F491_4F6C_DD1D))
                >> 11) as f64
                / (1u64 << 53) as f64;
            let wert = werten(
                basis.as_ref(),
                m,
                t,
                analyse.as_deref(),
                lage.regler,
                &juengste,
            ) + zufall * 0.9;
            liste.push((stufe, wert, i));
        }
        let ordnung = |a: &(u8, f64, usize), b: &(u8, f64, usize)| {
            a.0.cmp(&b.0).then(b.1.total_cmp(&a.1)).then(a.2.cmp(&b.2))
        };
        // Verschiedene Fassungen desselben Songs zählen nur einmal.
        let vorrat = anzahl.saturating_mul(4);
        if liste.len() > vorrat && vorrat > 0 {
            liste.select_nth_unstable_by(vorrat - 1, ordnung);
            liste.truncate(vorrat);
        }
        liste.sort_by(ordnung);
        let mut schon = HashSet::new();
        liste
            .into_iter()
            .filter(|e| schon.insert(self.merkmale[e.2].song))
            .take(anzahl)
            .map(|e| self.bestand.titel[e.2].clone())
            .collect()
    }

    /// Der nächste Titel; `None` nur bei leerem Bestand oder zu engem Filter.
    pub fn naechster(&self, lage: &Lage, analysen: Analysen) -> Option<Arc<Titel>> {
        self.besten(lage, analysen, 1).into_iter().next()
    }
}

/// Warum `titel` nach `vorher` kommt, in wenigen Worten.
pub fn begruendung(vorher: &Titel, titel: &Titel, analysen: Analysen) -> String {
    let (a, b) = (analysen(&vorher.id), analysen(&titel.id));
    let tempowort = match (tempo(vorher, a.as_deref()), tempo(titel, b.as_deref())) {
        (Some(x), Some(y)) => Some(match (gefaltet(x, y) - x).round() as i64 {
            12.. => "viel schneller",
            3..=11 => "etwas schneller",
            -2..=2 => "gleiches Tempo",
            -11..=-3 => "etwas ruhiger",
            _ => "viel ruhiger",
        }),
        _ => None,
    };
    let tonarten = a
        .as_ref()
        .and_then(|a| a.tonart)
        .zip(b.as_ref().and_then(|b| b.tonart));
    let selbe_band = !vorher.kuenstler.is_empty()
        && hauptkuenstler(&vorher.kuenstler) == hauptkuenstler(&titel.kuenstler);
    let vorn = match tonarten {
        Some((x, y)) if x == y => Some("Gleiche Tonart"),
        Some((x, y)) if x.passt_zu(y) => Some("Harmonisch"),
        _ if selbe_band => Some("Selbe Band"),
        _ => None,
    };
    match (vorn, tempowort) {
        (Some(v), Some(t)) => format!("{v}, {t}"),
        (Some(v), None) => v.to_owned(),
        (None, Some(t)) => format!("{}, neuer Klang", gross(t)),
        (None, None) => {
            let genre = |g: &str| vorher.genres.iter().any(|h| falten(h) == falten(g));
            if titel.genres.iter().any(|g| genre(g)) {
                "Gleiches Genre".to_owned()
            } else if vorher
                .jahr
                .zip(titel.jahr)
                .is_some_and(|(x, y)| x.abs_diff(y) <= 3)
            {
                "Aus derselben Zeit".to_owned()
            } else {
                "Neuer Klang".to_owned()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbestand::{analyse, grosser_bestand, index, keine};

    fn lage<'a>(vorher: Option<&'a Arc<Titel>>, filter: &'a Filter, startwert: u64) -> Lage<'a> {
        Lage {
            vorher,
            verlauf: &[],
            geplant: &[],
            regler: Regler::default(),
            filter,
            startwert,
        }
    }

    #[test]
    fn nie_derselbe_kuenstler_direkt_und_keine_andere_fassung() {
        let i = index();
        let filter = Filter::default();
        for t in &i.bestand().titel {
            for seed in 0..10 {
                let n = i.naechster(&lage(Some(t), &filter, seed), &keine).unwrap();
                assert_ne!(n.kuenstler, t.kuenstler);
                assert_ne!(i.merkmal(&n).unwrap().song, i.merkmal(t).unwrap().song);
            }
        }
    }

    #[test]
    fn verlauf_und_geplantes_sind_gesperrt() {
        let i = index();
        let filter = Filter::default();
        let alle = &i.bestand().titel;
        let l = Lage {
            verlauf: &alle[..10],
            geplant: &alle[10..20],
            ..lage(None, &filter, 3)
        };
        for n in i.besten(&l, &keine, 8) {
            assert!(!alle[..20].iter().any(|t| t.id == n.id), "{}", n.titel);
        }
    }

    #[test]
    fn startwert_wiederholbar_und_abwechslungsreich() {
        let i = index();
        let filter = Filter::default();
        let wahl = |s| {
            i.naechster(&lage(None, &filter, s), &keine)
                .unwrap()
                .id
                .clone()
        };
        assert_eq!(wahl(7), wahl(7));
        let verschiedene: HashSet<_> = (0..40).map(wahl).collect();
        assert!(verschiedene.len() > 4);
    }

    #[test]
    fn energie_regler_wirkt_ohne_analysen() {
        let i = index();
        let filter = Filter::default();
        let mittel = |energie| {
            let l = Lage {
                regler: Regler {
                    energie,
                    neugier: 0.5,
                },
                ..lage(None, &filter, 1)
            };
            let liste = i.besten(&l, &keine, 8);
            liste
                .iter()
                .map(|t| f64::from(i.merkmal(t).unwrap().energie))
                .sum::<f64>()
                / liste.len() as f64
        };
        assert!(mittel(1.0) > mittel(0.0) + 0.2);
    }

    #[test]
    fn filter_ist_hart() {
        let i = index();
        let filter = Filter {
            nur_genres: vec!["Metal".into()],
            ohne_kuenstler: vec!["Metallica".into()],
            ..Filter::default()
        };
        let liste = i.besten(&lage(None, &filter, 1), &keine, 30);
        assert!(!liste.is_empty());
        for t in &liste {
            assert!(t.genres.iter().any(|g| g.contains("Metal")));
            assert_ne!(t.kuenstler, "Metallica");
        }
        let eng = Filter {
            nur_genres: vec!["Polka".into()],
            ..Filter::default()
        };
        assert!(i.naechster(&lage(None, &eng, 1), &keine).is_none());
    }

    #[test]
    fn halbes_tempo_zaehlt_als_passend() {
        assert_eq!(gefaltet(174.0, 87.0), 174.0);
        assert_eq!(gefaltet(80.0, 162.0), 81.0);
    }

    #[test]
    fn begruendungen() {
        let i = index();
        let t = &i.bestand().titel;
        let a = |id: &str| analyse(id);
        for x in t.iter().take(20) {
            for y in t.iter().take(20) {
                for text in [begruendung(x, y, &a), begruendung(x, y, &keine)] {
                    assert!(!text.is_empty() && text.chars().count() <= 31, "{text}");
                }
            }
        }
        assert_eq!(begruendung(&t[0], &t[1], &keine), "Selbe Band");
    }

    /// Messung: `cargo test --release -p djqwen-dj -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn messung_50000() {
        use std::time::Instant;
        let bestand = grosser_bestand(50_000);
        let start = Instant::now();
        let i = Index::neu(bestand);
        println!("Index: {:?}", start.elapsed());
        let karte: std::collections::HashMap<_, _> = i
            .bestand()
            .titel
            .iter()
            .filter_map(|t| Some((t.id.clone(), analyse(&t.id)?)))
            .collect();
        let a = |id: &str| karte.get(id).cloned();
        let filter = Filter::default();
        let alle = &i.bestand().titel;
        let l = Lage {
            verlauf: &alle[..300],
            geplant: &alle[300..308],
            ..lage(Some(&alle[400]), &filter, 1)
        };
        let start = Instant::now();
        for _ in 0..20 {
            std::hint::black_box(i.naechster(&l, &a));
        }
        println!("nächster: {:?}", start.elapsed() / 20);
        for text in ["m", "met", "metalica", "enter sandman", "die toten ho"] {
            let start = Instant::now();
            std::hint::black_box(crate::suchen(&i, text, 20));
            println!("suchen {text:?}: {:?}", start.elapsed());
        }
        let start = Instant::now();
        std::hint::black_box(crate::deuten(&i, "spiel mal was von metalica", None));
        println!("deuten: {:?}", start.elapsed());
    }
}

//! Suche für das Suchfeld: tippfehlertolerant und schnell genug für jeden Tastendruck.

use std::sync::Arc;

use djqwen_modell::{Album, Titel};

use crate::index::{Index, Name};
use crate::text::{falten, wortguete};

/// Treffer, jeweils die besten zuerst.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Treffer {
    pub titel: Vec<Arc<Titel>>,
    pub alben: Vec<Arc<Album>>,
    /// Name und Anzahl der Titel.
    pub kuenstler: Vec<(String, usize)>,
}

/// Für jedes Eingabewort die Güte jedes bekannten Worts.
struct Frage {
    ganz: String,
    tafeln: Vec<Vec<u8>>,
}

impl Frage {
    fn neu(index: &Index, text: &str) -> Option<Self> {
        let ganz = falten(text);
        let tafeln: Vec<Vec<u8>> = ganz
            .split(' ')
            .filter(|w| !w.is_empty())
            .take(8)
            .map(|f| index.woerter.iter().map(|w| wortguete(f, w)).collect())
            .collect();
        (!tafeln.is_empty()).then_some(Self { ganz, tafeln })
    }

    /// Jedes Eingabewort muss in `haupt` oder `neben` vorkommen, mindestens eines in `haupt`.
    fn werten(&self, haupt: &Name, neben: &[&Name]) -> u32 {
        let mut summe = 0;
        let mut in_haupt = false;
        for tafel in &self.tafeln {
            let beste = |n: &Name| {
                n.woerter
                    .iter()
                    .map(|&w| u32::from(tafel[w as usize]))
                    .max()
                    .unwrap_or(0)
            };
            let h = beste(haupt);
            let n = neben.iter().map(|n| beste(n)).max().unwrap_or(0) * 6 / 10;
            if h.max(n) == 0 {
                return 0;
            }
            in_haupt |= h > 0;
            summe += h.max(n);
        }
        if !in_haupt {
            return 0;
        }
        let mut wert = summe * 10 / self.tafeln.len() as u32;
        if haupt.gefaltet == self.ganz {
            wert += 500;
        } else if haupt.gefaltet.starts_with(&self.ganz) {
            wert += 200;
        }
        // Kurze Namen sind bei gleicher Trefferlage die bessere Antwort.
        wert * 100 + 99 - (haupt.gefaltet.len() as u32).min(99)
    }
}

fn beste(mut treffer: Vec<(u32, usize)>, grenze: usize) -> Vec<usize> {
    let ordnung = |a: &(u32, usize), b: &(u32, usize)| b.0.cmp(&a.0).then(a.1.cmp(&b.1));
    if treffer.len() > grenze && grenze > 0 {
        treffer.select_nth_unstable_by(grenze - 1, ordnung);
    }
    treffer.truncate(grenze);
    treffer.sort_by(ordnung);
    treffer.into_iter().map(|t| t.1).collect()
}

/// Titel, Alben und Künstler zu einer Eingabe, je höchstens `grenze`.
pub fn suchen(index: &Index, text: &str, grenze: usize) -> Treffer {
    let Some(frage) = Frage::neu(index, text) else {
        return Treffer::default();
    };
    let werten = |n: usize, f: &dyn Fn(usize) -> u32| {
        let liste = (0..n)
            .filter_map(|i| {
                let w = f(i);
                (w > 0).then_some((w, i))
            })
            .collect();
        beste(liste, grenze)
    };
    let titel = werten(index.merkmale.len(), &|i| {
        let m = &index.merkmale[i];
        frage.werten(
            &m.titel,
            &[
                &index.kuenstler[m.kuenstler as usize],
                &index.albumnamen[m.album as usize],
            ],
        )
    });
    let alben = werten(index.alben.len(), &|i| {
        frage.werten(&index.alben[i].0, &[&index.alben[i].1])
    });
    let kuenstler = werten(index.kuenstler.len(), &|i| {
        frage.werten(&index.kuenstler[i], &[])
    });
    Treffer {
        titel: titel
            .into_iter()
            .map(|i| index.bestand.titel[i].clone())
            .collect(),
        alben: alben
            .into_iter()
            .map(|i| index.bestand.alben[i].clone())
            .collect(),
        kuenstler: kuenstler
            .into_iter()
            .map(|i| (index.kuenstler[i].roh.clone(), index.kuenstler_zahl[i]))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbestand::index;

    #[test]
    fn findet_trotz_tippfehlern_und_umlauten() {
        let i = index();
        assert_eq!(suchen(&i, "metalica", 5).kuenstler[0].0, "Metallica");
        assert_eq!(suchen(&i, "motorhead", 5).kuenstler[0].0, "Motörhead");
        assert_eq!(suchen(&i, "acdc", 5).kuenstler[0].0, "AC/DC");
        assert_eq!(suchen(&i, "aerzte", 5).kuenstler[0].0, "Die Ärzte");
        assert_eq!(
            suchen(&i, "enter sandman", 5).titel[0].titel,
            "Enter Sandman"
        );
        assert_eq!(suchen(&i, "black alb", 5).alben[0].titel, "Black Album");
        assert_eq!(
            suchen(&i, "nirvana teen", 5).titel[0].titel,
            "Smells Like Teen Spirit"
        );
    }

    #[test]
    fn leer_und_unsinn() {
        let i = index();
        assert_eq!(suchen(&i, "  ", 5), Treffer::default());
        assert!(suchen(&i, "xqzvw", 5).titel.is_empty());
        assert!(suchen(&i, "a", 0).titel.is_empty());
    }
}

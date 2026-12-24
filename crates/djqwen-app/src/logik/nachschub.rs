//! Was die Regie nicht auf dem Hauptthread rechnet: die Liste auffüllen und Wünsche
//! deuten. Ein Auftrag trägt alles bei sich und läuft in einem Hintergrundfaden.

use std::sync::Arc;

use djqwen_dj::llm::LlmWahl;
use djqwen_dj::schlange::Schlange;
use djqwen_dj::{Filter, Lage, Regler, Vorschlag, deuten, vorschlagen, wunsch::Neu};
use djqwen_modell::Titel;

use super::katalog::Katalog;

/// So viele Kandidaten sieht der KI-Server bei einem Wunsch.
const KANDIDATEN: usize = 50;

pub struct Nachschubauftrag {
    pub(super) schlange: Schlange,
    pub(super) katalog: Arc<Katalog>,
    pub(super) regler: Regler,
    pub(super) filter: Filter,
    /// So viele Titel sollen anstehen.
    pub(super) ziel: usize,
    /// Die bisherigen Vorschläge des DJs neu wählen.
    pub(super) ersetzen: bool,
    pub(super) marke: u64,
}

pub struct Nachschub {
    pub(super) neu: Vec<(Arc<Titel>, String)>,
    pub(super) ersetzen: bool,
    pub(super) marke: u64,
}

impl Nachschubauftrag {
    pub fn ausfuehren(mut self) -> Nachschub {
        self.katalog.index_bauen();
        let katalog = self.katalog.clone();
        let mut neu = Vec::new();
        if let Some(index) = katalog.index() {
            let analysen = |id: &str| katalog.analyse(id);
            let bekannt: std::collections::HashSet<u64> =
                self.schlange.kommend().iter().map(|e| e.nummer).collect();
            if self.ersetzen {
                self.schlange.neu_auffuellen(
                    index,
                    self.regler,
                    &self.filter,
                    &analysen,
                    self.ziel,
                );
            } else {
                self.schlange
                    .auffuellen(index, self.regler, &self.filter, &analysen, self.ziel);
            }
            neu = self
                .schlange
                .kommend()
                .iter()
                .filter(|e| !bekannt.contains(&e.nummer))
                .map(|e| (e.titel.clone(), e.grund.clone()))
                .collect();
        }
        Nachschub {
            neu,
            ersetzen: self.ersetzen,
            marke: self.marke,
        }
    }
}

/// Ein Wunsch in Worten, mit dem Stand, auf den er sich bezieht.
pub struct Wunschauftrag {
    pub text: String,
    pub(super) variante: usize,
    pub(super) schlange: Schlange,
    pub(super) katalog: Arc<Katalog>,
    pub(super) regler: Regler,
    pub(super) filter: Filter,
    pub(super) saat: u64,
}

impl Wunschauftrag {
    fn lage_und<R>(&self, f: impl FnOnce(&Lage, &[Arc<Titel>]) -> R) -> R {
        let verlauf: Vec<Arc<Titel>> = self.schlange.verlauf().map(|e| e.titel.clone()).collect();
        let geplant: Vec<Arc<Titel>> = self
            .schlange
            .aktuell()
            .into_iter()
            .chain(self.schlange.kommend())
            .map(|e| e.titel.clone())
            .collect();
        let lage = Lage {
            vorher: self.schlange.aktuell().map(|e| &e.titel),
            verlauf: &verlauf,
            geplant: &geplant,
            regler: self.regler,
            filter: &self.filter,
            startwert: self.saat,
        };
        f(&lage, &geplant)
    }

    /// Der Vorschlag aus den eigenen Regeln.
    pub fn ausfuehren(&self) -> Option<Vorschlag> {
        self.katalog.index_bauen();
        let index = self.katalog.index()?;
        let analysen = |id: &str| self.katalog.analyse(id);
        let wunsch = deuten(
            index,
            &self.text,
            self.schlange.aktuell().map(|e| &*e.titel),
        );
        Some(self.lage_und(|lage, _| {
            vorschlagen(
                index,
                &wunsch,
                lage,
                self.schlange.kommend(),
                self.variante,
                &analysen,
            )
        }))
    }

    /// Wählt ein KI-Server, dann aus diesen Titeln: die eigenen Vorschläge zuerst.
    pub fn kandidaten(&self, vorschlag: &Vorschlag) -> Vec<Arc<Titel>> {
        let mut liste: Vec<Arc<Titel>> = vorschlag.rein.iter().map(|n| n.titel.clone()).collect();
        let Some(index) = self.katalog.index() else {
            return liste;
        };
        let analysen = |id: &str| self.katalog.analyse(id);
        let lage = Lage {
            vorher: self.schlange.aktuell().map(|e| &e.titel),
            verlauf: &[],
            geplant: &[],
            regler: vorschlag.regler,
            filter: &vorschlag.filter,
            startwert: self.saat,
        };
        for t in index.besten(&lage, &analysen, KANDIDATEN) {
            if !liste.iter().any(|x| x.id == t.id) {
                liste.push(t);
            }
        }
        liste
    }
}

/// Die Wahl des KI-Servers an die Stelle der eigenen setzen.
pub fn mit_ki(mut vorschlag: Vorschlag, wahl: LlmWahl) -> Vorschlag {
    vorschlag.erklaerung = wahl.satz;
    vorschlag.rein = wahl
        .titel
        .into_iter()
        .map(|titel| Neu {
            titel,
            grund: "Vom KI-DJ gewählt".into(),
        })
        .collect();
    vorschlag
}

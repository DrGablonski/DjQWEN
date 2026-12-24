//! Warteschlange mit Verlauf, Zufall und Wiederholen.
//!
//! Die Reihenfolge in `kommend` ist immer die Abspielreihenfolge: Zufall mischt sie
//! einmal wirklich, statt erst beim Weiterschalten zu würfeln.

use std::sync::Arc;

use djqwen_modell::{Bestand, Titel};
use serde::{Deserialize, Serialize};

use crate::Analysen;
use crate::auswahl::{Filter, Lage, Regler, begruendung};
use crate::index::Index;
use crate::text::Zufall;
use crate::wunsch::Vorschlag;

/// So viele gespielte Einträge bleiben erhalten.
const VERLAUF: usize = 500;

/// Zahl der kommenden Titel, auf die der DJ auffüllt.
pub const ZIEL: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Herkunft {
    #[default]
    Nutzer,
    Dj,
    Album,
    Playlist,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Wiederholen {
    #[default]
    Aus,
    Eins,
    Alles,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Eintrag {
    /// Eindeutig innerhalb der Schlange, auch bei doppelten Titeln.
    pub nummer: u64,
    pub titel: Arc<Titel>,
    pub herkunft: Herkunft,
    pub grund: String,
    /// Vom Nutzer verschoben: der DJ ersetzt ihn nicht mehr.
    pub fest: bool,
    /// Nur wegen „alles wiederholen“ erneut eingereiht.
    pub wiederholung: bool,
}

impl Eintrag {
    /// Darf der DJ diesen Eintrag von sich aus ersetzen?
    pub fn ersetzbar(&self) -> bool {
        self.herkunft == Herkunft::Dj && !self.fest
    }
}

#[derive(Clone, Debug)]
struct Gespielt {
    eintrag: Eintrag,
    /// Kopie, die beim Weiterschalten hinten angehängt wurde.
    kopie: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Schlange {
    aktuell: Option<Eintrag>,
    kommend: Vec<Eintrag>,
    verlauf: Vec<Gespielt>,
    nummer: u64,
    zufall: bool,
    /// Reihenfolge ohne Zufall.
    ordnung: Vec<u64>,
    wiederholen: Wiederholen,
    /// Ab hier gehört der Verlauf zum zuletzt gestarteten Album bzw. zur Playlist.
    runde_ab: usize,
    rng: Zufall,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gemerkt {
    pub nummer: u64,
    pub id: String,
    pub herkunft: Herkunft,
    pub grund: String,
    pub fest: bool,
    pub wiederholung: bool,
    pub kopie: Option<u64>,
}

/// Gesicherter Stand zum Speichern.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Zustand {
    pub aktuell: Option<Gemerkt>,
    pub kommend: Vec<Gemerkt>,
    pub verlauf: Vec<Gemerkt>,
    pub zufall: bool,
    pub ordnung: Vec<u64>,
    pub wiederholen: Wiederholen,
    pub runde_ab: usize,
}

impl Default for Schlange {
    fn default() -> Self {
        Self::neu(1)
    }
}

impl Schlange {
    pub fn neu(startwert: u64) -> Self {
        Self {
            aktuell: None,
            kommend: Vec::new(),
            verlauf: Vec::new(),
            nummer: 1,
            zufall: false,
            ordnung: Vec::new(),
            wiederholen: Wiederholen::Aus,
            runde_ab: 0,
            rng: Zufall(startwert),
        }
    }

    pub fn aktuell(&self) -> Option<&Eintrag> {
        self.aktuell.as_ref()
    }

    pub fn kommend(&self) -> &[Eintrag] {
        &self.kommend
    }

    /// Gespielt, ältester zuerst.
    pub fn verlauf(&self) -> impl DoubleEndedIterator<Item = &Eintrag> + ExactSizeIterator {
        self.verlauf.iter().map(|g| &g.eintrag)
    }

    pub fn ist_zufall(&self) -> bool {
        self.zufall
    }

    pub fn wiederholung(&self) -> Wiederholen {
        self.wiederholen
    }

    fn eintrag(&mut self, titel: Arc<Titel>, herkunft: Herkunft, grund: &str) -> Eintrag {
        self.nummer += 1;
        Eintrag {
            nummer: self.nummer,
            titel,
            herkunft,
            grund: grund.to_owned(),
            fest: false,
            wiederholung: false,
        }
    }

    /// An einer Stelle einreihen; liefert die neuen Nummern.
    pub fn einfuegen(
        &mut self,
        stelle: usize,
        titel: impl IntoIterator<Item = Arc<Titel>>,
        herkunft: Herkunft,
        grund: &str,
    ) -> Vec<u64> {
        let neu: Vec<Eintrag> = titel
            .into_iter()
            .map(|t| self.eintrag(t, herkunft, grund))
            .collect();
        let nummern: Vec<u64> = neu.iter().map(|e| e.nummer).collect();
        let stelle = stelle.min(self.kommend.len());
        if self.zufall {
            if stelle == 0 {
                self.ordnung.splice(0..0, nummern.iter().copied());
            } else {
                self.ordnung.extend(&nummern);
            }
        }
        self.kommend.splice(stelle..stelle, neu);
        nummern
    }

    /// Hinter die Wünsche des Nutzers, aber vor das Aufgefüllte des DJs.
    pub fn einreihen(
        &mut self,
        titel: impl IntoIterator<Item = Arc<Titel>>,
        herkunft: Herkunft,
        grund: &str,
    ) -> Vec<u64> {
        let stelle = if herkunft == Herkunft::Dj {
            self.kommend.len()
        } else {
            self.kommend
                .iter()
                .rposition(|e| !e.ersetzbar())
                .map_or(0, |i| i + 1)
        };
        self.einfuegen(stelle, titel, herkunft, grund)
    }

    pub fn als_naechstes(
        &mut self,
        titel: impl IntoIterator<Item = Arc<Titel>>,
        herkunft: Herkunft,
        grund: &str,
    ) -> Vec<u64> {
        self.einfuegen(0, titel, herkunft, grund)
    }

    fn merken(&mut self, eintrag: Eintrag, kopie: Option<u64>) {
        self.verlauf.push(Gespielt { eintrag, kopie });
        if self.verlauf.len() > VERLAUF {
            self.verlauf.remove(0);
            self.runde_ab = self.runde_ab.saturating_sub(1);
        }
    }

    fn abloesen(&mut self, neu: Eintrag) {
        if let Some(alt) = self.aktuell.replace(neu) {
            self.merken(alt, None);
        }
    }

    /// Sofort spielen; der laufende Titel wandert in den Verlauf.
    pub fn spielen(&mut self, titel: Arc<Titel>, herkunft: Herkunft, grund: &str) {
        let e = self.eintrag(titel, herkunft, grund);
        self.abloesen(e);
    }

    /// Ein Album oder eine Playlist ab `start` spielen; ersetzt alles Kommende.
    pub fn spielen_liste(
        &mut self,
        titel: &[Arc<Titel>],
        start: usize,
        herkunft: Herkunft,
        grund: &str,
    ) {
        let Some(erster) = titel.get(start) else {
            return;
        };
        self.kommend.clear();
        self.ordnung.clear();
        self.spielen(erster.clone(), herkunft, grund);
        self.runde_ab = self.verlauf.len();
        let mischen = self.zufall;
        self.zufall = false;
        let mut rest = titel[start + 1..].to_vec();
        if mischen || self.wiederholen == Wiederholen::Alles {
            rest.extend_from_slice(&titel[..start]);
        }
        self.einfuegen(0, rest, herkunft, grund);
        if mischen {
            self.zufall(true);
        }
    }

    /// Zu einem kommenden Eintrag springen.
    pub fn spiele_nummer(&mut self, nummer: u64) -> bool {
        let Some(i) = self.kommend.iter().position(|e| e.nummer == nummer) else {
            return false;
        };
        let e = self.kommend.remove(i);
        self.abloesen(e);
        true
    }

    /// Wer käme als Nächstes? `automatisch` = der Titel ist zu Ende (nicht „Weiter“ gedrückt).
    pub fn naechster(&self, automatisch: bool) -> Option<&Eintrag> {
        match self.wiederholen {
            Wiederholen::Eins if automatisch && self.aktuell.is_some() => self.aktuell.as_ref(),
            Wiederholen::Alles => self.kommend.first().or(self.aktuell.as_ref()),
            _ => self.kommend.first(),
        }
    }

    /// Weiterschalten. `None`: nichts mehr da, der laufende Eintrag bleibt stehen.
    pub fn weiter(&mut self, automatisch: bool) -> Option<&Eintrag> {
        if automatisch && self.wiederholen == Wiederholen::Eins && self.aktuell.is_some() {
            return self.aktuell.as_ref();
        }
        if self.kommend.is_empty() {
            return match self.wiederholen {
                Wiederholen::Alles => self.aktuell.as_ref(),
                _ => None,
            };
        }
        let neu = self.kommend.remove(0);
        if let Some(alt) = self.aktuell.replace(neu) {
            let kopie = (self.wiederholen == Wiederholen::Alles).then(|| self.anhaengen(&alt));
            self.merken(alt, kopie);
        }
        self.aktuell.as_ref()
    }

    fn anhaengen(&mut self, vorbild: &Eintrag) -> u64 {
        let mut e = self.eintrag(vorbild.titel.clone(), vorbild.herkunft, &vorbild.grund);
        e.wiederholung = true;
        let nummer = e.nummer;
        if self.zufall {
            self.ordnung.push(nummer);
        }
        self.kommend.push(e);
        nummer
    }

    /// Zum vorigen Titel; der laufende steht dann wieder vorn an.
    pub fn zurueck(&mut self) -> Option<&Eintrag> {
        let g = self.verlauf.pop()?;
        self.runde_ab = self.runde_ab.min(self.verlauf.len());
        if let Some(kopie) = g.kopie {
            self.kommend.retain(|e| e.nummer != kopie);
        }
        if let Some(laufend) = self.aktuell.replace(g.eintrag) {
            if self.zufall {
                self.ordnung.insert(0, laufend.nummer);
            }
            self.kommend.insert(0, laufend);
        }
        self.aktuell.as_ref()
    }

    /// Wie beim Ziehen: `nach` zählt vor dem Herausnehmen.
    pub fn verschieben(&mut self, von: usize, nach: usize) -> bool {
        if von >= self.kommend.len() || nach > self.kommend.len() || nach == von || nach == von + 1
        {
            return false;
        }
        let mut e = self.kommend.remove(von);
        e.fest = true;
        let ziel = if nach > von { nach - 1 } else { nach };
        self.kommend.insert(ziel, e);
        true
    }

    pub fn entfernen(&mut self, stelle: usize) -> bool {
        if stelle >= self.kommend.len() {
            return false;
        }
        self.kommend.remove(stelle);
        true
    }

    pub fn entfernen_nummer(&mut self, nummer: u64) -> bool {
        let stelle = self.kommend.iter().position(|e| e.nummer == nummer);
        stelle.is_some_and(|i| self.entfernen(i))
    }

    pub fn leeren(&mut self) {
        self.kommend.clear();
        self.ordnung.clear();
    }

    /// Kommendes ersetzen (Widerrufen); liefert das bisherige für „Wiederholen“.
    pub fn kommend_setzen(&mut self, neu: Vec<Eintrag>) -> Vec<Eintrag> {
        if self.zufall {
            self.ordnung = neu.iter().map(|e| e.nummer).collect();
        }
        std::mem::replace(&mut self.kommend, neu)
    }

    /// Zufall mischt alles Anstehende, auch die Vorschläge des DJs; wieder ausgeschaltet
    /// gilt die Reihenfolge von vorher.
    pub fn zufall(&mut self, an: bool) {
        if an == self.zufall {
            return;
        }
        self.zufall = an;
        if an {
            self.ordnung = self.kommend.iter().map(|e| e.nummer).collect();
            for i in (1..self.kommend.len()).rev() {
                let j = self.rng.unter(i + 1);
                self.kommend.swap(i, j);
            }
            // Beim Einschalten soll sich sichtbar etwas tun.
            if self.kommend.len() > 1
                && self
                    .kommend
                    .iter()
                    .map(|e| e.nummer)
                    .eq(self.ordnung.iter().copied())
            {
                self.kommend.rotate_left(1);
            }
        } else {
            let ordnung = std::mem::take(&mut self.ordnung);
            self.kommend.sort_by_key(|e| {
                ordnung
                    .iter()
                    .position(|&n| n == e.nummer)
                    .unwrap_or(usize::MAX)
            });
        }
    }

    /// Die Begründungen der Vorschläge nach einer neuen Reihenfolge nachziehen.
    pub fn neu_begruenden(&mut self, analysen: Analysen) {
        let mut vorher = self.aktuell.as_ref().map(|e| e.titel.clone());
        for e in &mut self.kommend {
            if let Some(v) = vorher.filter(|_| e.ersetzbar()) {
                e.grund = begruendung(&v, &e.titel, analysen);
            }
            vorher = Some(e.titel.clone());
        }
    }

    pub fn wiederholen(&mut self, art: Wiederholen) {
        if art == self.wiederholen {
            return;
        }
        self.wiederholen = art;
        self.kommend.retain(|e| !e.wiederholung);
        for g in &mut self.verlauf {
            g.kopie = None;
        }
        if art == Wiederholen::Alles {
            self.kommend.retain(|e| !e.ersetzbar());
            // Schon Gespieltes des Albums bzw. der Playlist kommt in der Runde wieder dran.
            let runde: Vec<Eintrag> = self.verlauf[self.runde_ab..]
                .iter()
                .map(|g| g.eintrag.clone())
                .filter(|e| matches!(e.herkunft, Herkunft::Album | Herkunft::Playlist))
                .collect();
            for e in &runde {
                self.anhaengen(e);
            }
        }
    }

    /// Als DJ hinten auffüllen, bis `ziel` Titel anstehen; liefert die Zahl der neuen.
    pub fn auffuellen(
        &mut self,
        index: &Index,
        regler: Regler,
        filter: &Filter,
        analysen: Analysen,
        ziel: usize,
    ) -> usize {
        if self.wiederholen == Wiederholen::Alles && self.aktuell.is_some() {
            return 0;
        }
        let verlauf: Vec<Arc<Titel>> = self.verlauf().map(|e| e.titel.clone()).collect();
        let mut geplant: Vec<Arc<Titel>> = self
            .aktuell
            .iter()
            .chain(&self.kommend)
            .map(|e| e.titel.clone())
            .collect();
        let mut neue = 0;
        while self.kommend.len() < ziel {
            let vorher = geplant.last();
            let lage = Lage {
                vorher,
                verlauf: &verlauf,
                geplant: &geplant,
                regler,
                filter,
                startwert: self.rng.naechste(),
            };
            let Some(titel) = index.naechster(&lage, analysen) else {
                break;
            };
            let grund = vorher.map_or_else(
                || "Zum Start".to_owned(),
                |v| begruendung(v, &titel, analysen),
            );
            geplant.push(titel.clone());
            self.einreihen([titel], Herkunft::Dj, &grund);
            neue += 1;
        }
        neue
    }

    /// Nach geänderten Reglern: nur die eigenen Vorschläge des DJs neu wählen.
    pub fn neu_auffuellen(
        &mut self,
        index: &Index,
        regler: Regler,
        filter: &Filter,
        analysen: Analysen,
        ziel: usize,
    ) -> usize {
        self.kommend.retain(|e| !e.ersetzbar());
        self.auffuellen(index, regler, filter, analysen, ziel)
    }

    /// Einen Vorschlag übernehmen: ggf. einer raus, die neuen an den Anfang.
    pub fn uebernehmen(&mut self, v: &Vorschlag) {
        self.kommend.retain(|e| {
            Some(e.nummer) != v.raus && !v.rein.iter().any(|n| n.titel.id == e.titel.id)
        });
        for (i, neu) in v.rein.iter().enumerate() {
            self.einfuegen(i, [neu.titel.clone()], v.herkunft, &neu.grund);
        }
    }

    pub fn sichern(&self) -> Zustand {
        let merken = |e: &Eintrag, kopie| Gemerkt {
            nummer: e.nummer,
            id: e.titel.id.to_string(),
            herkunft: e.herkunft,
            grund: e.grund.clone(),
            fest: e.fest,
            wiederholung: e.wiederholung,
            kopie,
        };
        Zustand {
            aktuell: self.aktuell.as_ref().map(|e| merken(e, None)),
            kommend: self.kommend.iter().map(|e| merken(e, None)).collect(),
            verlauf: self
                .verlauf
                .iter()
                .map(|g| merken(&g.eintrag, g.kopie))
                .collect(),
            zufall: self.zufall,
            ordnung: self.ordnung.clone(),
            wiederholen: self.wiederholen,
            runde_ab: self.runde_ab,
        }
    }

    /// Stand wiederherstellen; Titel, die es nicht mehr gibt, fallen heraus.
    pub fn laden(zustand: &Zustand, bestand: &Bestand, startwert: u64) -> Self {
        let mut s = Self::neu(startwert);
        let mut nummern = std::collections::HashSet::new();
        let mut hoechste = 0;
        let mut holen = |g: &Gemerkt| {
            let titel = bestand.titel(&g.id)?.clone();
            if !nummern.insert(g.nummer) {
                return None;
            }
            hoechste = hoechste.max(g.nummer.min(u64::MAX / 2));
            Some(Eintrag {
                nummer: g.nummer,
                titel,
                herkunft: g.herkunft,
                grund: g.grund.clone(),
                fest: g.fest,
                wiederholung: g.wiederholung,
            })
        };
        s.aktuell = zustand.aktuell.as_ref().and_then(&mut holen);
        s.kommend = zustand.kommend.iter().filter_map(&mut holen).collect();
        let ab = zustand.verlauf.len().saturating_sub(VERLAUF);
        for (i, g) in zustand.verlauf.iter().enumerate().skip(ab) {
            if let Some(eintrag) = holen(g) {
                if i < zustand.runde_ab {
                    s.runde_ab += 1;
                }
                s.verlauf.push(Gespielt {
                    eintrag,
                    kopie: g.kopie,
                });
            }
        }
        s.nummer = hoechste;
        s.zufall = zustand.zufall;
        s.ordnung = zustand.ordnung.clone();
        s.wiederholen = zustand.wiederholen;
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testbestand::{index, keine};
    use std::collections::HashSet;

    fn titel(i: &Index, ab: usize, n: usize) -> Vec<Arc<Titel>> {
        i.bestand().titel[ab..ab + n].to_vec()
    }

    fn ids(s: &Schlange) -> Vec<&str> {
        s.kommend().iter().map(|e| &*e.titel.id).collect()
    }

    fn auf(s: &mut Schlange, i: &Index) -> usize {
        s.auffuellen(i, Regler::default(), &Filter::default(), &keine, ZIEL)
    }

    fn laufend(s: &Schlange) -> String {
        s.aktuell().unwrap().titel.id.to_string()
    }

    #[test]
    fn dj_fuellt_hinter_wuenschen_und_ersetzt_nur_eigenes() {
        let i = index();
        let mut s = Schlange::neu(1);
        s.einreihen(titel(&i, 0, 2), Herkunft::Nutzer, "Gewünscht");
        assert_eq!(auf(&mut s, &i), 6);
        s.einreihen(titel(&i, 20, 1), Herkunft::Nutzer, "Gewünscht");
        assert_eq!(s.kommend()[2].titel.id, i.bestand().titel[20].id);
        let fest = s.kommend()[5].titel.id.clone();
        assert!(s.verschieben(5, 4));
        let regler = Regler {
            energie: 1.0,
            neugier: 0.5,
        };
        s.neu_auffuellen(&i, regler, &Filter::default(), &keine, ZIEL);
        assert_eq!(s.kommend().len(), ZIEL);
        assert!(s.kommend().iter().any(|e| e.titel.id == fest));
        assert_eq!(&ids(&s)[..2], &["beispiel:0-0", "beispiel:0-1"]);
        let alle: HashSet<_> = ids(&s).into_iter().collect();
        assert_eq!(alle.len(), ZIEL);
    }

    #[test]
    fn zurueck_und_weiter_in_richtiger_reihenfolge() {
        let i = index();
        let mut s = Schlange::neu(1);
        s.spielen_liste(&titel(&i, 0, 4), 0, Herkunft::Album, "Album");
        let mut folge = vec![laufend(&s)];
        while s.weiter(false).is_some() {
            folge.push(laufend(&s));
        }
        assert_eq!(folge.len(), 4);
        for erwartet in folge.iter().rev().skip(1) {
            assert_eq!(&*s.zurueck().unwrap().titel.id, erwartet);
        }
        assert!(s.zurueck().is_none());
        for erwartet in folge.iter().skip(1) {
            assert_eq!(&*s.weiter(false).unwrap().titel.id, erwartet);
        }
        let v: Vec<_> = s.verlauf().map(|e| e.titel.id.to_string()).collect();
        assert_eq!(v, folge[..3]);
    }

    #[test]
    fn zufall_ist_stabil_und_umkehrbar() {
        let i = index();
        let mut s = Schlange::neu(5);
        s.spielen_liste(&titel(&i, 0, 12), 0, Herkunft::Playlist, "Liste");
        let vorher: Vec<String> = ids(&s).iter().map(|s| (*s).to_owned()).collect();
        s.zufall(true);
        assert_ne!(ids(&s), vorher);
        // „Stopp, dann Play“ und Vorladen sehen denselben Titel.
        let n = s.naechster(true).unwrap().titel.id.clone();
        let zustand = serde_json::to_string(&s.sichern()).unwrap();
        let mut geladen =
            Schlange::laden(&serde_json::from_str(&zustand).unwrap(), i.bestand(), 99);
        assert_eq!(laufend(&geladen), laufend(&s));
        assert_eq!(geladen.weiter(true).unwrap().titel.id, n);
        s.zufall(false);
        assert_eq!(ids(&s), vorher);
    }

    #[test]
    fn wiederholen_eins_und_alles() {
        let i = index();
        let mut s = Schlange::neu(1);
        s.spielen_liste(&titel(&i, 0, 3), 0, Herkunft::Album, "Album");
        s.wiederholen(Wiederholen::Eins);
        assert_eq!(&*s.weiter(true).unwrap().titel.id, "beispiel:0-0");
        assert_eq!(&*s.weiter(false).unwrap().titel.id, "beispiel:0-1");
        s.wiederholen(Wiederholen::Alles);
        assert_eq!(ids(&s), ["beispiel:0-2", "beispiel:0-0"]);
        assert_eq!(auf(&mut s, &i), 0);
        for erwartet in ["0-2", "0-0", "0-1", "0-2"] {
            let e = s.weiter(true).unwrap();
            assert_eq!(&*e.titel.id, format!("beispiel:{erwartet}"));
        }
        let laenge = s.kommend().len();
        s.zurueck();
        s.weiter(true);
        assert_eq!(s.kommend().len(), laenge);
        s.wiederholen(Wiederholen::Aus);
        assert!(s.kommend().iter().all(|e| !e.wiederholung));
    }

    #[test]
    fn unbekannte_titel_fallen_beim_laden_heraus() {
        let i = index();
        let mut s = Schlange::neu(1);
        s.spielen_liste(&titel(&i, 0, 4), 0, Herkunft::Album, "Album");
        let mut z = s.sichern();
        z.aktuell.as_mut().unwrap().id = "beispiel:weg".into();
        z.kommend[1].id = "beispiel:weg".into();
        z.kommend.push(z.kommend[0].clone());
        let g = Schlange::laden(&z, i.bestand(), 1);
        assert!(g.aktuell().is_none());
        assert_eq!(ids(&g), ["beispiel:0-1", "beispiel:0-3"]);
        let leer: Zustand = serde_json::from_str("{}").unwrap();
        assert!(Schlange::laden(&leer, i.bestand(), 1).aktuell().is_none());
    }

    #[test]
    fn verschieben_wie_beim_ziehen() {
        let i = index();
        let mut s = Schlange::neu(1);
        s.einreihen(titel(&i, 0, 4), Herkunft::Nutzer, "");
        assert!(s.verschieben(0, 3));
        assert_eq!(
            &ids(&s)[..3],
            &["beispiel:0-1", "beispiel:0-2", "beispiel:0-0"]
        );
        assert!(!s.verschieben(1, 2));
        assert!(!s.verschieben(20, 0));
    }

    #[test]
    fn zufallstest() {
        let i = index();
        let n = i.bestand().titel.len();
        for start in 0..60 {
            let mut r = Zufall(start);
            let mut s = Schlange::neu(start);
            for schritt in 0..250 {
                let welche = titel(&i, r.unter(n - 4), 1 + r.unter(3));
                match r.unter(16) {
                    0 => drop(s.einreihen(welche, Herkunft::Nutzer, "")),
                    1 => drop(s.als_naechstes(welche, Herkunft::Nutzer, "")),
                    2 => s.spielen_liste(&welche, r.unter(welche.len()), Herkunft::Album, ""),
                    3 => drop(s.weiter(r.unter(2) == 0)),
                    4 => drop(s.zurueck()),
                    5 => drop(s.verschieben(r.unter(12), r.unter(12))),
                    6 => drop(s.entfernen(r.unter(12))),
                    7 => s.zufall(r.unter(2) == 0),
                    8 => s.wiederholen(
                        [Wiederholen::Aus, Wiederholen::Eins, Wiederholen::Alles][r.unter(3)],
                    ),
                    9 => drop(auf(&mut s, &i)),
                    10 => s.spielen(welche[0].clone(), Herkunft::Nutzer, ""),
                    11 => {
                        if let Some(e) = s.kommend().get(r.unter(8)) {
                            let nummer = e.nummer;
                            assert!(s.spiele_nummer(nummer));
                        }
                    }
                    12 if r.unter(8) == 0 => s.leeren(),
                    13 => s = Schlange::laden(&s.sichern(), i.bestand(), r.naechste()),
                    _ => drop(s.weiter(true)),
                }
                let mut nummern = HashSet::new();
                for e in s
                    .aktuell()
                    .into_iter()
                    .chain(s.kommend())
                    .chain(s.verlauf())
                {
                    assert!(nummern.insert(e.nummer), "Start {start}, Schritt {schritt}");
                }
                assert!(s.runde_ab <= s.verlauf.len() && s.verlauf.len() <= VERLAUF);
                if let Some(e) = s.naechster(false) {
                    let erwartet = e.nummer;
                    let mut kopie = s.clone();
                    assert_eq!(kopie.weiter(false).unwrap().nummer, erwartet);
                }
                if s.verlauf().len() > 0 {
                    let mut kopie = s.clone();
                    let vorher = kopie.aktuell().map(|e| e.nummer);
                    kopie.zurueck();
                    if vorher.is_some() {
                        assert_eq!(kopie.weiter(false).map(|e| e.nummer), vorher);
                    }
                }
            }
        }
    }
}

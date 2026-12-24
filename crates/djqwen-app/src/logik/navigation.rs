//! Welche Seite zu sehen ist, mit Zurück und Vorwärts.

use djqwen_modell::Kennung;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Ansicht {
    Start,
    #[default]
    Buehne,
    Titel,
    Alben,
    Kuenstler,
    Playlist(Kennung),
    Album(Kennung),
    Interpret(String),
    /// Ein fertiger Mix, erkannt an seinem Schlüssel.
    Mix(String),
    Suche,
}

/// Höchstens so weit geht es zurück.
const TIEFE: usize = 100;

/// Zu jeder Seite wird die Rollposition gemerkt.
#[derive(Debug, Default)]
pub struct Verlauf {
    aktuell: Ansicht,
    zurueck: Vec<(Ansicht, f64)>,
    vor: Vec<(Ansicht, f64)>,
}

impl Verlauf {
    pub fn aktuell(&self) -> &Ansicht {
        &self.aktuell
    }

    pub fn kann_zurueck(&self) -> bool {
        !self.zurueck.is_empty()
    }

    pub fn kann_vor(&self) -> bool {
        !self.vor.is_empty()
    }

    /// Zu einer neuen Seite; `rollstand` ist der der bisherigen.
    pub fn gehen(&mut self, ziel: Ansicht, rollstand: f64) -> bool {
        if ziel == self.aktuell {
            return false;
        }
        let alt = std::mem::replace(&mut self.aktuell, ziel);
        self.zurueck.push((alt, rollstand));
        if self.zurueck.len() > TIEFE {
            self.zurueck.remove(0);
        }
        self.vor.clear();
        true
    }

    /// Liefert die Rollposition der Seite, die nun zu sehen ist.
    pub fn zurueck(&mut self, rollstand: f64) -> Option<f64> {
        let (ziel, stand) = self.zurueck.pop()?;
        let alt = std::mem::replace(&mut self.aktuell, ziel);
        self.vor.push((alt, rollstand));
        Some(stand)
    }

    pub fn vor(&mut self, rollstand: f64) -> Option<f64> {
        let (ziel, stand) = self.vor.pop()?;
        let alt = std::mem::replace(&mut self.aktuell, ziel);
        self.zurueck.push((alt, rollstand));
        Some(stand)
    }

    /// Seiten vergessen, die es nicht mehr gibt (etwa nach dem Abgleich).
    pub fn behalten(&mut self, gibt_es: impl Fn(&Ansicht) -> bool) {
        self.zurueck.retain(|(a, _)| gibt_es(a));
        self.vor.retain(|(a, _)| gibt_es(a));
        if !gibt_es(&self.aktuell) {
            self.aktuell = Ansicht::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zurueck_und_vor_wie_im_browser() {
        let mut v = Verlauf::default();
        assert!(v.gehen(Ansicht::Alben, 0.0));
        assert!(!v.gehen(Ansicht::Alben, 0.0));
        v.gehen(Ansicht::Album("a".into()), 320.0);
        assert_eq!(v.zurueck(10.0), Some(320.0));
        assert_eq!(*v.aktuell(), Ansicht::Alben);
        assert!(v.kann_vor());
        assert_eq!(v.vor(0.0), Some(10.0));
        v.zurueck(0.0);
        v.gehen(Ansicht::Titel, 0.0);
        assert!(!v.kann_vor());
        v.behalten(|a| *a != Ansicht::Titel);
        assert_eq!(*v.aktuell(), Ansicht::Buehne);
        assert!(v.kann_zurueck());
    }
}

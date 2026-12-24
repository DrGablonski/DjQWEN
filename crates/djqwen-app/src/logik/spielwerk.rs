//! Die Nahtstelle zum Ton: [`Spielwerk`] nimmt Befehle entgegen und meldet seinen Stand.
//!
//! [`Probelauf`] ist ein stummes Uhrwerk für die Beispiele, die echte Wiedergabe ist
//! [`super::tonwerk::Tonwerk`].

use std::sync::Arc;

use djqwen_modell::{Analyse, Kennung, Titel};

/// Länge, mit der gerechnet wird, wenn ein Titel keine kennt.
pub const OHNE_DAUER: f64 = 180.0;

/// Alles, was zum Spielen eines Titels gebraucht wird.
#[derive(Clone, Debug)]
pub struct Stueck {
    pub titel: Arc<Titel>,
    pub analyse: Option<Arc<Analyse>>,
    /// Ab dieser Stelle (Sekunden) spielen.
    pub ab: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mischwunsch {
    /// Gewünschte Länge in Sekunden.
    pub dauer: f64,
    /// Sofort beginnen statt am Ausstieg des laufenden Titels.
    pub sofort: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spielstand {
    pub aktuell: Option<Kennung>,
    pub position: f64,
    pub dauer: f64,
    pub naechster: Option<Kennung>,
    pub naechster_bereit: bool,
    pub naechste_position: f64,
    /// Fortschritt einer laufenden Mischung (0..1).
    pub mischung: Option<f64>,
    pub spielt: bool,
    pub laedt: bool,
    /// Abspieltempo des laufenden Titels, 1,0 = normal.
    pub tempo: f64,
    /// Eine Ansage läuft oder wartet.
    pub ansage: bool,
    /// 24 Frequenzbänder des gerade Hörbaren (0..1).
    pub baender: [f32; 24],
    /// Stelle im laufenden Titel, an der die geplante Mischung beginnt.
    pub mischt_ab: Option<f64>,
    /// Länge der geplanten oder laufenden Mischung in Sekunden.
    pub mischdauer: f64,
}

/// Was an einem [`Spielereignis::Fehler`] schuld ist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fehlerart {
    /// Dieser eine Titel geht nicht.
    Titel,
    /// Server nicht erreichbar; das Werk versucht es weiter.
    Netz,
    /// Anmeldung abgelehnt.
    Zugang,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spielereignis {
    /// Vom laufenden auf den vorbereiteten Titel gewechselt (Mischung oder Titelende).
    Gewechselt(Kennung),
    /// Titel zu Ende und kein Nachfolger bereit.
    Beendet(Kennung),
    Fehler {
        kennung: Option<Kennung>,
        text: String,
        art: Fehlerart,
    },
    /// Der neue Titel kam nicht, der bisherige ist weiter zu hören.
    Behalten {
        gescheitert: Kennung,
        laeuft: Kennung,
        text: String,
    },
    /// Nach einer Netzstörung geht es wieder.
    Verbunden,
    /// Das Ausgabegerät ist weg (Kopfhörer abgezogen).
    GeraetWeg,
}

/// Alle Aufrufe kehren sofort zurück.
pub trait Spielwerk {
    /// Sofort spielen; ein vorbereiteter Titel wird verworfen.
    fn spielen(&mut self, stueck: Stueck);
    /// Angehalten auflegen, ohne schon etwas zu laden.
    fn bereitlegen(&mut self, stueck: Stueck) {
        self.spielen(stueck);
        self.pause(true);
    }
    /// Den Nachfolger bereitlegen; `None` verwirft ihn.
    fn vorbereiten(&mut self, stueck: Option<Stueck>);
    /// In den vorbereiteten Titel mischen.
    fn mischen(&mut self, wunsch: Mischwunsch);
    /// Von selbst am Ausstieg in den vorbereiteten Titel mischen, etwa so lang;
    /// `None` = er folgt erst am Ende.
    fn planen(&mut self, dauer: Option<f64>);
    /// Nichts mehr laden und spielen.
    fn leeren(&mut self);
    /// Eine nachgereichte Analyse für laufende oder vorbereitete Titel.
    fn analyse(&mut self, _id: &str, _analyse: Arc<Analyse>) {}
    /// Nach dem Ruhezustand die Ausgabe neu aufsetzen.
    fn aufwachen(&mut self) {}
    /// Die laufende Mischung zurücknehmen; der Nachfolger bleibt bereit.
    fn abbrechen(&mut self);
    fn pause(&mut self, an: bool);
    fn springen(&mut self, zeit: f64);
    /// 0..1.
    fn lautstaerke(&mut self, wert: f64);
    /// Sprecherstimme über die Musik legen.
    fn ansage(&mut self, mono: Vec<f32>, rate: u32);
    fn stand(&self) -> Spielstand;
    /// Zeit weitergeben (nur die Uhr braucht sie) und Ereignisse abholen.
    fn vorruecken(&mut self, dt: f64) -> Vec<Spielereignis>;
}

#[derive(Debug, Default)]
struct Deck {
    stueck: Option<Stueck>,
    position: f64,
}

impl Deck {
    fn dauer(&self) -> f64 {
        self.stueck.as_ref().map_or(0.0, |s| {
            if s.titel.dauer > 0.0 {
                s.titel.dauer
            } else {
                s.analyse
                    .as_ref()
                    .map(|a| a.dauer)
                    .filter(|d| *d > 0.0)
                    .unwrap_or(OHNE_DAUER)
            }
        })
    }

    fn id(&self) -> Option<Kennung> {
        self.stueck.as_ref().map(|s| s.titel.id.clone())
    }

    fn laden(stueck: Stueck) -> Self {
        Self {
            position: stueck.ab.max(0.0),
            stueck: Some(stueck),
        }
    }
}

/// Stumme Uhr: zählt Positionen und Mischungen, als liefe Ton.
#[derive(Debug, Default)]
pub struct Probelauf {
    /// Für Schnappschüsse: so tun, als liefe eine Ansage.
    pub ansage_zeigen: bool,
    a: Deck,
    b: Deck,
    /// Vergangene und gesamte Zeit der Mischung.
    mischung: Option<(f64, f64)>,
    spielt: bool,
    plan: Option<f64>,
}

impl Probelauf {
    /// Für Schnappschüsse, wahlweise mit vorgetäuschter Ansage.
    pub fn zum_zeigen(ansage_zeigen: bool) -> Self {
        Self {
            ansage_zeigen,
            ..Self::default()
        }
    }

    /// Ohne Ton zucken die Bänder im Takt des laufenden Titels, unten am stärksten.
    fn stille_uhr(&self) -> [f32; 24] {
        let mut b = [0.0; 24];
        let Some(a) = self.a.stueck.as_ref().and_then(|s| s.analyse.as_deref()) else {
            return b;
        };
        if !self.spielt || a.bpm <= 0.0 {
            return b;
        }
        let schlag = a.schlag(self.a.position).rem_euclid(1.0) as f32;
        let stoss = (1.0 - schlag).powi(3);
        for (i, x) in b.iter_mut().enumerate() {
            let tief = 1.0 - i as f32 / 24.0;
            *x = (0.12 + 0.7 * stoss * tief + 0.1 * (i as f32 * 1.7).sin().abs()).min(1.0);
        }
        b
    }

    fn wechseln(&mut self) -> Vec<Spielereignis> {
        self.mischung = None;
        self.a = std::mem::take(&mut self.b);
        self.a
            .id()
            .map(Spielereignis::Gewechselt)
            .into_iter()
            .collect()
    }
}

impl Probelauf {
    /// Wo die geplante Mischung beginnt: am Ausstieg, spätestens eine Länge vor Schluss.
    fn plan_ab(&self) -> Option<f64> {
        let dauer = self.plan.filter(|_| self.b.stueck.is_some())?;
        let lang = self.a.dauer();
        let spaetestens = lang - dauer;
        let ausstieg = self
            .a
            .stueck
            .as_ref()
            .and_then(|s| s.analyse.as_ref())
            .map(|a| a.ausstieg)
            .filter(|a| *a > 0.0 && *a < lang);
        Some(ausstieg.map_or(spaetestens, |a| a.min(spaetestens))).filter(|ab| *ab > 0.0)
    }
}

impl Spielwerk for Probelauf {
    fn planen(&mut self, dauer: Option<f64>) {
        self.plan = dauer;
    }

    fn leeren(&mut self) {
        *self = Self::default();
    }

    fn analyse(&mut self, id: &str, analyse: Arc<Analyse>) {
        for deck in [&mut self.a, &mut self.b] {
            if let Some(s) = &mut deck.stueck
                && &*s.titel.id == id
            {
                s.analyse = Some(analyse.clone());
            }
        }
    }

    fn spielen(&mut self, stueck: Stueck) {
        self.a = Deck::laden(stueck);
        self.b = Deck::default();
        self.mischung = None;
        self.spielt = true;
    }

    fn vorbereiten(&mut self, stueck: Option<Stueck>) {
        if self.mischung.is_none() {
            self.b = stueck.map(Deck::laden).unwrap_or_default();
        }
    }

    fn mischen(&mut self, wunsch: Mischwunsch) {
        if self.b.stueck.is_some() && self.mischung.is_none() {
            self.mischung = Some((0.0, wunsch.dauer.max(0.1)));
        }
    }

    fn abbrechen(&mut self) {
        if self.mischung.take().is_some() {
            self.b.position = self.b.stueck.as_ref().map_or(0.0, |s| s.ab);
        }
    }

    fn pause(&mut self, an: bool) {
        self.spielt = !an && self.a.stueck.is_some();
    }

    fn springen(&mut self, zeit: f64) {
        self.a.position = zeit.clamp(0.0, self.a.dauer());
    }

    fn lautstaerke(&mut self, _wert: f64) {}

    fn ansage(&mut self, _mono: Vec<f32>, _rate: u32) {}

    fn stand(&self) -> Spielstand {
        Spielstand {
            aktuell: self.a.id(),
            position: self.a.position,
            dauer: self.a.dauer(),
            naechster: self.b.id(),
            naechster_bereit: self.b.stueck.is_some(),
            naechste_position: self.b.position,
            mischung: self.mischung.map(|(v, d)| (v / d).min(1.0)),
            spielt: self.spielt,
            laedt: false,
            tempo: 1.0,
            ansage: self.ansage_zeigen,
            baender: self.stille_uhr(),
            mischt_ab: self.mischung.is_none().then(|| self.plan_ab()).flatten(),
            mischdauer: self.mischung.map_or(self.plan.unwrap_or(0.0), |(_, d)| d),
        }
    }

    fn vorruecken(&mut self, dt: f64) -> Vec<Spielereignis> {
        if !self.spielt || self.a.stueck.is_none() {
            return Vec::new();
        }
        self.a.position += dt;
        if let Some((vergangen, dauer)) = &mut self.mischung {
            *vergangen += dt;
            self.b.position += dt;
            if *vergangen >= *dauer {
                return self.wechseln();
            }
            return Vec::new();
        }
        if let (Some(ab), Some(dauer)) = (self.plan_ab(), self.plan)
            && self.a.position >= ab
        {
            self.mischung = Some((0.0, dauer.max(0.1)));
            return Vec::new();
        }
        let ende = self.a.dauer();
        if self.a.position < ende {
            return Vec::new();
        }
        if self.b.stueck.is_some() {
            return self.wechseln();
        }
        self.spielt = false;
        self.a.position = ende;
        self.a
            .id()
            .map(Spielereignis::Beendet)
            .into_iter()
            .collect()
    }
}

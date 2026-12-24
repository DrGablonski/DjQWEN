//! Ton-Kern von DjQwen: zwei Decks, taktgenaues Mischen und Klanganalyse.
//!
//! Aufbau: Jedes Deck dekodiert in einem eigenen Faden voraus. Der Mischfaden führt die
//! Befehle aus und schreibt das fertige Signal in einen Ringpuffer, den der Tonrückruf
//! (CoreAudio oder die stumme Prüfausgabe) ohne Sperren und Speicheranforderungen leert.

mod analyse;
mod ausgabe;
mod baender;
mod deck;
mod dekoder;
mod flac;
mod klang;
#[cfg(target_os = "macos")]
mod mac;
mod mischer;
mod mp4;
mod plan;
mod strecker;
mod umrechner;

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

use djqwen_modell::{Analyse, Kennung, Tonstrom};

pub use analyse::{ANALYSE_FASSUNG, analysieren};
pub use ausgabe::{Abgriff, Pruefgeraet, unterlaeufe};
pub use plan::{Mischart, Mischplan};

use mischer::{Befehl, Geteilt};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ausgabe {
    /// Standardgerät des Systems (nur macOS; sonst meldet der Stand „kein Gerät“).
    Geraet,
    /// Wie `Geraet`, nur gehen ausschließlich Nullen an das Gerät (Prüfläufe).
    GeraetLautlos,
    /// Ohne Gerät im Echtzeit-Takt mal `tempo`, für Tests und Selbsttests.
    Stumm { tempo: f64 },
}

/// Alles, was ein Deck zum Spielen eines Titels braucht.
pub struct Ladung {
    pub kennung: Kennung,
    pub strom: Box<dyn Tonstrom>,
    /// Dateiendung ohne Punkt; darf leer sein.
    pub format: String,
    /// Länge in Sekunden; 0 = unbekannt.
    pub dauer: f64,
    pub analyse: Option<Arc<Analyse>>,
    pub lufs: Option<f64>,
    /// Ab dieser Stelle (Sekunden) spielen bzw. vorpuffern.
    pub ab: f64,
}

/// Momentaufnahme für die Oberfläche.
#[derive(Clone, Debug, PartialEq)]
pub struct Stand {
    pub aktuell: Option<Kennung>,
    /// Hörbare Position in Sekunden (Ausgabelatenz abgezogen).
    pub position: f64,
    pub dauer: f64,
    pub naechster: Option<Kennung>,
    pub naechster_bereit: bool,
    pub naechste_position: f64,
    /// Fortschritt einer laufenden Mischung (0..1).
    pub mischung: Option<f64>,
    /// Abspieltempo des aktuellen Decks, 1,0 = normal.
    pub tempo: f64,
    pub spielt: bool,
    pub laedt: bool,
    pub ansage: bool,
    pub pegel: [f32; 2],
    /// 24 Frequenzbänder von 40 Hz bis 14 kHz (logarithmisch, 0..1) des gerade Hörbaren,
    /// gemessen vor der Lautstärke und ohne Glättung.
    pub baender: [f32; 24],
    /// Name des Ausgabegeräts oder warum es keins gibt.
    pub geraet: Result<String, String>,
}

impl Default for Stand {
    fn default() -> Self {
        Self {
            aktuell: None,
            position: 0.0,
            dauer: 0.0,
            naechster: None,
            naechster_bereit: false,
            naechste_position: 0.0,
            mischung: None,
            tempo: 1.0,
            spielt: false,
            laedt: false,
            ansage: false,
            pegel: [0.0; 2],
            baender: [0.0; 24],
            geraet: Err("Ausgabe wird geöffnet".into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Ereignis {
    /// Ein Titel wurde neu gestartet ([`Spieler::spielen`]).
    Begonnen(Kennung),
    /// Vom alten auf das vorbereitete Deck gewechselt (Mischung fertig oder Titelende).
    Gewechselt {
        von: Kennung,
        nach: Kennung,
    },
    /// Titel zu Ende und kein Nachfolger bereit: Jetzt ist Stille.
    Beendet(Kennung),
    /// Der laufende Titel hat nur noch [`BALD_SEKUNDEN`].
    BaldZuEnde(Kennung),
    Fehler {
        kennung: Option<Kennung>,
        text: String,
    },
    AnsageFertig,
    GeraetWeg,
    GeraetDa,
}

/// Vorwarnzeit für [`Ereignis::BaldZuEnde`].
pub const BALD_SEKUNDEN: f64 = 40.0;

/// Griff auf den Mischfaden. Alle Aufrufe kehren sofort zurück.
pub struct Spieler {
    befehle: Sender<Befehl>,
    geteilt: Arc<Geteilt>,
    ereignisse: Mutex<Receiver<Ereignis>>,
    faden: Option<JoinHandle<()>>,
}

/// Eine vergiftete Sperre darf den Rest nicht mitreißen.
pub(crate) fn sperren<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Spieler {
    pub fn neu(ausgabe: Ausgabe) -> Spieler {
        match ausgabe {
            Ausgabe::Geraet => Self::starten(mischer::Zugang::Geraet),
            Ausgabe::GeraetLautlos => Self::starten_mit(mischer::Zugang::Geraet, true),
            Ausgabe::Stumm { tempo } => Self::starten(mischer::Zugang::Stumm {
                tempo,
                geraet: Pruefgeraet::default(),
                abgriff: None,
            }),
        }
    }

    /// Stumme Ausgabe, deren gemischtes Signal an `abgriff` geht (verschachtelt stereo, mit
    /// Abtastrate). Über das [`Pruefgeraet`] lassen sich Geräteverlust und Ratenwechsel
    /// nachstellen.
    pub fn mit_abgriff(tempo: f64, abgriff: Abgriff) -> (Spieler, Pruefgeraet) {
        let geraet = Pruefgeraet::default();
        let spieler = Self::starten(mischer::Zugang::Stumm {
            tempo,
            geraet: geraet.clone(),
            abgriff: Some(Arc::new(Mutex::new(abgriff))),
        });
        (spieler, geraet)
    }

    fn starten(zugang: mischer::Zugang) -> Spieler {
        Self::starten_mit(zugang, false)
    }

    fn starten_mit(zugang: mischer::Zugang, lautlos: bool) -> Spieler {
        let (befehle, befehle_ein) = mpsc::channel();
        let (ereignisse_aus, ereignisse) = mpsc::channel();
        let geteilt = Arc::new(Geteilt::default());
        // Vor dem Start des Fadens: Es gibt keinen Augenblick mit Ton.
        geteilt.regler.lautlos.store(lautlos, Ordering::Relaxed);
        let fuer_faden = geteilt.clone();
        let faden = std::thread::Builder::new()
            .name("djqwen-mischer".into())
            .spawn(move || mischer::lauf(zugang, befehle_ein, ereignisse_aus, fuer_faden));
        let faden = match faden {
            Ok(f) => Some(f),
            Err(e) => {
                sperren(&geteilt.lage).stand.geraet = Err(format!("Mischfaden startet nicht: {e}"));
                None
            }
        };
        Spieler {
            befehle,
            geteilt,
            ereignisse: Mutex::new(ereignisse),
            faden,
        }
    }

    fn senden(&self, befehl: Befehl) {
        // Fehlt der Mischfaden, steht das bereits im Stand.
        let _ = self.befehle.send(befehl);
    }

    /// Sofort spielen (kurzer weicher Schnitt); ein vorbereitetes Deck wird geleert.
    /// Während einer Mischung läuft diese weiter, bis der Titel Daten hat; ist er selbst das
    /// Mischziel, wird dessen Deck weiterverwendet und zügig fertig gemischt.
    pub fn spielen(&self, l: Ladung) {
        self.senden(Befehl::Spielen(Box::new(l)));
    }

    /// Zweites Deck laden und stumm vorpuffern; ersetzt ein vorbereitetes. Während einer
    /// Mischung wird der Titel für danach vorgemerkt.
    pub fn vorbereiten(&self, l: Ladung) {
        self.senden(Befehl::Vorbereiten(Box::new(l)));
    }

    /// Vorbereitetes Deck leeren (nicht das Ziel einer laufenden Mischung).
    pub fn verwerfen(&self) {
        self.senden(Befehl::Verwerfen);
    }

    /// Ab `plan.ab` vom laufenden ins vorbereitete Deck mischen.
    pub fn mischen(&self, plan: Mischplan) {
        self.senden(Befehl::Mischen(plan));
    }

    /// Zurück zum alten Titel blenden; das Ziel bleibt vorbereitet.
    pub fn mischen_abbrechen(&self) {
        self.senden(Befehl::Abbrechen);
    }

    pub fn pause(&self, an: bool) {
        self.senden(Befehl::Pause(an));
    }

    pub fn springen(&self, zeit: f64) {
        self.senden(Befehl::Springen(zeit));
    }

    /// 0..1; wirkt direkt im Tonrückruf.
    pub fn lautstaerke(&self, l: f64) {
        let l = if l.is_finite() {
            l.clamp(0.0, 1.0)
        } else {
            return;
        };
        self.geteilt
            .regler
            .lautstaerke
            .store((l as f32).to_bits(), Ordering::Relaxed);
    }

    /// DJ-Stimme über die Musik legen; mehrere Ansagen laufen nacheinander.
    pub fn ansage(&self, mono: Vec<f32>, rate: u32) {
        self.senden(Befehl::Ansage(mono, rate));
    }

    /// Für Tests: wie lange auf eine Quelle ohne Daten gewartet wird.
    #[doc(hidden)]
    pub fn geduld(&self, d: std::time::Duration) {
        self.senden(Befehl::Geduld(d));
    }

    pub fn lautheit_angleichen(&self, an: bool) {
        self.senden(Befehl::Angleichen(an));
    }

    pub fn stand(&self) -> Stand {
        self.geteilt.stand()
    }

    /// Nächstes Ereignis, falls eines wartet.
    pub fn ereignis(&self) -> Option<Ereignis> {
        self.ereignisse.try_lock().ok()?.try_recv().ok()
    }
}

impl Drop for Spieler {
    fn drop(&mut self) {
        self.senden(Befehl::Ende);
        if let Some(f) = self.faden.take() {
            let _ = f.join();
        }
    }
}

#[cfg(test)]
mod lautlos_tests {
    use super::*;

    #[test]
    fn nur_die_lautlose_ausgabe_setzt_den_schalter() {
        for (ausgabe, soll) in [(Ausgabe::GeraetLautlos, true), (Ausgabe::Geraet, false)] {
            let s = Spieler::neu(ausgabe);
            s.lautstaerke(1.0);
            assert_eq!(s.geteilt.regler.lautlos.load(Ordering::Relaxed), soll);
        }
    }
}

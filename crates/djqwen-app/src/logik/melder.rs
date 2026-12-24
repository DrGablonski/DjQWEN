//! Was die Server über das Hören erfahren. Ein eigener Faden meldet; „Gehört“ bleibt bei
//! einer Störung in der Mediathek liegen und wird später nachgereicht.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use djqwen_modell::{Fehler, Meldung, QuellenArt, Titel};
use djqwen_quellen::Mediathek;
use serde::{Deserialize, Serialize};

use super::anschluss::Anschluss;

/// Name in den Einstellungen der Mediathek.
const OFFEN: &str = "meldungen_offen";
/// Mehr wird nicht aufgehoben; das Älteste fällt weg.
const HOECHSTENS: usize = 500;
const NOCHMAL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Offen {
    titel: Titel,
}

/// Wohin gemeldet wird.
pub trait Empfaenger: Send + Sync {
    fn melden(&self, titel: &Titel, meldung: Meldung) -> Result<(), Fehler>;
}

impl Empfaenger for Anschluss {
    fn melden(&self, titel: &Titel, meldung: Meldung) -> Result<(), Fehler> {
        let art = titel.quelle().ok_or(Fehler::NichtGefunden)?;
        // Lässt sich gerade nicht anmelden (etwa Schlüsselbund gesperrt), bleibt die
        // Meldung liegen; nur eine entfernte Quelle nimmt nichts mehr an.
        self.wiederherstellen(art)
            .map_err(|e| match e {
                Fehler::NichtGefunden => e,
                _ => Fehler::Abgelehnt,
            })?
            .melden(titel, meldung)
    }
}

enum Auftrag {
    Melden(Arc<Titel>, Meldung),
    Ende,
}

pub struct Melder {
    auftraege: Sender<Auftrag>,
    faden: Option<JoinHandle<()>>,
}

fn offene(m: &Mediathek) -> Vec<Offen> {
    m.einstellung(OFFEN)
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn merken(m: &Mediathek, liste: &[Offen]) {
    if let Ok(text) = serde_json::to_string(liste) {
        // Scheitert auch das Speichern, ist die Meldung verloren; mehr geht nicht.
        let _ = m.einstellung_setzen(OFFEN, &text);
    }
}

/// Jellyfin zählt nicht bei „Gehört“, sondern bei Beginn und Ende: nachträglich also beides.
fn nachtragen(ziel: &dyn Empfaenger, titel: &Titel) -> Result<(), Fehler> {
    if titel.quelle() == Some(QuellenArt::Jellyfin) {
        ziel.melden(titel, Meldung::Begonnen)?;
        let position = titel.dauer;
        ziel.melden(titel, Meldung::Beendet { position })
    } else {
        ziel.melden(titel, Meldung::Gehoert)
    }
}

/// Kann es später noch gelingen?
fn spaeter_vielleicht(e: &Fehler) -> bool {
    matches!(e, Fehler::NichtErreichbar(_) | Fehler::Abgelehnt)
}

/// Liegengebliebenes der Reihe nach zustellen, bis wieder etwas scheitert.
fn nachreichen(m: &Mediathek, ziel: &dyn Empfaenger) {
    let mut liste = offene(m);
    let vorher = liste.len();
    while let Some(o) = liste.first() {
        match nachtragen(ziel, &o.titel) {
            Err(e) if spaeter_vielleicht(&e) => break,
            // Alles andere wird auch beim nächsten Mal nicht gelingen.
            _ => {
                liste.remove(0);
            }
        }
    }
    if liste.len() != vorher {
        merken(m, &liste);
    }
}

fn laufen(mediathek: &Mediathek, ziel: &dyn Empfaenger, ein: &Receiver<Auftrag>, pause: Duration) {
    nachreichen(mediathek, ziel);
    let mut naechster = Instant::now() + pause;
    // Dessen Beginn ging nicht durch.
    let mut unbemerkt = None;
    let aufheben = |titel: &Titel| {
        let mut liste = offene(mediathek);
        liste.push(Offen {
            titel: titel.clone(),
        });
        let zuviel = liste.len().saturating_sub(HOECHSTENS);
        liste.drain(..zuviel);
        merken(mediathek, &liste);
    };
    loop {
        match ein.recv_timeout(naechster.saturating_duration_since(Instant::now())) {
            Ok(Auftrag::Melden(titel, meldung)) => {
                let ergebnis = ziel.melden(&titel, meldung);
                let weg = ergebnis.as_ref().is_err_and(spaeter_vielleicht);
                match meldung {
                    Meldung::Begonnen => unbemerkt = weg.then(|| titel.id.clone()),
                    // Nur „Gehört“ zählt auch noch später.
                    Meldung::Gehoert
                        if weg
                            || (unbemerkt.as_ref() == Some(&titel.id)
                                && titel.quelle() == Some(QuellenArt::Jellyfin)) =>
                    {
                        aufheben(&titel);
                    }
                    _ => {}
                }
                if ergebnis.is_ok() {
                    nachreichen(mediathek, ziel);
                }
            }
            Ok(Auftrag::Ende) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                nachreichen(mediathek, ziel);
                naechster = Instant::now() + pause;
            }
        }
    }
}

impl Melder {
    pub fn neu(mediathek: Arc<Mediathek>, ziel: Arc<dyn Empfaenger>) -> Self {
        Self::mit_pause(mediathek, ziel, NOCHMAL)
    }

    fn mit_pause(mediathek: Arc<Mediathek>, ziel: Arc<dyn Empfaenger>, pause: Duration) -> Self {
        let (auftraege, ein) = mpsc::channel();
        let faden = std::thread::Builder::new()
            .name("djqwen-melder".into())
            .spawn(move || laufen(&mediathek, &*ziel, &ein, pause))
            .ok();
        Self { auftraege, faden }
    }

    pub fn melden(&self, titel: Arc<Titel>, meldung: Meldung) {
        // Ohne Faden geht nur die Meldung verloren.
        let _ = self.auftraege.send(Auftrag::Melden(titel, meldung));
    }

    /// Beim Beenden: kurz zustellen lassen, ohne das Programm aufzuhalten.
    pub fn beenden(&mut self, geduld: Duration) {
        let _ = self.auftraege.send(Auftrag::Ende);
        if let Some(f) = self.faden.take() {
            let ende = Instant::now() + geduld;
            while !f.is_finished() && Instant::now() < ende {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    #[derive(Default)]
    struct Server {
        weg: AtomicBool,
        erhalten: Mutex<Vec<(String, Meldung)>>,
        versuche: AtomicUsize,
    }

    impl Empfaenger for Server {
        fn melden(&self, titel: &Titel, meldung: Meldung) -> Result<(), Fehler> {
            self.versuche.fetch_add(1, Ordering::Relaxed);
            if self.weg.load(Ordering::Relaxed) {
                return Err(Fehler::NichtErreichbar("aus".into()));
            }
            self.erhalten
                .lock()
                .unwrap()
                .push((titel.id.to_string(), meldung));
            Ok(())
        }
    }

    fn warten(f: impl Fn() -> bool) {
        let ende = Instant::now() + Duration::from_secs(5);
        while !f() {
            assert!(Instant::now() < ende);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn jellyfin_bekommt_beginn_und_ende_nachgereicht() {
        let tmp = tempfile::tempdir().unwrap();
        let m = Arc::new(Mediathek::oeffnen(&tmp.path().join("m.db")).unwrap());
        let server = Arc::new(Server::default());
        server.weg.store(true, Ordering::Relaxed);
        let titel = Arc::new(Titel {
            id: "jellyfin:7".into(),
            dauer: 200.0,
            ..Titel::default()
        });
        let mut melder = Melder::neu(m.clone(), server.clone());
        melder.melden(titel.clone(), Meldung::Begonnen);
        warten(|| server.versuche.load(Ordering::Relaxed) > 0);
        server.weg.store(false, Ordering::Relaxed);
        // „Gehört“ selbst ist bei Jellyfin leer und gelingt immer.
        melder.melden(titel, Meldung::Gehoert);
        melder.beenden(Duration::from_secs(2));
        let e = server.erhalten.lock().unwrap();
        assert_eq!(
            e.iter().map(|x| x.1).collect::<Vec<_>>(),
            [
                Meldung::Gehoert,
                Meldung::Begonnen,
                Meldung::Beendet { position: 200.0 }
            ]
        );
    }

    #[test]
    fn abgelehnte_anmeldung_verwirft_nichts_gehoertes() {
        struct Zu;
        impl Empfaenger for Zu {
            fn melden(&self, _: &Titel, _: Meldung) -> Result<(), Fehler> {
                Err(Fehler::Abgelehnt)
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let m = Arc::new(Mediathek::oeffnen(&tmp.path().join("m.db")).unwrap());
        let titel = Arc::new(Titel {
            id: "navidrome:1".into(),
            ..Titel::default()
        });
        let mut melder = Melder::neu(m.clone(), Arc::new(Zu));
        melder.melden(titel, Meldung::Gehoert);
        melder.beenden(Duration::from_secs(2));
        // Auch das Nachreichen beim nächsten Start lässt sie liegen.
        let mut melder = Melder::neu(m.clone(), Arc::new(Zu));
        melder.beenden(Duration::from_secs(2));
        assert_eq!(offene(&m).len(), 1);
    }

    #[test]
    fn gehoertes_wird_offline_gesammelt_und_nachgereicht() {
        let tmp = tempfile::tempdir().unwrap();
        let m = Arc::new(Mediathek::oeffnen(&tmp.path().join("m.db")).unwrap());
        let server = Arc::new(Server::default());
        server.weg.store(true, Ordering::Relaxed);
        let titel = |id: &str| {
            Arc::new(Titel {
                id: id.into(),
                ..Titel::default()
            })
        };
        let mut melder = Melder::neu(m.clone(), server.clone());
        melder.melden(titel("navidrome:1"), Meldung::Begonnen);
        melder.melden(titel("navidrome:1"), Meldung::Gehoert);
        melder.beenden(Duration::from_secs(2));
        assert_eq!(offene(&m).len(), 1);

        // Beim nächsten Start ist der Server wieder da.
        server.weg.store(false, Ordering::Relaxed);
        let _melder = Melder::neu(m.clone(), server.clone());
        warten(|| offene(&m).is_empty() && !server.erhalten.lock().unwrap().is_empty());
        assert_eq!(
            *server.erhalten.lock().unwrap(),
            vec![("navidrome:1".to_owned(), Meldung::Gehoert)]
        );
    }
}

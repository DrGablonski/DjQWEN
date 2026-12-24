//! Titel im Hintergrund anhören: zuerst der laufende und der nächste, dann die Liste, dann
//! die ganze Mediathek. Am Netzteil zwei Titel nebeneinander, sonst einer. Beim Laden
//! haben die Fäden gegenüber der Wiedergabe immer das Nachsehen.

use std::collections::{HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use djqwen_modell::{Analyse, Fehler, Kennung, QuellenArt, Titel};
use djqwen_ton::analysieren;

use super::tonwerk::Oeffner;

pub use djqwen_ton::ANALYSE_FASSUNG;

/// So viele Titel nebeneinander am Netzteil.
const FAEDEN: usize = 2;
/// Antwortet der Server langsamer als so, wird er geschont.
const TRAEGE: Duration = Duration::from_secs(2);
/// Dauert ein Titel vom Server insgesamt länger, ebenso.
const ZAEH: Duration = Duration::from_secs(45);
/// Pause nach einer trägen Antwort.
const SCHONEN: Duration = Duration::from_secs(30);
/// Erste und längste Wartezeit, wenn der Server nicht antwortet.
const AUSSETZEN: (Duration, Duration) = (Duration::from_secs(30), Duration::from_secs(600));
/// So oft wird nachgesehen, ob Strom und Server es wieder erlauben.
const NACHSEHEN: Duration = Duration::from_secs(20);

/// Was die Umgebung beisteuert.
pub trait Umfeld: Send + Sync {
    /// Darf jetzt die ganze Mediathek drankommen (Netzteil oder genug Akku)?
    fn bibliothek_erlaubt(&self) -> bool {
        true
    }
    /// Am Netzteil und ohne Stromsparmodus: zwei Titel nebeneinander, ohne Schonpausen.
    fn am_netz(&self) -> bool {
        false
    }
    /// Den Faden vor einem Auftrag einstellen: zügig oder zurückhaltend.
    fn rang(&self, _zuegig: bool) {}
    /// Das Ergebnis dauerhaft ablegen.
    fn speichern(&self, id: &str, analyse: &Analyse);
}

#[derive(Default)]
struct Lage {
    sofort: Vec<Arc<Titel>>,
    liste: Vec<Arc<Titel>>,
    bibliothek: VecDeque<Arc<Titel>>,
    /// Schon in der jetzigen Fassung angehört.
    erledigt: HashSet<Kennung>,
    /// Ging nicht; in dieser Sitzung nicht noch einmal.
    gescheitert: HashSet<Kennung>,
    alle: HashSet<Kennung>,
    an: bool,
    /// Gerade ist Zurückhaltung geboten (die Wiedergabe lädt).
    vorsicht: bool,
    ende: bool,
    ergebnisse: Vec<(Kennung, Analyse)>,
    /// Gerade in Arbeit, je Faden höchstens einer.
    laufend: HashSet<Kennung>,
    /// Zählt jede Änderung von außen.
    nr: u64,
}

impl Lage {
    fn offen(&self, t: &Titel) -> bool {
        !self.erledigt.contains(&t.id)
            && !self.gescheitert.contains(&t.id)
            && !self.laufend.contains(&t.id)
    }

    /// Der nächste eilige Titel.
    fn eilig(&self) -> Option<Arc<Titel>> {
        self.sofort
            .iter()
            .chain(&self.liste)
            .find(|t| self.offen(t))
            .cloned()
    }
}

#[derive(Default)]
struct Geteilt {
    lage: Mutex<Lage>,
    glocke: Condvar,
}

fn sperren<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Wie weit die Mediathek angehört ist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hoerstand {
    pub fertig: usize,
    pub gesamt: usize,
    pub arbeitet: bool,
}

pub struct Analysedienst {
    geteilt: Arc<Geteilt>,
}

impl Analysedienst {
    pub fn neu(oeffner: Arc<dyn Oeffner>, umfeld: Arc<dyn Umfeld>) -> Self {
        let geteilt = Arc::new(Geteilt::default());
        sperren(&geteilt.lage).an = true;
        for nr in 0..FAEDEN {
            let (g, oeffner, umfeld) = (geteilt.clone(), oeffner.clone(), umfeld.clone());
            // Ohne Faden bleibt alles ungehört; die Musik läuft trotzdem.
            let _ = std::thread::Builder::new()
                .name("djqwen-analyse".into())
                .spawn(move || {
                    djqwen_quellen::nachrangig(true);
                    arbeiten(&g, &*oeffner, &*umfeld, nr);
                });
        }
        Self { geteilt }
    }

    fn aendern(&self, f: impl FnOnce(&mut Lage)) {
        {
            let mut l = sperren(&self.geteilt.lage);
            f(&mut l);
            l.nr += 1;
        }
        self.geteilt.glocke.notify_all();
    }

    /// Der ganze Bestand; `fertig` sind die schon angehörten Titel.
    pub fn bestand(&self, titel: &[Arc<Titel>], fertig: HashSet<Kennung>) {
        self.aendern(|l| {
            l.alle = titel.iter().map(|t| t.id.clone()).collect();
            l.erledigt = fertig;
            l.bibliothek = titel.iter().filter(|t| l.offen(t)).cloned().collect();
        });
    }

    /// Was bald gebraucht wird: laufender und nächster Titel, dahinter die Liste.
    pub fn vorrang(&self, sofort: Vec<Arc<Titel>>, liste: Vec<Arc<Titel>>) {
        let gleich = {
            let l = sperren(&self.geteilt.lage);
            l.sofort == sofort && l.liste == liste
        };
        if !gleich {
            self.aendern(|l| {
                l.sofort = sofort;
                l.liste = liste;
            });
        }
    }

    /// Die Mediathek anhören oder damit warten.
    pub fn anhalten(&self, anhalten: bool) {
        self.aendern(|l| l.an = !anhalten);
    }

    pub fn vorsicht(&self, an: bool) {
        sperren(&self.geteilt.lage).vorsicht = an;
    }

    pub fn ergebnisse(&self) -> Vec<(Kennung, Analyse)> {
        std::mem::take(&mut sperren(&self.geteilt.lage).ergebnisse)
    }

    pub fn stand(&self) -> Hoerstand {
        let l = sperren(&self.geteilt.lage);
        Hoerstand {
            fertig: l.erledigt.iter().filter(|i| l.alle.contains(*i)).count(),
            gesamt: l.alle.len(),
            arbeitet: !l.laufend.is_empty(),
        }
    }
}

impl Drop for Analysedienst {
    fn drop(&mut self) {
        // Nicht warten: ein hängender Netzzugriff darf das Beenden nicht aufhalten.
        self.aendern(|l| l.ende = true);
    }
}

/// Warten, bis etwas Neues kommt oder die Zeit um ist; `false` = Schluss.
fn ruhen(g: &Geteilt, dauer: Duration, wecken: impl Fn(&Lage) -> bool) -> bool {
    let bis = Instant::now() + dauer;
    let mut l = sperren(&g.lage);
    loop {
        if l.ende {
            return false;
        }
        let rest = bis.saturating_duration_since(Instant::now());
        if rest.is_zero() || wecken(&l) {
            return true;
        }
        l = g
            .glocke
            .wait_timeout(l, rest)
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0;
    }
}

fn arbeiten(g: &Geteilt, oeffner: &dyn Oeffner, umfeld: &dyn Umfeld, nr: usize) {
    let mut aussetzen = AUSSETZEN.0;
    loop {
        let bibliothek_erlaubt = umfeld.bibliothek_erlaubt();
        let am_netz = umfeld.am_netz();
        let faeden = if am_netz { FAEDEN } else { 1 };
        let stand;
        let auftrag = {
            let mut l = sperren(&g.lage);
            if l.ende {
                return;
            }
            stand = l.nr;
            let auftrag = (nr < faeden)
                .then(|| {
                    l.eilig().map(|t| (t, true)).or_else(|| {
                        if !l.an || l.vorsicht || !bibliothek_erlaubt {
                            return None;
                        }
                        while let Some(t) = l.bibliothek.pop_front() {
                            if l.offen(&t) {
                                return Some((t, false));
                            }
                        }
                        None
                    })
                })
                .flatten();
            if let Some((t, _)) = &auftrag {
                l.laufend.insert(t.id.clone());
            }
            auftrag
        };
        let Some((titel, eilig)) = auftrag else {
            // Eine Änderung weckt; sonst später nach Strom und Server sehen.
            if !ruhen(g, NACHSEHEN, |l| l.nr != stand) {
                return;
            }
            continue;
        };
        umfeld.rang(eilig || am_netz);
        let beginn = Instant::now();
        let ergebnis = catch_unwind(AssertUnwindSafe(|| oeffner.oeffnen(&titel, false)))
            .unwrap_or_else(|_| Err(Fehler::Unlesbar("Das Öffnen ist gescheitert.".into())));
        let antwort = beginn.elapsed();
        let ergebnis = ergebnis.and_then(|(strom, format)| {
            analysieren(strom, &format, &|_| {
                let l = sperren(&g.lage);
                // Dringenderes geht vor, wenn kein Faden mehr frei ist; das Angefangene
                // kommt später noch einmal.
                let verdraengt = l.laufend.len() >= faeden
                    && l.eilig()
                        .is_some_and(|x| !eilig || l.sofort.first().is_some_and(|s| s.id == x.id));
                !l.ende && !verdraengt && (eilig || l.an)
            })
        });
        let fern = titel.quelle() != Some(QuellenArt::Ordner);
        let mut pause = Duration::ZERO;
        match ergebnis {
            Ok(analyse) => {
                aussetzen = AUSSETZEN.0;
                umfeld.speichern(&titel.id, &analyse);
                let mut l = sperren(&g.lage);
                l.laufend.remove(&titel.id);
                l.erledigt.insert(titel.id.clone());
                l.ergebnisse.push((titel.id.clone(), analyse));
                if fern && !eilig && !am_netz {
                    // Träge Antwort oder ein zäher Download.
                    pause = if antwort > TRAEGE || beginn.elapsed() > ZAEH {
                        SCHONEN
                    } else {
                        Duration::from_millis(500)
                    };
                }
            }
            // Frei melden und wieder einreihen in einem Zug, sonst ginge er verloren.
            Err(Fehler::Abgebrochen) => {
                let mut l = sperren(&g.lage);
                l.laufend.remove(&titel.id);
                if !eilig {
                    l.bibliothek.push_front(titel);
                }
            }
            Err(Fehler::NichtErreichbar(_)) if fern => {
                let mut l = sperren(&g.lage);
                l.laufend.remove(&titel.id);
                l.bibliothek.push_back(titel);
                drop(l);
                pause = aussetzen;
                aussetzen = (aussetzen * 2).min(AUSSETZEN.1);
            }
            Err(_) => {
                let mut l = sperren(&g.lage);
                l.laufend.remove(&titel.id);
                l.gescheitert.insert(titel.id.clone());
            }
        }
        if !pause.is_zero() {
            // Ein neuer laufender Titel wartet nicht auf die Schonzeit.
            let vorn = sperren(&g.lage).sofort.first().map(|t| t.id.clone());
            if !ruhen(g, pause, |l| l.sofort.first().map(|t| t.id.clone()) != vorn) {
                return;
            }
        }
    }
}

/// Aus der Ausgabe von `pmset -g batt`: am Netzteil und nicht im Stromsparmodus?
pub fn am_netzteil(pmset: &str, stromsparen: bool) -> bool {
    !stromsparen && !pmset.contains("Battery Power")
}

/// Aus derselben Ausgabe: Darf die ganze Mediathek drankommen? Am Netzteil immer, am Akku
/// nur über 50 % und nie im Stromsparmodus.
pub fn strom_erlaubt(pmset: &str, stromsparen: bool) -> bool {
    if stromsparen {
        return false;
    }
    if !pmset.contains("Battery Power") {
        return true;
    }
    pmset
        .split(['\t', ' ', ';'])
        .find_map(|w| w.strip_suffix('%')?.parse::<u32>().ok())
        .is_some_and(|p| p > 50)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::atomic::{AtomicBool, Ordering};

    use djqwen_modell::Tonstrom;

    use super::*;

    fn wav() -> Vec<u8> {
        let n = 3 * 8000u32;
        let mut w = b"RIFF".to_vec();
        w.extend((36 + 2 * n).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(8_000u32.to_le_bytes());
        w.extend(16_000u32.to_le_bytes());
        w.extend(2u16.to_le_bytes());
        w.extend(16u16.to_le_bytes());
        w.extend(b"data");
        w.extend((2 * n).to_le_bytes());
        for i in 0..n {
            w.extend((((i % 100) as i16) * 100).to_le_bytes());
        }
        w
    }

    #[derive(Default)]
    struct Probe {
        reihenfolge: Mutex<Vec<String>>,
        gespeichert: Mutex<Vec<String>>,
        gesperrt: AtomicBool,
    }

    impl Oeffner for Probe {
        fn oeffnen(&self, t: &Titel, _: bool) -> Result<(Box<dyn Tonstrom>, String), Fehler> {
            sperren(&self.reihenfolge).push(t.id.to_string());
            if t.id.ends_with("kaputt") {
                return Err(Fehler::NichtGefunden);
            }
            Ok((Box::new(Cursor::new(wav())), "wav".into()))
        }
    }

    impl Umfeld for Probe {
        fn bibliothek_erlaubt(&self) -> bool {
            !self.gesperrt.load(Ordering::Relaxed)
        }

        fn speichern(&self, id: &str, _: &Analyse) {
            sperren(&self.gespeichert).push(id.to_owned());
        }
    }

    fn titel(id: &str) -> Arc<Titel> {
        Arc::new(Titel {
            id: format!("ordner:{id}").into(),
            ..Titel::default()
        })
    }

    fn warten(f: impl Fn() -> bool) {
        let ende = Instant::now() + Duration::from_secs(20);
        while !f() {
            assert!(Instant::now() < ende);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn erst_das_laufende_dann_die_mediathek() {
        let probe = Arc::new(Probe::default());
        probe.gesperrt.store(true, Ordering::Relaxed);
        let d = Analysedienst::neu(probe.clone(), probe.clone());
        let alle: Vec<_> = ["a", "b", "kaputt", "c"].into_iter().map(titel).collect();
        d.bestand(&alle, HashSet::from([alle[0].id.clone()]));
        d.vorrang(vec![alle[3].clone()], vec![alle[0].clone()]);
        warten(|| d.stand().fertig == 2);
        std::thread::sleep(Duration::from_millis(100));
        // Am Akku: nur das Eilige.
        assert_eq!(*sperren(&probe.reihenfolge), ["ordner:c"]);
        assert_eq!(d.stand().gesamt, 4);
        probe.gesperrt.store(false, Ordering::Relaxed);
        d.anhalten(true);
        d.anhalten(false);
        warten(|| d.stand().fertig == 3 && !d.stand().arbeitet);
        assert_eq!(*sperren(&probe.gespeichert), ["ordner:c", "ordner:b"]);
        let e = d.ergebnisse();
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].1.fassung, ANALYSE_FASSUNG);
        assert!(d.ergebnisse().is_empty());
    }

    #[test]
    fn angehalten_ruht_die_mediathek() {
        let probe = Arc::new(Probe::default());
        let d = Analysedienst::neu(probe.clone(), probe.clone());
        d.anhalten(true);
        d.bestand(&[titel("a")], HashSet::new());
        std::thread::sleep(Duration::from_millis(150));
        assert!(sperren(&probe.reihenfolge).is_empty());
        d.anhalten(false);
        warten(|| d.stand().fertig == 1);
    }

    #[test]
    fn am_netzteil_zwei_nebeneinander() {
        #[derive(Default)]
        struct Beide(Mutex<usize>, Condvar);
        impl Oeffner for Beide {
            fn oeffnen(&self, _: &Titel, _: bool) -> Result<(Box<dyn Tonstrom>, String), Fehler> {
                // Kehrt erst zurück, wenn beide Titel gleichzeitig offen sind.
                let mut n = sperren(&self.0);
                *n += 1;
                self.1.notify_all();
                let (n, zeit) = self
                    .1
                    .wait_timeout_while(n, Duration::from_secs(10), |n| *n < 2)
                    .unwrap();
                drop(n);
                assert!(!zeit.timed_out());
                Ok((Box::new(Cursor::new(wav())), "wav".into()))
            }
        }
        impl Umfeld for Beide {
            fn am_netz(&self) -> bool {
                true
            }
            fn speichern(&self, _: &str, _: &Analyse) {}
        }
        let beide = Arc::new(Beide::default());
        let d = Analysedienst::neu(beide.clone(), beide.clone());
        d.bestand(&[titel("a"), titel("b")], HashSet::new());
        warten(|| d.stand().fertig == 2);
        assert!(am_netzteil("Now drawing from 'AC Power'", false));
        assert!(!am_netzteil("Now drawing from 'Battery Power'", false));
    }

    #[test]
    fn strom_und_akku() {
        let netz = "Now drawing from 'AC Power'\n -InternalBattery-0\t20%; charging;";
        let voll =
            "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t83%; discharging;";
        let leer =
            "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t30%; discharging;";
        assert!(strom_erlaubt(netz, false));
        assert!(strom_erlaubt(voll, false));
        assert!(!strom_erlaubt(leer, false));
        assert!(!strom_erlaubt(netz, true));
        assert!(!strom_erlaubt("Now drawing from 'Battery Power'", false));
        // Rechner ohne Akku.
        assert!(strom_erlaubt("", false));
    }
}

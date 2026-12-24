//! Kleiner Auftragsdienst: Arbeit läuft auf eigenen Threads, das Ergebnis holt sich der
//! Hauptthread mit [`Dienst::einsammeln`] und verarbeitet es dort.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use super::protokoll::abfangen;

/// Wofür ein Auftrag gedacht ist; jede Spur hat eigene Threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spur {
    /// Abgleich und Anmeldung: eines nach dem anderen.
    Abgleich,
    /// Cover: das zuletzt Angeforderte zuerst, Überholtes fällt weg.
    Bild,
    /// Liedtexte und anderes, das auf das Netz warten darf.
    Neben,
    /// Speichern, streng nacheinander: der letzte Stand gewinnt.
    Schreiben,
    /// Liste füllen, Wünsche und KI: soll nicht hinter Liedtexten warten.
    Dj,
}

const SPUREN: [(Spur, usize); 5] = [
    (Spur::Abgleich, 1),
    (Spur::Bild, 3),
    (Spur::Neben, 2),
    (Spur::Schreiben, 1),
    (Spur::Dj, 2),
];
/// So viele Bilder warten höchstens; ältere Wünsche sind beim Rollen längst vorbei.
const BILDER_WARTEND: usize = 160;

type Wert = Box<dyn Any + Send>;
type Arbeit = Box<dyn FnOnce() -> Wert + Send>;
type Danach = Box<dyn FnOnce(Option<Wert>)>;

fn sperren<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct Reihe {
    offen: Mutex<VecDeque<(u64, Arbeit)>>,
    glocke: Condvar,
    ende: AtomicBool,
}

struct Ausgang {
    fertig: Mutex<Vec<(u64, Option<Wert>)>>,
    wecker: Box<dyn Fn() + Send + Sync>,
}

impl Ausgang {
    fn melden(&self, nummer: u64, wert: Option<Wert>) {
        let erste = {
            let mut f = sperren(&self.fertig);
            f.push((nummer, wert));
            f.len() == 1
        };
        if erste {
            (self.wecker)();
        }
    }
}

pub struct Dienst {
    reihen: [Arc<Reihe>; 5],
    ausgang: Arc<Ausgang>,
    wartend: RefCell<HashMap<u64, Danach>>,
    nummer: Cell<u64>,
}

impl Dienst {
    /// `wecker` wird aus einem Arbeitsthread gerufen, sobald Ergebnisse bereitliegen.
    pub fn neu(wecker: impl Fn() + Send + Sync + 'static) -> Self {
        let ausgang = Arc::new(Ausgang {
            fertig: Mutex::default(),
            wecker: Box::new(wecker),
        });
        let reihen = SPUREN.map(|(spur, threads)| {
            let reihe = Arc::new(Reihe::default());
            for i in 0..threads {
                let (reihe, ausgang) = (reihe.clone(), ausgang.clone());
                let name = format!("djqwen-{spur:?}-{i}");
                // Ohne Thread bleiben die Aufträge liegen; die Oberfläche läuft weiter.
                let _ = std::thread::Builder::new()
                    .name(name)
                    .spawn(move || arbeiten(&reihe, &ausgang, spur == Spur::Bild));
            }
            reihe
        });
        Self {
            reihen,
            ausgang,
            wartend: RefCell::default(),
            nummer: Cell::new(0),
        }
    }

    /// `arbeit` läuft im Hintergrund, `danach` beim nächsten Einsammeln. `None` heißt:
    /// verworfen oder gescheitert.
    pub fn auftrag<R: Send + 'static>(
        &self,
        spur: Spur,
        arbeit: impl FnOnce() -> R + Send + 'static,
        danach: impl FnOnce(Option<R>) + 'static,
    ) {
        let n = self.nummer.get();
        self.nummer.set(n + 1);
        self.wartend.borrow_mut().insert(
            n,
            Box::new(move |w: Option<Wert>| {
                danach(w.and_then(|w| w.downcast::<R>().ok()).map(|w| *w));
            }),
        );
        let reihe = &self.reihen[spur as usize];
        let verworfen = {
            let mut offen = sperren(&reihe.offen);
            offen.push_back((n, Box::new(move || Box::new(arbeit()) as Wert)));
            (spur == Spur::Bild && offen.len() > BILDER_WARTEND)
                .then(|| offen.pop_front())
                .flatten()
        };
        reihe.glocke.notify_one();
        if let Some((alt, _)) = verworfen {
            self.ausgang.melden(alt, None);
        }
    }

    /// Auf dem Hauptthread: alle fertigen Ergebnisse verarbeiten.
    pub fn einsammeln(&self) -> usize {
        let fertig = std::mem::take(&mut *sperren(&self.ausgang.fertig));
        let n = fertig.len();
        for (nummer, wert) in fertig {
            let danach = self.wartend.borrow_mut().remove(&nummer);
            if let Some(f) = danach {
                // Eine Panik hier darf die übrigen Ergebnisse nicht mitnehmen.
                abfangen("Auftrag", || f(wert));
            }
        }
        n
    }

    /// Noch nicht verarbeitete Aufträge.
    pub fn offen(&self) -> usize {
        self.wartend.borrow().len()
    }
}

impl Drop for Dienst {
    fn drop(&mut self) {
        // Nicht warten: ein Netzaufruf darf das Beenden nicht aufhalten.
        for r in &self.reihen {
            r.ende.store(true, Ordering::Relaxed);
            r.glocke.notify_all();
        }
    }
}

fn arbeiten(reihe: &Reihe, ausgang: &Ausgang, neueste_zuerst: bool) {
    loop {
        let (n, arbeit) = {
            let mut offen = sperren(&reihe.offen);
            loop {
                if reihe.ende.load(Ordering::Relaxed) {
                    return;
                }
                let naechstes = if neueste_zuerst {
                    offen.pop_back()
                } else {
                    offen.pop_front()
                };
                if let Some(a) = naechstes {
                    break a;
                }
                offen = reihe
                    .glocke
                    .wait(offen)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        };
        ausgang.melden(n, catch_unwind(AssertUnwindSafe(arbeit)).ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn abwarten(d: &Dienst) {
        let beginn = Instant::now();
        while d.offen() > 0 && beginn.elapsed() < Duration::from_secs(20) {
            d.einsammeln();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn ergebnis_kommt_auf_dem_aufrufenden_thread_an() {
        let (tx, rx) = mpsc::channel();
        let d = Dienst::neu(move || {
            let _ = tx.send(());
        });
        let haupt = std::thread::current().id();
        let summe = Rc::new(Cell::new(0));
        for i in 1..=10 {
            let s = summe.clone();
            d.auftrag(
                Spur::Neben,
                move || (i, std::thread::current().id() != haupt),
                move |w| {
                    let (i, anderswo) = w.unwrap();
                    assert!(anderswo);
                    s.set(s.get() + i);
                },
            );
        }
        abwarten(&d);
        assert_eq!(summe.get(), 55);
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn panik_und_ueberlauf_melden_sich_als_leer() {
        let d = Dienst::neu(|| {});
        let leer = Rc::new(Cell::new(0));
        let l = leer.clone();
        d.auftrag(
            Spur::Neben,
            || panic!("absichtlich"),
            move |w: Option<()>| l.set(u32::from(w.is_none())),
        );
        abwarten(&d);
        assert_eq!(leer.get(), 1);
        // Die Bildspur verstopfen: die ältesten Wünsche fallen weg, keiner bleibt hängen.
        let (tor, zu) = mpsc::channel::<()>();
        let zu = Arc::new(Mutex::new(zu));
        let weg = Rc::new(Cell::new(0));
        for _ in 0..BILDER_WARTEND + 40 {
            let (zu, weg) = (zu.clone(), weg.clone());
            d.auftrag(
                Spur::Bild,
                move || {
                    let _ = sperren(&zu).recv_timeout(Duration::from_millis(500));
                },
                move |w| {
                    if w.is_none() {
                        weg.set(weg.get() + 1);
                    }
                },
            );
        }
        drop(tor);
        abwarten(&d);
        assert_eq!(d.offen(), 0);
        assert!(weg.get() >= 30, "{}", weg.get());
    }
}

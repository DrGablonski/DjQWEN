//! Ein Deck: Dekodier-Faden mit Vorauslauf und der gemeinsame Puffer, aus dem der
//! Mischfaden liest. Alle Stellen sind Rahmen in der Rate der Ausgabe.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use djqwen_modell::Tonstrom;
use ebur128::{EbuR128, Mode};

use crate::dekoder::{Dekoder, Rahmen};
use crate::sperren;
use crate::umrechner::Umrechner;

/// Vorauslauf je Deck in Sekunden.
const VORAUS: u64 = 20;
/// So viel bereits Gespieltes bleibt liegen (kurze Sprünge, Gerätewechsel).
const ZURUECK: u64 = 4;
/// So lange wird die Lautheit geschätzt, wenn sie unbekannt ist.
const SCHAETZEN: u64 = 20;

#[derive(Default)]
struct Puffer {
    rate: u32,
    /// Stelle des ersten Rahmens in `daten`.
    anfang: u64,
    daten: VecDeque<Rahmen>,
    /// Gesamtlänge, sobald das Ende dekodiert ist.
    ende: Option<u64>,
    /// Länge laut Dateikopf in Sekunden.
    laenge: Option<f64>,
    fehler: Option<String>,
    /// Die Quelle ist gescheitert (bleibt auch nach dem Abholen des Fehlers).
    kaputt: bool,
    /// Lesefehler mitten im Stück: Das Gepufferte endet früher als der Titel.
    abgerissen: bool,
    auftrag: Option<(u64, u32)>,
    epoche: u32,
    lese: u64,
    halten_ab: Option<u64>,
    lufs: Option<f64>,
    tot: bool,
}

impl Puffer {
    fn bis(&self) -> u64 {
        self.anfang + self.daten.len() as u64
    }
}

struct Teilen {
    puffer: Mutex<Puffer>,
    weck: Condvar,
}

/// Mischfaden-Seite eines Decks. Beim Fallenlassen endet der Dekodier-Faden.
pub(crate) struct Deck {
    t: Arc<Teilen>,
}

impl Deck {
    pub fn neu(
        strom: Box<dyn Tonstrom>,
        format: String,
        rate: u32,
        ab: u64,
        lufs_schaetzen: bool,
    ) -> Deck {
        let t = Arc::new(Teilen {
            puffer: Mutex::new(Puffer {
                rate,
                anfang: ab,
                lese: ab,
                auftrag: Some((ab, rate)),
                ..Puffer::default()
            }),
            weck: Condvar::new(),
        });
        let fuer_faden = t.clone();
        let faden = std::thread::Builder::new()
            .name("djqwen-deck".into())
            .spawn(move || {
                let t = fuer_faden;
                let ergebnis = catch_unwind(AssertUnwindSafe(|| {
                    fuellen(&t, strom, &format, lufs_schaetzen);
                }));
                if ergebnis.is_err() {
                    scheitern(&t, "Der Dekoder ist an dieser Datei abgestürzt.".into());
                }
            });
        if faden.is_err() {
            scheitern(&t, "Kein Faden zum Dekodieren.".into());
        }
        Deck { t }
    }

    /// Liest ab `von`; fehlende Stellen bleiben still.
    pub fn lesen(&self, von: i64, ziel: &mut [Rahmen]) {
        ziel.fill([0.0; 2]);
        let p = sperren(&self.t.puffer);
        let start = von.max(p.anfang as i64);
        let ende = (von + ziel.len() as i64).min(p.bis() as i64);
        if ende <= start {
            return;
        }
        let ab = (start as u64 - p.anfang) as usize;
        let n = (ende - start) as usize;
        let versatz = (start - von) as usize;
        let (a, b) = p.daten.as_slices();
        let ziel = &mut ziel[versatz..versatz + n];
        if ab < a.len() {
            let k = (a.len() - ab).min(n);
            ziel[..k].copy_from_slice(&a[ab..ab + k]);
            ziel[k..].copy_from_slice(&b[..n - k]);
        } else {
            let ab = ab - a.len();
            ziel.copy_from_slice(&b[ab..ab + n]);
        }
    }

    /// Bis hierher ist gepuffert; `true`, wenn danach nichts mehr kommt.
    pub fn stand(&self) -> (u64, bool) {
        let p = sperren(&self.t.puffer);
        (p.bis(), p.ende.is_some())
    }

    pub fn ende(&self) -> Option<u64> {
        sperren(&self.t.puffer).ende
    }

    pub fn abgerissen(&self) -> bool {
        sperren(&self.t.puffer).abgerissen
    }

    pub fn laenge(&self) -> Option<f64> {
        sperren(&self.t.puffer).laenge
    }

    pub fn lufs(&self) -> Option<f64> {
        sperren(&self.t.puffer).lufs
    }

    /// Ist ab `von` genug da (oder kommt nichts mehr)?
    pub fn bereit(&self, von: u64, n: u64) -> bool {
        let p = sperren(&self.t.puffer);
        p.auftrag.is_none() && (p.ende.is_some() || (p.anfang <= von && p.bis() >= von + n))
    }

    /// Nicht länger auf die Quelle warten: Was da ist, ist alles.
    pub fn aufgeben(&self) {
        let mut p = sperren(&self.t.puffer);
        p.ende = Some(p.bis());
        p.auftrag = None;
        p.epoche += 1;
    }

    /// Gescheitert, ohne bis `stelle` etwas geliefert zu haben?
    pub fn unbrauchbar(&self, stelle: f64) -> bool {
        let p = sperren(&self.t.puffer);
        p.kaputt && p.bis() as f64 <= stelle
    }

    /// Fehler einmalig abholen.
    pub fn fehler(&self) -> Option<String> {
        sperren(&self.t.puffer).fehler.take()
    }

    /// Meldet die Lesestelle, damit der Dekoder nachfüllt und Altes verwirft.
    pub fn gelesen_bis(&self, stelle: u64, halten_ab: Option<u64>) {
        let mut p = sperren(&self.t.puffer);
        p.lese = stelle;
        p.halten_ab = halten_ab;
    }

    /// Ab `ziel` weiterlesen; was schon gepuffert ist, bleibt.
    pub fn springen(&self, ziel: u64) {
        let mut p = sperren(&self.t.puffer);
        p.lese = ziel;
        let drin = p.auftrag.is_none() && ziel >= p.anfang && ziel < p.bis();
        if !drin {
            neu_anfangen(&mut p, ziel);
        }
        drop(p);
        self.t.weck.notify_all();
    }

    /// Die Ausgabe läuft jetzt mit `rate`; ab `ziel` (in der neuen Rate) neu dekodieren.
    pub fn neue_rate(&self, rate: u32, ziel: u64) {
        let mut p = sperren(&self.t.puffer);
        p.rate = rate;
        p.lese = ziel;
        neu_anfangen(&mut p, ziel);
        drop(p);
        self.t.weck.notify_all();
    }
}

fn neu_anfangen(p: &mut Puffer, ziel: u64) {
    p.daten.clear();
    p.anfang = ziel;
    p.epoche += 1;
    if p.kaputt {
        // Den Dekodier-Faden gibt es nicht mehr.
        p.ende = Some(ziel);
        return;
    }
    // Neuer Versuch ab hier.
    p.ende = None;
    p.abgerissen = false;
    p.fehler = None;
    p.auftrag = Some((ziel, p.rate));
}

impl Drop for Deck {
    fn drop(&mut self) {
        let mut p = sperren(&self.t.puffer);
        p.tot = true;
        p.daten = VecDeque::new();
        drop(p);
        self.t.weck.notify_all();
    }
}

fn scheitern(t: &Teilen, text: String) {
    let mut p = sperren(&t.puffer);
    p.fehler = Some(text);
    p.kaputt = true;
    p.ende = Some(p.bis());
    p.auftrag = None;
}

/// Zustand des Dekodier-Fadens nach einem Auftrag.
struct Lauf {
    umrechner: Umrechner,
    /// Stelle des nächsten umgerechneten Rahmens (Ausgaberate).
    stelle: u64,
    ziel: u64,
    epoche: u32,
    /// Erstes Paket nach dem Ansetzen: Erst dort steht die genaue Quellstelle fest.
    quelle_offen: bool,
    rate: u32,
}

fn groesster_teiler(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        groesster_teiler(b, a % b)
    }
}

fn fuellen(t: &Teilen, strom: Box<dyn Tonstrom>, format: &str, lufs_schaetzen: bool) {
    let mut dekoder = match Dekoder::oeffnen(strom, format) {
        Ok(d) => d,
        Err(e) => return scheitern(t, e.to_string()),
    };
    sperren(&t.puffer).laenge = dekoder.gesamt.map(|n| n as f64 / f64::from(dekoder.rate));
    let mut lautheit = None;
    let mut gemessen = 0u64;
    let mut naechste_meldung = 0u64;
    let mut lauf: Option<Lauf> = None;
    let mut benutzt = false;
    let (mut roh, mut fertig) = (Vec::new(), Vec::new());
    loop {
        let auftrag;
        {
            let mut p = sperren(&t.puffer);
            if p.tot {
                return;
            }
            auftrag = p.auftrag.take().map(|a| (a, p.epoche));
            if auftrag.is_none() {
                let rate = u64::from(p.rate);
                let halten = p
                    .lese
                    .saturating_sub(ZURUECK * rate)
                    .min(p.halten_ab.unwrap_or(u64::MAX));
                let weg = (halten.saturating_sub(p.anfang) as usize).min(p.daten.len());
                p.daten.drain(..weg);
                p.anfang += weg as u64;
                if p.ende.is_some() || p.bis() >= p.lese + VORAUS * rate {
                    drop(
                        t.weck
                            .wait_timeout(p, Duration::from_millis(20))
                            .unwrap_or_else(|e| e.into_inner()),
                    );
                    continue;
                }
            }
        }
        if let Some(((ziel, rate), epoche)) = auftrag {
            // Auf eine Stelle ansetzen, an der Quell- und Zielraster zusammenfallen.
            let teiler = groesster_teiler(u64::from(dekoder.rate), u64::from(rate));
            let (schritt_ein, schritt_aus) =
                (u64::from(dekoder.rate) / teiler, u64::from(rate) / teiler);
            let schritte = (ziel / schritt_aus).saturating_sub(2048 / schritt_ein + 1);
            let quelle = schritte * schritt_ein;
            if (benutzt || quelle > 0)
                && let Err(e) = dekoder.springen(quelle)
            {
                // Hinter dem Ende gesucht: kein Fehler, nur nichts mehr zu spielen.
                let mut p = sperren(&t.puffer);
                if dekoder.gesamt.is_some_and(|n| quelle >= n) {
                    p.ende = Some(ziel);
                    continue;
                }
                drop(p);
                return scheitern(t, e.to_string());
            }
            let umrechner = match Umrechner::neu(dekoder.rate, rate) {
                Ok(u) => u,
                Err(e) => return scheitern(t, e),
            };
            benutzt = true;
            lauf = Some(Lauf {
                umrechner,
                stelle: schritte * schritt_aus,
                ziel,
                epoche,
                quelle_offen: true,
                rate,
            });
        }
        let Some(l) = lauf.as_mut() else { continue };
        roh.clear();
        fertig.clear();
        let am_ende = match dekoder.lesen(&mut roh) {
            Ok(Some(erste)) => {
                if l.quelle_offen {
                    l.quelle_offen = false;
                    l.stelle =
                        (u128::from(erste) * u128::from(l.rate) / u128::from(dekoder.rate)) as u64;
                }
                l.umrechner.schieben(&roh, &mut fertig);
                false
            }
            Ok(None) => {
                l.umrechner.abschliessen(&mut fertig);
                true
            }
            Err(e) => {
                let mut p = sperren(&t.puffer);
                p.fehler = Some(e.to_string());
                p.abgerissen = true;
                true
            }
        };
        if lufs_schaetzen && gemessen < SCHAETZEN * u64::from(dekoder.rate) && !roh.is_empty() {
            if lautheit.is_none() {
                lautheit = EbuR128::new(2, dekoder.rate, Mode::I).ok();
            }
            if let Some(e) = &mut lautheit
                && e.add_frames_f32(roh.as_flattened()).is_ok()
            {
                gemessen += roh.len() as u64;
                if gemessen >= naechste_meldung + u64::from(dekoder.rate) {
                    naechste_meldung = gemessen;
                    if let Ok(wert) = e.loudness_global()
                        && wert.is_finite()
                    {
                        sperren(&t.puffer).lufs = Some(wert);
                    }
                }
            }
        }
        let mut p = sperren(&t.puffer);
        if p.epoche != l.epoche {
            continue;
        }
        // Rahmen vor dem Sprungziel fallen weg.
        let weg = (l.ziel.saturating_sub(l.stelle) as usize).min(fertig.len());
        if weg < fertig.len() {
            if p.daten.is_empty() {
                p.anfang = l.stelle + weg as u64;
            }
            p.daten.extend(&fertig[weg..]);
        }
        l.stelle += fertig.len() as u64;
        if am_ende {
            p.ende = Some(p.bis());
        }
    }
}

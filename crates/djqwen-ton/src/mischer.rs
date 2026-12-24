//! Der Mischfaden: führt Befehle aus, mischt die Decks in kleinen Blöcken und füllt den
//! Ringpuffer für den Tonrückruf.

use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djqwen_modell::{Analyse, Kennung};
use rtrb::{Producer, RingBuffer};

use crate::ausgabe::{Abgriff, Geraetezugang, Pruefgeraet, Regler, Rueckruf, Strom, Stumm};
use crate::baender::{self, Baender};
use crate::deck::Deck;
use crate::dekoder::Rahmen;
use crate::klang::{BASSTAUSCH_DB, Bass, Limiter};
use crate::plan::{KURZ, Mischart, Mischplan, fahrplan, verhaeltnis};
use crate::strecker::Strecker;
use crate::umrechner::Umrechner;
use crate::{BALD_SEKUNDEN, Ereignis, Ladung, Stand, sperren};

/// Rahmen je Mischblock.
const BLOCK: usize = 256;
/// So viel liegt fertig gemischt im Ring.
const VORRAT: f64 = 0.06;
/// So viel Puffer muss ein Deck haben, bevor es einsetzt (Sekunden).
const ANLAUF: f64 = 0.3;
/// So viel muss das Ziel haben, bevor eine Mischung beginnt.
const MISCH_VORLAUF: f64 = 1.0;
/// So schnell blendet ein Deck weg, dem die Daten ausgehen (Sekunden).
const ENTKNACKEN: f64 = 0.005;
/// So lange läuft der alte Titel weiter, während der neue noch lädt.
const LADEZEIT: Duration = Duration::from_millis(400);
/// So lange darf eine Quelle gar nichts liefern.
const GEDULD: Duration = Duration::from_secs(45);
/// So kurz wird eine Mischung beendet, deren Ziel `spielen` verlangt (Sekunden).
const ABSCHLIESSEN: f64 = 0.3;
/// Reißt die Quelle ab, wird spätestens so lange vor dem letzten Gepufferten gemischt.
const NOTMISCHUNG: f64 = 4.0;
/// So schnell verschwindet, was `spielen` ablöst (Sekunden).
const ABLOESEN: f64 = 0.04;
const KEINE_DATEN: &str = "Die Quelle liefert keine Daten mehr.";
const ZIEL_LUFS: f64 = -14.0;
const HOECHSTE_ANHEBUNG_DB: f64 = 8.0;
/// Absenkung der Musik unter Ansagen (-10 dB).
const UNTER_ANSAGE: f32 = 0.316;

pub(crate) enum Befehl {
    Spielen(Box<Ladung>),
    Vorbereiten(Box<Ladung>),
    Verwerfen,
    Mischen(Mischplan),
    Abbrechen,
    Pause(bool),
    Springen(f64),
    Ansage(Vec<f32>, u32),
    Angleichen(bool),
    Geduld(Duration),
    Ende,
}

pub(crate) enum Zugang {
    Geraet,
    Stumm {
        tempo: f64,
        geraet: Pruefgeraet,
        abgriff: Option<Arc<Mutex<Abgriff>>>,
    },
}

/// Wo ein Deck zu Beginn eines Blocks stand.
#[derive(Clone, Copy)]
struct Ort {
    nr: u64,
    pos: f64,
    tempo: f64,
}

/// Verbindet Stellen im Ring mit Stellen in den Titeln.
struct Marke {
    ab: u64,
    bis: u64,
    orte: [Option<Ort>; 2],
    mischung: Option<f64>,
    mix_t: f64,
    baender: [f32; baender::ANZAHL],
}

#[derive(Default)]
pub(crate) struct Lage {
    pub stand: Stand,
    rate: f64,
    nummern: [u64; 2],
    marken: VecDeque<Marke>,
}

#[derive(Default)]
pub(crate) struct Geteilt {
    pub regler: Arc<Regler>,
    pub lage: Mutex<Lage>,
}

impl Geteilt {
    /// Stand zum gerade Hörbaren.
    pub fn stand(&self) -> Stand {
        let mut lage = sperren(&self.lage);
        let mut s = lage.stand.clone();
        let r = &self.regler;
        s.pegel = [0, 1].map(|i| {
            if s.spielt {
                f32::from_bits(r.pegel[i].load(Ordering::Relaxed))
            } else {
                0.0
            }
        });
        let rate = lage.rate;
        if rate <= 0.0 || s.geraet.is_err() {
            return s;
        }
        let mut x = r.gelesen.load(Ordering::Acquire) as f64;
        if s.spielt {
            // Zwischen zwei Rückrufen weiterzählen, sonst ruckelt die Anzeige.
            let seit = (r.beginn.elapsed().as_nanos() as u64)
                .saturating_sub(r.gelesen_um.load(Ordering::Relaxed));
            x += (seit as f64 * 1e-9).min(0.01) * rate;
        }
        x -= r.latenz.load(Ordering::Relaxed) as f64 * 1e-9 * rate;
        x = x.max(r.verwerfen_bis.load(Ordering::Acquire) as f64);
        while lage.marken.len() > 1 && lage.marken[0].bis as f64 <= x {
            lage.marken.pop_front();
        }
        let pause = r.pause.load(Ordering::Relaxed);
        if !pause && lage.marken.back().is_some_and(|m| x < m.bis as f64) {
            // Das Messfenster liegt mittig um das Hörbare; so weit ist schon gemischt.
            let mitte = x + (baender::fenster_laenge(rate) / 2) as f64;
            let marke = lage.marken.iter().find(|m| mitte < m.bis as f64);
            if let Some(m) = marke.or(lage.marken.back()) {
                s.baender = m.baender;
            }
        }
        let Some(m) = lage.marken.front() else {
            return s;
        };
        let weit = (x - m.ab as f64).clamp(0.0, (m.bis - m.ab) as f64);
        let ort = |nr: u64| m.orte.iter().flatten().find(|o| o.nr == nr);
        if let Some(o) = ort(lage.nummern[0]) {
            s.position = ((o.pos + o.tempo * weit) / rate).max(0.0);
            s.tempo = o.tempo;
        }
        if let Some(o) = ort(lage.nummern[1]) {
            s.naechste_position = ((o.pos + o.tempo * weit) / rate).max(0.0);
        }
        s
    }
}

/// Tempoverlauf eines Decks: in `d` Rahmen linear von `r0` auf `r1` oder entlang von
/// Stützstellen (Rahmen seit Beginn, zurückgelegter Weg); danach gilt `r1`.
#[derive(Clone)]
struct Fahrt {
    n: f64,
    p0: f64,
    r0: f64,
    r1: f64,
    d: f64,
    weg: Option<Arc<[(f64, f64)]>>,
}

impl Fahrt {
    fn ort(&self, n: f64) -> f64 {
        if let Some(w) = &self.weg {
            let (ende, weit) = w[w.len() - 1];
            return self.p0
                + if n >= ende {
                    weit + self.r1 * (n - ende)
                } else {
                    let i = w.partition_point(|s| s.0 <= n).clamp(1, w.len() - 1);
                    let ((n0, q0), (n1, q1)) = (w[i - 1], w[i]);
                    q0 + (q1 - q0) * (n - n0) / (n1 - n0)
                };
        }
        let m = n.min(self.d);
        let im_verlauf = self.p0 + self.r0 * m + (self.r1 - self.r0) * m * m / (2.0 * self.d);
        im_verlauf + self.r1 * (n - self.d).max(0.0)
    }

    fn tempo(&self) -> f64 {
        if let Some(w) = &self.weg {
            if self.n >= w[w.len() - 1].0 {
                return self.r1;
            }
            let i = w.partition_point(|s| s.0 <= self.n).clamp(1, w.len() - 1);
            let ((n0, q0), (n1, q1)) = (w[i - 1], w[i]);
            return (q1 - q0) / (n1 - n0);
        }
        self.r0 + (self.r1 - self.r0) * (self.n / self.d).min(1.0)
    }
}

/// Ein Deck im Mischer. Stellen sind Rahmen in der Ausgaberate.
struct Spur {
    nr: u64,
    kennung: Kennung,
    deck: Deck,
    analyse: Option<Arc<Analyse>>,
    dauer: f64,
    lufs: Option<f64>,
    rate: f64,
    pos: f64,
    fahrt: Option<Fahrt>,
    strecker: Option<Strecker>,
    vorrat: VecDeque<Rahmen>,
    stueck: Vec<Rahmen>,
    bass: Bass,
    verstaerkung: Option<f32>,
    /// Ein- oder Ausblenden: Faktor und Änderung je Rahmen.
    huelle: f32,
    huelle_je: f32,
    /// Unter 1, solange Daten fehlen.
    versorgt: f32,
    bald_gemeldet: bool,
    hungert_seit: Option<Instant>,
    /// Ab hier darf der Puffer nichts verwerfen (Ziel einer Mischung).
    halten: Option<u64>,
    /// Von `spielen` während einer Mischung: Sie läuft weiter, bis Daten da sind.
    nur_mit_daten: bool,
    /// Beim Ablösen aus einer Mischung mitgenommen, damit Klang und Pegel nicht springen.
    bass_db: f32,
    echo: Option<(Echo, f64, f64)>,
}

impl Spur {
    fn neu(nr: u64, l: Ladung, rate: u32) -> Spur {
        let hz = f64::from(rate);
        let ab = if l.ab.is_finite() { l.ab.max(0.0) } else { 0.0 };
        let pos = (ab * hz).round();
        let lufs = l.lufs.filter(|x| x.is_finite()).or_else(|| {
            l.analyse
                .as_ref()
                .map(|a| a.lufs)
                .filter(|&x| x > -70.0 && x < -0.1)
        });
        let deck = Deck::neu(l.strom, l.format, rate, pos as u64, lufs.is_none());
        Spur {
            nr,
            kennung: l.kennung,
            deck,
            analyse: l.analyse,
            dauer: l.dauer,
            lufs,
            rate: hz,
            pos,
            fahrt: None,
            strecker: None,
            vorrat: VecDeque::new(),
            stueck: Vec::new(),
            bass: Bass::neu(rate),
            verstaerkung: None,
            huelle: 1.0,
            huelle_je: 0.0,
            versorgt: 1.0,
            bald_gemeldet: false,
            hungert_seit: None,
            halten: None,
            nur_mit_daten: false,
            bass_db: 0.0,
            echo: None,
        }
    }

    /// Ist alles Gepufferte gespielt und kommt nichts mehr?
    fn ausgespielt(&self) -> bool {
        self.deck.ende().is_some_and(|e| self.pos >= e as f64 - 1.0)
    }

    fn dauer_sekunden(&self) -> f64 {
        let aus_analyse = self.analyse.as_ref().map_or(0.0, |a| a.dauer);
        if aus_analyse > 0.0 {
            aus_analyse
        } else if self.dauer > 0.0 {
            self.dauer
        } else {
            self.deck
                .ende()
                .map(|e| e as f64 / self.rate)
                .or_else(|| self.deck.laenge())
                .unwrap_or(0.0)
        }
    }

    /// Ende des hörbaren Klangs, soweit bekannt.
    fn klang_ende(&self) -> Option<f64> {
        // Abgerissene Quelle: Der Klang endet mit dem Gepufferten.
        if self.deck.abgerissen() {
            return self.deck.ende().map(|e| e as f64);
        }
        match &self.analyse {
            Some(a) if a.klang_bis > 0.0 => Some(a.klang_bis * self.rate),
            _ => Some(self.dauer_sekunden() * self.rate).filter(|&e| e > 0.0),
        }
    }

    fn klang_anfang(&self) -> f64 {
        self.analyse
            .as_ref()
            .map_or(0.0, |a| a.klang_von.max(0.0) * self.rate)
    }

    fn tempo(&self) -> f64 {
        self.fahrt.as_ref().map_or(1.0, Fahrt::tempo)
    }

    fn bereit(&self, sekunden: f64) -> bool {
        self.deck
            .bereit(self.pos.max(0.0) as u64, (sekunden * self.rate) as u64)
    }

    /// Die Schläge in Rahmen, damit der Strecker sie nicht verschiebt.
    fn schlaege(&self) -> Arc<[f64]> {
        let Some(a) = &self.analyse else {
            return Arc::default();
        };
        if !a.schlaege.is_empty() {
            a.schlaege
                .iter()
                .map(|&t| f64::from(t) * self.rate)
                .collect()
        } else if a.taktfest() {
            let erster = a.zeit((-a.erster_schlag * a.bpm / 60.0).ceil());
            let zahl = ((a.dauer - erster) * a.bpm / 60.0).clamp(0.0, 20_000.0) as usize;
            (0..zahl)
                .map(|k| (erster + k as f64 * 60.0 / a.bpm) * self.rate)
                .collect()
        } else {
            Arc::default()
        }
    }

    /// Beginnt einen Tempoverlauf an der jetzigen Stelle, `n` Rahmen nach dessen Anfang.
    fn fahren(&mut self, n: f64, r0: f64, r1: f64, d: f64) {
        self.verlauf(Fahrt {
            n,
            p0: 0.0,
            r0,
            r1,
            d: d.max(1.0),
            weg: None,
        });
    }

    fn verlauf(&mut self, mut f: Fahrt) {
        f.p0 = self.pos - (f.ort(f.n) - f.p0);
        if self.strecker.is_none() {
            if f.weg.is_none() && (f.r0 - 1.0).abs() < 1e-9 && (f.r1 - 1.0).abs() < 1e-9 {
                self.fahrt = None;
                return;
            }
            self.strecker = Some(Strecker::neu(
                self.rate as u32,
                self.pos.round() as i64,
                self.schlaege(),
            ));
        }
        self.fahrt = Some(f);
    }

    /// Ohne Tempoverlauf an diese Stelle.
    fn setzen(&mut self, pos: f64) {
        self.pos = pos.max(0.0).round();
        self.fahrt = None;
        self.strecker = None;
        self.vorrat.clear();
        self.deck.springen(self.pos as u64);
    }

    /// Strecker an der jetzigen Stelle neu ansetzen (nach Zurückspulen).
    fn neu_ansetzen(&mut self, pos: f64) {
        self.pos = pos.max(0.0);
        self.vorrat.clear();
        if let Some(f) = &mut self.fahrt {
            f.p0 += self.pos - f.ort(f.n);
            let schlaege = self.schlaege();
            self.strecker = Some(Strecker::neu(
                self.rate as u32,
                self.pos.round() as i64,
                schlaege,
            ));
        } else {
            self.strecker = None;
            self.pos = self.pos.round();
        }
    }

    /// Schreibt die nächsten Rahmen. Ohne `zwingen` bleibt das Deck stehen, wenn Daten
    /// fehlen; mit `zwingen` läuft die Zeit weiter (Stille), damit Decks synchron bleiben.
    fn rendern(&mut self, ziel: &mut [Rahmen], zwingen: bool) -> usize {
        let (bis, fertig) = self.deck.stand();
        let start = self.pos;
        // Der Strecker liest voraus.
        let vorgriff = self.strecker.as_ref().map_or(0, |s| 4 * s.schritt_laenge());
        let mut n = 0;
        while n < ziel.len() {
            let Some(strecker) = &mut self.strecker else {
                let p = self.pos.round() as i64;
                let mut k = ziel.len() - n;
                if !zwingen && !fertig {
                    k = k.min((bis as i64 - p).max(0) as usize);
                }
                self.deck.lesen(p, &mut ziel[n..n + k]);
                self.pos = (p + k as i64) as f64;
                n += k;
                break;
            };
            let Some(f) = &mut self.fahrt else {
                self.pos = strecker.fortsetzung() as f64;
                self.strecker = None;
                continue;
            };
            if self.vorrat.is_empty() {
                // Verlauf zu Ende und wieder normal: nahtlos zum direkten Lesen.
                if f.n >= f.d && (f.r1 - 1.0).abs() < 1e-9 {
                    self.fahrt = None;
                    continue;
                }
                let halb = strecker.schritt_laenge() as f64 / 2.0;
                let soll = f.ort(f.n + halb) - halb;
                if !zwingen && !fertig && (bis as i64) < strecker.braucht_bis(soll) {
                    break;
                }
                let deck = &self.deck;
                self.stueck.clear();
                strecker.schritt(soll, |von, z| deck.lesen(von, z), &mut self.stueck);
                self.vorrat.extend(&self.stueck);
            }
            let k = self.vorrat.len().min(ziel.len() - n);
            for (z, r) in ziel[n..n + k].iter_mut().zip(self.vorrat.drain(..k)) {
                *z = r;
            }
            n += k;
            f.n += k as f64;
            self.pos = f.ort(f.n);
        }
        // Auch ein abgerissenes Ende wird weich ausgeblendet.
        let weich = !fertig || self.deck.abgerissen();
        let grenze = weich.then_some(bis as f64 - vorgriff as f64);
        self.entknacken(&mut ziel[..n], start, grenze);
        self.deck.gelesen_bis(self.pos.max(0.0) as u64, self.halten);
        n
    }

    /// Blendet vor dem Ende der dekodierten Daten (`grenze`) aus und danach wieder ein,
    /// damit eine stockende Quelle nicht knackt.
    fn entknacken(&mut self, ziel: &mut [Rahmen], start: f64, grenze: Option<f64>) {
        let je = (1.0 / (ENTKNACKEN * self.rate)) as f32;
        let schritt = (self.pos - start) / ziel.len().max(1) as f64;
        for (i, r) in ziel.iter_mut().enumerate() {
            let da = grenze.map_or(1.0, |g| {
                ((g - start - schritt * i as f64) as f32 * je).clamp(0.0, 1.0)
            });
            self.versorgt = da.min(self.versorgt + je);
            *r = r.map(|x| x * self.versorgt);
        }
    }

    fn lautheit_ziel(&mut self, angleichen: bool) -> f32 {
        if !angleichen {
            return 1.0;
        }
        match self.lufs.or_else(|| self.deck.lufs()) {
            Some(l) => {
                let db = (ZIEL_LUFS - l).clamp(-24.0, HOECHSTE_ANHEBUNG_DB);
                10f64.powf(db / 20.0) as f32
            }
            None => 1.0,
        }
    }

    /// Lautheit und Hülle auf den fertigen Block anwenden, dazu ein Verlauf `von`→`bis`,
    /// und in die Summe geben.
    fn mischen_in(
        &mut self,
        block: &[Rahmen],
        summe: &mut [Rahmen],
        angleichen: bool,
        von: f32,
        bis: f32,
    ) {
        let ziel = self.lautheit_ziel(angleichen);
        let alt = self.verstaerkung.unwrap_or(ziel);
        // Höchstens 6 dB je Sekunde nachführen.
        let grenze = 10f32.powf(0.3 * block.len() as f32 / self.rate as f32);
        let neu = ziel.clamp(alt / grenze, alt * grenze);
        self.verstaerkung = Some(neu);
        let n = block.len() as f32;
        for (i, (s, r)) in summe.iter_mut().zip(block).enumerate() {
            let t = (i + 1) as f32 / n;
            let g = (alt + (neu - alt) * t) * (von + (bis - von) * t) * self.huelle;
            self.huelle = (self.huelle + self.huelle_je).clamp(0.0, 1.0);
            s[0] += r[0] * g;
            s[1] += r[1] * g;
        }
    }

    fn einblenden(&mut self, sekunden: f64) {
        self.huelle = 0.0;
        self.huelle_je = (1.0 / (sekunden * self.rate)) as f32;
    }

    fn ausblenden(&mut self, sekunden: f64) {
        self.huelle_je = -(1.0 / (sekunden * self.rate)) as f32;
    }

    fn rate_wechseln(&mut self, rate: u32) {
        let k = f64::from(rate) / self.rate;
        self.rate = f64::from(rate);
        self.pos = (self.pos * k).floor();
        self.halten = self.halten.map(|h| (h as f64 * k) as u64);
        if let Some(f) = &mut self.fahrt {
            f.n *= k;
            f.d *= k;
            f.p0 *= k;
            if let Some(w) = &f.weg {
                f.weg = Some(w.iter().map(|&(n, q)| (n * k, q * k)).collect());
            }
        }
        self.neu_ansetzen(self.pos);
        self.bass = Bass::neu(rate);
        self.deck.neue_rate(rate, self.pos as u64);
    }
}

/// Eine laufende Mischung von `aktuell` nach `naechste`.
struct Mischung {
    art: Mischart,
    t: f64,
    d: f64,
    ab: f64,
    /// Weg des alten Decks über die ganze Mischung in Rahmen.
    spanne: f64,
    einstieg: f64,
    /// Verspäteter Beginn: (Stelle beim Einstieg, Länge des Nachholens) in Rahmen.
    nachholen: Option<(f64, f64)>,
    /// Beim Abbrechen: (Mischanteil, Basswechsel, vergangene Rahmen, Länge).
    abbruch: Option<(f32, f32, f64, f64)>,
    /// Beim zügigen Abschließen: (Mischanteil, Basswechsel, vergangene Rahmen, Länge).
    abschluss: Option<(f32, f32, f64, f64)>,
    /// Schnitt mit Ausklang des alten Titels.
    echo: Option<Echo>,
}

/// So schnell verschwindet bzw. erscheint das Signal beim Schnitt mit Ausklang (Sekunden).
const SCHNITT_AUS: f64 = 0.025;
const SCHNITT_EIN: f64 = 0.002;

/// Der letzte Schlag des alten Titels, wiederholt, dabei immer leiser und dünner.
struct Echo {
    schleife: Vec<Rahmen>,
    /// Zustand des Hochpasses je Kanal: (letzter Eingang, letzter Ausgang).
    hoch: [(f32, f32); 2],
}

impl Echo {
    /// Legt das Echo über `block`, der bei Rahmen `t` der Mischung (Länge `d`) beginnt; das
    /// Signal darin wird dabei kurz ausgeblendet.
    fn anwenden(&mut self, block: &mut [Rahmen], t: f64, d: f64, hz: f64) {
        let je = self.schleife.len().max(1);
        let kante = (0.003 * hz) as usize + 1;
        for (i, r) in block.iter_mut().enumerate() {
            let jetzt = t + i as f64;
            let stelle = jetzt as usize % je;
            let runde = (jetzt as usize / je) as i32;
            let naht = (stelle.min(je - stelle) as f32 / kante as f32).min(1.0);
            let ende = ((d - jetzt) / (0.4 * d)).clamp(0.0, 1.0) as f32;
            let laut = 0.6 * 0.6f32.powi(runde) * naht * ende;
            let direkt = (1.0 - jetzt / (SCHNITT_AUS * hz)).max(0.0) as f32;
            // Von Wiederholung zu Wiederholung fallen mehr Tiefen weg.
            let ecke = 300.0 * f64::from(1 + runde.min(4));
            let a = (1.0 / (1.0 + std::f64::consts::TAU * ecke / hz)) as f32;
            let roh = self.schleife.get(stelle).copied().unwrap_or_default();
            for (kanal, x) in r.iter_mut().enumerate() {
                let (ein, aus) = &mut self.hoch[kanal];
                let y = a * (*aus + roh[kanal] - *ein);
                (*ein, *aus) = (roh[kanal], y);
                *x = *x * direkt + y * laut;
            }
        }
    }
}

/// Bass wechselt in der Mitte, in einem schmalen Fenster.
fn basswechsel(fortschritt: f64) -> f32 {
    ((fortschritt - 0.45) / 0.1).clamp(0.0, 1.0) as f32
}

impl Mischung {
    /// Nach verspätetem Beginn wächst die Blende erst auf den Sollstand, sonst
    /// platzte der neue Titel mitten hinein.
    fn hereinholen(&self) -> f32 {
        self.nachholen
            .map_or(1.0, |(ab, l)| ((self.t - ab) / l).clamp(0.0, 1.0) as f32)
    }

    fn anteil(&self) -> f32 {
        if let Some((m, _, e, l)) = self.abschluss {
            return m + (1.0 - m) * (e / l).min(1.0) as f32;
        }
        match self.abbruch {
            Some((m, _, e, l)) => m * (1.0 - (e / l) as f32).max(0.0),
            None => (self.t / self.d).clamp(0.0, 1.0) as f32 * self.hereinholen(),
        }
    }

    /// Stelle des Basswechsels; beim taktgenauen Mischen an den Takt gebunden.
    fn wechsel(&self, pos_alt: f64) -> f32 {
        if let Some((_, w, e, l)) = self.abschluss {
            return w + (1.0 - w) * (e / l).min(1.0) as f32;
        }
        match self.abbruch {
            Some((_, w, e, l)) => w * (1.0 - (e / l) as f32).max(0.0),
            None if self.art == Mischart::Taktgenau => {
                basswechsel((pos_alt - self.ab) / self.spanne) * self.hereinholen()
            }
            None => basswechsel(self.t / self.d) * self.hereinholen(),
        }
    }

    /// Von hier aus in `laenge` Rahmen ganz auf den neuen Titel.
    fn abschliessen(&mut self, pos_alt: f64, laenge: f64) {
        if self.abschluss.is_none() {
            self.abschluss = Some((self.anteil(), self.wechsel(pos_alt), 0.0, laenge));
        }
    }

    /// Lautstärken (alt, neu) beim Schnitt mit Ausklang: Der alte Titel regelt sich selbst,
    /// der neue setzt auf die Eins ein.
    fn echo_pegel(&self, t: f64, hz: f64) -> (f32, f32) {
        let auf = (t / (SCHNITT_EIN * hz)).clamp(0.0, 1.0) as f32;
        if let Some((_, _, e, l)) = self.abbruch {
            let neu = (1.0 - e / l).clamp(0.0, 1.0) as f32;
            return (1.0 - neu, neu);
        }
        let alt = self
            .abschluss
            .map_or(1.0, |(_, _, e, l)| (1.0 - e / l).max(0.0) as f32);
        (alt, auf)
    }

    /// Bassdämpfung (alt, neu) zu einem Basswechsel.
    fn bass(&self, w: f32) -> (f32, f32) {
        if self.art == Mischart::Schnitt {
            return (0.0, 0.0);
        }
        (
            bass_db((w * FRAC_PI_2).cos()),
            bass_db((w * FRAC_PI_2).sin()),
        )
    }

    /// Lautstärken (alt, neu) zu einem Anteil.
    fn pegel(&self, m: f32) -> (f32, f32) {
        match self.art {
            Mischart::Schnitt => (1.0 - m, m),
            Mischart::Weich => ((m * FRAC_PI_2).cos().max(0.0), (m * FRAC_PI_2).sin()),
            // Der Basstausch nimmt Pegel weg; deshalb in der Mitte etwas über gleicher
            // Leistung, sonst sackt basslastige Musik dort ab.
            Mischart::Taktgenau => (
                (m * FRAC_PI_2).cos().max(0.0).powf(0.6),
                (m * FRAC_PI_2).sin().max(0.0).powf(0.6),
            ),
        }
    }
}

/// Stützstellen beider Decks für eine taktgenaue Mischung nach Plan, in Rahmen seit Beginn
/// und zurückgelegtem Weg.
#[allow(clippy::type_complexity)]
fn stuetzen(a: &Spur, n: &Spur, p: &Mischplan) -> Option<(Arc<[(f64, f64)]>, Arc<[(f64, f64)]>)> {
    let (alt, neu) = (a.analyse.as_deref()?, n.analyse.as_deref()?);
    if alt.bpm <= 0.0 || neu.bpm <= 0.0 {
        return None;
    }
    let k = verhaeltnis(alt, neu, alt.schlag(p.ab), neu.schlag(p.einstieg))?;
    // 4, 8 oder 16 Takte: was der geplanten Dauer am nächsten kommt.
    let folge = [16, 32, 64]
        .map(|zahl| fahrplan(alt, neu, p.ab, p.einstieg, k, zahl))
        .into_iter()
        .min_by(|x, y| {
            let abstand =
                |f: &[crate::plan::Schritt]| f.last().map_or(f64::MAX, |s| (s.t - p.dauer).abs());
            abstand(x).total_cmp(&abstand(y))
        })?;
    let stimmig = folge.windows(2).all(|w| {
        let dt = w[1].t - w[0].t;
        let ruhig = |d: f64| dt > 0.0 && (0.8..1.25).contains(&(d / dt));
        ruhig(w[1].alt - w[0].alt) && ruhig(w[1].neu - w[0].neu)
    });
    let weg = |ort: fn(&crate::plan::Schritt) -> f64| {
        folge
            .iter()
            .map(|s| (s.t * a.rate, (ort(s) - ort(&folge[0])) * a.rate))
            .collect::<Arc<[_]>>()
    };
    stimmig.then(|| (weg(|s| s.alt), weg(|s| s.neu)))
}

/// Dämpfung der Tiefen für einen Pegel 0..1.
fn bass_db(pegel: f32) -> f32 {
    BASSTAUSCH_DB * (1.0 - pegel)
}

struct Gesprochen {
    pcm: Vec<Rahmen>,
    stelle: usize,
    warten: usize,
}

struct Mischer {
    geteilt: Arc<Geteilt>,
    ereignisse: Sender<Ereignis>,
    /// Gehen erst nach dem Stand hinaus, damit dieser zum Ereignis schon passt.
    meldungen: Vec<Ereignis>,
    zugang: Box<dyn Geraetezugang>,
    strom: Option<Box<dyn Strom>>,
    ring: Option<Producer<f32>>,
    /// Rahmen, die je in einen Ring geschrieben wurden.
    geschrieben: u64,
    geraet: Result<String, String>,
    weg_gemeldet: bool,
    naechster_versuch: Instant,
    naechste_pruefung: Instant,
    /// (Zeitpunkt, Lesestand) zum Erkennen eines hängenden Geräts.
    zuletzt_gelesen: (Instant, u64),
    rate: u32,
    nummer: u64,
    aktuell: Option<Spur>,
    naechste: Option<Spur>,
    /// Während einer Mischung vorbereitet.
    danach: Option<Spur>,
    /// Von `spielen`, bis genug geladen ist.
    start: Option<(Spur, Instant)>,
    /// Seit wann am Titelende auf den Nachfolger gewartet wird.
    wartet_seit: Option<Instant>,
    geduld: Duration,
    ausklingend: Vec<Spur>,
    plan: Option<Mischplan>,
    mischung: Option<Mischung>,
    ziel_verwerfen: bool,
    angleichen: bool,
    ansagen: VecDeque<(Vec<f32>, u32)>,
    gesprochen: Option<Gesprochen>,
    ducken: f32,
    limiter: Limiter,
    baender: Baender,
    /// So viele Ausgaberahmen nach einem neuen Limiter sind nur seine leere Verzögerung.
    verschlucken: usize,
    summe: Vec<Rahmen>,
    puffer: [Vec<Rahmen>; 2],
}

pub(crate) fn lauf(
    zugang: Zugang,
    befehle: Receiver<Befehl>,
    ereignisse: Sender<Ereignis>,
    geteilt: Arc<Geteilt>,
) {
    let zugang: Box<dyn Geraetezugang> = match zugang {
        Zugang::Stumm {
            tempo,
            geraet,
            abgriff,
        } => Box::new(Stumm {
            tempo,
            geraet,
            abgriff,
        }),
        #[cfg(target_os = "macos")]
        Zugang::Geraet => Box::new(crate::mac::Mac::neu(geteilt.regler.clone())),
        #[cfg(not(target_os = "macos"))]
        Zugang::Geraet => Box::new(crate::ausgabe::Ohne),
    };
    let jetzt = Instant::now();
    let mut m = Mischer {
        geteilt,
        ereignisse,
        meldungen: Vec::new(),
        zugang,
        strom: None,
        ring: None,
        geschrieben: 0,
        geraet: Err("Ausgabe wird geöffnet".into()),
        weg_gemeldet: false,
        naechster_versuch: jetzt,
        naechste_pruefung: jetzt,
        zuletzt_gelesen: (jetzt, 0),
        rate: 48_000,
        nummer: 0,
        aktuell: None,
        naechste: None,
        danach: None,
        start: None,
        wartet_seit: None,
        geduld: GEDULD,
        ausklingend: Vec::new(),
        plan: None,
        mischung: None,
        ziel_verwerfen: false,
        angleichen: true,
        ansagen: VecDeque::new(),
        gesprochen: None,
        ducken: 1.0,
        limiter: Limiter::neu(48_000),
        baender: Baender::neu(48_000),
        verschlucken: 0,
        summe: vec![[0.0; 2]; BLOCK],
        puffer: [vec![[0.0; 2]; BLOCK], vec![[0.0; 2]; BLOCK]],
    };
    m.geraet_pflegen();
    m.veroeffentlichen();
    let mut wartezeit = Duration::from_millis(2);
    loop {
        let erster = match befehle.recv_timeout(wartezeit) {
            Ok(b) => Some(b),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        // Der Mischfaden darf nie sterben.
        let runde = catch_unwind(AssertUnwindSafe(|| {
            for b in erster.into_iter().chain(befehle.try_iter()) {
                if matches!(b, Befehl::Ende) {
                    return None;
                }
                m.ausfuehren(b);
            }
            m.geraet_pflegen();
            m.fuellen();
            let aktiv = !m.untaetig();
            m.geteilt.regler.aktiv.store(aktiv, Ordering::Relaxed);
            m.ueberwachen();
            m.veroeffentlichen();
            Some(m.untaetig())
        }));
        match runde {
            Ok(Some(untaetig)) => {
                wartezeit = Duration::from_millis(if untaetig { 8 } else { 2 });
            }
            Ok(None) => break,
            Err(_) => {
                m.aufraeumen();
                m.melden(Ereignis::Fehler {
                    kennung: None,
                    text: "Interner Fehler im Mischer; Wiedergabe angehalten.".into(),
                });
                m.veroeffentlichen();
                wartezeit = Duration::from_millis(100);
            }
        }
    }
}

impl Mischer {
    fn melden(&mut self, e: Ereignis) {
        self.meldungen.push(e);
    }

    fn hz(&self) -> f64 {
        f64::from(self.rate)
    }

    fn spur(&mut self, l: Ladung) -> Spur {
        self.nummer += 1;
        Spur::neu(self.nummer, l, self.rate)
    }

    fn aufraeumen(&mut self) {
        self.aktuell = None;
        self.naechste = None;
        self.danach = None;
        self.start = None;
        self.wartet_seit = None;
        self.ausklingend.clear();
        self.plan = None;
        self.mischung = None;
        self.ansagen.clear();
        self.gesprochen = None;
        self.ducken = 1.0;
        self.limiter_neu();
        self.summe = vec![[0.0; 2]; BLOCK];
        self.puffer = [vec![[0.0; 2]; BLOCK], vec![[0.0; 2]; BLOCK]];
    }

    // --- Befehle ---------------------------------------------------------------------

    fn ausfuehren(&mut self, b: Befehl) {
        match b {
            Befehl::Spielen(l) => {
                self.geteilt.regler.pause.store(false, Ordering::Relaxed);
                self.wartet_seit = None;
                self.danach = None;
                self.plan = None;
                if self.ziel_abschliessen(&l.kennung) {
                    return;
                }
                let mut spur = self.spur(*l);
                // Eine laufende Mischung bleibt hörbar, bis der neue Titel Daten hat.
                spur.nur_mit_daten = self.mischung.is_some() && self.aktuell.is_some();
                if !spur.nur_mit_daten {
                    self.naechste = None;
                }
                self.start = Some((spur, Instant::now()));
                if self.aktuell.is_none() {
                    self.einsetzen();
                }
            }
            Befehl::Vorbereiten(l) => {
                let spur = self.spur(*l);
                if self.mischung.is_some() {
                    self.danach = Some(spur);
                    self.ziel_verwerfen = false;
                } else {
                    self.naechste = Some(spur);
                    self.plan = None;
                }
            }
            Befehl::Verwerfen => match &self.mischung {
                Some(m) => {
                    self.danach = None;
                    self.ziel_verwerfen = m.abbruch.is_some();
                }
                None => {
                    self.naechste = None;
                    self.plan = None;
                }
            },
            Befehl::Mischen(p) => self.mischen(p),
            Befehl::Abbrechen => self.abbrechen(),
            Befehl::Pause(an) => self.geteilt.regler.pause.store(an, Ordering::Relaxed),
            Befehl::Springen(t) => self.springen(t),
            Befehl::Ansage(pcm, rate) => {
                if !pcm.is_empty() && (4_000..=768_000).contains(&rate) {
                    self.ansagen.push_back((pcm, rate));
                } else {
                    self.melden(Ereignis::AnsageFertig);
                }
            }
            Befehl::Angleichen(an) => self.angleichen = an,
            Befehl::Geduld(d) => self.geduld = d,
            Befehl::Ende => {}
        }
    }

    /// Ist der verlangte Titel das Ziel der laufenden Mischung, wird sein Deck
    /// weiterverwendet und nur zügig fertig gemischt.
    fn ziel_abschliessen(&mut self, kennung: &Kennung) -> bool {
        let laenge = ABSCHLIESSEN * self.hz();
        let (Some(m), Some(a), Some(n)) = (&mut self.mischung, &self.aktuell, &self.naechste)
        else {
            return false;
        };
        if n.kennung != *kennung || m.abbruch.is_some() {
            return false;
        }
        m.abschliessen(a.pos, laenge);
        self.start = None;
        self.melden(Ereignis::Begonnen(kennung.clone()));
        true
    }

    fn mischen(&mut self, mut p: Mischplan) {
        if self.mischung.is_some() {
            return;
        }
        if self.naechste.is_none() {
            return self.melden(Ereignis::Fehler {
                kennung: None,
                text: "Mischen ohne vorbereiteten Titel.".into(),
            });
        }
        let ordnen = |x: f64, sonst: f64| if x.is_finite() { x } else { sonst };
        let tempo = |x: f64| ordnen(x, 1.0).clamp(0.85, 1.18);
        p.ab = ordnen(p.ab, 0.0).max(0.0);
        p.einstieg = ordnen(p.einstieg, 0.0).max(0.0);
        p.dauer = ordnen(p.dauer, 8.0).clamp(0.02, 120.0);
        p.tempo_alt = (tempo(p.tempo_alt.0), tempo(p.tempo_alt.1));
        p.tempo_neu = (tempo(p.tempo_neu.0), tempo(p.tempo_neu.1));
        if self.aktuell.is_none() && self.start.is_none() {
            // Nichts läuft: Der vorbereitete Titel beginnt einfach.
            if let Some(mut spur) = self.naechste.take() {
                spur.einblenden(0.01);
                spur.hungert_seit = (!spur.bereit(ANLAUF)).then(Instant::now);
                self.melden(Ereignis::Begonnen(spur.kennung.clone()));
                self.aktuell = Some(spur);
            }
            return;
        }
        let einstieg = (p.einstieg * self.hz()).round();
        if let Some(n) = &mut self.naechste {
            n.setzen(einstieg);
            n.halten = Some(einstieg as u64);
        }
        self.plan = Some(p);
    }

    fn abbrechen(&mut self) {
        self.plan = None;
        let hz = self.hz();
        let (Some(m), Some(a)) = (&mut self.mischung, &mut self.aktuell) else {
            return;
        };
        if m.abbruch.is_some() {
            return;
        }
        let laenge = 0.6 * hz;
        m.abbruch = Some((m.anteil(), m.wechsel(a.pos), 0.0, laenge));
        let tempo = a.tempo();
        a.fahren(0.0, tempo, 1.0, laenge);
    }

    /// Nach einem Abbruch: Ziel zurück an den Einstieg, es bleibt vorbereitet.
    fn abbruch_fertig(&mut self) {
        let Some(m) = self.mischung.take() else {
            return;
        };
        if let Some(n) = &mut self.naechste {
            n.setzen(m.einstieg);
            n.bass = Bass::neu(self.rate);
            n.verstaerkung = None;
        }
        if self.start.is_some() {
            // `spielen` wartet schon: Das alte Ziel entfällt.
            self.naechste = self.danach.take();
        } else if self.danach.is_some() {
            self.naechste = self.danach.take();
        } else if std::mem::take(&mut self.ziel_verwerfen) {
            self.naechste = None;
        }
    }

    fn springen(&mut self, zeit: f64) {
        if !zeit.is_finite() {
            return;
        }
        if let Some((s, _)) = &mut self.start {
            let pos = zeit.max(0.0) * s.rate;
            return s.setzen(pos);
        }
        if self.mischung.is_some() {
            self.abbruch_fertig();
            if let Some(a) = &mut self.aktuell {
                a.bass = Bass::neu(self.rate);
            }
        }
        let hz = self.hz();
        let Some(a) = &mut self.aktuell else { return };
        let dauer = a.dauer_sekunden();
        let mut zeit = zeit.max(0.0);
        if dauer > 0.0 {
            zeit = zeit.min((dauer - 0.05).max(0.0));
        }
        a.setzen(zeit * hz);
        a.hungert_seit = None;
        self.wartet_seit = None;
        a.bald_gemeldet &= a
            .klang_ende()
            .is_some_and(|e| e - a.pos <= BALD_SEKUNDEN * hz);
        if self.plan.is_some_and(|p| zeit >= p.ab) {
            self.plan = None;
        }
        self.verwerfen_im_ring();
    }

    /// Alles noch Ungehörte im Ring für veraltet erklären.
    fn verwerfen_im_ring(&mut self) {
        self.geteilt
            .regler
            .verwerfen_bis
            .store(self.geschrieben, Ordering::Release);
        self.limiter_neu();
        sperren(&self.geteilt.lage).marken.clear();
    }

    fn limiter_neu(&mut self) {
        self.limiter = Limiter::neu(self.rate);
        self.baender = Baender::neu(self.rate);
        // Sonst begänne das neue Signal mit Stille und dann mit einem Sprung.
        self.verschlucken = self.limiter.verzoegerung();
    }

    /// Decks auf die gerade hörbare Stelle zurücksetzen, weil der Ring verfällt.
    /// Sagt, ob an der hörbaren Stelle schon gemischt wurde.
    fn zurueckspulen(&mut self) -> bool {
        let x = self.geteilt.regler.gelesen.load(Ordering::Acquire);
        let lage = sperren(&self.geteilt.lage);
        let Some(m) = lage.marken.iter().find(|m| x >= m.ab && x < m.bis) else {
            return true;
        };
        let weit = (x - m.ab) as f64;
        let ort = |nr: u64| m.orte.iter().flatten().find(|o| o.nr == nr);
        for s in [&mut self.aktuell, &mut self.naechste]
            .into_iter()
            .flatten()
        {
            if let Some(o) = ort(s.nr) {
                let pos = o.pos + o.tempo * weit;
                if let Some(f) = &mut s.fahrt {
                    f.n = (f.n - (s.pos - pos) / f.tempo().max(0.5)).max(0.0);
                }
                s.neu_ansetzen(pos);
                s.deck.springen(s.pos.max(0.0) as u64);
            }
        }
        if let Some(mi) = &mut self.mischung
            && m.mischung.is_some()
        {
            mi.t = m.mix_t + weit;
        }
        m.mischung.is_some()
    }

    /// Den Titel aus `spielen` an die Stelle des laufenden setzen.
    fn einsetzen(&mut self) {
        let Some((mut neu, _)) = self.start.take() else {
            return;
        };
        let pausiert = self.geteilt.regler.pause.load(Ordering::Relaxed);
        let in_mischung = self.zurueckspulen();
        self.verwerfen_im_ring();
        let hz = self.hz();
        let mut mischung = self.mischung.take();
        let mut ziel = None;
        if mischung.is_some() {
            ziel = self.naechste.take();
            self.naechste = self.danach.take();
        }
        let mut alt = self.aktuell.take();
        // Die abgelösten Decks behalten Pegel, Bass und Echo der Mischung, sonst spränge es.
        if let (Some(m), Some(a), Some(b)) = (mischung.take(), &mut alt, &mut ziel) {
            let ((pa, pb), (da, db)) = if !in_mischung {
                ((1.0, 0.0), (0.0, 0.0))
            } else if m.echo.is_some() {
                (m.echo_pegel(m.t, hz), (0.0, 0.0))
            } else {
                (m.pegel(m.anteil()), m.bass(m.wechsel(a.pos)))
            };
            a.huelle *= pa;
            b.huelle *= pb;
            (a.bass_db, b.bass_db) = (da, db);
            if m.abbruch.is_none() && in_mischung {
                a.echo = m.echo.map(|e| (e, m.t, m.d));
            }
        }
        for mut s in alt.into_iter().chain(ziel) {
            if !pausiert && s.huelle > 0.0 && self.ausklingend.len() < 4 {
                s.huelle_je = -s.huelle / (ABLOESEN * hz) as f32;
                self.ausklingend.push(s);
            }
        }
        neu.einblenden(0.015);
        neu.hungert_seit = (!neu.bereit(ANLAUF)).then(Instant::now);
        self.wartet_seit = None;
        self.melden(Ereignis::Begonnen(neu.kennung.clone()));
        self.aktuell = Some(neu);
    }

    // --- Gerät -----------------------------------------------------------------------

    fn geraet_pflegen(&mut self) {
        let jetzt = Instant::now();
        if let Some(strom) = &self.strom {
            if jetzt < self.naechste_pruefung {
                return;
            }
            self.naechste_pruefung = jetzt + Duration::from_millis(100);
            let gelesen = self.geteilt.regler.gelesen.load(Ordering::Acquire);
            // Nach dem Ruhezustand ruft macOS den Strom manchmal nicht mehr auf.
            if gelesen != self.zuletzt_gelesen.1
                || gelesen == self.geschrieben
                || self.geteilt.regler.pause.load(Ordering::Relaxed)
            {
                self.zuletzt_gelesen = (jetzt, gelesen);
            }
            if !strom.verloren() && jetzt - self.zuletzt_gelesen.0 < Duration::from_secs(2) {
                return;
            }
            self.strom = None;
            self.zurueckspulen();
            self.ring = None;
            self.geteilt
                .regler
                .gelesen
                .store(self.geschrieben, Ordering::Release);
            self.verwerfen_im_ring();
            self.naechster_versuch = jetzt;
        }
        if jetzt < self.naechster_versuch {
            return;
        }
        self.naechster_versuch = jetzt + Duration::from_millis(500);
        match self.oeffnen() {
            Ok(name) => {
                self.geraet = Ok(name);
                self.zuletzt_gelesen.0 = jetzt;
                if std::mem::take(&mut self.weg_gemeldet) {
                    self.melden(Ereignis::GeraetDa);
                }
            }
            Err(text) => {
                self.geraet = Err(text);
                if !std::mem::replace(&mut self.weg_gemeldet, true) {
                    self.melden(Ereignis::GeraetWeg);
                }
            }
        }
    }

    fn oeffnen(&mut self) -> Result<String, String> {
        let (name, rate) = self.zugang.standard()?;
        if !(8_000..=768_000).contains(&rate) {
            return Err(format!("Gerät mit unbrauchbarer Rate {rate} Hz"));
        }
        if rate != self.rate {
            self.rate_wechseln(rate);
        }
        let vorrat = (VORRAT * f64::from(rate)) as usize;
        let (ein, aus) = RingBuffer::new(2 * (4 * vorrat + BLOCK));
        let rueckruf = Rueckruf::neu(aus, self.geteilt.regler.clone(), rate);
        self.strom = Some(self.zugang.oeffnen(rueckruf)?);
        self.ring = Some(ein);
        Ok(name)
    }

    fn rate_wechseln(&mut self, rate: u32) {
        let k = f64::from(rate) / self.hz();
        for s in [&mut self.aktuell, &mut self.naechste, &mut self.danach]
            .into_iter()
            .flatten()
            .chain(self.start.iter_mut().map(|(s, _)| s))
        {
            s.rate_wechseln(rate);
        }
        self.ausklingend.clear();
        if let Some(m) = &mut self.mischung {
            for x in [
                &mut m.t,
                &mut m.d,
                &mut m.ab,
                &mut m.spanne,
                &mut m.einstieg,
            ] {
                *x *= k;
            }
            if let Some(e) = &mut m.echo {
                e.schleife = umrechnen(&e.schleife, self.rate, rate);
            }
            if let Some((ab, l)) = &mut m.nachholen {
                *ab *= k;
                *l *= k;
            }
            for (_, _, e, l) in [&mut m.abbruch, &mut m.abschluss].into_iter().flatten() {
                *e *= k;
                *l *= k;
            }
        }
        if let Some(g) = &mut self.gesprochen {
            let rest = g.pcm.split_off(g.stelle.min(g.pcm.len()));
            g.pcm = umrechnen(&rest, self.rate, rate);
            g.stelle = 0;
        }
        self.rate = rate;
        self.limiter_neu();
    }

    // --- Mischen ---------------------------------------------------------------------

    fn untaetig(&self) -> bool {
        self.aktuell.is_none()
            && self.start.is_none()
            && self.ausklingend.is_empty()
            && self.gesprochen.is_none()
            && self.ansagen.is_empty()
            && self.ducken >= 1.0
            && !self.limiter.hat_rest()
    }

    fn fuellen(&mut self) {
        if self.strom.is_none() {
            return;
        }
        let vorrat = (VORRAT * self.hz()) as u64;
        // Obergrenze je Runde, damit Befehle nicht warten.
        for _ in 0..64 {
            let gelesen = self.geteilt.regler.gelesen.load(Ordering::Acquire);
            if self.geschrieben.saturating_sub(gelesen) >= vorrat || self.untaetig() {
                break;
            }
            if self.ring.as_ref().is_none_or(|r| r.slots() < 2 * BLOCK) {
                break;
            }
            self.block();
        }
    }

    fn block(&mut self) {
        self.ueberwachen();
        // Ein schon beim Laden gescheiterter Titel löst den laufenden nicht ab.
        if let Some((s, seit)) = &self.start
            && (s.bereit(ANLAUF)
                || (seit.elapsed() > LADEZEIT && (!s.nur_mit_daten || self.aktuell.is_none())))
            && !s.deck.unbrauchbar(s.pos + s.rate)
        {
            self.einsetzen();
        }
        let weg = self.verschlucken.min(BLOCK);
        let verzoegerung = self.limiter.verzoegerung().saturating_sub(weg) as f64;
        let ort = |s: &Spur| Ort {
            nr: s.nr,
            pos: s.pos - verzoegerung * s.tempo(),
            tempo: s.tempo(),
        };
        let mut marke = Marke {
            ab: self.geschrieben,
            bis: self.geschrieben + (BLOCK - weg) as u64,
            orte: [
                self.aktuell.as_ref().map(ort),
                self.mischung.as_ref().and(self.naechste.as_ref()).map(ort),
            ],
            mischung: self.mischung.as_ref().map(|m| f64::from(m.anteil())),
            mix_t: self.mischung.as_ref().map_or(0.0, |m| m.t),
            baender: [0.0; baender::ANZAHL],
        };

        let mut summe = std::mem::take(&mut self.summe);
        summe.fill([0.0; 2]);
        let mut i = 0;
        // Zustandswechsel liefern 0 Rahmen; die Grenze verhindert Endlosschleifen.
        for _ in 0..16 {
            if i >= BLOCK {
                break;
            }
            i += self.abschnitt(&mut summe[i..]);
        }
        let mut puffer = std::mem::take(&mut self.puffer[0]);
        let angleichen = self.angleichen;
        let hz = f64::from(self.rate);
        for s in &mut self.ausklingend {
            puffer.fill([0.0; 2]);
            s.rendern(&mut puffer, true);
            if let Some((echo, t, d)) = &mut s.echo {
                echo.anwenden(&mut puffer, *t, *d, hz);
                *t += BLOCK as f64;
            }
            s.bass.filtern(&mut puffer, s.bass_db);
            s.mischen_in(&puffer, &mut summe, angleichen, 1.0, 1.0);
        }
        self.ausklingend.retain(|s| s.huelle > 0.0);
        self.puffer[0] = puffer;
        self.ansage_mischen(&mut summe);
        self.limiter.bearbeiten(&mut summe);
        marke.baender = self.baender.messen(&summe[weg..]);

        if let Some(ring) = &mut self.ring
            && let Ok(teil) = ring.write_chunk_uninit(2 * (BLOCK - weg))
        {
            let mut lage = sperren(&self.geteilt.lage);
            lage.marken.push_back(marke);
            while lage.marken.len() > 2048 {
                lage.marken.pop_front();
            }
            drop(lage);
            teil.fill_from_iter(summe[weg..].as_flattened().iter().copied());
            self.geschrieben += (BLOCK - weg) as u64;
            self.verschlucken -= weg;
        }
        self.summe = summe;
    }

    /// Mischt bis zum nächsten Zustandswechsel und gibt die Zahl der Rahmen zurück.
    fn abschnitt(&mut self, ziel: &mut [Rahmen]) -> usize {
        if self.mischung.is_some() {
            return self.mischabschnitt(ziel);
        }
        let hz = self.hz();
        let Some(a) = &mut self.aktuell else {
            return ziel.len();
        };
        let mut n = ziel.len();
        let mut plan = self.plan;
        // Abgerissene Quelle: sauber in den Nachfolger mischen, solange noch Puffer da ist.
        if a.deck.abgerissen()
            && let Some(ende) = a.deck.ende()
            && let Some(neu) = &self.naechste
            && neu.bereit(MISCH_VORLAUF)
        {
            let ende = ende as f64 / hz;
            if plan.is_none_or(|p| p.ab + p.dauer > ende) {
                let ab = (ende - NOTMISCHUNG)
                    .min(plan.map_or(f64::MAX, |p| p.ab))
                    .max(a.pos / hz);
                plan = Some(Mischplan {
                    ab,
                    einstieg: plan.map_or(neu.pos.max(neu.klang_anfang()) / hz, |p| p.einstieg),
                    dauer: (ende - ab).max(0.02),
                    art: Mischart::Weich,
                    tempo_alt: (1.0, 1.0),
                    tempo_neu: (1.0, 1.0),
                });
            }
        }
        if let (Some(p), Some(neu)) = (plan, &self.naechste) {
            let ab = p.ab * hz;
            if a.pos >= ab - 0.5 {
                if neu.bereit(MISCH_VORLAUF) {
                    self.mischung_beginnen(p);
                    return 0;
                }
            } else {
                n = n.min(((ab - a.pos) / a.tempo()).ceil() as usize);
            }
        }
        let ende = a.deck.ende().map(|e| e as f64);
        let am_ende = ende.is_some_and(|e| a.pos >= e);
        // Ohne Plan endet der Titel für den Wechsel schon dort, wo er verstummt.
        let verstummt = self.plan.is_none()
            && self.naechste.as_ref().is_some_and(|s| s.bereit(ANLAUF))
            && a.klang_ende().is_some_and(|e| a.pos >= e - 0.5);
        if am_ende || verstummt {
            if let Some(neu) = &self.naechste
                && !neu.bereit(ANLAUF)
            {
                // Warten, bis der Nachfolger da ist; die Geduld läuft.
                self.wartet_seit.get_or_insert_with(Instant::now);
                return ziel.len();
            }
            self.wartet_seit = None;
            self.weiterschalten(am_ende);
            return 0;
        }
        if let Some(e) = ende {
            n = n.min(((e - a.pos) / a.tempo()).ceil().max(1.0) as usize);
        }
        if let Some(e) = a.klang_ende().filter(|&e| e > a.pos) {
            n = n.min(((e - a.pos) / a.tempo()).ceil().max(1.0) as usize);
        }
        // Nach einem Leerlauf erst mit etwas Vorrat weiter, sonst stottert es.
        if a.hungert_seit.is_some() {
            if !a.bereit(ANLAUF) {
                return ziel.len();
            }
            a.hungert_seit = None;
        }
        let mut puffer = std::mem::take(&mut self.puffer[0]);
        let got = a.rendern(&mut puffer[..n], false);
        a.mischen_in(&puffer[..got], &mut ziel[..got], self.angleichen, 1.0, 1.0);
        self.puffer[0] = puffer;
        if got < n && !a.deck.stand().1 {
            a.hungert_seit = Some(Instant::now());
            if got == 0 {
                return ziel.len();
            }
        }
        got.max(1)
    }

    /// Titelende ohne Mischung.
    fn weiterschalten(&mut self, am_ende: bool) {
        self.plan = None;
        let Some(mut alt) = self.aktuell.take() else {
            return;
        };
        // Jetzt ist der Puffer leer gespielt: ein zurückgehaltener Lesefehler gehört gemeldet.
        if am_ende && let Some(text) = alt.deck.fehler() {
            self.melden(Ereignis::Fehler {
                kennung: Some(alt.kennung.clone()),
                text,
            });
        }
        match self.naechste.take() {
            Some(mut neu) => {
                neu.halten = None;
                if neu.pos < neu.klang_anfang() {
                    let anfang = neu.klang_anfang();
                    neu.setzen(anfang);
                }
                neu.einblenden(0.01);
                neu.hungert_seit = None;
                self.melden(Ereignis::Gewechselt {
                    von: alt.kennung.clone(),
                    nach: neu.kennung.clone(),
                });
                self.aktuell = Some(neu);
            }
            None => {
                self.melden(Ereignis::Beendet(alt.kennung.clone()));
            }
        }
        if !am_ende {
            alt.ausblenden(0.03);
            self.ausklingend.push(alt);
        }
    }

    fn mischung_beginnen(&mut self, p: Mischplan) {
        self.plan = None;
        let hz = self.hz();
        let (Some(a), Some(n)) = (&mut self.aktuell, &mut self.naechste) else {
            return;
        };
        let weg = (p.art == Mischart::Taktgenau)
            .then(|| stuetzen(a, n, &p))
            .flatten();
        let d = match &weg {
            Some((alt, _)) => alt[alt.len() - 1].0,
            None => (p.dauer * hz).max(1.0),
        };
        let mut ab = p.ab * hz;
        // Verspätet (Ziel war noch nicht geladen): an der passenden Stelle einsteigen.
        let mut t = ((a.pos - ab) / p.tempo_alt.0).max(0.0);
        if t > d / 2.0 {
            (ab, t) = (a.pos, 0.0);
        }
        let einstieg = (p.einstieg * hz).round();
        let fahrt = |weg: Option<Arc<[(f64, f64)]>>, tempo: (f64, f64), p0: f64| {
            let (r0, r1) = match &weg {
                Some(w) => {
                    let steigung = |i: usize| (w[i].1 - w[i - 1].1) / (w[i].0 - w[i - 1].0);
                    (steigung(1), steigung(w.len() - 1))
                }
                None => tempo,
            };
            Fahrt {
                n: t,
                p0,
                r0,
                r1,
                d,
                weg,
            }
        };
        let (weg_alt, weg_neu) = weg.unzip();
        let spanne = weg_alt.as_ref().map_or(
            d * (p.tempo_alt.0 + p.tempo_alt.1) / 2.0,
            |w: &Arc<[(f64, f64)]>| w[w.len() - 1].1,
        );
        a.verlauf(fahrt(weg_alt, p.tempo_alt, 0.0));
        let mut neu = fahrt(weg_neu, p.tempo_neu, einstieg);
        // Nach der Mischung läuft der neue Titel in seinem eigenen Tempo.
        neu.r1 = if neu.weg.is_some() { 1.0 } else { neu.r1 };
        n.setzen(neu.ort(t));
        n.halten = Some(einstieg as u64);
        n.verstaerkung = None;
        n.huelle = 1.0;
        n.huelle_je = 0.0;
        n.verlauf(neu);
        let echo = (p.art == Mischart::Schnitt && p.dauer > KURZ).then(|| {
            // Ein Schlag lang; ohne Raster eine halbe Sekunde.
            let schlag = a
                .analyse
                .as_ref()
                .filter(|x| x.bpm > 0.0)
                .map_or(0.5, |x| {
                    let s = x.schlag(a.pos / hz);
                    x.zeit(s) - x.zeit(s - 1.0)
                })
                .clamp(0.2, 1.2);
            let mut schleife = vec![[0.0; 2]; (schlag * hz) as usize];
            a.deck
                .lesen(a.pos.round() as i64 - schleife.len() as i64, &mut schleife);
            Echo {
                schleife,
                hoch: [(0.0, 0.0); 2],
            }
        });
        self.mischung = Some(Mischung {
            art: p.art,
            t,
            d,
            ab,
            spanne,
            einstieg,
            nachholen: (t > 0.02 * hz && echo.is_none())
                .then(|| (t, (0.5 * hz).min(d - t).max(1.0))),
            abbruch: None,
            abschluss: None,
            echo,
        });
    }

    fn mischabschnitt(&mut self, ziel: &mut [Rahmen]) -> usize {
        let (Some(m), Some(a), Some(b)) =
            (&mut self.mischung, &mut self.aktuell, &mut self.naechste)
        else {
            self.mischung = None;
            return 0;
        };
        let rest = match m.abschluss.or(m.abbruch) {
            Some((_, _, e, l)) => l - e,
            None => m.d - m.t,
        };
        // Ist das alte Deck früher zu Ende als erwartet, zügig fertig mischen.
        if m.abbruch.is_none()
            && m.abschluss.is_none()
            && m.echo.is_none()
            && a.deck.ende().is_some_and(|e| a.pos >= e as f64)
            && rest > f64::from(self.rate)
        {
            let anteil = m.t / m.d;
            m.d = f64::from(self.rate) / (1.0 - anteil).max(0.05);
            m.t = anteil * m.d;
        }
        let n = ziel.len().min(rest.ceil().max(1.0) as usize);
        let m0 = m.anteil();
        let [pa, pb] = &mut self.puffer;
        a.rendern(&mut pa[..n], true);
        b.rendern(&mut pb[..n], true);
        let (t0, hz) = (m.t, f64::from(self.rate));
        if let Some(echo) = &mut m.echo
            && m.abbruch.is_none()
        {
            echo.anwenden(&mut pa[..n], t0, m.d, hz);
        }
        match (&mut m.abschluss, &mut m.abbruch) {
            (Some((_, _, e, _)), _) => {
                *e += n as f64;
                m.t += n as f64;
            }
            (None, Some((_, _, e, _))) => *e += n as f64,
            (None, None) => m.t += n as f64,
        }
        let (m1, w) = (m.anteil(), m.wechsel(a.pos));
        if m.art != Mischart::Schnitt {
            let (da, db) = m.bass(w);
            a.bass.filtern(&mut pa[..n], da);
            b.bass.filtern(&mut pb[..n], db);
        }
        let ((a0, b0), (a1, b1)) = if m.echo.is_some() {
            (m.echo_pegel(t0, hz), m.echo_pegel(m.t, hz))
        } else {
            (m.pegel(m0), m.pegel(m1))
        };
        a.mischen_in(&pa[..n], &mut ziel[..n], self.angleichen, a0, a1);
        b.mischen_in(&pb[..n], &mut ziel[..n], self.angleichen, b0, b1);
        match (m.abschluss, m.abbruch) {
            (Some((_, _, e, l)), _) if e >= l => self.mischung_fertig(),
            (None, Some((_, _, e, l))) if e >= l => self.abbruch_fertig(),
            (None, None) if m.t >= m.d => self.mischung_fertig(),
            _ => {}
        }
        n
    }

    fn mischung_fertig(&mut self) {
        self.mischung = None;
        let (Some(alt), Some(mut neu)) = (self.aktuell.take(), self.naechste.take()) else {
            return;
        };
        neu.halten = None;
        if alt.ausgespielt()
            && let Some(text) = alt.deck.fehler()
        {
            self.melden(Ereignis::Fehler {
                kennung: Some(alt.kennung.clone()),
                text,
            });
        }
        self.melden(Ereignis::Gewechselt {
            von: alt.kennung.clone(),
            nach: neu.kennung.clone(),
        });
        self.aktuell = Some(neu);
        self.naechste = self.danach.take();
    }

    fn ansage_mischen(&mut self, summe: &mut [Rahmen]) {
        let hz = self.rate as f32;
        if self.gesprochen.is_none()
            && let Some((mono, rate)) = self.ansagen.pop_front()
        {
            let stereo: Vec<Rahmen> = mono
                .iter()
                .map(|&x| {
                    [if x.is_finite() {
                        x.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    }; 2]
                })
                .collect();
            // Erst absenken, dann sprechen.
            let musik = self.aktuell.is_some() && self.ducken >= 1.0;
            self.gesprochen = Some(Gesprochen {
                pcm: umrechnen(&stereo, rate, self.rate),
                stelle: 0,
                warten: if musik { (0.25 * hz) as usize } else { 0 },
            });
        }
        let spricht = self.gesprochen.is_some();
        let ab = (1.0 - UNTER_ANSAGE) / (0.35 * hz);
        let auf = (1.0 - UNTER_ANSAGE) / (0.9 * hz);
        for r in summe.iter_mut() {
            self.ducken = if spricht {
                (self.ducken - ab).max(UNTER_ANSAGE)
            } else {
                (self.ducken + auf).min(1.0)
            };
            r[0] *= self.ducken;
            r[1] *= self.ducken;
            if let Some(g) = &mut self.gesprochen {
                if g.warten > 0 {
                    g.warten -= 1;
                } else if let Some(s) = g.pcm.get(g.stelle) {
                    r[0] += s[0];
                    r[1] += s[1];
                    g.stelle += 1;
                }
            }
        }
        if self
            .gesprochen
            .as_ref()
            .is_some_and(|g| g.stelle >= g.pcm.len())
        {
            self.gesprochen = None;
            self.melden(Ereignis::AnsageFertig);
        }
    }

    // --- Überwachung und Stand --------------------------------------------------------

    fn ueberwachen(&mut self) {
        let mut meldungen = std::mem::take(&mut self.meldungen);
        let fehler = |s: &Spur, text: String| Ereignis::Fehler {
            kennung: Some(s.kennung.clone()),
            text,
        };
        // Ein Fehler, nach dem nichts Spielbares übrig ist, entfernt das Deck.
        let leer = |s: &Spur| s.deck.stand().0 as f64 <= s.pos + s.rate;
        if let Some((s, seit)) = &self.start {
            // Hat er noch Gepuffertes, meldet er sich erst, wenn das gespielt ist.
            if leer(s)
                && let Some(t) = s.deck.fehler()
            {
                meldungen.push(fehler(s, t));
                self.start = None;
            } else if s.nur_mit_daten && seit.elapsed() > self.geduld && !s.bereit(ANLAUF) {
                // Er löst die Mischung nie ab; sie läuft einfach weiter.
                meldungen.push(fehler(s, KEINE_DATEN.into()));
                self.start = None;
            }
        }
        // Ein vorbereitetes Deck meldet sofort, ein schon hörbares Ziel erst ausgespielt.
        if let Some(s) = &self.naechste
            && (self.mischung.is_none() || s.ausgespielt())
            && let Some(t) = s.deck.fehler()
        {
            meldungen.push(fehler(s, t));
            if leer(s) {
                self.naechste = None;
                self.plan = None;
                if self.mischung.take().is_some()
                    && let Some(a) = &mut self.aktuell
                {
                    let tempo = a.tempo();
                    a.fahren(0.0, tempo, 1.0, 0.6 * a.rate);
                    a.bass = Bass::neu(self.rate);
                }
            }
        }
        if let Some(s) = &self.danach
            && let Some(t) = s.deck.fehler()
        {
            meldungen.push(fehler(s, t));
            self.danach = None;
        }
        // Der Nachfolger blieb am Titelende zu lange ohne Daten.
        if self.wartet_seit.is_some_and(|w| w.elapsed() > self.geduld) {
            self.wartet_seit = None;
            if let Some(s) = self.naechste.take() {
                meldungen.push(fehler(&s, KEINE_DATEN.into()));
                self.plan = None;
            }
        }
        if let Some(a) = &mut self.aktuell {
            // Erst wenn der Puffer leer gespielt ist: Bis dahin läuft die Musik ja.
            if a.ausgespielt()
                && let Some(t) = a.deck.fehler()
            {
                meldungen.push(fehler(a, t));
            }
            if a.hungert_seit.is_some_and(|s| s.elapsed() > self.geduld) {
                a.hungert_seit = None;
                meldungen.push(fehler(a, KEINE_DATEN.into()));
                a.deck.aufgeben();
            }
            if !a.bald_gemeldet
                && a.klang_ende()
                    .is_some_and(|e| e - a.pos <= BALD_SEKUNDEN * a.rate)
            {
                a.bald_gemeldet = true;
                meldungen.push(Ereignis::BaldZuEnde(a.kennung.clone()));
            }
        }
        self.meldungen = meldungen;
    }

    fn veroeffentlichen(&mut self) {
        let hz = self.hz();
        let pause = self.geteilt.regler.pause.load(Ordering::Relaxed);
        let a = self.aktuell.as_ref();
        let n = self.naechste.as_ref();
        let stand = Stand {
            aktuell: a.map(|s| s.kennung.clone()),
            position: a.map_or(0.0, |s| s.pos.max(0.0) / hz),
            dauer: a.map_or(0.0, Spur::dauer_sekunden),
            naechster: n.map(|s| s.kennung.clone()),
            naechster_bereit: n.is_some_and(|s| s.bereit(1.0)),
            naechste_position: n.map_or(0.0, |s| s.pos.max(0.0) / hz),
            mischung: self.mischung.as_ref().map(|m| f64::from(m.anteil())),
            tempo: a.map_or(1.0, Spur::tempo),
            spielt: !pause && self.strom.is_some() && (a.is_some() || self.start.is_some()),
            laedt: self.start.is_some()
                || self.wartet_seit.is_some()
                || a.is_some_and(|s| s.hungert_seit.is_some()),
            ansage: self.gesprochen.is_some() || !self.ansagen.is_empty(),
            pegel: [0.0; 2],
            baender: [0.0; baender::ANZAHL],
            geraet: self.geraet.clone(),
        };
        let nummern = [a.map_or(0, |s| s.nr), n.map_or(0, |s| s.nr)];
        let mut lage = sperren(&self.geteilt.lage);
        lage.stand = stand;
        lage.rate = hz;
        lage.nummern = nummern;
        drop(lage);
        for e in self.meldungen.drain(..) {
            // Niemand mehr da, der zuhört: egal.
            let _ = self.ereignisse.send(e);
        }
    }
}

fn umrechnen(pcm: &[Rahmen], von: u32, nach: u32) -> Vec<Rahmen> {
    let Ok(mut u) = Umrechner::neu(von, nach) else {
        return Vec::new();
    };
    let mut aus = Vec::new();
    u.schieben(pcm, &mut aus);
    u.abschliessen(&mut aus);
    aus
}

//! Der Tonrückruf und die stumme Prüfausgabe.
//!
//! [`Rueckruf::fuellen`] läuft im Echtzeit-Faden des Geräts: Er liest nur aus dem
//! Ringpuffer und aus Atomics, fordert keinen Speicher an und sperrt nichts.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rtrb::Consumer;

use crate::sperren;

/// Länge der Rampen im Rückruf in Sekunden.
const RAMPE: f32 = 0.012;

/// Aussetzer: der Ring lief mitten im Spielen leer.
static UNTERLAEUFE: AtomicU64 = AtomicU64::new(0);

/// Wie oft seit Programmstart der Ton mitten im Spielen ausgesetzt hat.
pub fn unterlaeufe() -> u64 {
    UNTERLAEUFE.load(Ordering::Relaxed)
}

/// Werte, die Spieler, Mischfaden und Rückruf teilen.
pub(crate) struct Regler {
    pub lautstaerke: AtomicU32,
    pub pause: AtomicBool,
    /// Aus dem Ring genommene Rahmen, über alle Ströme fortlaufend.
    pub gelesen: AtomicU64,
    /// Zeitpunkt des letzten Lesens in ns seit `beginn`.
    pub gelesen_um: AtomicU64,
    /// Rahmen davor sind veraltet (Sprung, neuer Titel).
    pub verwerfen_bis: AtomicU64,
    /// Ausgabelatenz in ns.
    pub latenz: AtomicU64,
    pub pegel: [AtomicU32; 2],
    /// Der Mischfaden hat etwas zu liefern.
    pub aktiv: AtomicBool,
    /// Prüfläufe: Alles läuft wie sonst, aber ans Gerät gehen nur Nullen.
    pub lautlos: AtomicBool,
    pub beginn: Instant,
}

impl Default for Regler {
    fn default() -> Self {
        Self {
            lautstaerke: AtomicU32::new(1.0f32.to_bits()),
            pause: AtomicBool::new(false),
            gelesen: AtomicU64::new(0),
            gelesen_um: AtomicU64::new(0),
            verwerfen_bis: AtomicU64::new(0),
            latenz: AtomicU64::new(0),
            pegel: Default::default(),
            aktiv: AtomicBool::new(false),
            lautlos: AtomicBool::new(false),
            beginn: Instant::now(),
        }
    }
}

impl Regler {
    fn laut(&self) -> f32 {
        f32::from_bits(self.lautstaerke.load(Ordering::Relaxed))
    }
}

pub(crate) struct Rueckruf {
    /// Verschachtelt stereo.
    ring: Consumer<f32>,
    regler: Arc<Regler>,
    gelesen: u64,
    schritt: f32,
    pause_faktor: f32,
    /// Einblenden nach verworfenen Rahmen.
    blende: f32,
    laut: f32,
    /// Der vorige Aufruf war vollständig.
    voll: bool,
}

impl Rueckruf {
    pub fn neu(ring: Consumer<f32>, regler: Arc<Regler>, rate: u32) -> Self {
        let gelesen = regler.gelesen.load(Ordering::Acquire);
        let laut = regler.laut();
        Self {
            ring,
            regler,
            gelesen,
            schritt: 1.0 / (RAMPE * rate as f32),
            pause_faktor: 1.0,
            blende: 0.0,
            laut,
            voll: false,
        }
    }

    /// Füllt `ziel` (stereo verschachtelt) und gibt zurück, wie viele Rahmen aus dem
    /// Ring stammen; der Rest ist Stille.
    pub fn fuellen(&mut self, ziel: &mut [f32]) -> usize {
        let pause = self.regler.pause.load(Ordering::Relaxed);
        let laut_ziel = self.regler.laut();
        let verwerfen = self.regler.verwerfen_bis.load(Ordering::Acquire);
        let rahmen = ziel.len() / 2;
        let mut da = self.ring.slots() / 2;
        let mut n = 0;
        let mut spitze = [0.0f32; 2];
        if self.gelesen < verwerfen {
            let veraltet = usize::try_from(verwerfen - self.gelesen).unwrap_or(usize::MAX);
            // Hörbares kurz ausblenden, den Rest überspringen.
            if self.pause_faktor > 0.0 && self.blende > 0.0 {
                let k = ((self.blende / self.schritt) as usize)
                    .min(veraltet)
                    .min(rahmen)
                    .min(da);
                if let Ok(teil) = self.ring.read_chunk(2 * k) {
                    let (a, b) = teil.as_slices();
                    let mut werte = a.iter().chain(b);
                    let fall = self.blende / (k.max(1)) as f32;
                    for r in ziel.as_chunks_mut::<2>().0.iter_mut().take(k) {
                        self.blende = (self.blende - fall).max(0.0);
                        let g = self.blende * self.pause_faktor * self.laut;
                        for (kanal, x) in r.iter_mut().enumerate() {
                            *x = werte.next().copied().unwrap_or(0.0) * g;
                            spitze[kanal] = spitze[kanal].max(x.abs());
                        }
                    }
                    teil.commit_all();
                    n = k;
                    self.gelesen += k as u64;
                    da -= k;
                }
            }
            let weg = usize::try_from(verwerfen - self.gelesen)
                .unwrap_or(usize::MAX)
                .min(da);
            if let Ok(teil) = self.ring.read_chunk(2 * weg) {
                teil.commit_all();
                self.gelesen += weg as u64;
                da -= weg;
            }
            self.blende = 0.0;
        }
        if self.gelesen >= verwerfen {
            let k = da.min(rahmen - n);
            if let Ok(teil) = self.ring.read_chunk(2 * k) {
                let (a, b) = teil.as_slices();
                let mut werte = a.iter().chain(b);
                let mut genommen = 0;
                for r in ziel[2 * n..].as_chunks_mut::<2>().0.iter_mut().take(k) {
                    if pause && self.pause_faktor <= 0.0 {
                        break;
                    }
                    let richtung = if pause { -self.schritt } else { self.schritt };
                    self.pause_faktor = (self.pause_faktor + richtung).clamp(0.0, 1.0);
                    self.blende = (self.blende + self.schritt).min(1.0);
                    self.laut += (laut_ziel - self.laut) * (self.schritt * 4.0).min(1.0);
                    let g = self.pause_faktor * self.blende * self.laut;
                    for (kanal, x) in r.iter_mut().enumerate() {
                        *x = werte.next().copied().unwrap_or(0.0) * g;
                        spitze[kanal] = spitze[kanal].max(x.abs());
                    }
                    genommen += 1;
                }
                teil.commit(2 * genommen);
                n += genommen;
                self.gelesen += genommen as u64;
            }
        }
        // Nur der Beginn einer Lücke zählt; nach Sprüngen ist sie gewollt.
        let ohne_sprung = self.gelesen >= verwerfen && !pause;
        if self.voll && ohne_sprung && n < rahmen && self.regler.aktiv.load(Ordering::Relaxed) {
            UNTERLAEUFE.fetch_add(1, Ordering::Relaxed);
        }
        self.voll = n == rahmen && !pause;
        ziel[2 * n..].fill(0.0);
        for (kanal, s) in spitze.into_iter().enumerate() {
            self.regler.pegel[kanal].store(s.to_bits(), Ordering::Relaxed);
        }
        self.regler.gelesen.store(self.gelesen, Ordering::Release);
        if n > 0 {
            let jetzt = self.regler.beginn.elapsed().as_nanos() as u64;
            self.regler.gelesen_um.store(jetzt, Ordering::Relaxed);
        }
        // Zuletzt, nach Pegel und Zählern: Lautstärke und Ansagen ändern daran nichts.
        if self.regler.lautlos.load(Ordering::Relaxed) {
            ziel.fill(0.0);
        }
        n
    }
}

/// Ein offener Ausgabestrom; Fallenlassen schließt ihn.
pub(crate) trait Strom {
    fn verloren(&self) -> bool;
}

pub(crate) trait Geraetezugang {
    /// Name und Abtastrate des Standardgeräts.
    fn standard(&mut self) -> Result<(String, u32), String>;
    fn oeffnen(&mut self, rueckruf: Rueckruf) -> Result<Box<dyn Strom>, String>;
}

/// Bekommt das gemischte Signal der stummen Ausgabe (stereo verschachtelt, Abtastrate).
pub type Abgriff = Box<dyn FnMut(&[f32], u32) + Send>;

/// Stellt Gerätewechsel für die stumme Ausgabe nach.
#[derive(Clone)]
pub struct Pruefgeraet(Arc<Mutex<Option<u32>>>);

impl Default for Pruefgeraet {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Some(48_000))))
    }
}

impl Pruefgeraet {
    /// `None` = Gerät weg, sonst ein Gerät mit dieser Abtastrate.
    pub fn setzen(&self, rate: Option<u32>) {
        *sperren(&self.0) = rate;
    }

    fn rate(&self) -> Option<u32> {
        *sperren(&self.0)
    }
}

pub(crate) struct Stumm {
    pub tempo: f64,
    pub geraet: Pruefgeraet,
    pub abgriff: Option<Arc<Mutex<Abgriff>>>,
}

struct StummStrom {
    geraet: Pruefgeraet,
    rate: u32,
    ende: Arc<AtomicBool>,
    faden: Option<std::thread::JoinHandle<()>>,
}

impl Strom for StummStrom {
    fn verloren(&self) -> bool {
        self.geraet.rate() != Some(self.rate)
    }
}

impl Drop for StummStrom {
    fn drop(&mut self) {
        self.ende.store(true, Ordering::Relaxed);
        if let Some(f) = self.faden.take() {
            let _ = f.join();
        }
    }
}

impl Geraetezugang for Stumm {
    fn standard(&mut self) -> Result<(String, u32), String> {
        match self.geraet.rate() {
            Some(rate) => Ok(("Stumm".into(), rate)),
            None => Err("kein Gerät".into()),
        }
    }

    fn oeffnen(&mut self, mut rueckruf: Rueckruf) -> Result<Box<dyn Strom>, String> {
        let (_, rate) = self.standard()?;
        let ende = Arc::new(AtomicBool::new(false));
        let (aus, abgriff) = (ende.clone(), self.abgriff.clone());
        let tempo = if self.tempo > 0.0 { self.tempo } else { 1.0 };
        let faden = std::thread::Builder::new()
            .name("djqwen-stumm".into())
            .spawn(move || {
                let block = rate as usize / 100;
                let mut puffer = vec![0.0f32; 2 * block];
                let mut faellig = Instant::now();
                while !aus.load(Ordering::Relaxed) {
                    let n = rueckruf.fuellen(&mut puffer);
                    if n == 0 {
                        std::thread::sleep(Duration::from_millis(1));
                        faellig = Instant::now();
                        continue;
                    }
                    if let Some(a) = &abgriff {
                        sperren(a)(&puffer[..2 * n], rate);
                    }
                    faellig += Duration::from_secs_f64(n as f64 / f64::from(rate) / tempo);
                    let jetzt = Instant::now();
                    if faellig > jetzt {
                        std::thread::sleep(faellig - jetzt);
                    } else if jetzt - faellig > Duration::from_millis(100) {
                        faellig = jetzt;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Box::new(StummStrom {
            geraet: self.geraet.clone(),
            rate,
            ende,
            faden: Some(faden),
        }))
    }
}

/// Platzhalter, wo es keine Tonausgabe gibt.
#[cfg(not(target_os = "macos"))]
pub(crate) struct Ohne;

#[cfg(not(target_os = "macos"))]
impl Geraetezugang for Ohne {
    fn standard(&mut self) -> Result<(String, u32), String> {
        Err("kein Gerät (Tonausgabe gibt es nur unter macOS)".into())
    }

    fn oeffnen(&mut self, _: Rueckruf) -> Result<Box<dyn Strom>, String> {
        Err("kein Gerät".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rueckruf_rampt_bei_pause_und_ueberspringt_veraltetes() {
        let (mut ein, aus) = rtrb::RingBuffer::new(2 * 48_000);
        let regler = Arc::new(Regler::default());
        let mut r = Rueckruf::neu(aus, regler.clone(), 48_000);
        let fuelle = |ein: &mut rtrb::Producer<f32>, n: usize, wert: f32| {
            for _ in 0..2 * n {
                ein.push(wert).unwrap();
            }
        };
        let mut alles = Vec::new();
        let mut block = vec![0.0; 960];
        let mut hole = |r: &mut Rueckruf, alles: &mut Vec<f32>| {
            let n = r.fuellen(&mut block);
            alles.extend(block[..2 * n].iter().step_by(2));
            n
        };
        fuelle(&mut ein, 4800, 0.5);
        hole(&mut r, &mut alles);
        hole(&mut r, &mut alles);
        regler.pause.store(true, Ordering::Relaxed);
        hole(&mut r, &mut alles);
        hole(&mut r, &mut alles);
        assert_eq!(hole(&mut r, &mut alles), 0);
        regler.pause.store(false, Ordering::Relaxed);
        hole(&mut r, &mut alles);
        // Sprung: alles bisher Geschriebene verfällt.
        regler.verwerfen_bis.store(4800, Ordering::Release);
        fuelle(&mut ein, 4800, -0.5);
        for _ in 0..12 {
            hole(&mut r, &mut alles);
        }
        assert_eq!(regler.gelesen.load(Ordering::Relaxed), 9600);
        let sprung = alles
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        assert!(sprung < 0.01, "{sprung}");
        assert!(alles.ends_with(&[-0.5]));
    }
}

#[cfg(test)]
mod lautlos_tests {
    use super::*;

    #[test]
    fn lautlos_gibt_nur_nullen_aus_und_zaehlt_sonst_wie_immer() {
        for lautlos in [false, true] {
            let regler = Arc::new(Regler::default());
            regler.lautlos.store(lautlos, Ordering::Relaxed);
            let (mut rein, raus) = rtrb::RingBuffer::new(4096);
            for _ in 0..4096 {
                rein.push(0.8).unwrap();
            }
            let mut r = Rueckruf::neu(raus, regler.clone(), 48_000);
            // Auch volle Lautstärke ändert nichts.
            regler
                .lautstaerke
                .store(1.0f32.to_bits(), Ordering::Relaxed);
            let mut ziel = [0.5f32; 2048];
            assert_eq!(r.fuellen(&mut ziel), 1024);
            assert_eq!(ziel.iter().all(|x| *x == 0.0), lautlos);
            assert_eq!(regler.gelesen.load(Ordering::Relaxed), 1024);
            assert!(f32::from_bits(regler.pegel[0].load(Ordering::Relaxed)) > 0.5);
        }
    }
}

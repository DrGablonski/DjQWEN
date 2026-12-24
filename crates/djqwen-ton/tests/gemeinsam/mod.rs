//! Erzeugte Prüfstücke und Hilfen rund um den stummen Spieler.

#![allow(dead_code)]

use std::f64::consts::TAU;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djqwen_modell::{Analyse, Tonstrom};
use djqwen_ton::{Ereignis, Ladung, Pruefgeraet, Spieler, Stand, analysieren};

/// Wie das Prüfgerät: So muss der unoptimierte Testbau nicht umrechnen (dort zehnmal
/// langsamer), und die Zeitmessungen bleiben stabil.
pub const RATE: u32 = 48_000;

/// Ein Stück aus Bassdrum, Klick, Bass und Akkorden.
#[derive(Clone, Copy)]
pub struct Stueck {
    pub bpm: f64,
    /// Zeit des ersten Taktanfangs.
    pub erster: f64,
    pub dauer: f64,
    /// Grundton (0 = C) und Tongeschlecht.
    pub grundton: u8,
    pub moll: bool,
    /// Tonhöhe des Klicks, damit sich zwei Decks trennen lassen.
    pub klick_hz: f64,
    /// Leise Takte am Anfang und Ende.
    pub vorspiel: usize,
    pub ausklang: usize,
    pub laut: f64,
    /// Schwankung des Tempos wie bei einem Schlagzeuger ohne Klick (Anteil).
    pub drift: f64,
}

impl Default for Stueck {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            erster: 0.25,
            dauer: 30.0,
            grundton: 9,
            moll: true,
            klick_hz: 3000.0,
            vorspiel: 0,
            ausklang: 0,
            laut: 1.0,
            drift: 0.0,
        }
    }
}

fn hz(halbton: i32) -> f64 {
    // Halbton 0 = c (130,8 Hz).
    130.812_782_65 * 2f64.powf(f64::from(halbton) / 12.0)
}

impl Stueck {
    pub fn mono(&self) -> Vec<f32> {
        let rate = f64::from(RATE);
        let mut x = vec![0.0f64; (self.dauer * rate) as usize];
        let schlag = 60.0 / self.bpm;
        let takte = ((self.dauer - self.erster) / (4.0 * schlag)).ceil() as usize;
        let mut ton = |von: f64, lang: f64, f: f64, a: f64, abfall: f64| {
            let start = (von * rate).round() as usize;
            for i in 0..(lang * rate) as usize {
                let Some(z) = x.get_mut(start + i) else { break };
                let t = i as f64 / rate;
                let kante = (t / 0.001).min(1.0) * ((lang - t) / 0.004).clamp(0.0, 1.0);
                *z += a * (TAU * f * t).sin() * (-t / abfall).exp() * kante;
            }
        };
        // Stufen der Folge i – iv – v – i bzw. I – IV – V – I.
        let stufen = [0, 5, 7, 0];
        for takt in 0..takte {
            let zeit = |s: usize| {
                let k = (4 * takt + s) as f64;
                self.erster + schlag * (k + 8.0 * self.drift * (k / 8.0).sin())
            };
            let anfang = zeit(0);
            let leise = takt < self.vorspiel || takt + self.ausklang >= takte;
            let p = if leise { 0.12 } else { 1.0 } * self.laut;
            let stufe = stufen[takt % 4];
            let grund = i32::from(self.grundton) + stufe;
            // In Moll bleibt die Dominante Moll (natürliches Moll).
            let terz = if self.moll { 3 } else { 4 };
            for n in [0, terz, 7] {
                ton(
                    anfang,
                    zeit(4) - anfang - 0.01,
                    hz(grund + n + 12),
                    0.05 * p,
                    8.0,
                );
            }
            for s in 0..4 {
                let t = zeit(s);
                let eins = if s == 0 { 1.0 } else { 0.6 };
                ton(t, 0.12, 55.0, 0.45 * p * eins, 0.04);
                ton(t, 0.02, self.klick_hz, 0.25 * p * eins, 0.004);
                ton(t, schlag * 0.9, hz(grund - 12), 0.12 * p, 0.6);
            }
        }
        x.into_iter().map(|v| v as f32).collect()
    }

    pub fn wav(&self) -> Vec<u8> {
        wav(&self.mono(), RATE)
    }
}

pub fn wav(mono: &[f32], rate: u32) -> Vec<u8> {
    let daten = (mono.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + daten as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + daten).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&daten.to_le_bytes());
    for &x in mono {
        w.extend_from_slice(&((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    w
}

pub fn strom(daten: Vec<u8>) -> Box<dyn Tonstrom> {
    Box::new(Cursor::new(daten))
}

pub fn untersuchen(daten: &[u8]) -> Analyse {
    analysieren(strom(daten.to_vec()), "wav", &|_| true).expect("Analyse")
}

pub fn ladung(kennung: &str, daten: Vec<u8>, analyse: Option<Analyse>) -> Ladung {
    Ladung {
        kennung: kennung.into(),
        strom: strom(daten),
        format: "wav".into(),
        dauer: 0.0,
        analyse: analyse.map(Arc::new),
        lufs: Some(-14.0),
        ab: 0.0,
    }
}

/// Gleichmäßiger Ton, an dem jeder Sprung auffällt.
pub fn sinus(hz: f64, sekunden: f64, a: f64) -> Vec<u8> {
    sinus_mit(RATE, hz, sekunden, a)
}

pub fn sinus_mit(rate: u32, hz: f64, sekunden: f64, a: f64) -> Vec<u8> {
    let mono: Vec<f32> = (0..(sekunden * f64::from(rate)) as usize)
        .map(|i| (a * (TAU * hz * i as f64 / f64::from(rate)).sin()) as f32)
        .collect();
    wav(&mono, rate)
}

#[derive(Default)]
pub struct Mitschnitt {
    /// Linker Kanal.
    pub links: Vec<f32>,
    pub spitze: f32,
}

pub struct Pruefstand {
    pub spieler: Spieler,
    pub geraet: Pruefgeraet,
    pub ton: Arc<Mutex<Mitschnitt>>,
    pub ereignisse: Vec<Ereignis>,
}

impl Pruefstand {
    pub fn neu(tempo: f64) -> Self {
        let ton = Arc::new(Mutex::new(Mitschnitt::default()));
        let ziel = ton.clone();
        let (spieler, geraet) = Spieler::mit_abgriff(
            tempo,
            Box::new(move |x, _| {
                let mut m = ziel.lock().unwrap();
                m.spitze = x.iter().fold(m.spitze, |a, v| a.max(v.abs()));
                m.links.extend(x.iter().step_by(2));
            }),
        );
        Self {
            spieler,
            geraet,
            ton,
            ereignisse: Vec::new(),
        }
    }

    pub fn sammeln(&mut self) {
        while let Some(e) = self.spieler.ereignis() {
            self.ereignisse.push(e);
        }
    }

    /// Wartet, bis die Bedingung gilt; nach 20 s ist der Test gescheitert.
    pub fn bis(&mut self, was: &str, mut gilt: impl FnMut(&Stand, &[Ereignis]) -> bool) -> Stand {
        let ab = Instant::now();
        loop {
            self.sammeln();
            let s = self.spieler.stand();
            if gilt(&s, &self.ereignisse) {
                return s;
            }
            assert!(
                ab.elapsed() < Duration::from_secs(20),
                "Zeit abgelaufen bei „{was}“: {s:?}\n{:?}",
                self.ereignisse
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn warten(&mut self, millis: u64) {
        std::thread::sleep(Duration::from_millis(millis));
        self.sammeln();
    }

    pub fn hat(&self, e: &Ereignis) -> bool {
        self.ereignisse.contains(e)
    }

    pub fn links(&self) -> Vec<f32> {
        self.ton.lock().unwrap().links.clone()
    }

    /// Mitschnitt ohne die Stille, während der erste Titel lädt.
    pub fn ab_ton(&self) -> Vec<f32> {
        let x = self.links();
        let ab = x.iter().position(|v| v.abs() > 1e-4).unwrap_or(0);
        x[ab..].to_vec()
    }

    pub fn spitze(&self) -> f32 {
        self.ton.lock().unwrap().spitze
    }
}

/// Größter Unterschied benachbarter Werte.
pub fn groesster_sprung(x: &[f32]) -> (f32, usize) {
    x.windows(2)
        .enumerate()
        .map(|(i, w)| ((w[1] - w[0]).abs(), i))
        .fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a })
}

/// Längster Abschnitt fast völliger Stille in Rahmen (Rand ausgenommen).
pub fn laengste_luecke(x: &[f32], schwelle: f32) -> usize {
    let von = x.iter().position(|v| v.abs() > schwelle).unwrap_or(0);
    let bis = x.iter().rposition(|v| v.abs() > schwelle).unwrap_or(0);
    let (mut lang, mut jetzt) = (0, 0);
    for v in &x[von..bis] {
        jetzt = if v.abs() <= schwelle { jetzt + 1 } else { 0 };
        lang = lang.max(jetzt);
    }
    lang
}

/// Strom, der langsam liefert oder ab einer Stelle scheitert.
pub struct Stoerstrom {
    pub daten: Cursor<Vec<u8>>,
    /// Ab diesem Byte wird einmal gewartet.
    pub stockt_ab: u64,
    pub stockt: Duration,
    /// Ab diesem Byte schlägt das Lesen fehl.
    pub bricht_ab: u64,
    pub panik: bool,
}

impl Stoerstrom {
    pub fn neu(daten: Vec<u8>) -> Self {
        Self {
            daten: Cursor::new(daten),
            stockt_ab: u64::MAX,
            stockt: Duration::ZERO,
            bricht_ab: u64::MAX,
            panik: false,
        }
    }
}

impl Read for Stoerstrom {
    fn read(&mut self, ziel: &mut [u8]) -> std::io::Result<usize> {
        let ort = self.daten.position();
        assert!(!(self.panik && ort > 1000), "absichtlich");
        // Jeweils nur der Bereich selbst: Beim Öffnen wird auch das Dateiende angelesen.
        if (self.bricht_ab..self.bricht_ab.saturating_add(100_000)).contains(&ort) {
            return Err(std::io::Error::other("Verbindung weg"));
        }
        if (self.stockt_ab..self.stockt_ab.saturating_add(100_000)).contains(&ort) {
            std::thread::sleep(std::mem::take(&mut self.stockt));
        }
        let n = ziel.len().min(4096);
        self.daten.read(&mut ziel[..n])
    }
}

impl Seek for Stoerstrom {
    fn seek(&mut self, ziel: SeekFrom) -> std::io::Result<u64> {
        self.daten.seek(ziel)
    }
}

impl Tonstrom for Stoerstrom {
    fn laenge(&self) -> Option<u64> {
        Some(self.daten.get_ref().len() as u64)
    }
}

//! Bass-Absenkung je Deck und Limiter auf der Summe.

use std::collections::VecDeque;

use crate::dekoder::Rahmen;

/// Decke des Limiters: -1 dBFS.
pub(crate) const DECKE: f32 = 0.891_250_9;

const ECKE_HZ: f64 = 220.0;
/// So weit senkt der Basstausch die Tiefen ab; ganz weg hinterließe hörbare Löcher.
pub(crate) const BASSTAUSCH_DB: f32 = -18.0;

#[derive(Clone, Copy)]
struct Koeffizienten {
    b: [f32; 3],
    a: [f32; 2],
}

/// Zwei Kuhschwanzfilter hintereinander; bei 0 dB sind sie genau durchlässig, so knackt
/// das Zu- und Abschalten nicht.
pub(crate) struct Bass {
    rate: u32,
    db: f32,
    k: Koeffizienten,
    zustand: [[[f32; 2]; 2]; 2],
}

fn tief_kuhschwanz(rate: u32, db: f32) -> Koeffizienten {
    let a = 10f64.powf(f64::from(db) / 40.0);
    let w = std::f64::consts::TAU * ECKE_HZ / f64::from(rate);
    let (sin, cos) = w.sin_cos();
    let alpha = sin / 2.0 * std::f64::consts::SQRT_2;
    let wurzel = 2.0 * a.sqrt() * alpha;
    let a0 = (a + 1.0) + (a - 1.0) * cos + wurzel;
    let b = [
        a * ((a + 1.0) - (a - 1.0) * cos + wurzel),
        2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
        a * ((a + 1.0) - (a - 1.0) * cos - wurzel),
    ];
    let n = [
        -2.0 * ((a - 1.0) + (a + 1.0) * cos),
        (a + 1.0) + (a - 1.0) * cos - wurzel,
    ];
    Koeffizienten {
        b: b.map(|x| (x / a0) as f32),
        a: n.map(|x| (x / a0) as f32),
    }
}

impl Bass {
    pub fn neu(rate: u32) -> Self {
        Self {
            rate,
            db: 0.0,
            k: tief_kuhschwanz(rate, 0.0),
            zustand: [[[0.0; 2]; 2]; 2],
        }
    }

    /// Filtert den Block und gleitet dabei auf `db` (Gesamtabsenkung beider Stufen).
    pub fn filtern(&mut self, block: &mut [Rahmen], db: f32) {
        const STUECK: usize = 64;
        if self.db == 0.0 && db == 0.0 && self.zustand == [[[0.0; 2]; 2]; 2] {
            return;
        }
        let start = self.db;
        let stuecke = block.len().div_ceil(STUECK).max(1);
        for (i, stueck) in block.chunks_mut(STUECK).enumerate() {
            let ziel = start + (db - start) * (i + 1) as f32 / stuecke as f32;
            if ziel != self.db {
                self.db = ziel;
                self.k = tief_kuhschwanz(self.rate, ziel / 2.0);
            }
            let k = self.k;
            for r in stueck {
                for (kanal, x) in r.iter_mut().enumerate() {
                    for stufe in &mut self.zustand {
                        let z = &mut stufe[kanal];
                        let y = k.b[0] * *x + z[0];
                        z[0] = k.b[1] * *x - k.a[0] * y + z[1];
                        z[1] = k.b[2] * *x - k.a[1] * y;
                        *x = y;
                    }
                }
            }
        }
        // Zurück auf durchlässig: Zustand leeren, sobald er nichts mehr beiträgt.
        if self.db == 0.0
            && self
                .zustand
                .as_flattened()
                .as_flattened()
                .iter()
                .all(|z| z.abs() < 1e-4)
        {
            self.zustand = [[[0.0; 2]; 2]; 2];
        }
    }
}

/// Limiter mit Vorausschau: Die Verstärkung ist schon unten, wenn die Spitze ankommt.
pub(crate) struct Limiter {
    /// Vorausschau in Rahmen.
    n: usize,
    verzoegert: VecDeque<Rahmen>,
    /// (Nummer, nötige Verstärkung), aufsteigend nach Verstärkung.
    kleinste: VecDeque<(u64, f32)>,
    mittel: VecDeque<f32>,
    summe: f64,
    haelt: f32,
    erholung: f32,
    nummer: u64,
    /// So viele Rahmen mit Klang stecken noch in der Verzögerung.
    rest: usize,
}

impl Limiter {
    pub fn neu(rate: u32) -> Self {
        let n = (rate as usize / 250).max(2);
        Self {
            n,
            verzoegert: std::iter::repeat_n([0.0; 2], n - 1).collect(),
            kleinste: VecDeque::new(),
            mittel: std::iter::repeat_n(1.0, n).collect(),
            summe: n as f64,
            haelt: 1.0,
            erholung: 1.0 - (-1.0 / (0.15 * rate as f32)).exp(),
            nummer: 0,
            rest: 0,
        }
    }

    pub fn verzoegerung(&self) -> usize {
        self.n - 1
    }

    pub fn hat_rest(&self) -> bool {
        self.rest > 0
    }

    pub fn bearbeiten(&mut self, block: &mut [Rahmen]) {
        for r in block {
            let ein = *r;
            let spitze = ein[0].abs().max(ein[1].abs());
            if spitze > 0.0 {
                self.rest = self.n;
            } else {
                self.rest = self.rest.saturating_sub(1);
            }
            let noetig = if spitze > DECKE { DECKE / spitze } else { 1.0 };
            while self.kleinste.back().is_some_and(|&(_, g)| g >= noetig) {
                self.kleinste.pop_back();
            }
            self.kleinste.push_back((self.nummer, noetig));
            if self.kleinste[0].0 + (self.n as u64) <= self.nummer {
                self.kleinste.pop_front();
            }
            self.nummer += 1;
            let unten = self.kleinste[0].1;
            self.haelt = unten.min(self.haelt + (1.0 - self.haelt) * self.erholung);
            self.summe += f64::from(self.haelt) - f64::from(self.mittel.pop_front().unwrap_or(1.0));
            self.mittel.push_back(self.haelt);
            let g = (self.summe / self.n as f64) as f32;
            self.verzoegert.push_back(ein);
            let aus = self.verzoegert.pop_front().unwrap_or_default();
            // Die Grenze fängt nur Rundungsreste ab.
            *r = aus.map(|x| (x * g).clamp(-DECKE, DECKE));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_haelt_die_decke_ohne_abschneiden() {
        let rate = 48_000;
        let mut l = Limiter::neu(rate);
        let mut block: Vec<Rahmen> = (0..rate)
            .map(|i| {
                let laut = if (10_000..20_000).contains(&i) {
                    2.5
                } else {
                    0.5
                };
                [laut * (i as f32 * 0.05).sin(); 2]
            })
            .collect();
        l.bearbeiten(&mut block);
        assert!(block.iter().all(|r| r[0].abs() <= DECKE + 1e-6));
        // Ohne Vorausschau lägen viele Werte platt an der Decke.
        let platt = block.iter().filter(|r| r[0].abs() > DECKE - 1e-5).count();
        assert!(platt < 400, "{platt}");
        // Leise Stellen bleiben unberührt.
        let v = l.verzoegerung();
        assert!((block[1000 + v][0] - 0.5 * (1000.0 * 0.05f32).sin()).abs() < 1e-6);
    }

    #[test]
    fn bass_bei_null_db_ist_durchlaessig_und_abgesenkt_leise() {
        const TIEF_DB: f32 = -30.0;
        let mut b = Bass::neu(48_000);
        let ton = |hz: f32| -> Vec<Rahmen> {
            (0..48_000)
                .map(|i| [(std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin(); 2])
                .collect()
        };
        let mut x = ton(50.0);
        b.filtern(&mut x, 0.0);
        assert_eq!(x, ton(50.0));
        for (hz, grenze) in [(50.0, 0.05), (4000.0, 1.05)] {
            let mut b = Bass::neu(48_000);
            // Der erste Block gleitet auf den Wert, erst der zweite steht dort.
            b.filtern(&mut ton(hz), TIEF_DB);
            let mut x = ton(hz);
            b.filtern(&mut x, TIEF_DB);
            let spitze = x[24_000..].iter().fold(0.0f32, |m, r| m.max(r[0].abs()));
            assert!(spitze < grenze, "{hz} Hz: {spitze}");
            assert!(hz < 1000.0 || spitze > 0.95);
        }
    }
}

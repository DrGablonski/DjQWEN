//! Tempo ändern bei gleicher Tonhöhe (WSOLA).
//!
//! Je Schritt entsteht ein halbes Fenster: Die natürliche Fortsetzung des vorigen
//! Ausschnitts wird in den Ausschnitt an der Sollstelle übergeblendet, der ihr in einem
//! kleinen Suchbereich am ähnlichsten ist. An Anschlägen wird nicht gesucht, damit die
//! Schläge beider Decks genau aufeinander bleiben.

use std::sync::Arc;

use crate::dekoder::Rahmen;

pub(crate) struct Strecker {
    /// Schrittweite (halbes Fenster) in Rahmen.
    h: usize,
    /// Größte Abweichung von der Sollstelle.
    suche: usize,
    /// Anfang des vorigen Ausschnitts.
    vorige: i64,
    /// Schläge in Rahmen, aufsteigend.
    schlaege: Arc<[f64]>,
    blende: Vec<f32>,
    ziel: Vec<Rahmen>,
    feld: Vec<Rahmen>,
    mono_ziel: Vec<f32>,
    mono_feld: Vec<f32>,
}

impl Strecker {
    pub fn neu(rate: u32, ab: i64, schlaege: Arc<[f64]>) -> Self {
        let h = (rate as usize / 50).max(64);
        let suche = h / 2;
        let blende = (0..h)
            .map(|i| {
                let x = std::f32::consts::PI * (i as f32 + 0.5) / h as f32;
                0.5 - 0.5 * x.cos()
            })
            .collect();
        Self {
            h,
            suche,
            vorige: ab - h as i64,
            schlaege,
            blende,
            ziel: vec![[0.0; 2]; h],
            feld: vec![[0.0; 2]; 2 * suche + 2 * h],
            mono_ziel: vec![0.0; h],
            mono_feld: vec![0.0; 2 * suche + 2 * h],
        }
    }

    pub fn schritt_laenge(&self) -> usize {
        self.h
    }

    /// Wo die natürliche Fortsetzung beginnt: Von hier kann ohne Naht direkt gelesen werden.
    pub fn fortsetzung(&self) -> i64 {
        self.vorige + self.h as i64
    }

    /// So weit muss gepuffert sein, um an `soll` weiterzumachen.
    pub fn braucht_bis(&self, soll: f64) -> i64 {
        (soll.round() as i64 + (self.suche + 2 * self.h) as i64)
            .max(self.fortsetzung() + self.h as i64)
    }

    fn am_schlag(&self, soll: i64) -> bool {
        let von = soll as f64 - 0.25 * self.h as f64;
        let i = self.schlaege.partition_point(|&t| t < von);
        self.schlaege
            .get(i)
            .is_some_and(|&t| t <= soll as f64 + 2.0 * self.h as f64)
    }

    /// Erzeugt die nächsten `schritt_laenge()` Rahmen; `soll` ist die Stelle, an der sie
    /// beginnen sollten. `lesen` füllt ab einer Stelle.
    pub fn schritt(
        &mut self,
        soll: f64,
        lesen: impl Fn(i64, &mut [Rahmen]),
        aus: &mut Vec<Rahmen>,
    ) {
        let h = self.h;
        let soll = soll.round() as i64;
        lesen(self.fortsetzung(), &mut self.ziel);
        lesen(soll - self.suche as i64, &mut self.feld);
        let natuerlich = self.fortsetzung() - soll;
        let delta = if natuerlich.abs() <= 1 {
            natuerlich
        } else {
            for (m, r) in self.mono_feld.iter_mut().zip(&self.feld) {
                *m = r[0] + r[1];
            }
            for (m, r) in self.mono_ziel.iter_mut().zip(&self.ziel) {
                *m = r[0] + r[1];
            }
            if self.am_schlag(soll) || anschlag(&self.mono_feld[self.suche..self.suche + 2 * h]) {
                0
            } else {
                self.beste_abweichung()
            }
        };
        let beginn = (self.suche as i64 + delta) as usize;
        aus.extend(
            self.ziel
                .iter()
                .zip(&self.feld[beginn..beginn + h])
                .zip(&self.blende)
                .map(|((a, b), &w)| [a[0] * (1.0 - w) + b[0] * w, a[1] * (1.0 - w) + b[1] * w]),
        );
        self.vorige = soll + delta;
    }

    fn guete(&self, delta: i64, schritt: usize) -> f32 {
        let ab = (self.suche as i64 + delta) as usize;
        let teil = &self.mono_feld[ab..ab + self.h];
        let (mut k, mut e) = (0.0f32, 1e-9f32);
        for (a, b) in self
            .mono_ziel
            .iter()
            .step_by(schritt)
            .zip(teil.iter().step_by(schritt))
        {
            k += a * b;
            e += b * b;
        }
        // Bei Gleichstand lieber nah an der Sollstelle bleiben.
        k / e.sqrt() * (1.0 - 0.05 * delta.unsigned_abs() as f32 / self.suche as f32)
    }

    /// Erst grob, dann um den besten Treffer fein.
    fn beste_abweichung(&self) -> i64 {
        let s = self.suche as i64;
        let mut bester = (0i64, self.guete(0, 4));
        for delta in (-s..=s).step_by(4) {
            let g = self.guete(delta, 4);
            if g > bester.1 {
                bester = (delta, g);
            }
        }
        let grob = bester.0;
        bester.1 = self.guete(grob, 2);
        for delta in (grob - 3).max(-s)..=(grob + 3).min(s) {
            let g = self.guete(delta, 2);
            if g > bester.1 {
                bester = (delta, g);
            }
        }
        bester.0
    }
}

/// Plötzlicher Anstieg der Höhen innerhalb des Ausschnitts.
fn anschlag(mono: &[f32]) -> bool {
    const TEILE: usize = 16;
    let n = mono.len() / TEILE;
    if n < 2 {
        return false;
    }
    let mut mittel = 0.0f32;
    for (i, teil) in mono.chunks_exact(n).take(TEILE).enumerate() {
        // Die erste Differenz unterdrückt Bässe, deren Schwingungen sonst mitzählten.
        let e = teil.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / n as f32;
        if i >= 2 && e > 1e-4 && e > 8.0 * mittel / i as f32 {
            return true;
        }
        mittel += e;
    }
    false
}

//! Frequenzbänder des gemischten Signals für die LED-Anzeige.

use std::f32::consts::TAU;
use std::sync::Arc;

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};

use crate::dekoder::Rahmen;

pub(crate) const ANZAHL: usize = 24;
const VON_HZ: f64 = 40.0;
const BIS_HZ: f64 = 14_000.0;
/// Anhebung je Oktave um 1 kHz, weil Musik zu den Höhen hin leiser wird.
const KIPPUNG_DB: f32 = 2.5;
/// Pegelbereich der Anzeige (0 dB = Sinus mit Vollaussteuerung).
const UNTEN_DB: f32 = -54.0;
const OBEN_DB: f32 = -6.0;

/// Fensterlänge in Rahmen: rund 40 ms.
pub(crate) fn fenster_laenge(rate: f64) -> usize {
    ((rate * 0.04) as usize).next_power_of_two()
}

pub(crate) struct Baender {
    fft: Arc<dyn RealToComplex<f32>>,
    fenster: Vec<f32>,
    /// Ringpuffer der letzten Rahmen (mono).
    ton: Vec<f32>,
    stelle: usize,
    zeit: Vec<f32>,
    spektrum: Vec<Complex<f32>>,
    arbeit: Vec<Complex<f32>>,
    /// Je Band: erster Bin und Gewicht der folgenden Bins.
    anteile: Vec<(usize, Vec<f32>)>,
    kippung: [f32; ANZAHL],
}

impl Baender {
    pub fn neu(rate: u32) -> Baender {
        let n = fenster_laenge(f64::from(rate));
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
        let je_bin = f64::from(rate) / n as f64;
        let grenze = |i: usize| VON_HZ * (BIS_HZ / VON_HZ).powf(i as f64 / ANZAHL as f64);
        let anteile = (0..ANZAHL)
            .map(|i| {
                // Schmale Bänder unten bekommen den passenden Teil eines Bins.
                let (lo, hi) = (grenze(i) / je_bin, grenze(i + 1) / je_bin);
                let erster = (lo + 0.5) as usize;
                let letzter = ((hi + 0.5) as usize).min(n / 2);
                let gewichte = (erster..=letzter)
                    .map(|k| (hi.min(k as f64 + 0.5) - lo.max(k as f64 - 0.5)).max(0.0) as f32)
                    .collect();
                (erster, gewichte)
            })
            .collect();
        Baender {
            fenster: (0..n)
                .map(|i| 0.5 - 0.5 * (TAU * i as f32 / n as f32).cos())
                .collect(),
            ton: vec![0.0; n],
            stelle: 0,
            zeit: fft.make_input_vec(),
            spektrum: fft.make_output_vec(),
            arbeit: fft.make_scratch_vec(),
            kippung: std::array::from_fn(|i| {
                let mitte = (grenze(i) * grenze(i + 1)).sqrt();
                KIPPUNG_DB * (mitte / 1000.0).log2() as f32
            }),
            anteile,
            fft,
        }
    }

    /// Nimmt neue Rahmen auf und gibt die Bänder (0..1) der letzten Fensterlänge zurück.
    pub fn messen(&mut self, neu: &[Rahmen]) -> [f32; ANZAHL] {
        let n = self.ton.len();
        for r in neu {
            self.ton[self.stelle] = 0.5 * (r[0] + r[1]);
            self.stelle = (self.stelle + 1) % n;
        }
        let (neuer, aelter) = self.ton.split_at(self.stelle);
        for ((z, x), w) in self
            .zeit
            .iter_mut()
            .zip(aelter.iter().chain(neuer))
            .zip(&self.fenster)
        {
            *z = x * w;
        }
        let ergebnis =
            self.fft
                .process_with_scratch(&mut self.zeit, &mut self.spektrum, &mut self.arbeit);
        if ergebnis.is_err() {
            return [0.0; ANZAHL];
        }
        // Summe der Leistung eines Sinus mit Amplitude 1 im Hann-Fenster.
        let voll = 1.5 * (n as f32 / 4.0).powi(2);
        std::array::from_fn(|i| {
            let (erster, gewichte) = &self.anteile[i];
            let leistung: f32 = gewichte
                .iter()
                .zip(self.spektrum.iter().skip(*erster))
                .map(|(g, x)| g * x.norm_sqr())
                .sum();
            let db = 10.0 * (leistung / voll + 1e-12).log10() + self.kippung[i];
            ((db - UNTEN_DB) / (OBEN_DB - UNTEN_DB)).clamp(0.0, 1.0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(hz: f64) -> usize {
        ((hz / VON_HZ).ln() / (BIS_HZ / VON_HZ).ln() * ANZAHL as f64) as usize
    }

    #[test]
    fn sinus_landet_im_richtigen_band() {
        for rate in [44_100u32, 48_000, 96_000] {
            for hz in [100.0, 440.0, 1000.0, 5000.0, 12_000.0] {
                let ton: Vec<Rahmen> = (0..8192)
                    .map(|i| [(TAU as f64 * hz * i as f64 / f64::from(rate)).sin() as f32 * 0.3; 2])
                    .collect();
                let b = Baender::neu(rate).messen(&ton);
                let laut = (0..ANZAHL).max_by(|&x, &y| b[x].total_cmp(&b[y])).unwrap();
                assert!(laut.abs_diff(band(hz)) <= 1, "{rate} {hz}: {laut} {b:?}");
                assert!(b[laut] > 0.5, "{rate} {hz}: {b:?}");
                let fern = (laut + ANZAHL / 2) % ANZAHL;
                assert!(b[fern] < 0.1, "{rate} {hz}: {b:?}");
            }
        }
    }

    #[test]
    fn rauschen_wie_musik_fuellt_die_mitte() {
        // Rosa Rauschen bei etwa -14 dBFS Effektivwert.
        let mut z = 1u32;
        let mut s = [0.0f32; 3];
        let mut ton: Vec<f32> = (0..96_000)
            .map(|_| {
                z = z.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let w = z as f32 / u32::MAX as f32 - 0.5;
                s[0] = 0.99765 * s[0] + w * 0.099;
                s[1] = 0.963 * s[1] + w * 0.2965;
                s[2] = 0.57 * s[2] + w * 1.0527;
                s.iter().sum::<f32>() + w * 0.1848
            })
            .collect();
        let rms = (ton.iter().map(|x| x * x).sum::<f32>() / ton.len() as f32).sqrt();
        ton.iter_mut().for_each(|x| *x *= 0.2 / rms);
        let ton: Vec<Rahmen> = ton.iter().map(|&x| [x; 2]).collect();
        let mut baender = Baender::neu(48_000);
        let mut mittel = [0.0f32; ANZAHL];
        let bloecke = ton.len() / 2048;
        for block in ton.as_chunks::<2048>().0 {
            for (m, x) in mittel.iter_mut().zip(baender.messen(block)) {
                *m += x / bloecke as f32;
            }
        }
        assert!(mittel.iter().all(|x| (0.3..0.9).contains(x)), "{mittel:?}");
    }
}

//! Die Wellenform der Bühne: Balkenhöhen aus der Analyse, sonst eine ruhige Ersatzform.

use djqwen_modell::{Analyse, WELLE_JE_SEKUNDE};

/// Balken je Schlag.
pub const JE_SCHLAG: f64 = 4.0;
/// Balken je Sekunde, wenn das Tempo unbekannt ist.
const OHNE_TEMPO: f64 = 7.0;
const KLEINSTER: f64 = 0.07;

#[derive(Clone, Debug, PartialEq)]
pub struct Welle {
    pub je_sekunde: f64,
    hoehen: Vec<u8>,
}

impl Welle {
    pub fn neu(analyse: Option<&Analyse>, dauer: f64) -> Self {
        let je_sekunde = analyse
            .map(|a| a.bpm)
            .filter(|b| *b > 0.0 && b.is_finite())
            .map_or(OHNE_TEMPO, |b| (b / 60.0 * JE_SCHLAG).clamp(3.0, 16.0));
        let dauer = if dauer.is_finite() && dauer > 0.0 {
            dauer.min(6.0 * 3600.0)
        } else {
            240.0
        };
        let daten = analyse.map(|a| a.welle.as_slice()).unwrap_or_default();
        let hoehen = if daten.is_empty() {
            (0..(dauer * je_sekunde) as usize)
                .map(|i| {
                    let x = i as f64;
                    let h = 0.17 + 0.05 * (x * 0.42).sin() + 0.025 * (x * 0.11).sin();
                    (h * 255.0) as u8
                })
                .collect()
        } else {
            let anzahl = (daten.len() as f64 / WELLE_JE_SEKUNDE * je_sekunde).ceil() as usize;
            (0..anzahl)
                .map(|i| {
                    let von = (i as f64 / je_sekunde * WELLE_JE_SEKUNDE) as usize;
                    let bis = ((i + 1) as f64 / je_sekunde * WELLE_JE_SEKUNDE) as usize;
                    daten[von.min(daten.len() - 1)..bis.clamp(von + 1, daten.len().max(von + 1))]
                        .iter()
                        .copied()
                        .max()
                        .unwrap_or(0)
                })
                .collect()
        };
        Self { je_sekunde, hoehen }
    }

    /// Stelle im Balkenraster zu einer Zeit in Sekunden.
    pub fn balken(&self, sekunden: f64) -> f64 {
        sekunden * self.je_sekunde
    }

    /// Ausschlag (0..1) des Balkens `i`; vor dem Anfang und nach dem Ende gar keiner.
    pub fn ausschlag(&self, i: i64) -> f64 {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.hoehen.get(i))
            .map_or(0.0, |&h| (f64::from(h) / 255.0).max(KLEINSTER))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ohne_analyse_ruhig_und_nur_innerhalb_des_titels() {
        let w = Welle::neu(None, 100.0);
        assert_eq!(w.ausschlag(-1), 0.0);
        assert_eq!(w.ausschlag(700), 0.0);
        let h: Vec<f64> = (0..700).map(|i| w.ausschlag(i)).collect();
        assert!(h.iter().all(|h| (0.07..0.3).contains(h)));
    }

    #[test]
    fn mit_analyse_folgt_sie_tempo_und_pegel() {
        let mut welle = vec![0u8; 200];
        welle[100..].fill(255);
        let a = Analyse {
            bpm: 120.0,
            welle,
            ..Analyse::default()
        };
        let w = Welle::neu(Some(&a), 10.0);
        assert_eq!(w.je_sekunde, 8.0);
        assert_eq!(w.ausschlag(0), 0.07);
        assert_eq!(w.ausschlag(79), 1.0);
        assert_eq!(w.ausschlag(80), 0.0);
        assert_eq!(w.balken(2.0), 16.0);
        // Unsinnige Längen ergeben keine riesigen Puffer.
        assert!(Welle::neu(None, f64::INFINITY).hoehen.len() < 2000);
        assert!(Welle::neu(None, 1e12).hoehen.len() <= 6 * 3600 * 7);
    }
}

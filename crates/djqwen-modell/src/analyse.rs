//! Was die Klanganalyse über einen Titel weiß.

use serde::{Deserialize, Serialize};

use crate::Tonart;

/// Auflösung der gespeicherten Wellenform.
pub const WELLE_JE_SEKUNDE: f64 = 20.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Analyse {
    /// Fassung des Verfahrens; ältere Ergebnisse werden neu berechnet.
    pub fassung: u32,
    pub dauer: f64,
    /// Schläge je Minute; 0 = kein klares Tempo.
    pub bpm: f64,
    /// Wie sicher Tempo und Raster sind (0..1). Unter 0,4 wird nicht taktgenau gemischt.
    pub sicherheit: f64,
    /// Zeitpunkt des ersten Taktanfangs („eins“) in Sekunden.
    pub erster_schlag: f64,
    pub tonart: Option<Tonart>,
    /// Gefühlte Energie 0 (ruhig) .. 1 (wild).
    pub energie: f64,
    /// Integrierte Lautheit nach EBU R128.
    pub lufs: f64,
    /// Höchster Abtastwert als Faktor (1,0 = Vollaussteuerung).
    pub spitze: f64,
    /// Hier beginnt bzw. endet hörbarer Klang.
    pub klang_von: f64,
    pub klang_bis: f64,
    /// Gute Stelle zum Einsteigen (nach dem Vorspiel) und zum Aussteigen (vor dem Ausklang).
    pub einstieg: f64,
    pub ausstieg: f64,
    /// Wellenform mit [`WELLE_JE_SEKUNDE`] Werten je Sekunde, 0..=255.
    pub welle: Vec<u8>,
    /// Zeit jedes Schlags in Sekunden, aufsteigend und lückenlos über den hörbaren Bereich,
    /// auch bei schwankendem Tempo. Leer = kein Puls.
    pub schlaege: Vec<f32>,
    /// Welcher Eintrag in `schlaege` die erste Eins ist (0..=3).
    pub takt_versatz: u8,
    /// Wie gut der Klang die Umgebung jedes Schlags belegt, 0..=255.
    pub halt: Vec<u8>,
}

impl Analyse {
    pub fn taktfest(&self) -> bool {
        self.bpm > 0.0 && self.sicherheit >= 0.4
    }

    /// Stelle im Schlagraster (0 = erster Taktanfang) zu einer Zeit in Sekunden. Mit
    /// Schlagliste folgt sie den tatsächlichen Schlägen, außerhalb linear fortgesetzt.
    pub fn schlag(&self, zeit: f64) -> f64 {
        let s = &self.schlaege;
        let n = s.len();
        if n < 2 {
            return (zeit - self.erster_schlag) * self.bpm / 60.0;
        }
        let bei = |i: usize| f64::from(s[i]);
        let i = s.partition_point(|&t| f64::from(t) <= zeit);
        let stelle = if i == 0 {
            (zeit - bei(0)) / self.randabstand(true)
        } else if i == n {
            (n - 1) as f64 + (zeit - bei(n - 1)) / self.randabstand(false)
        } else {
            (i - 1) as f64 + (zeit - bei(i - 1)) / (bei(i) - bei(i - 1)).max(1e-3)
        };
        stelle - f64::from(self.takt_versatz)
    }

    /// Zeit eines Schlags; Gegenstück zu [`Self::schlag`].
    pub fn zeit(&self, schlag: f64) -> f64 {
        let s = &self.schlaege;
        let n = s.len();
        if n >= 2 {
            let bei = |i: usize| f64::from(s[i]);
            let stelle = schlag + f64::from(self.takt_versatz);
            return if stelle < 0.0 {
                bei(0) + stelle * self.randabstand(true)
            } else if stelle >= (n - 1) as f64 {
                bei(n - 1) + (stelle - (n - 1) as f64) * self.randabstand(false)
            } else {
                let i = stelle as usize;
                bei(i) + (stelle - i as f64) * (bei(i + 1) - bei(i)).max(1e-3)
            };
        }
        if self.bpm > 0.0 {
            self.erster_schlag + schlag * 60.0 / self.bpm
        } else {
            self.erster_schlag
        }
    }

    /// Mittlerer Schlagabstand am Anfang bzw. Ende der Schlagliste.
    fn randabstand(&self, vorn: bool) -> f64 {
        let s = &self.schlaege;
        let k = (s.len() - 1).min(8);
        let (a, b) = if vorn {
            (0, k)
        } else {
            (s.len() - 1 - k, s.len() - 1)
        };
        (f64::from(s[b] - s[a]) / k as f64).max(1e-3)
    }
}

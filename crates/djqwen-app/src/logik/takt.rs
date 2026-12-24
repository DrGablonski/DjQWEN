//! Schlagphase und Clipwahl des Bären.
//!
//! Vertrag der Clips: 120 Bilder sind 8 Schläge, alle Clips laufen auf demselben Raster und
//! haben die Pfoten auf dem Pult. Deshalb kommt der Bildindex aus der Schlagphase, und ein
//! Wechsel blendet auf einem Schlag kurz vom einen in den anderen Clip.

pub use djqwen_baer::{BILDER, Clip};

pub const SCHLAEGE: f64 = 8.0;
/// Dauer einer Überblendung in Sekunden.
const BLENDE: f64 = 0.3;
/// Tempo ohne Angabe (ruhiges Nicken) und in der Pause.
const NICKEN: f64 = 72.0;
const WARTEN: f64 = 75.0;
/// Darüber tanzt er im halben Tempo.
const ZU_SCHNELL: f64 = 165.0;
/// Ab dieser Energie jubelt er; darunter erst wieder, wenn sie deutlich fällt.
const WILD: f64 = 0.68;
const WILD_AUS: f64 = 0.6;

/// Was die Musik gerade tut.
#[derive(Clone, Copy, Debug, Default)]
pub struct Musik {
    /// Schläge je Minute, wie sie zu hören sind; `None` = unbekannt.
    pub bpm: Option<f64>,
    /// Stelle im Schlagraster des Titels (0 = erste Eins).
    pub schlag: Option<f64>,
    pub spielt: bool,
    pub mischt: bool,
    pub ansage: bool,
    /// 0..1.
    pub energie: f64,
}

/// Ein Clip an einer Stelle der Schleife.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    pub clip: Clip,
    /// Schläge seit Schleifenbeginn, 0..8.
    pub phase: f64,
}

impl Stand {
    pub fn bild(&self) -> usize {
        ((self.phase / SCHLAEGE * BILDER as f64) as usize).min(BILDER - 1)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Taktgeber {
    jetzt: Stand,
    /// Was noch ausblendet und wie weit die Überblendung ist (0..1).
    vorher: Option<(Stand, f64)>,
    /// Schläge, die nach einem Übergang noch gejubelt wird.
    jubel: f64,
}

impl Default for Taktgeber {
    fn default() -> Self {
        Self {
            jetzt: Stand {
                clip: Clip::Idle,
                phase: 0.0,
            },
            vorher: None,
            jubel: 0.0,
        }
    }
}

impl Taktgeber {
    /// Nach einem abgeschlossenen Übergang folgt eine Schleife „hype“.
    pub fn uebergang_fertig(&mut self) {
        self.jubel = SCHLAEGE;
    }

    /// Zeit weiterzählen. Liefert `true`, wenn eine neue Schleife begonnen hat.
    pub fn vorruecken(&mut self, dt: f64, m: &Musik) -> bool {
        let dt = dt.max(0.0);
        let bpm = m.bpm.filter(|b| b.is_finite() && *b > 0.0);
        let halb = if bpm.is_some_and(|b| b > ZU_SCHNELL) {
            0.5
        } else {
            1.0
        };
        let tempo = match (m.spielt, bpm) {
            (false, _) => WARTEN,
            (true, None) => NICKEN,
            (true, Some(b)) => b * halb,
        };
        let schritt = dt * tempo / 60.0;
        let mut weiter = schritt;
        if let Some(s) = m.schlag.filter(|s| m.spielt && s.is_finite()) {
            let ziel = (s * halb).rem_euclid(SCHLAEGE);
            // Kürzester Weg zum Raster der Musik.
            let fehler = (ziel - self.jetzt.phase - schritt + SCHLAEGE / 2.0).rem_euclid(SCHLAEGE)
                - SCHLAEGE / 2.0;
            if fehler.abs() <= 0.3 {
                weiter += fehler.clamp(-0.5 * schritt, 0.5 * schritt);
            } else if self.vorher.is_none() && dt > 0.0 {
                // Sprung, neuer Titel: nicht hinterhereilen, sondern hinüberblenden.
                self.vorher = Some((self.jetzt, 0.0));
                weiter += fehler;
            }
        }
        let alt = self.jetzt.phase;
        let neu = alt + weiter;
        self.jetzt.phase = neu.rem_euclid(SCHLAEGE);
        if let Some((v, t)) = &mut self.vorher {
            v.phase = (v.phase + schritt).rem_euclid(SCHLAEGE);
            *t += dt / BLENDE;
            if *t >= 1.0 {
                self.vorher = None;
            }
        }
        if m.spielt {
            self.jubel = (self.jubel - schritt).max(0.0);
        }

        let ziel = self.wahl(m);
        let ist = self.jetzt.clip;
        if ziel != ist && self.vorher.is_none() {
            // Tanzclips wechseln zum Taktanfang, alles andere auf dem nächsten Schlag.
            let raster = match (ist, ziel) {
                (Clip::Groove, Clip::Hype) | (Clip::Hype, Clip::Groove) => 4.0,
                _ => 1.0,
            };
            let sofort = matches!(ziel, Clip::Idle | Clip::Rede) || ist == Clip::Idle;
            if sofort || (neu / raster).floor() != (alt / raster).floor() {
                self.vorher = Some((self.jetzt, 0.0));
                self.jetzt.clip = ziel;
            }
        }
        neu >= SCHLAEGE
    }

    /// Welcher Clip gerade passt.
    fn wahl(&self, m: &Musik) -> Clip {
        let schwelle = if self.jetzt.clip == Clip::Hype {
            WILD_AUS
        } else {
            WILD
        };
        if m.ansage {
            Clip::Rede
        } else if !m.spielt {
            Clip::Idle
        } else if m.mischt {
            Clip::Mix
        } else if m.bpm.is_some() && (m.energie >= schwelle || self.jubel > 0.0) {
            Clip::Hype
        } else {
            Clip::Groove
        }
    }

    pub fn jetzt(&self) -> Stand {
        self.jetzt
    }

    /// Der ausblendende Stand samt Fortschritt der Überblendung.
    pub fn vorher(&self) -> Option<(Stand, f64)> {
        self.vorher
    }

    /// Für Schnappschüsse: Clip und Schlag fest einstellen.
    pub fn stellen(&mut self, clip: Clip, phase: f64) {
        self.jetzt = Stand {
            clip,
            phase: phase.rem_euclid(SCHLAEGE),
        };
        self.vorher = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn musik(bpm: f64) -> Musik {
        Musik {
            bpm: Some(bpm),
            spielt: true,
            energie: 0.4,
            ..Musik::default()
        }
    }

    fn laufen(t: &mut Taktgeber, sekunden: f64, m: &Musik) {
        for _ in 0..(sekunden * 100.0).round() as usize {
            t.vorruecken(0.01, m);
        }
    }

    #[test]
    fn bildindex_folgt_den_schlaegen_nicht_der_zeit() {
        let mut t = Taktgeber::default();
        t.vorruecken(1.0, &musik(120.0));
        assert_eq!(t.jetzt().bild(), 30);
        let mut langsam = Taktgeber::default();
        langsam.vorruecken(2.0, &musik(60.0));
        assert_eq!(langsam.jetzt().bild(), 30);
    }

    #[test]
    fn phase_folgt_dem_raster_der_musik() {
        let mut t = Taktgeber::default();
        let mut s = 3.4;
        for _ in 0..400 {
            s += 0.02;
            t.vorruecken(
                0.01,
                &Musik {
                    schlag: Some(s),
                    ..musik(120.0)
                },
            );
        }
        assert!((t.jetzt().phase - s.rem_euclid(8.0)).abs() < 0.01);
        // Ein Sprung im Titel wird überblendet.
        s += 2.5;
        t.vorruecken(
            0.01,
            &Musik {
                schlag: Some(s),
                ..musik(120.0)
            },
        );
        assert!(t.vorher().is_some());
        assert!((t.jetzt().phase - s.rem_euclid(8.0)).abs() < 0.01);
    }

    #[test]
    fn clipwahl_und_ueberblendung() {
        let mut t = Taktgeber::default();
        let m = musik(120.0);
        t.vorruecken(0.01, &m);
        assert_eq!(t.jetzt().clip, Clip::Groove);
        assert!(t.vorher().is_some());
        laufen(&mut t, 1.0, &m);
        assert!(t.vorher().is_none());
        // Die Mischung beginnt erst auf dem nächsten Schlag.
        laufen(&mut t, 0.1, &m);
        let mix = Musik { mischt: true, ..m };
        t.vorruecken(0.01, &mix);
        assert_eq!(t.jetzt().clip, Clip::Groove);
        laufen(&mut t, 0.5, &mix);
        assert_eq!(t.jetzt().clip, Clip::Mix);
        for (lage, clip) in [
            (
                Musik {
                    ansage: true,
                    ..mix
                },
                Clip::Rede,
            ),
            (Musik { spielt: false, ..m }, Clip::Idle),
            (Musik { energie: 0.9, ..m }, Clip::Hype),
        ] {
            laufen(&mut t, 2.5, &lage);
            assert_eq!(t.jetzt().clip, clip);
        }
    }

    #[test]
    fn nach_dem_uebergang_eine_schleife_jubel() {
        let mut t = Taktgeber::default();
        let m = musik(120.0);
        t.uebergang_fertig();
        laufen(&mut t, 1.0, &m);
        assert_eq!(t.jetzt().clip, Clip::Hype);
        laufen(&mut t, 6.0, &m);
        assert_eq!(t.jetzt().clip, Clip::Groove);
    }

    #[test]
    fn ohne_tempo_ruhiges_nicken() {
        let mut t = Taktgeber::default();
        let m = Musik {
            bpm: None,
            energie: 0.9,
            ..musik(0.0)
        };
        t.vorruecken(1.0, &m);
        assert_eq!(t.jetzt().clip, Clip::Groove);
        assert!((t.jetzt().phase - 1.2).abs() < 1e-9);
    }

    #[test]
    fn letztes_bild_bleibt_im_bereich() {
        let mut t = Taktgeber::default();
        t.stellen(Clip::Groove, 7.999_999);
        assert_eq!(t.jetzt().bild(), BILDER - 1);
        t.stellen(Clip::Groove, 8.0);
        assert_eq!(t.jetzt().bild(), 0);
    }
}

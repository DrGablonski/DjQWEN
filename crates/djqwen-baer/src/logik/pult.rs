//! Geometrie und Bewegung der Anzeige vorn am Pult.

/// Frequenzbänder der Pegelanzeige.
pub const BAENDER: usize = 24;
/// Segmente je Band.
pub const STUFEN: usize = 10;

/// Farbe als sRGB-Anteile 0..1.
pub type Farbe = [f64; 3];

/// Ecken des dunklen Feldes im vollen Bild: oben links, oben rechts, unten rechts, unten links.
pub const ECKEN: [(f64, f64); 4] = [
    (223.2, 873.6),
    (1016.8, 873.6),
    (1013.1, 1034.2),
    (226.9, 1034.2),
];
/// Maße des Feldes, bevor es ins Trapez verzerrt wird.
pub const FELD_BREITE: f64 = 793.6;
pub const FELD_HOEHE: f64 = 160.6;
pub const ECKENRADIUS: f64 = 19.0;

pub const COVER: f64 = 126.0;
pub const COVER_RAND: f64 = 20.0;
/// Waagrechte Lage der Pegelanzeige im Feld.
pub const PEGEL_VON: f64 = 172.0;
pub const PEGEL_BIS: f64 = FELD_BREITE - PEGEL_VON;
pub const STUFE_HOEHE: f64 = 8.5;
pub const STUFE_LUECKE: f64 = 4.0;

/// Mitte des linken (`0`) bis rechten (`1`) Coverplatzes.
pub fn cover_mitte(platz: f64) -> f64 {
    let links = COVER_RAND + COVER / 2.0;
    links + (FELD_BREITE - 2.0 * links) * platz
}

/// Projektive Abbildung des Feldes auf vier Zielpunkte, als `[a, b, c, d, e, f, g, h]` mit
/// `x' = (a x + b y + c) / (g x + h y + 1)` und `y' = (d x + e y + f) / (g x + h y + 1)`.
pub fn homographie(breite: f64, hoehe: f64, z: [(f64, f64); 4]) -> [f64; 8] {
    let [p0, p1, p2, p3] = z;
    let (dx1, dy1) = (p1.0 - p2.0, p1.1 - p2.1);
    let (dx2, dy2) = (p3.0 - p2.0, p3.1 - p2.1);
    let (sx, sy) = (p0.0 - p1.0 + p2.0 - p3.0, p0.1 - p1.1 + p2.1 - p3.1);
    let nenner = dx1 * dy2 - dx2 * dy1;
    let (g, h) = if nenner.abs() < 1e-9 {
        (0.0, 0.0)
    } else {
        (
            (sx * dy2 - dx2 * sy) / nenner,
            (dx1 * sy - sx * dy1) / nenner,
        )
    };
    [
        (p1.0 - p0.0 + g * p1.0) / breite,
        (p3.0 - p0.0 + h * p3.0) / hoehe,
        p0.0,
        (p1.1 - p0.1 + g * p1.1) / breite,
        (p3.1 - p0.1 + h * p3.1) / hoehe,
        p0.1,
        g / breite,
        h / hoehe,
    ]
}

/// Die Feldecken, wenn das volle Bild `(x, y, breite, höhe)` belegt.
pub fn ecken(voll: (f64, f64, f64, f64)) -> [(f64, f64); 4] {
    let (mx, my) = (voll.2 / 1240.0, voll.3 / 1100.0);
    ECKEN.map(|(x, y)| (voll.0 + x * mx, voll.1 + y * my))
}

fn leuchtdichte(f: Farbe) -> f64 {
    let linear = |c: f64| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(f[0]) + 0.7152 * linear(f[1]) + 0.0722 * linear(f[2])
}

/// Songfarbe so weit aufhellen, dass sie auf dem dunklen Feld trägt: erst heller bei
/// gleicher Sättigung, und nur wenn das nicht reicht, zum Weiß hin.
pub fn leuchtfarbe(f: Farbe) -> Farbe {
    const MINDESTENS: f64 = 0.24;
    const SCHRITTE: u32 = 24;
    if leuchtdichte(f) >= MINDESTENS {
        return f;
    }
    let groesster = f[0].max(f[1]).max(f[2]).max(0.05);
    let anteil = |i| f64::from(i) / f64::from(SCHRITTE);
    let heller = (1..=SCHRITTE).map(|i| {
        let mal = 1.0 + (1.0 / groesster - 1.0) * anteil(i);
        f.map(|c| (c * mal).min(1.0))
    });
    let satt = f.map(|c| (c / groesster).min(1.0));
    heller
        .chain((1..=SCHRITTE).map(|i| mischen(satt, [1.0; 3], anteil(i))))
        .find(|&g| leuchtdichte(g) >= MINDESTENS)
        .unwrap_or([1.0; 3])
}

pub fn mischen(a: Farbe, b: Farbe, t: f64) -> Farbe {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

pub fn weich(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Band {
    pub wert: f64,
    pub spitze: f64,
    halten: f64,
    tempo: f64,
}

/// Pegel mit schnellem Anstieg, sanftem Abfall und Spitzenpunkten.
#[derive(Clone, Copy, Default, Debug)]
pub struct Pegel {
    pub baender: [Band; BAENDER],
}

impl Pegel {
    /// `ziel` darf kürzer als [`BAENDER`] sein und Unsinn enthalten.
    pub fn vorruecken(&mut self, ziel: &[f32], dt: f64) {
        let dt = dt.clamp(0.0, 0.1);
        for (i, b) in self.baender.iter_mut().enumerate() {
            let z = ziel.get(i).copied().map_or(0.0, f64::from);
            let z = if z.is_finite() {
                z.clamp(0.0, 1.0)
            } else {
                0.0
            };
            b.wert = if z > b.wert {
                b.wert + (z - b.wert) * (dt * 28.0).min(1.0)
            } else {
                z.max(b.wert - dt * 1.7)
            };
            if b.wert >= b.spitze {
                (b.spitze, b.halten, b.tempo) = (b.wert, 0.45, 0.0);
            } else if b.halten > 0.0 {
                b.halten -= dt;
            } else {
                b.tempo += dt * 2.2;
                b.spitze = (b.spitze - b.tempo * dt).max(b.wert);
            }
        }
    }
}

/// Leuchtende Segmente (mindestens der Ruhepunkt) und Segment des Spitzenpunkts.
pub fn stufen(b: Band) -> (usize, Option<usize>) {
    let n = STUFEN as f64;
    let an = ((b.wert * n).round() as usize).clamp(1, STUFEN);
    let spitze = ((b.spitze * n).round() as usize).min(STUFEN);
    (an, (spitze > an).then(|| spitze - 1))
}

/// Ein Coverplatz: Lage (0 links, 1 rechts, außerhalb wird abgeschnitten) und Deckung.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Platz {
    pub lage: f64,
    pub deckung: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stellung {
    /// Cover des laufenden Titels.
    pub laufend: Platz,
    /// Cover des nächsten Titels.
    pub naechster: Platz,
    /// Zweites Bild des nächsten Covers links, nur beim Überblenden.
    pub kopie: f64,
    /// Anteil der nächsten Songfarbe.
    pub farbanteil: f64,
}

/// Verfolgt die Mischung, damit danach das neue nächste Cover hereinkommt.
#[derive(Clone, Copy, Debug)]
pub struct Wechsel {
    zuvor: f64,
    eintritt: f64,
}

impl Default for Wechsel {
    fn default() -> Self {
        Self {
            zuvor: 0.0,
            eintritt: 1.0,
        }
    }
}

impl Wechsel {
    pub fn vorruecken(&mut self, mischung: Option<f32>, ruhig: bool, dt: f64) -> Stellung {
        let Some(m) = mischung.filter(|m| m.is_finite()) else {
            // Nur nach einer fast fertigen Mischung; eine abgebrochene war schon zurück.
            if self.zuvor > 0.5 {
                self.eintritt = 0.0;
            }
            self.zuvor = 0.0;
            self.eintritt = (self.eintritt + dt.clamp(0.0, 0.1) / 0.55).min(1.0);
            let e = weich(self.eintritt);
            return Stellung {
                laufend: Platz {
                    lage: 0.0,
                    deckung: 1.0,
                },
                naechster: Platz {
                    lage: if ruhig { 1.0 } else { 1.0 + 0.3 * (1.0 - e) },
                    deckung: e,
                },
                kopie: 0.0,
                farbanteil: 0.0,
            };
        };
        self.zuvor = f64::from(m).clamp(0.0, 1.0);
        self.eintritt = 1.0;
        let t = weich(self.zuvor);
        if ruhig {
            // Das neue Cover blendet über dem alten ein, so bleibt links alles deckend.
            return Stellung {
                laufend: Platz {
                    lage: 0.0,
                    deckung: 1.0,
                },
                naechster: Platz {
                    lage: 1.0,
                    deckung: 1.0 - t,
                },
                kopie: t,
                farbanteil: t,
            };
        }
        Stellung {
            laufend: Platz {
                lage: -0.3 * t,
                // Weg, bevor der andere ankommt.
                deckung: 1.0 - weich(self.zuvor * 1.35),
            },
            naechster: Platz {
                lage: 1.0 - t,
                deckung: 1.0,
            },
            kopie: 0.0,
            farbanteil: t,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homographie_trifft_die_ecken() {
        let ziel = ecken((10.0, 20.0, 620.0, 550.0));
        let [a, b, c, d, e, f, g, h] = homographie(FELD_BREITE, FELD_HOEHE, ziel);
        let quelle = [
            (0.0, 0.0),
            (FELD_BREITE, 0.0),
            (FELD_BREITE, FELD_HOEHE),
            (0.0, FELD_HOEHE),
        ];
        for ((x, y), z) in quelle.into_iter().zip(ziel) {
            let w = g * x + h * y + 1.0;
            assert!(((a * x + b * y + c) / w - z.0).abs() < 1e-6);
            assert!(((d * x + e * y + f) / w - z.1).abs() < 1e-6);
        }
    }

    #[test]
    fn leuchtfarbe_traegt_auch_bei_dunklen_songfarben() {
        for f in [[0.0, 0.0, 0.0], [0.1, 0.1, 0.35], [0.95, 0.9, 0.7]] {
            assert!(leuchtdichte(leuchtfarbe(f)) >= 0.24);
        }
        assert_eq!(leuchtfarbe([0.95, 0.9, 0.7]), [0.95, 0.9, 0.7]);
    }

    #[test]
    fn pegel_faellt_sanft_und_spitze_bleibt_stehen() {
        let mut p = Pegel::default();
        for _ in 0..30 {
            p.vorruecken(&[1.0, f32::NAN], 1.0 / 30.0);
        }
        assert!(p.baender[0].wert > 0.99 && p.baender[1].wert == 0.0);
        for _ in 0..9 {
            p.vorruecken(&[], 1.0 / 30.0);
        }
        let b = p.baender[0];
        assert!(b.wert > 0.3 && b.wert < 0.6 && b.spitze > 0.99);
        assert_eq!(stufen(b), (5, Some(9)));
        for _ in 0..90 {
            p.vorruecken(&[], 1.0 / 30.0);
        }
        assert_eq!(stufen(p.baender[0]), (1, None));
    }

    #[test]
    fn mischung_schiebt_das_naechste_cover_nach_links() {
        let mut w = Wechsel::default();
        let ruhe = w.vorruecken(None, false, 0.03);
        assert_eq!((ruhe.naechster.lage, ruhe.naechster.deckung), (1.0, 1.0));
        let mitte = w.vorruecken(Some(0.5), false, 0.03);
        assert_eq!(mitte.naechster.lage, 0.5);
        assert!(mitte.laufend.lage < 0.0 && mitte.farbanteil == 0.5);
        let ende = w.vorruecken(Some(1.0), false, 0.03);
        assert_eq!((ende.naechster.lage, ende.laufend.deckung), (0.0, 0.0));
        // Danach kommt das neue nächste Cover von rechts herein.
        let neu = w.vorruecken(None, false, 0.03);
        assert!(neu.naechster.lage > 1.2 && neu.naechster.deckung < 0.1);
        for _ in 0..30 {
            w.vorruecken(None, false, 0.03);
        }
        assert_eq!(w.vorruecken(None, false, 0.03), ruhe);
    }

    #[test]
    fn abbruch_und_ruhige_darstellung() {
        let mut w = Wechsel::default();
        w.vorruecken(Some(0.4), false, 0.03);
        assert_eq!(w.vorruecken(None, false, 0.03).naechster.deckung, 1.0);
        let s = w.vorruecken(Some(0.5), true, 0.03);
        assert_eq!((s.laufend.lage, s.naechster.lage, s.kopie), (0.0, 1.0, 0.5));
    }
}

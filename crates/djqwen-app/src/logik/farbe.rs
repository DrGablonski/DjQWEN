//! Songfarben und lesbare Schriftfarbe darauf.

/// Farbe im sRGB-Raum, Anteile 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

impl Rgb {
    pub const fn hex(wert: u32) -> Self {
        Self {
            r: ((wert >> 16) & 0xff) as f64 / 255.0,
            g: ((wert >> 8) & 0xff) as f64 / 255.0,
            b: (wert & 0xff) as f64 / 255.0,
        }
    }

    /// Relative Leuchtdichte nach WCAG.
    pub fn leuchtdichte(self) -> f64 {
        fn linear(k: f64) -> f64 {
            if k <= 0.040_45 {
                k / 12.92
            } else {
                ((k + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    pub fn mischen(self, andere: Self, anteil: f64) -> Self {
        let m = |a: f64, b: f64| a + (b - a) * anteil;
        Self {
            r: m(self.r, andere.r),
            g: m(self.g, andere.g),
            b: m(self.b, andere.b),
        }
    }
}

/// Kontrastverhältnis nach WCAG (1..21).
pub fn kontrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (a.leuchtdichte(), b.leuchtdichte());
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

pub const TINTE_DUNKEL: Rgb = Rgb::hex(0x14_1416);
pub const TINTE_HELL: Rgb = Rgb::hex(0xff_ffff);

/// Schriftfarbe mit dem höheren Kontrast; bei „Kontrast erhöhen“ reines Schwarz oder Weiß.
pub fn tinte(grund: Rgb, erhoeht: bool) -> Rgb {
    let dunkel = if erhoeht { Rgb::hex(0) } else { TINTE_DUNKEL };
    if kontrast(grund, dunkel) >= kontrast(grund, TINTE_HELL) {
        dunkel
    } else {
        TINTE_HELL
    }
}

/// Eine Songfarbe mit Variante für den Dunkelmodus.
#[derive(Clone, Copy, Debug)]
pub struct Songfarbe {
    pub name: &'static str,
    pub hell: Rgb,
    pub dunkel: Rgb,
}

impl Songfarbe {
    pub fn grund(&self, dunkelmodus: bool) -> Rgb {
        if dunkelmodus { self.dunkel } else { self.hell }
    }
}

macro_rules! farbe {
    ($name:literal, $hell:literal, $dunkel:literal) => {
        Songfarbe {
            name: $name,
            hell: Rgb::hex($hell),
            dunkel: Rgb::hex($dunkel),
        }
    };
}

pub const PALETTE: [Songfarbe; 6] = [
    farbe!("Himmelblau", 0x8e_d1f2, 0x14_4e6e),
    farbe!("Rosa", 0xff_9ec0, 0x7c_2448),
    farbe!("Gelb", 0xff_d447, 0x8a_5600),
    farbe!("Tomate", 0xff_6a4d, 0x87_2c1b),
    farbe!("Flieder", 0xc4_b4ff, 0x40_3478),
    farbe!("Minze", 0x9d_e2c1, 0x15_5443),
];

/// Die Farbe der Bühne zu einem Titel, hell und dunkel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Buehnenfarbe {
    pub hell: Rgb,
    pub dunkel: Rgb,
}

impl Buehnenfarbe {
    pub fn grund(&self, dunkelmodus: bool) -> Rgb {
        if dunkelmodus { self.dunkel } else { self.hell }
    }
}

impl From<Songfarbe> for Buehnenfarbe {
    fn from(f: Songfarbe) -> Self {
        Self {
            hell: f.hell,
            dunkel: f.dunkel,
        }
    }
}

/// Farbton (0..360), Sättigung und Helligkeit (je 0..1).
fn hsl(c: Rgb) -> (f64, f64, f64) {
    let max = c.r.max(c.g).max(c.b);
    let min = c.r.min(c.g).min(c.b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-9 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-9);
    let h = if max == c.r {
        ((c.g - c.b) / d).rem_euclid(6.0)
    } else if max == c.g {
        (c.b - c.r) / d + 2.0
    } else {
        (c.r - c.g) / d + 4.0
    };
    (h * 60.0, s.min(1.0), l)
}

fn aus_hsl(h: f64, s: f64, l: f64) -> Rgb {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match (h.rem_euclid(360.0) / 60.0) as u8 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Rgb {
        r: (r + m).clamp(0.0, 1.0),
        g: (g + m).clamp(0.0, 1.0),
        b: (b + m).clamp(0.0, 1.0),
    }
}

/// Mindestkontrast der Schrift auf der Bühne. Über 4,5, weil die Nebenzeile etwas
/// durchsichtig gesetzt ist.
const ZIELKONTRAST: f64 = 5.8;

/// Eine Coverfarbe auf hell oder dunkel trimmen, sodass Schrift darauf lesbar ist.
pub fn anpassen(roh: Rgb, dunkelmodus: bool) -> Rgb {
    let (h, s, l) = hsl(roh);
    // Fast graue Farben bleiben grau, sonst käme ein zufälliger Farbton heraus.
    let s = if s < 0.12 {
        s * 0.6
    } else if dunkelmodus {
        (s * 0.95).clamp(0.35, 0.72)
    } else {
        (s * 1.1).clamp(0.55, 0.94)
    };
    let mut l = if dunkelmodus {
        l.clamp(0.17, 0.28)
    } else {
        l.clamp(0.66, 0.80)
    };
    let (schrift, schritt) = if dunkelmodus {
        (TINTE_HELL, -0.01)
    } else {
        (TINTE_DUNKEL, 0.01)
    };
    let mut farbe = aus_hsl(h, s, l);
    while kontrast(farbe, schrift) < ZIELKONTRAST && (0.02..0.98).contains(&l) {
        l += schritt;
        farbe = aus_hsl(h, s, l);
    }
    farbe
}

/// Bühnenfarben aus den Hauptfarben eines Covers (wichtigste zuerst), die kräftigste
/// passende vorn.
pub fn kandidaten(farben: &[[u8; 3]]) -> Vec<Buehnenfarbe> {
    let mut bewertet: Vec<(f64, Rgb)> = farben
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let roh = Rgb {
                r: f64::from(c[0]) / 255.0,
                g: f64::from(c[1]) / 255.0,
                b: f64::from(c[2]) / 255.0,
            };
            let (_, s, l) = hsl(roh);
            // Sehr dunkle und sehr helle Töne tragen wenig Farbe.
            let kraft = 0.05 + s * (1.0 - (2.0 * l - 1.0).abs()).sqrt();
            (kraft / (1.0 + 0.3 * i as f64), roh)
        })
        .collect();
    bewertet.sort_by(|a, b| b.0.total_cmp(&a.0));
    bewertet
        .into_iter()
        .map(|(_, roh)| Buehnenfarbe {
            hell: anpassen(roh, false),
            dunkel: anpassen(roh, true),
        })
        .collect()
}

/// Sehen zwei Bühnenfarben fast gleich aus?
pub fn aehnlich(a: Buehnenfarbe, b: Buehnenfarbe) -> bool {
    let (ha, sa, la) = hsl(a.hell);
    let (hb, sb, lb) = hsl(b.hell);
    let ton = (ha - hb).rem_euclid(360.0).min((hb - ha).rem_euclid(360.0));
    match (sa < 0.2, sb < 0.2) {
        (true, true) => (la - lb).abs() < 0.12,
        (false, false) => ton < 22.0,
        _ => false,
    }
}

/// Die beste Farbe, die sich von der vorigen abhebt; sonst die zweitbeste.
pub fn waehlen(liste: &[Buehnenfarbe], vorige: Option<Buehnenfarbe>) -> Option<Buehnenfarbe> {
    let Some(vorige) = vorige else {
        return liste.first().copied();
    };
    liste
        .iter()
        .find(|f| !aehnlich(**f, vorige))
        .or_else(|| liste.get(1))
        .or_else(|| liste.first())
        .copied()
}

/// Ohne Cover: eine Farbe aus der festen Palette, möglichst nicht die vorige.
pub fn ersatz(nummer: usize, vorige: Option<Buehnenfarbe>) -> Buehnenfarbe {
    let n = PALETTE.len();
    (0..n)
        .map(|i| Buehnenfarbe::from(PALETTE[(nummer + i) % n]))
        .find(|f| vorige.is_none_or(|v| !aehnlich(*f, v)))
        .unwrap_or_else(|| PALETTE[nummer % n].into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jede_songfarbe_ist_lesbar() {
        for f in PALETTE {
            for grund in [f.hell, f.dunkel] {
                for erhoeht in [false, true] {
                    let k = kontrast(grund, tinte(grund, erhoeht));
                    assert!(k >= 4.5, "{}: {k:.2}", f.name);
                }
            }
        }
    }

    #[test]
    fn helle_farben_bekommen_dunkle_tinte_und_umgekehrt() {
        for f in PALETTE {
            assert_eq!(tinte(f.hell, false), TINTE_DUNKEL, "{}", f.name);
            assert_eq!(tinte(f.dunkel, false), TINTE_HELL, "{}", f.name);
        }
    }

    fn lesbar(f: Buehnenfarbe) {
        for erhoeht in [false, true] {
            for grund in [f.hell, f.dunkel] {
                let k = kontrast(grund, tinte(grund, erhoeht));
                assert!(k >= 5.5, "{grund:?}: {k:.2}");
            }
        }
        assert_eq!(tinte(f.hell, false), TINTE_DUNKEL);
        assert_eq!(tinte(f.dunkel, false), TINTE_HELL);
    }

    #[test]
    fn jede_coverfarbe_wird_lesbar() {
        for r in [0, 40, 128, 200, 255] {
            for g in [0, 40, 128, 200, 255] {
                for b in [0, 40, 128, 200, 255] {
                    for f in kandidaten(&[[r, g, b]]) {
                        lesbar(f);
                    }
                }
            }
        }
    }

    #[test]
    fn die_kraeftigste_farbe_gewinnt_und_der_farbton_bleibt() {
        // Ein Cover, vor allem schwarz und grau, mit etwas Rot.
        let k = kandidaten(&[[12, 12, 12], [128, 128, 128], [200, 30, 40]]);
        let (ton, saettigung, _) = hsl(k[0].hell);
        assert!(
            saettigung > 0.5 && !(20.0..340.0).contains(&ton),
            "{ton} {saettigung}"
        );
    }

    #[test]
    fn nachbarn_bekommen_verschiedene_farben() {
        let rot_blau = kandidaten(&[[220, 40, 40], [40, 80, 200]]);
        let erste = waehlen(&rot_blau, None).unwrap();
        let zweite = waehlen(&rot_blau, Some(erste)).unwrap();
        assert!(!aehnlich(erste, zweite));
        // Nur eine Farbe: die bleibt, mehr gibt das Cover nicht her.
        let nur_rot = kandidaten(&[[220, 40, 40]]);
        assert_eq!(waehlen(&nur_rot, Some(erste)), nur_rot.first().copied());
        assert!(waehlen(&[], None).is_none());
        for i in 0..PALETTE.len() {
            let a = ersatz(i, None);
            assert!(!aehnlich(a, ersatz(i, Some(a))));
        }
    }
}

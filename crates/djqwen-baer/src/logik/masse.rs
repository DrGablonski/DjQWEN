//! Gemeinsamer Ausschnitt aller Clips und die Inhaltsdatei neben den Filmen.

use super::clip::Clip;

/// Name der Inhaltsdatei im Ordner der Filme.
pub const INHALT: &str = "inhalt.txt";
/// Maße der gerenderten Bilder.
pub const VOLL_BREITE: u32 = 1240;
pub const VOLL_HOEHE: u32 = 1100;
const MAX_KANTE: u32 = 4096;
const MAX_BILDER: usize = 1200;
/// Alpha bis hierhin gilt als unsichtbar.
const UNSICHTBAR: u8 = 2;

/// Ausschnitt innerhalb des vollen Bildes, in Bildpunkten.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Masse {
    pub breite: u32,
    pub hoehe: u32,
    pub x: u32,
    pub y: u32,
    pub voll_breite: u32,
    pub voll_hoehe: u32,
}

impl Masse {
    /// Lage des Ausschnitts `(x, y, breite, höhe)`, wenn das volle Bild in `voll` liegt.
    pub fn im_rahmen(&self, voll: (f64, f64, f64, f64)) -> (f64, f64, f64, f64) {
        let mx = voll.2 / f64::from(self.voll_breite);
        let my = voll.3 / f64::from(self.voll_hoehe);
        (
            voll.0 + f64::from(self.x) * mx,
            voll.1 + f64::from(self.y) * my,
            f64::from(self.breite) * mx,
            f64::from(self.hoehe) * my,
        )
    }
}

/// Kleinstes Rechteck `(x0, y0, x1, y1)` mit sichtbaren Pixeln eines Bildes mit vier
/// Kanälen (Alpha zuletzt), x1/y1 ausschließlich.
pub fn sichtbar(pixel: &[u8], breite: u32) -> Option<(u32, u32, u32, u32)> {
    let mut rahmen: Option<(u32, u32, u32, u32)> = None;
    for (y, zeile) in pixel.chunks_exact(breite.max(1) as usize * 4).enumerate() {
        let punkte = zeile.as_chunks::<4>().0;
        let an = |p: &[u8; 4]| p[3] > UNSICHTBAR;
        let Some(links) = punkte.iter().position(an) else {
            continue;
        };
        let rechts = punkte.iter().rposition(an).unwrap_or(links);
        let (l, r, y) = (links as u32, rechts as u32 + 1, y as u32);
        rahmen = vereinen(rahmen, Some((l, y, r, y + 1)));
    }
    rahmen
}

pub fn vereinen(
    a: Option<(u32, u32, u32, u32)>,
    b: Option<(u32, u32, u32, u32)>,
) -> Option<(u32, u32, u32, u32)> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))),
        (a, b) => a.or(b),
    }
}

/// Rahmen auf gerade Kanten weiten (HEVC mit 4:2:0 braucht das).
pub fn ausschnitt(rahmen: (u32, u32, u32, u32), voll_breite: u32, voll_hoehe: u32) -> Masse {
    let (x, y) = (rahmen.0 & !1, rahmen.1 & !1);
    let x1 = (rahmen.2 + rahmen.2 % 2).min(voll_breite & !1);
    let y1 = (rahmen.3 + rahmen.3 % 2).min(voll_hoehe & !1);
    Masse {
        breite: x1 - x,
        hoehe: y1 - y,
        x,
        y,
        voll_breite,
        voll_hoehe,
    }
}

/// Was in einem Ordner liegt: Maße und Bildzahl je Clip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inhalt {
    pub masse: Masse,
    pub clips: Vec<(Clip, usize)>,
}

impl Inhalt {
    pub fn schreiben(&self) -> String {
        let m = self.masse;
        let mut t = format!(
            "masse {} {} {} {} {} {}\n",
            m.breite, m.hoehe, m.x, m.y, m.voll_breite, m.voll_hoehe
        );
        for (c, n) in &self.clips {
            t.push_str(&format!("{} {n}\n", c.name()));
        }
        t
    }

    /// `None` bei beschädigtem Inhalt; unbekannte Zeilen werden übergangen.
    pub fn lesen(text: &str) -> Option<Self> {
        let mut masse = None;
        let mut clips = Vec::new();
        for zeile in text.lines() {
            let mut teile = zeile.split_whitespace();
            let Some(wort) = teile.next() else { continue };
            let zahlen: Vec<u32> = teile.map_while(|t| t.parse().ok()).collect();
            if wort == "masse" {
                let [b, h, x, y, vb, vh] = zahlen[..] else {
                    return None;
                };
                let passt = |kante, start, voll: u32| {
                    kante > 0 && voll <= MAX_KANTE && start <= voll && kante <= voll - start
                };
                if !passt(b, x, vb) || !passt(h, y, vh) {
                    return None;
                }
                masse = Some(Masse {
                    breite: b,
                    hoehe: h,
                    x,
                    y,
                    voll_breite: vb,
                    voll_hoehe: vh,
                });
            } else if let (Some(clip), [n]) = (Clip::aus_name(wort), &zahlen[..])
                && (1..=MAX_BILDER).contains(&(*n as usize))
            {
                clips.push((clip, *n as usize));
            }
        }
        Some(Self {
            masse: masse?,
            clips,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ausschnitt_ueber_mehrere_bilder_und_gerade_kanten() {
        let bild = |punkte: &[(usize, usize)]| {
            let mut p = vec![0u8; 10 * 8 * 4];
            for &(x, y) in punkte {
                p[(y * 10 + x) * 4 + 3] = 200;
            }
            p
        };
        let a = sichtbar(&bild(&[(3, 1), (4, 2)]), 10);
        assert_eq!(a, Some((3, 1, 5, 3)));
        let b = sichtbar(&bild(&[(6, 6)]), 10);
        let m = ausschnitt(vereinen(a, b).unwrap(), 10, 8);
        assert_eq!((m.x, m.y, m.breite, m.hoehe), (2, 0, 6, 8));
        assert_eq!(sichtbar(&bild(&[]), 10), None);
    }

    #[test]
    fn inhaltsdatei_hin_und_zurueck() {
        let inhalt = Inhalt {
            masse: ausschnitt((10, 20, 110, 220), VOLL_BREITE, VOLL_HOEHE),
            clips: vec![(Clip::Idle, 120), (Clip::Rede, 6)],
        };
        assert_eq!(Inhalt::lesen(&inhalt.schreiben()), Some(inhalt));
        assert_eq!(Inhalt::lesen("Unsinn"), None);
        assert_eq!(Inhalt::lesen("masse 10 10 5 0 12 12\nidle 3"), None);
        assert_eq!(Inhalt::lesen("masse 0 10 0 0 12 12"), None);
    }

    #[test]
    fn ausschnitt_folgt_dem_vollbild() {
        let m = ausschnitt((124, 110, 620, 550), VOLL_BREITE, VOLL_HOEHE);
        assert_eq!(
            m.im_rahmen((5.0, 7.0, 620.0, 550.0)),
            (67.0, 62.0, 248.0, 220.0)
        );
    }
}

//! Tonart als Stelle im Camelot-Rad.

use serde::{Deserialize, Serialize};

/// Stelle im Camelot-Rad (1..=12), Moll (A) oder Dur (B).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tonart {
    pub rad: u8,
    pub moll: bool,
}

const MOLL: [&str; 12] = [
    "gis-Moll", "es-Moll", "b-Moll", "f-Moll", "c-Moll", "g-Moll", "d-Moll", "a-Moll", "e-Moll",
    "h-Moll", "fis-Moll", "cis-Moll",
];
const DUR: [&str; 12] = [
    "H-Dur", "Fis-Dur", "Des-Dur", "As-Dur", "Es-Dur", "B-Dur", "F-Dur", "C-Dur", "G-Dur", "D-Dur",
    "A-Dur", "E-Dur",
];

impl Tonart {
    /// Aus dem Grundton (0 = C … 11 = H) und dem Tongeschlecht.
    pub fn aus_grundton(halbton: u8, moll: bool) -> Self {
        // Im Quintenzirkel liegt jeder Schritt sieben Halbtöne weiter; C-Dur ist 8, a-Moll 8.
        let dur = if moll {
            (halbton + 3) % 12
        } else {
            halbton % 12
        };
        let quinten = (dur * 7) % 12;
        Self {
            rad: (quinten + 7) % 12 + 1,
            moll,
        }
    }

    pub fn name(self) -> &'static str {
        let i = usize::from((self.rad + 11) % 12);
        if self.moll { MOLL[i] } else { DUR[i] }
    }

    /// Schreibweise der DJs, etwa „8A“.
    pub fn camelot(self) -> String {
        format!("{}{}", self.rad, if self.moll { 'A' } else { 'B' })
    }

    /// Harmonisch mischbar: Nachbar im Rad oder Paralleltonart.
    pub fn passt_zu(self, andere: Self) -> bool {
        let abstand = (i16::from(self.rad) - i16::from(andere.rad)).rem_euclid(12);
        if self.moll == andere.moll {
            matches!(abstand, 0 | 1 | 11)
        } else {
            abstand == 0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grundtoene_landen_an_der_richtigen_stelle() {
        assert_eq!(Tonart::aus_grundton(0, false).name(), "C-Dur");
        assert_eq!(Tonart::aus_grundton(9, true).name(), "a-Moll");
        assert_eq!(Tonart::aus_grundton(4, true).name(), "e-Moll");
        assert_eq!(Tonart::aus_grundton(7, false).name(), "G-Dur");
        assert_eq!(Tonart::aus_grundton(5, true).name(), "f-Moll");
        assert_eq!(Tonart::aus_grundton(9, true).camelot(), "8A");
        assert_eq!(Tonart::aus_grundton(11, false).name(), "H-Dur");
        let gis = Tonart::aus_grundton(8, true);
        assert_eq!((gis.name(), gis.camelot().as_str()), ("gis-Moll", "1A"));
    }

    #[test]
    fn nachbarn_im_rad_passen() {
        let a = Tonart {
            rad: 12,
            moll: true,
        };
        assert!(a.passt_zu(Tonart { rad: 1, moll: true }));
        assert!(a.passt_zu(Tonart {
            rad: 12,
            moll: false
        }));
        assert!(!a.passt_zu(Tonart { rad: 2, moll: true }));
        assert!(!a.passt_zu(Tonart {
            rad: 1,
            moll: false
        }));
    }
}

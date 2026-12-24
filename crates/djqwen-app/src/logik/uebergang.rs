//! Der Farbübergang: eine harte Kante wandert von rechts nach links.

/// Dauer des bewusst ausgelösten oder automatischen Übergangs in Sekunden.
pub const DAUER_MIX: f64 = 6.0;
/// Dauer beim Überspringen.
pub const DAUER_SPRUNG: f64 = 1.4;
const DAUER_ZURUECK: f64 = 0.5;

fn weich(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Lage der Kante: 1 = rechter Rand, 0,5 = beim Bären, 0 = linker Rand.
/// In der Mitte verweilt sie, dort wird „gemischt“.
pub fn kante(fortschritt: f64) -> f64 {
    let p = fortschritt.clamp(0.0, 1.0);
    if p < 0.36 {
        1.0 - 0.47 * weich(p / 0.36)
    } else if p < 0.64 {
        0.53 - 0.06 * (p - 0.36) / 0.28
    } else {
        0.47 * (1.0 - weich((p - 0.64) / 0.36))
    }
}

/// Wie stark sich beide Wellenformen überlappen (0..1), am stärksten in der Mitte.
pub fn ueberlappung(fortschritt: f64) -> f64 {
    let p = fortschritt.clamp(0.0, 1.0);
    weich(p / 0.3) * weich((1.0 - p) / 0.3)
}

#[derive(Clone, Copy, Debug)]
pub struct Uebergang {
    pub dauer: f64,
    pub vergangen: f64,
    /// Bei Abbruch: Kantenlage beim Abbruch und seitdem vergangene Zeit.
    abbruch: Option<(f64, f64)>,
}

/// Ergebnis eines Zeitschritts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand {
    Laeuft,
    Fertig,
    Verworfen,
}

impl Uebergang {
    pub fn neu(dauer: f64) -> Self {
        Self {
            dauer: dauer.max(0.1),
            vergangen: 0.0,
            abbruch: None,
        }
    }

    pub fn fortschritt(&self) -> f64 {
        (self.vergangen / self.dauer).clamp(0.0, 1.0)
    }

    pub fn wird_abgebrochen(&self) -> bool {
        self.abbruch.is_some()
    }

    pub fn kante(&self) -> f64 {
        match self.abbruch {
            Some((von, seit)) => von + (1.0 - von) * weich(seit / DAUER_ZURUECK),
            None => kante(self.fortschritt()),
        }
    }

    pub fn ueberlappung(&self) -> f64 {
        match self.abbruch {
            Some((_, seit)) => {
                ueberlappung(self.fortschritt()) * (1.0 - weich(seit / DAUER_ZURUECK))
            }
            None => ueberlappung(self.fortschritt()),
        }
    }

    pub fn abbrechen(&mut self) {
        if self.abbruch.is_none() {
            self.abbruch = Some((self.kante(), 0.0));
        }
    }

    /// Fortschritt von außen setzen (der Ton zählt die Zeit).
    pub fn setzen(&mut self, fortschritt: f64) {
        if self.abbruch.is_none() {
            self.vergangen = self.dauer * fortschritt.clamp(0.0, 1.0);
        }
    }

    pub fn vorruecken(&mut self, dt: f64) -> Stand {
        if let Some((_, seit)) = &mut self.abbruch {
            *seit += dt;
            if *seit >= DAUER_ZURUECK {
                Stand::Verworfen
            } else {
                Stand::Laeuft
            }
        } else {
            self.vergangen += dt;
            if self.vergangen >= self.dauer {
                Stand::Fertig
            } else {
                Stand::Laeuft
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kante_laeuft_stetig_von_rechts_nach_links_und_verweilt_in_der_mitte() {
        assert_eq!(kante(0.0), 1.0);
        assert!((kante(0.5) - 0.5).abs() < 1e-9);
        assert_eq!(kante(1.0), 0.0);
        let mut vorher = kante(0.0);
        for i in 1..=1000 {
            let k = kante(f64::from(i) / 1000.0);
            assert!(k <= vorher + 1e-12);
            assert!(vorher - k < 0.01, "Sprung bei {i}");
            vorher = k;
        }
        assert!(kante(0.4) - kante(0.6) < 0.06);
    }

    #[test]
    fn fertig_nach_der_dauer() {
        let mut u = Uebergang::neu(2.0);
        assert_eq!(u.vorruecken(1.0), Stand::Laeuft);
        assert_eq!(u.vorruecken(1.1), Stand::Fertig);
    }

    #[test]
    fn abbruch_faehrt_die_kante_zurueck() {
        let mut u = Uebergang::neu(6.0);
        u.vorruecken(3.0);
        let mitte = u.kante();
        u.abbrechen();
        assert!((u.kante() - mitte).abs() < 1e-9);
        assert_eq!(u.vorruecken(0.25), Stand::Laeuft);
        assert!(u.kante() > mitte);
        assert_eq!(u.vorruecken(0.3), Stand::Verworfen);
        assert!((u.kante() - 1.0).abs() < 1e-9);
    }
}

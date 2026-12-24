//! Wann angesagt wird. Den Ton erzeugt die App (Systemstimme), die Regie legt ihn in den
//! Übergang.

use std::sync::Arc;

use djqwen_dj::{Ansagelage, Ansager};
use djqwen_modell::Titel;

/// So lange vor dem Wechsel wird die Ansage bestellt (Sekunden).
pub const VORLAUF: f64 = 30.0;
/// Die Ansage soll bis zu diesem Anteil der Mischung fertig sein: dann übernimmt der neue
/// Titel.
const ENDE_IM_MIX: f64 = 0.45;
/// Die Musik wird kurz vor dem ersten Wort leiser.
const ABSENKEN: f64 = 0.25;

pub struct Ansageauftrag {
    pub marke: u64,
    /// Text aus den Vorlagen; ein KI-Server darf ihn ersetzen.
    pub text: String,
    pub titel: Arc<Titel>,
    pub vorher: Option<Arc<Titel>>,
    pub wunsch: bool,
    pub tempo: Option<(f64, f64)>,
    pub stunde: Option<u8>,
}

impl Ansageauftrag {
    pub fn lage(&self) -> Ansagelage<'_> {
        Ansagelage {
            vorher: self.vorher.as_deref(),
            titel: &self.titel,
            wunsch: self.wunsch,
            tempo: self.tempo,
            stunde: self.stunde,
        }
    }
}

/// Die Ansage zu einem Eintrag der Liste.
pub(super) struct Ansagen {
    ansager: Ansager,
    /// Nummer des Eintrags, über den schon entschieden ist.
    fuer: Option<u64>,
    marke: u64,
    auftrag: Option<Ansageauftrag>,
    ton: Option<(Vec<f32>, u32)>,
    /// Zum Start: Ton, sobald er da ist.
    pub sofort: bool,
}

impl Ansagen {
    pub fn neu(saat: u64) -> Self {
        Self {
            ansager: Ansager::neu(saat),
            fuer: None,
            marke: 0,
            auftrag: None,
            ton: None,
            sofort: false,
        }
    }

    pub fn entschieden(&self, nummer: u64) -> bool {
        self.fuer == Some(nummer)
    }

    pub fn verwerfen(&mut self) {
        self.fuer = None;
        self.auftrag = None;
        self.ton = None;
        self.sofort = false;
        self.marke += 1;
    }

    /// Entscheiden, ob zu diesem Eintrag geredet wird, und den Text bestellen.
    pub fn planen(&mut self, nummer: u64, lage: Ansageauftrag, gerede: f64) {
        self.verwerfen();
        self.fuer = Some(nummer);
        if let Some(text) = self.ansager.ansage(&lage.lage(), gerede) {
            self.auftrag = Some(Ansageauftrag {
                marke: self.marke,
                text,
                ..lage
            });
        }
    }

    pub fn auftrag(&mut self) -> Option<Ansageauftrag> {
        self.auftrag.take()
    }

    pub fn bereit(&mut self, marke: u64, pcm: Vec<f32>, rate: u32) {
        if marke == self.marke && !pcm.is_empty() && rate > 0 {
            self.ton = Some((pcm, rate));
        }
    }

    /// Länge der fertigen Ansage in Sekunden.
    pub fn laenge(&self) -> Option<f64> {
        self.ton
            .as_ref()
            .map(|(p, r)| p.len() as f64 / f64::from(*r))
    }

    /// Den Ton einmal herausgeben.
    pub fn nehmen(&mut self) -> Option<(Vec<f32>, u32)> {
        self.sofort = false;
        self.ton.take()
    }
}

/// Ab welcher Stelle des laufenden Titels gesprochen wird: so, dass die Ansage vor der
/// Mitte des Übergangs (`ab`, `dauer`) endet. Ohne Mischung ist `ab` das Titelende.
pub fn beginn(ab: f64, dauer: f64, laenge: f64) -> f64 {
    let ende = if dauer > 0.0 {
        ab + dauer * ENDE_IM_MIX
    } else {
        ab - 0.5
    };
    (ende - laenge - ABSENKEN).max(0.0)
}

/// Die Stimme auf eine Lautstärke bringen, die neben Musik (-14 LUFS) gut zu verstehen ist.
pub fn aussteuern(pcm: &mut [f32]) {
    let spitze = pcm.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    // Nur was wirklich klingt zählt, Pausen nicht.
    let laut: Vec<f32> = pcm.iter().copied().filter(|x| x.abs() > 0.02).collect();
    if spitze <= 0.0 || laut.is_empty() {
        return;
    }
    let mittel = (laut.iter().map(|x| x * x).sum::<f32>() / laut.len() as f32).sqrt();
    let faktor = (0.2 / mittel).min(0.95 / spitze).min(8.0);
    pcm.iter_mut().for_each(|x| *x *= faktor);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn die_ansage_endet_vor_der_mitte_der_mischung() {
        assert!((beginn(200.0, 8.0, 4.0) - (200.0 + 3.6 - 4.25)).abs() < 1e-9);
        assert!((beginn(180.0, 0.0, 3.0) - 176.25).abs() < 1e-9);
        assert_eq!(beginn(2.0, 0.0, 5.0), 0.0);
    }

    #[test]
    fn leise_stimme_wird_angehoben_ohne_zu_uebersteuern() {
        let mut p = vec![0.0, 0.05, -0.05, 0.05, 0.0];
        aussteuern(&mut p);
        assert!((p[1] - 0.2).abs() < 1e-6 && p[0] == 0.0, "{p:?}");
        let mut p = vec![0.9, 0.03, 0.03, 0.03, 0.03, 0.03, 0.03, 0.03, 0.03, 0.03];
        aussteuern(&mut p);
        assert!(p[0] <= 0.951, "{p:?}");
        let mut still = vec![0.0; 4];
        aussteuern(&mut still);
        assert_eq!(still, [0.0; 4]);
    }
}

//! Tonart aus der Verteilung der zwölf Halbtöne, mit geschätzter Stimmung.

use djqwen_modell::Tonart;

use super::RATE;
use super::spektrum::spektren;

const WEIT: usize = 8192;

/// Profile nach Krumhansl/Kessler und Temperley, ab dem Grundton.
const PROFILE: [([f64; 12], [f64; 12]); 2] = [
    (
        [
            6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
        ],
        [
            6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
        ],
    ),
    (
        [5.0, 2.0, 3.5, 2.0, 4.5, 4.0, 2.0, 4.5, 2.0, 3.5, 1.5, 4.0],
        [5.0, 2.0, 3.5, 4.5, 2.0, 4.0, 2.0, 4.5, 3.5, 2.0, 1.5, 4.0],
    ),
];

pub(crate) fn bestimmen(mono: &[f32]) -> Option<Tonart> {
    // (Tonhöhe in Halbtönen über A, Gewicht) der Spitzen im Spektrum.
    let mut gipfel: Vec<(f32, f32)> = Vec::new();
    spektren(mono, WEIT, WEIT / 2, |b| {
        let je_bin = RATE as f32 / WEIT as f32;
        let (von, bis) = ((55.0 / je_bin) as usize, (2000.0 / je_bin) as usize);
        let hoechster = b[von..bis].iter().fold(0.0f32, |m, &x| m.max(x));
        if hoechster < 1e-3 {
            return;
        }
        for i in von.max(1)..bis {
            let (l, m, r) = (b[i - 1], b[i], b[i + 1]);
            if m > l && m >= r && m > 0.05 * hoechster {
                let (l, m_log, r) = ((l + 1e-9).ln(), (m + 1e-9).ln(), (r + 1e-9).ln());
                let d = 0.5 * (l - r) / (l - 2.0 * m_log + r).min(-1e-9);
                let hz = (i as f32 + d.clamp(-0.5, 0.5)) * je_bin;
                // Die Höhe selbst als Gewicht: Die vielen kleinen Spitzen aus Schlagzeug
                // und Verzerrung zählen so kaum.
                gipfel.push((12.0 * (hz / 440.0).log2(), m));
            }
        }
    });
    let (mut sin, mut cos) = (0.0f64, 0.0f64);
    for &(ton, g) in &gipfel {
        let w = std::f64::consts::TAU * f64::from(ton);
        sin += w.sin() * f64::from(g);
        cos += w.cos() * f64::from(g);
    }
    let stimmung = (sin.atan2(cos) / std::f64::consts::TAU) as f32;
    let mut toene = [0.0f64; 12];
    for &(ton, g) in &gipfel {
        // Halbton 0 ist A, gezählt wird ab C.
        let klasse = ((ton - stimmung).round() as i64 + 9).rem_euclid(12) as usize;
        toene[klasse] += f64::from(g);
    }
    let mut beste = (f64::MIN, 0u8, false);
    let mut zweite = f64::MIN;
    for grund in 0..12u8 {
        for moll in [false, true] {
            let wert = PROFILE
                .iter()
                .map(|(dur, m)| aehnlich(&toene, if moll { m } else { dur }, usize::from(grund)))
                .sum::<f64>()
                / PROFILE.len() as f64;
            if wert > beste.0 {
                zweite = beste.0;
                beste = (wert, grund, moll);
            } else {
                zweite = zweite.max(wert);
            }
        }
    }
    let (wert, grund, moll) = beste;
    // Deutlich ähnlich, oder mäßig ähnlich und klar vor allen anderen.
    (wert > 0.55 || (wert > 0.45 && wert - zweite > 0.08))
        .then(|| Tonart::aus_grundton(grund, moll))
}

/// Korrelation zwischen Verteilung und gedrehtem Profil.
fn aehnlich(toene: &[f64; 12], profil: &[f64; 12], grund: usize) -> f64 {
    let mt = toene.iter().sum::<f64>() / 12.0;
    let mp = profil.iter().sum::<f64>() / 12.0;
    let (mut k, mut t, mut p) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        let a = toene[(i + grund) % 12] - mt;
        let b = profil[i] - mp;
        k += a * b;
        t += a * a;
        p += b * b;
    }
    if t > 1e-12 { k / (t * p).sqrt() } else { 0.0 }
}

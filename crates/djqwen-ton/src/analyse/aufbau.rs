//! Hörbarer Bereich, Wellenform, Energie und die Stellen zum Ein- und Aussteigen.

use djqwen_modell::{Analyse, WELLE_JE_SEKUNDE};

use super::RATE;
use super::spektrum::{Anschlaege, FENSTER, SCHRITT};

/// Leiser als das gilt als still (-50 dBFS).
const STILLE: f32 = 0.003_2;

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

pub(crate) fn hoerbar(mono: &[f32]) -> (f64, f64) {
    let block = RATE as usize / 100;
    let laut = |b: &[f32]| rms(b) > STILLE;
    let dauer = mono.len() as f64 / f64::from(RATE);
    let von = mono.chunks(block).position(laut);
    let bis = mono.chunks(block).rposition(laut);
    match (von, bis) {
        (Some(a), Some(b)) => (
            (a * block) as f64 / f64::from(RATE),
            (((b + 1) * block) as f64 / f64::from(RATE)).min(dauer),
        ),
        _ => (0.0, dauer),
    }
}

pub(crate) fn wellenform(mono: &[f32]) -> Vec<u8> {
    let je = f64::from(RATE) / WELLE_JE_SEKUNDE;
    let n = (mono.len() as f64 / je).ceil() as usize;
    let werte: Vec<f32> = (0..n)
        .map(|i| {
            let a = (i as f64 * je) as usize;
            let b = (((i + 1) as f64 * je) as usize).min(mono.len());
            rms(&mono[a.min(b)..b])
        })
        .collect();
    let mut sortiert = werte.clone();
    sortiert.sort_by(f32::total_cmp);
    let oben = sortiert
        .get(sortiert.len().saturating_sub(1) * 98 / 100)
        .copied()
        .unwrap_or(0.0)
        .max(0.01);
    werte
        .into_iter()
        .map(|w| ((w / oben).min(1.0) * 255.0).round() as u8)
        .collect()
}

/// Gefühlte Energie aus Anschlagdichte, Höhen, Verzerrung und Antrieb; an echter Musik von
/// der Ballade bis zum Metal geeicht. Lautheit und ein gleichmäßiger Puls sind die
/// Untergrenze für Klänge, die ganz außerhalb davon liegen.
pub(crate) fn energie(a: &Anschlaege, lufs: f64, sicherheit: f64) -> f64 {
    let wert =
        0.044 * a.dichte + 0.266 * a.hoehen + 0.863 * a.rauschen + 0.1585 * (1.0 + a.antrieb).ln()
            - 0.618;
    let laut = ((lufs + 30.0) / 24.0).clamp(0.0, 1.0);
    wert.max(0.15 * laut + 0.15 * sicherheit).clamp(0.02, 0.98)
}

/// So weit hinten darf der Einstieg höchstens liegen (Sekunden).
const EINSTIEG_BIS: f64 = 25.0;
/// Vor diesem Anteil des hörbaren Titels wird nicht ausgestiegen.
const AUSSTIEG_AB: f64 = 0.83;

/// Einstieg, wo der Titel zu tragen beginnt, Ausstieg vor dem Ausklang, beide auf
/// Phrasengrenzen.
pub(crate) fn marken(mono: &[f32], o: &Anschlaege, a: &mut Analyse) {
    // Takte zwischen aufeinanderfolgenden Einsen.
    let eins: Vec<f64> = a
        .schlaege
        .iter()
        .skip(usize::from(a.takt_versatz))
        .step_by(4)
        .map(|&t| f64::from(t))
        .collect();
    let zahl = eins.len().saturating_sub(1);
    if zahl < 8 {
        return;
    }
    let stelle = |t: f64| ((t * f64::from(RATE)).max(0.0) as usize).min(mono.len());
    let laut: Vec<f32> = eins
        .windows(2)
        .map(|w| rms(&mono[stelle(w[0])..stelle(w[1])]))
        .collect();
    // Bassschläge: Bassdrum und Bass auf den Zählzeiten.
    let bass_bei = |t: f32| {
        let f = ((f64::from(t) * f64::from(RATE) - (FENSTER / 2) as f64) / SCHRITT as f64).max(0.0)
            as usize;
        o.tief[f.saturating_sub(3).min(o.tief.len())..(f + 4).min(o.tief.len())]
            .iter()
            .fold(0.0f32, |m, &x| m.max(x))
    };
    let bass: Vec<f32> = (0..zahl)
        .map(|i| {
            let ab = usize::from(a.takt_versatz) + 4 * i;
            a.schlaege[ab..ab + 4]
                .iter()
                .map(|&t| bass_bei(t))
                .sum::<f32>()
                / 4.0
        })
        .collect();
    let dreiviertel = |x: &[f32]| {
        let mut s = x.to_vec();
        s.sort_by(f32::total_cmp);
        s[s.len() * 3 / 4].max(1e-6)
    };
    let (voll, voll_bass) = (dreiviertel(&laut), dreiviertel(&bass));
    let mittel = |x: &[f32], von: usize, bis: usize| {
        let teil = &x[von.min(zahl)..bis.min(zahl)];
        teil.iter().sum::<f32>() / teil.len().max(1) as f32
    };

    // Phrasen sind vier Takte lang; sie beginnen dort, wo sich am meisten ändert.
    let neues = |b: usize| {
        let (l0, l1) = (
            mittel(&laut, b.saturating_sub(2), b),
            mittel(&laut, b, b + 2),
        );
        let (t0, t1) = (
            mittel(&bass, b.saturating_sub(2), b),
            mittel(&bass, b, b + 2),
        );
        (l1 - l0).abs() / voll + 0.5 * (t1 - t0).abs() / voll_bass
    };
    let versatz = (0..4)
        .map(|v| {
            (
                v,
                (v..zahl)
                    .step_by(4)
                    .filter(|&b| b >= 2)
                    .map(neues)
                    .sum::<f32>(),
            )
        })
        .fold((0, 0.0), |best, x| if x.1 > best.1 { x } else { best })
        .0;
    let grenzen: Vec<usize> = (versatz..zahl).step_by(4).collect();

    let traegt = |b: usize| {
        laut[b] >= 0.45 * voll
            && mittel(&laut, b, b + 4) >= 0.6 * voll
            && mittel(&bass, b, b + 4) >= 0.45 * voll_bass
    };
    let bis = a.klang_von + EINSTIEG_BIS;
    let frueh: Vec<usize> = std::iter::once(0)
        .chain(grenzen.iter().copied().filter(|&b| b > 0))
        .filter(|&b| eins[b] <= bis)
        .collect();
    let ein = frueh.iter().copied().find(|&b| traegt(b)).or_else(|| {
        // Langes Vorspiel: wenigstens die kräftigste Stelle.
        frueh.iter().copied().reduce(|x, y| {
            if mittel(&laut, y, y + 4) > 1.2 * mittel(&laut, x, x + 4) {
                y
            } else {
                x
            }
        })
    });
    if let Some(b) = ein {
        a.einstieg = eins[b].max(0.0);
    }

    let fruehest = a.klang_von + AUSSTIEG_AB * (a.klang_bis - a.klang_von);
    let spaet: Vec<usize> = grenzen
        .iter()
        .copied()
        .filter(|&b| eins[b] >= fruehest - 0.05 && b + 4 <= zahl)
        .collect();
    // Wo der Ausklang beginnt, fällt die Lautstärke; sonst möglichst acht Takte vor Schluss.
    let abfall =
        |b: usize| (mittel(&laut, b.saturating_sub(4), b) - mittel(&laut, b, b + 4)) / voll;
    let aus = spaet
        .iter()
        .copied()
        .find(|&b| abfall(b) > 0.2)
        .or_else(|| spaet.iter().copied().rfind(|&b| b + 8 <= zahl))
        .or_else(|| spaet.first().copied())
        .unwrap_or_else(|| {
            (0..zahl)
                .find(|&b| eins[b] >= fruehest - 0.05)
                .unwrap_or(zahl - 1)
                .min(zahl - 2)
        });
    a.ausstieg = eins[aus];
}

//! Kurzzeitspektren und die Anschlagstärke daraus.

use realfft::RealFftPlanner;

use super::RATE;

pub(crate) const FENSTER: usize = 1024;
pub(crate) const SCHRITT: usize = 256;
/// Bins bis etwa 150 Hz (Bassdrum, Bass).
const TIEF_BIS: usize = 8;
/// Snare: etwa 200 Hz bis 4 kHz.
const MITTE: std::ops::Range<usize> = 9..186;
/// Becken: ab etwa 6 kHz.
const HOCH_AB: usize = 280;
/// Ab 2 kHz.
const HOEHEN_AB: usize = 93;
/// 0,5 bis 5 kHz.
const BAND: std::ops::Range<usize> = 23..232;

/// Ruft `je` mit den Beträgen jedes Fensters auf.
pub(crate) fn spektren(mono: &[f32], fenster: usize, schritt: usize, mut je: impl FnMut(&[f32])) {
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(fenster);
    let form: Vec<f32> = (0..fenster)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / fenster as f32).cos())
        .collect();
    let mut ein = fft.make_input_vec();
    let mut aus = fft.make_output_vec();
    let mut arbeit = fft.make_scratch_vec();
    let mut betraege = vec![0.0; aus.len()];
    let mut ab = 0;
    while ab < mono.len() {
        let da = (mono.len() - ab).min(fenster);
        ein.fill(0.0);
        for (z, (x, w)) in ein.iter_mut().zip(mono[ab..ab + da].iter().zip(&form)) {
            *z = x * w;
        }
        if fft
            .process_with_scratch(&mut ein, &mut aus, &mut arbeit)
            .is_ok()
        {
            for (b, k) in betraege.iter_mut().zip(&aus) {
                *b = k.norm() * 2.0 / fenster as f32;
            }
            je(&betraege);
        }
        ab += schritt;
    }
}

pub(crate) struct Anschlaege {
    /// Zunahme über alle Frequenzen, gleitendes Mittel abgezogen.
    pub alle: Vec<f32>,
    /// Dasselbe nur im Bass.
    pub tief: Vec<f32>,
    pub mitte: Vec<f32>,
    pub hoch: Vec<f32>,
    /// Für die Energie: Höhenanteil (ab 2 kHz) der lauten Hälfte.
    pub hoehen: f64,
    /// Rauschanteil (spektrale Flachheit 0,5 bis 5 kHz) im ruhigen Viertel: Verzerrte
    /// Gitarren und Becken heben ihn.
    pub rauschen: f64,
    /// Fluss je Sekunde im ruhigen Viertel: wie sehr es auch dann noch treibt.
    pub antrieb: f64,
    /// Deutliche Anschläge je Sekunde.
    pub dichte: f64,
}

/// Werte je Sekunde.
pub(crate) fn je_sekunde() -> f64 {
    f64::from(RATE) / SCHRITT as f64
}

pub(crate) fn anschlaege(mono: &[f32]) -> Anschlaege {
    let mut vorher = vec![0.0f32; FENSTER / 2 + 1];
    let (mut alle, mut tief) = (Vec::new(), Vec::new());
    let (mut mitte, mut hoch) = (Vec::new(), Vec::new());
    // (Energie, Höhenanteil, Flachheit) jedes zweiten Fensters.
    let mut klang: Vec<(f64, f64, f64)> = Vec::new();
    let mut gerade = true;
    spektren(mono, FENSTER, SCHRITT, |b| {
        let (mut a, mut t, mut m, mut h) = (0.0, 0.0, 0.0, 0.0);
        for (i, (&x, alt)) in b.iter().zip(&mut vorher).enumerate() {
            let laut = (1.0 + 200.0 * x).ln();
            let mehr = (laut - *alt).max(0.0);
            *alt = laut;
            a += mehr;
            if i < TIEF_BIS {
                t += mehr;
            } else if MITTE.contains(&i) {
                m += mehr;
            } else if i >= HOCH_AB {
                h += mehr;
            }
        }
        if gerade {
            let quadrat = |x: &f32| f64::from(*x) * f64::from(*x);
            let energie: f64 = b.iter().skip(1).map(quadrat).sum();
            let hoehen: f64 = b.iter().skip(HOEHEN_AB).map(quadrat).sum();
            let teil = &b[BAND];
            let n = teil.len() as f64;
            let log: f64 = teil.iter().map(|&x| (f64::from(x) + 1e-7).ln()).sum();
            let linear: f64 = teil.iter().map(|&x| f64::from(x) + 1e-7).sum();
            klang.push((
                energie,
                hoehen / energie.max(1e-12),
                (log / n).exp() / (linear / n),
            ));
        }
        gerade = !gerade;
        alle.push(a);
        tief.push(t);
        mitte.push(m);
        hoch.push(h);
    });
    let je = je_sekunde() as usize;
    let viertel = |mut x: Vec<f64>| {
        x.sort_by(f64::total_cmp);
        x.get(x.len() / 4).copied().unwrap_or(0.0)
    };
    let antrieb = viertel(
        alle.chunks(je)
            .map(|c| c.iter().map(|&x| f64::from(x)).sum::<f64>() / c.len() as f64)
            .collect(),
    );
    // Jedes zweite Fenster: `je / 2` davon sind eine Sekunde.
    let rauschen = viertel(
        klang
            .chunks((je / 2).max(1))
            .map(|c| c.iter().map(|k| k.2).sum::<f64>() / c.len() as f64)
            .collect(),
    );
    let mut energien: Vec<f64> = klang.iter().map(|k| k.0).collect();
    energien.sort_by(f64::total_cmp);
    let mitte_energie = energien.get(energien.len() / 2).copied().unwrap_or(0.0);
    let laute = klang.iter().filter(|k| k.0 >= mitte_energie);
    let hoehen = laute.clone().map(|k| k.1).sum::<f64>() / laute.count().max(1) as f64;
    let klar = ohne_mittel(&alle);
    let mittel = klar.iter().sum::<f32>() / klar.len().max(1) as f32;
    let gipfel = klar
        .windows(3)
        .filter(|w| w[1] > w[0] && w[1] >= w[2] && w[1] > 3.0 * mittel)
        .count();
    let dichte = gipfel as f64 * je_sekunde() / klar.len().max(1) as f64;
    Anschlaege {
        alle: klar,
        tief: ohne_mittel(&tief),
        mitte: ohne_mittel(&mitte),
        hoch: ohne_mittel(&hoch),
        hoehen,
        rauschen,
        antrieb,
        dichte,
    }
}

fn ohne_mittel(x: &[f32]) -> Vec<f32> {
    let halb = (0.2 * je_sekunde()) as usize;
    let mut summe = vec![0.0f64; x.len() + 1];
    for (i, &v) in x.iter().enumerate() {
        summe[i + 1] = summe[i] + f64::from(v);
    }
    x.iter()
        .enumerate()
        .map(|(i, &v)| {
            let (a, b) = (i.saturating_sub(halb), (i + halb + 1).min(x.len()));
            (v - ((summe[b] - summe[a]) / (b - a) as f64) as f32).max(0.0)
        })
        .collect()
}

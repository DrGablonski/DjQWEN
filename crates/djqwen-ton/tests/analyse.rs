mod gemeinsam;

use std::time::Instant;

use djqwen_modell::{Fehler, Tonart};
use djqwen_ton::{ANALYSE_FASSUNG, analysieren};
use gemeinsam::*;

/// Abstand zum nächsten Taktanfang in Sekunden.
fn daneben(erster: f64, soll: f64, takt: f64) -> f64 {
    let d = (erster - soll).rem_euclid(takt);
    d.min(takt - d)
}

fn pruefe_tempo(bpm: f64, erster: f64, grundton: u8, moll: bool) -> (f64, f64) {
    let s = Stueck {
        bpm,
        erster,
        grundton,
        moll,
        dauer: 40.0,
        ..Stueck::default()
    };
    let a = untersuchen(&s.wav());
    let takt = 240.0 / bpm;
    let fehler = ((a.bpm - bpm).abs(), daneben(a.erster_schlag, erster, takt));
    println!(
        "{bpm}: {:.3} BPM, Eins {:.1} ms daneben, Sicherheit {:.2}",
        a.bpm,
        fehler.1 * 1000.0,
        a.sicherheit
    );
    assert!(fehler.0 < 0.05, "{bpm}: {}", a.bpm);
    assert!(
        fehler.1 < 0.012,
        "{bpm}: {} statt {erster}",
        a.erster_schlag
    );
    assert!(a.sicherheit > 0.8, "{bpm}: {}", a.sicherheit);
    assert_eq!(
        a.tonart,
        Some(Tonart::aus_grundton(grundton, moll)),
        "{bpm}"
    );
    assert!((a.dauer - 40.0).abs() < 0.01 && a.fassung == ANALYSE_FASSUNG);
    assert!(a.lufs > -35.0 && a.lufs < -8.0 && a.spitze > 0.3 && a.spitze <= 1.0);
    assert!((a.welle.len() as f64 - 800.0).abs() <= 1.0);
    fehler
}

#[test]
fn langsame_tempi() {
    pruefe_tempo(80.0, 0.3, 9, true);
    pruefe_tempo(92.5, 1.1, 0, false);
    pruefe_tempo(104.0, 0.05, 2, true);
}

#[test]
fn mittlere_tempi() {
    pruefe_tempo(120.0, 0.25, 7, false);
    pruefe_tempo(123.45, 0.8, 4, true);
    pruefe_tempo(128.0, 0.0, 5, false);
}

#[test]
fn schnelle_tempi() {
    pruefe_tempo(140.0, 0.4, 11, true);
    pruefe_tempo(157.3, 0.6, 3, false);
    pruefe_tempo(174.0, 0.2, 6, true);
}

#[test]
fn einstieg_und_ausstieg_auf_phrasen() {
    let s = Stueck {
        dauer: 96.25,
        vorspiel: 8,
        ausklang: 8,
        ..Stueck::default()
    };
    let a = untersuchen(&s.wav());
    // 48 Takte zu 2 s: voll von Takt 8 bis 40.
    assert!((a.einstieg - 16.25).abs() < 0.02, "{}", a.einstieg);
    assert!((a.ausstieg - 80.25).abs() < 0.02, "{}", a.ausstieg);
    assert!(a.klang_von < 0.3 && a.klang_bis > 95.0);
    assert!(a.energie > 0.2 && a.energie < 0.9, "{}", a.energie);
}

#[test]
fn ohne_festes_tempo_keine_sicherheit() {
    // Rauschen.
    let mut z = 1u32;
    let rauschen: Vec<f32> = (0..RATE as usize * 20)
        .map(|_| {
            z = z.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (z >> 16) as f32 / 65_536.0 * 0.4 - 0.2
        })
        .collect();
    let a = untersuchen(&wav(&rauschen, RATE));
    assert!(!a.taktfest(), "{a:?}");
    assert_eq!(a.tonart, None);
    // Ein Schlagzeuger, der immer schneller wird.
    let mut klicks = vec![0.0f32; RATE as usize * 30];
    let (mut t, mut abstand) = (0.3f64, 0.65f64);
    while t < 29.0 {
        let ab = (t * f64::from(RATE)) as usize;
        for i in 0..400 {
            klicks[ab + i] = 0.6 * (i as f32 * 0.4).sin() * (-(i as f32) / 80.0).exp();
        }
        t += abstand;
        abstand *= 0.985;
    }
    let a = untersuchen(&wav(&klicks, RATE));
    assert!(a.sicherheit < 0.4, "{} bei {}", a.sicherheit, a.bpm);
}

#[test]
fn stille_am_rand_und_abbruch_und_muell() {
    let mut mono = vec![0.0f32; RATE as usize * 3];
    mono.extend(Stueck::default().mono());
    mono.extend(vec![0.0f32; RATE as usize * 4]);
    let daten = wav(&mono, RATE);
    let a = untersuchen(&daten);
    assert!((a.klang_von - 3.25).abs() < 0.03, "{}", a.klang_von);
    assert!((a.klang_bis - 33.0).abs() < 0.3, "{}", a.klang_bis);

    assert_eq!(
        analysieren(strom(daten), "wav", &|p| p < 0.3),
        Err(Fehler::Abgebrochen)
    );
    for muell in [
        Vec::new(),
        vec![7u8; 5000],
        b"RIFF\0\0\0\0WAVEfmt ".to_vec(),
    ] {
        assert!(analysieren(strom(muell), "wav", &|_| true).is_err());
    }
    let mut kaputt = Stoerstrom::neu(Stueck::default().wav());
    kaputt.panik = true;
    assert!(analysieren(Box::new(kaputt), "wav", &|_| true).is_err());
    let stille = untersuchen(&wav(&vec![0.0; RATE as usize * 8], RATE));
    assert!(!stille.taktfest() && stille.tonart.is_none());
}

/// Nur zum Messen: `cargo test --release -p djqwen-ton -- --ignored --nocapture`.
#[test]
#[ignore]
fn dauer_fuer_vier_minuten() {
    let daten = Stueck {
        dauer: 240.0,
        ..Stueck::default()
    }
    .wav();
    let ab = Instant::now();
    let a = untersuchen(&daten);
    println!(
        "4 Minuten in {:.2} s: {:.3} BPM",
        ab.elapsed().as_secs_f64(),
        a.bpm
    );
}

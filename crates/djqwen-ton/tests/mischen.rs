//! Taktgenaues Mischen, gemessen am ausgegebenen Signal.

mod gemeinsam;

use djqwen_ton::{Ereignis, Mischart, Mischplan};
use gemeinsam::*;

const AUSGABE: f64 = 48_000.0;
const DECKE: f32 = 0.892;

/// Einsatzzeiten (Rahmen) der Klicks bei `hz`, durch ein schmales Bandpassfilter gehört.
fn klicks(x: &[f32], hz: f64) -> Vec<usize> {
    let w = std::f64::consts::TAU * hz / AUSGABE;
    let alpha = w.sin() / (2.0 * 6.0);
    let (b0, a1, a2) = (
        alpha / (1.0 + alpha),
        -2.0 * w.cos() / (1.0 + alpha),
        (1.0 - alpha) / (1.0 + alpha),
    );
    let mut y = vec![0.0f64; x.len()];
    // Zweimal filtern, damit das andere Deck sicher draußen bleibt.
    let mut quelle: Vec<f64> = x.iter().map(|&v| f64::from(v)).collect();
    for _ in 0..2 {
        for i in 2..quelle.len() {
            y[i] = b0 * (quelle[i] - quelle[i - 2]) - a1 * y[i - 1] - a2 * y[i - 2];
        }
        quelle.copy_from_slice(&y);
    }
    let mut zeiten = Vec::new();
    let weit = 4800;
    let mut i = 0;
    while i < y.len() {
        let ende = (i + weit).min(y.len());
        let gipfel = y[i..ende].iter().fold(0.0f64, |m, v| m.max(v.abs()));
        // Tief genug für den letzten Klick des ausblendenden Decks.
        if gipfel < 0.002 {
            i = ende;
            continue;
        }
        let erster = i + y[i..ende]
            .iter()
            .position(|v| v.abs() > 0.4 * gipfel)
            .unwrap();
        let ende = (erster + weit).min(y.len());
        let gipfel = y[erster..ende].iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let einsatz = erster.saturating_sub(96)
            + y[erster.saturating_sub(96)..ende]
                .iter()
                .position(|v| v.abs() > 0.4 * gipfel)
                .unwrap();
        zeiten.push(einsatz);
        i = einsatz + weit;
    }
    zeiten
}

/// Mischt zwei erzeugte Stücke und gibt den größten Schlagversatz in Sekunden zurück.
fn mische(bpm_alt: f64, bpm_neu: f64, sofort: bool) -> f64 {
    mische_schwankend((bpm_alt, 0.0), (bpm_neu, 0.0), sofort)
}

/// Wie [`mische`], je Titel (Tempo, Schwankung).
fn mische_schwankend(tempo_alt: (f64, f64), tempo_neu: (f64, f64), sofort: bool) -> f64 {
    let (bpm_alt, bpm_neu) = (tempo_alt.0, tempo_neu.0);
    let alt = Stueck {
        bpm: bpm_alt,
        drift: tempo_alt.1,
        erster: 0.25,
        dauer: 40.0,
        klick_hz: 3000.0,
        ..Stueck::default()
    };
    let neu = Stueck {
        bpm: bpm_neu,
        drift: tempo_neu.1,
        erster: 0.6,
        dauer: 40.0,
        klick_hz: 9000.0,
        grundton: 4,
        ..Stueck::default()
    };
    let (alt, neu) = (alt.wav(), neu.wav());
    let (a, b) = (untersuchen(&alt), untersuchen(&neu));
    let mut p = Pruefstand::neu(8.0);
    p.spieler.spielen(ladung("t:alt", alt, Some(a.clone())));
    p.spieler.vorbereiten(ladung("t:neu", neu, Some(b.clone())));
    let mut plan = Mischplan::berechnen(Some(&a), Some(&b), 1.0, 40.0, 8.0, sofort);
    assert_eq!(plan.art, Mischart::Taktgenau, "{plan:?}");
    if !sofort {
        // Die Prüfstücke haben keinen Ausklang; früher beginnen spart Zeit.
        plan.ab = a.zeit(8.0);
    }
    p.spieler.mischen(plan);
    let mut mitte_gesehen = false;
    p.bis("Wechsel", |s, e| {
        if let Some(m) = s.mischung
            && (0.3..0.7).contains(&m)
        {
            mitte_gesehen = true;
            assert_eq!(s.aktuell.as_deref(), Some("t:alt"));
            assert_eq!(s.naechster.as_deref(), Some("t:neu"));
            assert!(s.naechste_position >= plan.einstieg - 0.1);
        }
        e.iter().any(|e| matches!(e, Ereignis::Gewechselt { .. }))
    });
    assert!(mitte_gesehen);
    let s = p.bis("danach", |s, _| {
        s.aktuell.as_deref() == Some("t:neu") && s.mischung.is_none() && s.tempo == 1.0
    });
    assert_eq!(s.naechster, None);
    p.warten(150);
    p.spieler.pause(true);
    p.warten(30);

    let x = p.links();
    assert!(p.spitze() <= DECKE, "{}", p.spitze());
    assert!(
        laengste_luecke(&x, 0.002) < 960,
        "Lücke {}",
        laengste_luecke(&x, 0.002)
    );
    let (sprung, wo) = groesster_sprung(&x[960..x.len() - 960]);
    // Klicks bei 9 kHz sind steil; ein Knackser wäre deutlich größer.
    assert!(sprung < 0.45, "{sprung} bei {wo}");

    let (von, bis) = (
        ((plan.ab + 0.08 * plan.dauer) * AUSGABE) as usize,
        ((plan.ab + 0.92 * plan.dauer) * AUSGABE) as usize,
    );
    let im_mix = |z: &usize| (von..bis).contains(z);
    let a_klicks = klicks(&x, 3000.0);
    let b_klicks: Vec<usize> = klicks(&x, 9000.0).into_iter().filter(im_mix).collect();
    // Alle Schläge der Mischung sind beim neuen Deck zu finden. Bei halbem Tempo hat es
    // nur halb so viele.
    let q = plan.tempo_alt.1;
    let schlaege = plan.dauer * 0.84 * bpm_alt * (1.0 + q) / 2.0 / 60.0;
    let erwartet = (schlaege * bpm_neu / (bpm_alt * q)) as usize;
    assert!(
        b_klicks.len() + 2 >= erwartet,
        "{} von {erwartet}",
        b_klicks.len()
    );
    let mut groesster = 0;
    for &k in &b_klicks {
        // Jeder Schlag des neuen Decks braucht einen Partner im alten.
        let abstand = a_klicks.iter().map(|&j| j.abs_diff(k)).min().unwrap();
        groesster = groesster.max(abstand);
    }
    let versatz = groesster as f64 / AUSGABE;
    println!(
        "{bpm_alt} → {bpm_neu}: {} Schläge, größter Versatz {:.1} ms",
        b_klicks.len(),
        versatz * 1000.0
    );
    versatz
}

#[test]
fn schneller_werden() {
    assert!(mische(120.0, 126.0, true) < 0.012);
}

#[test]
fn langsamer_werden_mit_krummem_tempo() {
    assert!(mische(128.0, 121.3, false) < 0.012);
}

/// Zwei Schlagzeuger ohne Klick: der eine zieht an, der andere schleppt.
#[test]
fn schwankende_tempi_bleiben_zusammen() {
    assert!(mische_schwankend((118.0, 0.03), (122.0, -0.03), false) < 0.020);
}

#[test]
fn halbes_tempo() {
    assert!(mische(140.0, 72.0, true) < 0.012);
}

#[test]
fn weit_auseinander_wird_auf_die_eins_geschnitten() {
    let alt = Stueck {
        bpm: 90.0,
        dauer: 30.0,
        klick_hz: 3000.0,
        ..Stueck::default()
    }
    .wav();
    let neu = Stueck {
        bpm: 123.0,
        dauer: 30.0,
        klick_hz: 9000.0,
        ..Stueck::default()
    }
    .wav();
    let (a, b) = (untersuchen(&alt), untersuchen(&neu));
    let mut p = Pruefstand::neu(8.0);
    p.spieler.spielen(ladung("t:alt", alt, Some(a.clone())));
    p.spieler.vorbereiten(ladung("t:neu", neu, Some(b.clone())));
    let plan = Mischplan::berechnen(Some(&a), Some(&b), 2.0, 30.0, 4.0, true);
    assert_eq!(plan.art, Mischart::Schnitt, "{plan:?}");
    let takt = |x: f64| (x / 4.0 - (x / 4.0).round()).abs() < 0.02;
    assert!(
        takt(a.schlag(plan.ab)) && takt(b.schlag(plan.einstieg)),
        "{plan:?}"
    );
    assert!((1.2..=3.0).contains(&plan.dauer), "{plan:?}");
    p.spieler.mischen(plan);
    let s = p.bis("Wechsel", |s, _| {
        s.aktuell.as_deref() == Some("t:neu") && s.mischung.is_none()
    });
    assert_eq!(s.tempo, 1.0);
    p.warten(100);
    let x = p.links();
    assert!(p.spitze() <= DECKE);
    assert!(laengste_luecke(&x, 0.002) < 960);
    let (sprung, wo) = groesster_sprung(&x[960..x.len() - 960]);
    assert!(sprung < 0.45, "{sprung} bei {wo}");
    // Der neue Titel setzt mit seiner Eins genau dort ein, wo der alte seine hätte. Verglichen
    // wird im Signal, die Ausgabe selbst läuft um den Puffer versetzt.
    let erster = klicks(&x, 9000.0)[0];
    let abstand = klicks(&x, 3000.0)
        .iter()
        .map(|&k| k.abs_diff(erster))
        .min()
        .unwrap();
    let versatz = abstand as f64 / AUSGABE;
    assert!(versatz < 0.012, "{versatz}");
    assert!((erster as f64 / AUSGABE - plan.ab).abs() < 0.1, "{plan:?}");
}

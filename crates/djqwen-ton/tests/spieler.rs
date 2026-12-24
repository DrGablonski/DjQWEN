//! Verhalten des Spielers über die stumme Ausgabe.

mod gemeinsam;

use std::time::{Duration, Instant};

use djqwen_modell::Kennung;
use djqwen_ton::{Ausgabe, Ereignis, Ladung, Mischart, Mischplan, Spieler};
use gemeinsam::*;

const DECKE: f32 = 0.892;
/// Größter natürlicher Unterschied eines 220-Hz-Tons mit Scheitel 0,5 bei 48 kHz,
/// samt etwas Spielraum für zwei überlagerte Töne.
const GLATT: f32 = 0.04;

fn ton(kennung: &str, hz: f64, sekunden: f64) -> Ladung {
    ladung(kennung, sinus(hz, sekunden, 0.5), None)
}

fn k(s: &str) -> Kennung {
    s.into()
}

fn fehler(e: &[Ereignis]) -> usize {
    e.iter()
        .filter(|e| matches!(e, Ereignis::Fehler { .. }))
        .count()
}

fn plan(ab: f64, einstieg: f64, dauer: f64) -> Mischplan {
    Mischplan {
        ab,
        einstieg,
        dauer,
        art: Mischart::Weich,
        tempo_alt: (1.0, 1.0),
        tempo_neu: (1.0, 1.0),
    }
}

#[test]
fn anfang_bis_ende() {
    let mut p = Pruefstand::neu(4.0);
    assert_eq!(p.spieler.stand().aktuell, None);
    p.spieler.spielen(ton("t:a", 220.0, 3.0));
    let s = p.bis("läuft", |s, _| s.position > 0.5 && s.pegel[0] > 0.1);
    assert_eq!(s.aktuell, Some(k("t:a")));
    assert!(s.spielt && !s.laedt && s.geraet == Ok("Stumm".into()));
    assert!((s.dauer - 3.0).abs() < 0.01);
    let s = p.bis("Ende", |_, e| e.contains(&Ereignis::Beendet(k("t:a"))));
    assert_eq!(s.aktuell, None);
    assert!(!s.spielt);
    assert_eq!(p.ereignisse[0], Ereignis::Begonnen(k("t:a")));
    assert!(p.hat(&Ereignis::BaldZuEnde(k("t:a"))));
    // Das Ereignis kommt, bevor der Ring ausgespielt ist.
    p.warten(100);
    assert_eq!(p.spieler.stand().baender, [0.0; 24]);
    let x = p.ab_ton();
    assert!(
        (x.len() as f64 / 48_000.0 - 3.0).abs() < 0.05,
        "{}",
        x.len()
    );
    assert!(groesster_sprung(&x).0 < GLATT);
}

#[test]
fn pause_springen_und_lautstaerke_ohne_knackser() {
    let mut p = Pruefstand::neu(1.0);
    p.spieler.spielen(ton("t:a", 220.0, 30.0));
    p.bis("läuft", |s, _| s.position > 0.3);
    // 220 Hz liegen im siebten oder achten Band; die Lautstärke ändert daran nichts.
    p.spieler.lautstaerke(0.0);
    p.warten(100);
    let b = p.spieler.stand().baender;
    assert!(b[6].max(b[7]) > 0.6 && b[18] < 0.1, "{b:?}");
    p.spieler.lautstaerke(1.0);

    let ab = Instant::now();
    p.spieler.pause(true);
    p.bis("steht", |s, _| !s.spielt);
    p.warten(60);
    assert_eq!(p.spieler.stand().baender, [0.0; 24]);
    let steht = p.spieler.stand().position;
    let laenge = p.links().len();
    p.warten(100);
    assert_eq!(p.links().len(), laenge, "Pause liefert noch Ton");
    assert_eq!(p.spieler.stand().position, steht);
    assert!(ab.elapsed() < Duration::from_secs(2));

    // Springen in der Pause wirkt sofort auf den Stand.
    p.spieler.springen(10.0);
    p.bis("gesprungen", |s, _| (s.position - 10.0).abs() < 0.02);
    p.spieler.pause(false);
    p.bis("weiter", |s, _| s.spielt && s.position > 10.3);

    p.spieler.springen(20.0);
    let ab = Instant::now();
    p.bis("zweiter Sprung", |s, _| s.position >= 20.0);
    assert!(
        ab.elapsed() < Duration::from_millis(250),
        "{:?}",
        ab.elapsed()
    );

    p.spieler.lautstaerke(0.2);
    p.warten(150);
    let x = p.links();
    let ende = &x[x.len() - 2400..];
    let spitze = ende.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!((spitze - 0.1).abs() < 0.01, "{spitze}");
    assert!(groesster_sprung(&x).0 < GLATT, "{:?}", groesster_sprung(&x));
}

#[test]
fn nahtlos_in_den_vorbereiteten_titel() {
    let mut p = Pruefstand::neu(2.0);
    p.spieler.spielen(ton("t:a", 220.0, 3.0));
    // Mit anderer Abtastrate als das Gerät.
    let daten = sinus_mit(44_100, 330.0, 3.0, 0.5);
    p.spieler.vorbereiten(ladung("t:b", daten, None));
    let s = p.bis("bereit", |s, _| s.naechster_bereit);
    assert_eq!(s.naechster, Some(k("t:b")));
    let s = p.bis("gewechselt", |_, e| {
        e.iter().any(|e| matches!(e, Ereignis::Gewechselt { .. }))
    });
    assert!(p.hat(&Ereignis::Gewechselt {
        von: k("t:a"),
        nach: k("t:b")
    }));
    assert_eq!(s.naechster, None);
    p.bis("Ende", |_, e| e.contains(&Ereignis::Beendet(k("t:b"))));
    p.warten(100);
    let x = p.ab_ton();
    assert!(
        (x.len() as f64 / 48_000.0 - 6.0).abs() < 0.05,
        "{}",
        x.len()
    );
    assert!(
        laengste_luecke(&x, 0.001) < 480,
        "{}",
        laengste_luecke(&x, 0.001)
    );
    assert!(groesster_sprung(&x).0 < GLATT, "{:?}", groesster_sprung(&x));
}

#[test]
fn neuer_titel_schneidet_weich() {
    let mut p = Pruefstand::neu(1.0);
    p.spieler.spielen(ton("t:a", 220.0, 20.0));
    p.bis("läuft", |s, _| s.position > 0.2);
    p.spieler.vorbereiten(ton("t:x", 440.0, 20.0));
    p.spieler.spielen(ton("t:b", 330.0, 20.0));
    let ab = Instant::now();
    let s = p.bis("neu", |s, _| {
        s.aktuell == Some(k("t:b")) && s.position > 0.05
    });
    assert!(ab.elapsed() < Duration::from_millis(400));
    assert_eq!(s.naechster, None);
    p.warten(200);
    let x = p.links();
    assert!(laengste_luecke(&x, 0.001) < 480);
    assert!(groesster_sprung(&x).0 < GLATT, "{:?}", groesster_sprung(&x));
}

#[test]
fn abbrechen_blendet_zurueck() {
    let mut p = Pruefstand::neu(2.0);
    p.spieler.spielen(ton("t:a", 220.0, 30.0));
    p.spieler.vorbereiten(ton("t:b", 330.0, 30.0));
    p.spieler.mischen(plan(0.5, 2.0, 6.0));
    p.bis("mitten drin", |s, _| s.mischung.is_some_and(|m| m > 0.4));
    p.spieler.mischen_abbrechen();
    // Während des Zurückblendens vorgemerkt: kommt danach an die Reihe.
    let s = p.bis("zurück", |s, _| s.mischung.is_none());
    assert_eq!(s.aktuell, Some(k("t:a")));
    assert_eq!(s.naechster, Some(k("t:b")));
    let s = p.bis("Ziel wieder am Einstieg", |s, _| {
        (s.naechste_position - 2.0).abs() < 0.01
    });
    assert!(s.naechster_bereit, "{s:?}");
    p.warten(200);
    assert!(
        !p.ereignisse
            .iter()
            .any(|e| matches!(e, Ereignis::Gewechselt { .. }))
    );
    let x = p.links();
    let (sprung, wo) = groesster_sprung(&x);
    assert!(
        sprung < GLATT,
        "{sprung} bei {wo}: {:?}",
        &x[wo - 6..wo + 8]
    );
    assert!(laengste_luecke(&x, 0.001) < 480);
    assert!(p.spitze() <= DECKE);
    // Am Ende ist nur noch der alte Ton zu hören.
    let ende = &x[x.len() - 4800..];
    let nulldurchgaenge = ende
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    assert!((21..=23).contains(&nulldurchgaenge), "{nulldurchgaenge}");

    // Ein zweiter Anlauf läuft durch; danach Vorbereitetes wird übernommen.
    let jetzt = p.spieler.stand().position;
    p.spieler.mischen(plan(jetzt + 0.3, 2.0, 1.0));
    p.bis("mischt", |s, _| s.mischung.is_some());
    p.spieler.vorbereiten(ton("t:c", 440.0, 30.0));
    let s = p.bis("durch", |s, _| {
        s.aktuell == Some(k("t:b")) && s.mischung.is_none()
    });
    assert_eq!(s.naechster, Some(k("t:c")), "{s:?} {:?}", p.ereignisse);
    p.spieler.verwerfen();
    p.bis("verworfen", |s, _| s.naechster.is_none());
    assert_eq!(fehler(&p.ereignisse), 0);
}

#[test]
fn geraet_weg_und_wieder_da() {
    let mut p = Pruefstand::neu(1.0);
    p.spieler.spielen(ton("t:a", 220.0, 30.0));
    p.bis("läuft", |s, _| s.position > 0.5);
    p.geraet.setzen(None);
    let s = p.bis("weg", |s, e| {
        e.contains(&Ereignis::GeraetWeg) && s.geraet.is_err()
    });
    assert!(!s.spielt);
    let steht = s.position;
    p.warten(700);
    assert!((p.spieler.stand().position - steht).abs() < 0.01);
    // Kommt mit anderer Abtastrate zurück.
    p.geraet.setzen(Some(44_100));
    let s = p.bis("da", |s, e| e.contains(&Ereignis::GeraetDa) && s.spielt);
    assert!(
        (s.position - steht).abs() < 0.15,
        "{} / {steht}",
        s.position
    );
    p.bis("weiter", |s, _| s.position > steht + 0.5);
    // Ratenwechsel ohne Verlust: keine Meldung, Position läuft weiter.
    let vorher = p.spieler.stand().position;
    p.geraet.setzen(Some(48_000));
    let s = p.bis("48 kHz", |s, _| s.position > vorher + 0.5);
    assert!(s.position < vorher + 1.5);
    let weg = p
        .ereignisse
        .iter()
        .filter(|e| **e == Ereignis::GeraetWeg)
        .count();
    assert_eq!(weg, 1);
}

#[test]
fn ansage_senkt_die_musik() {
    let mut p = Pruefstand::neu(4.0);
    p.spieler.spielen(ton("t:a", 220.0, 30.0));
    p.bis("läuft", |s, _| s.position > 0.3);
    p.spieler.ansage(vec![0.0; 22_050], 22_050);
    p.spieler.ansage(Vec::new(), 22_050);
    p.bis("spricht", |s, _| s.ansage);
    p.bis("fertig", |s, e| {
        e.iter().filter(|e| **e == Ereignis::AnsageFertig).count() == 2 && !s.ansage
    });
    p.warten(400);
    let x = p.links();
    let scheitel = |teil: &[f32]| teil.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let kleinster = x[14_400..x.len() - 4800]
        .as_chunks::<480>()
        .0
        .iter()
        .map(|t| scheitel(t))
        .fold(1.0f32, f32::min);
    assert!((kleinster - 0.158).abs() < 0.01, "{kleinster}");
    assert!((scheitel(&x[x.len() - 2400..]) - 0.5).abs() < 0.02);
    assert!(groesster_sprung(&x).0 < GLATT);
}

#[test]
fn lautheit_wird_angeglichen_und_begrenzt() {
    // Ohne bekannte Lautheit wird beim Laden gemessen: ein leiser Ton wird lauter.
    let scheitel = |angleichen: bool, lufs: Option<f64>, a: f64| {
        let mut p = Pruefstand::neu(4.0);
        p.spieler.lautheit_angleichen(angleichen);
        let mut l = ladung("t:a", sinus(1000.0, 8.0, a), None);
        l.lufs = lufs;
        p.spieler.spielen(l);
        p.bis("läuft", |s, _| s.position > 4.0);
        let x = p.links();
        let spitze = x[x.len() - 4800..]
            .iter()
            .fold(0.0f32, |m, v| m.max(v.abs()));
        (spitze, p.spitze())
    };
    assert!((scheitel(false, None, 0.05).0 - 0.05).abs() < 0.002);
    // Höchstens 8 dB Anhebung.
    assert!((scheitel(true, None, 0.02).0 - 0.02 * 2.512).abs() < 0.003);
    assert!((scheitel(true, Some(-8.0), 0.5).0 - 0.25).abs() < 0.01);
    let (_, hoechste) = scheitel(true, Some(-30.0), 0.9);
    assert!(hoechste <= DECKE, "{hoechste}");
}

#[test]
fn kaputte_und_stockende_quellen() {
    let mut p = Pruefstand::neu(4.0);
    p.spieler.spielen(ladung("t:muell", vec![3u8; 4000], None));
    p.bis("Müll", |_, e| {
        fehler(e) == 1 && e.contains(&Ereignis::Beendet(k("t:muell")))
    });

    let mut panik = Stoerstrom::neu(sinus(220.0, 3.0, 0.5));
    panik.panik = true;
    let mut l = ton("t:panik", 220.0, 1.0);
    l.strom = Box::new(panik);
    p.spieler.spielen(l);
    p.bis("Panik", |_, e| e.contains(&Ereignis::Beendet(k("t:panik"))));
    assert_eq!(fehler(&p.ereignisse), 2);

    // Ein kaputter vorbereiteter Titel stört den laufenden nicht.
    p.spieler.spielen(ton("t:a", 220.0, 20.0));
    p.spieler
        .vorbereiten(ladung("t:muell2", vec![3u8; 4000], None));
    let s = p.bis("verworfen", |s, e| fehler(e) == 3 && s.naechster.is_none());
    assert_eq!(s.aktuell, Some(k("t:a")));

    // Mitten im Titel stockt die Leitung.
    let mut traege = Stoerstrom::neu(sinus(220.0, 40.0, 0.5));
    // Weit genug hinten, dass der Vorauslauf erst nach dem Sprung dort ankommt.
    let je_sekunde = u64::from(RATE) * 2;
    traege.stockt_ab = je_sekunde * 30;
    traege.stockt = Duration::from_secs(5);
    let mut l = ton("t:traege", 220.0, 1.0);
    l.strom = Box::new(traege);
    p.spieler.spielen(l);
    p.bis("läuft", |s, _| {
        s.aktuell == Some(k("t:traege")) && s.position > 1.0
    });
    p.spieler.springen(20.0);
    let s = p.bis("stockt", |s, _| s.laedt && s.position > 28.0);
    assert!(s.position < 31.0, "{s:?}");
    p.bis("geht weiter", |s, _| !s.laedt && s.position > 32.0);

    // Ein neuer Titel, der gar nicht aufgeht, löst den laufenden nicht ab.
    p.spieler.spielen(ton("t:b", 220.0, 20.0));
    p.bis("b", |s, _| s.aktuell == Some(k("t:b")));
    p.spieler.spielen(ladung("t:muell3", vec![3u8; 4000], None));
    let s = p.bis("bleibt", |_, e| fehler(e) == 4);
    assert_eq!(s.aktuell, Some(k("t:b")));
    p.warten(100);
    let s = p.spieler.stand();
    assert_eq!(s.aktuell, Some(k("t:b")));
    assert!(!s.laedt && s.spielt, "{s:?}");
    assert!(!p.hat(&Ereignis::Beendet(k("t:b"))));

    // Die Verbindung bricht ab.
    let mut bricht = Stoerstrom::neu(sinus(220.0, 10.0, 0.5));
    bricht.bricht_ab = je_sekunde * 3;
    let mut l = ton("t:bricht", 220.0, 1.0);
    l.strom = Box::new(bricht);
    p.spieler.spielen(l);
    p.bis("abgebrochen", |_, e| {
        e.contains(&Ereignis::Beendet(k("t:bricht")))
    });
    assert_eq!(fehler(&p.ereignisse), 5);
}

#[test]
fn wildes_durcheinander() {
    let mut p = Pruefstand::neu(8.0);
    let stueck = Stueck {
        dauer: 12.0,
        bpm: 125.0,
        ..Stueck::default()
    }
    .wav();
    let a = untersuchen(&stueck);
    let mut z = 12_345u64;
    let mut zufall = move |n: u64| {
        z = z.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (z >> 33) % n
    };
    let ab = Instant::now();
    let mut nummer = 0;
    while ab.elapsed() < Duration::from_secs(6) {
        nummer += 1;
        let neu = |a: &djqwen_modell::Analyse| {
            ladung(&format!("t:{nummer}"), stueck.clone(), Some(a.clone()))
        };
        let s = p.spieler.stand();
        match zufall(15) {
            0 => p.spieler.spielen(neu(&a)),
            1 | 2 => p.spieler.vorbereiten(neu(&a)),
            3 => p.spieler.verwerfen(),
            4 | 5 => {
                let mut plan =
                    Mischplan::berechnen(Some(&a), Some(&a), s.position, 12.0, 3.0, true);
                if zufall(2) == 0 {
                    plan.tempo_alt = (1.0, 1.06);
                    plan.tempo_neu = (0.94, 1.0);
                }
                p.spieler.mischen(plan);
            }
            6 => p.spieler.mischen_abbrechen(),
            7 => p.spieler.pause(zufall(3) == 0),
            8 => p.spieler.springen(zufall(140) as f64 / 10.0),
            9 => p.spieler.lautstaerke(zufall(11) as f64 / 10.0),
            10 => p.spieler.ansage(vec![0.3; zufall(8000) as usize], 16_000),
            11 => p.spieler.lautheit_angleichen(zufall(2) == 0),
            12 => p
                .geraet
                .setzen([None, Some(44_100), Some(48_000), Some(96_000)][zufall(4) as usize]),
            13 => p.spieler.springen(f64::NAN),
            _ => {}
        }
        if zufall(5) == 0 {
            p.geraet.setzen(Some(48_000));
        }
        std::thread::sleep(Duration::from_millis(zufall(40)));
        p.sammeln();
    }
    assert!(p.spitze() <= DECKE, "{}", p.spitze());
    assert_eq!(fehler(&p.ereignisse.iter().filter(|e| !matches!(e, Ereignis::Fehler { kennung: None, text } if text.starts_with("Mischen ohne"))).cloned().collect::<Vec<_>>()), 0, "{:?}", p.ereignisse);
    // Der Mischer lebt noch und tut, was man sagt.
    p.geraet.setzen(Some(48_000));
    p.spieler.lautstaerke(1.0);
    p.spieler.spielen(ton("t:zum-schluss", 220.0, 2.0));
    p.bis("Schluss", |_, e| {
        e.contains(&Ereignis::Beendet(k("t:zum-schluss")))
    });
}

#[test]
fn ohne_geraet_bleibt_alles_bedienbar() {
    if cfg!(target_os = "macos") {
        return; // Dort würde das echte Gerät geöffnet.
    }
    let s = Spieler::neu(Ausgabe::Geraet);
    s.spielen(ton("t:a", 220.0, 1.0));
    s.springen(0.5);
    let ab = Instant::now();
    let mut weg = false;
    loop {
        weg |= s.ereignis() == Some(Ereignis::GeraetWeg);
        let stand = s.stand();
        if weg && stand.geraet.is_err() && stand.aktuell.is_some() {
            assert!(!stand.spielt);
            break;
        }
        assert!(ab.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn verspaetetes_ziel_blendet_weich_ein() {
    let mut p = Pruefstand::neu(2.0);
    p.spieler.spielen(ton("t:a", 220.0, 30.0));
    p.bis("läuft", |s, _| s.position > 0.1);
    // Das Ziel stockt und ist erst lange nach Mischbeginn da.
    let mut traege = Stoerstrom::neu(sinus(330.0, 30.0, 0.5));
    traege.stockt_ab = u64::from(RATE);
    traege.stockt = Duration::from_millis(900);
    let mut l = ton("t:b", 330.0, 1.0);
    l.strom = Box::new(traege);
    p.spieler.vorbereiten(l);
    p.spieler.mischen(plan(0.5, 0.0, 6.0));
    p.bis("mischt", |s, _| s.mischung.is_some_and(|m| m > 0.4));
    let x = p.links();
    let (sprung, wo) = groesster_sprung(&x);
    assert!(
        sprung < GLATT,
        "{sprung} bei {wo}: {:?}",
        &x[wo - 6..wo + 8]
    );
}

/// Scheitel des Tons `hz` in Fenstern von 40 ms, alle 5 ms.
fn scheitel(x: &[f32], hz: f64) -> Vec<f32> {
    const N: usize = 1920;
    x.windows(N)
        .step_by(240)
        .map(|f| {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (i, &v) in f.iter().enumerate() {
                let hann = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / N as f64).cos();
                let w = std::f64::consts::TAU * hz * i as f64 / 48_000.0;
                re += f64::from(v) * hann * w.cos();
                im += f64::from(v) * hann * w.sin();
            }
            (4.0 * re.hypot(im) / N as f64) as f32
        })
        .collect()
}

fn langsam(kennung: &str, hz: f64, stockt: Duration) -> Ladung {
    let mut s = Stoerstrom::neu(sinus(hz, 20.0, 0.5));
    (s.stockt_ab, s.stockt) = (0, stockt);
    let mut l = ton(kennung, hz, 0.1);
    l.strom = Box::new(s);
    l
}

/// Läuft die Mischung von `t:a` (200 Hz) nach `t:b` (350 Hz) bis zum Anteil `bis`.
fn in_die_mischung(p: &mut Pruefstand, art: Mischart, bis: f64) {
    p.spieler.spielen(ton("t:a", 200.0, 30.0));
    p.bis("läuft", |s, _| s.position > 0.3);
    p.spieler.vorbereiten(ton("t:b", 350.0, 30.0));
    p.bis("geladen", |s, _| s.naechster_bereit);
    p.spieler.mischen(Mischplan {
        art,
        ..plan(0.5, 0.0, 4.0)
    });
    p.bis("mischt", |s, _| s.mischung.is_some_and(|m| m > bis));
}

#[test]
fn spielen_waehrend_der_mischung_wartet_ohne_pegelsprung() {
    for art in [Mischart::Weich, Mischart::Schnitt] {
        let mut p = Pruefstand::neu(1.0);
        in_die_mischung(&mut p, art, 0.3);
        let ab = p.links().len();
        p.spieler
            .spielen(langsam("t:c", 120.0, Duration::from_millis(1100)));
        p.warten(700);
        assert!(!p.hat(&Ereignis::Begonnen(k("t:c"))));
        let s = p.spieler.stand();
        assert!(s.laedt && s.mischung.is_some(), "{s:?}");
        p.bis("neuer Titel", |s, e| {
            e.contains(&Ereignis::Begonnen(k("t:c"))) && s.position > 0.3
        });
        p.warten(100);
        let x = p.links();
        let sprung = groesster_sprung(&x[x.iter().position(|v| v.abs() > 1e-4).unwrap()..]);
        assert!(sprung.0 < 0.05, "{art:?}: {sprung:?}");
        let davor = &x[ab - 4_800..];
        // Die Mischung läuft hörbar weiter, bis der neue Titel kommt.
        let neu = scheitel(davor, 350.0);
        assert!(neu[100] > 0.2, "{art:?}: {}", neu[100]);
        if art == Mischart::Weich {
            // Der fast ausgeblendete alte Titel wird nie wieder lauter.
            let mut tief = f32::MAX;
            for (i, a) in scheitel(davor, 200.0).into_iter().enumerate() {
                assert!(a < tief + 0.04, "{a} nach {tief} bei Fenster {i}");
                tief = tief.min(a);
            }
        }
        let ende = &x[x.len() - 4_800..];
        assert!(scheitel(ende, 120.0)[0] > 0.45);
        assert!(scheitel(ende, 200.0)[0] < 0.02 && scheitel(ende, 350.0)[0] < 0.02);
        assert_eq!(fehler(&p.ereignisse), 0);
    }
}

#[test]
fn das_mischziel_zu_spielen_nutzt_das_geladene_deck() {
    let mut p = Pruefstand::neu(1.0);
    in_die_mischung(&mut p, Mischart::Weich, 0.25);
    // Ein neuer Strom gleicher Kennung: Er darf nicht zu hören sein.
    p.spieler.spielen(ton("t:b", 1000.0, 30.0));
    let ab = Instant::now();
    let s = p.bis("gewechselt", |s, _| s.aktuell == Some(k("t:b")));
    assert!(ab.elapsed() < Duration::from_millis(900));
    assert!(s.position > 0.8, "{s:?}");
    assert!(p.hat(&Ereignis::Begonnen(k("t:b"))));
    p.warten(300);
    let x = p.ab_ton();
    assert!(groesster_sprung(&x).0 < 0.05);
    assert!(scheitel(&x, 1000.0).iter().all(|&a| a < 0.02));
}

/// Liest zehn Sekunden weit, dann ist die Verbindung weg.
fn abgerissen(kennung: &str) -> Ladung {
    let mut s = Stoerstrom::neu(sinus(220.0, 30.0, 0.5));
    s.bricht_ab = 960_000;
    let mut l = ton(kennung, 220.0, 0.1);
    l.strom = Box::new(s);
    l
}

#[test]
fn lesefehler_meldet_sich_erst_wenn_der_puffer_leer_ist() {
    let mut p = Pruefstand::neu(4.0);
    p.spieler.spielen(abgerissen("t:a"));
    p.bis("läuft", |s, _| s.position > 4.0);
    assert_eq!(fehler(&p.ereignisse), 0, "{:?}", p.ereignisse);
    let mut zuletzt = 0.0;
    p.bis("Fehler", |s, e| {
        if fehler(e) == 0 {
            zuletzt = s.position;
        }
        fehler(e) == 1
    });
    assert!(zuletzt > 9.0, "{zuletzt}");
    p.bis("Ende", |_, e| e.contains(&Ereignis::Beendet(k("t:a"))));
    p.warten(100);
    assert!(groesster_sprung(&p.ab_ton()).0 < GLATT);
}

#[test]
fn abgerissene_quelle_wird_sauber_weitergemischt() {
    for geplant in [false, true] {
        let mut p = Pruefstand::neu(4.0);
        p.spieler.spielen(abgerissen("t:a"));
        p.bis("läuft", |s, _| s.position > 0.3);
        p.spieler.vorbereiten(ton("t:b", 330.0, 30.0));
        p.bis("geladen", |s, _| s.naechster_bereit);
        if geplant {
            // Geplant lange hinter der Stelle, an der die Quelle abreißt.
            p.spieler.mischen(plan(25.0, 0.0, 4.0));
        }
        p.bis("mischt", |s, _| s.mischung.is_some());
        assert_eq!(fehler(&p.ereignisse), 0);
        p.bis("gewechselt", |s, _| s.aktuell == Some(k("t:b")));
        p.warten(100);
        let x = p.ab_ton();
        assert!(groesster_sprung(&x).0 < GLATT);
        assert!(laengste_luecke(&x, 0.01) < 480);
    }
}

#[test]
fn nachfolger_ohne_daten_am_titelende() {
    let mut p = Pruefstand::neu(4.0);
    p.spieler.geduld(Duration::from_millis(900));
    p.spieler.spielen(ton("t:a", 220.0, 2.0));
    p.bis("läuft", |s, _| s.position > 0.3);
    p.spieler
        .vorbereiten(langsam("t:b", 330.0, Duration::from_secs(5)));
    let ab = Instant::now();
    p.bis("lädt", |s, _| s.laedt);
    assert_eq!(fehler(&p.ereignisse), 0);
    p.bis("aufgegeben", |_, e| {
        e.contains(&Ereignis::Beendet(k("t:a")))
    });
    assert!(ab.elapsed() < Duration::from_secs(4));
    assert!(
        p.ereignisse
            .iter()
            .any(|e| matches!(e, Ereignis::Fehler { kennung: Some(id), .. } if *id == k("t:b")))
    );
    assert!(!p.spieler.stand().laedt);
}

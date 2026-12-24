//! Regie und Ton-Kern zusammen: erzeugte WAVs, stumme Ausgabe im Zeitraffer.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djqwen_modell::{Analyse, Bestand, Fehler, Kennung, Meldung, Titel, Tonstrom};
use djqwen_ton::Ausgabe;

use super::*;
use crate::logik::katalog::Katalog;
use crate::logik::regie::{Regie, Sitzung};

const TEMPO: f64 = 8.0;
const RATE: u32 = 22_050;
/// Länge der Testtitel in Sekunden.
const LANG: f64 = 12.0;

fn wav(sekunden: f64, frequenz: f64) -> Vec<u8> {
    let n = (sekunden * f64::from(RATE)) as usize;
    let mut w = b"RIFF".to_vec();
    w.extend((36 + 2 * n as u32).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(1u16.to_le_bytes());
    w.extend(RATE.to_le_bytes());
    w.extend((RATE * 2).to_le_bytes());
    w.extend(2u16.to_le_bytes());
    w.extend(16u16.to_le_bytes());
    w.extend(b"data");
    w.extend((2 * n as u32).to_le_bytes());
    for i in 0..n {
        let t = i as f64 / f64::from(RATE);
        let x = (t * frequenz * std::f64::consts::TAU).sin() * 0.2;
        w.extend(((x * 32_000.0) as i16).to_le_bytes());
    }
    w
}

#[derive(Default)]
struct Probe {
    daten: HashMap<Kennung, Vec<u8>>,
    /// Diese Titel lassen sich öffnen, liefern aber nie ein Byte.
    stumm: Mutex<HashSet<Kennung>>,
    /// Diese Titel liefern Unsinn.
    kaputt: Mutex<HashSet<Kennung>>,
    /// Der Server antwortet nicht.
    weg: AtomicBool,
    /// Der Server lehnt die Anmeldung ab.
    abgelehnt: AtomicBool,
    traege: Mutex<HashMap<Kennung, Duration>>,
    anfragen: Mutex<Vec<(Kennung, bool)>>,
}

impl Oeffner for Probe {
    fn oeffnen(&self, t: &Titel, erneut: bool) -> Result<(Box<dyn Tonstrom>, String), Fehler> {
        self.anfragen.lock().unwrap().push((t.id.clone(), erneut));
        let warten = self.traege.lock().unwrap().get(&t.id).copied();
        if let Some(d) = warten {
            std::thread::sleep(d);
        }
        if self.abgelehnt.load(Ordering::Relaxed) {
            return Err(Fehler::Abgelehnt);
        }
        if self.weg.load(Ordering::Relaxed) {
            return Err(Fehler::NichtErreichbar("aus".into()));
        }
        if self.stumm.lock().unwrap().contains(&t.id) {
            return Ok((Box::new(Stumm), "wav".into()));
        }
        let daten = if self.kaputt.lock().unwrap().contains(&t.id) {
            vec![7u8; 5000]
        } else {
            self.daten
                .get(&t.id)
                .cloned()
                .ok_or(Fehler::NichtGefunden)?
        };
        Ok((Box::new(Cursor::new(daten)), "wav".into()))
    }
}

/// Ein Server, der die Verbindung offen hält und schweigt.
struct Stumm;

impl std::io::Read for Stumm {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
}

impl std::io::Seek for Stumm {
    fn seek(&mut self, _: std::io::SeekFrom) -> std::io::Result<u64> {
        Ok(0)
    }
}

impl Tonstrom for Stumm {
    fn laenge(&self) -> Option<u64> {
        None
    }
}

fn id(n: usize) -> Kennung {
    format!("navidrome:{n}").into()
}

fn bestand(anzahl: usize) -> (Arc<Katalog>, Probe) {
    let mut probe = Probe::default();
    let titel = (0..anzahl)
        .map(|n| {
            probe
                .daten
                .insert(id(n), wav(LANG, 220.0 + 40.0 * n as f64));
            Titel {
                id: id(n),
                titel: format!("Titel {n}"),
                kuenstler: format!("Band {n}"),
                dauer: LANG,
                format: "wav".into(),
                ..Titel::default()
            }
        })
        .collect();
    let b = Bestand::neu(titel, vec![], vec![]);
    (Arc::new(Katalog::neu(Arc::new(b), HashMap::new())), probe)
}

struct Lauf {
    regie: Regie,
    probe: Arc<Probe>,
    zuletzt: Instant,
    meldungen: Vec<(Kennung, Meldung)>,
}

impl Lauf {
    fn neu(anzahl: usize) -> Self {
        Self::mit(bestand(anzahl), |w| w)
    }

    fn mit((k, probe): (Arc<Katalog>, Probe), f: impl FnOnce(Tonwerk) -> Tonwerk) -> Self {
        let probe = Arc::new(probe);
        let werk = f(Tonwerk::neu(probe.clone(), Ausgabe::Stumm { tempo: TEMPO }));
        let mut regie = Regie::neu(Arc::default(), Box::new(werk), 5);
        regie.dauer_mix = 3.0;
        regie.katalog_setzen(k);
        Self {
            regie,
            probe,
            zuletzt: Instant::now(),
            meldungen: Vec::new(),
        }
    }

    fn schritt(&mut self) {
        std::thread::sleep(Duration::from_millis(5));
        let dt = self.zuletzt.elapsed().as_secs_f64() * TEMPO;
        self.zuletzt = Instant::now();
        self.regie.vorruecken(dt);
        for (t, m) in self.regie.meldungen() {
            self.meldungen.push((t.id.clone(), m));
        }
    }

    /// Bis die Bedingung gilt; höchstens so viele Sekunden Echtzeit.
    #[track_caller]
    fn bis(&mut self, was: &str, f: impl Fn(&Regie) -> bool) {
        let ende = Instant::now() + Duration::from_secs(15);
        while !f(&self.regie) {
            assert!(
                Instant::now() < ende,
                "{was} trat nicht ein: {:?}, {:?}",
                self.regie.stand(),
                self.regie.fehler
            );
            self.schritt();
        }
    }

    /// So viele Sekunden Titelzeit laufen lassen.
    fn weiter(&mut self, sekunden: f64) {
        let ende = Instant::now() + Duration::from_secs_f64(sekunden / TEMPO);
        while Instant::now() < ende {
            self.schritt();
        }
    }

    fn laeuft(&self) -> Kennung {
        self.regie.aktuell().unwrap().id.clone()
    }

    fn kopf(&self) -> Kennung {
        self.regie.kommend()[0].titel.id.clone()
    }

    /// Spielt hörbar ab dem Anfang.
    fn anlaufen(&mut self) {
        self.regie.umschalten();
        self.bis("Ton", |r| !r.laedt() && r.position() > 0.5);
    }
}

#[test]
fn spielt_und_mischt_von_selbst_in_den_naechsten() {
    let mut l = Lauf::neu(5);
    assert!(!l.regie.spielt());
    assert!(
        l.probe.anfragen.lock().unwrap().is_empty(),
        "beim Start wird nichts geladen"
    );
    l.anlaufen();
    let (erster, zweiter) = (l.laeuft(), l.kopf());
    l.bis("Mischung", |r| {
        r.mischung().is_some() && r.stand().mischung.is_some()
    });
    assert_eq!(l.laeuft(), erster, "bis zum Ende der Mischung der alte");
    assert_eq!(l.regie.mischung().unwrap().ziel.id, zweiter);
    l.bis("Wechsel", |r| r.aktuell().unwrap().id == zweiter);
    assert!(l.regie.mischung().is_none());
    assert!(l.regie.spielt());
    // Und gleich noch einmal.
    let dritter = l.kopf();
    l.bis("zweiter Wechsel", |r| r.aktuell().unwrap().id == dritter);
    assert!(
        l.meldungen
            .iter()
            .any(|m| *m == (erster.clone(), Meldung::Gehoert))
    );
}

#[test]
fn ohne_mischen_folgt_der_naechste_lueckenlos() {
    let mut l = Lauf::neu(4);
    l.regie.automatisch = false;
    l.anlaufen();
    let zweiter = l.kopf();
    l.bis("Wechsel", |r| r.aktuell().unwrap().id == zweiter);
    assert!(l.regie.mischung().is_none());
    assert!(l.regie.spielt());
}

#[test]
fn jetzt_mixen_abbrechen_und_springen() {
    let mut l = Lauf::neu(5);
    l.anlaufen();
    let erster = l.laeuft();
    l.regie.mixen();
    l.bis("Mischung", |r| r.stand().mischung.is_some());
    l.regie.abbrechen();
    l.bis("zurückgenommen", |r| {
        r.mischung().is_none() && r.stand().mischung.is_none()
    });
    assert_eq!(l.laeuft(), erster);
    l.regie.springen(7.0);
    l.bis("Sprung", |r| (r.position() - 7.0).abs() < 2.0);
    let zweiter = l.kopf();
    l.regie.mixen();
    l.bis("Wechsel", |r| r.aktuell().unwrap().id == zweiter);
}

#[test]
fn schnelles_weiterklicken_spielt_nur_den_letzten() {
    let (k, probe) = bestand(10);
    for n in 0..10 {
        probe
            .traege
            .lock()
            .unwrap()
            .insert(id(n), Duration::from_millis(120));
    }
    let mut l = Lauf::mit((k, probe), |w| w);
    l.anlaufen();
    for _ in 0..4 {
        l.regie.weiter();
        l.schritt();
    }
    l.bis("Ruhe", |r| r.mischung().is_none() && !r.laedt());
    let ziel = l.laeuft();
    l.weiter(2.0);
    assert_eq!(l.laeuft(), ziel);
    assert_eq!(l.regie.gespielt().len(), 4);
    assert!(l.regie.fehler.is_none(), "{:?}", l.regie.fehler);
    l.bis("läuft weiter", |r| r.position() > 2.0);
}

#[test]
fn defekter_titel_wird_uebersprungen() {
    let mut l = Lauf::neu(6);
    let erster = l.laeuft();
    l.probe.kaputt.lock().unwrap().insert(erster.clone());
    l.regie.umschalten();
    l.bis("nächster", |r| {
        r.aktuell().unwrap().id != erster && !r.laedt() && r.position() > 0.5
    });
    assert!(l.regie.spielt());
}

#[test]
fn lauter_defekte_halten_an_statt_im_kreis_zu_laufen() {
    let mut l = Lauf::neu(8);
    l.probe.kaputt.lock().unwrap().extend((0..8).map(id));
    l.regie.umschalten();
    l.bis("angehalten", |r| {
        !r.spielt()
            && r.fehler
                .as_deref()
                .is_some_and(|f| f.starts_with("Mehrere"))
    });
    let zahl = l.probe.anfragen.lock().unwrap().len();
    l.weiter(10.0);
    assert!(l.probe.anfragen.lock().unwrap().len() <= zahl + 1);
}

#[test]
fn nach_abgelehnter_anmeldung_oeffnet_wiedergabe_erneut() {
    let mut l = Lauf::neu(4);
    let erster = l.laeuft();
    l.probe.abgelehnt.store(true, Ordering::Relaxed);
    l.regie.umschalten();
    l.bis("abgelehnt", |r| {
        !r.spielt() && r.fehler.as_deref().is_some_and(|f| f.contains("lehnt"))
    });
    // Neu verbunden: Wiedergabe darf nicht ewig „Lädt …“ zeigen.
    l.probe.abgelehnt.store(false, Ordering::Relaxed);
    l.regie.umschalten();
    l.bis("Ton", |r| !r.laedt() && r.position() > 0.5);
    assert_eq!(l.laeuft(), erster);
}

#[test]
fn klick_auf_das_mischziel_oeffnet_nicht_neu() {
    let mut l = Lauf::neu(5);
    l.regie.dauer_mix = 8.0;
    l.anlaufen();
    let ziel = l.kopf();
    l.regie.mixen();
    l.bis("Mischung", |r| r.stand().mischung.is_some());
    l.regie.spiele(&ziel);
    l.bis("Wechsel", |r| {
        r.aktuell().unwrap().id == ziel && r.mischung().is_none() && !r.laedt()
    });
    l.weiter(2.0);
    assert!(
        l.regie.spielt() && l.regie.fehler.is_none(),
        "{:?}",
        l.regie.fehler
    );
    let anfragen = l.probe.anfragen.lock().unwrap();
    let zahl = anfragen.iter().filter(|(i, _)| *i == ziel).count();
    assert_eq!(zahl, 1, "Ziel {ziel}: {anfragen:?}");
}

#[test]
fn bleibt_der_neue_stumm_laeuft_der_alte_weiter() {
    // Der Mischer gibt hier nach einer halben Sekunde auf statt nach 45.
    let mut l = Lauf::mit(bestand(6), |mut w| {
        w.bauer = Box::new(|| {
            let s = Spieler::neu(Ausgabe::Stumm { tempo: TEMPO });
            s.geduld(Duration::from_millis(500));
            s
        });
        w
    });
    l.regie.dauer_mix = 8.0;
    l.anlaufen();
    let ziel = l.kopf();
    // Ein dritter Titel, von dem nie Daten kommen.
    let stumm = (0..6)
        .map(id)
        .find(|i| *i != ziel && *i != l.laeuft())
        .unwrap();
    l.regie.mixen();
    l.bis("Mischung", |r| r.stand().mischung.is_some());
    l.probe.stumm.lock().unwrap().insert(stumm.clone());
    l.regie.spiele(&stumm);
    l.bis("zurück", |r| {
        r.fehler
            .as_deref()
            .is_some_and(|f| f.contains("läuft weiter"))
    });
    assert_eq!(l.laeuft(), ziel, "der hörbare Titel steht wieder da");
    assert!(l.regie.spielt() && !l.regie.laedt());
    assert_ne!(l.kopf(), stumm, "nicht gleich noch einmal");
}

#[test]
fn server_weg_meldet_und_verbindet_sich_selbst_wieder() {
    let mut l = Lauf::neu(4);
    let erster = l.laeuft();
    l.probe.weg.store(true, Ordering::Relaxed);
    l.regie.umschalten();
    l.bis("Meldung", |r| {
        r.fehler
            .as_deref()
            .is_some_and(|f| f.contains("nicht erreichbar"))
    });
    l.probe.weg.store(false, Ordering::Relaxed);
    l.bis("wieder da", |r| !r.laedt() && r.position() > 0.5);
    assert_eq!(l.laeuft(), erster, "nichts übersprungen");
    assert!(l.regie.fehler.is_none());
    assert!(l.probe.anfragen.lock().unwrap().iter().any(|a| a.1));
}

#[test]
fn lange_pause_gibt_das_geraet_frei_und_spielt_danach_weiter() {
    let mut l = Lauf::mit(bestand(4), |w| w.ruhe_nach(2.0));
    l.anlaufen();
    let erster = l.laeuft();
    l.bis("Stück gespielt", |r| r.position() > 3.0);
    l.regie.umschalten();
    let stelle = l.regie.position();
    let vorher = l.probe.anfragen.lock().unwrap().len();
    l.weiter(6.0);
    assert!((l.regie.position() - stelle).abs() < 0.5);
    l.regie.umschalten();
    l.bis("weiter", |r| !r.laedt() && r.position() > stelle + 1.0);
    assert_eq!(l.laeuft(), erster);
    assert!(
        l.probe.anfragen.lock().unwrap().len() > vorher,
        "das Gerät war zu, der Titel wurde neu geöffnet"
    );
    l.regie.aufwachen();
    l.bis("nach dem Aufwachen", |r| !r.laedt() && r.spielt());
}

#[test]
fn sitzung_laedt_pausiert_und_spielt_an_der_stelle_weiter() {
    let mut l = Lauf::neu(5);
    l.anlaufen();
    l.bis("Stück gespielt", |r| r.position() > 4.0);
    l.regie.umschalten();
    let sitzung: Sitzung =
        serde_json::from_str(&serde_json::to_string(&l.regie.sitzung().unwrap()).unwrap()).unwrap();
    let (erster, stelle) = (l.laeuft(), sitzung.position);
    drop(l);

    let (k, probe) = bestand(5);
    let probe = Arc::new(probe);
    let werk = Tonwerk::neu(probe.clone(), Ausgabe::Stumm { tempo: TEMPO });
    let mut regie = Regie::neu(Arc::default(), Box::new(werk), 6);
    regie.sitzung_vormerken(sitzung);
    regie.katalog_setzen(k);
    assert_eq!(regie.aktuell().unwrap().id, erster);
    assert!(!regie.spielt());
    assert!((regie.position() - stelle).abs() < 0.1);
    assert!(probe.anfragen.lock().unwrap().is_empty());
    let mut l = Lauf {
        regie,
        probe,
        zuletzt: Instant::now(),
        meldungen: Vec::new(),
    };
    l.regie.umschalten();
    l.bis("weiter", |r| !r.laedt() && r.position() > stelle + 0.5);
    assert_eq!(l.laeuft(), erster);
}

#[test]
fn das_ende_der_liste_haelt_an() {
    let mut l = Lauf::neu(1);
    l.anlaufen();
    l.bis("zu Ende", |r| !r.spielt());
    l.regie.umschalten();
    l.bis("von vorn", |r| {
        !r.laedt() && r.spielt() && r.position() < 6.0
    });
}

#[test]
fn ordner_quelle_von_der_mediathek_bis_zum_ton() {
    use crate::logik::anschluss::{Anschluss, Zettel, Zulieferer};
    use djqwen_modell::{Geheimnis, QuellenArt, Zugang};

    let tmp = tempfile::tempdir().unwrap();
    let musik = tmp.path().join("Musik");
    std::fs::create_dir_all(&musik).unwrap();
    for n in 0..3 {
        std::fs::write(
            musik.join(format!("0{n} Lied.wav")),
            wav(LANG, 200.0 + 60.0 * f64::from(n)),
        )
        .unwrap();
    }
    let a = Arc::new(
        Anschluss::oeffnen(
            &tmp.path().join("daten"),
            &tmp.path().join("cache"),
            Arc::new(Zettel::default()),
        )
        .unwrap(),
    );
    a.verbinden(&Zugang {
        art: QuellenArt::Ordner,
        adresse: musik.to_string_lossy().into_owned(),
        benutzer: String::new(),
        geheimnis: Geheimnis::Keins,
    })
    .unwrap();
    a.abgleichen(QuellenArt::Ordner, &|_| true).unwrap();
    let zu = Arc::new(Zulieferer::default());
    let werk = Tonwerk::neu(zu.clone(), Ausgabe::Stumm { tempo: TEMPO });
    assert!(zu.0.set(a.clone()).is_ok());
    let mut regie = Regie::neu(Arc::default(), Box::new(werk), 2);
    regie.dauer_mix = 3.0;
    regie.katalog_setzen(Arc::new(a.katalog()));
    let mut l = Lauf {
        regie,
        probe: Arc::default(),
        zuletzt: Instant::now(),
        meldungen: Vec::new(),
    };
    l.anlaufen();
    let zweiter = l.kopf();
    l.bis("Wechsel", |r| r.aktuell().unwrap().id == zweiter);
    assert!(l.regie.fehler.is_none(), "{:?}", l.regie.fehler);
}

#[test]
fn geraet_weg_haelt_an_und_danach_geht_es_weiter() {
    use djqwen_ton::{Pruefgeraet, Spieler};

    let geraet: Arc<Mutex<Option<Pruefgeraet>>> = Arc::default();
    let merken = geraet.clone();
    let (k, probe) = bestand(3);
    let probe = Arc::new(probe);
    let werk = Tonwerk::mit_bauer(
        probe.clone(),
        Box::new(move || {
            let (spieler, g) = Spieler::mit_abgriff(TEMPO, Box::new(|_, _| {}));
            *merken.lock().unwrap() = Some(g);
            spieler
        }),
    );
    let mut regie = Regie::neu(Arc::default(), Box::new(werk), 4);
    regie.katalog_setzen(k);
    let mut l = Lauf {
        regie,
        probe,
        zuletzt: Instant::now(),
        meldungen: Vec::new(),
    };
    l.anlaufen();
    let g = geraet.lock().unwrap().clone().unwrap();
    g.setzen(None);
    l.bis("angehalten", |r| !r.spielt());
    assert!(l.regie.fehler.as_deref().unwrap().contains("Ausgabegerät"));
    g.setzen(Some(44_100));
    let stelle = l.regie.position();
    l.regie.umschalten();
    l.bis("weiter", |r| r.spielt() && r.position() > stelle + 0.5);
}

/// Analyse mit klarem Raster, aber sonst geringer Sicherheit (wie bei handgespielten Songs).
fn raster(bpm: f64) -> Analyse {
    let schlag = 60.0 / bpm;
    let schlaege: Vec<f32> = (0..(LANGE_TITEL / schlag) as usize)
        .map(|i| (i as f64 * schlag) as f32)
        .collect();
    Analyse {
        fassung: 2,
        dauer: LANGE_TITEL,
        bpm,
        sicherheit: 0.05,
        halt: vec![255; schlaege.len()],
        schlaege,
        klang_bis: LANGE_TITEL,
        ausstieg: LANGE_TITEL - 8.0,
        ..Analyse::default()
    }
}

const LANGE_TITEL: f64 = 30.0;

#[test]
fn kurzer_schnitt_bei_verschiedenen_tempi_bleibt_sauber() {
    let (mut probe, mut titel, mut analysen) = (Probe::default(), Vec::new(), HashMap::new());
    for (n, bpm) in [100.0, 140.0, 100.0, 140.0].into_iter().enumerate() {
        probe.daten.insert(id(n), wav(LANGE_TITEL, 220.0));
        titel.push(Titel {
            id: id(n),
            titel: format!("Titel {n}"),
            kuenstler: format!("Band {n}"),
            dauer: LANGE_TITEL,
            format: "wav".into(),
            ..Titel::default()
        });
        analysen.insert(id(n), Arc::new(raster(bpm)));
    }
    let plan = djqwen_ton::Mischplan::berechnen(
        Some(&raster(100.0)),
        Some(&raster(140.0)),
        1.0,
        LANGE_TITEL,
        6.0,
        false,
    );
    assert_eq!(plan.art, djqwen_ton::Mischart::Schnitt, "{plan:?}");
    assert!(plan.dauer > 0.2 && plan.dauer <= 3.0, "{plan:?}");

    let k = Katalog::neu(Arc::new(Bestand::neu(titel, vec![], vec![])), analysen);
    let mut l = Lauf::mit((Arc::new(k), probe), |w| w);
    l.regie.ansagen_an = true;
    l.regie.gerede = 1.0;
    l.anlaufen();
    // Von selbst, dann von Hand.
    for von_hand in [false, true] {
        let ziel = l.kopf();
        if von_hand {
            l.weiter(3.0);
            l.regie.mixen();
        }
        l.bis("Wechsel", |r| r.aktuell().unwrap().id == ziel);
        l.bis("Bild ist weg", |r| {
            r.mischung().is_none() && r.stand().mischung.is_none()
        });
        assert!(!l.regie.lieder().contains(&ziel));
        assert!(
            l.regie.spielt() && l.regie.fehler.is_none(),
            "{:?}",
            l.regie.fehler
        );
        // Die Ansage wird bestellt, auch wenn der Übergang nur kurz ist.
        let davor = l.regie.position();
        l.bis("läuft weiter", |r| r.position() > davor + 2.0);
    }
}

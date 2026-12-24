//! Gegen ein echtes Navidrome. Läuft nur, wenn `DJQWEN_NAVIDROME` eine Adresse
//! nennt (Wegwerf-Server mit den Dateien aus `tests/daten`, Benutzer `probe`,
//! Passwort `probe-passwort`).

use std::io::{Read, Seek, SeekFrom};

use djqwen_modell::{Fehler, Geheimnis, Meldung, QuellenArt, Zugang};
use djqwen_quellen::{Coverlager, Mediathek, anmelden, art_erkennen, verbinden};

#[test]
fn echtes_navidrome() {
    let Ok(adresse) = std::env::var("DJQWEN_NAVIDROME") else {
        return;
    };
    assert_eq!(art_erkennen(&adresse).unwrap(), QuellenArt::Navidrome);
    let cache = tempfile::tempdir().unwrap();
    let mut z = Zugang {
        art: QuellenArt::Navidrome,
        adresse,
        benutzer: "probe".into(),
        geheimnis: Geheimnis::Passwort("falsch".into()),
    };
    assert_eq!(verbinden(&z, cache.path()).err(), Some(Fehler::Abgelehnt));
    z.geheimnis = Geheimnis::Passwort("probe-passwort".into());
    let q = anmelden(&z, cache.path()).unwrap().quelle;
    println!("{:?}", q.pruefen().unwrap());
    let m = Mediathek::oeffnen(&cache.path().join("m.db")).unwrap();
    m.abgleichen(&*q, &|_| true).unwrap();
    let b = m.bestand();
    assert_eq!(b.titel.len(), 4, "{:?}", b.titel);
    for a in &b.alben {
        let lager = Coverlager::neu(&cache.path().join("cover"));
        lager.netz_erlauben(false);
        let bild = lager.cover(Some(&*q), a, 300);
        // Nur die Sommerhits haben ein cover.png im Ordner.
        assert_eq!(bild.is_some(), a.titel == "Sommerhits");
        println!(
            "{} – {}: Cover {:?} -> {:?} Byte",
            a.kuenstler,
            a.titel,
            a.cover,
            bild.as_ref().map(Vec::len)
        );
    }
    let t = b.titel.iter().find(|t| t.titel == "Erstes Lied").unwrap();
    println!("{t:?}");
    let original =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/daten/eins.mp3")).unwrap();
    let mut strom = q.oeffnen(t).unwrap();
    strom.seek(SeekFrom::Start(5000)).unwrap();
    let mut teil = Vec::new();
    strom.read_to_end(&mut teil).unwrap();
    assert_eq!(teil, original[5000..]);
    let text = q.liedtext(t).unwrap().expect("Liedtext");
    println!("{text:?}");
    assert_eq!(text.zeilen[0].ab, Some(1.0));
    q.melden(t, Meldung::Begonnen).unwrap();
    q.melden(t, Meldung::Gehoert).unwrap();
    q.favorit(t, true).unwrap();
    m.abgleichen(&*q, &|_| true).unwrap();
    let neu = m.bestand().titel(&t.id).unwrap().clone();
    assert!(neu.favorit);
    assert_eq!(neu.gespielt, 1);
    q.favorit(t, false).unwrap();
}

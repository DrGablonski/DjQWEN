use std::fs;
use std::io::Read;
use std::path::Path;

use djqwen_modell::{Fehler, Geheimnis, Musikquelle, QuellenArt, Zugang};
use djqwen_quellen::{Mediathek, Ordner, verbinden};

fn daten(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/daten")
        .join(name)
}

fn legen(ziel: &Path, quelle: &str, als: &str) {
    let p = ziel.join(als);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::copy(daten(quelle), p).unwrap();
}

#[test]
fn scannt_gruppiert_und_ueberlebt_kaputtes() {
    let t = tempfile::tempdir().unwrap();
    let w = t.path();
    legen(w, "eins.mp3", "Probe/eins.mp3");
    legen(w, "zwei.flac", "Probe/zwei.flac");
    legen(w, "s1.mp3", "Sommer/CD1/s1.mp3");
    legen(w, "s2.mp3", "Sommer/CD2/s2.mp3");
    legen(w, "bild.png", "Sommer/Folder.png");
    fs::write(w.join("Probe/kaputt.mp3"), b"kein Ton").unwrap();
    fs::write(w.join("Probe/leer.flac"), b"").unwrap();
    fs::write(w.join("Probe/._eins.mp3"), b"Mac-Rest").unwrap();
    fs::write(w.join("Probe/eins.lrc"), "[00:01.00]Zeile eins\n").unwrap();
    std::os::unix::fs::symlink(w, w.join("Probe/schleife")).unwrap();

    let q = Ordner::neu(w);
    let l = q.alles_laden(&|_| true).unwrap();
    assert_eq!(l.titel.len(), 4, "{:?}", l.titel);
    let t1 = l.titel.iter().find(|t| t.titel == "Erstes Lied").unwrap();
    assert_eq!(
        (t1.nummer, t1.jahr, t1.bpm),
        (Some(1), Some(2001), Some(120.0))
    );
    assert_eq!(t1.genres, ["Pop"]);
    assert!(t1.dauer > 1.5 && t1.dauer < 2.5);

    assert_eq!(l.alben.len(), 2, "{:?}", l.alben);
    let probe = l.alben.iter().find(|a| a.titel == "Probeplatte").unwrap();
    assert_eq!(probe.kuenstler, "Testband");
    assert_eq!(probe.titel_ids.len(), 2);
    assert_eq!(probe.cover, None);
    let sommer = l.alben.iter().find(|a| a.titel == "Sommerhits").unwrap();
    assert_eq!(sommer.kuenstler, "Verschiedene Künstler");
    assert_eq!(sommer.titel_ids.len(), 2);
    assert!(sommer.cover.is_some());

    // Neue Instanz ohne Scan: Datei und Cover werden trotzdem gefunden.
    let neu = Ordner::neu(w);
    let mut inhalt = Vec::new();
    neu.oeffnen(t1).unwrap().read_to_end(&mut inhalt).unwrap();
    assert_eq!(inhalt, fs::read(daten("eins.mp3")).unwrap());
    assert_eq!(
        neu.cover(sommer, 300).unwrap().unwrap(),
        fs::read(daten("bild.png")).unwrap()
    );
    assert_eq!(neu.liedtext(t1).unwrap().unwrap().zeilen[0].ab, Some(1.0));

    // Kennungen bleiben gleich, auch wenn der ganze Ordner umzieht.
    let db = tempfile::tempdir().unwrap();
    let m = Mediathek::oeffnen(&db.path().join("m.db")).unwrap();
    m.abgleichen(&q, &|_| true).unwrap();
    let um = w.with_extension("umgezogen");
    fs::rename(w, &um).unwrap();
    assert!(matches!(
        m.abgleichen(&q, &|_| true),
        Err(Fehler::NichtErreichbar(_))
    ));
    assert_eq!(m.bestand().titel.len(), 4);
    let alt = m.bestand();
    m.abgleichen(&Ordner::neu(&um), &|_| true).unwrap();
    assert!(alt.titel.iter().all(|t| m.bestand().titel(&t.id).is_some()));
    fs::remove_dir_all(um).unwrap();
}

#[test]
fn fehlender_ordner() {
    let z = Zugang {
        art: QuellenArt::Ordner,
        adresse: "/gibt/es/nicht".into(),
        benutzer: String::new(),
        geheimnis: Geheimnis::Keins,
    };
    let c = tempfile::tempdir().unwrap();
    assert!(matches!(
        verbinden(&z, c.path()),
        Err(Fehler::NichtErreichbar(_))
    ));
}

#[test]
fn unlesbarer_unterordner_loescht_den_bestand_nicht() {
    let t = tempfile::tempdir().unwrap();
    let w = t.path().join("Musik");
    fs::create_dir_all(w.join("Album")).unwrap();
    for name in ["Album/a.mp3", "Album/b.mp3", "Album/c.mp3", "d.mp3"] {
        fs::copy(daten("eins.mp3"), w.join(name)).unwrap();
    }
    let db = tempfile::tempdir().unwrap();
    let m = Mediathek::oeffnen(&db.path().join("m.db")).unwrap();
    let q = Ordner::neu(&w);
    m.abgleichen(&q, &|_| true).unwrap();
    assert_eq!(m.bestand().titel.len(), 4);
    // Ein Verweis auf sich selbst lässt sich nicht lesen, auch nicht als root.
    fs::rename(w.join("Album"), t.path().join("beiseite")).unwrap();
    std::os::unix::fs::symlink("Album", w.join("Album")).unwrap();
    assert!(matches!(
        m.abgleichen(&q, &|_| true),
        Err(Fehler::Verlust(_))
    ));
    assert_eq!(m.bestand().titel.len(), 4);
    m.abgleichen_trotzdem(&q, &|_| true).unwrap();
    assert_eq!(m.bestand().titel.len(), 1);
    // Ein dauerhaft unlesbarer Ordner blockiert danach nichts mehr.
    fs::copy(daten("eins.mp3"), w.join("e.mp3")).unwrap();
    m.abgleichen(&q, &|_| true).unwrap();
    assert_eq!(m.bestand().titel.len(), 2);
}

//! Liedtexte, Cover und Farben gegen nachgestellte Dienste.

mod gemeinsam;

use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

use djqwen_modell::{Album, Titel};
use djqwen_quellen::{Coverlager, Liedtextlager, Mediathek, hauptfarben};
use gemeinsam::{Antwort, Server};
use image::{Rgb, RgbImage};
use serde_json::json;

fn png(farben: &[([u8; 3], u32)]) -> Vec<u8> {
    let hoehe: u32 = farben.iter().map(|f| f.1).sum();
    let mut b = RgbImage::new(100, hoehe);
    let mut y = 0;
    for (farbe, h) in farben {
        for _ in 0..*h {
            for x in 0..100 {
                b.put_pixel(x, y, Rgb(*farbe));
            }
            y += 1;
        }
    }
    let mut aus = Cursor::new(Vec::new());
    b.write_to(&mut aus, image::ImageFormat::Png).unwrap();
    aus.into_inner()
}

#[test]
fn farben_nach_gewicht() {
    let f = hauptfarben(&png(&[
        ([10, 10, 10], 30),
        ([210, 30, 40], 50),
        ([20, 90, 200], 20),
    ]))
    .unwrap();
    assert!((3..=5).contains(&f.len()));
    assert_eq!(f[0], [210, 30, 40]);
    assert_eq!(f[1], [20, 90, 200]);
    let grau = hauptfarben(&png(&[([128, 128, 128], 10)])).unwrap();
    assert!(grau.len() >= 3);
    assert_eq!(hauptfarben(b"kein Bild"), None);
}

#[test]
fn liedtexte_von_lrclib_mit_strenger_pruefung() {
    let s = Server::start(|a| {
        assert_eq!(a.kopf("user-agent"), "DjQwen/0.2");
        match (a.pfad.as_str(), a.p("track_name").to_lowercase().as_str()) {
            ("/api/search", "gesucht") => Antwort::json(json!([
                {"trackName": "Gesucht", "artistName": "Band", "duration": 260, "plainLyrics": "falsche Länge"},
                {"trackName": "Ganz anders", "artistName": "Band", "duration": 200, "plainLyrics": "falscher Name"},
                {"trackName": "Gesucht (Remastered)", "artistName": "Band", "duration": 202,
                 "syncedLyrics": "[00:02.00]richtig"},
            ])),
            ("/api/search", _) => Antwort::json(json!([])),
            _ => Antwort::leer(404),
        }
    });
    let t = tempfile::tempdir().unwrap();
    let m = Arc::new(Mediathek::oeffnen(&t.path().join("m.db")).unwrap());
    let lager = Liedtextlager::neu(m.clone()).mit_basis(&s.basis);
    let titel = |id: &str, name: &str| Titel {
        id: id.into(),
        titel: name.into(),
        kuenstler: "Band".into(),
        dauer: 200.0,
        ..Titel::default()
    };
    lager.netz_erlauben(false);
    assert!(lager.holen(None, &titel("1", "Gesucht")).is_none());
    assert_eq!(s.gesehen().len(), 0);
    lager.netz_erlauben(true);
    let l = lager.holen(None, &titel("1", "Gesucht")).unwrap();
    assert_eq!(
        (l.zeilen[0].text.as_str(), &*l.herkunft),
        ("richtig", "LRCLIB")
    );
    assert!(lager.holen(None, &titel("2", "Nirgends")).is_none());
    let vorher = s.gesehen().len();
    assert!(lager.holen(None, &titel("1", "Gesucht")).is_some());
    assert!(lager.holen(None, &titel("2", "Nirgends")).is_none());
    assert_eq!(s.gesehen().len(), vorher);
}

#[test]
fn cover_aus_dem_netz() {
    let bild = png(&[([200, 0, 0], 100)]);
    let kopie = bild.clone();
    let s = Server::start(move |a| match a.pfad.as_str() {
        "/ws/2/release/" => {
            assert_eq!(a.kopf("user-agent"), "DjQwen/0.2");
            let treffer = |id: &str, titel: &str, wer: &str, score: u32| {
                json!({"id": id, "score": score, "title": titel,
                       "artist-credit": [{"name": wer}], "release-group": {"id": "gruppe"}})
            };
            if a.p("query").contains("Unbekannt") {
                return Antwort::json(json!({"releases": []}));
            }
            Antwort::json(json!({"releases": [
                treffer("falsch1", "Etwas anderes", "Band", 100),
                treffer("falsch2", "Die Platte", "Fremde", 100),
                treffer("richtig", "Die Platte", "Band", 95),
            ]}))
        }
        "/release-group/gruppe/front-250" => Antwort::neu(200, "image/png", kopie.clone()),
        _ => Antwort::leer(404),
    });
    let t = tempfile::tempdir().unwrap();
    let lager = Coverlager::neu(t.path()).mit_basen(&s.basis, &s.basis);
    let album = |titel: &str| Album {
        id: format!("ordner:{titel}").into(),
        titel: titel.into(),
        kuenstler: "Band".into(),
        ..Album::default()
    };
    lager.netz_erlauben(false);
    assert!(
        lager
            .cover(None, &album("Die Platte (Deluxe Edition)"), 300)
            .is_none()
    );
    assert_eq!(s.gesehen().len(), 0);
    lager.netz_erlauben(true);
    let a = album("Die Platte (Deluxe Edition)");
    assert_eq!(lager.cover(None, &a, 300), Some(bild.clone()));
    assert_eq!(s.zahl("/release-group/gruppe/front-250"), 1);
    assert_eq!(s.zahl("/release/falsch1/front-250"), 0);
    assert_eq!(s.zahl("/release/falsch2/front-250"), 0);
    let vorher = s.gesehen().len();
    assert_eq!(lager.cover(None, &a, 300), Some(bild));
    assert_eq!(s.gesehen().len(), vorher);

    // Nichts gefunden wird gemerkt; zwischen zwei Anfragen liegt eine Sekunde.
    let start = Instant::now();
    assert!(lager.cover(None, &album("Unbekannt"), 300).is_none());
    assert!(lager.cover(None, &album("Unbekannt 2"), 300).is_none());
    assert!(start.elapsed() >= Duration::from_secs(1));
    let vorher = s.gesehen().len();
    assert!(lager.cover(None, &album("Unbekannt"), 300).is_none());
    assert_eq!(s.gesehen().len(), vorher);
}

#[test]
fn cover_von_itunes() {
    let bild = png(&[([0, 0, 200], 100)]);
    let kopie = bild.clone();
    let basis = Arc::new(std::sync::OnceLock::<String>::new());
    let b2 = basis.clone();
    let s = Server::start(move |a| match a.pfad.as_str() {
        "/search" if a.p("country") == "de" && a.p("entity") == "song" => {
            let url = format!("{}/kunst/100x100bb.jpg", b2.get().unwrap());
            let treffer = |name: &str, wer: &str| json!({"collectionName": name, "artistName": wer, "artworkUrl100": url});
            Antwort::json(json!({"results": [
                treffer("Die Platte (Live)", "Band"),
                treffer("Die Platte", "Band"),
            ]}))
        }
        "/search" => Antwort::json(json!({"results": []})),
        // Ohne 1000er Größe: 600 nehmen.
        "/kunst/600x600bb.jpg" => Antwort::neu(200, "image/png", kopie.clone()),
        _ => Antwort::leer(404),
    });
    basis.set(s.basis.clone()).unwrap();
    let t = tempfile::tempdir().unwrap();
    let lager = Coverlager::neu(t.path()).mit_basen(&s.basis, &s.basis);
    let album = Album {
        id: "ordner:x".into(),
        titel: "Die Platte".into(),
        kuenstler: "Band".into(),
        ..Album::default()
    };
    assert_eq!(lager.cover(None, &album, 600), Some(bild));
    assert_eq!(s.zahl("/kunst/1000x1000bb.jpg"), 1);
    assert_eq!(s.zahl("/ws/2/release/"), 0);
}

#[test]
fn stoerungen_werden_nicht_gemerkt() {
    let s = Server::start(|a| match a.pfad.as_str() {
        "/search" => Antwort::leer(500),
        _ => {
            let mut r = Antwort::leer(503);
            r.koepfe.push(("Retry-After".into(), "0".into()));
            r
        }
    });
    let t = tempfile::tempdir().unwrap();
    let lager = Coverlager::neu(t.path()).mit_basen(&s.basis, &s.basis);
    let album = Album {
        id: "ordner:x".into(),
        titel: "Nirgends".into(),
        kuenstler: "Band".into(),
        ..Album::default()
    };
    assert!(lager.cover(None, &album, 300).is_none());
    assert_eq!(s.zahl("/ws/2/release/"), 3);
    assert!(lager.cover(None, &album, 300).is_none());
    assert_eq!(s.zahl("/ws/2/release/"), 6);
}

/// Gegen die echten Dienste; die Bilder landen in `DJQWEN_COVER`.
#[test]
#[ignore]
fn cover_echt() {
    let ziel = std::env::var("DJQWEN_COVER").expect("Zielordner in DJQWEN_COVER");
    let lager = Coverlager::neu(std::path::Path::new(&ziel));
    for (nr, (wer, was)) in [
        ("Alter Bridge", "AB III"),
        ("Staind", "Break the Cycle"),
        ("Incubus", "Fungus Amongus"),
        ("Marilyn Manson", "The Golden Age Of Grotesque"),
        ("Biffy Clyro", "Only Revolutions"),
        ("Daft Punk", "Discovery"),
        ("Nirvana", "Nevermind (Remastered)"),
        ("Die Ärzte", "Die Bestie in Menschengestalt"),
        ("Rammstein", "Mutter"),
        ("Linkin Park", "Hybrid Theory"),
        ("Foo Fighters", "The Colour and the Shape"),
        ("System Of A Down", "Toxicity"),
        ("Radiohead", "OK Computer"),
        ("Metallica", "Master of Puppets"),
        ("Nirvana", "MTV Unplugged In New York"),
    ]
    .into_iter()
    .enumerate()
    {
        let album = Album {
            id: format!("ordner:{nr}").into(),
            titel: was.into(),
            kuenstler: wer.into(),
            ..Album::default()
        };
        let start = Instant::now();
        let b = lager.cover(None, &album, 600);
        if let Some(b) = &b {
            std::fs::write(format!("{ziel}/bild-{nr:02}.jpg"), b).unwrap();
        }
        println!(
            "{nr:02} {wer} – {was}: {:?} Byte in {:.1?}",
            b.map(|b| b.len()),
            start.elapsed()
        );
    }
}

#[test]
fn frueher_gemerktes_cover_wird_neu_gesucht() {
    use md5::{Digest, Md5};
    let neu = png(&[([0, 200, 0], 100)]);
    let alt = png(&[([200, 0, 0], 100)]);
    let kopie = neu.clone();
    let s = Server::start(move |a| match a.pfad.as_str() {
        "/search" => Antwort::json(json!({"results": []})),
        "/ws/2/release/" => Antwort::json(json!({"releases": [
            {"id": "drei", "score": 100, "title": "Die Platte III",
             "artist-credit": [{"name": "Band"}], "release-group": {"id": "g3"}},
            {"id": "fast", "score": 95, "title": "Die Platten II",
             "artist-credit": [{"name": "Band"}], "release-group": {"id": "g1"}},
            {"id": "zwei", "score": 90, "title": "Die Platte II",
             "artist-credit": [{"name": "Band"}], "release-group": {"id": "g2"}},
        ]})),
        "/release-group/g2/front-250" => Antwort::neu(200, "image/png", kopie.clone()),
        // Ähnlich genug, aber der genaue Name geht vor.
        "/release-group/g1/front-250" => Antwort::neu(200, "image/png", png(&[([9, 9, 9], 100)])),
        _ => Antwort::leer(404),
    });
    let t = tempfile::tempdir().unwrap();
    let lager = Coverlager::neu(t.path()).mit_basen(&s.basis, &s.basis);
    let album = Album {
        id: "ordner:p".into(),
        titel: "Die Platte II".into(),
        kuenstler: "Band".into(),
        ..Album::default()
    };
    // So hieß die Datei bisher: ohne Fassungsnummer.
    let name: String = Md5::digest("ordner:p\0Die Platte II\0Band")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let datei = t.path().join(format!("{name}-300.bild"));
    std::fs::write(&datei, &alt).unwrap();
    // Ohne Netz dient das Alte noch.
    lager.netz_erlauben(false);
    assert_eq!(lager.cover(None, &album, 300), Some(alt));
    lager.netz_erlauben(true);
    assert_eq!(lager.cover(None, &album, 300), Some(neu));
    assert!(!datei.exists());
    assert_eq!(s.zahl("/release-group/g3/front-250"), 0);
}

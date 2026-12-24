mod gemeinsam;

use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use djqwen_modell::{Fehler, Tonstrom};
use djqwen_quellen::{Netzstrom, Stromlager, Stromschluessel};
use gemeinsam::{Antwort, Server};

fn daten(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 + i / 251) as u8).collect()
}

fn lager(ordner: &std::path::Path, grenze: u64) -> Stromlager {
    Stromlager::neu(ordner, grenze).mit_pause(Duration::from_millis(10))
}

fn oeffnen(l: &Stromlager, s: &Server, id: &str) -> Result<Netzstrom, Fehler> {
    Netzstrom::oeffnen(
        l,
        Stromschluessel {
            quelle: "test",
            id,
            format: "mp3",
        },
        format!("{}/ton?geheim=GANZGEHEIM", s.basis),
        vec![("Authorization", "GANZGEHEIM".into())],
    )
}

fn alles(mut r: impl Read) -> Vec<u8> {
    let mut v = Vec::new();
    r.read_to_end(&mut v).unwrap();
    v
}

/// Wartet, bis im Ordner `n` fertige und keine halben Dateien liegen.
fn warte_auf_dateien(ordner: &std::path::Path, n: usize) {
    let bis = Instant::now() + Duration::from_secs(5);
    loop {
        let namen: Vec<String> = std::fs::read_dir(ordner)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        if namen.len() == n && namen.iter().all(|x| !x.contains("teil")) {
            return;
        }
        assert!(Instant::now() < bis, "{namen:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn laedt_springt_und_nimmt_den_cache() {
    let d = daten(3_000_000);
    let kopie = d.clone();
    let s = Server::start(move |a| {
        let mut r = Antwort::datei(a, &kopie);
        r.tempo = Some((64 * 1024, Duration::from_millis(15)));
        r
    });
    let t = tempfile::tempdir().unwrap();
    let l = lager(t.path(), 100_000_000);
    let mut strom = oeffnen(&l, &s, "a").unwrap();
    assert_eq!(strom.laenge(), Some(3_000_000));
    // Weit nach vorn: neue Range-Anfrage statt Warten.
    strom.seek(SeekFrom::Start(2_500_000)).unwrap();
    let mut p = [0; 1000];
    strom.read_exact(&mut p).unwrap();
    assert_eq!(p[..], d[2_500_000..2_501_000]);
    assert!(s.gesehen().iter().any(|a| a.ab() == Some(2_500_000)));
    strom.seek(SeekFrom::End(-100)).unwrap();
    assert_eq!(alles(&mut strom), d[d.len() - 100..]);
    strom.seek(SeekFrom::Start(0)).unwrap();
    assert!(alles(&mut strom) == d);
    drop(strom);
    warte_auf_dateien(t.path(), 1);
    let vorher = s.gesehen().len();
    let strom = oeffnen(&l, &s, "a").unwrap();
    assert!(alles(strom) == d);
    assert_eq!(s.gesehen().len(), vorher);
}

#[test]
fn setzt_nach_abbruch_an_der_stelle_fort() {
    let d = daten(400_000);
    let kopie = d.clone();
    let s = Server::start(move |a| {
        let mut r = Antwort::datei(a, &kopie);
        r.abbruch = Some(90_000);
        r
    });
    let t = tempfile::tempdir().unwrap();
    let strom = oeffnen(&lager(t.path(), 1 << 30), &s, "a").unwrap();
    assert!(alles(strom) == d);
    let ab: Vec<_> = s.gesehen().iter().map(|a| a.ab().unwrap()).collect();
    assert_eq!(ab, [0, 90_000, 180_000, 270_000, 360_000]);
}

#[test]
fn gibt_nach_mehreren_versuchen_auf() {
    let n = AtomicUsize::new(0);
    let s = Server::start(move |a| {
        let mut r = Antwort::datei(a, &daten(10_000));
        r.abbruch = Some(if n.fetch_add(1, Ordering::SeqCst) == 0 {
            100
        } else {
            0
        });
        r
    });
    let t = tempfile::tempdir().unwrap();
    let mut strom = oeffnen(&lager(t.path(), 1 << 30), &s, "a").unwrap();
    let mut v = Vec::new();
    let e = strom.read_to_end(&mut v).unwrap_err();
    assert_eq!(v.len(), 100);
    assert!(!format!("{e} {e:?} {strom:?}").contains("GANZGEHEIM"));
    assert_eq!(s.gesehen().len(), 6);
    drop(strom);
    warte_auf_dateien(t.path(), 0);
}

#[test]
fn server_ohne_range() {
    let d = daten(1_500_000);
    let kopie = d.clone();
    let n = AtomicUsize::new(0);
    let s = Server::start(move |_| {
        let mut r = Antwort::neu(200, "audio/mpeg", kopie.clone());
        r.tempo = Some((64 * 1024, Duration::from_millis(5)));
        if n.fetch_add(1, Ordering::SeqCst) == 0 {
            r.abbruch = Some(200_000);
        }
        r
    });
    let t = tempfile::tempdir().unwrap();
    let mut strom = oeffnen(&lager(t.path(), 1 << 30), &s, "a").unwrap();
    strom.seek(SeekFrom::Start(1_400_000)).unwrap();
    assert!(alles(&mut strom) == d[1_400_000..]);
    strom.seek(SeekFrom::Start(0)).unwrap();
    assert!(alles(&mut strom) == d);
}

#[test]
fn langsamer_server_und_abbruch_durch_drop() {
    let s = Server::start(|a| {
        let mut r = Antwort::datei(a, &daten(100_000));
        r.tempo = Some((1000, Duration::from_millis(50)));
        r
    });
    let t = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let mut strom = oeffnen(&lager(t.path(), 1 << 30), &s, "a").unwrap();
    let mut p = [0; 500];
    strom.read_exact(&mut p).unwrap();
    // Lesen wartet nur auf die nötigen Bytes, nicht auf die ganze Datei.
    assert!(start.elapsed() < Duration::from_secs(2));
    drop(strom);
    warte_auf_dateien(t.path(), 0);
}

#[test]
fn fehler_beim_oeffnen() {
    let s = Server::start(|a| match a.p("geheim") {
        _ if a.kopf("authorization").is_empty() => Antwort::leer(500),
        _ => Antwort::leer(404),
    });
    let t = tempfile::tempdir().unwrap();
    let l = lager(t.path(), 1 << 30);
    assert_eq!(oeffnen(&l, &s, "a").unwrap_err(), Fehler::NichtGefunden);
    let s = Server::start(|_| {
        Antwort::json(serde_json::json!(
            {"subsonic-response": {"status": "failed", "error": {"code": 40}}}
        ))
    });
    assert_eq!(oeffnen(&l, &s, "b").unwrap_err(), Fehler::Abgelehnt);
    warte_auf_dateien(t.path(), 0);
}

#[test]
fn cache_haelt_die_grenze_und_schont_offene() {
    let s = Server::start(|a| Antwort::datei(a, &daten(1000)));
    let t = tempfile::tempdir().unwrap();
    let l = lager(t.path(), 2500);
    let mut erster = oeffnen(&l, &s, "0").unwrap();
    assert_eq!(alles(&mut erster).len(), 1000);
    warte_auf_dateien(t.path(), 1);
    for (i, id) in ["1", "2", "3"].iter().enumerate() {
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(alles(oeffnen(&l, &s, id).unwrap()).len(), 1000);
        warte_auf_dateien(t.path(), 2.min(i + 2));
    }
    // Der älteste ist noch offen und blieb deshalb liegen.
    let vorher = s.gesehen().len();
    oeffnen(&l, &s, "0").unwrap();
    oeffnen(&l, &s, "3").unwrap();
    assert_eq!(s.gesehen().len(), vorher);
}

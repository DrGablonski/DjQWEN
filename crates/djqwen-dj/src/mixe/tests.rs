use std::time::Instant;

use djqwen_modell::{Album, Bestand};

use super::*;
use crate::testbestand::{analyse, grosser_bestand, keine};

/// 1. Januar 2027, 00:00 UTC.
const JETZT: i64 = 1_798_761_600 + 19 * 3600;

/// Rock und Metal ohne Genres, grob wie eine echte Sammlung.
fn rockbestand(genres: bool) -> Index {
    const BANDS: [(&str, u16, usize, &str); 16] = [
        ("Korn", 1994, 14, "Nu Metal"),
        ("Slipknot", 1999, 7, "Nu Metal"),
        ("Rammstein", 1995, 8, "Industrial Metal"),
        ("Deftones", 1995, 10, "Alternative Metal"),
        ("Pantera", 1990, 5, "Groove Metal"),
        ("Queen", 1974, 12, "Rock"),
        ("Ed Sheeran", 2011, 5, "Pop"),
        ("Metallica", 1983, 10, "Thrash Metal"),
        ("System of a Down", 1998, 5, "Nu Metal"),
        ("Linkin Park", 2000, 7, "Nu Metal"),
        ("Tool", 1993, 4, "Progressive Metal"),
        ("AC/DC", 1976, 9, "Hard Rock"),
        ("Nirvana", 1989, 3, "Grunge"),
        ("Disturbed", 2000, 7, "Nu Metal"),
        ("Megadeth", 1986, 6, "Thrash Metal"),
        ("Muse", 2001, 6, "Rock"),
    ];
    let (mut titel, mut alben) = (Vec::new(), Vec::new());
    for (b, &(band, start, zahl, genre)) in BANDS.iter().enumerate() {
        for a in 0..zahl {
            let album_id: Kennung = format!("beispiel:al{b}-{a}").into();
            alben.push(Album {
                id: album_id.clone(),
                titel: format!("{band} {}", a + 1),
                cover: Some("c".into()),
                ..Album::default()
            });
            for n in 0..13 {
                titel.push(Titel {
                    id: format!("beispiel:{b}-{a}-{n}").into(),
                    titel: format!("Stück {a}-{n}"),
                    kuenstler: band.into(),
                    album: format!("{band} {}", a + 1),
                    album_id: Some(album_id.clone()),
                    jahr: Some(start + a as u16 * 2),
                    genres: genres.then(|| genre.into()).into_iter().collect(),
                    dauer: 230.0,
                    ..Titel::default()
                });
            }
        }
    }
    Index::neu(Arc::new(Bestand::neu(titel, alben, vec![])))
}

fn reihe(i: &Index, verlauf: &[(Kennung, i64)], tag: u64, a: Analysen) -> Vec<Mix> {
    mixe(i, verlauf, JETZT, 20, tag, &Mixregler::default(), a)
}

fn pruefen(i: &Index, mixe: &[Mix]) {
    assert!(mixe.len() <= 10);
    let mut bilder = HashSet::new();
    let mut schluessel = HashSet::new();
    for m in mixe {
        assert!((15..=40).contains(&m.titel.len()), "{}", m.name);
        assert!((2..=3).contains(&m.kuenstler.len()), "{}", m.name);
        assert!(schluessel.insert(&m.schluessel));
        assert!(bilder.insert(m.titelbild.album_id.clone()), "{}", m.name);
        for p in m.titel.windows(2) {
            assert_ne!(p[0].kuenstler, p[1].kuenstler, "{}", m.name);
        }
        let songs: HashSet<u64> = m.titel.iter().map(|t| i.merkmal(t).unwrap().song).collect();
        assert_eq!(songs.len(), m.titel.len(), "{}", m.name);
    }
    for (n, a) in mixe.iter().enumerate() {
        for b in &mixe[n + 1..] {
            let ids: HashSet<&Kennung> = a.titel.iter().map(|t| &t.id).collect();
            let gleich = b.titel.iter().filter(|t| ids.contains(&t.id)).count();
            assert!(gleich <= 8, "{} / {}: {gleich}", a.name, b.name);
        }
    }
}

fn zeigen(mixe: &[Mix]) {
    for m in mixe {
        println!(
            "{:<22} {:<28} {:>2}  {:<48} {}",
            m.schluessel,
            m.name,
            m.titel.len(),
            m.satz,
            m.kuenstler.join(", ")
        );
    }
}

#[test]
fn erster_tag_ohne_genres_bleibt_ehrlich() {
    let i = rockbestand(false);
    let m = reihe(&i, &[], 1, &keine);
    zeigen(&m);
    pruefen(&i, &m);
    assert!(m.len() >= 6);
    for x in &m {
        assert!(
            ["entdecken", "jahrzehnt:", "kuenstler:"]
                .iter()
                .any(|p| x.schluessel.starts_with(p)),
            "{}",
            x.schluessel
        );
    }
}

#[test]
fn genres_analysen_und_verlauf() {
    let i = rockbestand(true);
    let verlauf: Vec<(Kennung, i64)> = i
        .bestand()
        .titel
        .iter()
        .step_by(7)
        .enumerate()
        .map(|(n, t)| (t.id.clone(), JETZT - (2 + n as i64 % 90) * TAG))
        .collect();
    let m = reihe(&i, &verlauf, 1, &analyse);
    zeigen(&m);
    pruefen(&i, &m);
    assert_eq!(m.len(), 10);
    for s in ["tageszeit", "lange-nicht", "ruhig", "wach", "entdecken"] {
        assert!(m.iter().any(|x| x.schluessel == s), "{s}");
    }
    assert!(m.iter().any(|x| x.schluessel.starts_with("genre:")));
}

#[test]
fn gleicher_tag_gleiche_mixe() {
    let i = rockbestand(false);
    let ids = |m: &[Mix]| -> Vec<Vec<Kennung>> {
        m.iter()
            .map(|m| m.titel.iter().map(|t| t.id.clone()).collect())
            .collect()
    };
    let heute = ids(&reihe(&i, &[], 1, &keine));
    // Was heute gehört wird, ändert die Mixe nicht.
    let eben = [(i.bestand().titel[0].id.clone(), JETZT - 60)];
    assert_eq!(heute, ids(&reihe(&i, &eben, 1, &keine)));
    assert_ne!(heute, ids(&reihe(&i, &[], 2, &keine)));
}

#[test]
fn leerer_und_winziger_bestand() {
    let leer = Index::neu(Arc::new(Bestand::default()));
    assert!(reihe(&leer, &[], 1, &keine).is_empty());
    assert!(reihe(&crate::testbestand::index(), &[], 1, &keine).len() <= 10);
    let s = hoerstatistik(&leer, &[("x:1".into(), 5)], 0, 10);
    assert_eq!((s.wiedergaben, s.serie, s.titel.len()), (1, 1, 0));
}

#[test]
fn statistik_zaehlt_und_findet_die_serie() {
    let i = rockbestand(true);
    let id = |n: usize| i.bestand().titel[n].id.clone();
    let verlauf = [
        (id(0), 0),
        (id(0), TAG),
        (id(1), 2 * TAG),
        (id(0), 4 * TAG),
        (id(1), 100 * TAG),
    ];
    let s = hoerstatistik(&i, &verlauf, 0, 10 * TAG);
    assert_eq!((s.wiedergaben, s.serie), (4, 3));
    assert_eq!((s.titel[0].0.id.clone(), s.titel[0].1), (id(0), 3));
    assert_eq!(s.kuenstler, vec![("Korn".to_owned(), 4)]);
    assert_eq!(s.genres, vec![("Nu Metal".to_owned(), 4)]);
    assert_eq!(s.alben[0].2, 4);
    assert!((s.stunden - 4.0 * 230.0 / 3600.0).abs() < 1e-9);
}

/// Messung: `cargo test --release -p djqwen-dj messung_mixe -- --ignored --nocapture`.
#[test]
#[ignore]
fn messung_mixe_50000() {
    let i = Index::neu(grosser_bestand(50_000));
    let karte: HashMap<_, _> = i
        .bestand()
        .titel
        .iter()
        .filter_map(|t| Some((t.id.clone(), analyse(&t.id)?)))
        .collect();
    let a = |id: &str| karte.get(id).cloned();
    let verlauf: Vec<(Kennung, i64)> = i
        .bestand()
        .titel
        .iter()
        .step_by(5)
        .map(|t| (t.id.clone(), JETZT - 40 * TAG))
        .collect();
    for (name, analysen) in [("mit", &a as Analysen), ("ohne", &keine)] {
        let start = Instant::now();
        let mut n = 0;
        for tag in 0..10 {
            n = reihe(&i, &verlauf, tag, analysen).len();
        }
        println!("{name} Analysen: {:?} für {n} Mixe", start.elapsed() / 10);
    }
}

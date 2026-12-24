//! Kleiner Bestand mit bekannten und erfundenen Namen für die Tests.

use std::sync::Arc;

use djqwen_modell::{Album, Analyse, Bestand, Playlist, Titel, Tonart};

use crate::index::Index;
use crate::text::kennzahl;

type Zeile = (
    &'static str,
    &'static str,
    u16,
    &'static str,
    [&'static str; 4],
);

const ALBEN: [Zeile; 16] = [
    (
        "Metallica",
        "Black Album",
        1991,
        "Heavy Metal",
        [
            "Enter Sandman",
            "Sad but True",
            "The Unforgiven",
            "Nothing Else Matters",
        ],
    ),
    (
        "Iron Maiden",
        "The Number of the Beast",
        1982,
        "Heavy Metal",
        [
            "Run to the Hills",
            "Hallowed Be Thy Name",
            "Children of the Damned",
            "22 Acacia Avenue",
        ],
    ),
    (
        "Black Sabbath",
        "Paranoid",
        1970,
        "Heavy Metal",
        ["Paranoid", "Iron Man", "War Pigs", "Planet Caravan"],
    ),
    (
        "Motörhead",
        "Ace of Spades",
        1980,
        "Metal",
        [
            "Ace of Spades",
            "Love Me Like a Reptile",
            "Shoot You in the Back",
            "The Hammer",
        ],
    ),
    (
        "AC/DC",
        "Back in Black",
        1980,
        "Hard Rock",
        [
            "Hells Bells",
            "Back in Black",
            "Shoot to Thrill",
            "You Shook Me All Night Long",
        ],
    ),
    (
        "Nirvana",
        "Nevermind",
        1991,
        "Grunge Rock",
        [
            "Smells Like Teen Spirit",
            "Come as You Are",
            "Lithium",
            "Polly",
        ],
    ),
    (
        "Die Ärzte",
        "Planet Punk",
        1995,
        "Punk",
        ["Schrei nach Liebe", "Hurra", "Langweilig", "Meine Ex"],
    ),
    (
        "Die Toten Hosen",
        "Opium fürs Volk",
        1996,
        "Punk",
        [
            "Zehn kleine Jägermeister",
            "Paradies",
            "Bonnie und Clyde",
            "Nichts bleibt für die Ewigkeit",
        ],
    ),
    (
        "Queen",
        "A Night at the Opera",
        1975,
        "Rock",
        [
            "Bohemian Rhapsody",
            "Love of My Life",
            "You're My Best Friend",
            "Death on Two Legs",
        ],
    ),
    (
        "Michael Jackson",
        "Thriller",
        1982,
        "Pop",
        ["Thriller", "Beat It", "Billie Jean", "Human Nature"],
    ),
    (
        "Coldplay",
        "Parachutes",
        2000,
        "Pop Rock",
        ["Yellow", "Trouble", "Shiver", "Sparks"],
    ),
    (
        "Norah Jones",
        "Come Away with Me",
        2002,
        "Jazz",
        [
            "Don't Know Why",
            "Turn Me On",
            "Sunrise Waltz",
            "Nightingale",
        ],
    ),
    (
        "Ludovico Einaudi",
        "Le Onde",
        1996,
        "Klassik",
        ["Le Onde", "Ombre", "Questa Notte", "Tracce"],
    ),
    (
        "Daft Punk",
        "Discovery",
        2001,
        "Electronic Dance",
        [
            "One More Time",
            "Digital Love",
            "Aerodynamic",
            "Veridis Quo",
        ],
    ),
    (
        "Kupferfuchs",
        "Nachtschicht",
        2019,
        "Alternative Rock",
        [
            "Neonregen",
            "Zitronenlicht",
            "Haltestelle Nord",
            "Kaltstart",
        ],
    ),
    (
        "Glasmeer",
        "Tiefsee",
        2023,
        "Ambient",
        ["Treibgut", "Salzluft", "Leuchtturm", "Ebbe"],
    ),
];

pub(crate) fn bestand() -> Arc<Bestand> {
    let (mut titel, mut alben) = (Vec::new(), Vec::new());
    for (a, (kuenstler, album, jahr, genre, songs)) in ALBEN.iter().enumerate() {
        let album_id: djqwen_modell::Kennung = format!("beispiel:a{a}").into();
        let mut ids = Vec::new();
        for (n, song) in songs.iter().enumerate() {
            let id: djqwen_modell::Kennung = format!("beispiel:{a}-{n}").into();
            ids.push(id.clone());
            titel.push(Titel {
                id,
                titel: (*song).into(),
                kuenstler: (*kuenstler).into(),
                album: (*album).into(),
                album_id: Some(album_id.clone()),
                nummer: Some(n as u32 + 1),
                jahr: Some(*jahr),
                genres: vec![(*genre).into()],
                dauer: 200.0,
                favorit: n == 0 && a % 3 == 0,
                gespielt: ((a * 7 + n * 3) % 11) as u32,
                ..Titel::default()
            });
        }
        alben.push(Album {
            id: album_id,
            titel: (*album).into(),
            kuenstler: (*kuenstler).into(),
            jahr: Some(*jahr),
            titel_ids: ids,
            ..Album::default()
        });
    }
    let playlist = Playlist {
        id: "beispiel:p1".into(),
        name: "Grillabend".into(),
        titel_ids: titel.iter().step_by(5).map(|t| t.id.clone()).collect(),
    };
    titel.push(Titel {
        id: "beispiel:fassung".into(),
        titel: "Paranoid (Remastered 2012)".into(),
        kuenstler: "Black Sabbath".into(),
        genres: vec!["Heavy Metal".into()],
        ..Titel::default()
    });
    Arc::new(Bestand::neu(titel, alben, vec![playlist]))
}

pub(crate) fn index() -> Index {
    Index::neu(bestand())
}

pub(crate) fn keine(_: &str) -> Option<Arc<Analyse>> {
    None
}

pub(crate) fn analyse(id: &str) -> Option<Arc<Analyse>> {
    let h = kennzahl(id);
    Some(Arc::new(Analyse {
        bpm: 70.0 + (h % 110) as f64,
        sicherheit: 0.9,
        tonart: Some(Tonart::aus_grundton((h >> 8) as u8 % 12, h & 1 == 0)),
        energie: (h >> 16) as u8 as f64 / 255.0,
        ..Analyse::default()
    }))
}

pub(crate) fn grosser_bestand(anzahl: usize) -> Arc<Bestand> {
    let titel = (0..anzahl)
        .map(|i| {
            let z = &ALBEN[i % ALBEN.len()];
            Titel {
                id: format!("beispiel:{i}").into(),
                titel: format!("{} {}", z.4[i % 4], i / 7),
                kuenstler: format!("{} {}", z.0, i % 90),
                album: format!("{} {}", z.1, i / 12),
                jahr: Some(z.2),
                genres: vec![z.3.into()],
                gespielt: (i % 13) as u32,
                ..Titel::default()
            }
        })
        .collect();
    Arc::new(Bestand::neu(titel, vec![], vec![]))
}

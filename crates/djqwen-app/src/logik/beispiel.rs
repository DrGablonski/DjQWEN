//! Erfundene Mediathek für `--beispiel`, Schnappschüsse und Selbsttest: Künstler, Alben,
//! Titel, Playlists, Analysen und ein paar Liedtexte. Ohne Ton.

use std::collections::HashMap;
use std::sync::Arc;

use djqwen_modell::{
    Album, Analyse, Bestand, Kennung, Liedtext, Playlist, QuellenArt, Titel, Tonart,
    WELLE_JE_SEKUNDE, Zeile,
};

use super::katalog::Katalog;

struct AlbumVorlage {
    titel: &'static str,
    kuenstler: &'static str,
    jahr: u16,
    genre: &'static str,
    /// Motiv des gezeichneten Covers.
    motiv: u8,
    /// Zwei Indizes in die Palette: Grund und Figur.
    farben: (usize, usize),
}

macro_rules! album {
    ($t:literal, $k:literal, $j:literal, $g:literal, $m:literal, $a:literal, $b:literal) => {
        AlbumVorlage {
            titel: $t,
            kuenstler: $k,
            jahr: $j,
            genre: $g,
            motiv: $m,
            farben: ($a, $b),
        }
    };
}

const ALBEN: [AlbumVorlage; 12] = [
    album!(
        "Stadt aus Zucker",
        "Mara Lindqvist",
        2024,
        "Indie-Pop",
        0,
        0,
        1
    ),
    album!("Spätschicht", "Die Nachtbusfahrer", 2023, "Rock", 1, 4, 2),
    album!("Kupferdach", "Theo Brandt", 2025, "Liedermacher", 2, 3, 2),
    album!(
        "Kleingartenkosmos",
        "Pfeffer und Salz",
        2022,
        "Disco",
        3,
        5,
        3
    ),
    album!("Halbe Nächte", "Juno Falk", 2026, "Elektro", 4, 1, 4),
    album!(
        "Freibad im November",
        "Sommer ohne Adresse",
        2025,
        "Indie-Pop",
        5,
        2,
        0
    ),
    album!("Leuchtreklame", "Lotte Graumann", 2024, "Elektro", 6, 3, 1),
    album!("Umlaufbahn", "Halbmond Kollektiv", 2026, "Ambient", 7, 4, 0),
    album!("Zimmer 12", "Elias Wendt", 2021, "Liedermacher", 2, 0, 2),
    album!("Heimspiel", "Nordkurve Neun", 2023, "Punk", 0, 2, 3),
    album!("Gewitterluft", "Frieda Sturm", 2026, "Pop", 5, 4, 1),
    album!("Kellerradio", "Onkel Ferdinand", 2020, "Folk", 4, 5, 0),
];

/// Titel, Album, BPM, Stelle im Camelot-Rad, Moll, Länge in Sekunden.
type SongVorlage = (&'static str, usize, u16, u8, bool, u16);

#[rustfmt::skip]
const SONGS: [SongVorlage; 60] = [
    ("Straßenbahn nach Nirgendwo", 0, 104, 8, true, 214),
    ("Zitronenlimo", 0, 112, 9, true, 187),
    ("Balkonpflanzen", 0, 98, 8, false, 231),
    ("Kaugummiautomat", 0, 118, 9, false, 176),
    ("Sieben Stockwerke", 0, 92, 7, true, 252),
    ("Halb drei am Kanal", 1, 108, 8, true, 244),
    ("Letzte Linie", 1, 116, 9, true, 203),
    ("Fensterplatz", 1, 100, 7, false, 219),
    ("Thermoskanne", 1, 122, 10, true, 191),
    ("Haltewunsch", 1, 110, 8, false, 208),
    ("Dachbodenfunk", 2, 96, 6, true, 237),
    ("Regenrinne", 2, 102, 7, true, 222),
    ("Messing und Moos", 2, 88, 6, false, 268),
    ("Taubenschlag", 2, 114, 7, false, 196),
    ("Abendbrot bei offenem Fenster", 2, 94, 5, true, 254),
    ("Gießkannenwalzer", 3, 126, 10, false, 182),
    ("Schrebergarten Disco", 3, 124, 9, false, 213),
    ("Gartenzwerg außer Dienst", 3, 120, 11, true, 171),
    ("Rhabarber", 3, 106, 10, true, 199),
    ("Zaunkönig", 3, 128, 11, false, 188),
    ("Wach bleiben", 4, 110, 4, true, 226),
    ("Kühlschranklicht", 4, 90, 3, true, 241),
    ("Blaue Stunde Null", 4, 100, 4, false, 259),
    ("Schlaflos in Wanne", 4, 104, 5, true, 233),
    ("Zahnbürste bei dir", 4, 115, 5, false, 193),
    ("Sprungturm gesperrt", 5, 118, 12, true, 207),
    ("Pommes rot-weiß", 5, 132, 1, true, 164),
    ("Chlor in den Haaren", 5, 108, 12, false, 229),
    ("Umkleide drei", 5, 112, 11, true, 201),
    ("Handtuch auf Beton", 5, 99, 12, true, 246),
    ("Neon überm Späti", 6, 121, 2, true, 195),
    ("Münzwurf", 6, 127, 3, true, 178),
    ("Schaufensterpuppe", 6, 117, 2, false, 212),
    ("Rolltreppe aufwärts", 6, 123, 1, false, 184),
    ("Kassenbon", 6, 111, 3, false, 217),
    ("Mondstaub im Kaffee", 7, 86, 1, true, 291),
    ("Schwerelos um vier", 7, 95, 2, true, 263),
    ("Antenne", 7, 105, 1, false, 238),
    ("Trabant", 7, 101, 12, false, 249),
    ("Rückseite", 7, 91, 2, false, 277),
    ("Frühstück am Bahnhof", 8, 97, 8, false, 216),
    ("Schlüssel unter der Matte", 8, 103, 9, true, 225),
    ("Hotelflur", 8, 93, 7, true, 243),
    ("Minibar", 8, 113, 8, true, 189),
    ("Check-out um elf", 8, 107, 9, false, 204),
    ("Flutlicht", 9, 130, 6, true, 173),
    ("Auswärtssieg", 9, 134, 7, true, 167),
    ("Bratwurst und Gloria", 9, 128, 6, false, 181),
    ("Nachspielzeit", 9, 125, 5, false, 194),
    ("Fangesang leise", 9, 109, 5, true, 221),
    ("Barfuß durch den Regen", 10, 119, 10, true, 206),
    ("Donner auf Vinyl", 10, 129, 11, true, 186),
    ("Pfützenspringen", 10, 122, 10, false, 179),
    ("Schwüle", 10, 89, 9, true, 257),
    ("Regenschirm vergessen", 10, 114, 11, false, 210),
    ("Kassettensalat", 11, 102, 4, true, 232),
    ("Heizkörperblues", 11, 87, 3, false, 271),
    ("Langwelle", 11, 96, 4, false, 248),
    ("Eingemachtes", 11, 108, 5, true, 218),
    ("Sendeschluss", 11, 84, 3, true, 284),
];

const PLAYLISTS: [(&str, &[usize]); 3] = [
    ("Küchentanz", &[1, 15, 16, 3, 33, 45, 50, 52, 30, 8]),
    ("Langer Sonntag", &[2, 4, 12, 14, 21, 35, 39, 53, 56, 59]),
    ("Nachtfahrt", &[0, 5, 6, 20, 23, 36, 37, 43, 55]),
];

/// Die Reihenfolge, mit der die Vorschau beginnt: passend, aber in anderen Farben.
pub const ANFANG: [usize; 8] = [5, 16, 24, 41, 50, 33, 36, 46];

pub fn titel_id(nummer: usize) -> Kennung {
    QuellenArt::Beispiel.kennung(&nummer.to_string())
}

pub fn album_id(nummer: usize) -> Kennung {
    QuellenArt::Beispiel.kennung(&format!("album{nummer}"))
}

fn nummer(id: &str) -> Option<usize> {
    let (art, roh) = QuellenArt::zerlegen(id)?;
    (art == QuellenArt::Beispiel).then(|| roh.parse().ok())?
}

/// Motiv und Farben des gezeichneten Covers eines Beispielalbums.
pub fn motiv(album: &str) -> Option<(u8, (usize, usize))> {
    let n: usize = album.strip_prefix("beispiel:album")?.parse().ok()?;
    ALBEN.get(n).map(|a| (a.motiv, a.farben))
}

/// Platz in der Farbpalette, wie ihn die Beispieltitel schon immer hatten.
pub fn farbnummer(id: &str) -> Option<usize> {
    let n = nummer(id)?;
    SONGS
        .get(n)
        .map(|s| (n * 5 + s.1) % super::farbe::PALETTE.len())
}

fn rauschen(song: usize, i: i64) -> f64 {
    let mut x = (i as u64)
        .wrapping_add(0x9e37_79b9_7f4a_7c15)
        .wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ (song as u64).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    x = x.wrapping_mul(0xd6e8_feb8_6659_fd93);
    x ^= x >> 32;
    (x % 10_000) as f64 / 10_000.0
}

/// Erfundene, aber wiederholbare Wellenform: Ausschlag des Balkens `i` (vier je Schlag).
fn ausschlag(song: usize, i: i64) -> f64 {
    let glatt = (rauschen(song, i - 1) + 2.0 * rauschen(song, i) + rauschen(song, i + 1)) / 4.0;
    let schlag = match i.rem_euclid(4) {
        0 => 1.0,
        2 => 0.82,
        _ => 0.66,
    };
    // Abschnitte zu 32 Schlägen: Strophe, Aufbau, Refrain.
    let abschnitt = i.div_euclid(128);
    let wucht = [0.62, 0.84, 1.0, 0.72][(abschnitt + song as i64).rem_euclid(4) as usize];
    (wucht * schlag * (0.28 + 1.05 * glatt)).clamp(0.07, 1.0)
}

fn analyse(n: usize, s: &SongVorlage) -> Analyse {
    let (_, _, bpm, rad, moll, dauer) = *s;
    let welle = (0..(f64::from(dauer) * WELLE_JE_SEKUNDE) as usize)
        .map(|k| {
            let balken = k as f64 / WELLE_JE_SEKUNDE * f64::from(bpm) / 60.0 * 4.0;
            (ausschlag(n, balken as i64) * 255.0) as u8
        })
        .collect();
    Analyse {
        fassung: 1,
        dauer: f64::from(dauer),
        bpm: f64::from(bpm),
        sicherheit: 0.9,
        tonart: Some(Tonart { rad, moll }),
        energie: (f64::from(bpm) - 80.0) / 60.0,
        lufs: -8.0 - (n % 7) as f64 * 0.8,
        spitze: 0.98,
        klang_von: 0.0,
        klang_bis: f64::from(dauer),
        einstieg: 15.0,
        ausstieg: f64::from(dauer) - 12.0,
        welle,
        ..Analyse::default()
    }
}

pub fn bestand() -> (Bestand, HashMap<Kennung, Arc<Analyse>>) {
    let mut titel = Vec::new();
    let mut analysen = HashMap::new();
    let mut alben: Vec<Album> = ALBEN
        .iter()
        .enumerate()
        .map(|(i, a)| Album {
            id: album_id(i),
            titel: a.titel.into(),
            kuenstler: a.kuenstler.into(),
            jahr: Some(a.jahr),
            genres: vec![a.genre.into()],
            ..Album::default()
        })
        .collect();
    for (n, s) in SONGS.iter().enumerate() {
        let a = &ALBEN[s.1];
        let id = titel_id(n);
        let nummer = alben[s.1].titel_ids.len() as u32 + 1;
        alben[s.1].titel_ids.push(id.clone());
        analysen.insert(id.clone(), Arc::new(analyse(n, s)));
        titel.push(Titel {
            id,
            titel: s.0.into(),
            kuenstler: a.kuenstler.into(),
            album: a.titel.into(),
            album_id: Some(album_id(s.1)),
            nummer: Some(nummer),
            jahr: Some(a.jahr),
            genres: vec![a.genre.into()],
            dauer: f64::from(s.5),
            format: if n % 3 == 0 { "flac" } else { "mp3" }.into(),
            favorit: n % 11 == 1,
            gespielt: ((n * 7) % 13) as u32,
            ..Titel::default()
        });
    }
    let playlists = PLAYLISTS
        .iter()
        .enumerate()
        .map(|(i, (name, songs))| Playlist {
            id: format!("app:{}", i + 1).into(),
            name: (*name).into(),
            titel_ids: songs.iter().map(|&n| titel_id(n)).collect(),
        })
        .collect();
    (Bestand::neu(titel, alben, playlists), analysen)
}

pub fn katalog() -> Katalog {
    let (b, a) = bestand();
    Katalog::neu(Arc::new(b), a)
}

/// Ein großer Bestand zum Messen: `n` Titel in Alben zu zwölf.
pub fn grosser_bestand(n: usize) -> (Bestand, HashMap<Kennung, Arc<Analyse>>) {
    let wort = |i: usize| SONGS[i % SONGS.len()].0;
    let mut titel = Vec::with_capacity(n);
    let mut alben: Vec<Album> = Vec::new();
    for i in 0..n {
        let album = i / 12;
        let vorlage = &ALBEN[album % ALBEN.len()];
        if i % 12 == 0 {
            alben.push(Album {
                id: QuellenArt::Beispiel.kennung(&format!("gross-album{album}")),
                titel: format!("{} {}", vorlage.titel, album / 12 + 1),
                kuenstler: format!("{} {}", vorlage.kuenstler, album % 400 + 1),
                jahr: Some(1970 + (album % 56) as u16),
                genres: vec![vorlage.genre.into()],
                ..Album::default()
            });
        }
        let a = &mut alben[album];
        let id = QuellenArt::Beispiel.kennung(&format!("gross{i}"));
        a.titel_ids.push(id.clone());
        titel.push(Titel {
            id,
            titel: format!("{} {}", wort(i * 7), i + 1),
            kuenstler: a.kuenstler.clone(),
            album: a.titel.clone(),
            album_id: Some(a.id.clone()),
            nummer: Some((i % 12) as u32 + 1),
            jahr: a.jahr,
            genres: a.genres.clone(),
            dauer: 150.0 + (i % 180) as f64,
            format: "flac".into(),
            bpm: Some(80.0 + (i % 61) as f64),
            ..Titel::default()
        });
    }
    (Bestand::neu(titel, alben, Vec::new()), HashMap::new())
}

const MITLAUFEND: [&str; 24] = [
    "Die Bahn kommt leer um diese Zeit",
    "ich steig ein und frag nicht wohin",
    "Die Stadt zieht Fäden aus Zucker",
    "und klebt an jedem Fenster fest",
    "",
    "Nirgendwo ist gar nicht weit",
    "drei Stationen hinter dem Markt",
    "Der Fahrer pfeift ein altes Lied",
    "das keiner mehr zu Ende kennt",
    "",
    "Fahr noch eine Runde",
    "fahr noch eine Runde mit mir",
    "Die Lichter zählen rückwärts",
    "und wir sind immer noch hier",
    "",
    "Am Endpunkt steht ein Kiosk",
    "der nur bei Regen offen hat",
    "Wir teilen uns die letzte Limo",
    "und eine Karte von der Stadt",
    "",
    "Fahr noch eine Runde",
    "fahr noch eine Runde mit mir",
    "Die Lichter zählen rückwärts",
    "und wir sind immer noch hier",
];

const OHNE_MARKEN: &str = "Halb drei am Kanal,\ndas Wasser tut, als ob es schläft.\n\
Ein Fahrrad ohne Licht,\nein Hund, der seine Runde dreht.\n\nWir sagen nicht viel,\n\
das Reden hat heut frei.\nDie Nacht ist ein Ventil,\nund der Morgen geht vorbei.\n\n\
Halb drei am Kanal,\nich hab dein Feuerzeug.\nGib mir noch einmal\ndas Lied von vorhin, das reicht.";

/// Nummern der Beispieltitel mit Text ohne Zeitmarken, instrumental und ohne Text.
pub const TEXT_OHNE_MARKEN: usize = 5;
pub const TEXT_INSTRUMENTAL: usize = 12;
pub const TEXT_FEHLT: usize = 1;

pub fn liedtext(id: &str) -> Option<Liedtext> {
    let herkunft = "Beispiel".to_owned();
    match nummer(id)? {
        0 => Some(Liedtext {
            zeilen: MITLAUFEND
                .iter()
                .enumerate()
                .map(|(i, t)| Zeile {
                    ab: Some(14.0 + 7.5 * i as f64),
                    text: (*t).into(),
                })
                .collect(),
            herkunft,
            instrumental: false,
        }),
        TEXT_OHNE_MARKEN => Some(Liedtext {
            zeilen: OHNE_MARKEN
                .lines()
                .map(|t| Zeile {
                    ab: None,
                    text: t.into(),
                })
                .collect(),
            herkunft,
            instrumental: false,
        }),
        TEXT_INSTRUMENTAL => Some(Liedtext {
            zeilen: Vec::new(),
            herkunft,
            instrumental: true,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mediathek_ist_stimmig() {
        let (b, a) = bestand();
        assert_eq!(b.titel.len(), 60);
        assert_eq!(b.alben.len(), 12);
        assert_eq!(a.len(), 60);
        for t in &b.titel {
            assert_eq!(t.quelle(), Some(QuellenArt::Beispiel));
            assert!(b.album_von(t).is_some());
        }
        for p in &b.playlists {
            assert!(p.titel_ids.iter().all(|i| b.titel(i).is_some()));
            // Der Name ist zugleich Fenstertitel: unter 15 Zeichen.
            assert!(p.name.chars().count() < 15, "{}", p.name);
        }
        assert!(motiv(&album_id(3)).is_some());
        assert_eq!(farbnummer(&titel_id(0)), Some(0));
        assert!(liedtext(&titel_id(0)).unwrap().mitlaufend());
        assert!(!liedtext(&titel_id(TEXT_OHNE_MARKEN)).unwrap().mitlaufend());
        assert!(liedtext(&titel_id(TEXT_INSTRUMENTAL)).unwrap().instrumental);
        assert_eq!(liedtext(&titel_id(TEXT_FEHLT)), None);
    }

    #[test]
    fn grosser_bestand_hat_die_gewuenschte_groesse() {
        let (b, _) = grosser_bestand(1000);
        assert_eq!(b.titel.len(), 1000);
        assert_eq!(b.alben.len(), 84);
    }
}

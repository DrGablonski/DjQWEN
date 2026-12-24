use super::*;
use crate::schlange::{Schlange, ZIEL};
use crate::testbestand::{analyse, index, keine};

/// Kurzschrift einer Deutung für die Tabelle.
fn kurz(w: &Wunsch) -> String {
    let mut t: Vec<String> = Vec::new();
    if w.ohne {
        t.push("ohne".into());
    }
    if w.nur {
        t.push("nur".into());
    }
    match &w.ziel {
        Some(Ziel::Titel(x)) => t.push(format!("titel={}", x.titel)),
        Some(Ziel::Kuenstler(x)) => t.push(format!("band={x}")),
        Some(Ziel::Album(x)) => t.push(format!("album={}", x.titel)),
        Some(Ziel::Genre(x)) => t.push(format!("genre={}", falten(x))),
        Some(Ziel::Playlist(x)) => t.push(format!("liste={}", x.name)),
        None => {}
    }
    match w.richtung {
        Some(Richtung::Schneller) => t.push("schneller".into()),
        Some(Richtung::Ruhiger) => t.push("ruhiger".into()),
        None => {}
    }
    if let Some(a) = w.anlass {
        t.push(format!("{a:?}").to_lowercase());
    }
    if let Some((a, b)) = w.jahre {
        t.push(format!("{a}-{b}"));
    }
    for (an, name) in [
        (w.neues, "neu"),
        (w.vertraut, "vertraut"),
        (w.mehr_davon, "davon"),
        (w.ueberraschen, "ueberrasch"),
    ] {
        if an {
            t.push(name.into());
        }
    }
    if let Some(x) = &w.nicht_gefunden {
        t.push(format!("fehlt={x}"));
    }
    t.join(" ")
}

const SAETZE: &[(&str, &str)] = &[
    ("Spiel mal was von Metallica", "band=Metallica"),
    ("spiel was von metalica", "band=Metallica"),
    ("Mehr von Iron Maiden bitte", "band=Iron Maiden"),
    ("ich will die Ärzte hören", "band=Die Ärzte"),
    ("die toten hosen", "band=Die Toten Hosen"),
    ("spiel mal motorhead", "band=Motörhead"),
    ("play some Nirvana", "band=Nirvana"),
    ("leg mal AC/DC auf", "band=AC/DC"),
    ("acdc", "band=AC/DC"),
    ("kannst du queen spielen", "band=Queen"),
    ("spiel enter sandman", "titel=Enter Sandman"),
    ("das Lied Bohemian Rhapsody", "titel=Bohemian Rhapsody"),
    ("billie jean von michael jackson", "titel=Billie Jean"),
    (
        "smells like teen spirit bitte",
        "titel=Smells Like Teen Spirit",
    ),
    ("Spiel das Album Nevermind", "album=Nevermind"),
    ("Spiel Back in Black", "titel=Back in Black"),
    ("das album back in black", "album=Back in Black"),
    (
        "Platte: The Number of the Beast",
        "album=The Number of the Beast",
    ),
    ("meine Playlist Grillabend", "liste=Grillabend"),
    ("grillabend", "liste=Grillabend"),
    ("spiel was jazziges", "genre=jazz"),
    ("etwas Metal bitte", "genre=metal"),
    ("Punk!", "genre=punk"),
    ("mach mal klassik an", "genre=klassik"),
    ("classical music please", "genre=klassik"),
    ("mehr davon", "davon"),
    ("more like this", "davon"),
    ("noch was ähnliches", "davon"),
    ("mehr davon, aber etwas schneller", "schneller davon"),
    ("etwas schneller bitte", "schneller"),
    ("mach's ruhiger", "ruhiger"),
    ("mehr Energie!", "schneller"),
    ("nicht so schnell", "ruhiger"),
    ("nicht so laut bitte", "ruhiger"),
    ("something slower", "ruhiger"),
    ("was zum Kochen", "kochen"),
    ("Musik für die Party", "party"),
    ("was zum Einschlafen", "einschlafen"),
    ("ich muss arbeiten", "arbeiten"),
    ("was zum Lernen", "arbeiten"),
    ("fürs Training", "sport"),
    ("zum Autofahren", "fahren"),
    ("Feierabend", "entspannen"),
    ("was für den Abwasch", "putzen"),
    ("80er", "1980-1989"),
    ("was aus den 90ern", "1990-1999"),
    ("die achtziger", "1980-1989"),
    ("Rock aus den 2000er Jahren", "genre=rock 2000-2009"),
    ("was Neues", "neu"),
    ("spiel was anderes", "neu"),
    ("meine Lieblingslieder", "vertraut"),
    ("nur noch Metallica", "nur band=Metallica"),
    ("nur noch Punk", "nur genre=punk"),
    ("nicht so viel Metal", "ohne genre=metal"),
    ("kein Jazz mehr", "ohne genre=jazz"),
    ("ohne Michael Jackson bitte", "ohne band=Michael Jackson"),
    ("überrasch mich", "ueberrasch"),
    ("spiel irgendwas", "ueberrasch"),
    ("spiel mal was", "ueberrasch"),
    ("spiel was von Helene Fischer", "fehlt=helene fischer"),
    ("Treibgut", "titel=Treibgut"),
    ("was von Kupferfuchs", "band=Kupferfuchs"),
];

#[test]
fn saetze() {
    let i = index();
    let mut falsch = Vec::new();
    for (satz, erwartet) in SAETZE {
        let ist = kurz(&deuten(&i, satz, None));
        if ist != *erwartet {
            falsch.push(format!("{satz:?}: {ist:?} statt {erwartet:?}"));
        }
    }
    assert!(falsch.is_empty(), "{}", falsch.join("\n"));
}

#[test]
fn von_denen_meint_den_laufenden_kuenstler() {
    let i = index();
    let t = i.bestand().titel[0].clone();
    for satz in ["mehr von denen", "mehr von der Band"] {
        assert_eq!(
            kurz(&deuten(&i, satz, Some(&t))),
            "band=Metallica",
            "{satz}"
        );
    }
}

#[test]
fn satz_oder_suche() {
    let i = index();
    assert!(ist_wunsch(&i, "Mehr davon, aber etwas schneller"));
    assert!(ist_wunsch(&i, "ruhiger"));
    assert!(ist_wunsch(&i, "Was für den Abwasch"));
    assert!(!ist_wunsch(&i, "Zitrone"));
    assert!(!ist_wunsch(&i, "Smells Like Teen"));
    assert!(!ist_wunsch(&i, "  "));
}

fn lauf(satz: &str, variante: usize) -> (Index, Schlange, Vorschlag) {
    let i = index();
    let filter = Filter::default();
    let mut s = Schlange::neu(3);
    s.spielen(i.bestand().titel[0].clone(), Herkunft::Nutzer, "");
    s.auffuellen(&i, Regler::default(), &filter, &analyse, ZIEL);
    let aktuell = s.aktuell().unwrap().titel.clone();
    let geplant: Vec<_> = s.kommend().iter().map(|e| e.titel.clone()).collect();
    let lage = Lage {
        vorher: Some(&aktuell),
        verlauf: &[],
        geplant: &geplant,
        regler: Regler::default(),
        filter: &filter,
        startwert: 9,
    };
    let w = deuten(&i, satz, Some(&aktuell));
    let v = vorschlagen(&i, &w, &lage, s.kommend(), variante, &analyse);
    (i, s, v)
}

#[test]
fn schneller_bringt_schnellere_titel_und_anders_andere() {
    let (_, mut s, v) = lauf("etwas schneller bitte", 0);
    assert_eq!(v.rein.len(), 2);
    let jetzt = analyse(&s.aktuell().unwrap().titel.id).unwrap().bpm;
    for n in &v.rein {
        assert!(analyse(&n.titel.id).unwrap().bpm > jetzt);
        assert!(!n.grund.is_empty());
        assert!(!s.kommend().iter().any(|e| e.titel.id == n.titel.id));
    }
    assert!(v.regler.energie > 0.5);
    let raus = v.raus.unwrap();
    s.uebernehmen(&v);
    assert_eq!(s.kommend()[0].titel.id, v.rein[0].titel.id);
    assert_eq!(s.kommend().len(), ZIEL + 1);
    assert!(s.kommend().iter().all(|e| e.nummer != raus));
    assert_ne!(lauf("etwas schneller bitte", 1).2.rein, v.rein);
}

#[test]
fn album_playlist_kuenstler_und_einschraenkungen() {
    let v = lauf("Spiel das Album Nevermind", 0).2;
    assert_eq!(v.rein.len(), 4);
    assert_eq!((v.herkunft, v.raus), (Herkunft::Album, None));
    assert_eq!(v.rein[0].titel.titel, "Smells Like Teen Spirit");

    let v = lauf("spiel was von Queen", 0).2;
    assert_eq!(v.rein.len(), 3);
    assert!(v.rein.iter().all(|n| n.titel.kuenstler == "Queen"));
    assert_eq!(v.filter, Filter::default());

    let v = lauf("nur noch Punk", 0).2;
    assert_eq!(v.filter.nur_genres, ["Punk"]);
    assert!(v.rein.iter().all(|n| n.titel.genres == ["Punk"]));

    let v = lauf("nicht so viel Metal", 0).2;
    assert_eq!(v.filter.ohne_genres, ["Metal"]);
    assert!(!v.rein.is_empty());
    assert!(
        v.rein
            .iter()
            .all(|n| !n.titel.genres.iter().any(|g| g.contains("Metal")))
    );
}

#[test]
fn ehrlich_wenn_nichts_passt() {
    let v = lauf("spiel was von Metallicus Maximus", 0).2;
    assert!(v.erklaerung.contains("finde ich nicht"), "{}", v.erklaerung);
    assert!(!v.rein.is_empty());
    let v = lauf("spiel was aus 1903", 0).2;
    assert!(v.rein.is_empty());
    assert_eq!(v.erklaerung, "Dafür finde ich gerade nichts.");
    assert_eq!(v.raus, None);
}

#[test]
fn leerer_bestand() {
    let i = Index::neu(Arc::new(djqwen_modell::Bestand::default()));
    let filter = Filter::default();
    let lage = Lage {
        vorher: None,
        verlauf: &[],
        geplant: &[],
        regler: Regler::default(),
        filter: &filter,
        startwert: 0,
    };
    for satz in ["", "spiel was", "metallica", "!!!"] {
        let w = deuten(&i, satz, None);
        assert!(vorschlagen(&i, &w, &lage, &[], 0, &keine).rein.is_empty());
    }
}

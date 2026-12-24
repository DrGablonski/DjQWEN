use std::fs;
use std::time::{Duration, Instant};

use djqwen_modell::{
    Album, Analyse, Fehler, Fortschritt, Liedtext, Lieferung, Meldung, Musikquelle, Playlist,
    QuellenArt, ServerInfo, Titel, Tonstrom, Zeile,
};
use djqwen_quellen::Mediathek;

struct Erfunden {
    art: QuellenArt,
    anzahl: usize,
    fehler: bool,
    /// Gleiche Titel wie andere Quellen mit diesem Kennzeichen.
    gleich: bool,
}

impl Musikquelle for Erfunden {
    fn art(&self) -> QuellenArt {
        self.art
    }
    fn pruefen(&self) -> Result<ServerInfo, Fehler> {
        Ok(ServerInfo::default())
    }
    fn alles_laden(&self, _: &dyn Fn(Fortschritt) -> bool) -> Result<Lieferung, Fehler> {
        if self.fehler {
            return Err(Fehler::NichtErreichbar("weg".into()));
        }
        let titel = (0..self.anzahl)
            .map(|i| Titel {
                id: i.to_string().into(),
                titel: if self.gleich {
                    format!("Titel Nummer {i}")
                } else {
                    format!("{} Nummer {i}", self.art.name())
                },
                kuenstler: format!("Künstler {}", i % 800),
                album: format!("Album {}", i / 12),
                album_id: Some(format!("a{}", i / 12).into()),
                genres: vec!["Pop".into()],
                dauer: 200.0,
                format: "flac".into(),
                ..Titel::default()
            })
            .collect();
        let alben = (0..self.anzahl.div_ceil(12))
            .map(|a| Album {
                id: format!("a{a}").into(),
                titel: format!("Album {a}"),
                titel_ids: (a * 12..(a * 12 + 12).min(self.anzahl))
                    .map(|i| i.to_string().into())
                    .collect(),
                ..Album::default()
            })
            .collect();
        Ok(Lieferung {
            titel,
            alben,
            playlists: vec![Playlist {
                id: "p".into(),
                name: "Server".into(),
                titel_ids: vec!["0".into()],
            }],
        })
    }
    fn oeffnen(&self, _: &Titel) -> Result<Box<dyn Tonstrom>, Fehler> {
        Err(Fehler::NichtGefunden)
    }
    fn cover(&self, _: &Album, _: u32) -> Result<Option<Vec<u8>>, Fehler> {
        Ok(None)
    }
    fn liedtext(&self, _: &Titel) -> Result<Option<Liedtext>, Fehler> {
        Ok(None)
    }
    fn melden(&self, _: &Titel, _: Meldung) -> Result<(), Fehler> {
        Ok(())
    }
    fn favorit(&self, _: &Titel, _: bool) -> Result<(), Fehler> {
        Ok(())
    }
}

fn quelle(art: QuellenArt, anzahl: usize) -> Erfunden {
    Erfunden {
        art,
        anzahl,
        fehler: false,
        gleich: false,
    }
}

fn gleiche(art: QuellenArt, anzahl: usize) -> Erfunden {
    Erfunden {
        gleich: true,
        ..quelle(art, anzahl)
    }
}

#[test]
fn doppelte_nur_einmal() {
    let t = tempfile::tempdir().unwrap();
    let pfad = t.path().join("m.db");
    let m = Mediathek::oeffnen(&pfad).unwrap();
    // Navidrome kommt zuerst, obwohl „jellyfin“ im Alphabet davor steht.
    m.abgleichen(&gleiche(QuellenArt::Navidrome, 24), &|_| true)
        .unwrap();
    m.abgleichen(&gleiche(QuellenArt::Jellyfin, 30), &|_| true)
        .unwrap();
    let p = m
        .playlist_anlegen("P", &["jellyfin:3".into(), "jellyfin:29".into()])
        .unwrap();
    let b = m.bestand();
    assert_eq!((b.titel.len(), b.alben.len()), (30, 3));
    assert!(b.titel("jellyfin:3").is_none());
    assert_eq!(b.album("jellyfin:a2").unwrap().titel_ids.len(), 6);
    let eigene = b.playlists.iter().find(|x| x.id == p).unwrap();
    assert_eq!(
        eigene.titel_ids,
        ["navidrome:3".into(), "jellyfin:29".into()]
    );
    let server = b.playlists.iter().find(|x| &*x.id == "jellyfin:p").unwrap();
    assert_eq!(server.titel_ids, ["navidrome:0".into()]);
    assert_eq!(&*m.sichtbar("jellyfin:3"), "navidrome:3");
    assert_eq!(m.zwillinge("navidrome:3"), ["jellyfin:3".into()]);
    m.favorit_setzen("navidrome:3", true).unwrap();
    assert!(m.bestand().titel("navidrome:3").unwrap().favorit);
    // Erneutes Abgleichen ändert die Reihenfolge nicht.
    m.abgleichen(&gleiche(QuellenArt::Navidrome, 24), &|_| true)
        .unwrap();
    assert!(m.bestand().titel("jellyfin:3").is_none());
    m.quelle_entfernen(QuellenArt::Navidrome).unwrap();
    assert_eq!(m.bestand().titel.len(), 30);

    m.bibliotheken_speichern(QuellenArt::Jellyfin, Some(&["x".into()]))
        .unwrap();
    assert_eq!(m.bibliotheken_auswahl(QuellenArt::Jellyfin).unwrap(), ["x"]);
    m.bibliotheken_speichern(QuellenArt::Jellyfin, None)
        .unwrap();
    assert_eq!(m.bibliotheken_auswahl(QuellenArt::Jellyfin), None);
}

/// `cargo test --release -p djqwen-quellen --test mediathek -- --ignored --nocapture`
#[test]
#[ignore]
fn ladezeit_50000() {
    for quellen in [1, 2] {
        let t = tempfile::tempdir().unwrap();
        let pfad = t.path().join("m.db");
        let m = Mediathek::oeffnen(&pfad).unwrap();
        m.abgleichen(&gleiche(QuellenArt::Navidrome, 50_000 / quellen), &|_| true)
            .unwrap();
        if quellen == 2 {
            m.abgleichen(&gleiche(QuellenArt::Jellyfin, 25_000), &|_| true)
                .unwrap();
        }
        drop(m);
        let start = std::time::Instant::now();
        let m = Mediathek::oeffnen(&pfad).unwrap();
        let n = m.bestand().titel.len();
        println!("{quellen} Quelle(n), {n} sichtbar: {:?}", start.elapsed());
    }
}

#[test]
fn speichert_alles_ueber_einen_neustart() {
    let t = tempfile::tempdir().unwrap();
    let pfad = t.path().join("m.db");
    let m = Mediathek::oeffnen(&pfad).unwrap();
    m.abgleichen(&quelle(QuellenArt::Navidrome, 30), &|_| true)
        .unwrap();
    m.abgleichen(&quelle(QuellenArt::Jellyfin, 5), &|_| true)
        .unwrap();
    let b = m.bestand();
    assert_eq!(
        (b.titel.len(), b.alben.len(), b.playlists.len()),
        (35, 4, 2)
    );
    let t0 = b.titel("navidrome:0").unwrap();
    assert_eq!(
        &**b.album_von(t0).unwrap().titel_ids.first().unwrap(),
        "navidrome:0"
    );

    let mut weg = quelle(QuellenArt::Navidrome, 1);
    weg.fehler = true;
    assert!(m.abgleichen(&weg, &|_| true).is_err());
    assert_eq!(m.bestand().titel.len(), 35);

    let analyse = Analyse {
        fassung: 2,
        bpm: 128.0,
        welle: vec![1, 2, 3],
        ..Analyse::default()
    };
    m.analyse_speichern("navidrome:0", &analyse).unwrap();
    let text = Liedtext {
        zeilen: vec![Zeile {
            ab: Some(1.0),
            text: "la".into(),
        }],
        herkunft: "Test".into(),
        instrumental: false,
    };
    m.liedtext_speichern("a", Some(&text), None).unwrap();
    m.liedtext_speichern("b", None, Some(Duration::from_secs(60)))
        .unwrap();
    m.liedtext_speichern("c", None, Some(Duration::ZERO))
        .unwrap();
    m.verlauf_eintragen("navidrome:1").unwrap();
    m.verlauf_eintragen("navidrome:2").unwrap();
    let p = m.playlist_anlegen("Neu", &["navidrome:1".into()]).unwrap();
    m.playlist_umbenennen(&p, "Anders").unwrap();
    m.playlist_titel_setzen(&p, &["jellyfin:1".into(), "navidrome:2".into()])
        .unwrap();
    let q = m.playlist_anlegen("Weg", &[]).unwrap();
    m.playlist_loeschen(&q).unwrap();
    assert_eq!(m.playlist_loeschen(&q), Err(Fehler::NichtGefunden));
    assert!(m.playlist_umbenennen("navidrome:p", "x").is_err());
    m.favorit_setzen("navidrome:3", true).unwrap();
    m.einstellung_setzen("lautstaerke", "0.5").unwrap();
    assert!(m.einstellung_setzen("jellyfin_token", "x").is_err());
    let schlange = serde_json::json!({"titel": ["navidrome:1"], "position": 12.5});
    m.warteschlange_speichern(&schlange).unwrap();
    drop(m);

    let m = Mediathek::oeffnen(&pfad).unwrap();
    let b = m.bestand();
    assert_eq!(b.playlists[0].name, "Anders");
    assert_eq!(b.playlists[0].titel_ids.len(), 2);
    assert!(b.titel("navidrome:3").unwrap().favorit);
    assert_eq!(m.analyse("navidrome:0"), Some(analyse));
    assert_eq!(m.analysen(2).len(), 1);
    assert!(m.analysen(3).is_empty());
    assert_eq!(m.liedtext("a"), Some(Some(text)));
    assert_eq!(m.liedtext("b"), Some(None));
    assert_eq!(m.liedtext("c"), None);
    assert_eq!(m.liedtext("d"), None);
    assert_eq!(&*m.verlauf(10)[0].0, "navidrome:2");
    assert_eq!(m.einstellung("lautstaerke").as_deref(), Some("0.5"));
    assert_eq!(m.warteschlange(), Some(schlange));
    m.quelle_entfernen(QuellenArt::Jellyfin).unwrap();
    assert_eq!(m.bestand().titel.len(), 30);
}

#[test]
fn kaputte_datei_wird_beiseitegelegt() {
    let t = tempfile::tempdir().unwrap();
    let pfad = t.path().join("m.db");
    fs::write(&pfad, vec![0x5a; 8192]).unwrap();
    let m = Mediathek::oeffnen(&pfad).unwrap();
    assert!(m.bestand().ist_leer());
    assert!(
        fs::read_dir(t.path()).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("kaputt"))
    );
}

#[test]
fn fuenfzigtausend_titel() {
    let t = tempfile::tempdir().unwrap();
    let pfad = t.path().join("m.db");
    let m = Mediathek::oeffnen(&pfad).unwrap();
    m.abgleichen(&quelle(QuellenArt::Navidrome, 50_000), &|_| true)
        .unwrap();
    drop(m);
    let start = Instant::now();
    let m = Mediathek::oeffnen(&pfad).unwrap();
    assert_eq!(m.bestand().titel.len(), 50_000);
    let dauer = start.elapsed();
    println!("50 000 Titel geladen in {dauer:?}");
    // Grenze für den Testbau; das Ziel im Release ist eine Sekunde.
    assert!(dauer < Duration::from_secs(5), "{dauer:?}");
}

#[test]
fn ordner_zaehlen_nach_dem_eigenen_verlauf() {
    let tmp = tempfile::tempdir().unwrap();
    let m = Mediathek::oeffnen(&tmp.path().join("m.db")).unwrap();
    m.abgleichen(&quelle(QuellenArt::Ordner, 2), &|_| true)
        .unwrap();
    let id = m.bestand().titel[0].id.clone();
    assert_eq!(m.bestand().titel[0].gespielt, 0);
    m.verlauf_eintragen(&id).unwrap();
    m.verlauf_eintragen(&id).unwrap();
    assert_eq!(m.bestand().titel[0].gespielt, 2);
    assert_eq!(m.bestand().titel[1].gespielt, 0);
}

/// Liefert `titel` Stücke; `waehrend` läuft mitten im Laden.
struct Haken<'a> {
    titel: Vec<(&'static str, bool)>,
    waehrend: &'a (dyn Fn() + Sync),
    teile_fehlten: bool,
}

impl Musikquelle for Haken<'_> {
    fn art(&self) -> QuellenArt {
        QuellenArt::Navidrome
    }
    fn pruefen(&self) -> Result<ServerInfo, Fehler> {
        Ok(ServerInfo::default())
    }
    fn alles_laden(&self, _: &dyn Fn(Fortschritt) -> bool) -> Result<Lieferung, Fehler> {
        (self.waehrend)();
        Ok(Lieferung {
            titel: self
                .titel
                .iter()
                .map(|&(id, favorit)| Titel {
                    id: id.into(),
                    titel: id.into(),
                    favorit,
                    ..Titel::default()
                })
                .collect(),
            ..Lieferung::default()
        })
    }
    fn teile_fehlten(&self) -> bool {
        self.teile_fehlten
    }
    fn oeffnen(&self, _: &Titel) -> Result<Box<dyn Tonstrom>, Fehler> {
        Err(Fehler::NichtGefunden)
    }
    fn cover(&self, _: &Album, _: u32) -> Result<Option<Vec<u8>>, Fehler> {
        Ok(None)
    }
    fn liedtext(&self, _: &Titel) -> Result<Option<Liedtext>, Fehler> {
        Ok(None)
    }
    fn melden(&self, _: &Titel, _: Meldung) -> Result<(), Fehler> {
        Ok(())
    }
    fn favorit(&self, _: &Titel, _: bool) -> Result<(), Fehler> {
        Ok(())
    }
}

fn haken(titel: &[(&'static str, bool)]) -> Haken<'static> {
    Haken {
        titel: titel.to_vec(),
        waehrend: &|| {},
        teile_fehlten: false,
    }
}

#[test]
fn leerer_stand_ersetzt_den_bestand_nur_auf_wunsch() {
    let t = tempfile::tempdir().unwrap();
    let m = Mediathek::oeffnen(&t.path().join("m.db")).unwrap();
    // Eine leere neue Quelle ist kein Verlust.
    m.abgleichen(&haken(&[]), &|_| true).unwrap();
    m.abgleichen(&haken(&[("1", false), ("2", false)]), &|_| true)
        .unwrap();
    let e = m.abgleichen(&haken(&[]), &|_| true).unwrap_err();
    assert!(matches!(e, Fehler::Verlust(_)), "{e:?}");
    assert!(e.to_string().starts_with("Es wurden"), "{e}");
    assert_eq!(m.bestand().titel.len(), 2);
    // Weniger Titel ohne Lesefehler ist gewollt, mit Lesefehlern nicht.
    let mut halb = haken(&[("1", false)]);
    halb.teile_fehlten = true;
    assert!(matches!(
        m.abgleichen(&halb, &|_| true),
        Err(Fehler::Verlust(_))
    ));
    assert_eq!(m.bestand().titel.len(), 2);
    halb.teile_fehlten = false;
    m.abgleichen(&halb, &|_| true).unwrap();
    assert_eq!(m.bestand().titel.len(), 1);
    m.abgleichen_trotzdem(&haken(&[]), &|_| true).unwrap();
    assert!(m.bestand().ist_leer());
}

#[test]
fn favoriten_bleiben_bis_der_server_sie_bestaetigt() {
    let t = tempfile::tempdir().unwrap();
    let m = Mediathek::oeffnen(&t.path().join("m.db")).unwrap();
    let alle = [("1", false), ("2", false), ("3", false)];
    m.abgleichen(&haken(&alle), &|_| true).unwrap();
    let favorit = |id: &str| m.bestand().titel(id).unwrap().favorit;
    // Nie zugestellt und während des Ladens gesetzt: beides bleibt.
    m.favorit_setzen("navidrome:1", true).unwrap();
    let setzen = || m.favorit_setzen("navidrome:2", true).unwrap();
    let mit = Haken {
        titel: alle.to_vec(),
        waehrend: &setzen,
        teile_fehlten: false,
    };
    m.abgleichen(&mit, &|_| true).unwrap();
    assert!(favorit("navidrome:1") && favorit("navidrome:2"));
    // Der Server liefert Nummer 1 als Favorit: Ab jetzt zählt wieder er.
    m.abgleichen(&haken(&[("1", true), ("2", false), ("3", false)]), &|_| {
        true
    })
    .unwrap();
    m.abgleichen(&haken(&alle), &|_| true).unwrap();
    assert!(!favorit("navidrome:1") && favorit("navidrome:2"));
    // Angenommen und danach anderswo wieder entfernt.
    m.favorit_bestaetigt("navidrome:2", true).unwrap();
    assert!(favorit("navidrome:2"));
    m.abgleichen(&haken(&alle), &|_| true).unwrap();
    assert!(!favorit("navidrome:2"));
}

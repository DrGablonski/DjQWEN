//! Subsonic und Jellyfin gegen nachgestellte Server.

mod gemeinsam;

use std::cell::Cell;
use std::io::Read;

use djqwen_modell::{Fehler, Geheimnis, Meldung, QuellenArt, Titel, Zugang};
use djqwen_quellen::{
    adresse_finden, anmelden, art_erkennen, jellyfin_kennung, ohne_pruefung, verbinden,
};
use gemeinsam::{Anfrage, Antwort, Server};
use serde_json::{Value, json};

fn zugang(art: QuellenArt, adresse: &str, geheimnis: Geheimnis) -> Zugang {
    Zugang {
        art,
        adresse: adresse.into(),
        benutzer: "Kim".into(),
        geheimnis,
    }
}

fn passwort() -> Geheimnis {
    Geheimnis::Passwort("GANZGEHEIM".into())
}

fn subsonic(inhalt: Value) -> Antwort {
    let mut a =
        json!({"status": "ok", "version": "1.16.1", "type": "navidrome", "serverVersion": "0.99"});
    a.as_object_mut()
        .unwrap()
        .extend(inhalt.as_object().unwrap().clone());
    Antwort::json(json!({ "subsonic-response": a }))
}

fn navidrome(a: &Anfrage) -> Antwort {
    let fehler = |c: u32| {
        Antwort::json(json!({"subsonic-response": {"status": "failed", "error": {"code": c}}}))
    };
    if a.p("u").is_empty() {
        return fehler(10);
    }
    if a.p("u") != "Kim" || a.p("t").len() != 32 || a.p("s").is_empty() {
        return fehler(40);
    }
    let lied = |i: u32| {
        json!({"id": format!("s{i}"), "title": format!("Lied {i}"), "artist": "Band",
               "album": "Platte", "albumId": "al", "track": i, "duration": 200, "suffix": "mp3",
               "year": 1999, "genre": "Rock", "bpm": 0, "replayGain": {"trackGain": -8.0}})
    };
    match a.pfad.as_str() {
        "/musik/rest/ping.view" | "/musik/rest/ping" => subsonic(json!({})),
        "/musik/rest/getMusicFolders" => subsonic(json!({"musicFolders": {"musicFolder": [
            {"id": 1, "name": "Musik"}, {"id": 2, "name": "Hörspiele"}]}})),
        "/musik/rest/getAlbumList2" => {
            assert!(["1", "2"].contains(&a.p("musicFolderId")));
            subsonic(json!({"albumList2": {"album": if a.p("offset") == "0" {
                json!([{"id": "al", "name": "Platte", "artist": "Band", "songCount": 3, "coverArt": "al-al",
                        "musicBrainzId": "mb"}])
            } else {
                json!([])
            }}}))
        }
        // Liefert absichtlich nur zwei je Seite.
        "/musik/rest/search3" => {
            let ab: u32 = a.p("songOffset").parse().unwrap();
            let lieder: Vec<Value> = (ab + 1..=3).take(2).map(lied).collect();
            subsonic(json!({"searchResult3": {"song": lieder}}))
        }
        "/musik/rest/getPlaylists" => {
            subsonic(json!({"playlists": {"playlist": [{"id": "p", "name": "Meine"}]}}))
        }
        "/musik/rest/getPlaylist" => subsonic(json!({"playlist": {"entry": [lied(2), lied(1)]}})),
        "/musik/rest/stream" => Antwort::datei(a, b"TONDATEN"),
        "/musik/rest/getCoverArt" if a.p("id").is_empty() => {
            Antwort::neu(200, "image/webp", "ERSATZ")
        }
        "/musik/rest/getCoverArt" if a.p("id") == "al-leer" => {
            Antwort::neu(200, "image/webp", "ERSATZ")
        }
        "/musik/rest/getCoverArt" => Antwort::neu(200, "image/png", "BILD"),
        "/musik/rest/getLyricsBySongId" if a.p("id") == "s1" => subsonic(json!({"lyricsList": {
            "structuredLyrics": [{"synced": true, "offset": 0, "line": [{"start": 1500, "value": "Hallo"}]}]}})),
        "/musik/rest/getLyricsBySongId" => subsonic(json!({"lyricsList": {}})),
        "/musik/rest/getLyrics" => subsonic(json!({"lyrics": {"value": "nur Text\nzweite"}})),
        "/musik/rest/scrobble" | "/musik/rest/star" | "/musik/rest/unstar" => subsonic(json!({})),
        _ => Antwort::leer(404),
    }
}

#[test]
fn navidrome_durch_alle_aufrufe() {
    let s = Server::start(navidrome);
    let adresse = s.basis.trim_start_matches("http://");
    let eingabe = format!(" {adresse}//musik/app/ ");
    assert_eq!(art_erkennen(&eingabe).unwrap(), QuellenArt::Navidrome);
    let cache = tempfile::tempdir().unwrap();
    let v = anmelden(
        &zugang(QuellenArt::Navidrome, &eingabe, passwort()),
        cache.path(),
    )
    .unwrap();
    assert_eq!(v.zugang.adresse, format!("{}/musik", s.basis));
    let q = v.quelle;
    assert_eq!(q.pruefen().unwrap().name, "Navidrome");

    let l = q.alles_laden(&|_| true).unwrap();
    assert_eq!(l.titel.len(), 3);
    assert_eq!(&*l.titel[0].id, "s1");
    assert_eq!(l.titel[0].lufs, Some(-10.0));
    assert_eq!(l.titel[0].bpm, None);
    assert_eq!(l.alben.len(), 1);
    assert_eq!(l.alben[0].titel_ids.len(), 3);
    assert_eq!(l.alben[0].cover.as_deref(), Some("al-al"));
    assert_eq!(l.playlists[0].titel_ids, ["s2".into(), "s1".into()]);
    // Ohne Auswahl nur der Musikordner, nicht die Hörspiele.
    assert!(
        s.gesehen()
            .iter()
            .filter(|a| a.pfad.ends_with("/search3"))
            .all(|a| a.p("musicFolderId") == "1")
    );
    let b = q.bibliotheken().unwrap();
    assert_eq!(
        (b[0].anzahl, b[0].vorschlag, b[1].vorschlag),
        (3, true, false)
    );

    assert_eq!(q.alles_laden(&|_| false), Err(Fehler::Abgebrochen));

    // Mit Vorsilbe, wie die Titel aus der Mediathek kommen.
    let t = Titel {
        id: "navidrome:s1".into(),
        ..l.titel[0].clone()
    };
    let mut inhalt = Vec::new();
    q.oeffnen(&t).unwrap().read_to_end(&mut inhalt).unwrap();
    assert_eq!(inhalt, b"TONDATEN");
    let strom = s.gesehen();
    let strom = strom.iter().find(|a| a.pfad.ends_with("/stream")).unwrap();
    assert_eq!((strom.p("id"), strom.p("format")), ("s1", "raw"));

    assert_eq!(q.cover(&l.alben[0], 300).unwrap().unwrap(), b"BILD");
    let leer = djqwen_modell::Album {
        cover: Some("al-leer".into()),
        ..l.alben[0].clone()
    };
    assert_eq!(q.cover(&leer, 300).unwrap(), None);
    let text = q.liedtext(&t).unwrap().unwrap();
    assert_eq!(text.zeilen[0].ab, Some(1.5));
    let text = q.liedtext(&l.titel[1]).unwrap().unwrap();
    assert_eq!((text.zeilen.len(), text.mitlaufend()), (2, false));

    q.melden(&t, Meldung::Begonnen).unwrap();
    q.melden(&t, Meldung::Gehoert).unwrap();
    q.melden(&t, Meldung::Beendet { position: 9.0 }).unwrap();
    let arten: Vec<String> = s
        .gesehen()
        .iter()
        .filter(|a| a.pfad.ends_with("/scrobble"))
        .map(|a| a.p("submission").to_owned())
        .collect();
    assert_eq!(arten, ["false", "true"]);
    q.favorit(&t, true).unwrap();
    q.favorit(&t, false).unwrap();
    assert_eq!(s.zahl("/musik/rest/unstar"), 1);
    assert!(
        s.gesehen()
            .iter()
            .all(|a| !format!("{a:?}").contains("GANZGEHEIM"))
    );
}

#[test]
fn navidrome_fehler_verraten_nichts() {
    let s = Server::start(navidrome);
    let cache = tempfile::tempdir().unwrap();
    let mut z = zugang(
        QuellenArt::Navidrome,
        &format!("{}/musik", s.basis),
        passwort(),
    );
    z.benutzer = "falsch".into();
    assert_eq!(verbinden(&z, cache.path()).err(), Some(Fehler::Abgelehnt));
    // Niemand hört auf diesem Anschluss.
    z.adresse = "http://127.0.0.1:1".into();
    let e = verbinden(&z, cache.path()).err().unwrap();
    assert!(matches!(e, Fehler::NichtErreichbar(_)), "{e:?}");
    let q = ohne_pruefung(&z, cache.path()).unwrap();
    let lager = djqwen_quellen::Stromlager::neu(cache.path(), 1000);
    let n = djqwen_quellen::Navidrome::neu(&z.adresse, "Kim", passwort(), lager.clone()).unwrap();
    let j = djqwen_quellen::Jellyfin::neu(
        &z.adresse,
        "Kim",
        Geheimnis::Schluessel("GANZGEHEIM".into()),
        cache.path(),
        lager,
    )
    .unwrap();
    let ausgabe = format!("{n:?} {j:?} {z:?}");
    assert!(
        !ausgabe.contains("GANZGEHEIM") && !ausgabe.contains("t="),
        "{ausgabe}"
    );
    for e in [
        q.pruefen().err().unwrap(),
        q.oeffnen(&Titel {
            id: "x".into(),
            ..Titel::default()
        })
        .err()
        .unwrap(),
    ] {
        let s = format!("{e} {e:?}");
        assert!(
            !s.contains("t=") && !s.contains("s=") && !s.contains("GANZGEHEIM"),
            "{s}"
        );
    }
}

fn jellyfin(a: &Anfrage) -> Antwort {
    let kopf = a.kopf("authorization");
    if a.pfad == "/System/Info/Public" {
        return Antwort::json(json!({"Version": "12.1", "ProductName": "Jellyfin Server"}));
    }
    if a.pfad == "/Users/AuthenticateByName" {
        let k: Value = serde_json::from_slice(&a.koerper).unwrap();
        return if k["Pw"] == "GANZGEHEIM" && kopf.starts_with("MediaBrowser Client=") {
            Antwort::json(json!({"AccessToken": "TOKEN123", "User": {"Id": "u1"}}))
        } else {
            Antwort::leer(401)
        };
    }
    let token = kopf.contains("Token=\"TOKEN123\"");
    let schluessel = kopf.contains("Token=\"APIKEY\"");
    if !token && !schluessel {
        return Antwort::leer(401);
    }
    match a.pfad.as_str() {
        "/System/Info" => Antwort::json(json!({"ServerName": "Heim", "Version": "12.1"})),
        "/Users/Me" if token => Antwort::json(json!({"Id": "u1"})),
        "/Users/Me" => Antwort::leer(400),
        "/UserViews" => Antwort::json(json!({"Items": [
            {"Id": "m", "Name": "Musik", "CollectionType": "music"},
            {"Id": "h", "Name": "Hörbücher", "CollectionType": "music"},
            {"Id": "f", "Name": "Filme", "CollectionType": "movies"},
        ]})),
        "/Items" if a.p("Limit") == "0" => Antwort::json(
            json!({"Items": [], "TotalRecordCount": if a.p("ParentId") == "m" { 4 } else { 9 }}),
        ),
        "/Users" => Antwort::json(json!([
            {"Id": "u0", "Name": "admin"}, {"Id": "u1", "Name": "kim"}
        ])),
        "/Items" => {
            assert_eq!(a.p("userId"), "u1");
            let ab: usize = a.p("StartIndex").parse().unwrap();
            let art = a.p("IncludeItemTypes");
            assert!(
                art == "Playlist" || a.p("ParentId") == "m",
                "Hörbücher geladen"
            );
            let alle = match art {
                "Audio" => (1..=3)
                    .chain([8, 9])
                    .map(|i| {
                        // 8: Hörspiel im Musikordner; 9: kaputter Eintrag.
                        if i == 8 {
                            return json!({"Id": "s8", "Genres": ["Hörspiel"], "Container": "mp3",
                                          "RunTimeTicks": 1u64});
                        }
                        if i == 9 {
                            return json!({"Id": "s9", "Name": "weg"});
                        }
                        json!({"Id": format!("s{i}"), "Name": format!("Lied {i}"), "Type": "Audio",
                               "Artists": ["Band"], "Album": "Platte", "AlbumId": "al",
                               "IndexNumber": i, "RunTimeTicks": 1_800_000_000u64,
                               "Container": if i == 2 { "asf" } else { "mov,mp4,m4a" },
                               "NormalizationGain": -7.0,
                               "UserData": {"IsFavorite": i == 1, "PlayCount": 4}})
                    })
                    .collect(),
                "MusicAlbum" => vec![json!({"Id": "al", "Name": "Platte", "AlbumArtist": "Band",
                    "ImageTags": {"Primary": "x"}, "ProviderIds": {"MusicBrainzAlbum": "mb"}})],
                _ => vec![json!({"Id": "p", "Name": "Meine", "MediaType": "Audio"})],
            };
            // Zwei je Seite, damit geblättert werden muss.
            let seite: Vec<&Value> = alle.iter().skip(ab).take(2).collect();
            Antwort::json(json!({"Items": seite, "TotalRecordCount": alle.len()}))
        }
        "/Playlists/p/Items" => Antwort::json(json!({"Items": [{"Id": "s3", "Type": "Audio"}]})),
        "/Audio/s1/stream" => {
            assert_eq!(a.p("static"), "true");
            Antwort::datei(a, b"TONDATEN")
        }
        "/Audio/s2/stream.mp3" => {
            assert_eq!(a.p("audioCodec"), "mp3");
            assert_eq!(a.kopf("range"), "");
            Antwort::neu(200, "audio/mpeg", "UMGEWANDELT")
        }
        "/Items/al/Images/Primary" => Antwort::neu(200, "image/png", "BILD"),
        "/Audio/s1/Lyrics" => Antwort::json(json!({"Metadata": {}, "Lyrics": [
            {"Text": "Hallo", "Start": 25_000_000}]})),
        "/Sessions/Playing" | "/Sessions/Playing/Stopped" => Antwort::leer(204),
        "/UserFavoriteItems/s1" => Antwort::json(json!({})),
        _ => Antwort::leer(404),
    }
}

#[test]
fn jellyfin_mit_passwort() {
    let s = Server::start(jellyfin);
    assert_eq!(art_erkennen(&s.basis).unwrap(), QuellenArt::Jellyfin);
    let cache = tempfile::tempdir().unwrap();
    let v = anmelden(
        &zugang(QuellenArt::Jellyfin, &s.basis, passwort()),
        cache.path(),
    )
    .unwrap();
    assert_eq!(v.zugang.geheimnis, Geheimnis::Schluessel("TOKEN123".into()));
    assert!(!format!("{:?}", v.zugang).contains("TOKEN123"));
    let q = v.quelle;
    let stand = Cell::new(0);
    let l = q
        .alles_laden(&|f| {
            stand.set(f.fertig);
            true
        })
        .unwrap();
    assert_eq!(stand.get(), 5);
    assert_eq!(l.titel.len(), 3);
    assert_eq!(l.titel[1].format, "asf");
    assert_eq!(q.stromformat(&l.titel[1]), "mp3");
    let mut umgewandelt = Vec::new();
    q.oeffnen(&l.titel[1])
        .unwrap()
        .read_to_end(&mut umgewandelt)
        .unwrap();
    assert_eq!(umgewandelt, b"UMGEWANDELT");
    let b = q.bibliotheken().unwrap();
    assert_eq!(b.len(), 2);
    assert_eq!(
        (&*b[0].name, b[0].anzahl, b[0].vorschlag),
        ("Musik", 4, true)
    );
    assert!(!b[1].vorschlag);
    assert_eq!(l.titel[0].format, "m4a");
    assert_eq!(l.titel[0].dauer, 180.0);
    assert_eq!(l.titel[0].lufs, Some(-11.0));
    assert!(l.titel[0].favorit);
    assert_eq!(l.alben[0].mbid.as_deref(), Some("mb"));
    assert_eq!(l.playlists[0].titel_ids, ["s3".into()]);

    let t = &l.titel[0];
    let mut inhalt = Vec::new();
    q.oeffnen(t).unwrap().read_to_end(&mut inhalt).unwrap();
    assert_eq!(inhalt, b"TONDATEN");
    assert_eq!(q.cover(&l.alben[0], 300).unwrap().unwrap(), b"BILD");
    assert_eq!(q.liedtext(t).unwrap().unwrap().zeilen[0].ab, Some(2.5));
    assert_eq!(q.liedtext(&l.titel[1]).unwrap(), None);
    q.melden(t, Meldung::Begonnen).unwrap();
    q.melden(t, Meldung::Beendet { position: 2.0 }).unwrap();
    q.favorit(t, true).unwrap();

    let gesehen = s.gesehen();
    let meldungen: Vec<Value> = gesehen
        .iter()
        .filter(|a| a.pfad.starts_with("/Sessions/"))
        .map(|a| serde_json::from_slice(&a.koerper).unwrap())
        .collect();
    assert_eq!(meldungen[0]["PlaySessionId"], meldungen[1]["PlaySessionId"]);
    assert_eq!(meldungen[1]["PositionTicks"], 20_000_000);
    // Das Token steht nie in der URL.
    for a in &gesehen {
        assert!(!format!("{} {:?}", a.pfad, a.parameter).contains("TOKEN123"));
        assert!(!a.koepfe.contains_key("x-emby-token"));
    }
}

#[test]
fn jellyfin_mit_schluessel_und_falschem_passwort() {
    let s = Server::start(jellyfin);
    let cache = tempfile::tempdir().unwrap();
    let q = verbinden(
        &zugang(
            QuellenArt::Jellyfin,
            &s.basis,
            Geheimnis::Schluessel("APIKEY".into()),
        ),
        cache.path(),
    )
    .unwrap();
    q.alles_laden(&|_| true).unwrap();
    assert!(s.gesehen().iter().any(|a| a.p("userId") == "u1"));
    let falsch = zugang(
        QuellenArt::Jellyfin,
        &s.basis,
        Geheimnis::Passwort("nein".into()),
    );
    assert_eq!(
        verbinden(&falsch, cache.path()).err(),
        Some(Fehler::Abgelehnt)
    );
}

#[test]
fn abgebrochenes_blaettern_ist_ein_fehler() {
    // Jellyfin nennt mehr Titel, als es liefert.
    let s = Server::start(|a| {
        if a.pfad == "/Items" && a.p("IncludeItemTypes") == "Audio" {
            let seite = if a.p("StartIndex") == "0" {
                json!([{"Id": "1", "Name": "Eins", "Container": "mp3"}])
            } else {
                json!([])
            };
            return Antwort::json(json!({"TotalRecordCount": 3000, "Items": seite}));
        }
        jellyfin(a)
    });
    let cache = tempfile::tempdir().unwrap();
    let z = zugang(QuellenArt::Jellyfin, &s.basis, passwort());
    let q = anmelden(&z, cache.path()).unwrap().quelle;
    assert!(matches!(q.alles_laden(&|_| true), Err(Fehler::Unlesbar(_))));

    let lied = |n: u32| json!({"id": format!("s{n}"), "title": "Lied", "suffix": "mp3"});
    // Navidrome: Die Alben versprechen drei Titel, es kommt nur einer.
    let s = Server::start(move |a| match a.pfad.as_str() {
        "/musik/rest/search3" if a.p("songOffset") == "0" => {
            subsonic(json!({"searchResult3": {"song": [lied(1)]}}))
        }
        "/musik/rest/search3" => subsonic(json!({"searchResult3": {}})),
        "/musik/rest/getAlbum" => subsonic(json!({"album": {"song": [lied(1)]}})),
        _ => navidrome(a),
    });
    let adresse = format!("{}/musik", s.basis);
    let z = zugang(QuellenArt::Navidrome, &adresse, passwort());
    let q = anmelden(&z, cache.path()).unwrap().quelle;
    assert!(matches!(q.alles_laden(&|_| true), Err(Fehler::Unlesbar(_))));
}

#[test]
fn zwei_server_teilen_keinen_zwischenspeicher() {
    let server = |inhalt: &'static str| {
        Server::start(move |a| match a.pfad.as_str() {
            "/musik/rest/stream" => Antwort::datei(a, inhalt.as_bytes()),
            _ => navidrome(a),
        })
    };
    let cache = tempfile::tempdir().unwrap();
    let (a, b) = (server("ERSTER"), server("ZWEITER"));
    let lesen = |s: &Server| {
        let adresse = format!("{}/musik", s.basis);
        let z = zugang(QuellenArt::Navidrome, &adresse, passwort());
        let q = anmelden(&z, cache.path()).unwrap().quelle;
        let t = Titel {
            id: "s1".into(),
            format: "mp3".into(),
            ..Titel::default()
        };
        let mut aus = String::new();
        q.oeffnen(&t).unwrap().read_to_string(&mut aus).unwrap();
        aus
    };
    assert_eq!(lesen(&a), "ERSTER");
    assert_eq!(lesen(&b), "ZWEITER");
}

/// Ein Port, der sowohl TLS mit selbst ausgestelltem Zertifikat als auch http spricht.
#[test]
#[allow(deprecated)] // ring-Verfahren wie im Client
fn zertifikatsfehler_fuehrt_nicht_zu_http() {
    use std::io::{Read as _, Write as _};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let zertifikat = rustls::pki_types::CertificateDer::from(
        include_bytes!("daten/selbst-signiert.der").to_vec(),
    );
    let schluessel = rustls::pki_types::PrivateKeyDer::Pkcs8(
        include_bytes!("daten/selbst-signiert-schluessel.der")
            .to_vec()
            .into(),
    );
    let tls = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![zertifikat], schluessel)
        .unwrap(),
    );
    let lauscher = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let ziel = lauscher.local_addr().unwrap().to_string();
    let klartext = Arc::new(AtomicUsize::new(0));
    let gezaehlt = klartext.clone();
    std::thread::spawn(move || {
        for mut s in lauscher.incoming().flatten() {
            let mut erstes = [0; 1];
            if s.peek(&mut erstes).unwrap_or(0) == 0 {
                continue;
            }
            if erstes[0] == 0x16 {
                let mut v = rustls::ServerConnection::new(tls.clone()).unwrap();
                while v.is_handshaking() && v.complete_io(&mut s).is_ok() {}
                continue;
            }
            gezaehlt.fetch_add(1, Ordering::SeqCst);
            let mut anfrage = [0; 4096];
            let _ = s.read(&mut anfrage);
            let k = r#"{"Version":"10","Id":"x"}"#;
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{k}",
                k.len()
            );
        }
    });
    for fehler in [
        adresse_finden(&ziel, QuellenArt::Jellyfin).unwrap_err(),
        art_erkennen(&ziel).unwrap_err(),
        jellyfin_kennung(&ziel).unwrap_err(),
    ] {
        assert!(
            fehler.to_string().contains("Zertifikat des Servers"),
            "{fehler}"
        );
    }
    assert_eq!(klartext.load(Ordering::SeqCst), 0);
    // Ausdrücklich verlangt geht es unverschlüsselt.
    assert!(adresse_finden(&format!("http://{ziel}"), QuellenArt::Jellyfin).is_ok());
}

/// Echte http-Server antworten auf TLS mit Klartext statt einfach zu schließen.
#[test]
fn klartextantwort_auf_tls_erlaubt_http() {
    use std::io::{Read as _, Write as _};
    let lauscher = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let ziel = lauscher.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for mut s in lauscher.incoming().flatten() {
            std::thread::spawn(move || {
                let mut anfrage = [0; 4096];
                let n = s.read(&mut anfrage).unwrap_or(0);
                let (status, k) = if anfrage[..n].starts_with(b"GET") {
                    ("200 OK", r#"{"Version":"10"}"#)
                } else {
                    ("400 Bad Request", "")
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{k}",
                    k.len()
                );
                let _ = s.shutdown(std::net::Shutdown::Write);
                while s.read(&mut anfrage).is_ok_and(|n| n > 0) {}
            });
        }
    });
    assert_eq!(
        adresse_finden(&ziel, QuellenArt::Jellyfin).unwrap(),
        format!("http://{ziel}")
    );
}

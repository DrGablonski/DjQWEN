//! Navidrome und andere Server mit OpenSubsonic-API.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use djqwen_modell::{
    Album, Bibliothek, Fehler, Fortschritt, Geheimnis, Kennung, Liedtext, Lieferung, Meldung,
    Musikquelle, Playlist, QuellenArt, ServerInfo, Titel, Tonstrom, Zeile,
};
use serde_json::Value;

use crate::auslese;
use crate::netz::{self, feld, roh, text, zahl};
use crate::strom::{Netzstrom, Stromlager, Stromschluessel};

const SEITE: usize = 500;
const ART: QuellenArt = QuellenArt::Navidrome;

pub struct Navidrome {
    basis: String,
    benutzer: String,
    anmeldung: String,
    agent: ureq::Agent,
    lager: Stromlager,
    /// Prüfsumme des Ersatzbilds, das Navidrome für Alben ohne Cover liefert.
    platzhalter: OnceLock<Option<String>>,
    /// Gewählte Musikordner.
    auswahl: Mutex<Option<Vec<String>>>,
}

impl fmt::Debug for Navidrome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Navidrome")
            .field("basis", &self.basis)
            .field("benutzer", &self.benutzer)
            .finish_non_exhaustive()
    }
}

fn codefehler(code: i64) -> Fehler {
    match code {
        40 | 41 | 44 => Fehler::Abgelehnt,
        50 => Fehler::Unlesbar("Dafür fehlt diesem Benutzer die Berechtigung.".into()),
        70 => Fehler::NichtGefunden,
        c => Fehler::Unlesbar(format!("Der Server meldet den Fehler {c}.")),
    }
}

/// Fehler aus einem Dokument, das statt der erwarteten Daten kam.
pub(crate) fn antwortfehler(inhalt: &[u8]) -> Fehler {
    serde_json::from_slice::<Value>(inhalt)
        .ok()
        .and_then(|j| j["subsonic-response"]["error"]["code"].as_i64())
        .map_or_else(
            || Fehler::Unlesbar("Der Server hat statt Daten eine Fehlermeldung geschickt.".into()),
            codefehler,
        )
}

impl Navidrome {
    /// `basis` ist die vollständige Adresse mit `http://` oder `https://`.
    pub fn neu(
        basis: &str,
        benutzer: &str,
        geheimnis: Geheimnis,
        lager: Stromlager,
    ) -> Result<Self, Fehler> {
        let anmeldung = match geheimnis {
            Geheimnis::Passwort(p) => {
                let salz = netz::zufall();
                let token = netz::md5_hex(format!("{p}{salz}").as_bytes());
                format!("u={}&t={token}&s={salz}", netz::kodieren(benutzer))
            }
            Geheimnis::Schluessel(k) => format!("apiKey={}", netz::kodieren(&k)),
            Geheimnis::Keins => return Err(Fehler::Abgelehnt),
        };
        Ok(Self {
            basis: basis.trim_end_matches('/').to_owned(),
            benutzer: benutzer.to_owned(),
            anmeldung,
            agent: netz::agent(Some(Duration::from_secs(60))),
            lager,
            platzhalter: OnceLock::new(),
            auswahl: Mutex::default(),
        })
    }

    fn url(&self, methode: &str, parameter: &[(&str, &str)]) -> String {
        let mut url = format!(
            "{}/rest/{methode}?{}&v=1.16.1&c=DjQwen&f=json",
            self.basis, self.anmeldung
        );
        for (name, wert) in parameter {
            url.push_str(&format!("&{name}={}", netz::kodieren(wert)));
        }
        url
    }

    /// Ruft eine Methode auf und liefert den Inhalt von `subsonic-response`.
    fn ruf(&self, methode: &str, parameter: &[(&str, &str)]) -> Result<Value, Fehler> {
        let r = self
            .agent
            .get(&self.url(methode, parameter))
            .call()
            .map_err(|e| netz::netzfehler(&e))?;
        let mut j = netz::json(netz::pruefe_status(r)?)?;
        let a = j["subsonic-response"].take();
        match a["status"].as_str() {
            Some("ok") => Ok(a),
            Some(_) => Err(codefehler(a["error"]["code"].as_i64().unwrap_or(0))),
            None => Err(Fehler::Unlesbar(
                "Das ist keine Antwort eines Musikservers.".into(),
            )),
        }
    }

    fn bild(&self, id: &str) -> Result<Option<Vec<u8>>, Fehler> {
        let url = self.url("getCoverArt", &[("id", id)]);
        let r = self
            .agent
            .get(&url)
            .call()
            .map_err(|e| netz::netzfehler(&e))?;
        if r.status().as_u16() == 404 {
            return Ok(None);
        }
        let r = netz::pruefe_status(r)?;
        let ist_bild = r
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|t| t.starts_with("image/"));
        let inhalt = netz::bytes(r, 20 * 1024 * 1024)?;
        if ist_bild {
            return Ok(Some(inhalt));
        }
        match antwortfehler(&inhalt) {
            Fehler::NichtGefunden => Ok(None),
            e => Err(e),
        }
    }

    /// Id und Name der Musikordner; leer bei Servern, die den Aufruf nicht kennen.
    fn musikordner(&self) -> Result<Vec<(String, String)>, Fehler> {
        let a = match self.ruf("getMusicFolders", &[]) {
            Err(e @ (Fehler::NichtErreichbar(_) | Fehler::Abgelehnt)) => return Err(e),
            r => r.unwrap_or_default(),
        };
        Ok(feld(&a["musicFolders"]["musicFolder"])
            .iter()
            .map(|x| (text(&x["id"]), text(&x["name"])))
            .filter(|(id, _)| !id.is_empty())
            .collect())
    }

    fn albenliste(&self, ordner: Option<&str>) -> Result<Vec<Value>, Fehler> {
        let mut alle = Vec::new();
        let mut gesehen = HashSet::new();
        loop {
            let groesse = SEITE.to_string();
            let versatz = alle.len().to_string();
            let mut p = vec![
                ("type", "alphabeticalByName"),
                ("size", &*groesse),
                ("offset", &*versatz),
            ];
            p.extend(ordner.map(|o| ("musicFolderId", o)));
            let a = self.ruf("getAlbumList2", &p)?;
            if !a["albumList2"].is_object() {
                return Err(Fehler::Unlesbar("Die Liste des Servers fehlt.".into()));
            }
            let seite = feld(&a["albumList2"]["album"]);
            let vorher = alle.len();
            alle.extend(
                seite
                    .iter()
                    .filter(|x| gesehen.insert(text(&x["id"])))
                    .cloned(),
            );
            // Manche Server liefern weniger als verlangt: erst die leere Seite zählt.
            if seite.is_empty() || alle.len() == vorher {
                return Ok(alle);
            }
        }
    }

    fn titel_ueber_suche(
        &self,
        gesamt: usize,
        weiter: &dyn Fn(Fortschritt) -> bool,
        ordner: Option<&str>,
    ) -> Result<Vec<Titel>, Fehler> {
        let mut alle: Vec<Titel> = Vec::new();
        let mut gesehen = HashSet::new();
        let mut versatz = 0;
        loop {
            let anzahl = SEITE.to_string();
            let ab = versatz.to_string();
            let mut p = vec![
                ("query", ""),
                ("artistCount", "0"),
                ("albumCount", "0"),
                ("songCount", &*anzahl),
                ("songOffset", &*ab),
            ];
            p.extend(ordner.map(|o| ("musicFolderId", o)));
            let a = self.ruf("search3", &p)?;
            let seite = feld(&a["searchResult3"]["song"]);
            let vorher = alle.len();
            alle.extend(
                seite
                    .iter()
                    .filter_map(titel)
                    .filter(|t| gesehen.insert(t.id.clone())),
            );
            versatz += seite.len();
            if !weiter(Fortschritt {
                fertig: alle.len(),
                gesamt,
            }) {
                return Err(Fehler::Abgebrochen);
            }
            // Manche Server liefern weniger als verlangt: erst die leere Seite zählt.
            if seite.is_empty() || alle.len() == vorher {
                return Ok(alle);
            }
        }
    }

    fn titel_ueber_alben(
        &self,
        alben: &[Value],
        gesamt: usize,
        weiter: &dyn Fn(Fortschritt) -> bool,
    ) -> Result<Vec<Titel>, Fehler> {
        let mut alle = Vec::new();
        for album in alben {
            match self.ruf("getAlbum", &[("id", &text(&album["id"]))]) {
                Ok(a) => alle.extend(feld(&a["album"]["song"]).iter().filter_map(titel)),
                Err(Fehler::NichtGefunden) => {}
                Err(e) => return Err(e),
            }
            if !weiter(Fortschritt {
                fertig: alle.len(),
                gesamt,
            }) {
                return Err(Fehler::Abgebrochen);
            }
        }
        Ok(alle)
    }

    /// Albenliste und Titel eines Musikordners (`None` = alle).
    fn ordner_laden(
        &self,
        ordner: Option<&str>,
        weiter: &dyn Fn(Fortschritt) -> bool,
    ) -> Result<(Vec<Value>, Vec<Titel>), Fehler> {
        let liste = self.albenliste(ordner)?;
        let gesamt = liste
            .iter()
            .filter_map(|a| positiv::<usize>(&a["songCount"]))
            .sum();
        if !weiter(Fortschritt { fertig: 0, gesamt }) {
            return Err(Fehler::Abgebrochen);
        }
        let mut titel = match self.titel_ueber_suche(gesamt, weiter, ordner) {
            Err(e @ (Fehler::Abgebrochen | Fehler::Abgelehnt | Fehler::NichtErreichbar(_))) => {
                return Err(e);
            }
            r => r.unwrap_or_default(),
        };
        // Server, die bei leerer Suche nichts oder nur einen Teil liefern.
        if titel.len() < gesamt {
            let ueber_alben = self.titel_ueber_alben(&liste, gesamt, weiter)?;
            if ueber_alben.len() > titel.len() {
                titel = ueber_alben;
            }
        }
        if netz::fehlen_viele(titel.len(), gesamt) {
            return Err(Fehler::Unlesbar(
                "Der Server hat nur einen Teil der Titel geliefert.".into(),
            ));
        }
        Ok((liste, titel))
    }

    fn playlists(&self) -> Result<Vec<Playlist>, Fehler> {
        let a = self.ruf("getPlaylists", &[])?;
        let mut aus = Vec::new();
        for p in feld(&a["playlists"]["playlist"]) {
            let id = text(&p["id"]);
            // Eine kaputte Playlist soll nicht den ganzen Abgleich kosten.
            match self.ruf("getPlaylist", &[("id", &id)]) {
                Ok(inhalt) => aus.push(Playlist {
                    id: id.into(),
                    name: text(&p["name"]),
                    titel_ids: feld(&inhalt["playlist"]["entry"])
                        .iter()
                        .map(|e| Kennung::from(text(&e["id"])))
                        .collect(),
                }),
                Err(e @ (Fehler::NichtErreichbar(_) | Fehler::Abgelehnt)) => return Err(e),
                Err(_) => {}
            }
        }
        Ok(aus)
    }
}

fn genres(v: &Value) -> Vec<String> {
    let mut g: Vec<String> = feld(&v["genres"])
        .iter()
        .map(|g| text(&g["name"]))
        .filter(|g| !g.is_empty())
        .collect();
    if g.is_empty() {
        g.extend(Some(text(&v["genre"])).filter(|g| !g.is_empty()));
    }
    g
}

fn positiv<T: TryFrom<u64>>(v: &Value) -> Option<T> {
    let z = zahl(v).filter(|z| *z >= 1.0)?;
    T::try_from(z as u64).ok()
}

fn titel(s: &Value) -> Option<Titel> {
    let id = text(&s["id"]);
    if id.is_empty() || s["isDir"].as_bool() == Some(true) {
        return None;
    }
    let kuenstler = Some(text(&s["displayArtist"]))
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| text(&s["artist"]));
    Some(Titel {
        id: id.into(),
        titel: text(&s["title"]),
        kuenstler,
        album: text(&s["album"]),
        album_id: Some(text(&s["albumId"]))
            .filter(|a| !a.is_empty())
            .map(Into::into),
        nummer: positiv(&s["track"]),
        scheibe: positiv(&s["discNumber"]),
        jahr: positiv(&s["year"]),
        genres: genres(s),
        dauer: zahl(&s["duration"]).unwrap_or(0.0).max(0.0),
        format: text(&s["suffix"]).to_ascii_lowercase(),
        favorit: !s["starred"].is_null(),
        gespielt: positiv(&s["playCount"]).unwrap_or(0),
        bpm: zahl(&s["bpm"]).filter(|b| *b > 0.0),
        lufs: zahl(&s["replayGain"]["trackGain"]).and_then(netz::lufs_aus_gain),
    })
}

/// Baut die Alben aus den Angaben des Servers und den geladenen Titeln.
fn alben(liste: &[Value], titel: &[Titel]) -> Vec<Album> {
    let mut je_album: HashMap<&str, Vec<&Titel>> = HashMap::new();
    for t in titel {
        if let Some(a) = &t.album_id {
            je_album.entry(a).or_default().push(t);
        }
    }
    let ids = |mut t: Vec<&Titel>| -> Vec<Kennung> {
        t.sort_by(|a, b| {
            (a.scheibe.unwrap_or(1), a.nummer, &a.titel).cmp(&(
                b.scheibe.unwrap_or(1),
                b.nummer,
                &b.titel,
            ))
        });
        t.iter().map(|t| t.id.clone()).collect()
    };
    let mut aus = Vec::with_capacity(liste.len());
    for a in liste {
        let id = text(&a["id"]);
        let Some(t) = je_album.remove(id.as_str()) else {
            continue;
        };
        aus.push(Album {
            zusatz: String::new(),
            titel: Some(text(&a["name"]))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| text(&a["title"])),
            kuenstler: Some(text(&a["displayArtist"]))
                .filter(|k| !k.is_empty())
                .unwrap_or_else(|| text(&a["artist"])),
            jahr: positiv(&a["year"]),
            genres: genres(a),
            cover: Some(text(&a["coverArt"])).filter(|c| !c.is_empty()),
            mbid: Some(text(&a["musicBrainzId"])).filter(|c| !c.is_empty()),
            titel_ids: ids(t),
            id: id.into(),
        });
    }
    // Alben, die die Liste nicht kennt, aus den Titeln ergänzen.
    let mut rest: Vec<_> = je_album.into_iter().collect();
    rest.sort_by_key(|r| r.0);
    for (id, t) in rest {
        aus.push(Album {
            zusatz: String::new(),
            id: id.into(),
            titel: t[0].album.clone(),
            kuenstler: t[0].kuenstler.clone(),
            jahr: t[0].jahr,
            genres: t[0].genres.clone(),
            cover: None,
            mbid: None,
            titel_ids: ids(t),
        });
    }
    aus
}

fn zeilen_aus_struktur(a: &Value) -> Option<Liedtext> {
    let liste = feld(&a["lyricsList"]["structuredLyrics"]);
    let bestes = liste
        .iter()
        .find(|l| l["synced"].as_bool() == Some(true))
        .or_else(|| liste.first())?;
    let versatz = zahl(&bestes["offset"]).unwrap_or(0.0);
    let synced = bestes["synced"].as_bool() == Some(true);
    let zeilen: Vec<Zeile> = feld(&bestes["line"])
        .iter()
        .map(|z| Zeile {
            ab: zahl(&z["start"])
                .filter(|_| synced)
                .map(|s| ((s - versatz) / 1000.0).max(0.0)),
            text: text(&z["value"]).trim().to_owned(),
        })
        .collect();
    zeilen.iter().any(|z| !z.text.is_empty()).then(|| Liedtext {
        zeilen,
        herkunft: "Navidrome".into(),
        instrumental: false,
    })
}

impl Musikquelle for Navidrome {
    fn art(&self) -> QuellenArt {
        ART
    }

    fn pruefen(&self) -> Result<ServerInfo, Fehler> {
        let a = self.ruf("ping", &[])?;
        let name = match text(&a["type"]).as_str() {
            "navidrome" => "Navidrome".to_owned(),
            "" => "Subsonic".to_owned(),
            anderes => anderes.to_owned(),
        };
        let version = Some(text(&a["serverVersion"]))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| text(&a["version"]));
        Ok(ServerInfo { name, version })
    }

    fn alles_laden(&self, weiter: &dyn Fn(Fortschritt) -> bool) -> Result<Lieferung, Fehler> {
        let ordner = self.musikordner()?;
        let auswahl = self
            .auswahl
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let gewaehlt = auslese::gewaehlt(&ordner, auswahl.as_deref());
        // Alles gewählt (oder keine Ordner bekannt): in einem Durchgang ohne Filter.
        let teile: Vec<Option<String>> = if gewaehlt.len() == ordner.len() {
            vec![None]
        } else {
            gewaehlt.into_iter().map(Some).collect()
        };
        let (mut liste, mut titel) = (Vec::new(), Vec::new());
        let mut gesehen = HashSet::new();
        let mut alben_gesehen = HashSet::new();
        for teil in &teile {
            let davor = titel.len();
            let neu = self.ordner_laden(teil.as_deref(), &|f| {
                weiter(Fortschritt {
                    fertig: davor + f.fertig,
                    gesamt: davor + f.gesamt,
                })
            })?;
            titel.extend(neu.1.into_iter().filter(|t| gesehen.insert(t.id.clone())));
            liste.extend(
                neu.0
                    .into_iter()
                    .filter(|a| alben_gesehen.insert(text(&a["id"]))),
            );
        }
        let mut l = Lieferung {
            alben: alben(&liste, &titel),
            playlists: self.playlists()?,
            titel,
        };
        auslese::aussortieren(&mut l);
        Ok(l)
    }

    fn bibliotheken(&self) -> Result<Vec<Bibliothek>, Fehler> {
        self.musikordner()?
            .into_iter()
            .map(|(id, name)| {
                let anzahl = self
                    .albenliste(Some(&id))?
                    .iter()
                    .filter_map(|a| positiv::<usize>(&a["songCount"]))
                    .sum();
                Ok(auslese::bibliothek(id, name, anzahl))
            })
            .collect()
    }

    fn bibliotheken_waehlen(&self, auswahl: Option<&[String]>) {
        *self
            .auswahl
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = auswahl.map(<[String]>::to_vec);
    }

    fn stromformat(&self, titel: &Titel) -> String {
        if auslese::abspielbar(&titel.format) {
            titel.format.clone()
        } else {
            "mp3".into()
        }
    }

    fn oeffnen(&self, titel: &Titel) -> Result<Box<dyn Tonstrom>, Fehler> {
        let id = roh(ART, &titel.id);
        let format = self.stromformat(titel);
        let umwandeln = format != titel.format;
        let url = if umwandeln {
            self.url(
                "stream",
                &[("id", id), ("format", "mp3"), ("maxBitRate", "320")],
            )
        } else {
            self.url("stream", &[("id", id), ("format", "raw")])
        };
        let schluessel = Stromschluessel {
            // Mit Server-Kennung: gleiche Ids anderer Server sind andere Dateien.
            quelle: &format!(
                "{}:{}",
                ART.vorsilbe(),
                netz::md5_hex(self.basis.as_bytes())
            ),
            id,
            format: &format,
        };
        Ok(Box::new(if umwandeln {
            Netzstrom::oeffnen_ohne_bereiche(&self.lager, schluessel, url, Vec::new())?
        } else {
            Netzstrom::oeffnen(&self.lager, schluessel, url, Vec::new())?
        }))
    }

    /// Immer in Originalgröße: nur so lässt sich der Platzhalter sicher erkennen.
    fn cover(&self, album: &Album, _kante: u32) -> Result<Option<Vec<u8>>, Fehler> {
        let Some(cover) = &album.cover else {
            return Ok(None);
        };
        let Some(bild) = self.bild(cover)? else {
            return Ok(None);
        };
        // Ohne Id liefert Navidrome genau das Ersatzbild, andere Server einen Fehler.
        if self.platzhalter.get().is_none() {
            let ersatz = match self.bild("") {
                // Nicht merken: sonst gälte das Ersatzbild später als Cover.
                Err(e @ Fehler::NichtErreichbar(_)) => return Err(e),
                r => r.ok().flatten().map(|b| netz::md5_hex(&b)),
            };
            let _ = self.platzhalter.set(ersatz);
        }
        let ersatz = self.platzhalter.get().and_then(Option::as_ref);
        Ok((ersatz != Some(&netz::md5_hex(&bild))).then_some(bild))
    }

    fn liedtext(&self, titel: &Titel) -> Result<Option<Liedtext>, Fehler> {
        let id = roh(ART, &titel.id);
        match self.ruf("getLyricsBySongId", &[("id", id)]) {
            Ok(a) => {
                if let Some(l) = zeilen_aus_struktur(&a) {
                    return Ok(Some(l));
                }
            }
            Err(e @ (Fehler::NichtErreichbar(_) | Fehler::Abgelehnt)) => return Err(e),
            // Ältere Server kennen den Aufruf nicht.
            Err(_) => {}
        }
        let a = match self.ruf(
            "getLyrics",
            &[("artist", &titel.kuenstler), ("title", &titel.titel)],
        ) {
            Err(Fehler::NichtGefunden) => return Ok(None),
            r => r?,
        };
        let zeilen = crate::lrc_lesen(a["lyrics"]["value"].as_str().unwrap_or_default());
        Ok((!zeilen.is_empty()).then(|| Liedtext {
            zeilen,
            herkunft: "Navidrome".into(),
            instrumental: false,
        }))
    }

    fn melden(&self, titel: &Titel, meldung: Meldung) -> Result<(), Fehler> {
        let fertig = match meldung {
            Meldung::Begonnen => "false",
            Meldung::Gehoert => "true",
            Meldung::Beendet { .. } => return Ok(()),
        };
        self.ruf(
            "scrobble",
            &[("id", roh(ART, &titel.id)), ("submission", fertig)],
        )?;
        Ok(())
    }

    fn favorit(&self, titel: &Titel, an: bool) -> Result<(), Fehler> {
        let methode = if an { "star" } else { "unstar" };
        self.ruf(methode, &[("id", roh(ART, &titel.id))])?;
        Ok(())
    }
}

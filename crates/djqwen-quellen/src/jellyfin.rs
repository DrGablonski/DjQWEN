//! Jellyfin über die REST-API. Das Token steht immer im Kopf, nie in der URL.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use djqwen_modell::{
    Album, Bibliothek, Fehler, Fortschritt, Geheimnis, Kennung, Liedtext, Lieferung, Meldung,
    Musikquelle, Playlist, QuellenArt, ServerInfo, Titel, Tonstrom, Zeile,
};
use serde_json::{Value, json};

use crate::auslese;
use crate::netz::{self, feld, roh, text, zahl};
use crate::strom::{Netzstrom, Stromlager, Stromschluessel};

const ART: QuellenArt = QuellenArt::Jellyfin;
const SEITE: usize = 1000;
const TICKS: f64 = 10_000_000.0;

#[derive(Clone, Default)]
struct Sitzung {
    token: String,
    benutzer_id: String,
}

pub struct Jellyfin {
    basis: String,
    benutzer: String,
    geheimnis: Geheimnis,
    geraet: String,
    sitzung: Mutex<Sitzung>,
    /// PlaySessionId je laufendem Titel.
    wiedergaben: Mutex<HashMap<String, String>>,
    /// Gewählte Bibliotheken.
    auswahl: Mutex<Option<Vec<String>>>,
    agent: ureq::Agent,
    lager: Stromlager,
}

impl fmt::Debug for Jellyfin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Jellyfin")
            .field("basis", &self.basis)
            .field("benutzer", &self.benutzer)
            .finish_non_exhaustive()
    }
}

/// Bleibt je Rechner gleich, damit Jellyfin nicht bei jedem Start ein neues
/// Gerät führt und zwei Rechner sich nicht gegenseitig abmelden.
fn geraetekennung(cache: &Path) -> String {
    let datei = cache.join("geraet-id");
    if let Ok(s) = fs::read_to_string(&datei) {
        let s = s.trim();
        if !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric()) {
            return s.to_owned();
        }
    }
    let neu = netz::zufall();
    let _ = fs::create_dir_all(cache);
    let _ = fs::write(&datei, &neu);
    neu
}

impl Jellyfin {
    /// `basis` ist die vollständige Adresse. `Geheimnis::Schluessel` darf ein
    /// Sitzungstoken oder ein API-Schlüssel sein.
    pub fn neu(
        basis: &str,
        benutzer: &str,
        geheimnis: Geheimnis,
        cache: &Path,
        lager: Stromlager,
    ) -> Result<Self, Fehler> {
        let token = match &geheimnis {
            Geheimnis::Keins => return Err(Fehler::Abgelehnt),
            Geheimnis::Schluessel(k) => {
                if k.is_empty() || !k.chars().all(|c| c.is_ascii_graphic() && c != '"') {
                    return Err(Fehler::Abgelehnt);
                }
                k.clone()
            }
            Geheimnis::Passwort(_) => String::new(),
        };
        Ok(Self {
            basis: basis.trim_end_matches('/').to_owned(),
            benutzer: benutzer.trim().to_owned(),
            geheimnis,
            geraet: geraetekennung(cache),
            sitzung: Mutex::new(Sitzung {
                token,
                benutzer_id: String::new(),
            }),
            wiedergaben: Mutex::default(),
            auswahl: Mutex::default(),
            agent: netz::agent(Some(Duration::from_secs(90))),
            lager,
        })
    }

    /// Das Token nach erfolgreicher Anmeldung; die App legt es statt des
    /// Passworts im Schlüsselbund ab.
    pub fn schluessel(&self) -> Option<Geheimnis> {
        let s = self.sperre().clone();
        (!s.token.is_empty()).then_some(Geheimnis::Schluessel(s.token))
    }

    fn sperre(&self) -> std::sync::MutexGuard<'_, Sitzung> {
        self.sitzung
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn kopf(&self, token: &str) -> String {
        let mut k = format!(
            "MediaBrowser Client=\"DjQwen\", Device=\"Mac\", DeviceId=\"{}\", Version=\"0.2\"",
            self.geraet
        );
        if !token.is_empty() {
            k.push_str(&format!(", Token=\"{token}\""));
        }
        k
    }

    fn senden(
        &self,
        methode: &str,
        pfad: &str,
        token: &str,
        koerper: Option<&Value>,
    ) -> Result<ureq::http::Response<ureq::Body>, Fehler> {
        let url = format!("{}{pfad}", self.basis);
        let kopf = self.kopf(token);
        let r = match (methode, koerper) {
            ("POST", Some(k)) => self
                .agent
                .post(&url)
                .header("Authorization", &kopf)
                .header("Content-Type", "application/json")
                .send(&*k.to_string()),
            ("POST", None) => self
                .agent
                .post(&url)
                .header("Authorization", &kopf)
                .send_empty(),
            ("DELETE", _) => self
                .agent
                .delete(&url)
                .header("Authorization", &kopf)
                .call(),
            _ => self.agent.get(&url).header("Authorization", &kopf).call(),
        };
        netz::pruefe_status(r.map_err(|e| netz::netzfehler(&e))?)
    }

    /// Token und Benutzer-Id, beim ersten Mal vom Server geholt.
    fn sitzung(&self) -> Result<Sitzung, Fehler> {
        let mut s = self.sperre();
        if !s.benutzer_id.is_empty() {
            return Ok(s.clone());
        }
        match &self.geheimnis {
            Geheimnis::Passwort(passwort) => {
                let k = json!({"Username": self.benutzer, "Pw": passwort});
                let a =
                    netz::json(self.senden("POST", "/Users/AuthenticateByName", "", Some(&k))?)?;
                s.token = text(&a["AccessToken"]);
                s.benutzer_id = text(&a["User"]["Id"]);
            }
            _ => s.benutzer_id = self.benutzer_zum_schluessel(&s.token)?,
        }
        if s.token.is_empty() || s.benutzer_id.is_empty() {
            s.benutzer_id.clear();
            return Err(Fehler::Unlesbar(
                "Die Anmeldung beim Server ist unvollständig.".into(),
            ));
        }
        Ok(s.clone())
    }

    fn benutzer_zum_schluessel(&self, token: &str) -> Result<String, Fehler> {
        // Sitzungstokens kennen ihren Benutzer, API-Schlüssel nicht.
        match self
            .senden("GET", "/Users/Me", token, None)
            .and_then(netz::json)
        {
            Ok(a) if !text(&a["Id"]).is_empty() => return Ok(text(&a["Id"])),
            Err(e @ Fehler::NichtErreichbar(_)) => return Err(e),
            _ => {}
        }
        let alle = netz::json(self.senden("GET", "/Users", token, None)?)?;
        let alle = feld(&alle);
        let gewaehlt = if self.benutzer.is_empty() {
            alle.iter()
                .find(|u| u["Policy"]["IsAdministrator"].as_bool() == Some(true))
                .or_else(|| alle.first())
        } else {
            let name = self.benutzer.to_lowercase();
            alle.iter()
                .find(|u| text(&u["Name"]).to_lowercase() == name)
        };
        gewaehlt.map(|u| text(&u["Id"])).ok_or(Fehler::Abgelehnt)
    }

    fn hole(&self, pfad: &str) -> Result<Value, Fehler> {
        let s = self.sitzung()?;
        netz::json(self.senden("GET", pfad, &s.token, None)?)
    }

    /// Alle Seiten einer Abfrage; `weiter` erhält Stand und Gesamtzahl.
    fn seiten(
        &self,
        anfrage: &str,
        weiter: &dyn Fn(usize, usize) -> bool,
    ) -> Result<Vec<Value>, Fehler> {
        let benutzer = netz::kodieren(&self.sitzung()?.benutzer_id);
        let mut alle = Vec::new();
        let mut gesehen = HashSet::new();
        let mut versatz = 0;
        let mut erwartet = 0;
        loop {
            let mut a = self.hole(&format!(
                "/Items?userId={benutzer}&Recursive=true&EnableTotalRecordCount=true\
                 &SortBy=SortName&StartIndex={versatz}&Limit={SEITE}&{anfrage}"
            ))?;
            let gesamt = a["TotalRecordCount"].as_u64().unwrap_or(0) as usize;
            erwartet = erwartet.max(gesamt);
            let Value::Array(seite) = a["Items"].take() else {
                return Err(Fehler::Unlesbar("Die Liste des Servers fehlt.".into()));
            };
            versatz += seite.len();
            let ende = seite.is_empty() || (gesamt > 0 && versatz >= gesamt);
            let vorher = alle.len();
            alle.extend(seite.into_iter().filter(|x| gesehen.insert(text(&x["Id"]))));
            if !weiter(alle.len(), gesamt) {
                return Err(Fehler::Abgebrochen);
            }
            if ende || alle.len() == vorher {
                if netz::fehlen_viele(alle.len(), erwartet) {
                    return Err(Fehler::Unlesbar(
                        "Der Server hat nur einen Teil der Liste geliefert.".into(),
                    ));
                }
                return Ok(alle);
            }
        }
    }

    /// Id und Name aller Musikbibliotheken; leer, wenn der Server keine nennt.
    fn musikordner(&self) -> Result<Vec<(String, String)>, Fehler> {
        let benutzer = netz::kodieren(&self.sitzung()?.benutzer_id);
        let a = match self.hole(&format!("/UserViews?userId={benutzer}")) {
            // Vor Jellyfin 10.9.
            Err(Fehler::NichtGefunden) => match self.hole(&format!("/Users/{benutzer}/Views")) {
                Err(Fehler::NichtGefunden) => return Ok(Vec::new()),
                r => r?,
            },
            r => r?,
        };
        Ok(feld(&a["Items"])
            .iter()
            .filter(|x| {
                x["CollectionType"]
                    .as_str()
                    .is_some_and(|t| t.eq_ignore_ascii_case("music"))
            })
            .map(|x| (text(&x["Id"]), text(&x["Name"])))
            .filter(|(id, _)| !id.is_empty())
            .collect())
    }

    /// Titel und Alben der gewählten Bibliotheken, ohne Doppelte.
    fn roh_laden(
        &self,
        weiter: &dyn Fn(Fortschritt) -> bool,
    ) -> Result<(Vec<Value>, Vec<Value>), Fehler> {
        let ordner = self.musikordner()?;
        let eltern: Vec<String> = if ordner.is_empty() {
            vec![String::new()]
        } else {
            let auswahl = self
                .auswahl
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            auslese::gewaehlt(&ordner, auswahl.as_deref())
                .iter()
                .map(|id| format!("&ParentId={}", netz::kodieren(id)))
                .collect()
        };
        let (mut titel, mut alben) = (Vec::new(), Vec::new());
        let mut gesehen = HashSet::new();
        let mut davor = 0;
        for e in &eltern {
            let seite = self.seiten(
                &format!("IncludeItemTypes=Audio&Fields=Genres{e}"),
                &|fertig, gesamt| {
                    weiter(Fortschritt {
                        fertig: davor + fertig,
                        gesamt: davor + gesamt,
                    })
                },
            )?;
            davor += seite.len();
            titel.extend(seite.into_iter().filter(|x| gesehen.insert(text(&x["Id"]))));
        }
        let noch = || {
            weiter(Fortschritt {
                fertig: davor,
                gesamt: davor,
            })
        };
        for e in &eltern {
            let seite = self.seiten(
                &format!("IncludeItemTypes=MusicAlbum&Fields=Genres,ProviderIds{e}"),
                &|_, _| noch(),
            )?;
            alben.extend(seite.into_iter().filter(|x| gesehen.insert(text(&x["Id"]))));
        }
        Ok((titel, alben))
    }

    fn playlists(&self) -> Result<Vec<Playlist>, Fehler> {
        let benutzer = netz::kodieren(&self.sitzung()?.benutzer_id);
        let mut aus = Vec::new();
        for p in self.seiten("IncludeItemTypes=Playlist", &|_, _| true)? {
            let id = text(&p["Id"]);
            match self.hole(&format!(
                "/Playlists/{}/Items?userId={benutzer}",
                netz::kodieren(&id)
            )) {
                Ok(a) => {
                    let titel_ids: Vec<Kennung> = feld(&a["Items"])
                        .iter()
                        .filter(|x| x["Type"].as_str().is_none_or(|t| t == "Audio"))
                        .map(|x| Kennung::from(text(&x["Id"])))
                        .collect();
                    // Video-Playlists gehören nicht in die Musik-App.
                    if !titel_ids.is_empty() || p["MediaType"].as_str() == Some("Audio") {
                        aus.push(Playlist {
                            id: id.into(),
                            name: text(&p["Name"]),
                            titel_ids,
                        });
                    }
                }
                Err(e @ Fehler::NichtErreichbar(_)) => return Err(e),
                Err(_) => {}
            }
        }
        Ok(aus)
    }

    fn wiedergabe(&self, id: &str, position: f64, pfad: &str, neu: bool) -> Result<(), Fehler> {
        let sitzung_id = {
            let mut w = self
                .wiedergaben
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if neu {
                let s = netz::zufall();
                w.insert(id.to_owned(), s.clone());
                s
            } else {
                w.remove(id).unwrap_or_else(netz::zufall)
            }
        };
        let k = json!({
            "ItemId": id,
            "PlaySessionId": sitzung_id,
            "PositionTicks": (position.max(0.0) * TICKS) as u64,
            "CanSeek": true,
            "IsPaused": false,
            "PlayMethod": "DirectPlay",
        });
        let s = self.sitzung()?;
        self.senden("POST", pfad, &s.token, Some(&k))?;
        Ok(())
    }
}

fn genres(x: &Value) -> Vec<String> {
    feld(&x["Genres"])
        .iter()
        .map(text)
        .filter(|g| !g.is_empty())
        .collect()
}

fn positiv<T: TryFrom<u64>>(v: &Value) -> Option<T> {
    let z = zahl(v).filter(|z| *z >= 1.0)?;
    T::try_from(z as u64).ok()
}

fn kuenstler(x: &Value) -> String {
    let alle: Vec<String> = feld(&x["Artists"])
        .iter()
        .map(text)
        .filter(|a| !a.is_empty())
        .collect();
    if alle.is_empty() {
        text(&x["AlbumArtist"])
    } else {
        alle.join(", ")
    }
}

/// Jellyfin nennt bei MP4 alle Namen des Containers.
fn format(container: &str) -> String {
    let c = container.to_ascii_lowercase();
    if c.split(',').any(|t| t == "m4a" || t == "mp4") {
        "m4a".into()
    } else {
        c.split(',').next().unwrap_or_default().to_owned()
    }
}

fn titel(x: &Value) -> Option<Titel> {
    let id = text(&x["Id"]);
    if id.is_empty() {
        return None;
    }
    let gain = zahl(&x["NormalizationGain"]).or_else(|| {
        feld(&x["MediaSources"])
            .iter()
            .find_map(|m| zahl(&m["ReplayGain"]["TrackGain"]))
    });
    let dauer = zahl(&x["RunTimeTicks"]).map_or(0.0, |t| (t / TICKS).max(0.0));
    let format = format(&text(&x["Container"]));
    // Weder Format noch Länge: die Datei fehlt oder ist kaputt.
    if format.is_empty() && dauer <= 0.0 {
        return None;
    }
    Some(Titel {
        id: id.into(),
        titel: text(&x["Name"]),
        kuenstler: kuenstler(x),
        album: text(&x["Album"]),
        album_id: Some(text(&x["AlbumId"]))
            .filter(|a| !a.is_empty())
            .map(Into::into),
        nummer: positiv(&x["IndexNumber"]),
        scheibe: positiv(&x["ParentIndexNumber"]),
        jahr: positiv(&x["ProductionYear"]),
        genres: genres(x),
        dauer,
        format,
        favorit: x["UserData"]["IsFavorite"].as_bool() == Some(true),
        gespielt: positiv(&x["UserData"]["PlayCount"]).unwrap_or(0),
        bpm: None,
        lufs: gain.and_then(netz::lufs_aus_gain),
    })
}

fn hat_bild(x: &Value) -> bool {
    x["ImageTags"]["Primary"].is_string()
}

fn alben(roh_alben: &[Value], roh_titel: &[Value], titel: &[Titel]) -> Vec<Album> {
    let mut je_album: HashMap<&str, Vec<&Titel>> = HashMap::new();
    for t in titel {
        if let Some(a) = &t.album_id {
            je_album.entry(a).or_default().push(t);
        }
    }
    // Ersatz, wenn nur die Titel ein Bild haben.
    let mut titelbild: HashMap<String, String> = HashMap::new();
    for x in roh_titel.iter().filter(|x| hat_bild(x)) {
        titelbild
            .entry(text(&x["AlbumId"]))
            .or_insert_with(|| text(&x["Id"]));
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
    let mut aus = Vec::new();
    for a in roh_alben {
        let id = text(&a["Id"]);
        let Some(t) = je_album.remove(id.as_str()) else {
            continue;
        };
        aus.push(Album {
            zusatz: String::new(),
            titel: text(&a["Name"]),
            kuenstler: Some(text(&a["AlbumArtist"]))
                .filter(|k| !k.is_empty())
                .unwrap_or_else(|| kuenstler(a)),
            jahr: positiv(&a["ProductionYear"]),
            genres: genres(a),
            cover: if hat_bild(a) {
                Some(id.clone())
            } else {
                titelbild.get(&id).cloned()
            },
            mbid: Some(text(&a["ProviderIds"]["MusicBrainzAlbum"])).filter(|m| !m.is_empty()),
            titel_ids: ids(t),
            id: id.into(),
        });
    }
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
            cover: titelbild.get(id).cloned(),
            mbid: None,
            titel_ids: ids(t),
        });
    }
    aus
}

impl Musikquelle for Jellyfin {
    fn art(&self) -> QuellenArt {
        ART
    }

    fn pruefen(&self) -> Result<ServerInfo, Fehler> {
        let a = self.hole("/System/Info")?;
        Ok(ServerInfo {
            name: text(&a["ServerName"]),
            version: text(&a["Version"]),
        })
    }

    fn alles_laden(&self, weiter: &dyn Fn(Fortschritt) -> bool) -> Result<Lieferung, Fehler> {
        let (roh_titel, roh_alben) = self.roh_laden(weiter)?;
        let titel: Vec<Titel> = roh_titel.iter().filter_map(titel).collect();
        let mut l = Lieferung {
            alben: alben(&roh_alben, &roh_titel, &titel),
            playlists: self.playlists()?,
            titel,
        };
        auslese::aussortieren(&mut l);
        Ok(l)
    }

    fn bibliotheken(&self) -> Result<Vec<Bibliothek>, Fehler> {
        let benutzer = netz::kodieren(&self.sitzung()?.benutzer_id);
        self.musikordner()?
            .into_iter()
            .map(|(id, name)| {
                let a = self.hole(&format!(
                    "/Items?userId={benutzer}&Recursive=true&IncludeItemTypes=Audio\
                     &EnableTotalRecordCount=true&Limit=0&ParentId={}",
                    netz::kodieren(&id)
                ))?;
                let anzahl = a["TotalRecordCount"].as_u64().unwrap_or(0) as usize;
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
        // Mit gespeichertem Token braucht das Öffnen keine weitere Anfrage, so
        // spielen Titel aus dem Cache auch ohne Netz.
        let mut token = self.sperre().token.clone();
        if token.is_empty() {
            token = self.sitzung()?.token;
        }
        let format = self.stromformat(titel);
        let umwandeln = format != titel.format;
        let url = if umwandeln {
            format!(
                "{}/Audio/{id}/stream.mp3?audioCodec=mp3&audioBitRate=320000\
                 &mediaSourceId={id}&deviceId={}&playSessionId={}",
                self.basis,
                self.geraet,
                netz::zufall(),
                id = netz::kodieren(id)
            )
        } else {
            format!(
                "{}/Audio/{}/stream?static=true",
                self.basis,
                netz::kodieren(id)
            )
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
        let koepfe = vec![("Authorization", self.kopf(&token))];
        Ok(Box::new(if umwandeln {
            Netzstrom::oeffnen_ohne_bereiche(&self.lager, schluessel, url, koepfe)?
        } else {
            Netzstrom::oeffnen(&self.lager, schluessel, url, koepfe)?
        }))
    }

    fn cover(&self, album: &Album, kante: u32) -> Result<Option<Vec<u8>>, Fehler> {
        let Some(cover) = &album.cover else {
            return Ok(None);
        };
        let s = self.sitzung()?;
        let pfad = format!(
            "/Items/{}/Images/Primary?maxWidth={kante}&maxHeight={kante}&quality=90",
            netz::kodieren(cover)
        );
        match self.senden("GET", &pfad, &s.token, None) {
            Ok(r) => netz::bytes(r, 20 * 1024 * 1024).map(Some),
            Err(Fehler::NichtGefunden) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn liedtext(&self, titel: &Titel) -> Result<Option<Liedtext>, Fehler> {
        let pfad = format!("/Audio/{}/Lyrics", netz::kodieren(roh(ART, &titel.id)));
        let a = match self.hole(&pfad) {
            Err(Fehler::NichtGefunden) => return Ok(None),
            r => r?,
        };
        // Positiver Versatz heißt wie bei LRC: die Zeilen kommen früher.
        let versatz = zahl(&a["Metadata"]["Offset"]).unwrap_or(0.0);
        let zeilen: Vec<Zeile> = feld(&a["Lyrics"])
            .iter()
            .map(|z| Zeile {
                ab: zahl(&z["Start"]).map(|s| ((s - versatz) / TICKS).max(0.0)),
                text: text(&z["Text"]).trim().to_owned(),
            })
            .collect();
        Ok(zeilen.iter().any(|z| !z.text.is_empty()).then(|| Liedtext {
            zeilen,
            herkunft: "Jellyfin".into(),
            instrumental: false,
        }))
    }

    fn melden(&self, titel: &Titel, meldung: Meldung) -> Result<(), Fehler> {
        let id = roh(ART, &titel.id);
        match meldung {
            Meldung::Begonnen => self.wiedergabe(id, 0.0, "/Sessions/Playing", true),
            // Jellyfin zählt selbst anhand von Beginn und Ende.
            Meldung::Gehoert => Ok(()),
            Meldung::Beendet { position } => {
                self.wiedergabe(id, position, "/Sessions/Playing/Stopped", false)
            }
        }
    }

    fn favorit(&self, titel: &Titel, an: bool) -> Result<(), Fehler> {
        let s = self.sitzung()?;
        let pfad = format!(
            "/UserFavoriteItems/{}?userId={}",
            netz::kodieren(roh(ART, &titel.id)),
            netz::kodieren(&s.benutzer_id)
        );
        let methode = if an { "POST" } else { "DELETE" };
        self.senden(methode, &pfad, &s.token, None)?;
        Ok(())
    }
}

//! Musikquellen verwalten: verbinden, merken, abgleichen, entfernen. Zugangsdaten
//! liegen nur im [`Tresor`], alles andere in der Mediathek. Alle Aufrufe blockieren und
//! gehören in den Hintergrund.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use djqwen_modell::{
    Bibliothek, Fehler, Fortschritt, Geheimnis, Kennung, Musikquelle, QuellenArt, Titel, Tonstrom,
    Zugang,
};
use djqwen_quellen::{
    Coverlager, Liedtextlager, Mediathek, adresse_finden, anmelden, art_erkennen, jellyfin_kennung,
    ohne_pruefung,
};
use serde::{Deserialize, Serialize};

use super::katalog::Katalog;
use super::nurlesen::NurLesen;
use super::tonwerk::Oeffner;
use super::vorgaben::Vorgaben;

/// Konto des KI-Schlüssels im Tresor.
pub const KONTO_KI: &str = "ki";

/// Ablage für Passwörter und Schlüssel (am Mac der Schlüsselbund). Fehlertexte enthalten
/// nie den Wert.
pub trait Tresor: Send + Sync {
    fn holen(&self, konto: &str) -> Result<Option<String>, String>;
    fn ablegen(&self, konto: &str, wert: &str) -> Result<(), String>;
    fn entfernen(&self, konto: &str) -> Result<(), String>;
}

/// Nur im Speicher: für Tests und Selbsttest.
#[derive(Default)]
pub struct Zettel(Mutex<HashMap<String, String>>);

impl Tresor for Zettel {
    fn holen(&self, konto: &str) -> Result<Option<String>, String> {
        Ok(sperren(&self.0).get(konto).cloned())
    }

    fn ablegen(&self, konto: &str, wert: &str) -> Result<(), String> {
        sperren(&self.0).insert(konto.into(), wert.into());
        Ok(())
    }

    fn entfernen(&self, konto: &str) -> Result<(), String> {
        sperren(&self.0).remove(konto);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Geheimnisart {
    #[default]
    Keins,
    Passwort,
    Schluessel,
}

/// Was über eine verbundene Quelle gespeichert wird.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quelleneintrag {
    pub art: QuellenArt,
    pub adresse: String,
    #[serde(default)]
    pub benutzer: String,
    #[serde(default)]
    pub geheimnis: Geheimnisart,
    /// Zweite Adresse im Heimnetz.
    #[serde(default)]
    pub zuhause: String,
    /// Öffentliche Kennung des Jellyfin-Servers; leer, solange unbekannt.
    #[serde(default)]
    pub server: String,
    /// Letzter erfolgreicher Abgleich in Unix-Sekunden; 0 = nie.
    #[serde(default)]
    pub letzter: u64,
    /// Fehler des letzten Versuchs.
    #[serde(default)]
    pub fehler: String,
}

impl Quelleneintrag {
    fn konto(&self) -> String {
        format!("{}|{}|{}", self.art.vorsilbe(), self.adresse, self.benutzer)
    }
}

fn sperren<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn jetzt() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

const QUELLEN: &str = "quellen";
const VORGABEN: &str = "vorgaben";
const NEUE: &str = "alben_neu";
/// So viele neue Alben werden höchstens gemerkt.
const NEUE_HOECHSTENS: usize = 60;

/// Welche Alben schon da waren und welche seither dazukamen.
#[derive(Default, Serialize, Deserialize)]
struct Neues {
    bekannt: std::collections::HashSet<String>,
    /// Neuestes zuerst.
    neu: Vec<String>,
}

pub struct Anschluss {
    pub mediathek: Arc<Mediathek>,
    pub tresor: Arc<dyn Tresor>,
    pub covers: Coverlager,
    pub texte: Liedtextlager,
    cache: PathBuf,
    offen: Mutex<HashMap<QuellenArt, Arc<dyn Musikquelle>>>,
    /// Lesen und Zurückschreiben der Quellenliste gehören zusammen.
    liste: Mutex<()>,
    /// Dem Server wird nichts geschrieben.
    nur_lesen: bool,
}

impl Anschluss {
    pub fn oeffnen(daten: &Path, cache: &Path, tresor: Arc<dyn Tresor>) -> Result<Self, Fehler> {
        let mediathek = Arc::new(Mediathek::oeffnen(&daten.join("mediathek.db"))?);
        let a = Self {
            covers: Coverlager::neu(&cache.join("cover")),
            texte: Liedtextlager::neu(mediathek.clone()),
            mediathek,
            tresor,
            cache: cache.to_owned(),
            offen: Mutex::default(),
            liste: Mutex::default(),
            nur_lesen: false,
        };
        a.netzsuche(a.vorgaben().netzsuche);
        Ok(a)
    }

    /// Ab jetzt weder Gehörtes noch Favoriten an den Server geben.
    pub fn nur_lesend(mut self) -> Self {
        self.nur_lesen = true;
        self
    }

    pub fn nur_lesen(&self) -> bool {
        self.nur_lesen
    }

    fn merken_offen(&self, art: QuellenArt, q: Arc<dyn Musikquelle>) -> Arc<dyn Musikquelle> {
        let q: Arc<dyn Musikquelle> = if self.nur_lesen {
            Arc::new(NurLesen(q))
        } else {
            q
        };
        sperren(&self.offen).insert(art, q.clone());
        q
    }

    /// Ordner des Zwischenspeichers.
    pub fn cache(&self) -> &Path {
        &self.cache
    }

    pub fn netzsuche(&self, an: bool) {
        self.covers.netz_erlauben(an);
        self.texte.netz_erlauben(an);
    }

    pub fn vorgaben(&self) -> Vorgaben {
        Vorgaben::aus_json(self.mediathek.einstellung(VORGABEN).as_deref())
    }

    pub fn vorgaben_speichern(&self, v: &Vorgaben) -> Result<(), Fehler> {
        self.netzsuche(v.netzsuche);
        self.mediathek.einstellung_setzen(VORGABEN, &v.json())
    }

    pub fn eintraege(&self) -> Vec<Quelleneintrag> {
        self.mediathek
            .einstellung(QUELLEN)
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn eintraege_aendern(&self, f: impl FnOnce(&mut Vec<Quelleneintrag>)) -> Result<(), Fehler> {
        let _sperre = sperren(&self.liste);
        let mut liste = self.eintraege();
        f(&mut liste);
        let text = serde_json::to_string(&liste)
            .map_err(|_| Fehler::Unlesbar("Die Quellen lassen sich nicht speichern.".into()))?;
        self.mediathek.einstellung_setzen(QUELLEN, &text)
    }

    pub fn quelle(&self, art: QuellenArt) -> Option<Arc<dyn Musikquelle>> {
        sperren(&self.offen).get(&art).cloned()
    }

    /// Die Quelle aus dem Gespeicherten wieder anlegen, ohne Netzzugriff.
    pub fn wiederherstellen(&self, art: QuellenArt) -> Result<Arc<dyn Musikquelle>, Fehler> {
        if let Some(q) = self.quelle(art) {
            return Ok(q);
        }
        let e = self.eintrag(art)?;
        self.anlegen(&e, &e.adresse)
    }

    fn eintrag(&self, art: QuellenArt) -> Result<Quelleneintrag, Fehler> {
        self.eintraege()
            .into_iter()
            .find(|e| e.art == art)
            .ok_or(Fehler::NichtGefunden)
    }

    fn zugang(&self, e: &Quelleneintrag, adresse: &str) -> Result<Zugang, Fehler> {
        let geheimnis = match e.geheimnis {
            Geheimnisart::Keins => Geheimnis::Keins,
            art => {
                let wert = self
                    .tresor
                    .holen(&e.konto())
                    .map_err(Fehler::Unlesbar)?
                    .ok_or(Fehler::Abgelehnt)?;
                if art == Geheimnisart::Passwort {
                    Geheimnis::Passwort(wert)
                } else {
                    Geheimnis::Schluessel(wert)
                }
            }
        };
        Ok(Zugang {
            art: e.art,
            adresse: adresse.into(),
            benutzer: e.benutzer.clone(),
            geheimnis,
        })
    }

    /// Die Quelle unter dieser Adresse anlegen und für alle weiteren Zugriffe merken.
    fn anlegen(&self, e: &Quelleneintrag, adresse: &str) -> Result<Arc<dyn Musikquelle>, Fehler> {
        let q = ohne_pruefung(&self.zugang(e, adresse)?, &self.cache)?;
        Ok(self.merken_offen(e.art, q))
    }

    /// Die Kennung des Jellyfin-Servers unter der gewöhnlichen Adresse, einmal gemerkt.
    fn kennung(&self, e: &Quelleneintrag) -> Option<String> {
        if !e.server.is_empty() {
            return Some(e.server.clone());
        }
        let (_, id) = jellyfin_kennung(&e.adresse).ok()?;
        let art = e.art;
        let merken = id.clone();
        // Ohne Speichern wird beim nächsten Mal wieder gefragt.
        let _ = self.eintraege_aendern(|l| {
            if let Some(e) = l.iter_mut().find(|e| e.art == art) {
                e.server = merken;
            }
        });
        Some(id)
    }

    /// Welche Adresse gilt. An die zweite Adresse gehen Anmeldedaten nur, wenn dort
    /// nachweislich derselbe Server steht. Navidrome hat keine Kennung: dort gilt die vom
    /// Nutzer eingetragene Heimadresse nur, wenn die gewöhnliche nicht antwortet.
    fn adresse_waehlen(&self, art: QuellenArt) -> Result<String, Fehler> {
        let e = self.eintrag(art)?;
        if e.zuhause.is_empty() {
            return Ok(e.adresse);
        }
        let daheim = match art {
            QuellenArt::Jellyfin => self
                .kennung(&e)
                .is_some_and(|id| jellyfin_kennung(&e.zuhause).is_ok_and(|(_, dort)| dort == id)),
            _ => {
                art_erkennen(&e.adresse).is_err()
                    && art_erkennen(&e.zuhause).is_ok_and(|a| a == art)
            }
        };
        let adresse = if daheim { &e.zuhause } else { &e.adresse };
        self.anlegen(&e, adresse)?;
        Ok(adresse.clone())
    }

    /// Nach einer Störung die Adresse neu wählen und die Quelle frisch anlegen.
    pub fn neu_verbinden(&self, art: QuellenArt) -> Result<(), Fehler> {
        sperren(&self.offen).remove(&art);
        self.adresse_waehlen(art)?;
        self.wiederherstellen(art).map(|_| ())
    }

    /// Eine Störung am Eintrag festhalten; die Einstellungen zeigen sie an.
    pub fn vermerken(&self, art: QuellenArt, fehler: String) {
        // Lässt sich nicht einmal das speichern, bleibt es beim alten Stand.
        let _ = self.eintraege_aendern(|l| {
            if let Some(e) = l.iter_mut().find(|e| e.art == art) {
                e.fehler = fehler;
            }
        });
    }

    /// Die Adresse zu Hause prüfen und merken; leer entfernt sie.
    pub fn zuhause_setzen(&self, art: QuellenArt, eingabe: &str) -> Result<(), Fehler> {
        let e = self.eintrag(art)?;
        let adresse = if eingabe.trim().is_empty() {
            String::new()
        } else {
            if art_erkennen(eingabe)? != art {
                return Err(Fehler::Unlesbar(format!(
                    "Unter dieser Adresse läuft kein {}.",
                    art.name()
                )));
            }
            match art {
                QuellenArt::Jellyfin => {
                    let id = self.kennung(&e).ok_or(Fehler::Unlesbar(
                        "Dafür muss die Adresse oben einmal erreichbar sein.".into(),
                    ))?;
                    let (basis, dort) = jellyfin_kennung(eingabe)?;
                    if dort != id {
                        return Err(Fehler::Unlesbar(
                            "Unter dieser Adresse läuft ein anderer Server.".into(),
                        ));
                    }
                    // Erst jetzt, beim nachweislich selben Server, anmelden.
                    anmelden(&self.zugang(&e, &basis)?, &self.cache)?
                        .zugang
                        .adresse
                }
                // Ohne Kennung wird hier nichts Geheimes gesendet.
                _ => adresse_finden(eingabe, art)?,
            }
        };
        // Die nächste Anfrage legt die Quelle neu an.
        sperren(&self.offen).remove(&art);
        self.eintraege_aendern(|l| {
            if let Some(e) = l.iter_mut().find(|e| e.art == art) {
                e.zuhause = adresse;
            }
        })
    }

    /// Wählbare Bibliotheken samt geltender Auswahl (ohne eigene: die Vorschläge).
    /// Fragt den Server.
    pub fn bibliotheken(&self, art: QuellenArt) -> Result<(Vec<Bibliothek>, Vec<String>), Fehler> {
        let alle = self.wiederherstellen(art)?.bibliotheken()?;
        let auswahl = self.mediathek.bibliotheken_auswahl(art).unwrap_or_else(|| {
            alle.iter()
                .filter(|b| b.vorschlag)
                .map(|b| b.id.clone())
                .collect()
        });
        Ok((alle, auswahl))
    }

    /// Die Auswahl merken (`None` = Vorschläge); wirkt beim nächsten Abgleich.
    pub fn bibliotheken_waehlen(
        &self,
        art: QuellenArt,
        auswahl: Option<&[String]>,
    ) -> Result<(), Fehler> {
        self.mediathek.bibliotheken_speichern(art, auswahl)
    }

    /// Anmelden und merken. Bei Servern wird die Art an der Adresse erkannt; liefert den
    /// gespeicherten Eintrag. Eine Quelle derselben Art wird ersetzt.
    pub fn verbinden(&self, zugang: &Zugang) -> Result<Quelleneintrag, Fehler> {
        let mut z = zugang.clone();
        if matches!(z.art, QuellenArt::Jellyfin | QuellenArt::Navidrome) {
            z.art = art_erkennen(&z.adresse)?;
            // Navidrome kennt keine Zugangsschlüssel.
            if z.art == QuellenArt::Navidrome && matches!(z.geheimnis, Geheimnis::Schluessel(_)) {
                return Err(Fehler::Unlesbar(
                    "Das ist ein Navidrome-Server. Melde dich mit Benutzername und Passwort an."
                        .into(),
                ));
            }
        }
        let v = anmelden(&z, &self.cache)?;
        let server = match v.zugang.art {
            QuellenArt::Jellyfin => jellyfin_kennung(&v.zugang.adresse)
                .map(|(_, id)| id)
                .unwrap_or_default(),
            _ => String::new(),
        };
        let (geheimnis, wert) = match &v.zugang.geheimnis {
            Geheimnis::Keins => (Geheimnisart::Keins, None),
            Geheimnis::Passwort(w) => (Geheimnisart::Passwort, Some(w)),
            Geheimnis::Schluessel(w) => (Geheimnisart::Schluessel, Some(w)),
        };
        let eintrag = Quelleneintrag {
            art: v.zugang.art,
            adresse: v.zugang.adresse.clone(),
            benutzer: v.zugang.benutzer.clone(),
            geheimnis,
            zuhause: String::new(),
            server,
            letzter: 0,
            fehler: String::new(),
        };
        let alt = self.eintraege().into_iter().find(|e| e.art == eintrag.art);
        // Beim erneuten Anmelden am selben Server bleibt die Adresse zu Hause.
        let eintrag = Quelleneintrag {
            zuhause: alt
                .as_ref()
                .filter(|a| {
                    a.konto() == eintrag.konto()
                        && (a.server.is_empty() || a.server == eintrag.server)
                })
                .map_or_else(String::new, |a| a.zuhause.clone()),
            ..eintrag
        };
        if let Some(wert) = wert {
            self.tresor
                .ablegen(&eintrag.konto(), wert)
                .map_err(Fehler::Unlesbar)?;
        }
        if let Some(alt) = alt.filter(|a| a.konto() != eintrag.konto()) {
            let _ = self.tresor.entfernen(&alt.konto());
            // Ein anderer Server hat andere Bibliotheken.
            if self.mediathek.bibliotheken_auswahl(eintrag.art).is_some() {
                self.bibliotheken_waehlen(eintrag.art, None)?;
            }
        }
        self.eintraege_aendern(|l| {
            l.retain(|e| e.art != eintrag.art);
            l.push(eintrag.clone());
        })?;
        self.merken_offen(eintrag.art, v.quelle);
        Ok(eintrag)
    }

    /// Alles von der Quelle laden. Ein Fehlschlag lässt den bisherigen Bestand stehen
    /// und wird am Eintrag vermerkt.
    pub fn abgleichen(
        &self,
        art: QuellenArt,
        fortschritt: &dyn Fn(Fortschritt) -> bool,
    ) -> Result<(), Fehler> {
        self.abgleich(art, fortschritt, false)
    }

    /// Nach [`Fehler::Verlust`] und nur auf ausdrücklichen Wunsch.
    pub fn abgleichen_trotzdem(
        &self,
        art: QuellenArt,
        fortschritt: &dyn Fn(Fortschritt) -> bool,
    ) -> Result<(), Fehler> {
        self.abgleich(art, fortschritt, true)
    }

    fn abgleich(
        &self,
        art: QuellenArt,
        fortschritt: &dyn Fn(Fortschritt) -> bool,
        trotzdem: bool,
    ) -> Result<(), Fehler> {
        let ergebnis = self
            .adresse_waehlen(art)
            .and_then(|_| self.wiederherstellen(art))
            .and_then(|q| {
                if trotzdem {
                    self.mediathek.abgleichen_trotzdem(&*q, fortschritt)
                } else {
                    self.mediathek.abgleichen(&*q, fortschritt)
                }
            });
        if ergebnis.is_ok() {
            self.neue_merken(art);
        }
        let vermerk = match &ergebnis {
            Ok(()) => String::new(),
            Err(e) => e.to_string(),
        };
        self.eintraege_aendern(|l| {
            if let Some(e) = l.iter_mut().find(|e| e.art == art) {
                if ergebnis.is_ok() {
                    e.letzter = jetzt();
                }
                e.fehler = vermerk;
            }
        })?;
        ergebnis
    }

    fn neues(&self, art: QuellenArt) -> Option<Neues> {
        let text = self
            .mediathek
            .einstellung(&format!("{NEUE}_{}", art.vorsilbe()))?;
        serde_json::from_str(&text).ok()
    }

    /// Alben festhalten, die beim letzten Abgleich noch nicht da waren. Beim ersten
    /// Abgleich einer Quelle ist alles bekannt und nichts „neu“.
    fn neue_merken(&self, art: QuellenArt) {
        let vorsilbe = format!("{}:", art.vorsilbe());
        let jetzt: std::collections::HashSet<String> = self
            .mediathek
            .bestand()
            .alben
            .iter()
            .filter(|a| a.id.starts_with(&vorsilbe))
            .map(|a| a.id.to_string())
            .collect();
        let neues = match self.neues(art) {
            None => Neues {
                bekannt: jetzt,
                neu: Vec::new(),
            },
            Some(alt) => {
                let mut neu: Vec<String> = jetzt.difference(&alt.bekannt).cloned().collect();
                neu.sort();
                neu.extend(alt.neu.into_iter().filter(|a| jetzt.contains(a)));
                neu.truncate(NEUE_HOECHSTENS);
                Neues {
                    bekannt: jetzt,
                    neu,
                }
            }
        };
        if let Ok(text) = serde_json::to_string(&neues) {
            let _ = self
                .mediathek
                .einstellung_setzen(&format!("{NEUE}_{}", art.vorsilbe()), &text);
        }
    }

    /// Neu dazugekommene Alben aller Quellen.
    pub fn neue_alben(&self) -> Vec<Kennung> {
        self.eintraege()
            .iter()
            .filter_map(|e| self.neues(e.art))
            .flat_map(|n| n.neu)
            .map(Kennung::from)
            .collect()
    }

    pub fn entfernen(&self, art: QuellenArt) -> Result<(), Fehler> {
        if let Some(e) = self.eintraege().into_iter().find(|e| e.art == art) {
            let _ = self.tresor.entfernen(&e.konto());
        }
        sperren(&self.offen).remove(&art);
        self.mediathek.quelle_entfernen(art)?;
        self.eintraege_aendern(|l| l.retain(|e| e.art != art))
    }

    /// Bestand samt Analysen (ohne Wellenform), für die Oberfläche aufbereitet.
    pub fn katalog(&self) -> Katalog {
        let analysen = self
            .mediathek
            .analysen(0)
            .into_iter()
            .map(|(k, a)| (k, Arc::new(a)))
            .collect();
        Katalog::neu(self.mediathek.bestand(), analysen)
    }
}

impl Oeffner for Anschluss {
    fn oeffnen(&self, titel: &Titel, erneut: bool) -> Result<(Box<dyn Tonstrom>, String), Fehler> {
        let art = titel.quelle().ok_or(Fehler::NichtGefunden)?;
        if erneut && art != QuellenArt::Ordner {
            // Vielleicht antwortet inzwischen die andere Adresse.
            let _ = self.neu_verbinden(art);
        }
        let quelle = self.wiederherstellen(art)?;
        let format = quelle.stromformat(titel);
        Ok((quelle.oeffnen(titel)?, format))
    }
}

/// Öffnet, sobald die Mediathek da ist: das Tonwerk entsteht schon vor ihr.
#[derive(Default)]
pub struct Zulieferer(pub OnceLock<Arc<Anschluss>>);

impl Oeffner for Zulieferer {
    fn oeffnen(&self, titel: &Titel, erneut: bool) -> Result<(Box<dyn Tonstrom>, String), Fehler> {
        self.0
            .get()
            .ok_or(Fehler::Unlesbar(
                "Die Mediathek ist noch nicht offen.".into(),
            ))?
            .oeffnen(titel, erneut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::time::Duration;

    use djqwen_modell::Meldung;

    use crate::logik::melder::Melder;

    /// Eine Sekunde Stille als WAV.
    fn wav() -> Vec<u8> {
        let daten = vec![0u8; 16_000];
        let mut w = b"RIFF".to_vec();
        w.extend((36 + daten.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(8_000u32.to_le_bytes());
        w.extend(16_000u32.to_le_bytes());
        w.extend(2u16.to_le_bytes());
        w.extend(16u16.to_le_bytes());
        w.extend(b"data");
        w.extend((daten.len() as u32).to_le_bytes());
        w.extend(daten);
        w
    }

    /// Dieselbe Stille, mit einem Albumnamen in den Angaben.
    fn wav_mit_album(album: &str) -> Vec<u8> {
        let mut w = wav();
        let mut name = album.as_bytes().to_vec();
        name.push(0);
        if name.len() % 2 == 1 {
            name.push(0);
        }
        let mut liste = b"LIST".to_vec();
        liste.extend((12 + name.len() as u32).to_le_bytes());
        liste.extend(b"INFOIPRD");
        liste.extend((name.len() as u32).to_le_bytes());
        liste.extend(name);
        // Vor die Tondaten setzen und die Gesamtlänge nachziehen.
        w.splice(36..36, liste);
        let laenge = (w.len() as u32 - 8).to_le_bytes();
        w[4..8].copy_from_slice(&laenge);
        w
    }

    #[test]
    fn ordner_verbinden_abgleichen_entfernen() {
        let tmp = tempfile::tempdir().unwrap();
        let musik = tmp.path().join("Musik");
        std::fs::create_dir_all(musik.join("Album")).unwrap();
        std::fs::write(musik.join("Album/01 Eins.wav"), wav()).unwrap();
        std::fs::write(musik.join("Album/02 Zwei.wav"), wav()).unwrap();
        let tresor = Arc::new(Zettel::default());
        let a = Anschluss::oeffnen(&tmp.path().join("daten"), &tmp.path().join("cache"), tresor)
            .unwrap();
        assert!(a.eintraege().is_empty());
        let z = Zugang {
            art: QuellenArt::Ordner,
            adresse: musik.to_string_lossy().into_owned(),
            benutzer: String::new(),
            geheimnis: Geheimnis::Keins,
        };
        let e = a.verbinden(&z).unwrap();
        assert_eq!(e.geheimnis, Geheimnisart::Keins);
        a.abgleichen(QuellenArt::Ordner, &|_| true).unwrap();
        assert_eq!(a.katalog().anzahl(), 2);
        assert!(a.eintraege()[0].letzter > 0);
        // Ordner weg: der Bestand bleibt, der Fehler steht am Eintrag.
        std::fs::rename(&musik, tmp.path().join("weg")).unwrap();
        assert!(a.abgleichen(QuellenArt::Ordner, &|_| true).is_err());
        assert!(!a.eintraege()[0].fehler.is_empty());
        assert_eq!(a.katalog().anzahl(), 2);
        assert!(a.neue_alben().is_empty());
        std::fs::rename(tmp.path().join("weg"), &musik).unwrap();
        std::fs::create_dir_all(musik.join("Neues")).unwrap();
        std::fs::write(musik.join("Neues/01 Drei.wav"), wav_mit_album("Neues")).unwrap();
        a.abgleichen(QuellenArt::Ordner, &|_| true).unwrap();
        assert_eq!(a.neue_alben().len(), 1);
        a.entfernen(QuellenArt::Ordner).unwrap();
        assert!(a.eintraege().is_empty());
        assert_eq!(a.katalog().anzahl(), 0);
    }

    /// Ein winziger Jellyfin-Server für die Anmeldung.
    fn jellyfin() -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let adresse = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for strom in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut leser = BufReader::new(strom);
                    let mut zeile = String::new();
                    if leser.read_line(&mut zeile).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut laenge = 0;
                    loop {
                        let mut kopf = String::new();
                        if leser.read_line(&mut kopf).unwrap_or(0) == 0 || kopf == "\r\n" {
                            break;
                        }
                        if let Some(w) = kopf.to_ascii_lowercase().strip_prefix("content-length:") {
                            laenge = w.trim().parse().unwrap_or(0);
                        }
                    }
                    let mut koerper = vec![0; laenge];
                    let _ = leser.read_exact(&mut koerper);
                    let (status, antwort) = if zeile.contains("/System/Info") {
                        (200, r#"{"Version":"10.9","ServerName":"Test"}"#)
                    } else if zeile.contains("AuthenticateByName") {
                        if String::from_utf8_lossy(&koerper).contains("richtig") {
                            (200, r#"{"AccessToken":"tok123","User":{"Id":"u1"}}"#)
                        } else {
                            (401, "{}")
                        }
                    } else {
                        (404, "{}")
                    };
                    let _ = write!(
                        leser.get_mut(),
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{antwort}",
                        antwort.len()
                    );
                });
            }
        });
        adresse
    }

    #[test]
    fn bei_jellyfin_bleibt_nur_das_token_und_nur_im_tresor() {
        let tmp = tempfile::tempdir().unwrap();
        let tresor = Arc::new(Zettel::default());
        let a = Anschluss::oeffnen(tmp.path(), &tmp.path().join("cache"), tresor.clone()).unwrap();
        let adresse = jellyfin();
        let mut z = Zugang {
            // Die Art wird erkannt, auch wenn der andere Knopf gedrückt wurde.
            art: QuellenArt::Navidrome,
            adresse: adresse.clone(),
            benutzer: "ich".into(),
            geheimnis: Geheimnis::Passwort("falsch".into()),
        };
        assert_eq!(a.verbinden(&z), Err(Fehler::Abgelehnt));
        assert!(a.eintraege().is_empty());
        z.geheimnis = Geheimnis::Passwort("richtig".into());
        let e = a.verbinden(&z).unwrap();
        assert_eq!(e.art, QuellenArt::Jellyfin);
        assert_eq!(e.geheimnis, Geheimnisart::Schluessel);
        assert_eq!(tresor.holen(&e.konto()).unwrap().as_deref(), Some("tok123"));
        let alles = std::fs::read(tmp.path().join("mediathek.db")).unwrap();
        let wal = std::fs::read(tmp.path().join("mediathek.db-wal")).unwrap_or_default();
        for datei in [alles, wal] {
            let text = String::from_utf8_lossy(&datei);
            assert!(!text.contains("tok123") && !text.contains("richtig"));
        }
        a.entfernen(QuellenArt::Jellyfin).unwrap();
        assert_eq!(tresor.holen(&e.konto()).unwrap(), None);
    }

    /// Antwortet wie Jellyfin mit dieser Kennung bzw. wie Navidrome und schreibt mit.
    fn server(kennung: Option<&'static str>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let adresse = format!("http://{}", l.local_addr().unwrap());
        let mitschrift = Arc::new(Mutex::new(Vec::new()));
        let merken = mitschrift.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                // Kopf und Körper ganz lesen: bliebe etwas liegen, risse das Schließen
                // die Verbindung ab.
                let mut anfrage = Vec::new();
                let mut stueck = [0u8; 4096];
                loop {
                    let n = s.read(&mut stueck).unwrap_or(0);
                    anfrage.extend_from_slice(&stueck[..n]);
                    let text = String::from_utf8_lossy(&anfrage).to_ascii_lowercase();
                    let Some(kopfende) = text.find("\r\n\r\n") else {
                        if n == 0 {
                            break;
                        }
                        continue;
                    };
                    let soll: usize = text
                        .lines()
                        .find_map(|z| z.strip_prefix("content-length:"))
                        .and_then(|z| z.trim().parse().ok())
                        .unwrap_or(0);
                    if n == 0 || anfrage.len() >= kopfende + 4 + soll {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&anfrage).into_owned();
                let inhalt = match kennung {
                    Some(id) => format!(r#"{{"Version":"10.9","ServerName":"T","Id":"{id}"}}"#),
                    None => r#"{"subsonic-response":{"status":"failed"}}"#.to_owned(),
                };
                sperren(&merken).push(text);
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{inhalt}",
                    inhalt.len()
                );
            }
        });
        (adresse, mitschrift)
    }

    fn eintrag(art: QuellenArt, adresse: &str, zuhause: &str) -> Quelleneintrag {
        Quelleneintrag {
            art,
            adresse: adresse.into(),
            benutzer: "probe".into(),
            geheimnis: Geheimnisart::Schluessel,
            zuhause: zuhause.into(),
            server: String::new(),
            letzter: 0,
            fehler: String::new(),
        }
    }

    fn anschluss(tmp: &Path, e: &Quelleneintrag) -> Anschluss {
        let tresor = Arc::new(Zettel::default());
        tresor.ablegen(&e.konto(), "nur-zum-pruefen").unwrap();
        let a = Anschluss::oeffnen(&tmp.join("daten"), &tmp.join("cache"), tresor).unwrap();
        a.eintraege_aendern(|l| *l = vec![e.clone()]).unwrap();
        a
    }

    fn ohne_geheimnis(mitschrift: &Mutex<Vec<String>>) -> bool {
        sperren(mitschrift)
            .iter()
            .all(|a| !a.contains("nur-zum-pruefen"))
    }

    #[test]
    fn die_adresse_zu_hause_braucht_denselben_jellyfin() {
        let (fern, _) = server(Some("abc"));
        let (daheim, mit_daheim) = server(Some("abc"));
        let (fremd, mit_fremd) = server(Some("xyz"));
        let tmp = tempfile::tempdir().unwrap();
        let e = eintrag(QuellenArt::Jellyfin, &fern, &daheim);
        let a = anschluss(tmp.path(), &e);
        assert_eq!(a.adresse_waehlen(QuellenArt::Jellyfin).unwrap(), daheim);
        assert_eq!(a.eintraege()[0].server, "abc");

        // Unter der Heimadresse steht ein anderer: nicht verwenden, nichts verraten.
        a.eintraege_aendern(|l| l[0].zuhause = fremd.clone())
            .unwrap();
        assert_eq!(a.adresse_waehlen(QuellenArt::Jellyfin).unwrap(), fern);
        assert!(a.zuhause_setzen(QuellenArt::Jellyfin, &fremd).is_err());
        assert!(ohne_geheimnis(&mit_fremd));
        assert!(a.zuhause_setzen(QuellenArt::Jellyfin, &daheim).is_ok());
        assert!(!ohne_geheimnis(&mit_daheim), "erst jetzt wird angemeldet");

        // Niemand antwortet mehr: zurück zur gewöhnlichen Adresse.
        a.eintraege_aendern(|l| l[0].zuhause = "http://127.0.0.1:1".into())
            .unwrap();
        assert_eq!(a.adresse_waehlen(QuellenArt::Jellyfin).unwrap(), fern);
    }

    #[test]
    fn navidrome_nimmt_die_heimadresse_nur_wenn_die_andere_schweigt() {
        let (fern, _) = server(None);
        let (daheim, mit_daheim) = server(None);
        let tmp = tempfile::tempdir().unwrap();
        let mut e = eintrag(QuellenArt::Navidrome, &fern, "");
        e.geheimnis = Geheimnisart::Passwort;
        let a = anschluss(tmp.path(), &e);
        a.zuhause_setzen(QuellenArt::Navidrome, &daheim).unwrap();
        assert!(
            ohne_geheimnis(&mit_daheim),
            "beim Eintragen wird nicht angemeldet"
        );
        assert_eq!(a.adresse_waehlen(QuellenArt::Navidrome).unwrap(), fern);
        e.adresse = "http://127.0.0.1:1".into();
        e.zuhause = daheim.clone();
        a.tresor.ablegen(&e.konto(), "nur-zum-pruefen").unwrap();
        a.eintraege_aendern(|l| *l = vec![e.clone()]).unwrap();
        assert_eq!(a.adresse_waehlen(QuellenArt::Navidrome).unwrap(), daheim);
    }

    /// Spielt Jellyfin oder Navidrome und zählt alles, was etwas verändern würde.
    fn zaehlserver(jellyfin: bool) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let adresse = format!("http://{}", l.local_addr().unwrap());
        let schreibend = Arc::new(Mutex::new(Vec::new()));
        let merken = schreibend.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                // Kopf und Körper ganz lesen: bliebe etwas liegen, risse das Schließen
                // die Verbindung ab.
                let mut anfrage = Vec::new();
                let mut stueck = [0u8; 4096];
                loop {
                    let n = s.read(&mut stueck).unwrap_or(0);
                    anfrage.extend_from_slice(&stueck[..n]);
                    let text = String::from_utf8_lossy(&anfrage).to_ascii_lowercase();
                    let Some(kopfende) = text.find("\r\n\r\n") else {
                        if n == 0 {
                            break;
                        }
                        continue;
                    };
                    let soll: usize = text
                        .lines()
                        .find_map(|z| z.strip_prefix("content-length:"))
                        .and_then(|z| z.trim().parse().ok())
                        .unwrap_or(0);
                    if n == 0 || anfrage.len() >= kopfende + 4 + soll {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&anfrage).into_owned();
                let kopf = text.lines().next().unwrap_or_default().to_owned();
                let anmeldung = kopf.contains("AuthenticateByName");
                if (!kopf.starts_with("GET ") && !anmeldung)
                    || ["scrobble", "/rest/star", "/rest/unstar"]
                        .iter()
                        .any(|w| kopf.contains(w))
                {
                    sperren(&merken).push(kopf.clone());
                }
                let inhalt = if !jellyfin {
                    r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome"}}"#
                } else if anmeldung {
                    r#"{"AccessToken":"tok","User":{"Id":"u1"}}"#
                } else {
                    r#"{"Version":"10.9","ServerName":"T","Id":"abc","Items":[]}"#
                };
                // Ein Jellyfin kennt die Subsonic-Aufrufe nicht.
                let status = if jellyfin && kopf.contains("/rest/") {
                    404
                } else {
                    200
                };
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{inhalt}",
                    inhalt.len()
                );
            }
        });
        (adresse, schreibend)
    }

    #[test]
    fn nur_lesend_schreibt_nichts_an_den_server() {
        for jellyfin in [true, false] {
            let (adresse, schreibend) = zaehlserver(jellyfin);
            let zugang = Zugang {
                art: QuellenArt::Jellyfin,
                adresse,
                benutzer: "ich".into(),
                geheimnis: Geheimnis::Passwort("nur-zum-pruefen".into()),
            };
            // Ohne die Sperre zählt der Server mit: sonst prüfte der Test nichts.
            for nur_lesen in [false, true] {
                let tmp = tempfile::tempdir().unwrap();
                let tresor = Arc::new(Zettel::default());
                let mut a =
                    Anschluss::oeffnen(tmp.path(), &tmp.path().join("cache"), tresor).unwrap();
                if nur_lesen {
                    a = a.nur_lesend();
                }
                let a = Arc::new(a);
                let art = a.verbinden(&zugang).unwrap().art;
                sperren(&schreibend).clear();
                // Frisch angelegt wie nach einem Neustart oder Adresswechsel.
                for neu in [false, true] {
                    if neu {
                        a.neu_verbinden(art).unwrap();
                    }
                    let q = a.wiederherstellen(art).unwrap();
                    let titel = Arc::new(Titel {
                        id: format!("{}:1", art.vorsilbe()).into(),
                        dauer: 100.0,
                        ..Titel::default()
                    });
                    let mut melder = Melder::neu(a.mediathek.clone(), a.clone());
                    for m in [
                        Meldung::Begonnen,
                        Meldung::Gehoert,
                        Meldung::Beendet { position: 50.0 },
                    ] {
                        melder.melden(titel.clone(), m);
                    }
                    melder.beenden(Duration::from_secs(10));
                    q.favorit(&titel, true).unwrap();
                    q.favorit(&titel, false).unwrap();
                }
                let zahl = sperren(&schreibend).len();
                assert_eq!(zahl == 0, nur_lesen, "{:?}", sperren(&schreibend));
            }
        }
    }
}

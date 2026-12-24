//! Alles, was die App zwischen zwei Starts behält, in einer SQLite-Datei.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use djqwen_modell::{
    Album, Analyse, Bestand, Fehler, Fortschritt, Kennung, Liedtext, Lieferung, Musikquelle,
    Playlist, QuellenArt, Titel,
};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use crate::aehnlich::falten;
use crate::netz::fehlen_viele;

/// Vorsilbe der in der App angelegten Playlists (`app:<nummer>`).
pub const EIGENE_VORSILBE: &str = "app:";

const SCHEMA: i64 = 1;

/// Ein Bestand je Quelle als Ganzes: so wird er in einem Rutsch gelesen und ersetzt.
type Gespeichert = (Vec<Titel>, Vec<Album>, Vec<Playlist>);

/// Ausgeblendete Kennung → sichtbare.
type Zwillinge = HashMap<Kennung, Kennung>;

struct Innen {
    db: Connection,
    bestand: Option<Arc<Bestand>>,
    zwillinge: Zwillinge,
}

pub struct Mediathek {
    innen: Mutex<Innen>,
}

fn fehler(_: rusqlite::Error) -> Fehler {
    Fehler::Unlesbar("Die Mediathek konnte nicht gelesen oder gespeichert werden.".into())
}

fn jetzt() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn kaputt(e: &rusqlite::Error) -> bool {
    matches!(
        e.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// `Ok(None)` = Datei beschädigt oder von unbekannter Fassung.
fn anlegen(pfad: &Path) -> rusqlite::Result<Option<Connection>> {
    let db = Connection::open(pfad)?;
    db.busy_timeout(Duration::from_secs(5))?;
    let pruefen = || -> rusqlite::Result<bool> {
        let fassung: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let gut: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        Ok(gut == "ok" && fassung <= SCHEMA)
    };
    match pruefen() {
        Ok(true) => {}
        Ok(false) => return Ok(None),
        Err(e) if kaputt(&e) => return Ok(None),
        Err(e) => return Err(e),
    }
    db.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
    db.execute_batch(&format!(
        "PRAGMA synchronous=NORMAL;
         CREATE TABLE IF NOT EXISTS quellen(art TEXT PRIMARY KEY, daten BLOB NOT NULL, stand INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS folge(nr INTEGER PRIMARY KEY, art TEXT NOT NULL UNIQUE);
         INSERT OR IGNORE INTO folge(art) SELECT art FROM quellen ORDER BY stand, art;
         CREATE TABLE IF NOT EXISTS favoriten(id TEXT PRIMARY KEY, an INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS analysen(id TEXT PRIMARY KEY, fassung INTEGER NOT NULL, daten TEXT NOT NULL, welle BLOB NOT NULL);
         CREATE TABLE IF NOT EXISTS liedtexte(id TEXT PRIMARY KEY, daten TEXT, bis INTEGER);
         CREATE TABLE IF NOT EXISTS verlauf(nr INTEGER PRIMARY KEY, zeit INTEGER NOT NULL, id TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS playlists(nr INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, titel TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS einstellungen(name TEXT PRIMARY KEY, wert TEXT NOT NULL);
         PRAGMA user_version={SCHEMA};"
    ))?;
    Ok(Some(db))
}

fn beiseite(pfad: &Path) -> std::io::Result<()> {
    let mit = |anhang: &str| {
        let mut p = pfad.as_os_str().to_owned();
        p.push(anhang);
        PathBuf::from(p)
    };
    fs::rename(pfad, mit(&format!(".kaputt-{}", jetzt())))?;
    let _ = fs::remove_file(mit("-wal"));
    let _ = fs::remove_file(mit("-shm"));
    Ok(())
}

fn mit_vorsilbe(art: QuellenArt, id: &Kennung) -> Kennung {
    match QuellenArt::zerlegen(id) {
        Some((a, _)) if a == art => id.clone(),
        _ => art.kennung(id),
    }
}

/// Quellen liefern rohe Ids, gespeichert wird mit Vorsilbe.
fn kennzeichnen(art: QuellenArt, mut l: Lieferung) -> Gespeichert {
    let k = |id: &mut Kennung| *id = mit_vorsilbe(art, id);
    for t in &mut l.titel {
        k(&mut t.id);
        if let Some(a) = &mut t.album_id {
            k(a);
        }
    }
    for a in &mut l.alben {
        k(&mut a.id);
        a.titel_ids.iter_mut().for_each(k);
    }
    for p in &mut l.playlists {
        k(&mut p.id);
        p.titel_ids.iter_mut().for_each(k);
    }
    (l.titel, l.alben, l.playlists)
}

fn ids_lesen(s: &str) -> Vec<Kennung> {
    serde_json::from_str::<Vec<String>>(s)
        .unwrap_or_default()
        .into_iter()
        .map(Into::into)
        .collect()
}

fn ids_schreiben(ids: &[Kennung]) -> String {
    let v: Vec<&str> = ids.iter().map(AsRef::as_ref).collect();
    serde_json::to_string(&v).unwrap_or_else(|_| "[]".into())
}

fn nummer(id: &str) -> Result<i64, Fehler> {
    id.strip_prefix(EIGENE_VORSILBE)
        .and_then(|n| n.parse().ok())
        .ok_or(Fehler::NichtGefunden)
}

impl Mediathek {
    /// Öffnet oder erzeugt die Datei. Eine beschädigte wird umbenannt und neu angelegt.
    pub fn oeffnen(pfad: &Path) -> Result<Self, Fehler> {
        if let Some(o) = pfad.parent() {
            let _ = fs::create_dir_all(o);
        }
        let db = match anlegen(pfad) {
            Ok(Some(db)) => db,
            r => {
                if let Err(e) = r
                    && !kaputt(&e)
                {
                    return Err(fehler(e));
                }
                beiseite(pfad).map_err(|_| {
                    Fehler::Unlesbar("Die beschädigte Mediathek lässt sich nicht ersetzen.".into())
                })?;
                anlegen(pfad)
                    .map_err(fehler)?
                    .ok_or(Fehler::Unlesbar("Die Mediathek ist beschädigt.".into()))?
            }
        };
        Ok(Self {
            innen: Mutex::new(Innen {
                db,
                bestand: None,
                zwillinge: Zwillinge::new(),
            }),
        })
    }

    fn sperre(&self) -> MutexGuard<'_, Innen> {
        self.innen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Führt eine Änderung aus und verwirft die Momentaufnahme.
    fn aendern<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, Fehler> {
        let mut i = self.sperre();
        let r = f(&i.db).map_err(fehler);
        i.bestand = None;
        r
    }

    /// Alle Quellen zusammen. Was eine früher hinzugefügte Quelle schon hat
    /// (Künstler, Titel, Album, Länge), erscheint nur einmal.
    pub fn bestand(&self) -> Arc<Bestand> {
        let mut i = self.sperre();
        if let Some(b) = &i.bestand {
            return b.clone();
        }
        match laden(&i.db) {
            Ok((b, zwillinge)) => {
                i.zwillinge = zwillinge;
                let b = Arc::new(b);
                i.bestand = Some(b.clone());
                b
            }
            // Lesefehler nicht merken: beim nächsten Mal neu versuchen.
            Err(_) => Arc::default(),
        }
    }

    /// Die Kennung, unter der ein ausgeblendeter Titel sichtbar ist, sonst `id`.
    pub fn sichtbar(&self, id: &str) -> Kennung {
        self.bestand();
        let i = self.sperre();
        i.zwillinge.get(id).cloned().unwrap_or_else(|| id.into())
    }

    /// Die ausgeblendeten Doppelten eines sichtbaren Titels, etwa um einen
    /// Favoriten auch an ihre Server zu melden.
    pub fn zwillinge(&self, id: &str) -> Vec<Kennung> {
        self.bestand();
        let i = self.sperre();
        i.zwillinge
            .iter()
            .filter(|(_, s)| s.as_ref() == id)
            .map(|(v, _)| v.clone())
            .collect()
    }

    /// Merkt die gewählten Bibliotheken einer Quelle (`None` = Vorschläge);
    /// [`Mediathek::abgleichen`] gibt sie an die Quelle weiter.
    pub fn bibliotheken_speichern(
        &self,
        art: QuellenArt,
        auswahl: Option<&[String]>,
    ) -> Result<(), Fehler> {
        let wert = serde_json::to_string(&auswahl)
            .map_err(|_| Fehler::Unlesbar("Die Auswahl lässt sich nicht speichern.".into()))?;
        self.einstellung_setzen(&auswahlname(art), &wert)
    }

    pub fn bibliotheken_auswahl(&self, art: QuellenArt) -> Option<Vec<String>> {
        serde_json::from_str(&self.einstellung(&auswahlname(art))?).ok()?
    }

    /// Ersetzt den Stand einer Quelle. Schlägt das Laden fehl, bleibt der alte; ebenso,
    /// wenn er dabei (weitgehend) verloren ginge ([`Fehler::Verlust`]).
    pub fn abgleichen(
        &self,
        quelle: &dyn Musikquelle,
        fortschritt: &dyn Fn(Fortschritt) -> bool,
    ) -> Result<(), Fehler> {
        self.abgleich(quelle, fortschritt, false)
    }

    /// Wie [`Mediathek::abgleichen`], übernimmt den neuen Stand aber auch, wenn er leer
    /// oder viel kleiner ist. Nur auf ausdrücklichen Wunsch nach [`Fehler::Verlust`].
    pub fn abgleichen_trotzdem(
        &self,
        quelle: &dyn Musikquelle,
        fortschritt: &dyn Fn(Fortschritt) -> bool,
    ) -> Result<(), Fehler> {
        self.abgleich(quelle, fortschritt, true)
    }

    /// Der Server hat diese Favoriten-Änderung angenommen. Ab dem nächsten Abgleich
    /// gilt für den Titel wieder, was der Server sagt.
    pub fn favorit_bestaetigt(&self, id: &str, an: bool) -> Result<(), Fehler> {
        self.aendern(|db| {
            db.execute(
                "UPDATE favoriten SET an = ?2 + 2 WHERE id = ?1 AND (an & 1) = ?2",
                params![id, i64::from(an)],
            )
        })
        .map(|_| ())
    }

    /// Favoriten-Zeilen einer Quelle: (Kennung, Wert).
    fn favoriten_zeilen(db: &Connection, art: QuellenArt) -> rusqlite::Result<Vec<(String, i64)>> {
        db.prepare("SELECT id, an FROM favoriten WHERE id LIKE ?1")?
            .query_map([format!("{}:%", art.vorsilbe())], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect()
    }

    fn titelzahl(&self, art: QuellenArt) -> usize {
        let i = self.sperre();
        i.db.query_row(
            "SELECT daten FROM quellen WHERE art = ?1",
            [art.vorsilbe()],
            |r| r.get::<_, Vec<u8>>(0),
        )
        .ok()
        .and_then(|d| serde_json::from_slice::<Gespeichert>(&d).ok())
        .map_or(0, |g| g.0.len())
    }

    fn abgleich(
        &self,
        quelle: &dyn Musikquelle,
        fortschritt: &dyn Fn(Fortschritt) -> bool,
        trotzdem: bool,
    ) -> Result<(), Fehler> {
        // Ohne Sperre laden, damit die Oberfläche weiterarbeiten kann.
        let art = quelle.art();
        if self.einstellung(&auswahlname(art)).is_some() {
            quelle.bibliotheken_waehlen(self.bibliotheken_auswahl(art).as_deref());
        }
        // Was schon vor dem Laden bestätigt war, steckt sicher im neuen Stand.
        let bestaetigt: HashSet<(String, i64)> = Self::favoriten_zeilen(&self.sperre().db, art)
            .map_err(fehler)?
            .into_iter()
            .filter(|f| f.1 >= 2)
            .collect();
        let daten = kennzeichnen(art, quelle.alles_laden(fortschritt)?);
        if !trotzdem {
            let (alt, neu) = (self.titelzahl(art), daten.0.len());
            if alt > 0 && neu == 0 {
                return Err(Fehler::Verlust(
                    "Es wurden diesmal gar keine Titel gefunden. Deine bisherige Sammlung \
                     bleibt erhalten. Prüfe, ob der Server läuft oder die Festplatte \
                     angeschlossen ist. Soll die Musik wirklich weg sein, kannst du den \
                     leeren Stand trotzdem übernehmen."
                        .into(),
                ));
            }
            if quelle.teile_fehlten() && fehlen_viele(neu, alt) {
                return Err(Fehler::Verlust(format!(
                    "Ein Teil der Musik ließ sich nicht lesen, {} Titel würden verschwinden. \
                     Deine bisherige Sammlung bleibt erhalten. Prüfe die Festplatte und die \
                     Zugriffsrechte, oder übernimm den neuen Stand trotzdem.",
                    alt - neu
                )));
            }
        }
        let geliefert: HashMap<&str, bool> =
            daten.0.iter().map(|t| (t.id.as_ref(), t.favorit)).collect();
        let bytes = serde_json::to_vec(&daten)
            .map_err(|_| Fehler::Unlesbar("Der Bestand lässt sich nicht speichern.".into()))?;
        self.aendern(|db| {
            let t = db.unchecked_transaction()?;
            t.execute(
                "REPLACE INTO quellen VALUES(?1, ?2, ?3)",
                params![art.vorsilbe(), bytes, jetzt()],
            )?;
            t.execute(
                "INSERT OR IGNORE INTO folge(art) VALUES(?1)",
                [art.vorsilbe()],
            )?;
            // Nur, was der Server bestätigt, braucht den eigenen Merker nicht mehr. Ein
            // während des Ladens gesetzter oder nie zugestellter Favorit bleibt. Ein
            // Ordner kennt selbst keine Favoriten.
            if art != QuellenArt::Ordner {
                for f in Self::favoriten_zeilen(&t, art)? {
                    let an = f.1 & 1 == 1;
                    if geliefert.get(f.0.as_str()) == Some(&an) || bestaetigt.contains(&f) {
                        t.execute("DELETE FROM favoriten WHERE id = ?1", [&f.0])?;
                    }
                }
            }
            t.commit()
        })
    }

    pub fn quelle_entfernen(&self, art: QuellenArt) -> Result<(), Fehler> {
        self.aendern(|db| {
            let t = db.unchecked_transaction()?;
            t.execute("DELETE FROM quellen WHERE art = ?1", [art.vorsilbe()])?;
            t.execute("DELETE FROM folge WHERE art = ?1", [art.vorsilbe()])?;
            t.execute(
                "DELETE FROM einstellungen WHERE name = ?1",
                [auswahlname(art)],
            )?;
            t.commit()
        })
    }

    pub fn favorit_setzen(&self, id: &str, an: bool) -> Result<(), Fehler> {
        let mut ids = self.zwillinge(id);
        ids.push(id.into());
        self.aendern(|db| {
            let t = db.unchecked_transaction()?;
            for id in &ids {
                t.execute(
                    "REPLACE INTO favoriten VALUES(?1, ?2)",
                    params![id.as_ref(), an],
                )?;
            }
            t.commit()
        })
    }

    pub fn analyse(&self, id: &str) -> Option<Analyse> {
        let i = self.sperre();
        let (daten, welle): (String, Vec<u8>) =
            i.db.query_row(
                "SELECT daten, welle FROM analysen WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()?;
        let mut a: Analyse = serde_json::from_str(&daten).ok()?;
        a.welle = welle;
        Some(a)
    }

    pub fn analyse_speichern(&self, id: &str, analyse: &Analyse) -> Result<(), Fehler> {
        let mut a = analyse.clone();
        let welle = std::mem::take(&mut a.welle);
        let daten = serde_json::to_string(&a)
            .map_err(|_| Fehler::Unlesbar("Die Analyse lässt sich nicht speichern.".into()))?;
        let i = self.sperre();
        i.db.execute(
            "REPLACE INTO analysen VALUES(?1, ?2, ?3, ?4)",
            params![id, a.fassung, daten, welle],
        )
        .map(|_| ())
        .map_err(fehler)
    }

    /// Alle Analysen ab dieser Fassung, ohne Wellenform.
    pub fn analysen(&self, fassung: u32) -> HashMap<Kennung, Analyse> {
        let i = self.sperre();
        let lesen = || -> rusqlite::Result<HashMap<Kennung, Analyse>> {
            let mut s =
                i.db.prepare("SELECT id, daten FROM analysen WHERE fassung >= ?1")?;
            let zeilen = s.query_map([fassung], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            Ok(zeilen
                .filter_map(Result::ok)
                .filter_map(|(id, d)| Some((Kennung::from(id), serde_json::from_str(&d).ok()?)))
                .collect())
        };
        lesen().unwrap_or_default()
    }

    /// `None` = noch nie gesucht; `Some(None)` = es gibt keinen (noch gültig).
    pub fn liedtext(&self, id: &str) -> Option<Option<Liedtext>> {
        let i = self.sperre();
        let (daten, bis): (Option<String>, Option<i64>) =
            i.db.query_row(
                "SELECT daten, bis FROM liedtexte WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()?;
        if bis.is_some_and(|b| b <= jetzt()) {
            return None;
        }
        match daten {
            Some(d) => serde_json::from_str(&d).ok().map(Some),
            None => Some(None),
        }
    }

    /// `text = None` merkt sich für `gueltig`, dass es keinen gibt.
    pub fn liedtext_speichern(
        &self,
        id: &str,
        text: Option<&Liedtext>,
        gueltig: Option<Duration>,
    ) -> Result<(), Fehler> {
        let daten = text.and_then(|t| serde_json::to_string(t).ok());
        let bis = gueltig.map(|d| jetzt().saturating_add_unsigned(d.as_secs()));
        let i = self.sperre();
        i.db.execute(
            "REPLACE INTO liedtexte VALUES(?1, ?2, ?3)",
            params![id, daten, bis],
        )
        .map(|_| ())
        .map_err(fehler)
    }

    pub fn verlauf_eintragen(&self, id: &str) -> Result<(), Fehler> {
        let mut i = self.sperre();
        i.db.execute(
            "INSERT INTO verlauf(zeit, id) VALUES(?1, ?2)",
            params![jetzt(), id],
        )
        .map_err(fehler)?;
        if id.starts_with(QuellenArt::Ordner.vorsilbe()) {
            i.bestand = None;
        }
        Ok(())
    }

    /// Zuletzt Gehörtes, neuestes zuerst, mit Unix-Zeit in Sekunden.
    pub fn verlauf(&self, grenze: usize) -> Vec<(Kennung, i64)> {
        let i = self.sperre();
        let lesen = || -> rusqlite::Result<Vec<(Kennung, i64)>> {
            let mut s =
                i.db.prepare("SELECT id, zeit FROM verlauf ORDER BY nr DESC LIMIT ?1")?;
            let zeilen = s.query_map([i64::try_from(grenze).unwrap_or(i64::MAX)], |r| {
                Ok((Kennung::from(r.get::<_, String>(0)?), r.get(1)?))
            })?;
            zeilen.collect()
        };
        lesen().unwrap_or_default()
    }

    /// Neue Playlist der App; liefert ihre Kennung.
    pub fn playlist_anlegen(&self, name: &str, titel: &[Kennung]) -> Result<Kennung, Fehler> {
        self.aendern(|db| {
            db.execute(
                "INSERT INTO playlists(name, titel) VALUES(?1, ?2)",
                params![name, ids_schreiben(titel)],
            )?;
            Ok(format!("{EIGENE_VORSILBE}{}", db.last_insert_rowid()).into())
        })
    }

    fn playlist_aendern(&self, sql: &str, wert: &str, id: &str) -> Result<(), Fehler> {
        let n = nummer(id)?;
        match self.aendern(|db| db.execute(sql, params![wert, n]))? {
            0 => Err(Fehler::NichtGefunden),
            _ => Ok(()),
        }
    }

    pub fn playlist_umbenennen(&self, id: &str, name: &str) -> Result<(), Fehler> {
        self.playlist_aendern("UPDATE playlists SET name = ?1 WHERE nr = ?2", name, id)
    }

    pub fn playlist_titel_setzen(&self, id: &str, titel: &[Kennung]) -> Result<(), Fehler> {
        self.playlist_aendern(
            "UPDATE playlists SET titel = ?1 WHERE nr = ?2",
            &ids_schreiben(titel),
            id,
        )
    }

    pub fn playlist_loeschen(&self, id: &str) -> Result<(), Fehler> {
        let n = nummer(id)?;
        match self.aendern(|db| db.execute("DELETE FROM playlists WHERE nr = ?1", [n]))? {
            0 => Err(Fehler::NichtGefunden),
            _ => Ok(()),
        }
    }

    pub fn einstellung(&self, name: &str) -> Option<String> {
        let i = self.sperre();
        i.db.query_row(
            "SELECT wert FROM einstellungen WHERE name = ?1",
            [name],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Geheimnisse gehören in den Schlüsselbund; verdächtige Namen werden abgelehnt.
    pub fn einstellung_setzen(&self, name: &str, wert: &str) -> Result<(), Fehler> {
        let klein = name.to_lowercase();
        if [
            "passwort", "password", "token", "geheim", "secret", "apikey", "api_key",
        ]
        .iter()
        .any(|v| klein.contains(v))
        {
            return Err(Fehler::Unlesbar(
                "Zugangsdaten werden nicht in der Mediathek gespeichert.".into(),
            ));
        }
        let i = self.sperre();
        i.db.execute(
            "REPLACE INTO einstellungen VALUES(?1, ?2)",
            params![name, wert],
        )
        .map(|_| ())
        .map_err(fehler)
    }

    pub fn warteschlange_speichern(&self, stand: &serde_json::Value) -> Result<(), Fehler> {
        self.einstellung_setzen("warteschlange", &stand.to_string())
    }

    pub fn warteschlange(&self) -> Option<serde_json::Value> {
        serde_json::from_str(&self.einstellung("warteschlange")?).ok()
    }
}

fn auswahlname(art: QuellenArt) -> String {
    format!("bibliotheken_{}", art.vorsilbe())
}

/// Woran derselbe Song in zwei Quellen erkannt wird.
fn merkmal(t: &Titel) -> String {
    let teil = |s: &str| {
        let f = falten(s);
        if f.is_empty() { s.to_lowercase() } else { f }
    };
    format!(
        "{}\0{}\0{}",
        teil(&t.kuenstler),
        teil(&t.titel),
        teil(&t.album)
    )
}

/// Blendet aus, was eine frühere Quelle schon hat. `quellen` steht in der
/// Reihenfolge des Hinzufügens.
fn zusammenlegen(
    quellen: Vec<Vec<Titel>>,
    favoriten: &HashMap<String, bool>,
) -> (Vec<Titel>, Zwillinge) {
    let mut alle: Vec<Titel> = Vec::new();
    let mut zwillinge = Zwillinge::new();
    // Merkmal → Stellen in `alle`, nur aus früheren Quellen.
    let mut bekannt: HashMap<String, Vec<usize>> = HashMap::new();
    let anzahl = quellen.len();
    for (nr, quelle) in quellen.into_iter().enumerate() {
        let start = alle.len();
        for t in quelle {
            let treffer = if nr == 0 {
                None
            } else {
                bekannt.get(&merkmal(&t)).and_then(|stellen| {
                    stellen
                        .iter()
                        .copied()
                        .find(|&i| (alle[i].dauer - t.dauer).abs() <= 2.0)
                })
            };
            match treffer {
                Some(i) => {
                    let sichtbar = &mut alle[i];
                    if t.favorit && !favoriten.contains_key(sichtbar.id.as_ref()) {
                        sichtbar.favorit = true;
                    }
                    zwillinge.insert(t.id, sichtbar.id.clone());
                }
                None => alle.push(t),
            }
        }
        // Erst jetzt: innerhalb einer Quelle wird nichts ausgeblendet.
        if nr + 1 < anzahl {
            for (i, t) in alle.iter().enumerate().skip(start) {
                bekannt.entry(merkmal(t)).or_default().push(i);
            }
        }
    }
    (alle, zwillinge)
}

fn laden(db: &Connection) -> rusqlite::Result<(Bestand, Zwillinge)> {
    let mut quellen = Vec::new();
    let mut alben = Vec::new();
    let mut fremde = Vec::new();
    let mut s =
        db.prepare("SELECT daten FROM quellen LEFT JOIN folge USING(art) ORDER BY folge.nr, art")?;
    let mut zeilen = s.query([])?;
    while let Some(z) = zeilen.next()? {
        let daten: &[u8] = z.get_ref(0)?.as_blob()?;
        if let Ok((t, a, p)) = serde_json::from_slice::<Gespeichert>(daten) {
            quellen.push(t);
            alben.extend(a);
            fremde.extend(p);
        }
    }
    let mut s = db.prepare("SELECT id, an FROM favoriten")?;
    let favoriten: HashMap<String, bool> = s
        .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? & 1 == 1)))?
        .collect::<rusqlite::Result<_>>()?;
    if !favoriten.is_empty() {
        for t in quellen.iter_mut().flatten() {
            if let Some(an) = favoriten.get(t.id.as_ref()) {
                t.favorit = *an;
            }
        }
    }
    let (mut titel, zwillinge) = zusammenlegen(quellen, &favoriten);
    // Ein Ordner zählt nicht selbst: dort gilt der eigene Verlauf.
    let mut s = db.prepare("SELECT id, COUNT(*) FROM verlauf WHERE id LIKE ?1 GROUP BY id")?;
    let gehoert: HashMap<String, u32> = s
        .query_map([format!("{}:%", QuellenArt::Ordner.vorsilbe())], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for t in &mut titel {
        if let Some(&n) = gehoert.get(t.id.as_ref()) {
            t.gespielt = n;
        }
    }
    if !zwillinge.is_empty() {
        alben.retain_mut(|a: &mut Album| {
            let vorher = a.titel_ids.len();
            a.titel_ids.retain(|id| !zwillinge.contains_key(id));
            vorher == 0 || !a.titel_ids.is_empty()
        });
    }
    let mut zwillinge = zwillinge;
    crate::doppelte::zusammenfassen(&mut titel, &mut alben, &mut zwillinge);
    let mut s = db.prepare("SELECT nr, name, titel FROM playlists ORDER BY nr")?;
    let mut playlists: Vec<Playlist> = s
        .query_map([], |r| {
            Ok(Playlist {
                id: format!("{EIGENE_VORSILBE}{}", r.get::<_, i64>(0)?).into(),
                name: r.get(1)?,
                titel_ids: ids_lesen(&r.get::<_, String>(2)?),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut gesehen: HashSet<Kennung> = playlists.iter().map(|p| p.id.clone()).collect();
    playlists.extend(fremde.into_iter().filter(|p| gesehen.insert(p.id.clone())));
    if !zwillinge.is_empty() {
        for id in playlists.iter_mut().flat_map(|p| &mut p.titel_ids) {
            if let Some(s) = zwillinge.get(id) {
                *id = s.clone();
            }
        }
    }
    Ok((Bestand::neu(titel, alben, playlists), zwillinge))
}

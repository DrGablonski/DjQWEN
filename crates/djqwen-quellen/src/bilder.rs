//! Cover: Plattencache, Quelle, iTunes, Cover Art Archive und MusicBrainz. Dazu
//! die Hauptfarben eines Covers.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use djqwen_modell::{Album, Fehler, Musikquelle, QuellenArt};
use image::{DynamicImage, ImageReader, Limits};
use serde_json::Value;

use crate::aehnlich::{falten, kuenstler_passen, namen_passen, ohne_zusaetze};
use crate::netz::{self, feld, text};

const FEHLT_GILT: Duration = Duration::from_secs(7 * 24 * 3600);
const BILD_GRENZE: u64 = 20 * 1024 * 1024;
/// So lange darf die Netzsuche für ein Album höchstens neue Anfragen stellen.
const SUCHZEIT: Duration = Duration::from_secs(45);
/// Pause, nachdem iTunes zu viele Anfragen gemeldet hat.
const ITUNES_PAUSE: Duration = Duration::from_secs(60);
/// Wörter, die eine andere Aufnahme als das Studioalbum anzeigen.
const SONDER: [&str; 11] = [
    "live",
    "karaoke",
    "tribute",
    "instrumental",
    "instrumentals",
    "unplugged",
    "acoustic",
    "remix",
    "remixes",
    "remixed",
    "demos",
];

/// MusicBrainz erlaubt eine Anfrage je Sekunde, gilt für das ganze Programm.
static LETZTE_ANFRAGE: LazyLock<Mutex<Option<Instant>>> = LazyLock::new(Mutex::default);

fn entpacken(daten: &[u8]) -> Option<DynamicImage> {
    let mut leser = ImageReader::new(Cursor::new(daten))
        .with_guessed_format()
        .ok()?;
    let mut grenzen = Limits::default();
    grenzen.max_image_width = Some(10_000);
    grenzen.max_image_height = Some(10_000);
    grenzen.max_alloc = Some(256 * 1024 * 1024);
    leser.limits(grenzen);
    leser.decode().ok()
}

fn ist_bild(daten: &[u8]) -> bool {
    image::guess_format(daten).is_ok()
}

/// Riesige Bilder verkleinern, damit die Oberfläche nicht unnötig Speicher braucht.
fn anpassen(daten: Vec<u8>, kante: u32) -> Vec<u8> {
    let masse = ImageReader::new(Cursor::new(&daten))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok());
    if masse.is_none_or(|(b, h)| b.max(h) <= kante + kante / 2) {
        return daten;
    }
    let Some(bild) = entpacken(&daten) else {
        return daten;
    };
    let klein = bild.thumbnail(kante, kante).to_rgb8();
    let mut aus = Cursor::new(Vec::new());
    match klein.write_to(&mut aus, image::ImageFormat::Jpeg) {
        Ok(()) => aus.into_inner(),
        Err(_) => daten,
    }
}

fn abstand(a: [u8; 3], b: [u8; 3]) -> u32 {
    // Gewichtet nach dem Empfinden des Auges.
    let d = |i: usize| u32::from(a[i].abs_diff(b[i])).pow(2);
    2 * d(0) + 4 * d(1) + 3 * d(2)
}

/// 3 bis 5 kräftige, gut unterscheidbare Farben, die wichtigste zuerst.
pub fn hauptfarben(daten: &[u8]) -> Option<Vec<[u8; 3]>> {
    let bild = entpacken(daten)?.thumbnail(96, 96).to_rgba8();
    // 16 Stufen je Kanal; je Fach Anzahl und Farbsumme.
    let mut faecher = vec![(0u32, [0u32; 3]); 4096];
    for p in bild.pixels().filter(|p| p[3] >= 128) {
        let i = (usize::from(p[0] >> 4) << 8) | (usize::from(p[1] >> 4) << 4);
        let f = &mut faecher[i | usize::from(p[2] >> 4)];
        f.0 += 1;
        for k in 0..3 {
            f.1[k] += u32::from(p[k]);
        }
    }
    let mut farben: Vec<(f64, [u8; 3])> = faecher
        .into_iter()
        .filter(|f| f.0 > 0)
        .map(|(n, s)| {
            let c = s.map(|x| (x / n) as u8);
            let hell = f64::from(*c.iter().max().unwrap_or(&0)) / 255.0;
            let tief = f64::from(*c.iter().min().unwrap_or(&0)) / 255.0;
            let saettigung = if hell > 0.0 {
                (hell - tief) / hell
            } else {
                0.0
            };
            // Buntes zählt viel mehr als Schwarz, Weiß und Grau.
            let kraft = 0.06 + saettigung * saettigung * hell;
            (f64::from(n) * kraft, c)
        })
        .collect();
    if farben.is_empty() {
        return None;
    }
    farben.sort_by(|a, b| b.0.total_cmp(&a.0));
    // Ähnliche Fächer zählen zur selben Farbe.
    let mut gruppen: Vec<(f64, [u8; 3])> = Vec::new();
    for (g, c) in farben {
        match gruppen.iter_mut().find(|x| abstand(x.1, c) < 9000) {
            Some(x) => x.0 += g,
            None => gruppen.push((g, c)),
        }
    }
    gruppen.sort_by(|a, b| b.0.total_cmp(&a.0));
    let schwelle = gruppen[0].0 * 0.02;
    let mut aus: Vec<[u8; 3]> = gruppen
        .iter()
        .enumerate()
        .filter(|(i, g)| *i < 3 || g.0 >= schwelle)
        .map(|(_, g)| g.1)
        .take(5)
        .collect();
    // Einfarbige Cover: hellere und dunklere Töne der Hauptfarbe ergänzen.
    let grund = aus[0];
    for anteil in [0.45, -0.45, 0.75, -0.7] {
        if aus.len() >= 3 {
            break;
        }
        let ziel = if anteil > 0.0 { 255.0 } else { 0.0 };
        let neu =
            grund.map(|x| (f64::from(x) + (ziel - f64::from(x)) * f64::abs(anteil)).round() as u8);
        if aus.iter().all(|c| abstand(*c, neu) >= 2000) {
            aus.push(neu);
        }
    }
    Some(aus)
}

/// Liefert jedem Album sein Cover.
pub struct Coverlager {
    ordner: PathBuf,
    netz: AtomicBool,
    musicbrainz: String,
    archiv: String,
    itunes: String,
    itunes_gesperrt: Mutex<Option<Instant>>,
    /// Für iTunes: antwortet schnell oder gar nicht.
    schnell: ureq::Agent,
    /// Für MusicBrainz und das Archiv, deren Verbindungsaufbau oft zäh ist.
    zaeh: ureq::Agent,
}

/// Fassung der Cover-Suche; hochzählen, wenn sie strenger wird.
const FASSUNG: u32 = 2;

/// Ob eine Stelle nicht geantwortet hat; dann wird „gibt es nicht“ nicht gemerkt.
struct Suche {
    gestoert: bool,
    frist: Instant,
}

/// Passt der Albumname eines Treffers? Live-, Karaoke- und ähnliche Fassungen
/// sind nie Ersatz für das Studioalbum.
fn album_passt(treffer: &str, gesucht: &str) -> bool {
    let worte = |s: &str| {
        let s = falten(s);
        SONDER.map(|w| s.split(' ').any(|x| x == w))
    };
    let (t, g) = (worte(treffer), worte(gesucht));
    let unplugged = g[5];
    for (i, wort) in SONDER.iter().enumerate() {
        if t[i] && !g[i] && !(unplugged && matches!(*wort, "live" | "acoustic")) {
            return false;
        }
    }
    if g[0] && !t[0] {
        return false;
    }
    let mut klein = treffer.to_lowercase();
    if unplugged {
        klein = klein.replace(" (live)", "").replace(" (live acoustic)", "");
    }
    let treffer = klein.strip_suffix(" - ep").unwrap_or(&klein);
    namen_passen(treffer, gesucht)
}

impl Coverlager {
    pub fn neu(ordner: &Path) -> Self {
        let _ = fs::create_dir_all(ordner);
        Self {
            ordner: ordner.to_owned(),
            netz: AtomicBool::new(true),
            musicbrainz: "https://musicbrainz.org".into(),
            archiv: "https://coverartarchive.org".into(),
            itunes: "https://itunes.apple.com".into(),
            itunes_gesperrt: Mutex::default(),
            schnell: netz::agent_mit(Some(Duration::from_secs(8)), Duration::from_secs(4)),
            zaeh: netz::agent_mit(Some(Duration::from_secs(25)), Duration::from_secs(16)),
        }
    }

    /// Für Tests; iTunes zeigt dann ebenfalls auf `musicbrainz`.
    pub fn mit_basen(mut self, musicbrainz: &str, archiv: &str) -> Self {
        self.itunes = musicbrainz.trim_end_matches('/').to_owned();
        self.musicbrainz = musicbrainz.trim_end_matches('/').to_owned();
        self.archiv = archiv.trim_end_matches('/').to_owned();
        self
    }

    pub fn mit_itunes(mut self, itunes: &str) -> Self {
        self.itunes = itunes.trim_end_matches('/').to_owned();
        self
    }

    /// Schaltet die Suche bei iTunes, MusicBrainz und im Cover Art Archive ein oder aus.
    pub fn netz_erlauben(&self, an: bool) {
        self.netz.store(an, Ordering::Relaxed);
    }

    /// Blockiert. `kante` ist die gewünschte Größe in Pixeln.
    pub fn cover(
        &self,
        quelle: Option<&dyn Musikquelle>,
        album: &Album,
        kante: u32,
    ) -> Option<Vec<u8>> {
        let kante = match kante {
            0..=320 => 300,
            321..=700 => 600,
            _ => 1200,
        };
        // Titel und Künstler im Schlüssel: nach neuem Taggen wird neu gesucht.
        let schluessel = format!("{}\0{}\0{}", album.id, album.titel, album.kuenstler);
        // Mit Fassung: Nach einer strengeren Suche gilt früher Gemerktes nur noch als Notnagel.
        let name = netz::md5_hex(format!("{FASSUNG}\0{schluessel}").as_bytes());
        let frueher = self.ordner.join(format!(
            "{}-{kante}.bild",
            netz::md5_hex(schluessel.as_bytes())
        ));
        let notnagel = || fs::read(&frueher).ok().filter(|b| ist_bild(b));
        let datei = self.ordner.join(format!("{name}-{kante}.bild"));
        if let Ok(b) = fs::read(&datei)
            && ist_bild(&b)
        {
            return Some(b);
        }
        let mut suche = Suche {
            gestoert: false,
            frist: Instant::now() + SUCHZEIT,
        };
        let art = QuellenArt::zerlegen(&album.id).map(|(a, _)| a);
        if let Some(q) = quelle.filter(|q| art.is_none_or(|a| a == q.art())) {
            match q.cover(album, kante) {
                Ok(Some(b)) if ist_bild(&b) => {
                    let _ = fs::remove_file(&frueher);
                    return Some(self.merken(&datei, b, kante));
                }
                Ok(_) | Err(Fehler::NichtGefunden) => {}
                Err(_) => suche.gestoert = true,
            }
        }
        if !self.netz.load(Ordering::Relaxed) {
            return notnagel();
        }
        // Neuer Name, wenn sich die Suche verbessert: alte Fehlanzeigen verfallen.
        let leer = self.ordner.join(format!("{name}.leer2"));
        let frisch = fs::metadata(&leer)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d < FEHLT_GILT);
        if frisch {
            return None;
        }
        // Die Netzfrist zählt nicht, was die Quelle vorher gebraucht hat.
        suche.frist = Instant::now() + SUCHZEIT;
        match self.im_netz(&mut suche, album, kante) {
            Some(b) => {
                let _ = fs::remove_file(&frueher);
                Some(self.merken(&datei, b, kante))
            }
            None if suche.gestoert => notnagel(),
            None => {
                let _ = fs::remove_file(&frueher);
                let _ = fs::write(leer, b"");
                None
            }
        }
    }

    fn merken(&self, datei: &Path, daten: Vec<u8>, kante: u32) -> Vec<u8> {
        let daten = anpassen(daten, kante);
        let neu = datei.with_extension(format!("neu-{}", netz::zufall()));
        if fs::write(&neu, &daten)
            .and_then(|()| fs::rename(&neu, datei))
            .is_err()
        {
            let _ = fs::remove_file(neu);
        }
        daten
    }

    /// `drosseln`: MusicBrainz erlaubt eine Anfrage je Sekunde. Bei Überlast
    /// (503, 429) wird zweimal nachgefasst.
    fn holen(&self, suche: &mut Suche, url: &str, drosseln: bool) -> Option<Vec<u8>> {
        for versuch in 1..=3 {
            if Instant::now() >= suche.frist {
                break;
            }
            if drosseln {
                let mut letzte = LETZTE_ANFRAGE
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(t) = *letzte {
                    std::thread::sleep(Duration::from_millis(1050).saturating_sub(t.elapsed()));
                }
                *letzte = Some(Instant::now());
            }
            let r = match self.zaeh.get(url).call() {
                Ok(r) => r,
                // Zäher Aufbau oder kurzer Aussetzer: einmal nachfassen.
                Err(_) if versuch == 1 => continue,
                Err(_) => break,
            };
            match r.status().as_u16() {
                200..=299 => match netz::bytes(r, BILD_GRENZE) {
                    Ok(b) => return Some(b),
                    Err(_) => break,
                },
                // 400: ungültige MusicBrainz-Id aus den Tags.
                400 | 404 | 410 => return None,
                429 | 503 if versuch < 3 => {
                    let warten = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(2u64);
                    std::thread::sleep(Duration::from_secs(warten.min(5)));
                }
                _ => break,
            }
        }
        suche.gestoert = true;
        None
    }

    /// Antwort der iTunes-Suche; bei zu vielen Anfragen ruht sie eine Weile.
    fn itunes_holen(&self, suche: &mut Suche, url: &str) -> Option<Vec<u8>> {
        let sperre = || {
            self.itunes_gesperrt
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if sperre().is_some_and(|t| t.elapsed() < ITUNES_PAUSE) {
            suche.gestoert = true;
            return None;
        }
        if let Ok(r) = self.schnell.get(url).call() {
            match r.status().as_u16() {
                200..=299 => {
                    if let Ok(b) = netz::bytes(r, BILD_GRENZE) {
                        return Some(b);
                    }
                }
                404 => return None,
                403 | 429 => *sperre() = Some(Instant::now()),
                _ => {}
            }
        }
        suche.gestoert = true;
        None
    }

    fn itunes(&self, suche: &mut Suche, titel: &str, kuenstler: &str) -> Option<Vec<u8>> {
        let begriff = netz::kodieren(&format!("{kuenstler} {}", ohne_zusaetze(titel)));
        // Die Albumsuche übergeht manche Alben, die über ihre Lieder zu finden sind.
        for (land, art) in [("de", "album"), ("de", "song"), ("us", "album")] {
            let url = format!(
                "{}/search?entity={art}&media=music&limit=50&country={land}&term={begriff}",
                self.itunes
            );
            let Some(b) = self.itunes_holen(suche, &url) else {
                // Gestört: die nächste Frage scheitert sehr wahrscheinlich auch.
                if suche.gestoert {
                    return None;
                }
                continue;
            };
            let Ok(j) = serde_json::from_slice::<Value>(&b) else {
                suche.gestoert = true;
                return None;
            };
            let mut treffer: Vec<(bool, String)> = feld(&j["results"])
                .iter()
                .filter(|r| {
                    let wer = Some(text(&r["collectionArtistName"]))
                        .filter(|w| !w.is_empty())
                        .unwrap_or_else(|| text(&r["artistName"]));
                    album_passt(&text(&r["collectionName"]), titel)
                        && kuenstler_passen(&wer, kuenstler)
                })
                .map(|r| {
                    let ungenau = falten(&text(&r["collectionName"])) != falten(titel);
                    (ungenau, text(&r["artworkUrl100"]))
                })
                .filter(|(_, u)| u.starts_with("http"))
                .collect();
            // Stabil: sonst gilt die Reihenfolge von iTunes.
            treffer.sort_by_key(|t| t.0);
            if let Some((_, url)) = treffer.first() {
                for groesse in ["1000x1000bb", "600x600bb"] {
                    let url = url.replace("100x100bb", groesse);
                    if let Some(b) = self.itunes_holen(suche, &url).filter(|b| ist_bild(b)) {
                        return Some(b);
                    }
                }
                // Gefunden, aber nicht ladbar: später erneut versuchen dürfen.
                suche.gestoert = true;
                return None;
            }
        }
        None
    }

    fn front(&self, suche: &mut Suche, art: &str, mbid: &str, kante: u32) -> Option<Vec<u8>> {
        let groesse = match kante {
            300 => 250,
            600 => 500,
            _ => 1200,
        };
        let url = format!(
            "{}/{art}/{}/front-{groesse}",
            self.archiv,
            netz::kodieren(mbid)
        );
        self.holen(suche, &url, false).filter(|b| ist_bild(b))
    }

    fn musicbrainz(&self, suche: &mut Suche, pfad: &str) -> Option<Value> {
        let b = self.holen(suche, &format!("{}{pfad}", self.musicbrainz), true)?;
        let j = serde_json::from_slice(&b).ok();
        suche.gestoert |= j.is_none();
        j
    }

    fn im_netz(&self, suche: &mut Suche, album: &Album, kante: u32) -> Option<Vec<u8>> {
        let sampler = matches!(
            album.kuenstler.to_lowercase().as_str(),
            "verschiedene künstler" | "various artists" | "various" | "va"
        );
        let kuenstler = if sampler {
            "Various Artists"
        } else {
            &album.kuenstler
        };
        let benannt = !ohne_zusaetze(&album.titel).is_empty()
            && !kuenstler.is_empty()
            && kuenstler != "Unbekannter Künstler";
        if benannt && let Some(b) = self.itunes(suche, &album.titel, kuenstler) {
            return Some(b);
        }
        let mbid = album
            .mbid
            .as_deref()
            .map(str::trim)
            .filter(|m| m.len() == 36 && m.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
        if let Some(m) = mbid {
            if let Some(b) = self.front(suche, "release", m, kante) {
                return Some(b);
            }
            let gruppe = self
                .musicbrainz(
                    suche,
                    &format!("/ws/2/release/{m}?inc=release-groups&fmt=json"),
                )
                .map(|j| text(&j["release-group"]["id"]))
                .filter(|g| !g.is_empty());
            if let Some(b) = gruppe.and_then(|g| self.front(suche, "release-group", &g, kante)) {
                return Some(b);
            }
        }
        if benannt {
            self.nach_namen(suche, &album.titel, kuenstler, kante)
        } else {
            None
        }
    }

    fn nach_namen(
        &self,
        suche: &mut Suche,
        titel: &str,
        kuenstler: &str,
        kante: u32,
    ) -> Option<Vec<u8>> {
        // In Anführungszeichen sind nur diese beiden Zeichen Sonderzeichen.
        let zitat = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let frage = format!(
            "release:\"{}\" AND artist:\"{}\"",
            zitat(&ohne_zusaetze(titel)),
            zitat(kuenstler)
        );
        let j = self.musicbrainz(
            suche,
            &format!(
                "/ws/2/release/?query={}&limit=25&fmt=json",
                netz::kodieren(&frage)
            ),
        )?;
        let mut treffer: Vec<&Value> = feld(&j["releases"])
            .iter()
            .filter(|r| {
                let namen: String = feld(&r["artist-credit"])
                    .iter()
                    .map(|c| format!("{}{}", text(&c["name"]), text(&c["joinphrase"])))
                    .collect();
                netz::zahl(&r["score"]).is_some_and(|s| s >= 85.0)
                    && album_passt(&text(&r["title"]), titel)
                    && kuenstler_passen(&namen, kuenstler)
            })
            .collect();
        // Studioalben vor Live-Alben und Zusammenstellungen, darin der genaue Name zuerst.
        let gesucht = falten(&ohne_zusaetze(titel));
        treffer.sort_by_key(|r| {
            (
                !feld(&r["release-group"]["secondary-types"]).is_empty(),
                falten(&ohne_zusaetze(&text(&r["title"]))) != gesucht,
            )
        });
        let mut gruppen = Vec::new();
        let mut ausgaben = Vec::new();
        for r in treffer {
            let g = text(&r["release-group"]["id"]);
            if !g.is_empty() && !gruppen.contains(&g) {
                gruppen.push(g);
            }
            ausgaben.push(text(&r["id"]));
        }
        // Die Gruppe zuerst: eine Anfrage deckt alle ihre Veröffentlichungen ab.
        gruppen
            .iter()
            .take(3)
            .find_map(|id| self.front(suche, "release-group", id, kante))
            .or_else(|| {
                ausgaben
                    .iter()
                    .take(3)
                    .find_map(|id| self.front(suche, "release", id, kante))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::album_passt;

    #[test]
    fn keine_fremden_fassungen() {
        assert!(album_passt("Break the Cycle", "Break the Cycle"));
        assert!(album_passt("AB III (Deluxe Edition)", "AB III"));
        assert!(!album_passt(
            "Break The Cycle (25th Anniversary Live)",
            "Break the Cycle"
        ));
        assert!(!album_passt("Discovery (Karaoke Version)", "Discovery"));
        assert!(!album_passt("AB III.5", "AB III"));
        assert!(album_passt("MTV Unplugged (Live)", "MTV Unplugged"));
        assert!(album_passt(
            "MTV Unplugged In New York (Live Acoustic)",
            "MTV Unplugged in New York"
        ));
        assert!(!album_passt("Alive", "Alive (Live)"));
    }
}

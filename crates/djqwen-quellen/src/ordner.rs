//! Ein Musikordner auf der Platte.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use djqwen_modell::{
    Album, Fehler, Fortschritt, Kennung, Liedtext, Lieferung, Meldung, Musikquelle, QuellenArt,
    ServerInfo, Titel, Tonstrom,
};
use lofty::file::{AudioFile, TaggedFile, TaggedFileExt};
use lofty::picture::PictureType;
use lofty::tag::{Accessor, ItemKey, Tag};

use crate::netz::{self, roh};

const ART: QuellenArt = QuellenArt::Ordner;
/// Ohne `m4b` (Hörbücher) und `opus` (kann der Tonkern nicht).
const ENDUNGEN: [&str; 9] = [
    "mp3", "flac", "m4a", "aac", "ogg", "oga", "wav", "aif", "aiff",
];
const VERSCHIEDENE: &str = "Verschiedene Künstler";

pub struct Ordner {
    wurzel: PathBuf,
    /// Rohe Id → Datei.
    dateien: Mutex<Option<HashMap<String, PathBuf>>>,
    /// Beim letzten Laden ließ sich etwas nicht lesen.
    lesefehler: AtomicBool,
}

/// Verschwundenes ist kein Lesefehler.
fn gestoert<T>(r: std::io::Result<T>, fehler: &mut bool) -> Option<T> {
    r.map_err(|e| *fehler |= e.kind() != std::io::ErrorKind::NotFound)
        .ok()
}

/// Aus dem relativen Pfad, damit die Kennung Umzüge des ganzen Ordners übersteht.
fn kennung(wurzel: &Path, datei: &Path) -> String {
    let rel = datei.strip_prefix(wurzel).unwrap_or(datei);
    netz::md5_hex(rel.as_os_str().as_encoded_bytes())
}

fn endung(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Alle Tondateien, sortiert. Versteckte Einträge und Verweisschleifen bleiben außen vor.
/// Der zweite Wert sagt, ob dabei etwas unlesbar war.
fn suchen(wurzel: &Path) -> (Vec<PathBuf>, bool) {
    let mut fehler = false;
    let mut aus = Vec::new();
    let mut besucht = HashSet::new();
    let mut offen = vec![wurzel.to_owned()];
    while let Some(o) = offen.pop() {
        if !gestoert(fs::canonicalize(&o), &mut fehler).is_some_and(|c| besucht.insert(c)) {
            continue;
        }
        let Some(eintraege) = gestoert(fs::read_dir(&o), &mut fehler) else {
            continue;
        };
        for e in eintraege {
            let Some(e) = gestoert(e, &mut fehler) else {
                continue;
            };
            if e.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let p = e.path();
            let Some(m) = gestoert(fs::metadata(&p), &mut fehler) else {
                continue;
            };
            if m.is_dir() {
                offen.push(p);
            } else if m.is_file() && ENDUNGEN.contains(&endung(&p).as_str()) {
                aus.push(p);
            }
        }
    }
    aus.sort();
    (aus, fehler)
}

/// `None` bei kaputten Dateien, auch wenn der Parser dabei in Panik gerät.
fn lesen(pfad: &Path) -> Option<TaggedFile> {
    catch_unwind(AssertUnwindSafe(|| {
        lofty::probe::Probe::open(pfad)
            .ok()?
            .guess_file_type()
            .ok()?
            .read()
            .ok()
    }))
    .ok()
    .flatten()
}

fn eingebettet(datei: &TaggedFile) -> Option<Vec<u8>> {
    let bilder = || datei.tags().iter().flat_map(Tag::pictures);
    bilder()
        .find(|b| b.pic_type() == PictureType::CoverFront)
        .or_else(|| bilder().next())
        .map(|b| b.data().to_vec())
        .filter(|d| !d.is_empty())
}

/// „CD1“, „Disc 2“ und Ähnliches.
fn scheibenordner(p: &Path) -> bool {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    ["cd", "disc", "disk"].iter().any(|v| {
        name.strip_prefix(v).is_some_and(|r| {
            let r = r.trim_start_matches([' ', '-', '_']);
            !r.is_empty() && r.len() <= 2 && r.chars().all(|c| c.is_ascii_digit())
        })
    })
}

fn albumordner(datei: &Path) -> &Path {
    let o = datei.parent().unwrap_or(datei);
    if scheibenordner(o) {
        o.parent().unwrap_or(o)
    } else {
        o
    }
}

/// `cover.jpg`, `folder.jpg`, `front.*` neben der Datei.
fn ordnerbild(datei: &Path) -> Option<PathBuf> {
    let mut ordner = vec![datei.parent()?];
    if scheibenordner(ordner[0]) {
        ordner.extend(ordner[0].parent());
    }
    for o in ordner {
        let mut treffer: Vec<(usize, PathBuf)> = fs::read_dir(o)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let stamm = p.file_stem()?.to_string_lossy().to_lowercase();
                let rang = ["cover", "folder", "front", "albumart"]
                    .iter()
                    .position(|n| *n == stamm)?;
                matches!(endung(&p).as_str(), "jpg" | "jpeg" | "png" | "webp").then_some((rang, p))
            })
            .collect();
        treffer.sort();
        if let Some((_, p)) = treffer.into_iter().next() {
            return Some(p);
        }
    }
    None
}

struct Gelesen {
    titel: Titel,
    albumkuenstler: String,
    sampler: bool,
    mbid: Option<String>,
    bild: bool,
    ordner: PathBuf,
}

fn auswerten(wurzel: &Path, pfad: &Path) -> Option<Gelesen> {
    let datei = lesen(pfad)?;
    let tag = datei.primary_tag().or_else(|| datei.first_tag());
    let wert = |k: ItemKey| {
        datei
            .tags()
            .iter()
            .find_map(|t| t.get_string(k))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    let sauber = |s: Option<std::borrow::Cow<'_, str>>| {
        s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    };
    let stamm = pfad.file_stem()?.to_string_lossy().into_owned();
    let gain = wert(ItemKey::ReplayGainTrackGain).and_then(|g| {
        g.split_whitespace()
            .next()
            .and_then(|z| z.parse::<f64>().ok())
    });
    let titel = Titel {
        id: kennung(wurzel, pfad).into(),
        titel: sauber(tag.and_then(Accessor::title)).unwrap_or(stamm),
        kuenstler: sauber(tag.and_then(Accessor::artist))
            .unwrap_or_else(|| "Unbekannter Künstler".into()),
        album: sauber(tag.and_then(Accessor::album)).unwrap_or_default(),
        album_id: None,
        nummer: tag.and_then(Accessor::track).filter(|n| *n > 0),
        scheibe: tag.and_then(Accessor::disk).filter(|n| *n > 0),
        jahr: wert(ItemKey::Year)
            .or_else(|| wert(ItemKey::RecordingDate))
            .or_else(|| wert(ItemKey::ReleaseDate))
            .and_then(|j| j.get(..4)?.parse().ok())
            .filter(|j| *j > 0),
        genres: datei
            .tags()
            .iter()
            .find_map(|t| {
                let g: Vec<String> = t
                    .get_strings(ItemKey::Genre)
                    .flat_map(|g| g.split(';'))
                    .map(|g| g.trim().to_owned())
                    .filter(|g| !g.is_empty())
                    .collect();
                (!g.is_empty()).then_some(g)
            })
            .unwrap_or_default(),
        dauer: datei.properties().duration().as_secs_f64(),
        format: endung(pfad),
        favorit: false,
        gespielt: 0,
        bpm: wert(ItemKey::Bpm)
            .or_else(|| wert(ItemKey::IntegerBpm))
            .and_then(|b| b.parse().ok())
            .filter(|b: &f64| *b > 0.0 && b.is_finite()),
        lufs: gain.and_then(netz::lufs_aus_gain),
    };
    Some(Gelesen {
        albumkuenstler: wert(ItemKey::AlbumArtist).unwrap_or_default(),
        sampler: wert(ItemKey::FlagCompilation).is_some_and(|f| f == "1"),
        mbid: wert(ItemKey::MusicBrainzReleaseId),
        bild: eingebettet(&datei).is_some() || ordnerbild(pfad).is_some(),
        ordner: albumordner(pfad).to_owned(),
        titel,
    })
}

/// Was die Dateien eines Albums in einem Ordner gemeinsam verraten.
#[derive(Default)]
struct Nachbarn {
    interpreten: HashSet<String>,
    albumkuenstler: Option<String>,
    sampler: bool,
}

/// Gruppiert nach (Albumkünstler, Album). Fehlt der Albumkünstler, entscheidet
/// der Ordner: mehrere Interpreten darin sind ein Sampler, kein Grund zum Zerreißen.
fn gruppieren(mut gelesen: Vec<Gelesen>) -> (Vec<Titel>, Vec<Album>) {
    let mut im_ordner: HashMap<(PathBuf, String), Nachbarn> = HashMap::new();
    for g in gelesen.iter().filter(|g| !g.titel.album.is_empty()) {
        let e = im_ordner
            .entry((g.ordner.clone(), g.titel.album.to_lowercase()))
            .or_default();
        e.interpreten.insert(g.titel.kuenstler.to_lowercase());
        if !g.albumkuenstler.is_empty() {
            e.albumkuenstler
                .get_or_insert_with(|| g.albumkuenstler.clone());
        }
        e.sampler |= g.sampler;
    }
    let mut alben: BTreeMap<(String, String, PathBuf), Vec<usize>> = BTreeMap::new();
    for (i, g) in gelesen.iter_mut().enumerate() {
        if g.titel.album.is_empty() {
            continue;
        }
        let album = g.titel.album.to_lowercase();
        let nachbarn = &im_ordner[&(g.ordner.clone(), album.clone())];
        let mut ordner = PathBuf::new();
        if g.albumkuenstler.is_empty() {
            g.albumkuenstler = match &nachbarn.albumkuenstler {
                Some(a) => a.clone(),
                None if nachbarn.sampler || nachbarn.interpreten.len() > 1 => {
                    ordner.clone_from(&g.ordner);
                    VERSCHIEDENE.into()
                }
                None => g.titel.kuenstler.clone(),
            };
        }
        alben
            .entry((g.albumkuenstler.to_lowercase(), album, ordner))
            .or_default()
            .push(i);
    }
    let mut aus = Vec::with_capacity(alben.len());
    for ((kuenstler, album, ordner), mut indizes) in alben {
        indizes.sort_by(|&a, &b| {
            let s = |i: usize| {
                let t = &gelesen[i].titel;
                (t.scheibe.unwrap_or(1), t.nummer, &t.titel)
            };
            s(a).cmp(&s(b))
        });
        let id: Kennung =
            netz::md5_hex(format!("{kuenstler}\0{album}\0{}", ordner.to_string_lossy()).as_bytes())
                .into();
        let mut genres = Vec::new();
        for &i in &indizes {
            gelesen[i].titel.album_id = Some(id.clone());
            for g in &gelesen[i].titel.genres {
                if !genres.contains(g) {
                    genres.push(g.clone());
                }
            }
        }
        let erster = &gelesen[indizes[0]];
        aus.push(Album {
            zusatz: String::new(),
            titel: erster.titel.album.clone(),
            kuenstler: erster.albumkuenstler.clone(),
            jahr: indizes.iter().find_map(|&i| gelesen[i].titel.jahr),
            genres,
            cover: indizes
                .iter()
                .any(|&i| gelesen[i].bild)
                .then(|| id.to_string()),
            mbid: indizes.iter().find_map(|&i| gelesen[i].mbid.clone()),
            titel_ids: indizes
                .iter()
                .map(|&i| gelesen[i].titel.id.clone())
                .collect(),
            id,
        });
    }
    (gelesen.into_iter().map(|g| g.titel).collect(), aus)
}

/// Text aus einer Datei, die auch in UTF-16 oder Latin-1 vorliegen darf.
fn entziffern(b: Vec<u8>) -> String {
    let utf16 = |rest: &[u8], wort: fn([u8; 2]) -> u16| {
        let w: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| wort(*c)).collect();
        String::from_utf16_lossy(&w)
    };
    match b.as_slice() {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => match String::from_utf8(b) {
            Ok(s) => s.trim_start_matches('\u{feff}').to_owned(),
            Err(e) => e.into_bytes().into_iter().map(char::from).collect(),
        },
    }
}

impl Ordner {
    pub fn neu(wurzel: &Path) -> Self {
        Self {
            wurzel: wurzel.to_owned(),
            dateien: Mutex::new(None),
            lesefehler: AtomicBool::new(false),
        }
    }

    fn sperre(&self) -> MutexGuard<'_, Option<HashMap<String, PathBuf>>> {
        self.dateien
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn da(&self) -> Result<(), Fehler> {
        fs::read_dir(&self.wurzel)
            .map(|_| ())
            .map_err(|_| Fehler::NichtErreichbar("Der Musikordner ist nicht lesbar.".into()))
    }

    /// Datei zu einer Kennung; ohne vorheriges Laden reicht dafür ein Blick auf
    /// die Dateinamen.
    fn datei(&self, id: &str) -> Result<PathBuf, Fehler> {
        let id = roh(ART, id);
        let mut index = self.sperre();
        let treffer = index.as_ref().and_then(|i| i.get(id));
        if let Some(p) = treffer.filter(|p| p.is_file()) {
            return Ok(p.clone());
        }
        self.da()?;
        let neu: HashMap<String, PathBuf> = suchen(&self.wurzel)
            .0
            .into_iter()
            .map(|p| (kennung(&self.wurzel, &p), p))
            .collect();
        let treffer = neu.get(id).cloned();
        *index = Some(neu);
        treffer.ok_or(Fehler::NichtGefunden)
    }
}

impl Musikquelle for Ordner {
    fn art(&self) -> QuellenArt {
        ART
    }

    fn pruefen(&self) -> Result<ServerInfo, Fehler> {
        self.da()?;
        Ok(ServerInfo {
            name: self
                .wurzel
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Musikordner".into()),
            version: String::new(),
        })
    }

    fn alles_laden(&self, weiter: &dyn Fn(Fortschritt) -> bool) -> Result<Lieferung, Fehler> {
        self.da()?;
        let (dateien, mut fehler) = suchen(&self.wurzel);
        let gesamt = dateien.len();
        let mut gelesen = Vec::with_capacity(gesamt);
        let mut index = HashMap::with_capacity(gesamt);
        for (i, p) in dateien.into_iter().enumerate() {
            if !weiter(Fortschritt { fertig: i, gesamt }) {
                return Err(Fehler::Abgebrochen);
            }
            if let Some(g) = auswerten(&self.wurzel, &p) {
                index.insert(g.titel.id.to_string(), p);
                gelesen.push(g);
            } else {
                // Kaputte Datei oder gestörtes Laufwerk?
                gestoert(File::open(&p), &mut fehler);
            }
        }
        self.lesefehler.store(fehler, Ordering::Relaxed);
        weiter(Fortschritt {
            fertig: gesamt,
            gesamt,
        });
        *self.sperre() = Some(index);
        let (titel, alben) = gruppieren(gelesen);
        let mut l = Lieferung {
            titel,
            alben,
            playlists: Vec::new(),
        };
        crate::auslese::aussortieren(&mut l);
        Ok(l)
    }

    fn teile_fehlten(&self) -> bool {
        self.lesefehler.load(Ordering::Relaxed)
    }

    fn oeffnen(&self, titel: &Titel) -> Result<Box<dyn Tonstrom>, Fehler> {
        let p = self.datei(&titel.id)?;
        let f = File::open(p)
            .map_err(|_| Fehler::NichtErreichbar("Die Datei ist nicht lesbar.".into()))?;
        Ok(Box::new(f))
    }

    fn cover(&self, album: &Album, _kante: u32) -> Result<Option<Vec<u8>>, Fehler> {
        let dateien: Vec<PathBuf> = album
            .titel_ids
            .iter()
            .filter_map(|id| self.datei(id).ok())
            .collect();
        if let Some(b) = dateien
            .iter()
            .find_map(|p| lesen(p).and_then(|d| eingebettet(&d)))
        {
            return Ok(Some(b));
        }
        Ok(dateien
            .iter()
            .find_map(|p| ordnerbild(p))
            .and_then(|p| fs::read(p).ok()))
    }

    fn liedtext(&self, titel: &Titel) -> Result<Option<Liedtext>, Fehler> {
        let p = self.datei(&titel.id)?;
        let aus_text = |s: &str| {
            let zeilen = crate::lrc_lesen(s);
            zeilen.iter().any(|z| !z.text.is_empty()).then(|| Liedtext {
                zeilen,
                herkunft: "Ordner".into(),
                instrumental: false,
            })
        };
        for e in ["lrc", "LRC"] {
            if let Ok(b) = fs::read(p.with_extension(e))
                && let Some(l) = aus_text(&entziffern(b))
            {
                return Ok(Some(l));
            }
        }
        Ok(lesen(&p).and_then(|d| {
            d.tags()
                .iter()
                .find_map(|t| t.get_string(ItemKey::Lyrics).and_then(aus_text))
        }))
    }

    fn melden(&self, _titel: &Titel, _meldung: Meldung) -> Result<(), Fehler> {
        Ok(())
    }

    /// Favoriten eines Ordners merkt sich nur die Mediathek.
    fn favorit(&self, _titel: &Titel, _an: bool) -> Result<(), Fehler> {
        Ok(())
    }
}

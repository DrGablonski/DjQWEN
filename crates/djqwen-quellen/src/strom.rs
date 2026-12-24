//! Tonstrom aus dem Netz: ein Hintergrundthread lädt fortlaufend in eine
//! Cachedatei, das Lesen wartet nur auf die Bytes, die noch fehlen.

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, SystemTime};

use djqwen_modell::{Fehler, Tonstrom};

use crate::netz;

/// Übliche Größengrenze des Zwischenspeichers.
pub const STROM_GRENZE: u64 = 4 * 1024 * 1024 * 1024;

/// So weit hinter der Ladestelle wird noch gewartet statt neu angefragt.
const SPRUNG: u64 = 256 * 1024;
const VERSUCHE: u32 = 5;
/// So lange wartet ein nachrangiges Öffnen höchstens, bevor es doch beginnt.
const GEDULD: Duration = Duration::from_secs(120);
/// Vor der ersten Antwort wartet jemand auf das Öffnen: früher aufgeben.
const VERSUCHE_ANFANG: u32 = 2;

/// Gerade geöffnete Cachedateien; sie werden nie gelöscht.
static OFFEN: LazyLock<Mutex<HashMap<PathBuf, usize>>> = LazyLock::new(Mutex::default);
static LAUFNUMMER: AtomicU64 = AtomicU64::new(0);
/// So viele Ströme für die Wiedergabe laden gerade.
static VORN: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static NACHRANGIG: Cell<bool> = const { Cell::new(false) };
}

/// Ströme, die dieser Faden öffnet, lassen der Wiedergabe beim Laden den Vortritt
/// (Analyse im Hintergrund). Was die Wiedergabe holt, liegt danach meist im Cache.
pub fn nachrangig(an: bool) {
    NACHRANGIG.set(an);
}

fn vorn_laedt() -> bool {
    VORN.load(Ordering::Relaxed) > 0
}

fn sperre<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Halter(PathBuf);

impl Halter {
    fn neu(pfad: PathBuf) -> Self {
        *sperre(&OFFEN).entry(pfad.clone()).or_default() += 1;
        Self(pfad)
    }
}

impl Drop for Halter {
    fn drop(&mut self) {
        let mut offen = sperre(&OFFEN);
        if let Some(n) = offen.get_mut(&self.0) {
            *n -= 1;
            if *n == 0 {
                offen.remove(&self.0);
            }
        }
    }
}

/// Woraus der Cachename entsteht; bewusst ohne URL.
#[derive(Clone, Copy, Debug)]
pub struct Stromschluessel<'a> {
    pub quelle: &'a str,
    pub id: &'a str,
    pub format: &'a str,
}

impl Stromschluessel<'_> {
    fn dateiname(&self) -> String {
        let format: String = self
            .format
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase();
        let hash =
            netz::md5_hex(format!("{}\0{}\0{}", self.quelle, self.id, self.format).as_bytes());
        if format.is_empty() {
            format!("{hash}.ton")
        } else {
            format!("{hash}.{format}")
        }
    }
}

/// Ordner mit fertig geladenen Titeln; die am längsten ungenutzten fliegen zuerst.
#[derive(Clone, Debug)]
pub struct Stromlager {
    ordner: PathBuf,
    grenze: u64,
    pause: Duration,
}

impl Stromlager {
    pub fn neu(ordner: &Path, grenze: u64) -> Self {
        let _ = fs::create_dir_all(ordner);
        // Reste abgebrochener Läufe.
        let eigene = format!(".teil-{}-", std::process::id());
        for e in fs::read_dir(ordner).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let alt = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|d| d > Duration::from_secs(3600));
            if name.contains(".teil-") && !name.contains(&eigene) && alt {
                let _ = fs::remove_file(e.path());
            }
        }
        Self {
            ordner: ordner.to_owned(),
            grenze,
            pause: Duration::from_millis(500),
        }
    }

    /// Erste Wartezeit nach einem Verbindungsabbruch; sie verdoppelt sich je Versuch.
    pub fn mit_pause(mut self, pause: Duration) -> Self {
        self.pause = pause;
        self
    }

    /// Löscht die ältesten fertigen Dateien, bis die Grenze eingehalten ist.
    pub fn aufraeumen(&self) {
        let mut dateien = Vec::new();
        let mut summe = 0;
        for e in fs::read_dir(&self.ordner).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if !m.is_file() || e.file_name().to_string_lossy().contains(".teil-") {
                continue;
            }
            summe += m.len();
            dateien.push((
                m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                m.len(),
                e.path(),
            ));
        }
        dateien.sort();
        let offen = sperre(&OFFEN);
        for (_, laenge, pfad) in dateien {
            if summe <= self.grenze {
                break;
            }
            if !offen.contains_key(&pfad) && fs::remove_file(&pfad).is_ok() {
                summe -= laenge;
            }
        }
    }
}

struct Anfrage {
    url: String,
    koepfe: Vec<(&'static str, String)>,
}

#[derive(Default)]
struct Zustand {
    /// Geladene Bereiche, sortiert und ohne Überlappung.
    da: Vec<(u64, u64)>,
    gesamt: Option<u64>,
    /// Stelle, auf die gerade gewartet wird.
    wunsch: Option<u64>,
    /// Die erste Antwort ist da.
    bereit: bool,
    fertig: bool,
    fehler: Option<Fehler>,
    ende: bool,
}

impl Zustand {
    /// Ende des geladenen Bereichs, in dem `pos` liegt.
    fn bis(&self, pos: u64) -> Option<u64> {
        self.da
            .iter()
            .find(|(a, b)| *a <= pos && pos < *b)
            .map(|r| r.1)
    }

    fn eintragen(&mut self, von: u64, bis: u64) {
        let i = self.da.partition_point(|r| r.0 <= von);
        self.da.insert(i, (von, bis));
        let mut neu: Vec<(u64, u64)> = Vec::with_capacity(self.da.len());
        for &(a, b) in &self.da {
            match neu.last_mut() {
                Some(l) if a <= l.1 => l.1 = l.1.max(b),
                _ => neu.push((a, b)),
            }
        }
        self.da = neu;
    }

    fn menge(&self) -> u64 {
        self.da.iter().map(|(a, b)| b - a).sum()
    }

    /// Erste fehlende Stelle ab `ab`.
    fn luecke(&self, ab: u64) -> u64 {
        self.bis(ab).unwrap_or(ab)
    }

    fn vollstaendig(&self) -> bool {
        self.gesamt.is_some_and(|g| self.luecke(0) >= g)
    }

    fn naechster_anfang(&self) -> u64 {
        let ab = self.luecke(self.wunsch.unwrap_or(0));
        if self.gesamt.is_some_and(|g| ab >= g) {
            self.luecke(0)
        } else {
            ab
        }
    }
}

#[derive(Default)]
struct Gemeinsam {
    zustand: Mutex<Zustand>,
    ruf: Condvar,
}

impl Gemeinsam {
    fn warten<'a>(&self, g: MutexGuard<'a, Zustand>) -> MutexGuard<'a, Zustand> {
        self.ruf
            .wait_timeout(g, Duration::from_millis(200))
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .0
    }
}

/// Datenstrom eines Titels auf einem Server.
pub struct Netzstrom {
    datei: File,
    pos: u64,
    /// `None`, wenn die Datei schon fertig im Cache lag.
    laden: Option<Arc<Gemeinsam>>,
    laenge: Option<u64>,
    _halter: Vec<Halter>,
}

impl fmt::Debug for Netzstrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Netzstrom")
            .field("pos", &self.pos)
            .field("laenge", &self.laenge())
            .finish_non_exhaustive()
    }
}

fn cachefehler() -> Fehler {
    Fehler::Unlesbar("Der Zwischenspeicher lässt sich nicht beschreiben.".into())
}

impl Netzstrom {
    /// Kehrt zurück, sobald der Server geantwortet hat (oder sofort bei
    /// Cachetreffer). `url` darf Geheimnisse enthalten, sie wird nie ausgegeben.
    pub fn oeffnen(
        lager: &Stromlager,
        schluessel: Stromschluessel<'_>,
        url: String,
        koepfe: Vec<(&'static str, String)>,
    ) -> Result<Self, Fehler> {
        Self::starten(lager, schluessel, url, koepfe, false)
    }

    /// Für Ströme, die der Server beim Liefern erst erzeugt: ein `Range` würde
    /// die Umwandlung nur neu beginnen.
    pub(crate) fn oeffnen_ohne_bereiche(
        lager: &Stromlager,
        schluessel: Stromschluessel<'_>,
        url: String,
        koepfe: Vec<(&'static str, String)>,
    ) -> Result<Self, Fehler> {
        Self::starten(lager, schluessel, url, koepfe, true)
    }

    fn starten(
        lager: &Stromlager,
        schluessel: Stromschluessel<'_>,
        url: String,
        koepfe: Vec<(&'static str, String)>,
        ohne_bereiche: bool,
    ) -> Result<Self, Fehler> {
        let ziel = lager.ordner.join(schluessel.dateiname());
        let nachrangig = NACHRANGIG.get();
        if nachrangig {
            let bis = std::time::Instant::now() + GEDULD;
            while !ziel.exists() && vorn_laedt() && std::time::Instant::now() < bis {
                thread::sleep(Duration::from_millis(100));
            }
        }
        let halter = Halter::neu(ziel.clone());
        if let Ok(datei) = File::open(&ziel) {
            // Zeitstempel = letzte Nutzung.
            let _ = datei.set_modified(SystemTime::now());
            let laenge = datei.metadata().map(|m| m.len()).ok();
            return Ok(Self {
                datei,
                pos: 0,
                laden: None,
                laenge,
                _halter: vec![halter],
            });
        }
        fs::create_dir_all(&lager.ordner).map_err(|_| cachefehler())?;
        let nummer = LAUFNUMMER.fetch_add(1, Ordering::Relaxed);
        let mut teil = ziel.clone().into_os_string();
        teil.push(format!(".teil-{}-{nummer}", std::process::id()));
        let teil = PathBuf::from(teil);
        let halter_teil = Halter::neu(teil.clone());
        let schreiben = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&teil)
            .map_err(|_| cachefehler())?;
        let datei = File::open(&teil).map_err(|_| cachefehler())?;

        let gemeinsam = Arc::new(Gemeinsam::default());
        let lader = Lader {
            gemeinsam: gemeinsam.clone(),
            anfrage: Anfrage { url, koepfe },
            datei: schreiben,
            teil: teil.clone(),
            ziel,
            lager: lager.clone(),
            ohne_bereiche,
            nachrangig,
        };
        thread::Builder::new()
            .name("djqwen-strom".into())
            .spawn(move || lader.laufen())
            .map_err(|_| cachefehler())?;

        let strom = Self {
            datei,
            pos: 0,
            laden: Some(gemeinsam.clone()),
            laenge: None,
            _halter: vec![halter, halter_teil],
        };
        let mut z = sperre(&gemeinsam.zustand);
        while !z.bereit && z.fehler.is_none() {
            z = gemeinsam.warten(z);
        }
        if let Some(e) = z.fehler.clone()
            && !z.bereit
        {
            drop(z);
            return Err(e);
        }
        drop(z);
        Ok(strom)
    }
}

impl Read for Netzstrom {
    fn read(&mut self, puffer: &mut [u8]) -> io::Result<usize> {
        let mut n = puffer.len();
        if let Some(g) = &self.laden {
            let mut z = sperre(&g.zustand);
            loop {
                if z.gesamt.is_some_and(|l| self.pos >= l) || n == 0 {
                    return Ok(0);
                }
                if let Some(bis) = z.bis(self.pos) {
                    n = n.min(usize::try_from(bis - self.pos).unwrap_or(n));
                    z.wunsch = None;
                    break;
                }
                if let Some(e) = &z.fehler {
                    return Err(io::Error::other(e.clone()));
                }
                z.wunsch = Some(self.pos);
                z = g.warten(z);
            }
        }
        let n = self.datei.read_at(&mut puffer[..n], self.pos)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Netzstrom {
    fn seek(&mut self, ziel: SeekFrom) -> io::Result<u64> {
        let neu = match ziel {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => {
                let mut l = self.laenge();
                if l.is_none()
                    && let Some(g) = &self.laden
                {
                    let mut z = sperre(&g.zustand);
                    while z.gesamt.is_none() && z.fehler.is_none() {
                        z = g.warten(z);
                    }
                    l = z.gesamt;
                }
                l.ok_or_else(|| io::Error::other("Die Länge ist unbekannt."))?
                    .checked_add_signed(d)
            }
        };
        self.pos =
            neu.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Ungültige Stelle."))?;
        Ok(self.pos)
    }
}

impl Tonstrom for Netzstrom {
    fn laenge(&self) -> Option<u64> {
        match &self.laden {
            Some(g) => sperre(&g.zustand).gesamt,
            None => self.laenge,
        }
    }
}

impl Drop for Netzstrom {
    fn drop(&mut self) {
        if let Some(g) = &self.laden {
            sperre(&g.zustand).ende = true;
            g.ruf.notify_all();
        }
    }
}

struct Lader {
    gemeinsam: Arc<Gemeinsam>,
    anfrage: Anfrage,
    datei: File,
    teil: PathBuf,
    ziel: PathBuf,
    lager: Stromlager,
    /// Der Server ignoriert `Range`.
    ohne_bereiche: bool,
    /// Wartet, solange die Wiedergabe lädt.
    nachrangig: bool,
}

enum Schritt {
    /// Weiter mit der nächsten Anfrage.
    Weiter,
    /// Abbruch, nach Pause erneut.
    Unterbrochen(Fehler),
    Endgueltig(Fehler),
}

impl Lader {
    fn laufen(mut self) {
        if !self.nachrangig {
            VORN.fetch_add(1, Ordering::Relaxed);
        }
        let agent = netz::agent(None);
        let mut versuche = 0;
        let mut hoechststand = 0;
        loop {
            let ab = {
                let z = sperre(&self.gemeinsam.zustand);
                if z.ende || z.vollstaendig() {
                    break;
                }
                if self.ohne_bereiche {
                    0
                } else {
                    z.naechster_anfang()
                }
            };
            let schritt = self.abschnitt(&agent, ab);
            let menge = sperre(&self.gemeinsam.zustand).menge();
            if menge > hoechststand {
                hoechststand = menge;
                versuche = 0;
            }
            match schritt {
                Schritt::Weiter => {}
                Schritt::Unterbrochen(e) => {
                    versuche += 1;
                    let bereit = sperre(&self.gemeinsam.zustand).bereit;
                    if versuche > if bereit { VERSUCHE } else { VERSUCHE_ANFANG } {
                        self.aufgeben(e);
                        break;
                    }
                    self.pause(self.lager.pause * (1 << (versuche - 1)));
                }
                Schritt::Endgueltig(e) => {
                    self.aufgeben(e);
                    break;
                }
            }
        }
        if !self.nachrangig {
            VORN.fetch_sub(1, Ordering::Relaxed);
        }
        self.abschliessen();
    }

    /// Beim Vortritt der Wiedergabe stillhalten; der Server merkt nur, dass niemand liest.
    fn vortritt_lassen(&self) {
        while self.nachrangig && vorn_laedt() && !sperre(&self.gemeinsam.zustand).ende {
            self.pause(Duration::from_millis(100));
        }
    }

    fn aufgeben(&self, e: Fehler) {
        sperre(&self.gemeinsam.zustand).fehler = Some(e);
        self.gemeinsam.ruf.notify_all();
    }

    fn pause(&self, dauer: Duration) {
        let bis = std::time::Instant::now() + dauer;
        let mut z = sperre(&self.gemeinsam.zustand);
        while !z.ende {
            let rest = bis.saturating_duration_since(std::time::Instant::now());
            if rest.is_zero() {
                break;
            }
            z = self
                .gemeinsam
                .ruf
                .wait_timeout(z, rest)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    /// Eine Anfrage ab `ab`.
    fn abschnitt(&mut self, agent: &ureq::Agent, ab: u64) -> Schritt {
        let mut anfrage = agent
            .get(&self.anfrage.url)
            .header("Accept-Encoding", "identity");
        if !(self.ohne_bereiche && ab == 0) {
            anfrage = anfrage.header("Range", format!("bytes={ab}-"));
        }
        for (name, wert) in &self.anfrage.koepfe {
            anfrage = anfrage.header(*name, wert);
        }
        let antwort = match anfrage.call() {
            Ok(a) => a,
            Err(e) => return Schritt::Unterbrochen(netz::netzfehler(&e)),
        };
        let status = antwort.status().as_u16();
        let kopf = |name: &str| {
            antwort
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let laenge: Option<u64> = kopf("content-length").and_then(|v| v.parse().ok());
        let typ = kopf("content-type").unwrap_or_default();
        let (mut stelle, gesamt) = match status {
            206 => {
                let bereich = kopf("content-range").unwrap_or_default();
                let bereich = bereich.trim_start_matches("bytes").trim();
                let von = bereich
                    .split('-')
                    .next()
                    .and_then(|v| v.parse::<u64>().ok());
                let gesamt = bereich.rsplit('/').next().and_then(|v| v.parse().ok());
                match von {
                    Some(v) if v <= ab => (v, gesamt),
                    _ => {
                        return Schritt::Endgueltig(Fehler::Unlesbar(
                            "Der Server liefert den falschen Dateiteil.".into(),
                        ));
                    }
                }
            }
            200 => {
                if ab > 0 {
                    self.ohne_bereiche = true;
                }
                (0, laenge)
            }
            // Hinter dem Ende: die Länge steht jetzt fest.
            416 if ab > 0 => {
                let mut z = sperre(&self.gemeinsam.zustand);
                if z.gesamt.is_none() {
                    z.gesamt = Some(ab);
                    return Schritt::Weiter;
                }
                return Schritt::Endgueltig(netz::statusfehler(416));
            }
            408 | 429 | 500..=599 => return Schritt::Unterbrochen(netz::statusfehler(status)),
            _ => return Schritt::Endgueltig(netz::statusfehler(status)),
        };
        // Subsonic meldet Fehler mit Status 200 und einem Textdokument.
        if typ.starts_with("text/") || typ.contains("json") || typ.contains("xml") {
            let inhalt = netz::bytes(antwort, 64 * 1024).unwrap_or_default();
            return Schritt::Endgueltig(crate::subsonic::antwortfehler(&inhalt));
        }
        {
            let mut z = sperre(&self.gemeinsam.zustand);
            z.gesamt = gesamt.or(z.gesamt);
            z.bereit = true;
        }
        self.gemeinsam.ruf.notify_all();

        let unterbrochen = || {
            Schritt::Unterbrochen(Fehler::NichtErreichbar(
                "Die Verbindung ist beim Laden abgebrochen.".into(),
            ))
        };
        let mut leser = antwort.into_body().into_reader();
        let mut puffer = vec![0; 32 * 1024];
        loop {
            self.vortritt_lassen();
            match leser.read(&mut puffer) {
                Ok(0) => {
                    let mut z = sperre(&self.gemeinsam.zustand);
                    match z.gesamt {
                        // Ohne Längenangabe ist das Ende des Stroms das Ende der Datei.
                        None => {
                            z.gesamt = Some(stelle);
                            return Schritt::Weiter;
                        }
                        Some(g) if stelle >= g => return Schritt::Weiter,
                        Some(_) => return unterbrochen(),
                    }
                }
                Ok(n) => {
                    if self.datei.write_all_at(&puffer[..n], stelle).is_err() {
                        return Schritt::Endgueltig(cachefehler());
                    }
                    let neu = stelle + n as u64;
                    let mut z = sperre(&self.gemeinsam.zustand);
                    z.eintragen(stelle, neu);
                    stelle = neu;
                    self.gemeinsam.ruf.notify_all();
                    if z.ende || z.vollstaendig() {
                        return Schritt::Weiter;
                    }
                    if !self.ohne_bereiche {
                        let springen = z
                            .wunsch
                            .is_some_and(|w| z.bis(w).is_none() && (w < ab || w > stelle + SPRUNG));
                        // Ab hier ist schon alles da: an der nächsten Lücke weiter.
                        if springen || z.bis(stelle).is_some() {
                            return Schritt::Weiter;
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return unterbrochen(),
            }
        }
    }

    /// Vollständige Dateien wandern in den Cache, halbe werden gelöscht.
    fn abschliessen(&self) {
        let ganz = {
            let mut z = sperre(&self.gemeinsam.zustand);
            z.fertig = z.vollstaendig();
            z.fertig
        };
        if ganz && self.datei.sync_all().is_ok() && fs::rename(&self.teil, &self.ziel).is_ok() {
            self.lager.aufraeumen();
        } else {
            let _ = fs::remove_file(&self.teil);
        }
    }
}

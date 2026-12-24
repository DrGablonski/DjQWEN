//! Die Clips dekodieren: per Hardware, vorausschauend auf einem eigenen Thread.
//!
//! Gepackt liegen nur die geladenen Clips im Speicher, entpackt nur das gewünschte Fenster.
//! Der Hauptthread tauscht mit dem Dekodierthread über eine kurz gehaltene Sperre und
//! wartet nie auf ein Bild.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, ClassType};
use objc2_av_foundation::{AVAssetReader, AVAssetReaderTrackOutput, AVMediaTypeVideo, AVURLAsset};
use objc2_core_foundation::{CFBoolean, CFNumber, CFRetained, CFType};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVImageBuffer, CVPixelBufferGetIOSurface, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferIOSurfacePropertiesKey,
    kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSString, NSURL};
use objc2_io_surface::{IOSurfaceRef, kIOSurfaceColorSpace};
use objc2_video_toolbox::{VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionSession};

use super::verzeichnis;
use crate::logik::clip::Clip;
use crate::logik::masse::{INHALT, Inhalt, Masse};

type Schluessel = (Clip, usize);

/// So viele zuletzt geholte Bilder bleiben sicher stehen, während die Ebene sie zeigt.
const GEZEIGT: usize = 3;
/// Pause, bevor ein gescheitertes Bild erneut versucht wird.
const ERNEUT: Duration = Duration::from_secs(1);

/// Ein entpacktes Bild, direkt als `CALayer.contents` verwendbar.
#[derive(Clone)]
pub struct Bild {
    puffer: CFRetained<CVImageBuffer>,
    flaeche: CFRetained<IOSurfaceRef>,
}

// SAFETY: CoreVideo-Puffer und IOSurface dürfen zwischen Threads wandern; nach dem
// Dekodieren wird nur noch gelesen.
unsafe impl Send for Bild {}

impl Bild {
    /// Für `CALayer::setContents`.
    pub fn inhalt(&self) -> &AnyObject {
        // SAFETY: IOSurfaceRef ist ein CoreFoundation-Objekt und als Ebeneninhalt erlaubt.
        unsafe {
            &*(&*self.flaeche as *const IOSurfaceRef)
                .cast::<c_void>()
                .cast::<AnyObject>()
        }
    }

    /// Kopie der Bildpunkte (BGRA, vorvervielfacht, ohne Zeilenfüllung). Für Prüfungen.
    pub fn pixel(&self) -> Option<Vec<u8>> {
        let (breite, hoehe) = (self.flaeche.width(), self.flaeche.height());
        // SAFETY: zwischen lock und unlock ist der Speicher gültig; jede Zeile liegt
        // innerhalb von `bytes_per_row * height`.
        unsafe {
            if CVPixelBufferLockBaseAddress(&self.puffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
                return None;
            }
            let start = self.flaeche.base_address().as_ptr().cast::<u8>();
            let schritt = self.flaeche.bytes_per_row();
            let mut ziel = Vec::with_capacity(breite * hoehe * 4);
            for y in 0..hoehe {
                ziel.extend_from_slice(std::slice::from_raw_parts(
                    start.add(y * schritt),
                    breite * 4,
                ));
            }
            CVPixelBufferUnlockBaseAddress(&self.puffer, CVPixelBufferLockFlags::ReadOnly);
            Some(ziel)
        }
    }
}

/// Messwerte des Dekodierens.
#[derive(Clone, Copy, Default, Debug)]
pub struct Zahlen {
    pub dekodiert: u64,
    pub zeit: Duration,
    pub laengste: Duration,
    /// Wie oft eine ungültig gewordene Sitzung neu aufgebaut wurde.
    pub neuaufbauten: u64,
}

#[derive(Default)]
struct Lager {
    wunsch: Vec<Schluessel>,
    fertig: HashMap<Schluessel, Bild>,
    gescheitert: HashMap<Schluessel, Instant>,
    /// Clips, deren Datei sich nicht lesen lässt.
    unlesbar: HashSet<Clip>,
    zahlen: Zahlen,
    stoeren: bool,
    ende: bool,
}

#[derive(Default)]
struct Gemeinsam {
    lager: Mutex<Lager>,
    signal: Condvar,
}

impl Gemeinsam {
    fn lager(&self) -> MutexGuard<'_, Lager> {
        self.lager.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Die Clips eines Ordners.
pub struct Film {
    masse: Option<Masse>,
    bilder: HashMap<Clip, usize>,
    gemeinsam: Arc<Gemeinsam>,
    gezeigt: RefCell<VecDeque<Bild>>,
    faden: Option<std::thread::JoinHandle<()>>,
}

fn datei(ordner: &Path, clip: Clip) -> PathBuf {
    ordner.join(format!("{}.mov", clip.name()))
}

impl Film {
    /// Liest nur die Inhaltsdatei; die Filme lädt der Dekodierthread bei Bedarf.
    /// Fehlt alles, liefern alle Abfragen `None`.
    pub fn oeffnen(ordner: &Path) -> Self {
        let inhalt = std::fs::read_to_string(ordner.join(INHALT))
            .ok()
            .and_then(|t| Inhalt::lesen(&t));
        let bilder: HashMap<Clip, usize> = inhalt
            .iter()
            .flat_map(|i| i.clips.iter().copied())
            .filter(|&(c, _)| datei(ordner, c).is_file())
            .collect();
        let gemeinsam: Arc<Gemeinsam> = Arc::default();
        let faden = if bilder.is_empty() {
            None
        } else {
            let (g, ordner) = (gemeinsam.clone(), ordner.to_path_buf());
            let clips: Vec<Clip> = bilder.keys().copied().collect();
            std::thread::Builder::new()
                .name("baer".into())
                .spawn(move || arbeiten(&g, &ordner, &clips))
                .ok()
        };
        Self {
            masse: inhalt.map(|i| i.masse),
            bilder,
            gemeinsam,
            gezeigt: RefCell::default(),
            faden,
        }
    }

    /// Ausschnitt, den alle Clips gemeinsam haben.
    pub fn masse(&self) -> Option<Masse> {
        self.masse.filter(|_| !self.bilder.is_empty())
    }

    /// Clip, der tatsächlich gezeigt werden kann.
    pub fn ersatz(&self, clip: Clip) -> Option<Clip> {
        let lager = self.gemeinsam.lager();
        clip.ersatz(|c| self.bilder.contains_key(&c) && !lager.unlesbar.contains(&c))
    }

    /// Bildzahl eines Clips (0, wenn er fehlt).
    pub fn bilder(&self, clip: Clip) -> usize {
        self.bilder.get(&clip).copied().unwrap_or(0)
    }

    /// Das Fenster der als Nächstes gebrauchten Bilder festlegen, dringendstes zuerst.
    pub fn wuenschen(&self, wunsch: &[(Clip, usize)]) {
        let mut l = self.gemeinsam.lager();
        if l.wunsch == wunsch {
            return;
        }
        l.fertig.retain(|k, _| wunsch.contains(k));
        l.wunsch.clear();
        l.wunsch.extend_from_slice(wunsch);
        self.gemeinsam.signal.notify_one();
    }

    /// Ein fertiges Bild; `None`, solange es noch nicht da ist.
    pub fn holen(&self, schluessel: (Clip, usize)) -> Option<Bild> {
        let bild = self.gemeinsam.lager().fertig.get(&schluessel).cloned()?;
        let mut gezeigt = self.gezeigt.borrow_mut();
        gezeigt.push_back(bild.clone());
        if gezeigt.len() > GEZEIGT {
            gezeigt.pop_front();
        }
        Some(bild)
    }

    pub fn zahlen(&self) -> Zahlen {
        self.gemeinsam.lager().zahlen
    }

    /// Alle Dekodersitzungen ungültig machen, wie es nach dem Ruhezustand geschehen kann.
    #[doc(hidden)]
    pub fn stoeren(&self) {
        let mut l = self.gemeinsam.lager();
        l.stoeren = true;
        l.fertig.clear();
        self.gemeinsam.signal.notify_one();
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        self.gemeinsam.lager().ende = true;
        self.gemeinsam.signal.notify_one();
        if let Some(f) = self.faden.take() {
            let _ = f.join();
        }
    }
}

struct Dekoder {
    proben: Vec<CFRetained<CMSampleBuffer>>,
    sitzung: Option<CFRetained<VTDecompressionSession>>,
}

impl Drop for Dekoder {
    fn drop(&mut self) {
        if let Some(s) = self.sitzung.take() {
            // SAFETY: die Sitzung wird danach nicht mehr benutzt.
            unsafe { s.invalidate() };
        }
    }
}

/// Alle gepackten Bilder eines Films lesen, je eines pro Puffer.
fn laden(pfad: &Path) -> Option<Dekoder> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&pfad.to_string_lossy()));
    // SAFETY: gewöhnliche Aufrufe auf diesem Thread; alle Objekte leben bis zum Ende.
    let proben = unsafe {
        let asset = AVURLAsset::initWithURL_options(AVURLAsset::alloc(), &url, None);
        let video = AVMediaTypeVideo?;
        #[allow(deprecated)]
        let spuren = asset.tracksWithMediaType(video);
        let spur = spuren.firstObject()?;
        let leser = AVAssetReader::initWithAsset_error(AVAssetReader::alloc(), &asset).ok()?;
        // Ohne Einstellungen kommen die Bilder gepackt, wie sie in der Datei stehen.
        let ausgabe = AVAssetReaderTrackOutput::initWithTrack_outputSettings(
            AVAssetReaderTrackOutput::alloc(),
            &spur,
            None,
        );
        leser.addOutput(ausgabe.as_super());
        if !leser.startReading() {
            return None;
        }
        let mut proben = Vec::new();
        while let Some(puffer) = ausgabe.copyNextSampleBuffer() {
            let puffer: Retained<CMSampleBuffer> = puffer;
            if puffer.data_buffer().is_none() {
                continue;
            }
            for i in 0..puffer.num_samples() {
                let mut eins: *mut CMSampleBuffer = std::ptr::null_mut();
                let bereich = objc2_core_foundation::CFRange {
                    location: i,
                    length: 1,
                };
                if CMSampleBuffer::copy_sample_buffer_for_range(
                    None,
                    &puffer,
                    bereich,
                    NonNull::from(&mut eins),
                ) != 0
                {
                    return None;
                }
                proben.push(CFRetained::from_raw(NonNull::new(eins)?));
            }
        }
        proben
    };
    (!proben.is_empty()).then_some(Dekoder {
        proben,
        sitzung: None,
    })
}

fn sitzung_anlegen(probe: &CMSampleBuffer) -> Option<CFRetained<VTDecompressionSession>> {
    let format = CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32);
    let leer = verzeichnis(&[]);
    let ja = CFBoolean::new(true);
    // SAFETY: Systemkonstanten.
    let ziel = unsafe {
        verzeichnis(&[
            (kCVPixelBufferPixelFormatTypeKey, &**format as &CFType),
            (kCVPixelBufferIOSurfacePropertiesKey, leer.as_opaque()),
            (kCVPixelBufferMetalCompatibilityKey, ja),
        ])
    };
    // SAFETY: Formatbeschreibung aus der Probe, vollständige Zielangaben, Ausgabe über Block.
    unsafe {
        let beschreibung = probe.format_description()?;
        let mut s: *mut VTDecompressionSession = std::ptr::null_mut();
        let status = VTDecompressionSession::create(
            None,
            &beschreibung,
            None,
            Some(ziel.as_opaque()),
            std::ptr::null(),
            NonNull::from(&mut s),
        );
        if status != 0 {
            return None;
        }
        Some(CFRetained::from_raw(NonNull::new(s)?))
    }
}

fn ein_bild(
    sitzung: &VTDecompressionSession,
    probe: &CMSampleBuffer,
    srgb: &CFType,
) -> Option<Bild> {
    let ergebnis: Rc<RefCell<Option<CFRetained<CVImageBuffer>>>> = Rc::default();
    let ziel = ergebnis.clone();
    let block = RcBlock::new(
        move |status: i32, _: VTDecodeInfoFlags, bild: *mut CVImageBuffer, _: CMTime, _: CMTime| {
            if status == 0
                && let Some(bild) = NonNull::new(bild)
            {
                // SAFETY: gültiger Puffer, der über den Block hinaus gehalten wird.
                *ziel.borrow_mut() = Some(unsafe { CFRetained::retain(bild) });
            }
        },
    );
    // SAFETY: ohne Flag für asynchrones Dekodieren läuft der Block vor der Rückkehr.
    let status = unsafe {
        let status = sitzung.decode_frame_with_output_handler(
            probe,
            VTDecodeFrameFlags::empty(),
            std::ptr::null_mut(),
            RcBlock::as_ptr(&block),
        );
        sitzung.wait_for_asynchronous_frames();
        status
    };
    if status != 0 {
        return None;
    }
    let puffer = ergebnis.borrow_mut().take()?;
    let flaeche = CVPixelBufferGetIOSurface(Some(&puffer))?;
    // Die Flächen kehren wieder: nur beim ersten Mal setzen, sonst liest Core Animation
    // den Farbraum bei jedem Bild neu ein.
    // SAFETY: Systemkonstante als Schlüssel.
    if unsafe { flaeche.value(kIOSurfaceColorSpace) }.is_none() {
        // SAFETY: der Farbraum wird als Eigenschaftsliste hinterlegt, wie dokumentiert.
        unsafe { flaeche.set_value(kIOSurfaceColorSpace, srgb) };
    }
    Some(Bild { puffer, flaeche })
}

/// Film lesen und gleich eine Dekodersitzung dazu anlegen.
fn vorbereiten(pfad: &Path) -> Option<Dekoder> {
    let mut d = laden(pfad)?;
    d.sitzung = d.proben.first().and_then(|p| sitzung_anlegen(p));
    Some(d)
}

fn unlesbar(l: &mut Lager, ordner: &Path, clip: Clip) {
    eprintln!("Bär: {} ist unlesbar", datei(ordner, clip).display());
    l.unlesbar.insert(clip);
}

fn arbeiten(gemeinsam: &Gemeinsam, ordner: &Path, clips: &[Clip]) {
    // SAFETY: Systemkonstante.
    let srgb =
        CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).and_then(|f| f.property_list());
    let Some(srgb) = srgb else { return };
    let mut dekoder: HashMap<Clip, Dekoder> = HashMap::new();
    let mut l = gemeinsam.lager();
    loop {
        if l.ende {
            return;
        }
        if std::mem::take(&mut l.stoeren) {
            for s in dekoder.values().filter_map(|d| d.sitzung.as_deref()) {
                // SAFETY: der nächste Versuch scheitert und baut neu auf.
                unsafe { s.invalidate() };
            }
        }
        let jetzt = Instant::now();
        l.gescheitert.retain(|_, t| jetzt - *t < ERNEUT);
        let offen = l.wunsch.iter().copied().find(|k| {
            !l.fertig.contains_key(k)
                && !l.gescheitert.contains_key(k)
                && !l.unlesbar.contains(&k.0)
        });
        let Some((clip, index)) = offen else {
            // Im Leerlauf die übrigen Clips öffnen, damit ein Wechsel nie darauf wartet.
            let fehlt = (l.zahlen.dekodiert > 0)
                .then(|| {
                    clips
                        .iter()
                        .copied()
                        .find(|c| !dekoder.contains_key(c) && !l.unlesbar.contains(c))
                })
                .flatten();
            if let Some(clip) = fehlt {
                drop(l);
                let geladen = autoreleasepool(|_| vorbereiten(&datei(ordner, clip)));
                l = gemeinsam.lager();
                match geladen {
                    Some(d) => {
                        dekoder.insert(clip, d);
                    }
                    None => unlesbar(&mut l, ordner, clip),
                }
                continue;
            }
            l = if l.gescheitert.is_empty() {
                gemeinsam.signal.wait(l).unwrap_or_else(|e| e.into_inner())
            } else {
                gemeinsam
                    .signal
                    .wait_timeout(l, ERNEUT)
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            };
            continue;
        };
        drop(l);

        let mut neu_gebaut = 0;
        let mut lesbar = true;
        let start = Instant::now();
        let bild = autoreleasepool(|_| {
            if let std::collections::hash_map::Entry::Vacant(frei) = dekoder.entry(clip) {
                match vorbereiten(&datei(ordner, clip)) {
                    Some(d) => {
                        frei.insert(d);
                    }
                    None => lesbar = false,
                }
            }
            let d = dekoder.get_mut(&clip)?;
            let probe = d.proben.get(index)?.clone();
            // Zweiter Anlauf mit frischer Sitzung, falls die alte ungültig geworden ist.
            for _ in 0..2 {
                let hatte = d.sitzung.is_some();
                if !hatte {
                    d.sitzung = sitzung_anlegen(&probe);
                }
                if let Some(bild) = ein_bild(d.sitzung.as_deref()?, &probe, &srgb) {
                    return Some(bild);
                }
                if let Some(s) = d.sitzung.take() {
                    // SAFETY: die Sitzung wird verworfen.
                    unsafe { s.invalidate() };
                }
                neu_gebaut += u64::from(hatte);
            }
            None
        });
        let dauer = start.elapsed();

        l = gemeinsam.lager();
        l.zahlen.neuaufbauten += neu_gebaut;
        if !lesbar {
            unlesbar(&mut l, ordner, clip);
        }
        match bild {
            Some(bild) => {
                l.zahlen.dekodiert += 1;
                l.zahlen.zeit += dauer;
                l.zahlen.laengste = l.zahlen.laengste.max(dauer);
                // Inzwischen nicht mehr gewünschte Bilder gleich verwerfen.
                if l.wunsch.contains(&(clip, index)) {
                    l.fertig.insert((clip, index), bild);
                }
            }
            None => {
                l.gescheitert.insert((clip, index), Instant::now());
            }
        }
    }
}

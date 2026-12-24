//! Echte Cover: im Hintergrund laden und passend verkleinern, im Speicher behalten, sanft
//! einblenden. Bis dahin (oder wenn es keins gibt) steht ein gezeichnetes Motiv da.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use djqwen_app::logik::auftrag::Spur;
use djqwen_modell::{Kennung, Titel};
use djqwen_quellen::hauptfarben;
use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{
    AllocAnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::{NSAccessibility, NSAccessibilityImageRole, NSImage, NSResponder, NSView};
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSCache, NSObject, NSPoint, NSSize, NSString};
use objc2_image_io::{
    CGImageSource, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceShouldCacheImmediately,
    kCGImageSourceThumbnailMaxPixelSize,
};
use objc2_quartz_core::CAMediaTiming;
use objc2_quartz_core::{CATransition, kCAGravityResizeAspectFill, kCATransitionFade};

use super::app::App;
use super::cover::platzhalter;
use super::hilfen::{ns, ohne_animation, rect};

/// Kantenlängen in Pixeln: Listen, Raster, große Ansicht.
pub const KLEIN: u32 = 96;
pub const MITTEL: u32 = 400;
pub const GROSS: u32 = 960;

pub struct CoverIvars {
    /// Welches Cover hier gerade stehen soll.
    will: RefCell<Option<(Kennung, u32)>>,
}

define_class!(
    /// Quadratisches Cover; Klicks gehen an die Ansicht darunter.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQCover"]
    #[ivars = CoverIvars]
    pub struct CoverBild;

    impl CoverBild {
        #[unsafe(method_id(hitTest:))]
        fn treffer(&self, _p: NSPoint) -> Option<Retained<NSView>> {
            abfangen("hitTest", || -> Option<Retained<NSView>> {
            None
        }).unwrap_or(None)
        }
    }
);

impl CoverBild {
    pub fn neu(mtm: MainThreadMarker, radius: f64) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(CoverIvars {
            will: RefCell::default(),
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer.
        let v: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 40.0, 40.0)] };
        v.setWantsLayer(true);
        if let Some(e) = v.layer() {
            e.setCornerRadius(radius);
            e.setMasksToBounds(true);
            // SAFETY: Systemkonstante.
            e.setContentsGravity(unsafe { kCAGravityResizeAspectFill });
        }
        v.setAccessibilityElement(true);
        // SAFETY: Systemkonstante.
        v.setAccessibilityRole(Some(unsafe { NSAccessibilityImageRole }));
        v
    }

    fn inhalt(&self, bild: &NSImage, sanft: bool) {
        let Some(e) = self.layer() else { return };
        let objekt: &AnyObject = bild;
        if sanft {
            let t = CATransition::new();
            // SAFETY: Systemkonstante.
            t.setType(unsafe { kCATransitionFade });
            t.setDuration(0.25);
            e.addAnimation_forKey(&t, Some(&ns("einblenden")));
        }
        // SAFETY: ein NSImage ist als Ebeneninhalt erlaubt.
        ohne_animation(|| unsafe { e.setContents(Some(objekt)) });
    }

    fn will(&self) -> Option<(Kennung, u32)> {
        self.ivars().will.borrow().clone()
    }
}

/// CGImage ist unveränderlich und darf den Thread wechseln.
struct Fertig(CFRetained<CGImage>);

// SAFETY: CGImage ist laut Core Graphics unveränderlich und threadsicher.
unsafe impl Send for Fertig {}

/// Ein Bild in passender Größe entpacken (ImageIO, außerhalb des Hauptthreads).
fn entpacken(daten: &[u8], kante: u32) -> Option<CFRetained<CGImage>> {
    let daten = CFData::from_bytes(daten);
    // SAFETY: ohne Optionen.
    let quelle = unsafe { CGImageSource::with_data(&daten, None) }?;
    let ja: &CFType = CFBoolean::new(true);
    let groesse = CFNumber::new_i32(kante as i32);
    let groesse: &CFType = &groesse;
    // SAFETY: Systemkonstanten.
    let schluessel: [&CFString; 4] = unsafe {
        [
            kCGImageSourceCreateThumbnailFromImageAlways,
            kCGImageSourceCreateThumbnailWithTransform,
            kCGImageSourceShouldCacheImmediately,
            kCGImageSourceThumbnailMaxPixelSize,
        ]
    };
    let optionen = CFDictionary::from_slices(&schluessel, &[ja, ja, ja, groesse]);
    // SAFETY: die Werte passen zu den Schlüsseln.
    unsafe { quelle.thumbnail_at_index(0, Some(optionen.as_opaque())) }
}

/// Album und Kantenlänge eines Bildes.
type Schluessel = (Kennung, u32);

pub struct Bilder {
    lager: Retained<NSCache<NSString, NSImage>>,
    /// Alben ohne Cover.
    fehlt: RefCell<HashSet<Kennung>>,
    farben: RefCell<HashMap<Kennung, Vec<[u8; 3]>>>,
    unterwegs: RefCell<HashSet<Schluessel>>,
    wartende: RefCell<HashMap<Schluessel, Vec<Weak<CoverBild>>>>,
}

fn name(album: &str, kante: u32) -> Retained<NSString> {
    ns(&format!("{kante}|{album}"))
}

impl Default for Bilder {
    fn default() -> Self {
        // SAFETY: eine leere Ablage.
        let lager: Retained<NSCache<NSString, NSImage>> = unsafe { NSCache::new() };
        // SAFETY: NSCache ist threadsicher; Schlüssel und Werte haben die erklärten Typen.
        unsafe {
            lager.setCountLimit(900);
            lager.setTotalCostLimit(256 * 1024 * 1024);
        }
        Self {
            lager,
            fehlt: RefCell::default(),
            farben: RefCell::default(),
            unterwegs: RefCell::default(),
            wartende: RefCell::default(),
        }
    }
}

/// Was über die Farben eines Albumcovers bekannt ist.
pub enum Farben {
    Bekannt(Vec<[u8; 3]>),
    KeinCover,
    Unbekannt,
}

impl Bilder {
    pub fn farben(&self, album: &str) -> Farben {
        if let Some(f) = self.farben.borrow().get(album) {
            Farben::Bekannt(f.clone())
        } else if self.fehlt.borrow().contains(album) {
            Farben::KeinCover
        } else {
            Farben::Unbekannt
        }
    }

    /// Nach einem neuen Bestand oder geleertem Zwischenspeicher neu versuchen.
    pub fn vergessen(&self) {
        // SAFETY: Leeren ist immer erlaubt.
        unsafe { self.lager.removeAllObjects() };
        self.fehlt.borrow_mut().clear();
        self.farben.borrow_mut().clear();
    }

    /// Nur die Fehlschläge: etwa wenn die Netzsuche dazukommt.
    pub fn erneut_versuchen(&self) {
        self.fehlt.borrow_mut().clear();
    }
}

impl App {
    /// Das Cover eines Albums in `view` zeigen. Ohne Album steht das Motiv zu `ersatz`.
    pub fn cover_zeigen(
        self: &Rc<Self>,
        view: &CoverBild,
        album: Option<&Kennung>,
        ersatz: &str,
        kante: u32,
    ) {
        let soll = album.map(|a| (a.clone(), kante));
        if soll.is_some() && view.will() == soll {
            return;
        }
        *view.ivars().will.borrow_mut() = soll;
        let Some(album) = album else {
            view.inhalt(&platzhalter(ersatz), false);
            return;
        };
        // SAFETY: die Ablage hält nur NSImage.
        if let Some(b) = unsafe { self.bilder.lager.objectForKey(&name(album, kante)) } {
            view.inhalt(&b, false);
            return;
        }
        view.inhalt(&platzhalter(album), false);
        if self.anschluss().is_none() || self.bilder.fehlt.borrow().contains(album) {
            return;
        }
        let schluessel = (album.clone(), kante);
        {
            let mut w = self.bilder.wartende.borrow_mut();
            let liste = w.entry(schluessel).or_default();
            liste.retain(|v| v.load().is_some());
            liste.push(Weak::from_retained(&objc2::Message::retain(view)));
        }
        self.cover_laden(album.clone(), kante);
    }

    /// Cover und Farben im Hintergrund holen, falls noch nicht unterwegs.
    pub fn cover_laden(self: &Rc<Self>, album: Kennung, kante: u32) {
        let Some(anschluss) = self.anschluss().cloned() else {
            return;
        };
        if self.bilder.fehlt.borrow().contains(&album)
            || !self
                .bilder
                .unterwegs
                .borrow_mut()
                .insert((album.clone(), kante))
        {
            return;
        }
        let Some(daten) = self.katalog().album(&album).cloned() else {
            self.bilder.unterwegs.borrow_mut().remove(&(album, kante));
            return;
        };
        let farben_fehlen = !self.bilder.farben.borrow().contains_key(&album);
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Bild,
            move || {
                let quelle = djqwen_modell::QuellenArt::zerlegen(&daten.id)
                    .and_then(|(art, _)| anschluss.wiederherstellen(art).ok());
                let roh = anschluss.covers.cover(quelle.as_deref(), &daten, kante)?;
                let bild = entpacken(&roh, kante)?;
                let farben = farben_fehlen.then(|| hauptfarben(&roh)).flatten();
                Some((Fertig(bild), farben))
            },
            move |ergebnis| {
                if let Some(app) = app.upgrade() {
                    app.cover_da(album, kante, ergebnis);
                }
            },
        );
    }

    #[allow(clippy::type_complexity)]
    fn cover_da(
        self: &Rc<Self>,
        album: Kennung,
        kante: u32,
        ergebnis: Option<Option<(Fertig, Option<Vec<[u8; 3]>>)>>,
    ) {
        let schluessel = (album.clone(), kante);
        self.bilder.unterwegs.borrow_mut().remove(&schluessel);
        let wartende: Vec<Retained<CoverBild>> = self
            .bilder
            .wartende
            .borrow_mut()
            .remove(&schluessel)
            .unwrap_or_default()
            .iter()
            .filter_map(Weak::load)
            .filter(|v| v.will().as_ref() == Some(&schluessel))
            .collect();
        match ergebnis {
            // Überholt und verworfen: wer es noch zeigt, fragt erneut.
            None => {
                for v in wartende {
                    *v.ivars().will.borrow_mut() = None;
                    self.cover_zeigen(&v, Some(&album), &album, kante);
                }
            }
            Some(None) => {
                self.bilder.fehlt.borrow_mut().insert(album.clone());
                self.farben_geaendert(&album);
            }
            Some(Some((Fertig(bild), farben))) => {
                let groesse = NSSize::new(
                    CGImage::width(Some(&bild)) as f64,
                    CGImage::height(Some(&bild)) as f64,
                );
                let bild = NSImage::initWithCGImage_size(NSImage::alloc(), &bild, groesse);
                let kosten = (groesse.width * groesse.height) as usize * 4;
                // SAFETY: Schlüssel und Wert haben die Typen des Lagers.
                unsafe {
                    self.bilder
                        .lager
                        .setObject_forKey_cost(&bild, &name(&album, kante), kosten);
                }
                let sanft = !self.hilfen().ruhig;
                for v in wartende {
                    v.inhalt(&bild, sanft);
                }
                if let Some(f) = farben {
                    self.bilder.farben.borrow_mut().insert(album.clone(), f);
                    self.farben_geaendert(&album);
                }
            }
        }
    }

    /// Das Cover eines Titels für die Anzeige am Pult; ohne Cover das gezeichnete Motiv.
    pub fn pultcover(self: &Rc<Self>, t: &Titel) -> Retained<NSImage> {
        let Some(album) = &t.album_id else {
            return platzhalter(&t.id);
        };
        // SAFETY: die Ablage hält nur NSImage.
        if let Some(b) = unsafe { self.bilder.lager.objectForKey(&name(album, MITTEL)) } {
            return b;
        }
        self.cover_laden(album.clone(), MITTEL);
        platzhalter(album)
    }

    /// Wie viele Cover noch unterwegs sind (für Aufnahmen und Selbsttest).
    pub fn cover_offen(&self) -> usize {
        self.bilder.unterwegs.borrow().len()
    }
}

//! Wiederverwendbare Zeilen und Albumkacheln für Listen, Raster und Seiten.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use djqwen_app::logik::katalog::{album_kuenstler, album_titel, album_zeile};
use djqwen_modell::{Album, Kennung};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSColor, NSFontWeightMedium, NSFontWeightRegular, NSImageView, NSResponder,
    NSTableCellView, NSTextAlignment, NSTextField, NSUserInterfaceItemIdentification, NSView,
};
use objc2_foundation::NSObject;

use super::app::{App, Schwach};
use super::bilder::{CoverBild, MITTEL};
use super::hilfen::{Fueller, Knopf, flaechenknopf, kontextmenue, ns, rect, schrift, symbol, text};

/// Was eine Zeile zeigt.
#[derive(Default)]
pub struct Inhalt<'a> {
    pub haupt: &'a str,
    pub unter: Option<&'a str>,
    pub rechts: Option<&'a str>,
    /// Titelnummer in eigener, rechtsbündiger Spalte; leer hält nur den Platz.
    pub nummer: Option<&'a str>,
    /// SF-Symbol vor dem Text.
    pub zeichen: Option<&'a str>,
    /// Kantenlänge des Covers; 0 = ohne.
    pub cover: f64,
    pub betont: bool,
}

pub struct ZelleIvars {
    cover: Retained<CoverBild>,
    zeichen: Retained<NSImageView>,
    haupt: Retained<NSTextField>,
    unter: Retained<NSTextField>,
    rechts: Retained<NSTextField>,
    nummer: Retained<NSTextField>,
    kante: Cell<f64>,
}

define_class!(
    #[unsafe(super(NSTableCellView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQZelle"]
    #[ivars = ZelleIvars]
    pub struct Zelle;

    impl Zelle {
        #[unsafe(method(isFlipped))]
        fn ist_gespiegelt(&self) -> bool {
            true
        }

        #[unsafe(method(layout))]
        fn layout_(&self) {
            abfangen("layout", || {
            // SAFETY: Weiterreichen an NSTableCellView.
            let () = unsafe { msg_send![super(self), layout] };
            self.ordnen();
        });
        }
    }
);

impl Zelle {
    pub fn neu(mtm: MainThreadMarker, kennung: &str) -> Retained<Self> {
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let normal = unsafe { NSFontWeightRegular };
        let feld = |groesse: f64, farbe: &NSColor| text(mtm, "", groesse, normal, farbe);
        let zeichen = NSImageView::new(mtm);
        let this = Self::alloc(mtm).set_ivars(ZelleIvars {
            cover: CoverBild::neu(mtm, 4.0),
            zeichen,
            haupt: feld(13.0, &NSColor::labelColor()),
            unter: feld(11.0, &NSColor::secondaryLabelColor()),
            rechts: feld(12.0, &NSColor::secondaryLabelColor()),
            nummer: feld(12.0, &NSColor::secondaryLabelColor()),
            kante: Cell::new(0.0),
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer.
        let z: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 100.0, 28.0)] };
        z.setIdentifier(Some(&ns(kennung)));
        let i = z.ivars();
        i.rechts.setAlignment(NSTextAlignment::Right);
        i.nummer.setAlignment(NSTextAlignment::Right);
        // Das Cover schmückt nur; vorgelesen wird der Text.
        i.cover.setAccessibilityElement(false);
        for v in [
            &**i.cover as &NSView,
            &i.zeichen,
            &i.haupt,
            &i.unter,
            &i.rechts,
            &i.nummer,
        ] {
            z.addSubview(v);
        }
        // SAFETY: das Feld ist Kind der Zelle; so passt sich die Farbe der Auswahl an.
        unsafe { z.setTextField(Some(&i.haupt)) };
        z
    }

    pub fn cover(&self) -> &CoverBild {
        &self.ivars().cover
    }

    pub fn setzen(&self, inhalt: &Inhalt) {
        let i = self.ivars();
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, mittel) = unsafe { (NSFontWeightRegular, NSFontWeightMedium) };
        i.haupt.setStringValue(&ns(inhalt.haupt));
        i.haupt.setFont(Some(&schrift(
            13.0,
            if inhalt.betont { mittel } else { normal },
        )));
        i.haupt.setToolTip(Some(&ns(inhalt.haupt)));
        for (feld, wert) in [(&i.unter, inhalt.unter), (&i.rechts, inhalt.rechts)] {
            feld.setHidden(wert.is_none());
            feld.setStringValue(&ns(wert.unwrap_or_default()));
        }
        let bild = inhalt.zeichen.and_then(|n| symbol(n, 11.0, mittel));
        i.zeichen.setHidden(bild.is_none());
        i.zeichen.setImage(bild.as_deref());
        i.nummer.setHidden(inhalt.nummer.is_none());
        i.nummer
            .setStringValue(&ns(inhalt.nummer.unwrap_or_default()));
        i.kante.set(inhalt.cover);
        i.cover.setHidden(inhalt.cover <= 0.0);
        self.setNeedsLayout(true);
    }

    fn ordnen(&self) {
        let i = self.ivars();
        let g = self.bounds().size;
        let mut x = 0.0;
        if !i.nummer.isHidden() {
            let y = ((g.height - 16.0) / 2.0).round();
            // Läuft der Titel, steht der Lautsprecher anstelle der Nummer.
            if i.zeichen.isHidden() {
                i.nummer.setFrame(rect(0.0, y, 28.0, 16.0));
            } else {
                i.zeichen.setFrame(rect(10.0, y, 18.0, 16.0));
                i.nummer.setFrame(rect(0.0, 0.0, 0.0, 0.0));
            }
            x = 40.0;
        }
        let k = i.kante.get();
        if k > 0.0 {
            i.cover
                .setFrame(rect(x, ((g.height - k) / 2.0).round(), k, k));
            x += k + 8.0;
        }
        if !i.zeichen.isHidden() && i.nummer.isHidden() {
            i.zeichen
                .setFrame(rect(x, ((g.height - 16.0) / 2.0).round(), 18.0, 16.0));
            x += 22.0;
        }
        let rechts = if i.rechts.isHidden() {
            0.0
        } else {
            let b = i
                .rechts
                .intrinsicContentSize()
                .width
                .ceil()
                .min(g.width / 2.0)
                + 4.0;
            i.rechts.setFrame(rect(
                g.width - b,
                ((g.height - 16.0) / 2.0).round(),
                b,
                16.0,
            ));
            b + 8.0
        };
        let breite = g.width - x - rechts;
        if i.unter.isHidden() {
            i.haupt
                .setFrame(rect(x, ((g.height - 17.0) / 2.0).round(), breite, 17.0));
        } else {
            let oben = ((g.height - 32.0) / 2.0).round();
            i.haupt.setFrame(rect(x, oben, breite, 17.0));
            i.unter.setFrame(rect(x, oben + 17.0, breite, 15.0));
        }
    }
}

/// Maße einer Albumkachel.
pub const TAFEL: (f64, f64) = (176.0, 214.0);

pub struct TafelIvars {
    /// Mit Knopf und Menü geteilt.
    album: Rc<RefCell<Option<Kennung>>>,
    cover: Retained<CoverBild>,
    titel: Retained<NSTextField>,
    unter: Retained<NSTextField>,
    knopf: Retained<Knopf>,
    _menue: Retained<Fueller>,
}

define_class!(
    /// Cover, Albumtitel und Unterzeile; ein Klick öffnet die Albumseite.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQAlbumTafel"]
    #[ivars = TafelIvars]
    pub struct Tafel;

    impl Tafel {
        #[unsafe(method(isFlipped))]
        fn ist_gespiegelt(&self) -> bool {
            true
        }
    }
);

impl Tafel {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, mittel) = unsafe { (NSFontWeightRegular, NSFontWeightMedium) };
        // Der Klick und das Menü lesen, welches Album die Kachel gerade zeigt.
        let album: Rc<RefCell<Option<Kennung>>> = Rc::default();
        let (a, p) = (album.clone(), app.clone());
        let knopf = flaechenknopf(mtm, "Album öffnen", move || {
            let id = a.borrow().clone();
            if let (Some(app), Some(id)) = (p.upgrade(), id) {
                app.zeigen(djqwen_app::logik::navigation::Ansicht::Album(id));
            }
        });
        let (a, p) = (album.clone(), app);
        let (menue, fueller) = kontextmenue(mtm, move |m| {
            let id = a.borrow().clone();
            if let (Some(app), Some(id)) = (p.upgrade(), id) {
                app.albummenue(m, &id);
            }
        });
        // SAFETY: ein gewöhnliches Kontextmenü.
        unsafe {
            knopf.setMenu(Some(&menue));
        }
        let this = Self::alloc(mtm).set_ivars(TafelIvars {
            album,
            cover: CoverBild::neu(mtm, 10.0),
            titel: text(mtm, "", 13.0, mittel, &NSColor::labelColor()),
            unter: text(mtm, "", 11.0, normal, &NSColor::secondaryLabelColor()),
            knopf,
            _menue: fueller,
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer.
        let t: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, TAFEL.0, TAFEL.1)] };
        let i = t.ivars();
        i.cover.setAccessibilityElement(false);
        for v in [&**i.cover as &NSView, &i.titel, &i.unter, &i.knopf] {
            t.addSubview(v);
        }
        let b = TAFEL.0 - 16.0;
        i.cover.setFrame(rect(8.0, 4.0, b, b));
        i.titel.setFrame(rect(6.0, b + 10.0, b + 4.0, 17.0));
        i.unter.setFrame(rect(6.0, b + 28.0, b + 4.0, 15.0));
        i.knopf.setFrame(rect(0.0, 0.0, TAFEL.0, TAFEL.1));
        t
    }

    pub fn zeigen(&self, app: &Rc<App>, album: &Album, mit_kuenstler: bool) {
        let i = self.ivars();
        *i.album.borrow_mut() = Some(album.id.clone());
        let titel = album_titel(album);
        let unter = if mit_kuenstler {
            album_zeile(album)
        } else {
            let mut teile: Vec<String> = album.jahr.map(|j| j.to_string()).into_iter().collect();
            teile.extend((!album.zusatz.is_empty()).then(|| album.zusatz.clone()));
            teile.join(" · ")
        };
        i.titel.setStringValue(&ns(titel));
        i.unter.setStringValue(&ns(&unter));
        i.titel.setToolTip(Some(&ns(titel)));
        i.knopf.setAccessibilityLabel(Some(&ns(&format!(
            "Album {titel} von {}",
            album_kuenstler(album)
        ))));
        app.cover_zeigen(&i.cover, Some(&album.id), &album.id, MITTEL);
    }
}

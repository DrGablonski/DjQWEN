//! ⌘I: alle Angaben zu einem Titel mit großem Cover.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use djqwen_app::logik::katalog::{albumname, kuenstlername, titelname};
use djqwen_app::logik::text::{komma, zeit};
use djqwen_modell::{Analyse, Kennung, Titel};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSBackingStoreType, NSColor, NSFontWeightBold, NSFontWeightRegular, NSPanel,
    NSScrollView, NSTextAlignment, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSSize};

use super::app::{App, Schwach};
use super::bilder::{CoverBild, GROSS};
use super::hilfen::{Rahmen, absatz, hoehe, ns, rect, text};

const BREITE: f64 = 360.0;
const COVER: f64 = 240.0;

pub struct InfosIvars {
    app: Schwach,
    fenster: OnceCell<(Retained<NSPanel>, Retained<Rahmen>)>,
    titel: RefCell<Option<Kennung>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQInfos"]
    #[ivars = InfosIvars]
    pub struct Infos;

    unsafe impl NSObjectProtocol for Infos {}
);

impl Infos {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(InfosIvars {
            app,
            fenster: OnceCell::new(),
            titel: RefCell::default(),
        });
        // SAFETY: init von NSObject.
        unsafe { msg_send![super(this), init] }
    }

    pub fn fenster(&self) -> Option<Retained<NSWindow>> {
        self.ivars()
            .fenster
            .get()
            .map(|(f, _)| Retained::into_super(f.clone()))
    }

    pub fn schliessen(&self) {
        if let Some((f, _)) = self.ivars().fenster.get() {
            f.close();
        }
    }

    pub fn zeigen(&self, id: &Kennung) {
        let neu = self.ivars().fenster.get().is_none();
        let (fenster, _) = self.ivars().fenster.get_or_init(|| self.bauen());
        *self.ivars().titel.borrow_mut() = Some(id.clone());
        self.fuellen();
        if neu {
            fenster.center();
        }
        let pruefen = self
            .ivars()
            .app
            .upgrade()
            .is_some_and(|a| a.optionen.pruefbetrieb());
        if pruefen {
            fenster.orderBack(None);
        } else {
            fenster.makeKeyAndOrderFront(None);
        }
    }

    /// Favorit oder Bestand haben sich geändert.
    pub fn auffrischen(&self) {
        if self
            .ivars()
            .fenster
            .get()
            .is_some_and(|(f, _)| f.isVisible())
        {
            self.fuellen();
        }
    }

    fn bauen(&self) -> (Retained<NSPanel>, Retained<Rahmen>) {
        let mtm = MainThreadMarker::from(self);
        let fenster = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            rect(0.0, 0.0, BREITE, 600.0),
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: wir halten das Fenster selbst.
        unsafe { fenster.setReleasedWhenClosed(false) };
        fenster.setTitle(&ns("Infos"));
        fenster.setContentMinSize(NSSize::new(BREITE, 320.0));
        fenster.setContentMaxSize(NSSize::new(BREITE, 900.0));
        fenster.setHidesOnDeactivate(false);
        let blatt = Rahmen::neu(mtm);
        let rollen = NSScrollView::new(mtm);
        rollen.setDocumentView(Some(&blatt));
        rollen.setHasVerticalScroller(true);
        rollen.setAutohidesScrollers(true);
        rollen.setDrawsBackground(false);
        fenster.setContentView(Some(&rollen));
        (fenster, blatt)
    }

    fn fuellen(&self) {
        let (Some((fenster, blatt)), Some(app)) =
            (self.ivars().fenster.get(), self.ivars().app.upgrade())
        else {
            return;
        };
        let katalog = app.katalog();
        let id = self.ivars().titel.borrow().clone();
        let Some(t) = id.and_then(|i| katalog.titel(&i).cloned()) else {
            fenster.orderOut(None);
            return;
        };
        // Die Analyse aus dem Katalog; die Mediathek hält dieselben Werte.
        let analyse = katalog.analyse(&t.id);
        self.blatt_fuellen(&app, blatt, &t, analyse.as_deref());
    }

    fn blatt_fuellen(&self, app: &Rc<App>, blatt: &Rahmen, t: &Titel, a: Option<&Analyse>) {
        let mtm = app.mtm;
        for kind in blatt.subviews().iter() {
            kind.removeFromSuperview();
        }
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, fett) = unsafe { (NSFontWeightRegular, NSFontWeightBold) };
        let haupt = NSColor::labelColor();
        let neben = NSColor::secondaryLabelColor();
        let innen = BREITE - 40.0;
        let cover = CoverBild::neu(mtm, 10.0);
        cover.setAccessibilityLabel(Some(&ns(&format!("Cover von {}", albumname(t)))));
        cover.setFrame(rect((BREITE - COVER) / 2.0, 20.0, COVER, COVER));
        app.cover_zeigen(&cover, t.album_id.as_ref(), &t.id, GROSS);
        blatt.addSubview(&cover);
        let mut y = 20.0 + COVER + 14.0;
        for (inhalt, groesse, gewicht, farbe) in [
            (titelname(t), 17.0, fett, &haupt),
            (kuenstlername(t), 13.0, normal, &neben),
        ] {
            let f = absatz(mtm, inhalt, groesse, gewicht, farbe);
            f.setAlignment(NSTextAlignment::Center);
            f.setSelectable(true);
            let h = hoehe(&f, innen);
            f.setFrame(rect(20.0, y, innen, h));
            blatt.addSubview(&f);
            y += h + 4.0;
        }
        y += 10.0;
        let katalog = app.katalog();
        let album = t.album_id.as_deref().and_then(|i| katalog.album(i));
        let nummer = t.nummer.map(|n| match t.scheibe {
            Some(s) if s > 1 => format!("{n} (CD {s})"),
            _ => n.to_string(),
        });
        let tonart = katalog
            .tonart(t)
            .map(|k| format!("{} ({})", k.name(), k.camelot()));
        let lufs = a
            .map(|a| a.lufs)
            .filter(|l| l.is_finite() && *l != 0.0)
            .or(t.lufs)
            .map(|l| format!("{} LUFS", komma(l, 1)));
        let genres = (!t.genres.is_empty()).then(|| t.genres.join(", "));
        let quelle = t.quelle().map(|q| q.name().to_owned());
        let angaben: [(&str, Option<String>); 13] = [
            ("Album", Some(albumname(t).to_owned())),
            (
                "Albumkünstler",
                album.map(|a| a.kuenstler.clone()).filter(|s| !s.is_empty()),
            ),
            ("Nummer", nummer),
            ("Jahr", t.jahr.map(|j| j.to_string())),
            ("Genre", genres),
            ("Länge", (t.dauer > 0.0).then(|| zeit(t.dauer))),
            (
                "Format",
                (!t.format.is_empty()).then(|| t.format.to_uppercase()),
            ),
            ("BPM", katalog.bpm(t).map(|b| format!("{b:.0}"))),
            ("Tonart", tonart),
            ("Lautheit", lufs),
            ("Quelle", quelle),
            ("Gespielt", Some(format!("{}-mal", t.gespielt))),
            (
                "Favorit",
                Some(if t.favorit { "Ja" } else { "Nein" }.into()),
            ),
        ];
        for (name, wert) in angaben {
            let n = text(mtm, name, 12.0, normal, &neben);
            n.setAlignment(NSTextAlignment::Right);
            n.setFrame(rect(20.0, y, 100.0, 16.0));
            let w = absatz(
                mtm,
                wert.as_deref().unwrap_or("Unbekannt"),
                12.0,
                normal,
                if wert.is_some() { &haupt } else { &neben },
            );
            w.setSelectable(true);
            w.setAccessibilityLabel(Some(&ns(&format!(
                "{name}: {}",
                wert.as_deref().unwrap_or("unbekannt")
            ))));
            let h = hoehe(&w, innen - 110.0).max(16.0);
            w.setFrame(rect(130.0, y, innen - 110.0, h));
            blatt.addSubview(&n);
            blatt.addSubview(&w);
            y += h + 6.0;
        }
        let hoch = y + 14.0;
        blatt.setFrameSize(NSSize::new(BREITE, hoch));
        if !fenster_passt(blatt, hoch)
            && let Some(f) = blatt.window()
        {
            f.setContentSize(NSSize::new(BREITE, hoch.min(900.0)));
        }
    }
}

fn fenster_passt(blatt: &Rahmen, hoch: f64) -> bool {
    blatt
        .window()
        .and_then(|w| w.contentView())
        .is_some_and(|v| v.bounds().size.height >= hoch)
}

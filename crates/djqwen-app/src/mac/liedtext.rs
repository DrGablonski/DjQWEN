//! Der Songtext, klein im Inspektor und groß auf der Bühne: mitlaufend mit anklickbaren
//! Zeilen, sonst als ruhiger Fließtext. Fehlt er, steht das da.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use djqwen_modell::{Kennung, Liedtext};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSAnimatablePropertyContainer, NSAnimationContext, NSColor, NSEvent,
    NSFontWeightBold, NSFontWeightRegular, NSFontWeightSemibold, NSResponder, NSScrollView,
    NSTextField, NSView,
};
use objc2_foundation::{NSArray, NSNumber, NSObject, NSPoint, NSSize};

use super::app::{App, Schwach};
use super::hilfen::{Knopf, Rahmen, absatz, flaechenknopf, hoehe, ns, rect, schrift};

/// So lange ruht das Mitlaufen, nachdem jemand selbst gerollt hat.
const RUHE: Duration = Duration::from_secs(4);
const RAND: f64 = 16.0;

pub struct RollerIvars {
    zuletzt: Cell<Option<Instant>>,
}

define_class!(
    /// Rollfläche, die sich merkt, wann von Hand gerollt wurde.
    #[unsafe(super(NSScrollView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQTextRoller"]
    #[ivars = RollerIvars]
    pub struct Roller;

    impl Roller {
        #[unsafe(method(scrollWheel:))]
        fn rad(&self, e: &NSEvent) {
            abfangen("scrollWheel", || -> () {
            self.ivars().zuletzt.set(Some(Instant::now()));
            // SAFETY: Weiterreichen an NSScrollView.
            unsafe { msg_send![super(self), scrollWheel: e] }
        });
        }
    }
);

struct Zeile {
    feld: Retained<NSTextField>,
    knopf: Retained<Knopf>,
}

enum Inhalt {
    Zeilen(Vec<Zeile>),
    Absaetze(Vec<Retained<NSTextField>>),
}

pub struct Liedansicht {
    app: Schwach,
    /// Auf der Bühne: große Zeilen, fernere blasser und unscharf.
    gross: bool,
    pub rollen: Retained<Roller>,
    blatt: Retained<Rahmen>,
    inhalt: RefCell<Inhalt>,
    herkunft: RefCell<Option<Retained<NSTextField>>>,
    /// Zu welchem Titel was gezeigt wird (`false`: noch unterwegs).
    gezeigt: RefCell<Option<(Kennung, bool)>>,
    text: RefCell<Option<Liedtext>>,
    aktiv: Cell<Option<usize>>,
    folgt: Cell<bool>,
    breite: Cell<f64>,
}

impl Liedansicht {
    pub fn neu(mtm: MainThreadMarker, app: Schwach, gross: bool) -> Self {
        let this = Roller::alloc(mtm).set_ivars(RollerIvars {
            zuletzt: Cell::new(None),
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer.
        let rollen: Retained<Roller> =
            unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 280.0, 300.0)] };
        let blatt = Rahmen::neu(mtm);
        rollen.setDocumentView(Some(&blatt));
        rollen.setHasVerticalScroller(true);
        rollen.setDrawsBackground(false);
        rollen.setAutomaticallyAdjustsContentInsets(false);
        rollen.setAccessibilityLabel(Some(&ns("Songtext")));
        Self {
            app,
            gross,
            rollen,
            blatt,
            inhalt: RefCell::new(Inhalt::Absaetze(Vec::new())),
            herkunft: RefCell::default(),
            gezeigt: RefCell::default(),
            text: RefCell::default(),
            aktiv: Cell::new(None),
            folgt: Cell::new(true),
            breite: Cell::new(0.0),
        }
    }

    pub fn ordnen(&self, r: objc2_foundation::NSRect) {
        self.rollen.setFrame(r);
        if (self.breite.get() - r.size.width).abs() > 0.5 {
            self.breite.set(r.size.width);
            self.ordnen_inhalt();
            self.aktiv.set(None);
        }
    }

    /// Alles neu bauen, auch wenn der Titel derselbe ist.
    pub fn vergessen(&self) {
        *self.gezeigt.borrow_mut() = None;
    }

    /// Je Bild: passt der Text zum Titel, und welche Zeile ist dran?
    pub fn stand(&self, app: &Rc<App>, position: f64) {
        let titel = app.aktuell();
        let text = titel.as_ref().map(|t| app.liedtext(t));
        let schluessel = titel
            .as_ref()
            .map(|t| (t.id.clone(), text.as_ref().is_some_and(Option::is_some)));
        if *self.gezeigt.borrow() != schluessel || schluessel.is_none() && self.leer() {
            *self.gezeigt.borrow_mut() = schluessel;
            self.bauen(app, text.flatten());
        }
        self.mitlaufen(app, position);
    }

    fn leer(&self) -> bool {
        self.blatt.subviews().is_empty()
    }

    /// `text`: `None` = noch unterwegs oder kein Titel, `Some(None)` = es gibt keinen.
    fn bauen(&self, app: &Rc<App>, text: Option<Option<Liedtext>>) {
        let mtm = app.mtm;
        for v in self.blatt.subviews().iter() {
            v.removeFromSuperview();
        }
        *self.herkunft.borrow_mut() = None;
        self.aktiv.set(None);
        self.folgt.set(true);
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, halb) = unsafe { (NSFontWeightRegular, NSFontWeightSemibold) };
        let haupt = NSColor::labelColor();
        let neben = NSColor::secondaryLabelColor();
        let zeilengroesse = self.zeilengroesse();
        let fliess = if self.gross { 22.0 } else { 15.0 };
        let hinweis = |oben: &str, klein: &str| {
            let mut v = vec![absatz(mtm, oben, 17.0, halb, &haupt)];
            if !klein.is_empty() {
                v.push(absatz(mtm, klein, 12.0, normal, &neben));
            }
            v
        };
        let herkunft = text
            .as_ref()
            .and_then(Option::as_ref)
            .map(|t| t.herkunft.clone())
            .filter(|h| !h.is_empty());
        let inhalt = match &text {
            None if app.aktuell().is_none() => Inhalt::Absaetze(hinweis("Es läuft nichts.", "")),
            None => Inhalt::Absaetze(hinweis("Text wird gesucht …", "")),
            Some(Some(t)) if t.instrumental => Inhalt::Absaetze(hinweis(
                "Instrumental",
                "In diesem Stück wird nicht gesungen.",
            )),
            Some(Some(t)) if t.mitlaufend() => Inhalt::Zeilen(
                t.zeilen
                    .iter()
                    .map(|z| {
                        let wort = if z.text.trim().is_empty() {
                            "♪"
                        } else {
                            z.text.trim()
                        };
                        let farbe = if self.gross { &haupt } else { &neben };
                        let feld = absatz(mtm, wort, zeilengroesse, halb, farbe);
                        feld.setAccessibilityElement(false);
                        let (a, ab) = (self.app.clone(), z.ab);
                        let knopf = flaechenknopf(mtm, wort, move || {
                            if let (Some(app), Some(ab)) = (a.upgrade(), ab) {
                                app.springen_zu(ab);
                            }
                        });
                        knopf.setToolTip(Some(&ns("Hierhin springen")));
                        knopf.setEnabled(z.ab.is_some());
                        Zeile { feld, knopf }
                    })
                    .collect(),
            ),
            Some(Some(t)) if !t.zeilen.is_empty() => {
                // Zeilen bleiben Zeilen, Leerzeilen trennen Strophen.
                let ganz: Vec<&str> = t.zeilen.iter().map(|z| z.text.trim_end()).collect();
                Inhalt::Absaetze(
                    ganz.split(|z| z.is_empty())
                        .filter(|s| !s.is_empty())
                        .map(|s| absatz(mtm, &s.join("\n"), fliess, normal, &haupt))
                        .collect(),
                )
            }
            _ => Inhalt::Absaetze(hinweis(
                "Kein Text gefunden",
                if app.vorgaben.borrow().netzsuche || app.anschluss().is_none() {
                    ""
                } else {
                    "Die Suche im Netz kannst du unter Einstellungen › Extras erlauben."
                },
            )),
        };
        match &inhalt {
            Inhalt::Zeilen(z) => {
                for z in z {
                    self.blatt.addSubview(&z.feld);
                    self.blatt.addSubview(&z.knopf);
                }
            }
            Inhalt::Absaetze(a) => {
                for a in a {
                    a.setSelectable(true);
                    self.blatt.addSubview(a);
                }
            }
        }
        if let Some(h) = herkunft {
            let feld = absatz(mtm, &format!("Quelle: {h}"), 11.0, normal, &neben);
            self.blatt.addSubview(&feld);
            *self.herkunft.borrow_mut() = Some(feld);
        }
        *self.inhalt.borrow_mut() = inhalt;
        *self.text.borrow_mut() = text.flatten();
        self.ordnen_inhalt();
        self.zeichnen_zeilen(app, None);
        let c = self.rollen.contentView();
        c.scrollToPoint(NSPoint::new(0.0, 0.0));
        self.rollen.reflectScrolledClipView(&c);
    }

    fn zeilengroesse(&self) -> f64 {
        if !self.gross {
            19.0
        } else if self.breite.get() < 420.0 {
            24.0
        } else {
            34.0
        }
    }

    /// Schrift, Deckung und Schärfe aller Zeilen nach ihrem Abstand zur laufenden.
    fn zeichnen_zeilen(&self, app: &App, aktiv: Option<usize>) {
        let inhalt = self.inhalt.borrow();
        let Inhalt::Zeilen(zeilen) = &*inhalt else {
            return;
        };
        // SAFETY: Systemkonstanten.
        let (halb, fett) = unsafe { (NSFontWeightSemibold, NSFontWeightBold) };
        let groesse = self.zeilengroesse();
        let h = app.hilfen();
        let unscharf = self.gross && !h.ruhig && !h.kontrast;
        for (i, z) in zeilen.iter().enumerate() {
            let an = aktiv == Some(i);
            z.feld
                .setFont(Some(&schrift(groesse, if an { fett } else { halb })));
            if !self.gross {
                let farbe = if an {
                    NSColor::labelColor()
                } else {
                    NSColor::secondaryLabelColor()
                };
                z.feld.setTextColor(Some(&farbe));
                continue;
            }
            // Ohne laufende Zeile (vor dem ersten Wort) zählt der Anfang.
            let abstand = aktiv.map_or(i + 1, |a| a.abs_diff(i));
            let deckung = match abstand {
                0 => 1.0,
                _ if h.kontrast => 0.75,
                1 => 0.55,
                2 => 0.4,
                _ => 0.28,
            };
            z.feld.setAlphaValue(deckung);
            let radius = if unscharf {
                (abstand.min(4) as f64 - 1.0).max(0.0) * 0.9
            } else {
                0.0
            };
            weichzeichnen(&z.feld, radius);
        }
    }

    fn ordnen_inhalt(&self) {
        let breite = self.rollen.contentSize().width.max(120.0);
        let b = breite - 2.0 * RAND;
        let mut y = 8.0;
        let setzen = |feld: &NSTextField, y: f64| {
            feld.setPreferredMaxLayoutWidth(b);
            let h = hoehe(feld, b);
            feld.setFrame(rect(RAND, y, b, h));
            h
        };
        match &*self.inhalt.borrow() {
            Inhalt::Zeilen(zeilen) => {
                for (i, z) in zeilen.iter().enumerate() {
                    // Fett braucht mehr Platz; damit rechnen, sonst springt der Umbruch.
                    let aktiv = self.aktiv.get() == Some(i);
                    // SAFETY: Systemkonstanten.
                    let (halb, fett) = unsafe { (NSFontWeightSemibold, NSFontWeightBold) };
                    z.feld.setFont(Some(&schrift(self.zeilengroesse(), fett)));
                    let h = setzen(&z.feld, y);
                    if !aktiv {
                        z.feld.setFont(Some(&schrift(self.zeilengroesse(), halb)));
                    }
                    z.knopf
                        .setFrame(rect(RAND - 4.0, y - 4.0, b + 8.0, h + 8.0));
                    y += h + if self.gross { 24.0 } else { 14.0 };
                }
            }
            Inhalt::Absaetze(a) => {
                for feld in a {
                    y += setzen(feld, y) + 14.0;
                }
            }
        }
        if let Some(h) = self.herkunft.borrow().as_ref() {
            y += 8.0;
            y += setzen(h, y);
        }
        let sicht = self.rollen.contentSize().height;
        // Unten Platz, damit auch die letzten Zeilen nach oben rücken können.
        let nachlauf = if matches!(&*self.inhalt.borrow(), Inhalt::Zeilen(_)) {
            sicht * 0.5
        } else {
            16.0
        };
        self.blatt
            .setFrameSize(NSSize::new(breite, (y + nachlauf).max(sicht)));
    }

    fn mitlaufen(&self, app: &Rc<App>, position: f64) {
        let neu = self
            .text
            .borrow()
            .as_ref()
            .and_then(|t| t.zeile_bei(position));
        let ruht = self
            .rollen
            .ivars()
            .zuletzt
            .get()
            .is_some_and(|z| z.elapsed() < RUHE);
        let gewechselt = neu != self.aktiv.get();
        // Nach der Ruhe wieder zur laufenden Zeile zurück.
        let zurueck = !ruht && !self.folgt.get();
        if !gewechselt && !zurueck {
            return;
        }
        if gewechselt {
            self.zeichnen_zeilen(app, neu);
            self.aktiv.set(neu);
        }
        let inhalt = self.inhalt.borrow();
        let Inhalt::Zeilen(zeilen) = &*inhalt else {
            return;
        };
        self.folgt.set(!ruht);
        if ruht {
            return;
        }
        let sicht = self.rollen.contentView();
        let hoch = sicht.bounds().size.height;
        let ziel = neu
            .and_then(|i| zeilen.get(i))
            .map_or(0.0, |z| z.feld.frame().origin.y - hoch * 0.3);
        let grenze = (self.blatt.frame().size.height - hoch).max(0.0);
        let punkt = NSPoint::new(0.0, ziel.clamp(0.0, grenze));
        if app.hilfen().ruhig {
            sicht.scrollToPoint(punkt);
        } else {
            NSAnimationContext::beginGrouping();
            NSAnimationContext::currentContext().setDuration(0.35);
            sicht.animator().setBoundsOrigin(punkt);
            NSAnimationContext::endGrouping();
        }
        self.rollen.reflectScrolledClipView(&sicht);
    }

    /// Für Aufnahmen und Selbsttest: die hervorgehobene Zeile.
    pub fn aktive_zeile(&self) -> Option<usize> {
        self.aktiv.get()
    }

    /// Wie ein Klick auf die Zeile (für den Selbsttest).
    pub fn zeile_klicken(&self, i: usize) -> bool {
        let knopf = match &*self.inhalt.borrow() {
            Inhalt::Zeilen(z) => z.get(i).map(|z| z.knopf.clone()),
            Inhalt::Absaetze(_) => None,
        };
        knopf.is_some_and(|k| {
            let ziel: Option<&AnyObject> = None;
            // SAFETY: ohne Absender.
            unsafe { k.performClick(ziel) };
            true
        })
    }
}

#[link(name = "CoreImage", kind = "framework")]
unsafe extern "C" {}

/// Die Zeile unscharf stellen (0 = scharf).
fn weichzeichnen(feld: &NSTextField, radius: f64) {
    feld.setWantsLayer(true);
    feld.setLayerUsesCoreImageFilters(true);
    let Some(ebene) = feld.layer() else { return };
    // SAFETY: Aufrufe nach der Dokumentation von CIFilter und CALayer.
    unsafe {
        let filter: Option<Retained<AnyObject>> = (radius > 0.0)
            .then(|| msg_send![objc2::class!(CIFilter), filterWithName: &*ns("CIGaussianBlur")])
            .flatten();
        match filter {
            Some(f) => {
                let wert = NSNumber::new_f64(radius);
                let () = msg_send![&*f, setValue: &*wert, forKey: &*ns("inputRadius")];
                ebene.setFilters(Some(&NSArray::from_retained_slice(&[f])));
            }
            None => ebene.setFilters(None),
        }
    }
}

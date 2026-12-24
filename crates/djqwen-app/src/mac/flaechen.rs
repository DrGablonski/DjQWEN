//! Bausteine für Startseite und Seitenköpfe: farbige Flächen, die dem Aussehen folgen,
//! Kacheln mit Abspielknopf beim Überfahren und waagerechte Reihen.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, OnceCell};

use djqwen_app::logik::farbe::Buehnenfarbe;
use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBezierPath, NSColor, NSEvent, NSGradient, NSResponder, NSScrollView, NSTrackingArea,
    NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{NSObject, NSRect};

use super::hilfen::{Knopf, dunkel, farbe, rect};

pub struct FlaecheIvars {
    farbe: Cell<Buehnenfarbe>,
    /// So hoch läuft die Fläche unten in den Hintergrund aus (0 = scharfe Kante).
    auslauf: Cell<f64>,
}

define_class!(
    /// Eine ruhige Fläche in der Songfarbe, hell oder dunkel je nach Aussehen.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQFarbflaeche"]
    #[ivars = FlaecheIvars]
    pub struct Farbflaeche;

    impl Farbflaeche {
        #[unsafe(method(isFlipped))]
        fn ist_gespiegelt(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn zeichnen(&self, _r: NSRect) {
            abfangen("drawRect", || {
            let b = self.bounds();
            let auslauf = self.ivars().auslauf.get().min(b.size.height);
            let grund = farbe(self.ivars().farbe.get().grund(dunkel(self)), 1.0);
            let fest = b.size.height - auslauf;
            grund.set();
            NSBezierPath::fillRect(rect(0.0, 0.0, b.size.width, fest));
            if auslauf > 0.0 {
                let klar = grund.colorWithAlphaComponent(0.0);
                let verlauf = NSGradient::initWithStartingColor_endingColor(
                    NSGradient::alloc(),
                    &grund,
                    &klar,
                );
                if let Some(v) = verlauf {
                    v.drawInRect_angle(rect(0.0, fest, b.size.width, auslauf), 90.0);
                }
            }
        });
        }
    }
);

impl Farbflaeche {
    pub fn neu(mtm: MainThreadMarker, f: Buehnenfarbe, auslauf: f64) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(FlaecheIvars {
            farbe: Cell::new(f),
            auslauf: Cell::new(auslauf),
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer von NSView.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 10.0, 10.0)] }
    }
}

pub struct SchwebeIvars {
    knopf: OnceCell<Retained<Knopf>>,
}

define_class!(
    /// Fläche, die ihren Abspielknopf nur unter dem Mauszeiger zeigt.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQSchwebe"]
    #[ivars = SchwebeIvars]
    pub struct Schwebe;

    impl Schwebe {
        #[unsafe(method(isFlipped))]
        fn ist_gespiegelt(&self) -> bool {
            true
        }

        #[unsafe(method(updateTrackingAreas))]
        fn felder_neu(&self) {
            abfangen("updateTrackingAreas", || {
            // SAFETY: Weiterreichen an NSView.
            let () = unsafe { msg_send![super(self), updateTrackingAreas] };
            for f in self.trackingAreas().iter() {
                self.removeTrackingArea(&f);
            }
            let art = NSTrackingAreaOptions::MouseEnteredAndExited
                | NSTrackingAreaOptions::ActiveInKeyWindow
                | NSTrackingAreaOptions::InVisibleRect;
            // SAFETY: die Ansicht selbst ist der Empfänger und lebt länger als das Feld.
            let feld = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    NSTrackingArea::alloc(),
                    self.bounds(),
                    art,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&feld);
        });
        }

        #[unsafe(method(mouseEntered:))]
        fn hinein(&self, _e: &NSEvent) {
            abfangen("mouseEntered", || {
            self.zeigen(true);
        });
        }

        #[unsafe(method(mouseExited:))]
        fn hinaus(&self, _e: &NSEvent) {
            abfangen("mouseExited", || {
            self.zeigen(false);
        });
        }
    }
);

impl Schwebe {
    pub fn neu(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SchwebeIvars {
            knopf: OnceCell::new(),
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer von NSView.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 10.0, 10.0)] }
    }

    /// Den Knopf obenauf legen; er erscheint erst beim Überfahren.
    pub fn knopf_setzen(&self, k: Retained<Knopf>) {
        k.setHidden(true);
        self.addSubview(&k);
        let _ = self.ivars().knopf.set(k);
    }

    fn zeigen(&self, an: bool) {
        if let Some(k) = self.ivars().knopf.get() {
            k.setHidden(!an);
        }
    }
}

define_class!(
    /// Waagerechte Reihe: senkrechtes Rollen geht an die Seite darum weiter.
    #[unsafe(super(NSScrollView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQQuerroller"]
    pub struct Querroller;

    impl Querroller {
        #[unsafe(method(scrollWheel:))]
        fn rad(&self, e: &NSEvent) {
            abfangen("scrollWheel", || {
            if e.scrollingDeltaY().abs() > e.scrollingDeltaX().abs() {
                // SAFETY: der nächste in der Antwortkette gehört zum selben Fenster.
                if let Some(weiter) = unsafe { self.nextResponder() } {
                    weiter.scrollWheel(e);
                    return;
                }
            }
            // SAFETY: Weiterreichen an NSScrollView.
            unsafe { msg_send![super(self), scrollWheel: e] }
        });
        }
    }
);

impl Querroller {
    pub fn neu(mtm: MainThreadMarker, inhalt: &NSView) -> Retained<Self> {
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer.
        let r: Retained<Self> =
            unsafe { msg_send![Self::alloc(mtm), initWithFrame: rect(0.0, 0.0, 10.0, 10.0)] };
        r.setDocumentView(Some(inhalt));
        r.setHasHorizontalScroller(false);
        r.setHasVerticalScroller(false);
        r.setDrawsBackground(false);
        r.contentView().setDrawsBackground(false);
        r
    }
}

/// Hintergrundfarbe für Kacheln, unaufdringlich in beiden Darstellungen.
pub fn kachelgrund() -> Retained<NSColor> {
    NSColor::quaternarySystemFillColor()
}

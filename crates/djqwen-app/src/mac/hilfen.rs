//! Kleine Bausteine rund um AppKit.

use djqwen_app::logik::farbe::Rgb;
use djqwen_app::logik::protokoll::abfangen;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSButton, NSColor, NSControl, NSEvent, NSFont, NSFontWeight, NSImage,
    NSImageSymbolConfiguration, NSLineBreakMode, NSMenu, NSMenuDelegate, NSMenuItem, NSResponder,
    NSTableView, NSTextField, NSView,
};
use objc2_foundation::{
    NSArray, NSBundle, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use objc2_quartz_core::CATransaction;
use std::cell::RefCell;

pub fn ns(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

pub fn rect(x: f64, y: f64, b: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(b.max(0.0), h.max(0.0)))
}

pub fn farbe(f: Rgb, deckung: f64) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(f.r, f.g, f.b, deckung)
}

/// Der Name aus dem Bündel: Vorschau und fertige Fassung heißen verschieden.
pub fn appname() -> String {
    NSBundle::mainBundle()
        .objectForInfoDictionaryKey(&ns("CFBundleDisplayName"))
        .and_then(|w| w.downcast::<NSString>().ok())
        .map_or_else(|| "DjQwen Vorschau".into(), |n| n.to_string())
}

/// Läuft die Ansicht gerade im Dunkelmodus?
pub fn dunkel(ansicht: &NSView) -> bool {
    // SAFETY: die beiden Namen sind konstante Systemzeichenketten.
    let (hell, dunkel) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    ansicht
        .effectiveAppearance()
        .bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[hell, dunkel]))
        .is_some_and(|n| n.isEqualToString(dunkel))
}

/// Ebenen ändern, ohne dass Core Animation selbst nachanimiert.
pub fn ohne_animation(f: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    f();
    CATransaction::commit();
}

pub fn schrift(groesse: f64, gewicht: NSFontWeight) -> Retained<NSFont> {
    NSFont::systemFontOfSize_weight(groesse, gewicht)
}

/// Einzeilige Beschriftung, die hinten abgeschnitten wird.
pub fn text(
    mtm: MainThreadMarker,
    inhalt: &str,
    groesse: f64,
    gewicht: NSFontWeight,
    farbe: &NSColor,
) -> Retained<NSTextField> {
    let t = NSTextField::labelWithString(&ns(inhalt), mtm);
    t.setFont(Some(&schrift(groesse, gewicht)));
    t.setTextColor(Some(farbe));
    t.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    t
}

/// Nebentext auf farbigem Glas. `secondaryLabelColor` wird dort je nach Songfarbe zu blass,
/// deshalb volle Schriftfarbe mit etwas Durchsicht.
pub fn nebentext(
    mtm: MainThreadMarker,
    inhalt: &str,
    groesse: f64,
    gewicht: NSFontWeight,
) -> Retained<NSTextField> {
    let t = text(mtm, inhalt, groesse, gewicht, &NSColor::labelColor());
    t.setAlphaValue(0.74);
    t
}

/// SF-Symbol in einer Punktgröße.
pub fn symbol(name: &str, groesse: f64, gewicht: NSFontWeight) -> Option<Retained<NSImage>> {
    let bild = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(name), None)?;
    let art = NSImageSymbolConfiguration::configurationWithPointSize_weight(groesse, gewicht);
    bild.imageWithSymbolConfiguration(&art)
}

/// Rahmenloser Symbolknopf mit Beschriftung für VoiceOver und Tooltip.
pub fn symbolknopf(
    mtm: MainThreadMarker,
    name: &str,
    groesse: f64,
    ansage: &str,
    ziel: &AnyObject,
    aktion: Sel,
) -> Retained<NSButton> {
    // SAFETY: Ziel und Aktion gehören zusammen; das Ziel lebt so lange wie die Oberfläche.
    let knopf =
        unsafe { NSButton::buttonWithTitle_target_action(&ns(""), Some(ziel), Some(aktion), mtm) };
    knopf.setImage(symbol(name, groesse, unsafe { objc2_app_kit::NSFontWeightMedium }).as_deref());
    knopf.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
    knopf.setBordered(false);
    knopf.setToolTip(Some(&ns(ansage)));
    knopf.setAccessibilityLabel(Some(&ns(ansage)));
    knopf
}

type Ordnen = Box<dyn Fn(&NSView)>;

pub struct RahmenIvars {
    ordnen: RefCell<Option<Ordnen>>,
}

define_class!(
    /// Ansicht mit Ursprung oben links, die ihre Kinder selbst anordnet.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQRahmen"]
    #[ivars = RahmenIvars]
    pub struct Rahmen;

    impl Rahmen {
        #[unsafe(method(isFlipped))]
        fn ist_gespiegelt(&self) -> bool {
            true
        }

        #[unsafe(method(layout))]
        fn layout_(&self) {
            abfangen("layout", || {
            // SAFETY: Weiterreichen an NSView.
            let () = unsafe { msg_send![super(self), layout] };
            self.neu_ordnen();
        });
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn aussehen_geaendert(&self) {
            abfangen("viewDidChangeEffectiveAppearance", || {
            // SAFETY: Weiterreichen an NSView.
            let () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            self.setNeedsLayout(true);
        });
        }

        #[unsafe(method(safeAreaInsetsDidChange))]
        fn rand_geaendert(&self) {
            abfangen("safeAreaInsetsDidChange", || {
            self.setNeedsLayout(true);
        });
        }
    }
);

impl Rahmen {
    pub fn neu(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RahmenIvars {
            ordnen: RefCell::new(None),
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer von NSView.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 100.0, 100.0)] }
    }

    pub fn beim_ordnen(&self, f: impl Fn(&NSView) + 'static) {
        *self.ivars().ordnen.borrow_mut() = Some(Box::new(f));
        self.setNeedsLayout(true);
    }

    fn neu_ordnen(&self) {
        if let Some(f) = self.ivars().ordnen.borrow().as_ref() {
            f(self);
        }
    }
}

type Tun = Box<dyn Fn()>;

pub struct TunIvars {
    tun: Tun,
}

define_class!(
    /// Knopf, der beim Drücken eine Rust-Funktion ruft.
    #[unsafe(super(NSButton, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQKnopf"]
    #[ivars = TunIvars]
    pub struct Knopf;

    impl Knopf {
        #[unsafe(method(gedrueckt:))]
        fn gedrueckt(&self, _s: Option<&AnyObject>) {
            abfangen("gedrueckt", || {
            (self.ivars().tun)();
        });
        }
    }
);

/// Ein gewöhnlicher Druckknopf mit Beschriftung.
pub fn knopf(mtm: MainThreadMarker, titel: &str, tun: impl Fn() + 'static) -> Retained<Knopf> {
    let this = Knopf::alloc(mtm).set_ivars(TunIvars { tun: Box::new(tun) });
    // SAFETY: initWithFrame: ist der vorgesehene Initialisierer.
    let k: Retained<Knopf> =
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 80.0, 30.0)] };
    k.setTitle(&ns(titel));
    k.setButtonType(objc2_app_kit::NSButtonType::MomentaryPushIn);
    k.setBezelStyle(objc2_app_kit::NSBezelStyle::Push);
    let ziel: &AnyObject = &k;
    // SAFETY: der Knopf ist sein eigenes Ziel; Ziele werden nicht festgehalten.
    unsafe {
        k.setTarget(Some(ziel));
        k.setAction(Some(objc2::sel!(gedrueckt:)));
    }
    k
}

/// Unsichtbarer Knopf, der eine Fläche anklickbar und für VoiceOver greifbar macht.
pub fn flaechenknopf(
    mtm: MainThreadMarker,
    ansage: &str,
    tun: impl Fn() + 'static,
) -> Retained<Knopf> {
    let k = knopf(mtm, "", tun);
    k.setBordered(false);
    k.setTransparent(false);
    k.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
    k.setAccessibilityLabel(Some(&ns(ansage)));
    k
}

define_class!(
    /// Menüpunkt mit eigener Aktion.
    #[unsafe(super(NSMenuItem, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQPunkt"]
    #[ivars = TunIvars]
    pub struct Punkt;

    impl Punkt {
        #[unsafe(method(gewaehlt:))]
        fn gewaehlt(&self, _s: Option<&AnyObject>) {
            abfangen("gewaehlt", || {
            (self.ivars().tun)();
        });
        }
    }
);

pub fn punkt(
    mtm: MainThreadMarker,
    menue: &NSMenu,
    titel: &str,
    tun: impl Fn() + 'static,
) -> Retained<Punkt> {
    let this = Punkt::alloc(mtm).set_ivars(TunIvars { tun: Box::new(tun) });
    // SAFETY: vorgesehener Initialisierer; der Punkt ist sein eigenes Ziel.
    let p: Retained<Punkt> = unsafe {
        let p: Retained<Punkt> = msg_send![
            super(this),
            initWithTitle: &*ns(titel),
            action: Some(objc2::sel!(gewaehlt:)),
            keyEquivalent: &*ns("")
        ];
        let ziel: &AnyObject = &p;
        p.setTarget(Some(ziel));
        p
    };
    menue.addItem(&p);
    p
}

pub fn strich(mtm: MainThreadMarker, menue: &NSMenu) {
    menue.addItem(&NSMenuItem::separatorItem(mtm));
}

type Fuellen = Box<dyn Fn(&NSMenu)>;

pub struct FuellerIvars {
    fuellen: Fuellen,
}

define_class!(
    /// Füllt ein Kontextmenü, kurz bevor es erscheint.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQMenueFueller"]
    #[ivars = FuellerIvars]
    pub struct Fueller;

    unsafe impl NSObjectProtocol for Fueller {}

    unsafe impl NSMenuDelegate for Fueller {
        #[unsafe(method(menuNeedsUpdate:))]
        fn braucht(&self, menue: &NSMenu) {
            abfangen("menuNeedsUpdate", || {
                menue.removeAllItems();
                (self.ivars().fuellen)(menue);
            });
        }
    }
);

/// Menü, das sich beim Öffnen selbst füllt. Der Füller muss aufbewahrt werden.
pub fn kontextmenue(
    mtm: MainThreadMarker,
    fuellen: impl Fn(&NSMenu) + 'static,
) -> (Retained<NSMenu>, Retained<Fueller>) {
    let this = Fueller::alloc(mtm).set_ivars(FuellerIvars {
        fuellen: Box::new(fuellen),
    });
    // SAFETY: init von NSObject.
    let f: Retained<Fueller> = unsafe { msg_send![super(this), init] };
    let m = NSMenu::new(mtm);
    m.setDelegate(Some(ProtocolObject::from_ref(&*f)));
    (m, f)
}

type Taste = Box<dyn Fn()>;

pub struct TabelleIvars {
    eingabe: RefCell<Option<Taste>>,
}

define_class!(
    /// Tabelle, bei der die Eingabetaste die gewählte Zeile öffnet.
    #[unsafe(super(NSTableView, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQTabelle"]
    #[ivars = TabelleIvars]
    pub struct Tabelle;

    impl Tabelle {
        #[unsafe(method(keyDown:))]
        fn taste(&self, e: &NSEvent) {
            abfangen("keyDown", || {
            // Zeilenschaltung und Eingabetaste des Ziffernblocks.
            if matches!(e.keyCode(), 36 | 76)
                && let Some(f) = self.ivars().eingabe.borrow().as_ref()
            {
                f();
                return;
            }
            // SAFETY: Weiterreichen an NSTableView.
            unsafe { msg_send![super(self), keyDown: e] }
        });
        }
    }
);

impl Tabelle {
    pub fn neu(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TabelleIvars {
            eingabe: RefCell::new(None),
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer.
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 100.0, 100.0)] }
    }

    pub fn bei_eingabe(&self, f: impl Fn() + 'static) {
        *self.ivars().eingabe.borrow_mut() = Some(Box::new(f));
    }
}

/// Mehrzeiliger Text, der umbricht.
pub fn absatz(
    mtm: MainThreadMarker,
    inhalt: &str,
    groesse: f64,
    gewicht: NSFontWeight,
    farbe: &NSColor,
) -> Retained<NSTextField> {
    let t = NSTextField::wrappingLabelWithString(&ns(inhalt), mtm);
    t.setFont(Some(&schrift(groesse, gewicht)));
    t.setTextColor(Some(farbe));
    t.setSelectable(false);
    t
}

/// Höhe, die ein umbrechender Text bei dieser Breite braucht.
pub fn hoehe(feld: &NSTextField, breite: f64) -> f64 {
    feld.sizeThatFits(NSSize::new(breite, 10_000.0))
        .height
        .ceil()
}

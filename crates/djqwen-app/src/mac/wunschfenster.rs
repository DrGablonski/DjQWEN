//! Das Popover zum Wunsch: ein Titel raus, zwei rein.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, RefCell};

use djqwen_app::logik::auftrag::Spur;
use djqwen_app::logik::katalog::{kuenstlername, titelname};
use djqwen_app::logik::nachschub::mit_ki;
use djqwen_dj::Vorschlag;
use djqwen_modell::Titel;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSButton, NSColor, NSFontWeightMedium, NSFontWeightRegular,
    NSFontWeightSemibold, NSImageView, NSPopover, NSPopoverBehavior, NSView, NSViewController,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSRectEdge, NSSize};

use super::app::Schwach;
use super::bilder::{CoverBild, KLEIN};
use super::hilfen::{Rahmen, absatz, hoehe, nebentext, ns, rect, symbol, text};

const BREITE: f64 = 348.0;
/// So lange darf der KI-Server für einen Wunsch brauchen.
const KI_WUNSCH: std::time::Duration = std::time::Duration::from_secs(12);

pub struct WunschIvars {
    app: Schwach,
    popover: Retained<NSPopover>,
    wunsch: RefCell<String>,
    vorschlag: RefCell<Option<Vorschlag>>,
    variante: Cell<usize>,
    /// Nummer der laufenden Anfrage; ältere Antworten zählen nicht.
    anfrage: Cell<u64>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQWunschfenster"]
    #[ivars = WunschIvars]
    pub struct Wunschfenster;

    unsafe impl NSObjectProtocol for Wunschfenster {}

    impl Wunschfenster {
        #[unsafe(method(uebernehmen:))]
        fn uebernehmen(&self, _s: Option<&AnyObject>) {
            abfangen("uebernehmen", || {
            let ivars = self.ivars();
            let v = ivars.vorschlag.borrow_mut().take();
            // SAFETY: nil als Absender ist erlaubt.
            unsafe { ivars.popover.performClose(None) };
            if let (Some(v), Some(app)) = (v, ivars.app.upgrade()) {
                // Das Suchfeld loslassen, damit Cmd-Z die Liste meint und nicht den Text.
                if let Some(ui) = app.ui() {
                    if let Some(s) = ui.suche.borrow().as_ref() {
                        s.searchField().setStringValue(&ns(""));
                        s.endSearchInteraction();
                    }
                    ui.fenster.makeFirstResponder(None);
                }
                app.wunsch_uebernehmen(&v);
            }
        });
        }

        #[unsafe(method(anders:))]
        fn anders(&self, _s: Option<&AnyObject>) {
            abfangen("anders", || {
            let n = self.ivars().variante.get() + 1;
            self.ivars().variante.set(n);
            self.fragen();
        });
        }

        #[unsafe(method(lassen:))]
        fn lassen(&self, _s: Option<&AnyObject>) {
            abfangen("lassen", || {
            // SAFETY: nil als Absender ist erlaubt.
            unsafe { self.ivars().popover.performClose(None) };
        });
        }
    }
);

impl Wunschfenster {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        let popover = NSPopover::new(mtm);
        popover.setBehavior(NSPopoverBehavior::Transient);
        let this = Self::alloc(mtm).set_ivars(WunschIvars {
            app,
            popover,
            wunsch: RefCell::default(),
            vorschlag: RefCell::default(),
            variante: Cell::new(0),
            anfrage: Cell::new(0),
        });
        // SAFETY: init von NSObject.
        unsafe { msg_send![super(this), init] }
    }

    /// Fenster des Popovers, solange es offen ist (für die Schnappschüsse).
    pub fn fenster(&self) -> Option<Retained<objc2_app_kit::NSWindow>> {
        let p = &self.ivars().popover;
        if !p.isShown() {
            return None;
        }
        p.contentViewController().and_then(|c| c.view().window())
    }

    /// Einen Knopf im offenen Popover drücken (für den Selbsttest).
    /// Steht der Vorschlag? Wie viele Titel er bringt.
    pub fn vorschlag_bereit(&self) -> Option<usize> {
        let v = self.ivars().vorschlag.borrow();
        v.as_ref().map(|v| v.rein.len())
    }

    pub fn offen(&self) -> bool {
        self.ivars().popover.isShown()
    }

    pub fn druecken(&self, titel: &str) -> bool {
        let Some(c) = self.ivars().popover.contentViewController() else {
            return false;
        };
        let knopf = c
            .view()
            .subviews()
            .iter()
            .filter_map(|v| v.downcast::<NSButton>().ok())
            .find(|k| k.title().to_string() == titel);
        match knopf {
            Some(k) if self.ivars().popover.isShown() => {
                // SAFETY: nil als Absender ist erlaubt.
                unsafe { k.performClick(None) };
                true
            }
            _ => false,
        }
    }

    pub fn schliessen(&self) {
        let p = &self.ivars().popover;
        p.setAnimates(false);
        p.close();
    }

    /// Für Aufnahmen offen halten, auch wenn die App nicht vorn ist.
    pub fn festhalten(&self) {
        self.ivars()
            .popover
            .setBehavior(NSPopoverBehavior::ApplicationDefined);
        self.ivars().popover.setAnimates(false);
    }

    pub fn oeffnen(&self, wunsch: &str, anker: Option<&NSView>) {
        let ivars = self.ivars();
        let Some(app) = ivars.app.upgrade() else {
            return;
        };
        let Some(ui) = app.ui() else { return };
        *ivars.wunsch.borrow_mut() = wunsch.to_owned();
        ivars.variante.set(0);
        self.fragen();
        // Ohne sichtbares Suchfeld (Symbolleiste angepasst) hängt es oben im Inhalt.
        let ersatz: &NSView = &ui.inhalt;
        let (ansicht, flaeche) = match anker {
            Some(a) if a.window().is_some() => (a, a.bounds()),
            _ => {
                let b = ersatz.bounds().size;
                (
                    ersatz,
                    rect(b.width / 2.0, ersatz.safeAreaInsets().top, 1.0, 1.0),
                )
            }
        };
        ivars
            .popover
            .showRelativeToRect_ofView_preferredEdge(flaeche, ansicht, NSRectEdge::MaxY);
        if let Some(w) = self.fenster() {
            w.makeKeyWindow();
        }
    }

    /// Den Vorschlag im Hintergrund erfragen (ggf. beim KI-Server) und dann zeigen.
    fn fragen(&self) {
        let ivars = self.ivars();
        let Some(app) = ivars.app.upgrade() else {
            return;
        };
        let nummer = ivars.anfrage.get() + 1;
        ivars.anfrage.set(nummer);
        let auftrag = app
            .regie
            .borrow()
            .wunschauftrag(&ivars.wunsch.borrow(), ivars.variante.get());
        let Some(auftrag) = auftrag else {
            self.fuellen(None, false);
            return;
        };
        self.fuellen(None, true);
        let anschluss = app.anschluss().cloned();
        let vorgaben = app.vorgaben.borrow().clone();
        let schwach = std::rc::Rc::downgrade(&app);
        app.dienst.auftrag(
            Spur::Dj,
            move || {
                let eigener = auftrag.ausfuehren()?;
                let llm = anschluss.and_then(|a| super::wiedergabe::ki(&a, &vorgaben, KI_WUNSCH));
                let Some(llm) = llm else {
                    return Some((eigener, None));
                };
                let kandidaten = auftrag.kandidaten(&eigener);
                match llm.wunsch(&auftrag.text, &kandidaten) {
                    Some(wahl) => Some((mit_ki(eigener, wahl), Some(false))),
                    // Antwortet nicht oder unbrauchbar: die eigene Wahl.
                    None => Some((eigener, Some(true))),
                }
            },
            move |ergebnis| {
                let Some(app) = schwach.upgrade() else { return };
                let Some(ui) = app.ui() else { return };
                if ui.wunsch.ivars().anfrage.get() != nummer {
                    return;
                }
                let (vorschlag, stumm) = match ergebnis.flatten() {
                    Some((v, stumm)) => (Some(v), stumm),
                    None => (None, None),
                };
                if let Some(stumm) = stumm {
                    app.wiedergabe.ki_stumm.set(stumm);
                }
                ui.wunsch.fuellen(vorschlag, false);
            },
        );
    }

    fn fuellen(&self, v: Option<Vorschlag>, denkt: bool) {
        let mtm = MainThreadMarker::from(self);
        let ivars = self.ivars();
        let Some(app) = ivars.app.upgrade() else {
            return;
        };
        // Was weichen soll, als Titel.
        let raus = v.as_ref().and_then(|v| v.raus).and_then(|n| {
            let r = app.regie.borrow();
            r.kommend()
                .iter()
                .find(|e| e.nummer == n)
                .map(|e| e.titel.clone())
        });
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, mittel, halb) = unsafe {
            (
                NSFontWeightRegular,
                NSFontWeightMedium,
                NSFontWeightSemibold,
            )
        };
        let haupt = NSColor::labelColor();
        let ansicht = Rahmen::neu(mtm);
        let innen = BREITE - 32.0;
        let kopf = text(mtm, "Mein Vorschlag", 15.0, halb, &haupt);
        kopf.setFrame(rect(16.0, 14.0, innen, 20.0));
        ansicht.addSubview(&kopf);
        let erklaerung = absatz(
            mtm,
            v.as_ref().map_or(
                if denkt {
                    "Ich überlege …"
                } else {
                    "Dazu fällt mir gerade nichts ein."
                },
                |v| &v.erklaerung,
            ),
            11.0,
            normal,
            &NSColor::secondaryLabelColor(),
        );
        let hoch = hoehe(&erklaerung, innen).clamp(14.0, 42.0);
        erklaerung.setFrame(rect(16.0, 36.0, innen, hoch));
        ansicht.addSubview(&erklaerung);

        let mut y = 46.0 + hoch;
        let mut zeile = |s: &Titel, raus: bool, grund: &str| {
            let (zeichen, ansage, ton) = if raus {
                ("minus.circle.fill", "Raus", NSColor::systemRedColor())
            } else {
                ("plus.circle.fill", "Rein", NSColor::systemGreenColor())
            };
            if let Some(bild) = symbol(zeichen, 16.0, mittel) {
                let z = NSImageView::imageViewWithImage(&bild, mtm);
                z.setContentTintColor(Some(&ton));
                z.setAccessibilityLabel(Some(&ns(ansage)));
                z.setFrame(rect(14.0, y + 14.0, 20.0, 20.0));
                ansicht.addSubview(&z);
            }
            let bild = CoverBild::neu(mtm, 6.0);
            bild.setAccessibilityElement(false);
            bild.setFrame(rect(40.0, y + 4.0, 40.0, 40.0));
            app.cover_zeigen(&bild, s.album_id.as_ref(), &s.id, KLEIN);
            ansicht.addSubview(&bild);
            let x = 90.0;
            let titel = text(mtm, titelname(s), 13.0, mittel, &haupt);
            titel.setFrame(rect(x, y, BREITE - x - 16.0, 17.0));
            let kuenstler = nebentext(mtm, kuenstlername(s), 11.0, normal);
            kuenstler.setFrame(rect(x, y + 18.0, BREITE - x - 16.0, 14.0));
            let warum = nebentext(mtm, grund, 11.0, normal);
            warum.setFrame(rect(x, y + 33.0, BREITE - x - 16.0, 14.0));
            ansicht.addSubview(&titel);
            ansicht.addSubview(&kuenstler);
            ansicht.addSubview(&warum);
            y += 58.0;
        };
        if let Some(v) = &v {
            if let Some(t) = &raus {
                zeile(t, true, "Passt gerade weniger");
            }
            // Bei einem ganzen Album zeigen die ersten, was kommt.
            for n in v.rein.iter().take(4) {
                zeile(&n.titel, false, &n.grund);
            }
            if v.rein.len() > 4 {
                let mehr = nebentext(
                    mtm,
                    &format!("und {} weitere", v.rein.len() - 4),
                    11.0,
                    normal,
                );
                mehr.setFrame(rect(90.0, y, innen - 74.0, 14.0));
                ansicht.addSubview(&mehr);
                y += 20.0;
            }
        }

        let ziel: &AnyObject = self;
        let knopf = |titel: &str, aktion, taste: &str| {
            // SAFETY: Ziel und Aktion passen zusammen.
            let k = unsafe {
                NSButton::buttonWithTitle_target_action(&ns(titel), Some(ziel), Some(aktion), mtm)
            };
            k.setKeyEquivalent(&ns(taste));
            k
        };
        let lassen = knopf("Lassen", sel!(lassen:), "\u{1b}");
        let anders = knopf("Anders", sel!(anders:), "");
        let nehmen = knopf("Übernehmen", sel!(uebernehmen:), "\r");
        let etwas = v.as_ref().is_some_and(|v| !v.rein.is_empty());
        nehmen.setEnabled(etwas);
        anders.setEnabled(etwas);
        y += 6.0;
        let breite = |k: &NSButton| (k.intrinsicContentSize().width + 8.0).max(76.0);
        let (bl, ba, bn) = (breite(&lassen), breite(&anders), breite(&nehmen).max(104.0));
        nehmen.setFrame(rect(BREITE - 16.0 - bn, y, bn, 30.0));
        anders.setFrame(rect(BREITE - 24.0 - bn - ba, y, ba, 30.0));
        lassen.setFrame(rect(16.0, y, bl, 30.0));
        ansicht.addSubview(&lassen);
        ansicht.addSubview(&anders);
        ansicht.addSubview(&nehmen);

        let groesse = NSSize::new(BREITE, y + 30.0 + 14.0);
        ansicht.setFrameSize(groesse);
        ansicht.setAccessibilityLabel(Some(&ns("Vorschlag des DJs")));
        *ivars.vorschlag.borrow_mut() = v;
        match ivars.popover.contentViewController() {
            Some(c) => c.setView(&ansicht),
            None => {
                let c = NSViewController::new(mtm);
                c.setView(&ansicht);
                ivars.popover.setContentViewController(Some(&c));
            }
        }
        ivars.popover.setContentSize(groesse);
    }
}

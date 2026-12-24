//! Einstellungen (⌘,) mit den Reitern „Musik“, „DJ“ und „Extras“.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, OnceCell, RefCell};

use djqwen_app::logik::analysedienst::Hoerstand;
use djqwen_app::logik::anschluss::{KONTO_KI, Quelleneintrag, jetzt};
use djqwen_app::logik::auftrag::Spur;
use djqwen_app::logik::text::{groesse, tausender, vor_wann};
use djqwen_app::logik::vorgaben::MIX_GRENZEN;
use djqwen_modell::QuellenArt;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBox, NSBoxType, NSButton, NSColor, NSControlStateValueOff,
    NSControlStateValueOn, NSFontWeightRegular, NSFontWeightSemibold, NSPopUpButton, NSScrollView,
    NSSecureTextField, NSSlider, NSTabViewController, NSTabViewControllerTabStyle, NSTabViewItem,
    NSTextField, NSView, NSViewController, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSSize};

use super::app::{App, Schwach};
use super::hilfen::{Rahmen, absatz, hoehe, knopf, ns, rect, symbol, text};
use super::kontext::bibliotheksname;
use super::stimme::{Stimmwahl, stimmen};

const BREITE: f64 = 500.0;
const HOEHE: f64 = 440.0;

struct Fenster {
    fenster: Retained<NSWindow>,
    reiter: Retained<NSTabViewController>,
    musik: Retained<Rahmen>,
    dj: Retained<Rahmen>,
    extras: Retained<Rahmen>,
}

pub struct EinstellungenIvars {
    app: Schwach,
    fenster: OnceCell<Fenster>,
    dauer: RefCell<Option<Retained<NSTextField>>>,
    speicher: RefCell<Option<Retained<NSTextField>>>,
    /// Die installierten deutschen Stimmen.
    stimmen: RefCell<Vec<Stimmwahl>>,
    hoerstand: RefCell<Option<Retained<NSTextField>>>,
    zuletzt_stand: Cell<Hoerstand>,
    /// Ist schon ein KI-Schlüssel gespeichert?
    ki_da: Cell<bool>,
}

/// Linker Rand aller Reiter.
const RAND: f64 = 20.0;

/// Knopf in der Breite seiner Aufschrift; liefert die Breite.
fn passend(k: &NSButton, x: f64, y: f64) -> f64 {
    let breit = k.intrinsicContentSize().width.ceil();
    k.setFrame(rect(x, y, breit, 30.0));
    breit
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQEinstellungen"]
    #[ivars = EinstellungenIvars]
    pub struct Einstellungen;

    unsafe impl NSObjectProtocol for Einstellungen {}

    impl Einstellungen {
        #[unsafe(method(automatisch:))]
        fn automatisch(&self, k: &NSButton) {
            abfangen("automatisch", || {
            let an = k.state() == NSControlStateValueOn;
            self.aendern(|a| a.vorgaben_aendern(|v| v.automatisch = an));
        });
        }

        #[unsafe(method(dauer:))]
        fn dauer(&self, r: &NSSlider) {
            abfangen("dauer", || {
            let wert = r.doubleValue().round();
            self.aendern(|a| a.vorgaben_aendern(|v| v.dauer_mix = wert));
            if let Some(t) = self.ivars().dauer.borrow().as_ref() {
                t.setStringValue(&ns(&format!("{wert:.0} Sekunden")));
            }
        });
        }

        #[unsafe(method(ansagen:))]
        fn ansagen(&self, k: &NSButton) {
            abfangen("ansagen", || {
            let an = k.state() == NSControlStateValueOn;
            self.aendern(|a| a.vorgaben_aendern(|v| v.ansagen = an));
            self.dj_fuellen();
        });
        }

        #[unsafe(method(gerede:))]
        fn gerede(&self, r: &NSSlider) {
            abfangen("gerede", || {
            let wert = r.doubleValue();
            self.aendern(|a| {
                a.vorgaben_aendern(|v| v.gerede = wert);
                if let Some(ui) = a.ui() {
                    ui.inspektor.neu_laden();
                }
            });
        });
        }

        #[unsafe(method(stimme:))]
        fn stimme(&self, p: &NSPopUpButton) {
            abfangen("stimme", || {
            // Eintrag 0 ist „Von selbst“.
            let kennung = usize::try_from(p.indexOfSelectedItem() - 1)
                .ok()
                .and_then(|i| self.ivars().stimmen.borrow().get(i).map(|s| s.kennung.clone()))
                .unwrap_or_default();
            self.aendern(|a| a.vorgaben_aendern(|v| v.stimme = kennung));
        });
        }

        #[unsafe(method(ki:))]
        fn ki(&self, k: &NSButton) {
            abfangen("ki", || {
            let an = k.state() == NSControlStateValueOn;
            self.aendern(|a| a.vorgaben_aendern(|v| v.ki = an));
            self.dj_fuellen();
        });
        }

        #[unsafe(method(kiAdresse:))]
        fn ki_adresse(&self, f: &NSTextField) {
            abfangen("kiAdresse", || {
            let wert = f.stringValue().to_string().trim().to_owned();
            self.aendern(|a| a.vorgaben_aendern(|v| v.ki_adresse = wert));
        });
        }

        #[unsafe(method(kiModell:))]
        fn ki_modell(&self, f: &NSTextField) {
            abfangen("kiModell", || {
            let wert = f.stringValue().to_string().trim().to_owned();
            self.aendern(|a| a.vorgaben_aendern(|v| v.ki_modell = wert));
        });
        }

        /// Der Schlüssel geht nur in den Schlüsselbund.
        #[unsafe(method(kiSchluessel:))]
        fn ki_schluessel(&self, f: &NSSecureTextField) {
            abfangen("kiSchluessel", || {
            let wert = f.stringValue().to_string().trim().to_owned();
            if wert.is_empty() {
                return;
            }
            f.setStringValue(&ns(""));
            self.ivars().ki_da.set(true);
            f.setPlaceholderString(Some(&ns("Gespeichert")));
            self.aendern(|a| {
                if let Some(anschluss) = a.anschluss().cloned() {
                    a.dienst.auftrag(
                        Spur::Schreiben,
                        move || anschluss.tresor.ablegen(KONTO_KI, &wert),
                        |_| {},
                    );
                }
            });
        });
        }

        /// Kennzeichen = Stelle der Quelle.
        #[unsafe(method(zuHause:))]
        fn zu_hause(&self, f: &NSTextField) {
            abfangen("zuHause", || {
            let wert = f.stringValue().to_string().trim().to_owned();
            let stelle = f.tag().unsigned_abs();
            self.aendern(|a| {
                let eintrag = a.lage.eintraege.borrow().get(stelle).cloned();
                if let Some(e) = eintrag.filter(|e| e.zuhause != wert) {
                    a.zuhause_setzen(e.art, wert);
                }
            });
        });
        }

        /// Häkchen einer Bibliothek: Kennzeichen = Quelle × 1000 + Stelle.
        #[unsafe(method(bibliothek:))]
        fn bibliothek(&self, k: &NSButton) {
            abfangen("bibliothek", || {
            let (quelle, stelle) = ((k.tag() / 1000) as usize, (k.tag() % 1000) as usize);
            let an = k.state() == NSControlStateValueOn;
            self.aendern(|a| {
                let Some(art) = a.lage.eintraege.borrow().get(quelle).map(|e| e.art) else {
                    return;
                };
                let Some((alle, mut gewaehlt)) = a.lage.bibliotheken.borrow().get(&art).cloned()
                else {
                    return;
                };
                let Some(id) = alle.get(stelle).map(|b| b.id.clone()) else {
                    return;
                };
                gewaehlt.retain(|g| *g != id);
                if an {
                    gewaehlt.push(id);
                }
                // Ohne jede Bibliothek gäbe es nichts zu hören.
                if gewaehlt.is_empty() {
                    k.setState(NSControlStateValueOn);
                    return;
                }
                a.bibliotheken_setzen(art, Some(gewaehlt));
            });
        });
        }

        #[unsafe(method(anhoeren:))]
        fn anhoeren(&self, k: &NSButton) {
            abfangen("anhoeren", || {
            let an = k.state() == NSControlStateValueOn;
            self.aendern(|a| a.vorgaben_aendern(|v| v.anhoeren = an));
        });
        }

        #[unsafe(method(netzsuche:))]
        fn netzsuche(&self, k: &NSButton) {
            abfangen("netzsuche", || {
            let an = k.state() == NSControlStateValueOn;
            self.aendern(|a| {
                a.vorgaben_aendern(|v| v.netzsuche = an);
                if an {
                    // Was bisher fehlte, darf jetzt noch einmal gesucht werden.
                    a.bilder.erneut_versuchen();
                    a.lieder.borrow_mut().clear();
                    a.anzeigen(0.0);
                }
            });
        });
        }
    }
);

impl Einstellungen {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(EinstellungenIvars {
            app,
            fenster: OnceCell::new(),
            dauer: RefCell::default(),
            speicher: RefCell::default(),
            stimmen: RefCell::default(),
            hoerstand: RefCell::default(),
            zuletzt_stand: Cell::default(),
            ki_da: Cell::new(false),
        });
        // SAFETY: init von NSObject.
        unsafe { msg_send![super(this), init] }
    }

    fn aendern(&self, f: impl FnOnce(&std::rc::Rc<App>)) {
        if let Some(app) = self.ivars().app.upgrade() {
            f(&app);
        }
    }

    pub fn oeffnen(&self) {
        let neu = self.ivars().fenster.get().is_none();
        let f = self.ivars().fenster.get_or_init(|| self.bauen());
        self.fragen();
        self.musik_fuellen();
        self.dj_fuellen();
        self.extras_fuellen();
        if neu {
            f.fenster.center();
        }
        let vorn = self
            .ivars()
            .app
            .upgrade()
            .is_some_and(|a| !a.optionen.pruefbetrieb());
        if vorn {
            f.fenster.makeKeyAndOrderFront(None);
        } else {
            // Prüfläufe legen ihre Fenster hinter alle anderen.
            f.fenster.orderBack(None);
        }
    }

    /// Fenster und Reiter (für Aufnahmen und Selbsttest).
    pub fn fenster(&self) -> Option<Retained<NSWindow>> {
        self.ivars().fenster.get().map(|f| f.fenster.clone())
    }

    pub fn reiter_waehlen(&self, i: usize) {
        if let Some(f) = self.ivars().fenster.get() {
            f.reiter.setSelectedTabViewItemIndex(i as isize);
        }
    }

    pub fn schliessen(&self) {
        if let Some(f) = self.ivars().fenster.get() {
            f.fenster.close();
        }
    }

    /// Der Stand der Quellen hat sich geändert.
    pub fn auffrischen(&self) {
        if self
            .ivars()
            .fenster
            .get()
            .is_some_and(|f| f.fenster.isVisible())
        {
            self.musik_fuellen();
        }
    }

    /// Stimmen, Schlüssel und Speichergröße im Hintergrund erfragen.
    fn fragen(&self) {
        let Some(app) = self.ivars().app.upgrade() else {
            return;
        };
        *self.ivars().stimmen.borrow_mut() = stimmen();
        let Some(anschluss) = app.anschluss().cloned() else {
            return;
        };
        let cache = anschluss.cache().to_owned();
        let a = std::rc::Rc::downgrade(&app);
        app.speicher_messen(cache, move |n| {
            if let Some(app) = a.upgrade()
                && let Some(ui) = app.ui()
                && let Some(t) = ui.einstellungen.ivars().speicher.borrow().as_ref()
            {
                t.setStringValue(&ns(&format!("Belegt: {}", groesse(n))));
            }
        });
        // Nur ob es einen Schlüssel gibt; der Wert bleibt im Schlüsselbund.
        if app.vorgaben.borrow().ki {
            let a = std::rc::Rc::downgrade(&app);
            app.dienst.auftrag(
                Spur::Neben,
                move || matches!(anschluss.tresor.holen(KONTO_KI), Ok(Some(_))),
                move |da| {
                    if let Some(app) = a.upgrade()
                        && let Some(ui) = app.ui()
                        && da == Some(true)
                    {
                        ui.einstellungen.ivars().ki_da.set(true);
                        ui.einstellungen.dj_fuellen();
                    }
                },
            );
        }
    }

    fn bauen(&self) -> Fenster {
        let mtm = MainThreadMarker::from(self);
        let reiter = NSTabViewController::new(mtm);
        reiter.setTabStyle(NSTabViewControllerTabStyle::Toolbar);
        let seite = |name: &str, bild: &str| {
            let ansicht = Rahmen::neu(mtm);
            ansicht.setFrameSize(NSSize::new(BREITE, HOEHE));
            let c = NSViewController::new(mtm);
            c.setView(&ansicht);
            c.setTitle(Some(&ns(name)));
            c.setPreferredContentSize(NSSize::new(BREITE, HOEHE));
            let item = NSTabViewItem::tabViewItemWithViewController(&c);
            item.setLabel(&ns(name));
            // SAFETY: Systemkonstante.
            let normal = unsafe { NSFontWeightRegular };
            item.setImage(symbol(bild, 15.0, normal).as_deref());
            reiter.addTabViewItem(&item);
            ansicht
        };
        let rahmen = seite("Musik", "music.note.house");
        let rollen = NSScrollView::new(mtm);
        rollen.setFrame(rect(0.0, 0.0, BREITE, HOEHE));
        rollen.setHasVerticalScroller(true);
        rollen.setAutohidesScrollers(true);
        rollen.setDrawsBackground(false);
        let musik = Rahmen::neu(mtm);
        musik.setFrameSize(NSSize::new(BREITE, HOEHE));
        rollen.setDocumentView(Some(&musik));
        rahmen.addSubview(&rollen);
        let dj = seite("DJ", "slider.horizontal.3");
        let extras = seite("Extras", "puzzlepiece.extension");
        let fenster = NSWindow::windowWithContentViewController(&reiter);
        fenster.setStyleMask(NSWindowStyleMask::Titled | NSWindowStyleMask::Closable);
        // SAFETY: wir halten das Fenster selbst.
        unsafe { fenster.setReleasedWhenClosed(false) };
        Fenster {
            fenster,
            reiter,
            musik,
            dj,
            extras,
        }
    }

    fn musik_fuellen(&self) {
        let (Some(f), Some(app)) = (self.ivars().fenster.get(), self.ivars().app.upgrade()) else {
            return;
        };
        let mtm = app.mtm;
        let v = &f.musik;
        leeren(v);
        let ziel: &AnyObject = self;
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, halb) = unsafe { (NSFontWeightRegular, NSFontWeightSemibold) };
        let haupt = NSColor::labelColor();
        let neben = NSColor::secondaryLabelColor();
        let eintraege: Vec<Quelleneintrag> = app.lage.eintraege.borrow().clone();
        let mut y = 20.0;
        let innen = BREITE - 40.0;
        let zeile = |t: &NSTextField, y: &mut f64, h: f64| {
            t.setFrame(rect(20.0, *y, innen, h));
            v.addSubview(t);
            *y += h + 2.0;
        };
        if eintraege.is_empty() {
            let t = absatz(
                mtm,
                if app.optionen.beispiel {
                    "Die Beispiele laufen ohne eigene Musik."
                } else {
                    "Noch keine Quelle verbunden."
                },
                13.0,
                normal,
                &neben,
            );
            zeile(&t, &mut y, 20.0);
        }
        let laufend = app.lage.fortgang.art();
        for (quelle, e) in eintraege.iter().enumerate() {
            let art = e.art;
            let name = text(mtm, art.name(), 13.0, halb, &haupt);
            zeile(&name, &mut y, 17.0);
            // Die Serverprobe macht Bilder: Adresse und Name gehören nicht hinein.
            let verdeckt = app.optionen.serverprobe;
            let wo = if verdeckt {
                "Angemeldet (in der Probe ausgeblendet)".to_owned()
            } else if art == QuellenArt::Ordner || e.benutzer.is_empty() {
                e.adresse.clone()
            } else {
                format!("{}  ·  {}", e.benutzer, e.adresse)
            };
            let wo_feld = text(mtm, &wo, 11.0, normal, &neben);
            wo_feld.setToolTip(Some(&ns(&wo)));
            zeile(&wo_feld, &mut y, 15.0);
            let stand = if laufend == Some(art) {
                let n = app
                    .lage
                    .fortgang
                    .fertig
                    .load(std::sync::atomic::Ordering::Relaxed);
                format!("Wird abgeglichen … {} Titel", tausender(n))
            } else if e.letzter == 0 {
                "Noch nie abgeglichen".into()
            } else {
                format!("Zuletzt abgeglichen {}", vor_wann(e.letzter, jetzt()))
            };
            zeile(&text(mtm, &stand, 11.0, normal, &neben), &mut y, 15.0);
            if !e.fehler.is_empty() && !verdeckt {
                let t = absatz(mtm, &e.fehler, 11.0, normal, &NSColor::systemRedColor());
                t.setSelectable(true);
                let h = hoehe(&t, innen).min(90.0);
                zeile(&t, &mut y, h);
            }
            y += 4.0;
            if app.lage.verlust.borrow().contains(&art) {
                let a = std::rc::Rc::downgrade(&app);
                let k = knopf(mtm, "Trotzdem übernehmen", move || {
                    if let Some(app) = a.upgrade() {
                        app.abgleichen_trotzdem(art);
                    }
                });
                passend(&k, RAND, y);
                v.addSubview(&k);
                y += 34.0;
            }
            if art != QuellenArt::Ordner {
                let titel = text(mtm, "Adresse zu Hause (optional)", 11.0, normal, &neben);
                zeile(&titel, &mut y, 15.0);
                let feld = NSTextField::textFieldWithString(
                    &ns(if verdeckt { "" } else { &e.zuhause }),
                    mtm,
                );
                feld.setPlaceholderString(Some(&ns("z. B. 192.168.1.10:8096")));
                feld.setAccessibilityLabel(Some(&ns("Adresse zu Hause")));
                let erklaerung = if art == QuellenArt::Jellyfin {
                    "Gilt nur, wenn dort nachweislich derselbe Server antwortet."
                } else {
                    "Gilt nur, wenn die Adresse oben nicht antwortet."
                };
                feld.setToolTip(Some(&ns(erklaerung)));
                feld.setTag(quelle as isize);
                // SAFETY: Ziel und Aktion passen zusammen.
                unsafe {
                    feld.setTarget(Some(ziel));
                    feld.setAction(Some(sel!(zuHause:)));
                }
                feld.setFrame(rect(20.0, y, innen, 24.0));
                v.addSubview(&feld);
                y += 28.0;
                let satz = if art == QuellenArt::Jellyfin {
                    "Sie gilt nur, wenn dort derselbe Server antwortet (Server-Kennung)."
                } else {
                    "Sie gilt nur, wenn die Adresse oben nicht antwortet; dann gehen deine \
                     Anmeldedaten dorthin. Navidrome hat keine Kennung zum Vergleichen."
                };
                let t = absatz(mtm, satz, 11.0, normal, &neben);
                let h = hoehe(&t, innen).min(30.0);
                zeile(&t, &mut y, h);
                y += 4.0;
            }
            let beschaeftigt = app.lage.abgleiche.get() > 0;
            if let Some((alle, gewaehlt)) = app.lage.bibliotheken.borrow().get(&art) {
                for (i, b) in alle.iter().enumerate() {
                    // SAFETY: Ziel und Aktion passen zusammen.
                    let k = unsafe {
                        NSButton::checkboxWithTitle_target_action(
                            &ns(&bibliotheksname(b)),
                            Some(ziel),
                            Some(sel!(bibliothek:)),
                            mtm,
                        )
                    };
                    k.setTag((quelle * 1000 + i) as isize);
                    k.setState(if gewaehlt.contains(&b.id) {
                        NSControlStateValueOn
                    } else {
                        NSControlStateValueOff
                    });
                    k.setEnabled(!beschaeftigt);
                    k.setFrame(rect(20.0, y, innen, 20.0));
                    v.addSubview(&k);
                    y += 22.0;
                }
                y += 6.0;
            }
            let a = std::rc::Rc::downgrade(&app);
            let neu = knopf(mtm, "Neu abgleichen", move || {
                if let Some(app) = a.upgrade() {
                    app.abgleichen(art);
                }
            });
            neu.setEnabled(!beschaeftigt);
            let breit = passend(&neu, RAND, y);
            let a = std::rc::Rc::downgrade(&app);
            let weg = knopf(mtm, "Entfernen …", move || {
                if let Some(ui) = a.upgrade().as_ref().and_then(|a| a.ui()) {
                    ui.einstellungen.entfernen_fragen(art);
                }
            });
            weg.setEnabled(!beschaeftigt);
            passend(&weg, RAND + breit + 8.0, y);
            v.addSubview(&neu);
            v.addSubview(&weg);
            y += 36.0;
            let linie = NSBox::new(mtm);
            linie.setBoxType(NSBoxType::Separator);
            linie.setFrame(rect(20.0, y, innen, 1.0));
            v.addSubview(&linie);
            y += 10.0;
        }
        if !app.optionen.beispiel {
            let a = std::rc::Rc::downgrade(&app);
            let dazu = knopf(mtm, "Quelle hinzufügen …", move || {
                if let Some(app) = a.upgrade() {
                    app.verbinden_offen.set(true);
                    app.anzeigen(0.0);
                    if let Some(ui) = app.ui() {
                        ui.einstellungen.schliessen();
                        ui.fenster.makeKeyAndOrderFront(None);
                    }
                }
            });
            passend(&dazu, RAND, y + 4.0);
            v.addSubview(&dazu);
            y += 44.0;
        }
        // Mehrere Server mit Bibliotheken passen nicht mehr ins Fenster: dann rollen.
        v.setFrameSize(NSSize::new(BREITE, f64::max(y, HOEHE)));
    }

    fn entfernen_fragen(&self, art: QuellenArt) {
        let (Some(f), Some(app)) = (self.ivars().fenster.get(), self.ivars().app.upgrade()) else {
            return;
        };
        let frage = objc2_app_kit::NSAlert::new(app.mtm);
        frage.setMessageText(&ns(&format!("{} entfernen?", art.name())));
        frage.setInformativeText(&ns(
            "Die Titel verschwinden aus DjQwen. An deiner Musik selbst ändert sich nichts.",
        ));
        frage
            .addButtonWithTitle(&ns("Entfernen"))
            .setHasDestructiveAction(true);
        frage.addButtonWithTitle(&ns("Abbrechen"));
        let a = std::rc::Rc::downgrade(&app);
        let block = block2::RcBlock::new(move |antwort| {
            abfangen("Blatt", || {
                if antwort == objc2_app_kit::NSAlertFirstButtonReturn
                    && let Some(app) = a.upgrade()
                {
                    app.quelle_entfernen(art);
                }
            });
        });
        frage.beginSheetModalForWindow_completionHandler(&f.fenster, Some(&block));
    }

    fn dj_fuellen(&self) {
        let (Some(f), Some(app)) = (self.ivars().fenster.get(), self.ivars().app.upgrade()) else {
            return;
        };
        let mtm = app.mtm;
        let ziel: &AnyObject = self;
        let v = &f.dj;
        leeren(v);
        let e = app.vorgaben.borrow().clone();
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let normal = unsafe { NSFontWeightRegular };
        let haupt = NSColor::labelColor();
        let neben = NSColor::secondaryLabelColor();
        let dazu = |ansicht: &NSView, r| {
            ansicht.setFrame(r);
            v.addSubview(ansicht);
        };
        let haken = |titel: &str, an: bool, aktion| {
            // SAFETY: Ziel und Aktion passen zusammen.
            let k = unsafe {
                NSButton::checkboxWithTitle_target_action(&ns(titel), Some(ziel), Some(aktion), mtm)
            };
            k.setState(if an {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            k
        };
        let name = |s: &str, y: f64| {
            let t = text(mtm, s, 13.0, normal, &haupt);
            t.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            dazu(&t, rect(20.0, y, 140.0, 17.0));
        };
        let regler = |wert: f64, von: f64, bis: f64, aktion, ansage: &str| {
            // SAFETY: Ziel und Aktion passen zusammen.
            let r = unsafe {
                NSSlider::sliderWithValue_minValue_maxValue_target_action(
                    wert,
                    von,
                    bis,
                    Some(ziel),
                    Some(aktion),
                    mtm,
                )
            };
            r.setAccessibilityLabel(Some(&ns(ansage)));
            r
        };

        let ansagen = haken("Ansagen zwischen den Titeln", e.ansagen, sel!(ansagen:));
        dazu(&ansagen, rect(172.0, 20.0, 300.0, 20.0));
        name("Wie oft", 52.0);
        let oft = regler(e.gerede, 0.0, 1.0, sel!(gerede:), "Wie oft angesagt wird");
        oft.setEnabled(e.ansagen);
        dazu(&oft, rect(172.0, 48.0, 230.0, 24.0));
        for (wort, x, rechts) in [("selten", 172.0, false), ("oft", 322.0, true)] {
            let t = text(mtm, wort, 10.0, normal, &neben);
            if rechts {
                t.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            }
            dazu(&t, rect(x, 72.0, 80.0, 13.0));
        }
        name("Stimme", 100.0);
        let stimme = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            rect(0.0, 0.0, 10.0, 10.0),
            false,
        );
        let liste = self.ivars().stimmen.borrow();
        stimme.addItemWithTitle(&ns(if liste.is_empty() {
            "Keine deutsche Stimme installiert"
        } else {
            "Von selbst"
        }));
        for s in liste.iter() {
            stimme.addItemWithTitle(&ns(&s.name));
        }
        if let Some(i) = liste
            .iter()
            .position(|s| s.kennung == e.stimme || s.name == e.stimme)
        {
            stimme.selectItemAtIndex(i as isize + 1);
        }
        stimme.setAccessibilityLabel(Some(&ns("Stimme")));
        stimme.setEnabled(e.ansagen && !liste.is_empty());
        drop(liste);
        // SAFETY: Ziel und Aktion passen zusammen.
        unsafe {
            stimme.setTarget(Some(ziel));
            stimme.setAction(Some(sel!(stimme:)));
        }
        dazu(&stimme, rect(170.0, 96.0, 234.0, 26.0));

        name("Übergänge", 140.0);
        let dauer = regler(
            e.dauer_mix,
            MIX_GRENZEN.0,
            MIX_GRENZEN.1,
            sel!(dauer:),
            "Länge der Übergänge in Sekunden",
        );
        dazu(&dauer, rect(172.0, 136.0, 190.0, 24.0));
        let wert = text(
            mtm,
            &format!("{:.0} Sekunden", e.dauer_mix),
            13.0,
            normal,
            &neben,
        );
        dazu(&wert, rect(370.0, 140.0, 110.0, 17.0));
        *self.ivars().dauer.borrow_mut() = Some(wert);
        let auto = haken("Von selbst mixen", e.automatisch, sel!(automatisch:));
        dazu(&auto, rect(172.0, 168.0, 300.0, 20.0));

        let linie = NSBox::new(mtm);
        linie.setBoxType(NSBoxType::Separator);
        dazu(&linie, rect(20.0, 202.0, BREITE - 40.0, 1.0));

        let ki = haken("KI-DJ über einen eigenen Server", e.ki, sel!(ki:));
        dazu(&ki, rect(172.0, 216.0, 310.0, 20.0));
        let feld = |wert: &str, platz: &str, ansage: &str, aktion| {
            let t = NSTextField::textFieldWithString(&ns(wert), mtm);
            t.setPlaceholderString(Some(&ns(platz)));
            t.setAccessibilityLabel(Some(&ns(ansage)));
            // SAFETY: Ziel und Aktion passen zusammen.
            unsafe {
                t.setTarget(Some(ziel));
                t.setAction(Some(aktion));
            }
            if let Some(z) = t.cell() {
                z.setSendsActionOnEndEditing(true);
                z.setUsesSingleLineMode(true);
                z.setScrollable(true);
            }
            t
        };
        name("Adresse", 250.0);
        let adresse = feld(
            &e.ki_adresse,
            "z. B. http://192.168.1.20:11434/v1",
            "Adresse des KI-Servers",
            sel!(kiAdresse:),
        );
        adresse.setEnabled(e.ki);
        dazu(&adresse, rect(174.0, 247.0, 300.0, 24.0));
        name("Modell", 282.0);
        let modell = feld(&e.ki_modell, "z. B. qwen3", "Modell", sel!(kiModell:));
        modell.setEnabled(e.ki);
        dazu(&modell, rect(174.0, 279.0, 300.0, 24.0));
        name("Schlüssel", 314.0);
        let schluessel = NSSecureTextField::new(mtm);
        schluessel.setPlaceholderString(Some(&ns(if self.ivars().ki_da.get() {
            "Gespeichert"
        } else {
            "Nur wenn der Server einen verlangt"
        })));
        schluessel.setAccessibilityLabel(Some(&ns("Schlüssel des KI-Servers")));
        // SAFETY: Ziel und Aktion passen zusammen.
        unsafe {
            schluessel.setTarget(Some(ziel));
            schluessel.setAction(Some(sel!(kiSchluessel:)));
        }
        if let Some(z) = schluessel.cell() {
            z.setSendsActionOnEndEditing(true);
        }
        schluessel.setEnabled(e.ki);
        dazu(&schluessel, rect(174.0, 311.0, 300.0, 24.0));

        if e.ki && app.wiedergabe.ki_stumm.get() {
            let stumm = text(
                mtm,
                "Der KI-Server antwortet nicht. Es gelten die Vorlagen.",
                11.0,
                normal,
                &NSColor::systemOrangeColor(),
            );
            dazu(&stumm, rect(174.0, 339.0, 300.0, 14.0));
        }

        let linie = NSBox::new(mtm);
        linie.setBoxType(NSBoxType::Separator);
        dazu(&linie, rect(20.0, 360.0, BREITE - 40.0, 1.0));
        let anhoeren = haken(
            "Sammlung im Hintergrund anhören",
            e.anhoeren,
            sel!(anhoeren:),
        );
        dazu(&anhoeren, rect(172.0, 372.0, 310.0, 20.0));
        let stand = text(mtm, "", 11.0, normal, &neben);
        dazu(&stand, rect(192.0, 394.0, 290.0, 14.0));
        let dazu_satz = text(
            mtm,
            "Für Tempo und Tonart. Am Akku nur über 50 %.",
            11.0,
            normal,
            &neben,
        );
        dazu(&dazu_satz, rect(192.0, 410.0, 290.0, 14.0));
        *self.ivars().hoerstand.borrow_mut() = Some(stand);
        self.hoerstand_schreiben();
    }

    /// Wie weit die Sammlung angehört ist.
    pub fn hoerstand_zeigen(&self, stand: Hoerstand) {
        if self.ivars().zuletzt_stand.replace(stand) != stand {
            self.hoerstand_schreiben();
        }
    }

    fn hoerstand_schreiben(&self) {
        let s = self.ivars().zuletzt_stand.get();
        if let Some(t) = self.ivars().hoerstand.borrow().as_ref() {
            t.setStringValue(&ns(&if s.gesamt == 0 {
                "Noch keine Songs.".to_owned()
            } else {
                format!(
                    "{} von {} Songs angehört",
                    tausender(s.fertig),
                    tausender(s.gesamt)
                )
            }));
        }
    }

    fn extras_fuellen(&self) {
        let (Some(f), Some(app)) = (self.ivars().fenster.get(), self.ivars().app.upgrade()) else {
            return;
        };
        let mtm = app.mtm;
        let ziel: &AnyObject = self;
        let v = &f.extras;
        leeren(v);
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, halb) = unsafe { (NSFontWeightRegular, NSFontWeightSemibold) };
        let haupt = NSColor::labelColor();
        let neben = NSColor::secondaryLabelColor();
        let innen = BREITE - 40.0;
        // SAFETY: Ziel und Aktion passen zusammen.
        let netz = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &ns("Fehlende Cover und Songtexte im Netz suchen"),
                Some(ziel),
                Some(sel!(netzsuche:)),
                mtm,
            )
        };
        netz.setState(if app.vorgaben.borrow().netzsuche {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        netz.setFrame(rect(20.0, 20.0, innen, 20.0));
        v.addSubview(&netz);
        let satz = absatz(
            mtm,
            "Dafür werden Künstler, Album, Titel und Länge an MusicBrainz, das Cover Art \
             Archive, die iTunes-Suche und LRCLIB geschickt, sonst nichts.",
            12.0,
            normal,
            &neben,
        );
        let h = hoehe(&satz, innen - 20.0);
        satz.setFrame(rect(40.0, 44.0, innen - 20.0, h));
        v.addSubview(&satz);
        let mut y = 44.0 + h + 24.0;
        let linie = NSBox::new(mtm);
        linie.setBoxType(NSBoxType::Separator);
        linie.setFrame(rect(20.0, y, innen, 1.0));
        v.addSubview(&linie);
        y += 16.0;
        let name = text(mtm, "Zwischenspeicher", 13.0, halb, &haupt);
        name.setFrame(rect(20.0, y, innen, 17.0));
        v.addSubview(&name);
        let erklaerung = absatz(
            mtm,
            "Cover und zuletzt geladene Titel. Alles lässt sich neu holen.",
            12.0,
            normal,
            &neben,
        );
        erklaerung.setFrame(rect(20.0, y + 22.0, innen, 30.0));
        v.addSubview(&erklaerung);
        let belegt = text(mtm, "Belegt: …", 12.0, normal, &haupt);
        belegt.setFrame(rect(20.0, y + 62.0, 180.0, 17.0));
        v.addSubview(&belegt);
        if app.anschluss().is_none() {
            belegt.setStringValue(&ns("Belegt: nichts"));
        }
        *self.ivars().speicher.borrow_mut() = Some(belegt);
        let a = std::rc::Rc::downgrade(&app);
        let leer = knopf(mtm, "Leeren", move || {
            let Some(app) = a.upgrade() else { return };
            let Some(cache) = app.anschluss().map(|a| a.cache().to_owned()) else {
                return;
            };
            let a = a.clone();
            app.speicher_leeren(cache, move || {
                if let Some(app) = a.upgrade()
                    && let Some(ui) = app.ui()
                {
                    ui.einstellungen.fragen();
                }
            });
        });
        leer.setEnabled(app.anschluss().is_some());
        leer.setFrame(rect(200.0, y + 55.0, 90.0, 30.0));
        v.addSubview(&leer);
    }
}

fn leeren(v: &NSView) {
    for kind in v.subviews().iter() {
        kind.removeFromSuperview();
    }
}

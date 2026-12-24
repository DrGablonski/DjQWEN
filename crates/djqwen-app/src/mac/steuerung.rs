//! Programmstart, Fensteraufbau, Symbolleiste, Menüaktionen und der Takt.

use djqwen_app::logik::protokoll::{self, abfangen, notiz};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use dispatch2::DispatchQueue;
use djqwen_app::logik::anschluss::{Tresor, Zettel, Zulieferer};
use djqwen_app::logik::auftrag::Dienst;
use djqwen_app::logik::beispiel;
use djqwen_app::logik::fassung::{self, Fassung};
use djqwen_app::logik::katalog::{Katalog, kuenstlername, titelname};
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::regie::{Einschlafen, Regie, Wiederholen};
use djqwen_app::logik::spielwerk::Probelauf;
use djqwen_app::logik::tonwerk::Tonwerk;
use djqwen_app::logik::vorgaben::Vorgaben;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
    NSBackingStoreType, NSControl, NSControlTextEditingDelegate, NSMenu, NSMenuItem,
    NSMenuItemValidation, NSSearchField, NSSearchFieldDelegate, NSSearchToolbarItem,
    NSSplitViewController, NSSplitViewItem, NSTextFieldDelegate, NSTextView, NSToolbar,
    NSToolbarDelegate, NSToolbarDisplayMode, NSToolbarFlexibleSpaceItemIdentifier,
    NSToolbarInspectorTrackingSeparatorItemIdentifier, NSToolbarItem, NSToolbarItemIdentifier,
    NSToolbarSidebarTrackingSeparatorItemIdentifier, NSToolbarSpaceItemIdentifier,
    NSToolbarToggleInspectorItemIdentifier, NSToolbarToggleSidebarItemIdentifier, NSViewController,
    NSWindow, NSWindowDelegate, NSWindowOcclusionState, NSWindowStyleMask, NSWindowToolbarStyle,
    NSWorkspace, NSWorkspaceDidWakeNotification,
};
use objc2_foundation::{
    NSActivityOptions, NSArray, NSBundle, NSNotification, NSObject, NSObjectProtocol,
    NSProcessInfo, NSRunLoop, NSRunLoopCommonModes, NSSize, NSString, NSTimer,
};
use objc2_quartz_core::{CADisplayLink, CAFrameRateRange};

use super::app::{App, Optionen, SELBST, Schwach, Ui};
use super::buehne::Buehne;
use super::einstellungen::Einstellungen;
use super::grosstext::Grosstext;
use super::hilfen::{Rahmen, ns, rect, symbol};
use super::infos::Infos;
use super::inspektor::Inspektor;
use super::leiste::Leiste;
use super::mediathek::Mediathek;
use super::medien::{Fernbefehl, geraet_angeschlossen};
use super::menue;
use super::menue::{SCHLAF_AUS, SCHLAF_TITELENDE};
use super::schluessel::{Schluesselbund, alte_adresse};
use super::schnappschuss::Schnappschuss;
use super::seite::Seite;
use super::seitenleiste::Seitenleiste;
use super::selbsttest::Selbsttest;
use super::serverprobe::Serverprobe;
use super::signale::signale_protokollieren;
use super::start::Start;
use super::verbinden::Verbinden;
use super::wiedergabe::Wiedergabe;
use super::wunschfenster::Wunschfenster;

const SUCHE: &str = "suche";
const MIXEN: &str = "mixen";
const SPIELEN: &str = "spielen";
const ZURUECK: &str = "zurueck";
const VOR: &str = "vor";

pub struct SteuerIvars {
    optionen: RefCell<Option<Optionen>>,
    app: OnceCell<Rc<App>>,
    takt: OnceCell<Retained<CADisplayLink>>,
    zuletzt: Cell<f64>,
    schnappschuss: OnceCell<Schnappschuss>,
    selbsttest: Selbsttest,
    serverprobe: OnceCell<Serverprobe>,
}

define_class!(
    // Nur für die Selbstaufnahmen: Die App läuft dann im Hintergrund, soll aber aussehen
    // wie im Vordergrund. Im Normalbetrieb bleibt das Fenster ein unverändertes NSWindow.
    #[unsafe(super(NSWindow, objc2_app_kit::NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQAufnahmeFenster"]
    struct AufnahmeFenster;

    impl AufnahmeFenster {
        #[unsafe(method(_hasActiveAppearance))]
        fn aktives_aussehen(&self) -> bool {
            true
        }

        #[unsafe(method(_hasKeyAppearance))]
        fn schluessel_aussehen(&self) -> bool {
            true
        }

        #[unsafe(method(_hasMainAppearance))]
        fn haupt_aussehen(&self) -> bool {
            true
        }

        #[unsafe(method(hasKeyAppearance))]
        fn schluessel_aussehen_offen(&self) -> bool {
            true
        }

        #[unsafe(method(hasMainAppearance))]
        fn haupt_aussehen_offen(&self) -> bool {
            true
        }

        #[unsafe(method(_hasActiveControls))]
        fn aktive_elemente(&self) -> bool {
            true
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQSteuerung"]
    #[ivars = SteuerIvars]
    pub struct Steuerung;

    unsafe impl NSObjectProtocol for Steuerung {}

    unsafe impl NSApplicationDelegate for Steuerung {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn gestartet(&self, _n: &NSNotification) {
            abfangen("applicationDidFinishLaunching", || {
            self.aufbauen();
        });
        }

        /// Das Fenster schließen lässt die Musik laufen.
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn beenden_mit_fenster(&self, _a: &NSApplication) -> bool {
            false
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn wieder_oeffnen(&self, _a: &NSApplication, sichtbar: bool) -> bool {
            abfangen("applicationShouldHandleReopen", || -> bool {
            if !sichtbar {
                self.fenster_oeffnen();
            }
            true
        }).unwrap_or(false)
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn beendet(&self, _n: &NSNotification) {
            abfangen("applicationWillTerminate", || {
            notiz("Beenden");
            self.mit(|a| a.aufraeumen());
        });
        }

        #[unsafe(method_id(applicationDockMenu:))]
        fn dock(&self, _a: &NSApplication) -> Option<Retained<NSMenu>> {
            abfangen("applicationDockMenu", || -> Option<Retained<NSMenu>> {
            self.dockmenue()
        }).unwrap_or(None)
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn sicherer_zustand(&self, _a: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSWindowDelegate for Steuerung {
        #[unsafe(method(windowDidChangeOcclusionState:))]
        fn verdeckt(&self, _n: &NSNotification) {
            abfangen("windowDidChangeOcclusionState", || {
            self.takt_anpassen();
        });
        }

        #[unsafe(method(windowDidResize:))]
        fn groesse(&self, _n: &NSNotification) {
            abfangen("windowDidResize", || {
            if let Some(ui) = self.ivars().app.get().and_then(|a| a.ui()) {
                ui.inhalt.setNeedsLayout(true);
            }
        });
        }
    }

    unsafe impl NSMenuItemValidation for Steuerung {
        #[unsafe(method(validateMenuItem:))]
        fn pruefen(&self, punkt: &NSMenuItem) -> bool {
            abfangen("validateMenuItem", || -> bool {
            self.menue_pruefen(punkt)
        }).unwrap_or(false)
        }
    }

    unsafe impl NSToolbarDelegate for Steuerung {
        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn erlaubt(&self, _t: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            let mut l = standardelemente();
            // SAFETY: Systemkonstante.
            l.push(unsafe { NSToolbarSpaceItemIdentifier }.into());
            l.push(ns(SPIELEN));
            l.push(ns(MIXEN));
            NSArray::from_retained_slice(&l)
        }

        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn standard(&self, _t: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            NSArray::from_retained_slice(&standardelemente())
        }

        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn element(
            &self,
            _t: &NSToolbar,
            kennung: &NSToolbarItemIdentifier,
            einsetzen: bool,
        ) -> Option<Retained<NSToolbarItem>> {
            abfangen("toolbar", || -> Option<Retained<NSToolbarItem>> {
            self.werkzeug(&kennung.to_string(), einsetzen)
        }).unwrap_or(None)
        }
    }

    unsafe impl NSControlTextEditingDelegate for Steuerung {
        #[unsafe(method(controlTextDidChange:))]
        fn getippt(&self, n: &NSNotification) {
            abfangen("controlTextDidChange", || {
            let Some(app) = self.ivars().app.get() else { return };
            let feld = n
                .object()
                .and_then(|o| o.downcast::<NSSearchField>().ok());
            if let Some(f) = feld {
                app.suchen(&f.stringValue().to_string(), false);
            }
        });
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn befehl(&self, c: &NSControl, _v: &NSTextView, aktion: Sel) -> bool {
            abfangen("control", || -> bool {
            // Nur die Eingabetaste schickt ab, nicht schon das Verlassen des Felds.
            self.eingabe(c, aktion)
        }).unwrap_or(false)
        }
    }

    unsafe impl NSTextFieldDelegate for Steuerung {}

    unsafe impl NSSearchFieldDelegate for Steuerung {
        #[unsafe(method(searchFieldDidEndSearching:))]
        fn suche_beendet(&self, _f: &NSSearchField) {
            abfangen("searchFieldDidEndSearching", || {
            self.mit(|a| a.suchen("", false));
        });
        }
    }

    impl Steuerung {
        #[unsafe(method(takt:))]
        fn takt(&self, link: &CADisplayLink) {
            abfangen("takt", || {
            self.schritt(link.timestamp(), 0.25);
        });
        }

        /// Halbsekündlich: Fortschritt zeigen und weiterzählen, wenn der Bildtakt ruht.
        #[unsafe(method(ruhigerTakt:))]
        fn ruhiger_takt(&self, _t: &NSTimer) {
            abfangen("ruhigerTakt", || {
            let Some(app) = self.ivars().app.get() else { return };
            if app.lage.beschaeftigt() {
                app.quellen_anzeigen();
            }
            if self.ivars().takt.get().is_some_and(|l| l.isPaused()) {
                self.schritt(objc2_quartz_core::CACurrentMediaTime(), 1.0);
            }
        });
        }

        #[unsafe(method(messTakt:))]
        fn mess_takt(&self, _t: &NSTimer) {
            abfangen("messTakt", || {
            self.schritt(objc2_quartz_core::CACurrentMediaTime(), 0.25);
        });
        }

        #[unsafe(method(aufnahme:))]
        fn aufnahme(&self, _s: Option<&AnyObject>) {
            abfangen("aufnahme", || {
            if let (Some(app), Some(s)) = (self.ivars().app.get(), self.ivars().schnappschuss.get()) {
                s.weiter(app, self);
            }
        });
        }

        #[unsafe(method(pruefschritt:))]
        fn pruefschritt(&self, _s: Option<&AnyObject>) {
            abfangen("pruefschritt", || {
            if let Some(app) = self.ivars().app.get() {
                match self.ivars().serverprobe.get() {
                    Some(probe) => probe.weiter(app, self),
                    None => self.ivars().selbsttest.weiter(app, self),
                }
            }
        });
        }

        #[unsafe(method(einstellungen:))]
        fn einstellungen(&self, _s: Option<&AnyObject>) {
            abfangen("einstellungen", || {
            if let Some(ui) = self.ivars().app.get().and_then(|a| a.ui()) {
                ui.einstellungen.oeffnen();
            }
        });
        }

        #[unsafe(method(hilfe:))]
        fn hilfe(&self, _s: Option<&AnyObject>) {
            abfangen("hilfe", || {
            let mtm = MainThreadMarker::from(self);
            let a = NSAlert::new(mtm);
            a.setMessageText(&ns(&super::hilfen::appname()));
            a.setInformativeText(&ns(
                "Deine eigene Musik aus Jellyfin, Navidrome oder einem Ordner, von DjQwen \
                 aneinandergemischt.\n\n\
                 Im Suchfeld findest du Titel, Alben und Künstler. Ein Wunsch wie „Mehr \
                 davon, aber etwas schneller“ wird mit der Eingabetaste abgeschickt.",
            ));
            a.runModal();
        });
        }

        #[unsafe(method(spieleAuswahl:))]
        fn spiele_auswahl(&self, _s: Option<&AnyObject>) {
            abfangen("spieleAuswahl", || {
            if let Some(app) = self.ivars().app.get() {
                let ids = self.auswahl();
                if ids.len() == 1 {
                    app.spiele(&ids[0]);
                } else {
                    app.spiele_reihe(&ids);
                }
            }
        });
        }

        #[unsafe(method(ausListe:))]
        fn aus_liste(&self, _s: Option<&AnyObject>) {
            abfangen("ausListe", || {
            if let Some(ui) = self.ivars().app.get().and_then(|a| a.ui()) {
                ui.inspektor.auf_zeile(|app, i| {
                    app.liste_aendern("Entfernen", |r| r.entfernen(i));
                });
            }
        });
        }

        #[unsafe(method(infos:))]
        fn infos(&self, _s: Option<&AnyObject>) {
            abfangen("infos", || {
            let auswahl = self.auswahl().into_iter().next();
            self.mit(|a| {
                if let Some(id) = auswahl.or_else(|| a.aktuell().map(|t| t.id.clone())) {
                    a.infos_zeigen(&id);
                }
            });
        });
        }

        #[unsafe(method(musikVerbinden:))]
        fn musik_verbinden(&self, _s: Option<&AnyObject>) {
            abfangen("musikVerbinden", || {
            self.mit(|a| {
                a.verbinden_offen.set(true);
                a.anzeigen(0.0);
            });
        });
        }

        #[unsafe(method(abgleichen:))]
        fn abgleichen(&self, _s: Option<&AnyObject>) {
            abfangen("abgleichen", || {
            self.mit(|a| a.alles_abgleichen());
        });
        }

        #[unsafe(method(zurueckSeite:))]
        fn zurueck_seite(&self, _s: Option<&AnyObject>) {
            abfangen("zurueckSeite", || {
            self.mit(|a| a.zurueck());
        });
        }

        #[unsafe(method(vorSeite:))]
        fn vor_seite(&self, _s: Option<&AnyObject>) {
            abfangen("vorSeite", || {
            self.mit(|a| a.vorwaerts());
        });
        }

        #[unsafe(method(favorit:))]
        fn favorit(&self, _s: Option<&AnyObject>) {
            abfangen("favorit", || {
            self.mit(|a| a.favorit_umschalten());
        });
        }

        #[unsafe(method(einschraenkungAufheben:))]
        fn einschraenkung_aufheben(&self, _s: Option<&AnyObject>) {
            abfangen("einschraenkungAufheben", || {
            self.mit(|a| a.einschraenkung_aufheben());
        });
        }

        #[unsafe(method(zufall:))]
        fn zufall(&self, _s: Option<&AnyObject>) {
            abfangen("zufall", || {
            self.mit(|a| a.zufall_umschalten());
        });
        }

        #[unsafe(method(wiederholen:))]
        fn wiederholen(&self, _s: Option<&AnyObject>) {
            abfangen("wiederholen", || {
            self.mit(|a| a.wiederholen_weiter());
        });
        }

        #[unsafe(method(schlafen:))]
        fn schlafen(&self, s: Option<&NSMenuItem>) {
            abfangen("schlafen", || {
            let Some(tag) = s.map(NSMenuItem::tag) else { return };
            self.mit(|a| a.einschlafen(einschlafart(tag)));
        });
        }

        #[unsafe(method(warteschlangeZeigen:))]
        fn warteschlange_zeigen(&self, _s: Option<&AnyObject>) {
            abfangen("warteschlangeZeigen", || {
            self.mit(|a| a.warteschlange_umschalten());
        });
        }

        #[unsafe(method(songtextZeigen:))]
        fn songtext_zeigen(&self, _s: Option<&AnyObject>) {
            abfangen("songtextZeigen", || {
            self.mit(|a| a.songtext_umschalten());
        });
        }

        #[unsafe(method(suchen:))]
        fn suchen(&self, _s: Option<&AnyObject>) {
            abfangen("suchen", || {
            if let Some(app) = self.ivars().app.get() {
                app.suche_beginnen();
            }
        });
        }

        #[unsafe(method(zeigeStart:))]
        fn zeige_start(&self, _s: Option<&AnyObject>) {
            abfangen("zeigeStart", || {
            self.mit(|a| a.zeigen(Ansicht::Start));
        });
        }

        #[unsafe(method(zeigeBuehne:))]
        fn zeige_buehne(&self, _s: Option<&AnyObject>) {
            abfangen("zeigeBuehne", || {
            self.mit(|a| a.zeigen(Ansicht::Buehne));
        });
        }

        #[unsafe(method(zeigeTitel:))]
        fn zeige_titel(&self, _s: Option<&AnyObject>) {
            abfangen("zeigeTitel", || {
            self.mit(|a| a.zeigen(Ansicht::Titel));
        });
        }

        #[unsafe(method(zeigeAlben:))]
        fn zeige_alben(&self, _s: Option<&AnyObject>) {
            abfangen("zeigeAlben", || {
            self.mit(|a| a.zeigen(Ansicht::Alben));
        });
        }

        #[unsafe(method(zeigeKuenstler:))]
        fn zeige_kuenstler(&self, _s: Option<&AnyObject>) {
            abfangen("zeigeKuenstler", || {
            self.mit(|a| a.zeigen(Ansicht::Kuenstler));
        });
        }

        #[unsafe(method(seitenleiste:))]
        fn seitenleiste(&self, s: Option<&AnyObject>) {
            abfangen("seitenleiste", || {
            if let Some(ui) = self.ivars().app.get().and_then(|a| a.ui()) {
                // SAFETY: Standardaktion von NSSplitViewController.
                unsafe { ui.teilung.toggleSidebar(s) };
            }
        });
        }

        #[unsafe(method(inspektor:))]
        fn inspektor(&self, s: Option<&AnyObject>) {
            abfangen("inspektor", || {
            if let Some(ui) = self.ivars().app.get().and_then(|a| a.ui()) {
                // SAFETY: Standardaktion von NSSplitViewController.
                unsafe { ui.teilung.toggleInspector(s) };
            }
        });
        }

        #[unsafe(method(wiedergabe:))]
        fn wiedergabe(&self, _s: Option<&AnyObject>) {
            abfangen("wiedergabe", || {
            self.mit(|a| a.umschalten());
        });
        }

        #[unsafe(method(naechster:))]
        fn naechster(&self, _s: Option<&AnyObject>) {
            abfangen("naechster", || {
            self.mit(|a| a.weiter());
        });
        }

        #[unsafe(method(vorheriger:))]
        fn vorheriger(&self, _s: Option<&AnyObject>) {
            abfangen("vorheriger", || {
            self.mit(|a| a.zurueck_titel());
        });
        }

        #[unsafe(method(fensterZeigen:))]
        fn fenster_zeigen(&self, _s: Option<&AnyObject>) {
            abfangen("fensterZeigen", || {
            self.fenster_oeffnen();
        });
        }

        #[unsafe(method(dockWiedergabe:))]
        fn dock_wiedergabe(&self, _s: Option<&AnyObject>) {
            abfangen("dockWiedergabe", || {
            self.mit(|a| a.fernbedienen(Fernbefehl::Umschalten));
        });
        }

        #[unsafe(method(dockWeiter:))]
        fn dock_weiter(&self, _s: Option<&AnyObject>) {
            abfangen("dockWeiter", || {
            self.mit(|a| a.fernbedienen(Fernbefehl::Weiter));
        });
        }

        /// Der Mac ist aus dem Ruhezustand zurück: die Tonausgabe neu aufsetzen.
        #[unsafe(method(aufgewacht:))]
        fn aufgewacht(&self, _n: &NSNotification) {
            abfangen("aufgewacht", || {
            self.ivars().zuletzt.set(0.0);
            self.mit(|a| a.regie.borrow_mut().aufwachen());
        });
        }

        #[unsafe(method(mixen:))]
        fn mixen(&self, _s: Option<&AnyObject>) {
            abfangen("mixen", || {
            self.mit(|a| a.mixen_oder_abbrechen());
        });
        }

        #[unsafe(method(abbrechen:))]
        fn abbrechen(&self, _s: Option<&AnyObject>) {
            abfangen("abbrechen", || {
            self.mit(|a| a.abbrechen());
        });
        }

        #[unsafe(method(lauter:))]
        fn lauter(&self, _s: Option<&AnyObject>) {
            abfangen("lauter", || {
            self.mit(|a| {
                let l = a.regie.borrow().lautstaerke();
                a.lautstaerke(l + 0.1);
            });
        });
        }

        #[unsafe(method(leiser:))]
        fn leiser(&self, _s: Option<&AnyObject>) {
            abfangen("leiser", || {
            self.mit(|a| {
                let l = a.regie.borrow().lautstaerke();
                a.lautstaerke(l - 0.1);
            });
        });
        }
    }
);

fn einschlafart(tag: isize) -> Option<Einschlafen> {
    match tag {
        SCHLAF_AUS => None,
        SCHLAF_TITELENDE => Some(Einschlafen::TitelEnde),
        m => Some(Einschlafen::Minuten(m.unsigned_abs() as u32)),
    }
}

fn standardelemente() -> Vec<Retained<NSString>> {
    // SAFETY: die Kennungen sind Systemkonstanten.
    unsafe {
        vec![
            NSToolbarToggleSidebarItemIdentifier.into(),
            NSToolbarSidebarTrackingSeparatorItemIdentifier.into(),
            ns(ZURUECK),
            ns(VOR),
            NSToolbarFlexibleSpaceItemIdentifier.into(),
            ns(SUCHE),
            NSToolbarInspectorTrackingSeparatorItemIdentifier.into(),
            NSToolbarFlexibleSpaceItemIdentifier.into(),
            NSToolbarToggleInspectorItemIdentifier.into(),
        ]
    }
}

/// Ordner mit den Bärenpaketen: im Programmbündel, sonst neben dem Programm.
fn baerordner() -> PathBuf {
    if let Some(p) = std::env::var_os("DJQ_BAER") {
        return p.into();
    }
    NSBundle::mainBundle()
        .resourcePath()
        .map(|p| PathBuf::from(p.to_string()).join("baer"))
        .unwrap_or_default()
}

fn optionen() -> Optionen {
    let mut o = Optionen::default();
    let mut a = std::env::args().skip(1);
    while let Some(arg) = a.next() {
        match arg.as_str() {
            "--schnappschuss" => o.schnappschuss = a.next().map(PathBuf::from),
            "--messen" => o.messen = true,
            "--vorn" => o.vorn = true,
            "--selbsttest" => o.selbsttest = true,
            "--serverprobe" => o.serverprobe = true,
            "--ohne-netzsuche" => o.ohne_netzsuche = true,
            "--bewegung-reduzieren" => o.bewegung_reduzieren = true,
            "--kontrast-erhoehen" => o.kontrast_erhoehen = true,
            "--beispiel" => o.beispiel = true,
            "--viele" => {
                o.viele = a.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                o.beispiel |= o.viele > 0;
            }
            "--daten" => o.daten = a.next().map(PathBuf::from),
            "--testordner" => o.testordner = a.next().map(PathBuf::from),
            // Alles andere (etwa Startparameter des Systems) wird übergangen.
            _ => {}
        }
    }
    o
}

/// Unter welcher Kennung die App läuft.
pub fn fassung() -> Fassung {
    let kennung = NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|k| k.to_string());
    Fassung::aus(kennung.as_deref())
}

/// Daten- und Zwischenspeicherordner.
fn ordner(o: &Optionen) -> (PathBuf, PathBuf) {
    if let Some(d) = &o.daten {
        return (d.clone(), d.join("cache"));
    }
    let heim = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library");
    let f = fassung();
    (
        heim.join("Application Support").join(f.daten),
        heim.join("Caches").join(f.cache),
    )
}

/// Wo das Protokoll liegt: Prüfläufe mit eigenen Daten schreiben dorthin.
fn protokolldatei(o: &Optionen) -> PathBuf {
    let ordner = match &o.daten {
        Some(d) if o.pruefbetrieb() => d.join("logs"),
        _ => {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Logs/DjQwen")
        }
    };
    ordner.join(fassung().protokoll)
}

pub fn starten() {
    let mtm = MainThreadMarker::new().expect("Start auf dem Hauptthread");
    let optionen = optionen();
    // Prüfläufe rühren nie die Daten des Nutzers an.
    if optionen.pruefbetrieb() && !optionen.beispiel && optionen.daten.is_none() {
        eprintln!("Prüfläufe brauchen --beispiel oder --daten <ordner>.");
        std::process::exit(2);
    }
    let probe = optionen.serverprobe.then(|| {
        match (&optionen.schnappschuss, &optionen.daten, optionen.beispiel) {
            (Some(_), Some(_), false) => Serverprobe::lesen(),
            _ => Err("--serverprobe braucht --daten <ordner> und --schnappschuss <ordner>."),
        }
        .unwrap_or_else(|meldung| {
            eprintln!("{meldung}");
            std::process::exit(2);
        })
    });
    protokoll::einrichten(protokolldatei(&optionen));
    signale_protokollieren();
    notiz("Start");
    let app = NSApplication::sharedApplication(mtm);
    // Prüfläufe: kein Dock-Symbol und kein Fokus, der Nutzer arbeitet nebenher.
    app.setActivationPolicy(if optionen.pruefbetrieb() {
        NSApplicationActivationPolicy::Accessory
    } else {
        NSApplicationActivationPolicy::Regular
    });
    let this = Steuerung::alloc(mtm).set_ivars(SteuerIvars {
        optionen: RefCell::new(Some(optionen)),
        app: OnceCell::new(),
        takt: OnceCell::new(),
        zuletzt: Cell::new(0.0),
        schnappschuss: OnceCell::new(),
        selbsttest: Selbsttest::default(),
        serverprobe: probe.map(OnceCell::from).unwrap_or_default(),
    });
    // SAFETY: init von NSObject.
    let steuerung: Retained<Steuerung> = unsafe { msg_send![super(this), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*steuerung)));
    app.run();
}

/// Ergebnisse der Arbeitsthreads auf dem Hauptthread abholen.
fn wecker() {
    DispatchQueue::main().exec_async(|| {
        abfangen("Wecker", || {
            if let Some(app) = SELBST.with_borrow(Schwach::upgrade) {
                app.dienst.einsammeln();
            }
        });
    });
}

impl Steuerung {
    fn eingabe(&self, c: &NSControl, aktion: Sel) -> bool {
        if aktion == sel!(insertNewline:)
            && let Some(app) = self.ivars().app.get()
        {
            app.suchen(&c.stringValue().to_string(), true);
            return true;
        }
        false
    }

    fn fenster_oeffnen(&self) {
        if let Some(ui) = self.ivars().app.get().and_then(|a| a.ui()) {
            ui.fenster.makeKeyAndOrderFront(None);
        }
    }

    /// Titel, Pause, Weiter und Mixen im Dock.
    fn dockmenue(&self) -> Option<Retained<NSMenu>> {
        let app = self.ivars().app.get()?;
        let mtm = MainThreadMarker::from(self);
        let menue = NSMenu::new(mtm);
        menue.setAutoenablesItems(false);
        let (titel, spielt, mischt) = {
            let r = app.regie.borrow();
            (r.aktuell().cloned(), r.spielt(), r.mischt())
        };
        let ziel: &AnyObject = self;
        let punkt = |name: &str, aktion: Option<Sel>, an: bool| {
            // SAFETY: die Steuerung kennt alle hier genutzten Aktionen.
            let p = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc(),
                    &ns(name),
                    aktion,
                    &ns(""),
                )
            };
            // SAFETY: die Steuerung lebt so lange wie das Programm.
            unsafe { p.setTarget(Some(ziel)) };
            p.setEnabled(an);
            menue.addItem(&p);
        };
        if let Some(t) = &titel {
            punkt(
                &format!("{} – {}", titelname(t), kuenstlername(t)),
                None,
                false,
            );
            menue.addItem(&NSMenuItem::separatorItem(mtm));
        }
        let laeuft = titel.is_some();
        punkt(
            if spielt { "Pause" } else { "Wiedergabe" },
            Some(sel!(dockWiedergabe:)),
            true,
        );
        punkt("Weiter", Some(sel!(dockWeiter:)), laeuft);
        punkt("Jetzt mixen", Some(sel!(mixen:)), laeuft && !mischt);
        Some(menue)
    }

    fn mit(&self, f: impl FnOnce(&Rc<App>)) {
        if let Some(a) = self.ivars().app.get() {
            f(a);
        }
    }

    fn aufbauen(&self) {
        let mtm = MainThreadMarker::from(self);
        let nsapp = NSApplication::sharedApplication(mtm);
        let optionen = self
            .ivars()
            .optionen
            .borrow_mut()
            .take()
            .unwrap_or_default();
        let aufnehmen = optionen.schnappschuss.clone();
        let probe = optionen.serverprobe;
        let messen = optionen.messen || optionen.selbsttest || probe;
        let vorn = optionen.vorn;
        let pruefen = optionen.selbsttest;
        let beispielbetrieb = optionen.beispiel;
        let zulieferer = Arc::new(Zulieferer::default());
        let mut regie = if beispielbetrieb {
            let katalog = match optionen.viele {
                0 => beispiel::katalog(),
                n => {
                    let (b, a) = beispiel::grosser_bestand(n);
                    Katalog::neu(Arc::new(b), a)
                }
            };
            Regie::beispiel(Arc::new(katalog), Box::new(Probelauf::default()))
        } else {
            let saat = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_nanos() as u64);
            let lautlos = optionen.pruefbetrieb() || optionen.vorn;
            let werk = Tonwerk::neu(zulieferer.clone(), fassung::ausgabe(lautlos))
                .geraetepruefung(geraet_angeschlossen);
            let mut r = Regie::neu(Arc::default(), Box::new(werk), saat);
            r.hintergrund = true;
            r
        };
        if beispielbetrieb && regie.stand().position > 0.0 {
            regie.umschalten();
        }
        let (daten, cache) = ordner(&optionen);
        let testlauf = optionen.pruefbetrieb();
        let app = Rc::new(App::neu(
            mtm,
            regie,
            Dienst::neu(wecker),
            optionen,
            Wiedergabe::neu(zulieferer),
        ));
        let schwach: Schwach = Rc::downgrade(&app);
        SELBST.set(schwach.clone());
        let _ = self.ivars().app.set(app.clone());
        let ziel: &AnyObject = self;
        // SAFETY: Ziel ist diese Steuerung, sie lebt so lange wie das Programm.
        let undo: Retained<AnyObject> =
            unsafe { Retained::retain(ziel as *const AnyObject as *mut AnyObject).expect("self") };
        let _ = app.undo_ziel.set(undo);

        let seitenleiste = Seitenleiste::neu(mtm, schwach.clone());
        let inspektor = Inspektor::neu(mtm, schwach.clone());
        let mediathek = Mediathek::neu(mtm, schwach.clone());
        let seite = Seite::neu(mtm, schwach.clone());
        let verbinden = Verbinden::neu(mtm, schwach.clone());
        let infos = Infos::neu(mtm, schwach.clone());
        let wunsch = Wunschfenster::neu(mtm, schwach.clone());
        let einstellungen = Einstellungen::neu(mtm, schwach.clone());
        let leiste = Leiste::neu(mtm, schwach.clone());
        let buehne = Buehne::neu(mtm, &baerordner());

        let grosstext = Grosstext::neu(mtm, schwach.clone());
        let start = Start::neu(mtm, schwach.clone());

        let inhalt = Rahmen::neu(mtm);
        inhalt.addSubview(&buehne.ansicht);
        inhalt.addSubview(&grosstext.ansicht);
        inhalt.addSubview(start.ansicht());
        for s in mediathek.ansichten() {
            inhalt.addSubview(&s);
        }
        inhalt.addSubview(&seite.ansicht());
        inhalt.addSubview(&verbinden.ansicht());
        inhalt.addSubview(&leiste.glas);
        {
            let s = schwach.clone();
            inhalt.beim_ordnen(move |_| {
                if let Some(a) = s.upgrade() {
                    a.inhalt_ordnen();
                }
            });
        }

        // Seitenleiste | Inhalt | Inspektor
        let teilung = NSSplitViewController::new(mtm);
        let spalte = |ansicht: &objc2_app_kit::NSView| {
            let c = NSViewController::new(mtm);
            c.setView(ansicht);
            c
        };
        let seiten_vc = spalte(&seitenleiste.ansicht());
        let links = NSSplitViewItem::sidebarWithViewController(&seiten_vc);
        links.setMinimumThickness(190.0);
        links.setMaximumThickness(280.0);
        let mitte = NSSplitViewItem::splitViewItemWithViewController(&spalte(&inhalt));
        mitte.setMinimumThickness(420.0);
        // Der Inhalt läuft unter Seitenleiste und Inspektor durch.
        mitte.setAutomaticallyAdjustsSafeAreaInsets(true);
        let insp_vc = spalte(&inspektor.ansicht());
        let rechts = NSSplitViewItem::inspectorWithViewController(&insp_vc);
        rechts.setMinimumThickness(270.0);
        rechts.setMaximumThickness(340.0);
        rechts.setCanCollapse(true);
        teilung.addSplitViewItem(&links);
        teilung.addSplitViewItem(&mitte);
        teilung.addSplitViewItem(&rechts);

        let art = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let klasse = if aufnehmen.is_some() {
            AufnahmeFenster::class()
        } else {
            NSWindow::class()
        };
        // SAFETY: beide Klassen sind NSWindow; vorgesehener Initialisierer.
        let fenster: Retained<NSWindow> = unsafe {
            let roh: Allocated<NSWindow> = msg_send![klasse, alloc];
            msg_send![
                roh,
                initWithContentRect: rect(0.0, 0.0, 1280.0, 800.0),
                styleMask: art,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ]
        };
        // SAFETY: wir halten das Fenster selbst.
        unsafe { fenster.setReleasedWhenClosed(false) };
        fenster.setContentViewController(Some(&teilung));
        fenster.setContentSize(NSSize::new(1280.0, 800.0));
        fenster.setContentMinSize(NSSize::new(900.0, 600.0));
        fenster.setTitle(&ns("Jetzt läuft"));
        fenster.setDelegate(Some(ProtocolObject::from_ref(self)));

        let leisten = NSToolbar::initWithIdentifier(mtm.alloc(), &ns("DjQwenSymbolleiste2"));
        leisten.setDelegate(Some(ProtocolObject::from_ref(self)));
        leisten.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        leisten.setAllowsUserCustomization(true);
        leisten.setAutosavesConfiguration(!testlauf);
        fenster.setRestorable(!testlauf);

        let ui = Ui {
            fenster: fenster.clone(),
            grosstext,
            start,
            teilung,
            leisten_spalte: links,
            inspektor_spalte: rechts,
            inhalt,
            buehne,
            leiste,
            inspektor,
            seitenleiste,
            mediathek,
            seite,
            verbinden,
            wunsch,
            einstellungen,
            infos,
            suche: RefCell::new(None),
            zurueck: RefCell::new(None),
            vor: RefCell::new(None),
        };
        let _ = app.ui.set(ui);
        fenster.setToolbar(Some(&leisten));
        fenster.setToolbarStyle(NSWindowToolbarStyle::Unified);
        menue::aufbauen(mtm, &nsapp, ziel);

        fenster.center();
        if !testlauf {
            // Größe und Lage merken.
            fenster.setFrameAutosaveName(&ns("DjQwenVorschauFenster"));
        }
        app.vorgaben_anwenden(&Vorgaben::default());
        if let Some(ui) = app.ui() {
            ui.inspektor_spalte
                .setCollapsed(fenster.frame().size.width < 1080.0);
            ui.seitenleiste.neu_aufbauen(&app.katalog());
            ui.mediathek.bestand_neu();
            ui.seite.bestand_neu();
            ui.inspektor.neu_laden();
            ui.verbinden.alte_anbieten(if !testlauf {
                alte_adresse()
            } else if aufnehmen.is_some() && !probe {
                Some("http://jellyfin.beispiel:8096".into())
            } else {
                None
            });
        }
        app.index_bauen();
        // Prüfläufe beginnen auf der Bühne, sonst begrüßt die Startseite.
        app.zeigen(if testlauf {
            Ansicht::Buehne
        } else {
            Ansicht::Start
        });
        // SAFETY: die Steuerung kennt die Aktion und lebt mit dem Programm.
        unsafe {
            NSWorkspace::sharedWorkspace()
                .notificationCenter()
                .addObserver_selector_name_object(
                    ziel,
                    sel!(aufgewacht:),
                    Some(NSWorkspaceDidWakeNotification),
                    None,
                );
        }
        if !testlauf && !beispielbetrieb {
            app.medientasten_anmelden();
        }
        if !beispielbetrieb {
            let tresor: Arc<dyn Tresor> = if testlauf {
                Arc::new(Zettel::default())
            } else {
                Arc::new(Schluesselbund)
            };
            app.start_laden(daten, cache, tresor);
        }
        // SAFETY: die Steuerung kennt die Aktion und lebt mit dem Programm.
        let ruhig = unsafe {
            NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                0.5,
                ziel,
                sel!(ruhigerTakt:),
                None,
                true,
            )
        };
        ruhig.setTolerance(0.2);
        // SAFETY: Systemkonstante.
        unsafe {
            NSRunLoop::mainRunLoop().addTimer_forMode(&ruhig, NSRunLoopCommonModes);
        }

        if let Some(ordner) = aufnehmen.filter(|_| !probe) {
            fenster.orderBack(None);
            let s = Schnappschuss::neu(ordner);
            let _ = self.ivars().schnappschuss.set(s);
            self.spaeter(1.0);
        } else {
            if messen {
                // Ohne den Nutzer zu stören: hinter den anderen Fenstern, mit eigenem Takt.
                fenster.orderBack(None);
                // SAFETY: die Steuerung kennt die Aktion und lebt mit dem Programm.
                let t = unsafe {
                    NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(
                        1.0 / 30.0,
                        ziel,
                        sel!(messTakt:),
                        None,
                        true,
                    )
                };
                // SAFETY: Systemkonstante.
                unsafe {
                    NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
                }
                // Sonst bremst App Nap die verdeckte App und die Messung wäre geschönt.
                let wach = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                    NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                    &ns("Messung oder Selbsttest"),
                );
                std::mem::forget(wach);
                if pruefen || probe {
                    self.pruefen_in(1.0);
                }
            } else {
                if vorn {
                    // Sichtbar zum Messen, aber ohne Eingaben an sich zu ziehen.
                    fenster.orderFrontRegardless();
                } else {
                    fenster.makeKeyAndOrderFront(None);
                    nsapp.activate();
                }
                // SAFETY: die Steuerung kennt die Aktion und lebt mit dem Programm.
                let link = unsafe { fenster.displayLinkWithTarget_selector(ziel, sel!(takt:)) };
                // SAFETY: Systemkonstante.
                unsafe {
                    link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes);
                }
                let _ = self.ivars().takt.set(link);
                self.takt_anpassen();
            }
        }
    }

    /// Nach der Probe: die Seiten aufnehmen.
    pub fn aufnehmen(&self, s: Schnappschuss) {
        let _ = self.ivars().schnappschuss.set(s);
        self.spaeter(0.5);
    }

    pub fn pruefen_in(&self, sekunden: f64) {
        // SAFETY: die Steuerung kennt die Aktion.
        unsafe {
            let () = msg_send![
                self,
                performSelector: sel!(pruefschritt:),
                withObject: None::<&AnyObject>,
                afterDelay: sekunden
            ];
        }
    }

    /// Die nächste Aufnahme nach einer kurzen Pause.
    pub fn spaeter(&self, sekunden: f64) {
        // SAFETY: die Steuerung kennt die Aktion.
        unsafe {
            let () = msg_send![
                self,
                performSelector: sel!(aufnahme:),
                withObject: None::<&AnyObject>,
                afterDelay: sekunden
            ];
        }
    }

    /// Verdeckt ruht der Takt; sonst reichen 30 Bilder, im Übergang 60.
    fn takt_anpassen(&self) {
        let (Some(app), Some(link)) = (self.ivars().app.get(), self.ivars().takt.get()) else {
            return;
        };
        let Some(ui) = app.ui() else { return };
        let sichtbar = ui
            .fenster
            .occlusionState()
            .contains(NSWindowOcclusionState::Visible);
        link.setPaused(!sichtbar);
        let ziel: f32 = if app.regie.borrow().mischung().is_some() {
            60.0
        } else {
            30.0
        };
        if (link.preferredFrameRateRange().preferred - ziel).abs() > 1.0 {
            link.setPreferredFrameRateRange(CAFrameRateRange::new(ziel / 2.0, ziel, ziel));
        }
        if !sichtbar {
            self.ivars().zuletzt.set(0.0);
        }
    }

    /// Zeit weiterzählen; `hoechstens` begrenzt Sprünge nach Hängern.
    fn schritt(&self, jetzt: f64, hoechstens: f64) {
        let Some(app) = self.ivars().app.get() else {
            return;
        };
        let zuletzt = self.ivars().zuletzt.replace(jetzt);
        let dt = if zuletzt > 0.0 {
            (jetzt - zuletzt).clamp(0.0, hoechstens)
        } else {
            0.0
        };
        let e = app.regie.borrow_mut().vorruecken(dt);
        app.nach(e);
        self.takt_anpassen();
    }

    fn menue_pruefen(&self, punkt: &NSMenuItem) -> bool {
        let Some(app) = self.ivars().app.get() else {
            return false;
        };
        let Some(ui) = app.ui() else { return false };
        let Some(aktion) = punkt.action() else {
            return true;
        };
        // In Textfeldern gehören Leertaste, Pfeile und Löschen dem Text.
        let tippt = NSApplication::sharedApplication(app.mtm)
            .keyWindow()
            .and_then(|w| w.firstResponder())
            .is_some_and(|r| r.downcast::<NSTextView>().is_ok());
        // Bei geschlossenem Fenster gelten die Menüs weiter.
        let haupt = ui.fenster.isKeyWindow() || !ui.fenster.isVisible();
        if aktion == sel!(zurueckSeite:) {
            return app.verlauf.borrow().kann_zurueck();
        }
        if aktion == sel!(vorSeite:) {
            return app.verlauf.borrow().kann_vor();
        }
        if aktion == sel!(abgleichen:) {
            return !app.lage.eintraege.borrow().is_empty() && app.lage.abgleiche.get() == 0;
        }
        if aktion == sel!(musikVerbinden:) {
            return !app.optionen.beispiel;
        }
        let gewaehlt = !self.auswahl().is_empty();
        let songtext = ui.inspektor.zeigt_songtext() && !ui.inspektor_spalte.isCollapsed();
        let r = app.regie.borrow();
        let laeuft = r.aktuell().is_some();
        if aktion == sel!(favorit:) {
            let an = r
                .aktuell()
                .and_then(|t| r.katalog().titel(&t.id))
                .is_some_and(|t| t.favorit);
            punkt.setState(isize::from(an));
            return laeuft;
        }
        if aktion == sel!(schlafen:) {
            punkt.setState(isize::from(r.einschlafen() == einschlafart(punkt.tag())));
            return laeuft;
        }
        if aktion == sel!(einschraenkungAufheben:) {
            return r.eingeschraenkt();
        }
        if aktion == sel!(zufall:) {
            punkt.setState(isize::from(r.zufall()));
            return laeuft;
        }
        if aktion == sel!(wiederholen:) {
            punkt.setTitle(&ns(match r.wiederholen() {
                Wiederholen::Aus => "Wiederholen: aus",
                Wiederholen::Alle => "Wiederholen: alle",
                Wiederholen::Einen => "Wiederholen: diesen Titel",
            }));
            return laeuft;
        }
        if aktion == sel!(wiedergabe:) {
            punkt.setTitle(&ns(if r.spielt() { "Pause" } else { "Wiedergabe" }));
            !tippt && haupt && laeuft
        } else if aktion == sel!(naechster:) || aktion == sel!(vorheriger:) {
            !tippt && laeuft
        } else if aktion == sel!(lauter:) || aktion == sel!(leiser:) {
            !tippt
        } else if aktion == sel!(mixen:) {
            laeuft && !r.mischt() && r.mischung().is_none()
        } else if aktion == sel!(abbrechen:) {
            r.mischt()
        } else if aktion == sel!(seitenleiste:) {
            punkt.setTitle(&ns(if ui.leisten_spalte.isCollapsed() {
                "Seitenleiste einblenden"
            } else {
                "Seitenleiste ausblenden"
            }));
            true
        } else if aktion == sel!(inspektor:) {
            punkt.setTitle(&ns(if ui.inspektor_spalte.isCollapsed() {
                "Inspektor einblenden"
            } else {
                "Inspektor ausblenden"
            }));
            true
        } else if aktion == sel!(songtextZeigen:) {
            punkt.setTitle(&ns(if songtext {
                "Songtext ausblenden"
            } else {
                "Songtext einblenden"
            }));
            true
        } else if aktion == sel!(spieleAuswahl:) {
            gewaehlt
        } else if aktion == sel!(infos:) {
            gewaehlt || laeuft
        } else if aktion == sel!(ausListe:) {
            ui.inspektor.auswahl_im_fokus()
        } else {
            true
        }
    }

    /// Die in der sichtbaren Liste gewählten Titel.
    fn auswahl(&self) -> Vec<djqwen_modell::Kennung> {
        let Some(ui) = self.ivars().app.get().and_then(|a| a.ui()) else {
            return Vec::new();
        };
        let m = ui.mediathek.gewaehlte();
        if m.is_empty() {
            ui.seite.gewaehlte()
        } else {
            m
        }
    }

    fn werkzeug(&self, kennung: &str, einsetzen: bool) -> Option<Retained<NSToolbarItem>> {
        let mtm = MainThreadMarker::from(self);
        let ziel: &AnyObject = self;
        match kennung {
            SUCHE => {
                let s = NSSearchToolbarItem::initWithItemIdentifier(mtm.alloc(), &ns(SUCHE));
                s.setLabel(&ns("Suchen"));
                s.setPaletteLabel(&ns("Suchen oder wünschen"));
                s.setPreferredWidthForSearchField(300.0);
                let feld = s.searchField();
                feld.setPlaceholderString(Some(&ns("Wünsch dir was oder such einen Titel")));
                feld.setToolTip(Some(&ns("Wünsch dir was oder such einen Titel")));
                feld.setAccessibilityLabel(Some(&ns("Suchen oder wünschen")));
                // SAFETY: die Steuerung lebt so lange wie das Feld.
                unsafe { feld.setDelegate(Some(ProtocolObject::from_ref(self))) };
                if einsetzen && let Some(ui) = self.ivars().app.get().and_then(|a| a.ui()) {
                    *ui.suche.borrow_mut() = Some(s.clone());
                }
                Some(Retained::into_super(s))
            }
            ZURUECK | VOR => {
                let zurueck = kennung == ZURUECK;
                let (name, bild, aktion) = if zurueck {
                    ("Zurück", "chevron.left", sel!(zurueckSeite:))
                } else {
                    ("Vorwärts", "chevron.right", sel!(vorSeite:))
                };
                let w = NSToolbarItem::initWithItemIdentifier(mtm.alloc(), &ns(kennung));
                w.setLabel(&ns(name));
                w.setPaletteLabel(&ns(name));
                w.setToolTip(Some(&ns(name)));
                // SAFETY: Systemkonstante.
                let mittel = unsafe { objc2_app_kit::NSFontWeightMedium };
                w.setImage(symbol(bild, 14.0, mittel).as_deref());
                // SAFETY: Ziel und Aktion passen zusammen.
                unsafe {
                    w.setTarget(Some(ziel));
                    w.setAction(Some(aktion));
                }
                w.setBordered(true);
                w.setNavigational(true);
                // Ob es zurück oder vorwärts geht, setzt die App selbst.
                w.setAutovalidates(false);
                if einsetzen && let Some(app) = self.ivars().app.get() {
                    if let Some(ui) = app.ui() {
                        let platz = if zurueck { &ui.zurueck } else { &ui.vor };
                        *platz.borrow_mut() = Some(w.clone());
                    }
                    app.pfeile_pruefen();
                }
                Some(w)
            }
            MIXEN | SPIELEN => {
                let (name, bild, aktion) = if kennung == MIXEN {
                    ("Mixen", "arrow.triangle.merge", sel!(mixen:))
                } else {
                    ("Wiedergabe", "playpause.fill", sel!(wiedergabe:))
                };
                let w = NSToolbarItem::initWithItemIdentifier(mtm.alloc(), &ns(kennung));
                w.setLabel(&ns(name));
                w.setPaletteLabel(&ns(name));
                w.setToolTip(Some(&ns(name)));
                // SAFETY: Systemkonstante.
                let mittel = unsafe { objc2_app_kit::NSFontWeightMedium };
                w.setImage(symbol(bild, 14.0, mittel).as_deref());
                // SAFETY: Ziel und Aktion passen zusammen.
                unsafe {
                    w.setTarget(Some(ziel));
                    w.setAction(Some(aktion));
                }
                w.setBordered(true);
                Some(w)
            }
            _ => None,
        }
    }
}

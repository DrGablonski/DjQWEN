//! „Woher kommt deine Musik?“: Jellyfin, Navidrome oder ein Ordner, mit klaren Fehlern am
//! Feld und dem Fortschritt beim ersten Laden.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, OnceCell, RefCell};
use std::path::PathBuf;
use std::sync::atomic::Ordering;

use djqwen_app::logik::auftrag::Spur;
use djqwen_app::logik::text::tausender;
use djqwen_modell::{Fehler, Geheimnis, QuellenArt, Zugang};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBezelStyle, NSButton, NSButtonType, NSCellImagePosition, NSColor,
    NSControlSize, NSControlStateValueOff, NSControlStateValueOn, NSFontWeightBold,
    NSFontWeightRegular, NSFontWeightSemibold, NSModalResponseOK, NSOpenPanel, NSProgressIndicator,
    NSProgressIndicatorStyle, NSScrollView, NSSecureTextField, NSSegmentSwitchTracking,
    NSSegmentedControl, NSTextAlignment, NSTextField, NSView,
};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol};

use super::app::{App, Schwach};
use super::hilfen::{Knopf, Rahmen, absatz, hoehe, knopf, ns, rect, symbol, text};

const BREITE: f64 = 520.0;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Wahl {
    #[default]
    Jellyfin,
    Navidrome,
    Ordner,
}

struct Teile {
    rollen: Retained<NSScrollView>,
    blatt: Retained<Rahmen>,
    titel: Retained<NSTextField>,
    unter: Retained<NSTextField>,
    karten: [Retained<NSButton>; 3],
    erklaerung: Retained<NSTextField>,
    adresse_name: Retained<NSTextField>,
    adresse: Retained<NSTextField>,
    adresse_fehler: Retained<NSTextField>,
    benutzer_name: Retained<NSTextField>,
    benutzer: Retained<NSTextField>,
    art: Retained<NSSegmentedControl>,
    geheim_name: Retained<NSTextField>,
    geheim: Retained<NSSecureTextField>,
    fehler: Retained<NSTextField>,
    verbinden: Retained<NSButton>,
    ordner: Retained<NSButton>,
    uebernehmen: Retained<Knopf>,
    balken: Retained<NSProgressIndicator>,
    stand: Retained<NSTextField>,
    abbrechen: Retained<Knopf>,
    zurueck: Retained<Knopf>,
    netz: Retained<NSButton>,
    netz_satz: Retained<NSTextField>,
}

pub struct VerbindenIvars {
    app: Schwach,
    teile: OnceCell<Teile>,
    wahl: Cell<Wahl>,
    /// Die Adresse aus der alten App, falls es eine gibt.
    alt: RefCell<Option<String>>,
    /// Hinweis, wenn der alte Schlüssel nicht gelesen werden durfte.
    hinweis: RefCell<String>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQVerbinden"]
    #[ivars = VerbindenIvars]
    pub struct Verbinden;

    unsafe impl NSObjectProtocol for Verbinden {}

    impl Verbinden {
        #[unsafe(method(karte:))]
        fn karte(&self, k: &NSButton) {
            abfangen("karte", || {
            let wahl = match k.tag() {
                1 => Wahl::Navidrome,
                2 => Wahl::Ordner,
                _ => Wahl::Jellyfin,
            };
            self.waehlen(wahl);
            if wahl == Wahl::Ordner {
                self.ordner_fragen();
            }
        });
        }

        #[unsafe(method(art:))]
        fn art_(&self, _s: Option<&AnyObject>) {
            abfangen("art", || {
            self.beschriften();
        });
        }

        #[unsafe(method(verbinden:))]
        fn verbinden_(&self, _s: Option<&AnyObject>) {
            abfangen("verbinden", || {
            self.abschicken();
        });
        }

        #[unsafe(method(ordner:))]
        fn ordner_(&self, _s: Option<&AnyObject>) {
            abfangen("ordner", || {
            self.ordner_fragen();
        });
        }

        #[unsafe(method(netz:))]
        fn netz_(&self, k: &NSButton) {
            abfangen("netz", || {
            let an = k.state() == NSControlStateValueOn;
            if let Some(app) = self.ivars().app.upgrade() {
                app.vorgaben_aendern(|v| v.netzsuche = an);
            }
        });
        }
    }
);

impl Verbinden {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(VerbindenIvars {
            app,
            teile: OnceCell::new(),
            wahl: Cell::default(),
            alt: RefCell::default(),
            hinweis: RefCell::default(),
        });
        // SAFETY: init von NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.aufbauen(mtm);
        this
    }

    fn aufbauen(&self, mtm: MainThreadMarker) {
        let ziel: &AnyObject = self;
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, halb, fett) =
            unsafe { (NSFontWeightRegular, NSFontWeightSemibold, NSFontWeightBold) };
        let haupt = NSColor::labelColor();
        let neben = NSColor::secondaryLabelColor();
        let rot = NSColor::systemRedColor();
        let mittig = |t: &NSTextField| t.setAlignment(NSTextAlignment::Center);
        let titel = absatz(mtm, "Woher kommt deine Musik?", 28.0, fett, &haupt);
        let unter = absatz(
            mtm,
            "DjQwen spielt deine eigene Sammlung. Weitere Quellen kannst du später in den \
             Einstellungen hinzufügen.",
            13.0,
            normal,
            &neben,
        );
        mittig(&titel);
        mittig(&unter);
        let karten = [
            ("Jellyfin", "server.rack"),
            ("Navidrome", "music.note.house"),
            ("Musikordner", "folder"),
        ]
        .map(|(name, bild)| {
            // SAFETY: Ziel und Aktion passen zusammen.
            let k = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &ns(name),
                    Some(ziel),
                    Some(sel!(karte:)),
                    mtm,
                )
            };
            k.setButtonType(NSButtonType::PushOnPushOff);
            k.setBezelStyle(NSBezelStyle::FlexiblePush);
            // Etwas Luft zwischen Zeichen und Name.
            let zeichen = symbol(bild, 22.0, normal);
            if let Some(z) = &zeichen {
                let g = z.size();
                z.setAlignmentRect(rect(0.0, -6.0, g.width, g.height + 6.0));
            }
            k.setImage(zeichen.as_deref());
            k.setImagePosition(NSCellImagePosition::ImageAbove);
            // Zeichen und Name zusammen in die Mitte, nicht an den oberen Rand.
            k.setImageHugsTitle(true);
            k
        });
        for (i, k) in karten.iter().enumerate() {
            k.setTag(i as isize);
        }
        let erklaerung = absatz(mtm, "", 12.0, normal, &neben);
        mittig(&erklaerung);
        let name = |s: &str| text(mtm, s, 12.0, halb, &haupt);
        let feld = |platz: &str, ansage: &str| {
            let f = NSTextField::textFieldWithString(&ns(""), mtm);
            f.setPlaceholderString(Some(&ns(platz)));
            f.setAccessibilityLabel(Some(&ns(ansage)));
            f.setControlSize(NSControlSize::Large);
            f
        };
        let adresse = feld("z. B. 192.168.1.10:8096", "Adresse des Servers");
        let benutzer = feld("", "Benutzername");
        let geheim = NSSecureTextField::new(mtm);
        geheim.setControlSize(NSControlSize::Large);
        let namen = NSArray::from_retained_slice(&[ns("Passwort"), ns("API-Schlüssel")]);
        // SAFETY: Ziel und Aktion passen zusammen.
        let art = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &namen,
                NSSegmentSwitchTracking::SelectOne,
                Some(ziel),
                Some(sel!(art:)),
                mtm,
            )
        };
        art.setSelectedSegment(0);
        art.setAccessibilityLabel(Some(&ns("Anmelden mit")));
        let druck = |titel: &str, aktion| {
            // SAFETY: Ziel und Aktion passen zusammen.
            let k = unsafe {
                NSButton::buttonWithTitle_target_action(&ns(titel), Some(ziel), Some(aktion), mtm)
            };
            k.setControlSize(NSControlSize::Large);
            k
        };
        let verbinden = druck("Verbinden", sel!(verbinden:));
        verbinden.setKeyEquivalent(&ns("\r"));
        let ordner = druck("Ordner wählen …", sel!(ordner:));
        let app = self.ivars().app.clone();
        let uebernehmen = knopf(mtm, "Aus der alten DjQwen-App übernehmen", move || {
            if let Some(ui) = app.upgrade().as_ref().and_then(|a| a.ui()) {
                ui.verbinden.alte_uebernehmen();
            }
        });
        let balken = NSProgressIndicator::new(mtm);
        balken.setStyle(NSProgressIndicatorStyle::Bar);
        balken.setAccessibilityLabel(Some(&ns("Fortschritt")));
        let stand = absatz(mtm, "", 13.0, normal, &haupt);
        mittig(&stand);
        let app = self.ivars().app.clone();
        let abbrechen = knopf(mtm, "Abbrechen", move || {
            if let Some(app) = app.upgrade() {
                app.abgleich_abbrechen();
            }
        });
        let app = self.ivars().app.clone();
        let zurueck = knopf(mtm, "Zurück zur Musik", move || {
            if let Some(app) = app.upgrade() {
                app.verbinden_offen.set(false);
                app.anzeigen(0.0);
            }
        });
        let adresse_fehler = absatz(mtm, "", 12.0, normal, &rot);
        let fehler = absatz(mtm, "", 12.0, normal, &rot);
        for f in [&adresse_fehler, &fehler] {
            f.setSelectable(true);
        }

        // SAFETY: Ziel und Aktion passen zusammen.
        let netz = unsafe {
            NSButton::checkboxWithTitle_target_action(
                &ns("Fehlende Cover und Songtexte im Netz suchen"),
                Some(ziel),
                Some(sel!(netz:)),
                mtm,
            )
        };
        let netz_satz = absatz(
            mtm,
            "Dafür gehen Künstler und Titel an MusicBrainz, iTunes und LRCLIB.",
            11.0,
            normal,
            &neben,
        );
        mittig(&netz_satz);

        let blatt = Rahmen::neu(mtm);
        let rollen = NSScrollView::new(mtm);
        rollen.setDocumentView(Some(&blatt));
        rollen.setHasVerticalScroller(true);
        rollen.setAutohidesScrollers(true);
        rollen.setDrawsBackground(false);
        rollen.setHidden(true);
        rollen.setAccessibilityLabel(Some(&ns("Musik verbinden")));
        let adresse_name = name("Adresse des Servers");
        let benutzer_name = name("Benutzername");
        let geheim_name = name("Passwort");
        for v in [
            &**titel as &NSView,
            &unter,
            &karten[0],
            &karten[1],
            &karten[2],
            &erklaerung,
            &adresse_name,
            &adresse,
            &adresse_fehler,
            &benutzer_name,
            &benutzer,
            &art,
            &geheim_name,
            &geheim,
            &fehler,
            &verbinden,
            &ordner,
            &uebernehmen,
            &balken,
            &stand,
            &abbrechen,
            &zurueck,
            &netz,
            &netz_satz,
        ] {
            blatt.addSubview(v);
        }
        let app = self.ivars().app.clone();
        blatt.beim_ordnen(move |_| {
            if let Some(ui) = app.upgrade().as_ref().and_then(|a| a.ui()) {
                ui.verbinden.ordnen();
            }
        });
        let _ = self.ivars().teile.set(Teile {
            rollen,
            blatt,
            titel,
            unter,
            karten,
            erklaerung,
            adresse_name,
            adresse,
            adresse_fehler,
            benutzer_name,
            benutzer,
            art,
            geheim_name,
            geheim,
            fehler,
            verbinden,
            ordner,
            uebernehmen,
            balken,
            stand,
            abbrechen,
            zurueck,
            netz,
            netz_satz,
        });
        self.waehlen(Wahl::Jellyfin);
    }

    pub fn ansicht(&self) -> Retained<NSView> {
        Retained::into_super(self.ivars().teile.get().expect("aufgebaut").rollen.clone())
    }

    /// Die Adresse der alten App anbieten (nur die Adresse, der Schlüssel erst beim Klick).
    pub fn alte_anbieten(&self, adresse: Option<String>) {
        *self.ivars().alt.borrow_mut() = adresse;
        self.auffrischen();
    }

    fn waehlen(&self, wahl: Wahl) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        self.ivars().wahl.set(wahl);
        for (i, k) in t.karten.iter().enumerate() {
            let an = i == wahl as usize;
            k.setState(isize::from(an));
        }
        if let Some(app) = self.ivars().app.upgrade() {
            *app.lage.meldung.borrow_mut() = None;
        }
        self.ivars().hinweis.borrow_mut().clear();
        self.auffrischen();
    }

    /// Feldnamen und Erklärung zur Wahl.
    fn beschriften(&self) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        let wahl = self.ivars().wahl.get();
        let schluessel = wahl == Wahl::Jellyfin && t.art.selectedSegment() == 1;
        t.erklaerung.setStringValue(&ns(match wahl {
            Wahl::Jellyfin => "Dein Jellyfin-Server. Das Passwort wird nicht gespeichert.",
            Wahl::Navidrome => "Dein Navidrome-Server (oder ein anderer mit Subsonic).",
            Wahl::Ordner => {
                "Ein Ordner mit Musikdateien auf diesem Mac, einer Festplatte oder im Netzwerk."
            }
        }));
        t.geheim_name.setStringValue(&ns(if schluessel {
            "API-Schlüssel"
        } else {
            "Passwort"
        }));
        t.geheim.setAccessibilityLabel(Some(&ns(if schluessel {
            "API-Schlüssel"
        } else {
            "Passwort"
        })));
        t.benutzer_name.setStringValue(&ns(if schluessel {
            "Benutzername (nur bei mehreren Konten nötig)"
        } else {
            "Benutzername"
        }));
    }

    /// Fehler, Fortschritt und Sichtbarkeit auf den Stand bringen; Eingaben bleiben.
    pub fn auffrischen(&self) {
        let (Some(t), Some(app)) = (self.ivars().teile.get(), self.ivars().app.upgrade()) else {
            return;
        };
        self.beschriften();
        let wahl = self.ivars().wahl.get();
        let lage = &app.lage;
        let anmelden = lage.anmelden.get();
        let laedt = lage.abgleiche.get() > 0;
        let arbeitet = anmelden || laedt || lage.oeffnet.get();
        let server = wahl != Wahl::Ordner;

        let meldung = lage.meldung.borrow().clone();
        let oeffnen = lage.oeffnen_fehler.borrow().clone();
        let hinweis = self.ivars().hinweis.borrow().clone();
        let abgleich_fehler = lage
            .eintraege
            .borrow()
            .iter()
            .find(|e| !e.fehler.is_empty())
            .map(|e| format!("{} ließ sich nicht laden. {}", e.art.name(), e.fehler));
        let schluessel = t.art.selectedSegment() == 1 && wahl == Wahl::Jellyfin;
        let (oben, unten) = match meldung {
            Some(Fehler::Abgelehnt) => (
                String::new(),
                if schluessel {
                    "Der Server lehnt diesen API-Schlüssel ab.".into()
                } else {
                    Fehler::Abgelehnt.to_string()
                },
            ),
            Some(Fehler::Unlesbar(s)) => (s, String::new()),
            // Der Zertifikatstext steht für sich, ohne „Nicht erreichbar:“ davor.
            Some(Fehler::NichtErreichbar(s)) if s.starts_with("Das Zertifikat") => {
                (s, String::new())
            }
            Some(e) => (e.to_string(), String::new()),
            None => (
                String::new(),
                oeffnen.or(abgleich_fehler).unwrap_or(hinweis),
            ),
        };
        // Beim Ordner gibt es kein Adressfeld: alles unten anzeigen.
        let (oben, unten) = if server {
            (oben, unten)
        } else {
            (String::new(), format!("{oben}{unten}"))
        };
        let fehlt = oben.is_empty() || arbeitet;
        t.adresse_fehler.setStringValue(&ns(&oben));
        t.adresse_fehler.setHidden(fehlt);
        t.fehler.setStringValue(&ns(&unten));
        t.fehler.setHidden(unten.is_empty() || arbeitet);

        for v in [
            &**t.adresse_name as &NSView,
            &t.adresse,
            &t.benutzer_name,
            &t.benutzer,
            &t.geheim_name,
            &t.geheim,
            &t.verbinden,
        ] {
            v.setHidden(!server || laedt);
        }
        t.art.setHidden(wahl != Wahl::Jellyfin || laedt);
        t.ordner.setHidden(server || laedt);
        t.erklaerung.setHidden(laedt);
        for k in &t.karten {
            k.setHidden(laedt);
            k.setEnabled(!arbeitet);
        }
        t.verbinden.setEnabled(!arbeitet);
        t.verbinden.setTitle(&ns(if anmelden {
            "Verbinde …"
        } else {
            "Verbinden"
        }));
        t.ordner.setEnabled(!arbeitet);
        t.uebernehmen
            .setHidden(self.ivars().alt.borrow().is_none() || laedt || wahl != Wahl::Jellyfin);
        t.uebernehmen.setEnabled(!arbeitet);

        let fertig = lage.fortgang.fertig.load(Ordering::Relaxed);
        let gesamt = lage.fortgang.gesamt.load(Ordering::Relaxed);
        t.balken.setHidden(!arbeitet);
        if arbeitet {
            let unbestimmt = !laedt || gesamt == 0;
            t.balken.setIndeterminate(unbestimmt);
            if unbestimmt {
                // SAFETY: ohne Absender.
                unsafe { t.balken.startAnimation(None) };
            } else {
                t.balken.setMaxValue(gesamt as f64);
                t.balken.setDoubleValue(fertig as f64);
            }
        }
        let stand = if laedt {
            match (gesamt, fertig) {
                (0, 0) => "Deine Musik wird geladen …".to_owned(),
                (0, f) => format!("Deine Musik wird geladen: {} Titel", tausender(f)),
                (g, f) => format!(
                    "Deine Musik wird geladen: {} von {} Titeln",
                    tausender(f),
                    tausender(g)
                ),
            }
        } else if anmelden {
            "Verbinde mit dem Server …".into()
        } else if lage.oeffnet.get() {
            "Deine Mediathek wird geöffnet …".into()
        } else {
            String::new()
        };
        t.stand.setStringValue(&ns(&stand));
        t.stand.setHidden(!arbeitet);
        t.abbrechen.setHidden(!laedt);
        t.netz.setHidden(laedt);
        t.netz_satz.setHidden(laedt);
        t.netz.setState(if app.vorgaben.borrow().netzsuche {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        t.netz.setEnabled(!arbeitet);
        t.zurueck
            .setHidden(app.katalog().ist_leer() && !app.optionen.beispiel);
        t.blatt.setNeedsLayout(true);
    }

    fn ordnen(&self) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        let sicht = t.rollen.contentSize();
        let b = BREITE.min(sicht.width - 48.0).max(200.0);
        let x = ((sicht.width - b) / 2.0).round();
        let mut y = 36.0;
        // Umbrechende Texte nach ihrer Höhe, der Rest nach festen Maßen.
        let text = |f: &NSTextField, y: &mut f64, nach: f64| {
            if !f.isHidden() {
                f.setPreferredMaxLayoutWidth(b);
                let h = hoehe(f, b);
                f.setFrame(rect(x, *y, b, h));
                *y += h + nach;
            }
        };
        let fest = |v: &NSView, y: &mut f64, breite: f64, h: f64, nach: f64| {
            if !v.isHidden() {
                v.setFrame(rect(x + ((b - breite) / 2.0).round(), *y, breite, h));
                *y += h + nach;
            }
        };
        text(&t.titel, &mut y, 8.0);
        text(&t.unter, &mut y, 24.0);
        if !t.karten[0].isHidden() {
            let k = ((b - 24.0) / 3.0).floor();
            for (i, karte) in t.karten.iter().enumerate() {
                karte.setFrame(rect(x + i as f64 * (k + 12.0), y, k, 68.0));
            }
            y += 80.0;
        }
        text(&t.erklaerung, &mut y, 18.0);
        let breit = b.min(360.0);
        let links = x + ((b - breit) / 2.0).round();
        let feld = |v: &NSView, y: &mut f64, h: f64, nach: f64| {
            if !v.isHidden() {
                v.setFrame(rect(links, *y, breit, h));
                *y += h + nach;
            }
        };
        let zeile = |f: &NSTextField, y: &mut f64, nach: f64| {
            if !f.isHidden() {
                f.setPreferredMaxLayoutWidth(breit);
                let h = hoehe(f, breit);
                f.setFrame(rect(links, *y, breit, h));
                *y += h + nach;
            }
        };
        fest(
            &t.uebernehmen,
            &mut y,
            t.uebernehmen.intrinsicContentSize().width + 16.0,
            30.0,
            16.0,
        );
        zeile(&t.adresse_name, &mut y, 4.0);
        feld(&t.adresse, &mut y, 28.0, 6.0);
        zeile(&t.adresse_fehler, &mut y, 6.0);
        zeile(&t.benutzer_name, &mut y, 4.0);
        feld(&t.benutzer, &mut y, 28.0, 10.0);
        fest(&t.art, &mut y, breit, 24.0, 10.0);
        zeile(&t.geheim_name, &mut y, 4.0);
        feld(&t.geheim, &mut y, 28.0, 6.0);
        zeile(&t.fehler, &mut y, 6.0);
        y += 10.0;
        fest(&t.verbinden, &mut y, 160.0, 32.0, 10.0);
        fest(&t.ordner, &mut y, 180.0, 32.0, 10.0);
        y += 6.0;
        fest(
            &t.netz,
            &mut y,
            t.netz.intrinsicContentSize().width + 4.0,
            20.0,
            2.0,
        );
        text(&t.netz_satz, &mut y, 12.0);
        fest(&t.balken, &mut y, breit, 16.0, 8.0);
        text(&t.stand, &mut y, 12.0);
        fest(&t.abbrechen, &mut y, 120.0, 30.0, 10.0);
        fest(&t.zurueck, &mut y, 170.0, 30.0, 10.0);
        t.blatt.setFrameSize(objc2_foundation::NSSize::new(
            sicht.width,
            (y + 24.0).max(sicht.height),
        ));
    }

    /// Ordner oder Server: die Eingaben abschicken.
    fn abschicken(&self) {
        let (Some(t), Some(app)) = (self.ivars().teile.get(), self.ivars().app.upgrade()) else {
            return;
        };
        let art = match self.ivars().wahl.get() {
            Wahl::Jellyfin => QuellenArt::Jellyfin,
            Wahl::Navidrome => QuellenArt::Navidrome,
            Wahl::Ordner => return,
        };
        self.ivars().hinweis.borrow_mut().clear();
        let adresse = t.adresse.stringValue().to_string().trim().to_owned();
        let benutzer = t.benutzer.stringValue().to_string().trim().to_owned();
        let geheim = t.geheim.stringValue().to_string();
        let schluessel = art == QuellenArt::Jellyfin && t.art.selectedSegment() == 1;
        let fehlt = if adresse.is_empty() {
            Some(Fehler::Unlesbar(
                "Bitte gib die Adresse des Servers ein.".into(),
            ))
        } else if schluessel && geheim.trim().is_empty() {
            Some(Fehler::Unlesbar("Bitte gib den API-Schlüssel ein.".into()))
        } else if !schluessel && benutzer.is_empty() {
            Some(Fehler::Unlesbar("Bitte gib den Benutzernamen ein.".into()))
        } else {
            None
        };
        if let Some(f) = fehlt {
            *app.lage.meldung.borrow_mut() = Some(f);
            self.auffrischen();
            return;
        }
        app.quelle_verbinden(Zugang {
            art,
            adresse,
            benutzer,
            geheimnis: if schluessel {
                Geheimnis::Schluessel(geheim.trim().to_owned())
            } else {
                Geheimnis::Passwort(geheim)
            },
        });
    }

    fn ordner_fragen(&self) {
        let Some(app) = self.ivars().app.upgrade() else {
            return;
        };
        let Some(ui) = app.ui() else { return };
        let mtm = MainThreadMarker::from(self);
        let wahl = NSOpenPanel::openPanel(mtm);
        wahl.setCanChooseDirectories(true);
        wahl.setCanChooseFiles(false);
        wahl.setAllowsMultipleSelection(false);
        wahl.setPrompt(Some(&ns("Verwenden")));
        wahl.setMessage(Some(&ns("Welcher Ordner enthält deine Musik?")));
        let (a, w) = (std::rc::Rc::downgrade(&app), wahl.clone());
        let block = block2::RcBlock::new(move |antwort| {
            abfangen("Ordnerwahl", || {
                if antwort != NSModalResponseOK {
                    return;
                }
                let pfad = w
                    .URL()
                    .and_then(|u| u.path())
                    .map(|p| PathBuf::from(p.to_string()));
                if let (Some(app), Some(pfad)) = (a.upgrade(), pfad) {
                    app.ordner_verbinden(&pfad);
                }
            });
        });
        wahl.beginSheetModalForWindow_completionHandler(&ui.fenster, &block);
    }

    /// Adresse eintragen und den Schlüssel der alten App holen (macOS fragt dabei nach).
    fn alte_uebernehmen(&self) {
        let (Some(t), Some(app)) = (self.ivars().teile.get(), self.ivars().app.upgrade()) else {
            return;
        };
        let Some(adresse) = self.ivars().alt.borrow().clone() else {
            return;
        };
        t.adresse.setStringValue(&ns(&adresse));
        t.art.setSelectedSegment(1);
        t.benutzer.setStringValue(&ns(""));
        self.ivars().hinweis.borrow_mut().clear();
        *app.lage.meldung.borrow_mut() = None;
        self.auffrischen();
        // Prüfläufe fassen den Schlüsselbund der alten App nicht an.
        if app.optionen.pruefbetrieb() {
            return;
        }
        let schwach = std::rc::Rc::downgrade(&app);
        app.dienst.auftrag(
            Spur::Neben,
            super::schluessel::alter_schluessel,
            move |ergebnis| {
                let Some(app) = schwach.upgrade() else { return };
                if let Some(ui) = app.ui() {
                    ui.verbinden.alter_schluessel(&app, ergebnis);
                }
            },
        );
    }

    fn alter_schluessel(&self, app: &App, ergebnis: Option<Result<String, String>>) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        match ergebnis {
            Some(Ok(k)) => t.geheim.setStringValue(&ns(&k)),
            Some(Err(e)) => *self.ivars().hinweis.borrow_mut() = e,
            None => {
                *self.ivars().hinweis.borrow_mut() = "Der Schlüssel ließ sich nicht lesen.".into();
            }
        }
        *app.lage.meldung.borrow_mut() = None;
        self.auffrischen();
    }

    pub fn zuruecksetzen(&self) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        for f in [&t.adresse, &t.benutzer] {
            f.setStringValue(&ns(""));
        }
        t.geheim.setStringValue(&ns(""));
        self.ivars().hinweis.borrow_mut().clear();
    }

    /// Für Aufnahmen und Selbsttest: Felder füllen und abschicken wie von Hand.
    pub fn ausfuellen(&self, adresse: &str, benutzer: &str, geheim: &str) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        t.adresse.setStringValue(&ns(adresse));
        t.benutzer.setStringValue(&ns(benutzer));
        t.geheim.setStringValue(&ns(geheim));
    }

    /// Eine Karte wählen, ohne den Ordnerdialog zu öffnen.
    pub fn karte_waehlen(&self, i: usize) {
        self.waehlen([Wahl::Jellyfin, Wahl::Navidrome, Wahl::Ordner][i.min(2)]);
    }

    pub fn druecken_verbinden(&self) {
        self.abschicken();
    }

    /// Der sichtbare Fehlertext.
    pub fn fehlertext(&self) -> String {
        let Some(t) = self.ivars().teile.get() else {
            return String::new();
        };
        [&t.adresse_fehler, &t.fehler]
            .iter()
            .filter(|f| !f.isHidden())
            .map(|f| f.stringValue().to_string())
            .collect()
    }
}

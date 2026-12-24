//! Die schwebende Glasleiste unten: Titel und Herz, Steuerung samt Fortschritt, Songtext,
//! Warteschlange, Lautstärke und Mixen.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use djqwen_app::logik::katalog::{album_titel, kuenstlername, titelname};
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::regie::Wiederholen;
use djqwen_app::logik::text::zeit;
use djqwen_modell::{Kennung, Titel};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBezelStyle, NSButton, NSCellImagePosition, NSColor, NSControlSize, NSFont,
    NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold, NSGlassEffectView, NSImageView,
    NSSlider, NSTextAlignment, NSTextField, NSTintProminence,
};
use objc2_foundation::{NSObject, NSObjectProtocol};

use super::app::{App, LEISTE_HOEHE, Schwach};
use super::bilder::{CoverBild, KLEIN};
use super::hilfen::{Knopf, Rahmen, flaechenknopf, nebentext, ns, rect, symbol, symbolknopf, text};

/// Was die Leiste zeigt.
pub struct Leistenstand {
    pub titel: Option<Arc<Titel>>,
    pub spielt: bool,
    pub mischt: bool,
    pub position: f64,
    pub dauer: f64,
    pub lautstaerke: f64,
    pub zufall: bool,
    pub wiederholen: Wiederholen,
    pub favorit: bool,
    pub songtext: bool,
    pub warteschlange: bool,
    /// Störung oder „Lädt …“; steht statt des Künstlers da.
    pub meldung: Option<String>,
}

struct Teile {
    cover: Retained<CoverBild>,
    zum_album: Retained<Knopf>,
    herz: Retained<NSButton>,
    zufall: Retained<NSButton>,
    wiederholen: Retained<NSButton>,
    songtext: Retained<NSButton>,
    liste: Retained<NSButton>,
    titel: Retained<NSTextField>,
    kuenstler: Retained<NSTextField>,
    zurueck: Retained<NSButton>,
    spielen: Retained<NSButton>,
    weiter: Retained<NSButton>,
    zeit_links: Retained<NSTextField>,
    fortschritt: Retained<NSSlider>,
    zeit_rechts: Retained<NSTextField>,
    laut_bild: Retained<NSImageView>,
    laut: Retained<NSSlider>,
    mixen: Retained<NSButton>,
}

pub struct LeisteIvars {
    app: Schwach,
    teile: std::cell::OnceCell<Teile>,
    /// Zuletzt gezeigt: Titel samt Länge, spielt, mischt, Sekunde, Songtext offen.
    stand: RefCell<Option<Gezeigt>>,
    album: RefCell<Option<Kennung>>,
}

#[derive(Clone, PartialEq)]
struct Gezeigt {
    titel: Option<Arc<Titel>>,
    spielt: bool,
    mischt: bool,
    sekunde: u64,
    dauer: u64,
    zufall: bool,
    wiederholen: Wiederholen,
    favorit: bool,
    songtext: bool,
    warteschlange: bool,
    meldung: Option<String>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQLeiste"]
    #[ivars = LeisteIvars]
    pub struct LeisteZiel;

    unsafe impl NSObjectProtocol for LeisteZiel {}

    impl LeisteZiel {
        #[unsafe(method(spielen:))]
        fn spielen(&self, _s: Option<&AnyObject>) {
            abfangen("spielen", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.umschalten();
            }
        });
        }

        #[unsafe(method(zurueck:))]
        fn zurueck(&self, _s: Option<&AnyObject>) {
            abfangen("zurueck", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.zurueck_titel();
            }
        });
        }

        #[unsafe(method(weiter:))]
        fn weiter(&self, _s: Option<&AnyObject>) {
            abfangen("weiter", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.weiter();
            }
        });
        }

        #[unsafe(method(mixen:))]
        fn mixen(&self, _s: Option<&AnyObject>) {
            abfangen("mixen", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.mixen_oder_abbrechen();
            }
        });
        }

        #[unsafe(method(herz:))]
        fn herz(&self, _s: Option<&AnyObject>) {
            abfangen("herz", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.favorit_umschalten();
            }
        });
        }

        #[unsafe(method(zufall:))]
        fn zufall(&self, _s: Option<&AnyObject>) {
            abfangen("zufall", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.zufall_umschalten();
            }
        });
        }

        #[unsafe(method(wiederholen:))]
        fn wiederholen(&self, _s: Option<&AnyObject>) {
            abfangen("wiederholen", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.wiederholen_weiter();
            }
        });
        }

        #[unsafe(method(warteschlange:))]
        fn warteschlange(&self, _s: Option<&AnyObject>) {
            abfangen("warteschlange", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.warteschlange_umschalten();
            }
        });
        }

        #[unsafe(method(songtext:))]
        fn songtext(&self, _s: Option<&AnyObject>) {
            abfangen("songtext", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.songtext_umschalten();
            }
        });
        }

        #[unsafe(method(springen:))]
        fn springen(&self, regler: &NSSlider) {
            abfangen("springen", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.springen(regler.doubleValue());
            }
        });
        }

        #[unsafe(method(lautstaerke:))]
        fn lautstaerke(&self, regler: &NSSlider) {
            abfangen("lautstaerke", || {
            if let Some(a) = self.ivars().app.upgrade() {
                a.lautstaerke(regler.doubleValue());
            }
        });
        }
    }
);

/// Glasansicht samt Ziel der Bedienelemente.
pub struct Leiste {
    pub glas: Retained<NSGlassEffectView>,
    inhalt: Retained<Rahmen>,
    ziel: Retained<LeisteZiel>,
    deckung: Cell<Option<bool>>,
}

impl Leiste {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Self {
        let ziel = LeisteZiel::alloc(mtm).set_ivars(LeisteIvars {
            app: app.clone(),
            teile: std::cell::OnceCell::new(),
            stand: RefCell::default(),
            album: RefCell::default(),
        });
        // SAFETY: init von NSObject.
        let ziel: Retained<LeisteZiel> = unsafe { msg_send![super(ziel), init] };
        let z: &AnyObject = &ziel;

        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, mittel, halb) = unsafe {
            (
                NSFontWeightRegular,
                NSFontWeightMedium,
                NSFontWeightSemibold,
            )
        };
        let haupt = NSColor::labelColor();
        let neben = NSColor::secondaryLabelColor();
        let bild = CoverBild::neu(mtm, 8.0);
        let z2 = objc2::rc::Weak::from_retained(&ziel);
        let zum_album = flaechenknopf(mtm, "Zum Album", move || {
            let album = z2.load().and_then(|z| z.ivars().album.borrow().clone());
            if let (Some(app), Some(album)) = (app.upgrade(), album) {
                app.zeigen(Ansicht::Album(album));
            }
        });
        zum_album.setToolTip(Some(&ns("Zum Album")));
        let songtext = symbolknopf(mtm, "quote.bubble", 15.0, "Songtext", z, sel!(songtext:));
        songtext.setToolTip(Some(&ns("Songtext (⌘U)")));
        let herz = symbolknopf(mtm, "heart", 14.0, "Favorit", z, sel!(herz:));
        let zufall = symbolknopf(mtm, "shuffle", 13.0, "Zufall", z, sel!(zufall:));
        let wiederholen = symbolknopf(mtm, "repeat", 13.0, "Wiederholen", z, sel!(wiederholen:));
        let liste = symbolknopf(
            mtm,
            "list.bullet",
            15.0,
            "Als Nächstes",
            z,
            sel!(warteschlange:),
        );
        liste.setToolTip(Some(&ns("Als Nächstes (⌥⌘U)")));
        let titel = text(mtm, "", 13.0, halb, &haupt);
        let kuenstler = nebentext(mtm, "", 11.0, normal);
        let zurueck = symbolknopf(
            mtm,
            "backward.fill",
            14.0,
            "Vorheriger Titel",
            z,
            sel!(zurueck:),
        );
        let spielen = symbolknopf(mtm, "play.fill", 20.0, "Wiedergabe", z, sel!(spielen:));
        let weiter = symbolknopf(
            mtm,
            "forward.fill",
            14.0,
            "Nächster Titel",
            z,
            sel!(weiter:),
        );
        let ziffern = NSFont::monospacedDigitSystemFontOfSize_weight(11.0, mittel);
        let zeit_links = nebentext(mtm, "0:00", 11.0, mittel);
        let zeit_rechts = nebentext(mtm, "-0:00", 11.0, mittel);
        zeit_links.setFont(Some(&ziffern));
        zeit_rechts.setFont(Some(&ziffern));
        zeit_links.setAlignment(NSTextAlignment::Right);
        let regler = |ansage: &str, aktion| {
            // SAFETY: Ziel und Aktion passen zusammen und das Ziel lebt mit der Leiste.
            let r = unsafe {
                NSSlider::sliderWithValue_minValue_maxValue_target_action(
                    0.0,
                    0.0,
                    1.0,
                    Some(z),
                    Some(aktion),
                    mtm,
                )
            };
            r.setControlSize(NSControlSize::Small);
            r.setAccessibilityLabel(Some(&ns(ansage)));
            r
        };
        let fortschritt = regler("Position im Titel", sel!(springen:));
        let laut = regler("Lautstärke", sel!(lautstaerke:));
        let laut_bild = NSImageView::new(mtm);
        laut_bild.setImage(symbol("speaker.wave.2.fill", 11.0, mittel).as_deref());
        laut_bild.setContentTintColor(Some(&neben));
        // SAFETY: Ziel und Aktion passen zusammen.
        let mixen = unsafe {
            NSButton::buttonWithTitle_target_action(
                &ns("Jetzt mixen"),
                Some(z),
                Some(sel!(mixen:)),
                mtm,
            )
        };
        mixen.setBezelStyle(NSBezelStyle::Glass);
        mixen.setControlSize(NSControlSize::Large);
        mixen.setImagePosition(NSCellImagePosition::ImageLeading);
        // Die eine hervorgehobene Aktion, in der Akzentfarbe des Systems.
        mixen.setTintProminence(NSTintProminence::Primary);
        mixen.setBezelColor(Some(&NSColor::controlAccentColor()));

        let inhalt = Rahmen::neu(mtm);
        zurueck.setToolTip(Some(&ns("Vorheriger Titel (⌘←)")));
        weiter.setToolTip(Some(&ns("Nächster Titel (⌘→)")));
        mixen.setToolTip(Some(&ns("In den nächsten Titel mischen (⇧⌘M)")));
        for v in [
            &**bild,
            &**zum_album,
            &**herz,
            &**zufall,
            &**wiederholen,
            &**liste,
            &**songtext,
            &**titel,
            &**kuenstler,
            &**zurueck,
            &**spielen,
            &**weiter,
            &**zeit_links,
            &**fortschritt,
            &**zeit_rechts,
            &**laut_bild,
            &**laut,
            &**mixen,
        ] {
            inhalt.addSubview(v);
        }
        let glas = NSGlassEffectView::new(mtm);
        glas.setCornerRadius(LEISTE_HOEHE / 2.0);
        glas.setContentView(Some(&inhalt));
        glas.setAccessibilityLabel(Some(&ns("Wiedergabeleiste")));

        let _ = ziel.ivars().teile.set(Teile {
            cover: bild,
            zum_album,
            herz,
            zufall,
            wiederholen,
            songtext,
            liste,
            titel,
            kuenstler,
            zurueck,
            spielen,
            weiter,
            zeit_links,
            fortschritt,
            zeit_rechts,
            laut_bild,
            laut,
            mixen,
        });
        Self {
            glas,
            inhalt,
            ziel,
            deckung: Cell::new(None),
        }
    }

    /// Über Listen (`Some(dunkel)`) wird das Glas deckender, auf der Bühne bleibt es klar.
    pub fn decken(&self, liste: Option<bool>) {
        if self.deckung.replace(liste) == liste {
            return;
        }
        let farbe = liste.map(|dunkel| {
            let grau = if dunkel { 0.24 } else { 0.98 };
            NSColor::colorWithSRGBRed_green_blue_alpha(grau, grau, grau, 0.92)
        });
        self.glas.setTintColor(farbe.as_deref());
    }

    /// Bedienelemente anordnen. Links der Titel, rechts Songtext, Warteschlange, Ton
    /// und Mixen, dazwischen die Steuerung über dem Fortschritt. Wird es schmal, fällt
    /// zuerst die Lautstärke weg, dann Zufall und Wiederholen, dann Herz und Liste.
    pub fn ordnen(&self, breite: f64) {
        let Some(t) = self.ziel.ivars().teile.get() else {
            return;
        };
        let h = LEISTE_HOEHE;
        self.inhalt.setFrame(rect(0.0, 0.0, breite, h));
        let mitte = |hoehe: f64| ((h - hoehe) / 2.0).round();
        let mit_laut = breite >= 760.0;
        let mit_folge = breite >= 620.0;
        let mit_herz = breite >= 520.0;

        let knopf = t.mixen.intrinsicContentSize();
        // Feste Breite, damit „Abbrechen“ die Leiste nicht verschiebt; eng nur das Zeichen.
        let mb = if mit_herz {
            knopf.width.max(128.0).round()
        } else {
            44.0
        };
        t.mixen.setImagePosition(if mit_herz {
            NSCellImagePosition::ImageLeading
        } else {
            NSCellImagePosition::ImageOnly
        });
        let mh = knopf.height.max(30.0);
        let mut rechts = breite - 16.0 - mb;
        t.mixen.setFrame(rect(rechts, mitte(mh), mb, mh));
        t.laut.setHidden(!mit_laut);
        t.laut_bild.setHidden(!mit_laut);
        if mit_laut {
            rechts -= 74.0;
            t.laut.setFrame(rect(rechts, mitte(18.0), 64.0, 18.0));
            rechts -= 20.0;
            t.laut_bild.setFrame(rect(rechts, mitte(16.0), 18.0, 16.0));
        }
        t.liste.setHidden(!mit_herz);
        if mit_herz {
            rechts -= 36.0;
            t.liste.setFrame(rect(rechts, mitte(32.0), 30.0, 32.0));
        }
        rechts -= 36.0;
        t.songtext.setFrame(rect(rechts, mitte(32.0), 30.0, 32.0));
        rechts -= 10.0;

        let cover = 56.0;
        t.cover.setFrame(rect(12.0, mitte(cover), cover, cover));
        t.zum_album.setFrame(rect(12.0, mitte(cover), cover, cover));
        let links = 12.0 + cover + 10.0;
        let herzbreite = if mit_herz { 34.0 } else { 0.0 };
        // Die Mitte braucht mindestens ihre Knöpfe.
        let mindestens = if mit_folge { 190.0 } else { 108.0 };
        let textbreite = (breite * 0.24)
            .min(rechts - links - herzbreite - mindestens - 12.0)
            .clamp(56.0, 220.0)
            .round();
        t.titel
            .setFrame(rect(links, h / 2.0 - 16.0, textbreite, 17.0));
        t.kuenstler
            .setFrame(rect(links, h / 2.0 + 3.0, textbreite, 14.0));
        let mut x = links + textbreite + 4.0;
        t.herz.setHidden(!mit_herz);
        if mit_herz {
            t.herz.setFrame(rect(x, mitte(32.0), 28.0, 32.0));
            x += herzbreite;
        }
        x += 8.0;

        let zone = (rechts - x).max(mindestens);
        t.zufall.setHidden(!mit_folge);
        t.wiederholen.setHidden(!mit_folge);
        let knoepfe: &[(&Retained<NSButton>, f64)] = if mit_folge {
            &[
                (&t.zufall, 30.0),
                (&t.zurueck, 32.0),
                (&t.spielen, 40.0),
                (&t.weiter, 32.0),
                (&t.wiederholen, 30.0),
            ]
        } else {
            &[(&t.zurueck, 32.0), (&t.spielen, 40.0), (&t.weiter, 32.0)]
        };
        let summe: f64 = knoepfe.iter().map(|k| k.1 + 6.0).sum::<f64>() - 6.0;
        let mut kx = (x + (zone - summe) / 2.0).round();
        for (k, b) in knoepfe {
            k.setFrame(rect(kx, 10.0, *b, 32.0));
            kx += b + 6.0;
        }
        let mit_zeiten = zone >= 230.0;
        t.zeit_links.setHidden(!mit_zeiten);
        t.zeit_rechts.setHidden(!mit_zeiten);
        let breit = zone.min(460.0);
        let mut von = (x + (zone - breit) / 2.0).round();
        let mut bis = von + breit;
        if mit_zeiten {
            t.zeit_links.setFrame(rect(von, 52.0, 34.0, 14.0));
            von += 40.0;
            bis -= 40.0;
            t.zeit_rechts.setFrame(rect(bis + 4.0, 52.0, 40.0, 14.0));
        }
        t.fortschritt.setFrame(rect(von, 50.0, bis - von, 18.0));
    }

    /// Anzeige auf den Stand bringen (nur was sich geändert hat).
    pub fn aktualisieren(&self, app: &Rc<App>, s: &Leistenstand) {
        let ivars = self.ziel.ivars();
        let Some(t) = ivars.teile.get() else { return };
        let neu = Gezeigt {
            titel: s.titel.clone(),
            spielt: s.spielt,
            mischt: s.mischt,
            sekunde: s.position as u64,
            dauer: s.dauer as u64,
            zufall: s.zufall,
            wiederholen: s.wiederholen,
            favorit: s.favorit,
            songtext: s.songtext,
            warteschlange: s.warteschlange,
            meldung: s.meldung.clone(),
        };
        let alt = ivars.stand.borrow().clone();
        if (t.laut.doubleValue() - s.lautstaerke).abs() > 0.001 {
            t.laut.setDoubleValue(s.lautstaerke);
        }
        if alt.as_ref() == Some(&neu) {
            return;
        }
        let erstes = alt.is_none();
        let alt = alt.unwrap_or_else(|| neu.clone());
        // Derselbe Titel kann nach einem Abgleich neue Angaben haben.
        if erstes || alt.titel != neu.titel {
            let katalog = app.katalog();
            let titel = s.titel.as_deref();
            let album = titel.and_then(|t| t.album_id.as_ref());
            let album = album.filter(|a| katalog.album(a).is_some()).cloned();
            *ivars.album.borrow_mut() = album.clone();
            let name = titel.map_or("Nichts läuft", titelname);
            app.cover_zeigen(
                &t.cover,
                titel.and_then(|t| t.album_id.as_ref()),
                titel.map_or("", |t| &t.id),
                KLEIN,
            );
            let beschreibung = album
                .as_deref()
                .and_then(|a| katalog.album(a))
                .map_or("Cover".to_owned(), |a| {
                    format!("Cover von {}", album_titel(a))
                });
            t.cover.setAccessibilityLabel(Some(&ns(&beschreibung)));
            t.cover.setHidden(titel.is_none());
            t.zum_album.setHidden(album.is_none());
            t.titel.setStringValue(&ns(name));
            t.titel.setToolTip(Some(&ns(name)));
            for k in [
                &t.herz,
                &t.zufall,
                &t.wiederholen,
                &t.zurueck,
                &t.spielen,
                &t.weiter,
                &t.mixen,
            ] {
                k.setEnabled(titel.is_some());
            }
            t.fortschritt.setEnabled(titel.is_some() && s.dauer > 0.0);
        }
        if erstes || alt.titel != neu.titel || alt.meldung != neu.meldung {
            let kuenstler = s.titel.as_deref().map_or("", kuenstlername);
            let text = s.meldung.as_deref().unwrap_or(kuenstler);
            t.kuenstler.setStringValue(&ns(text));
            t.kuenstler.setToolTip(Some(&ns(text)));
        }
        if erstes || alt.spielt != neu.spielt {
            let (bild, ansage) = if s.spielt {
                ("pause.fill", "Pause")
            } else {
                ("play.fill", "Wiedergabe")
            };
            // SAFETY: Systemkonstante.
            let mittel = unsafe { NSFontWeightMedium };
            t.spielen.setImage(symbol(bild, 20.0, mittel).as_deref());
            t.spielen.setAccessibilityLabel(Some(&ns(ansage)));
            t.spielen.setToolTip(Some(&ns(ansage)));
        }
        if erstes || alt.mischt != neu.mischt {
            let (titel, bild) = if s.mischt {
                ("Abbrechen", "xmark")
            } else {
                ("Jetzt mixen", "arrow.triangle.merge")
            };
            // SAFETY: Systemkonstante.
            let halb = unsafe { NSFontWeightSemibold };
            t.mixen.setTitle(&ns(titel));
            t.mixen.setImage(symbol(bild, 12.0, halb).as_deref());
        }
        // SAFETY: Systemkonstante.
        let mittel = unsafe { NSFontWeightMedium };
        // Eingeschaltetes trägt die Akzentfarbe.
        let schalter = |knopf: &NSButton, bild: &str, groesse: f64, an: bool, ansage: &str| {
            knopf.setImage(symbol(bild, groesse, mittel).as_deref());
            knopf.setContentTintColor(an.then(NSColor::controlAccentColor).as_deref());
            knopf.setAccessibilityLabel(Some(&ns(ansage)));
            knopf.setToolTip(Some(&ns(ansage)));
        };
        if erstes || alt.favorit != neu.favorit {
            let (bild, ansage) = if s.favorit {
                ("heart.fill", "Aus den Favoriten nehmen (⌘D)")
            } else {
                ("heart", "Zu den Favoriten (⌘D)")
            };
            schalter(&t.herz, bild, 14.0, s.favorit, ansage);
        }
        if erstes || alt.zufall != neu.zufall {
            let ansage = if s.zufall {
                "Zufall ausschalten (⌥⌘S)"
            } else {
                "Zufall (⌥⌘S)"
            };
            schalter(&t.zufall, "shuffle", 13.0, s.zufall, ansage);
        }
        if erstes || alt.wiederholen != neu.wiederholen {
            let (bild, ansage) = match s.wiederholen {
                Wiederholen::Aus => ("repeat", "Wiederholen: aus (⌥⌘R)"),
                Wiederholen::Alle => ("repeat", "Wiederholen: alle (⌥⌘R)"),
                Wiederholen::Einen => ("repeat.1", "Wiederholen: diesen Titel (⌥⌘R)"),
            };
            let an = s.wiederholen != Wiederholen::Aus;
            schalter(&t.wiederholen, bild, 13.0, an, ansage);
        }
        if erstes || alt.warteschlange != neu.warteschlange {
            let farbe = s.warteschlange.then(NSColor::controlAccentColor);
            t.liste.setContentTintColor(farbe.as_deref());
        }
        if erstes || alt.songtext != neu.songtext {
            let bild = if s.songtext {
                "quote.bubble.fill"
            } else {
                "quote.bubble"
            };
            // SAFETY: Systemkonstante.
            let mittel = unsafe { NSFontWeightMedium };
            t.songtext.setImage(symbol(bild, 15.0, mittel).as_deref());
            let farbe = s.songtext.then(NSColor::controlAccentColor);
            t.songtext.setContentTintColor(farbe.as_deref());
        }
        let leer = s.titel.is_none();
        let rest = (s.dauer - s.position).max(0.0);
        t.zeit_links
            .setStringValue(&ns(&zeit(if leer { 0.0 } else { s.position })));
        t.zeit_rechts
            .setStringValue(&ns(&format!("-{}", zeit(if leer { 0.0 } else { rest }))));
        t.fortschritt.setDoubleValue(if s.dauer > 0.0 {
            (s.position / s.dauer).clamp(0.0, 1.0)
        } else {
            0.0
        });
        *ivars.stand.borrow_mut() = Some(neu);
    }
}

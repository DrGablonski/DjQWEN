//! Die Startseite: Begrüßung, sechs Kacheln und darunter Reihen mit großen Covern.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use djqwen_app::logik::katalog::{Katalog, album_kuenstler, album_titel};
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::start::{gruss, zusammenstellen};
use djqwen_dj::mixe::Mix;
use djqwen_modell::{Album, Kennung};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSBox, NSBoxType, NSColor, NSFontWeightBold, NSFontWeightMedium,
    NSFontWeightRegular, NSFontWeightSemibold, NSLineBreakMode, NSScrollView, NSTitlePosition,
    NSView,
};
use objc2_foundation::{NSCalendar, NSCalendarUnit, NSDate, NSEdgeInsets, NSRect, NSSize};

use super::app::{App, Schwach};
use super::bilder::{CoverBild, MITTEL};
use super::flaechen::{Farbflaeche, Querroller, Schwebe, kachelgrund};
use super::hilfen::{Knopf, Rahmen, absatz, flaechenknopf, kontextmenue, ns, rect, symbol, text};
use super::mediathek::rollen_auf;

const RAND: f64 = 20.0;
const KACHEL_HOEHE: f64 = 64.0;
const COVER: f64 = 168.0;
const MIXKANTE: f64 = 188.0;
/// Alben in der großen Reihe.
const GROSS_KANTE: f64 = 232.0;

fn wer_und_was(a: &Album) -> String {
    if a.zusatz.is_empty() {
        album_kuenstler(a).to_owned()
    } else {
        format!("{} · {}", album_kuenstler(a), a.zusatz)
    }
}

/// Stunde (0..23) nach der Uhr des Nutzers.
pub fn stunde() -> u32 {
    let jetzt = NSDate::now();
    NSCalendar::currentCalendar().component_fromDate(NSCalendarUnit::Hour, &jetzt) as u32
}

pub fn jetzt() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

pub struct Start {
    app: Schwach,
    rollen: Retained<NSScrollView>,
    blatt: Retained<Rahmen>,
    breite: Cell<f64>,
    veraltet: Cell<bool>,
}

fn abspielknopf(mtm: MainThreadMarker, ansage: &str, tun: impl Fn() + 'static) -> Retained<Knopf> {
    let k = flaechenknopf(mtm, ansage, tun);
    // SAFETY: Systemkonstante.
    let fett = unsafe { NSFontWeightBold };
    k.setImage(symbol("play.circle.fill", 30.0, fett).as_deref());
    k.setContentTintColor(Some(&NSColor::controlAccentColor()));
    k.setToolTip(Some(&ns(ansage)));
    k
}

fn flaeche(mtm: MainThreadMarker, grund: &NSColor, rund: f64) -> Retained<NSBox> {
    let b = NSBox::new(mtm);
    b.setBoxType(NSBoxType::Custom);
    b.setTitlePosition(NSTitlePosition::NoTitle);
    b.setBorderWidth(0.0);
    b.setCornerRadius(rund);
    b.setFillColor(grund);
    b
}

impl Start {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Self {
        let blatt = Rahmen::neu(mtm);
        let rollen = NSScrollView::new(mtm);
        rollen.setDocumentView(Some(&blatt));
        rollen.setHasVerticalScroller(true);
        rollen.setDrawsBackground(false);
        rollen.setAutomaticallyAdjustsContentInsets(false);
        rollen.setHidden(true);
        rollen.setAccessibilityLabel(Some(&ns("Start")));
        Self {
            app,
            rollen,
            blatt,
            breite: Cell::new(0.0),
            veraltet: Cell::new(true),
        }
    }

    pub fn ansicht(&self) -> &NSView {
        &self.rollen
    }

    pub fn ordnen(&self, r: NSRect, oben: f64, unten: f64) {
        self.rollen.setFrame(r);
        let alt = self.rollen.contentInsets();
        if alt.top != oben || alt.bottom != unten {
            self.rollen.setContentInsets(NSEdgeInsets {
                top: oben,
                left: 0.0,
                bottom: unten,
                right: 0.0,
            });
            rollen_auf(&self.rollen, 0.0);
        }
        if (self.breite.get() - r.size.width).abs() > 0.5 {
            self.breite.set(r.size.width);
            self.bauen();
        }
    }

    /// Bestand, Verlauf oder Mixe haben sich geändert.
    pub fn bestand_neu(&self) {
        self.veraltet.set(true);
        if !self.rollen.isHidden() {
            self.bauen();
        }
    }

    pub fn zeigen(&self, an: bool) {
        self.rollen.setHidden(!an);
        if an && self.veraltet.get() {
            self.bauen();
        }
    }

    /// Wie viele Elemente die Seite gerade zeigt (für den Selbsttest).
    pub fn elemente(&self) -> usize {
        self.blatt.subviews().count()
    }

    pub fn rollstand(&self) -> f64 {
        let c = self.rollen.contentView();
        c.bounds().origin.y + c.contentInsets().top
    }

    pub fn rollen_zu(&self, stand: f64) {
        rollen_auf(&self.rollen, stand);
    }

    fn bauen(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.breite.get() < 100.0 {
            return;
        }
        self.veraltet.set(false);
        let stand = self.rollstand();
        let mtm = app.mtm;
        for v in self.blatt.subviews().iter() {
            v.removeFromSuperview();
        }
        let breite = self.breite.get();
        let innen = breite - 2.0 * RAND;
        let katalog = app.katalog();
        let daten = zusammenstellen(
            &katalog,
            &app.gehoert(),
            &app.neue.borrow(),
            jetzt(),
            (jetzt() / 86_400) as u64,
        );
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (fett, halb) = unsafe { (NSFontWeightBold, NSFontWeightSemibold) };
        let haupt = NSColor::labelColor();
        let titel = text(mtm, gruss(stunde()), 34.0, fett, &haupt);
        titel.setFrame(rect(RAND, 8.0, innen, 42.0));
        self.blatt.addSubview(&titel);
        let mut y = 64.0;

        let spalten = if breite >= 700.0 { 3 } else { 2 };
        let kb = ((innen - 12.0 * (spalten - 1) as f64) / spalten as f64).floor();
        for (i, &a) in daten.kacheln.iter().enumerate() {
            let k = self.kachel(&app, &katalog, a, kb);
            let (s, z) = (i % spalten, i / spalten);
            k.setFrame(rect(
                RAND + s as f64 * (kb + 12.0),
                y + z as f64 * (KACHEL_HOEHE + 10.0),
                kb,
                KACHEL_HOEHE,
            ));
            self.blatt.addSubview(&k);
        }
        y += daten.kacheln.len().div_ceil(spalten) as f64 * (KACHEL_HOEHE + 10.0) + 14.0;

        let mut reihe = |name: &str, kacheln: Vec<Retained<Schwebe>>, b: f64, h: f64| {
            if kacheln.is_empty() {
                return;
            }
            let kopf = text(mtm, name, 20.0, halb, &haupt);
            kopf.setFrame(rect(RAND, y, innen, 26.0));
            self.blatt.addSubview(&kopf);
            y += 36.0;
            let bahn = Rahmen::neu(mtm);
            for (i, k) in kacheln.iter().enumerate() {
                k.setFrame(rect(RAND + i as f64 * (b + 16.0), 0.0, b, h));
                bahn.addSubview(k);
            }
            let weit = RAND + kacheln.len() as f64 * (b + 16.0) + 4.0;
            bahn.setFrameSize(NSSize::new(weit.max(breite), h));
            let quer = Querroller::neu(mtm, &bahn);
            quer.setFrame(rect(0.0, y, breite, h));
            quer.setAccessibilityLabel(Some(&ns(name)));
            self.blatt.addSubview(&quer);
            y += h + 24.0;
        };
        let alben = |liste: &[u32]| -> Vec<Retained<Schwebe>> {
            liste
                .iter()
                .map(|&a| self.albumbild(&app, &katalog, a, COVER))
                .collect()
        };
        let mixe = app.mixe.borrow().clone();
        reihe(
            "Für dich",
            mixe.iter().map(|m| self.mixbild(&app, m)).collect(),
            MIXKANTE,
            MIXKANTE + 24.0,
        );
        let gross = daten
            .gross
            .iter()
            .map(|&a| self.albumbild(&app, &katalog, a, GROSS_KANTE))
            .collect();
        reihe(daten.gross_name, gross, GROSS_KANTE, GROSS_KANTE + 42.0);
        for (name, liste) in [
            ("Lange nicht gehört", &daten.lange),
            (daten.entdecken_name, &daten.entdecken),
            ("Favoriten", &daten.favoriten),
        ] {
            reihe(name, alben(liste), COVER, COVER + 42.0);
        }

        let sicht = self.rollen.contentSize().height;
        self.blatt
            .setFrameSize(NSSize::new(breite, y.max(sicht - 140.0)));
        rollen_auf(&self.rollen, stand);
    }

    /// Titel eines Albums abspielen.
    fn spieler(app: &Rc<App>, album: &Kennung) -> impl Fn() + 'static {
        let (a, id) = (Rc::downgrade(app), album.clone());
        move || {
            if let Some(app) = a.upgrade() {
                let k = app.katalog();
                app.spiele_reihe(&k.kennungen(&k.titel_von_album(&id)));
            }
        }
    }

    /// Anklickbare Fläche, die die Albumseite öffnet, mit dem Kontextmenü des Albums.
    fn oeffner(app: &Rc<App>, album: &Kennung, ansage: &str) -> Retained<Knopf> {
        let mtm = app.mtm;
        let (a, id) = (Rc::downgrade(app), album.clone());
        let k = flaechenknopf(mtm, ansage, move || {
            if let Some(app) = a.upgrade() {
                app.zeigen(Ansicht::Album(id.clone()));
            }
        });
        let (a, id) = (Rc::downgrade(app), album.clone());
        let (menue, fueller) = kontextmenue(mtm, move |m| {
            if let Some(app) = a.upgrade() {
                app.albummenue(m, &id);
            }
        });
        // SAFETY: ein gewöhnliches Kontextmenü.
        unsafe { k.setMenu(Some(&menue)) };
        app.menues.borrow_mut().push(fueller);
        k
    }

    fn kachel(&self, app: &Rc<App>, katalog: &Katalog, a: u32, b: f64) -> Retained<Schwebe> {
        let mtm = app.mtm;
        let album = katalog.album_an(a);
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, halb) = unsafe { (NSFontWeightRegular, NSFontWeightSemibold) };
        let halter = Schwebe::neu(mtm);
        let grund = flaeche(mtm, &kachelgrund(), 10.0);
        grund.setFrame(rect(0.0, 0.0, b, KACHEL_HOEHE));
        halter.addSubview(&grund);
        let cover = CoverBild::neu(mtm, 10.0);
        cover.setFrame(rect(0.0, 0.0, KACHEL_HOEHE, KACHEL_HOEHE));
        app.cover_zeigen(&cover, Some(&album.id), &album.id, MITTEL);
        halter.addSubview(&cover);
        let tb = b - KACHEL_HOEHE - 52.0;
        // Bis zu zwei Zeilen; der Block bleibt mittig.
        let name = absatz(mtm, album_titel(album), 13.0, halb, &NSColor::labelColor());
        // Ein einzelnes Wort wird nicht mitten durchgebrochen, sondern gekürzt.
        if album_titel(album).contains(' ') {
            name.setMaximumNumberOfLines(2);
            name.setLineBreakMode(NSLineBreakMode::ByWordWrapping);
        } else {
            name.setMaximumNumberOfLines(1);
            name.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        }
        if let Some(z) = name.cell() {
            z.setTruncatesLastVisibleLine(true);
        }
        let hn = super::hilfen::hoehe(&name, tb).min(34.0);
        let oben = ((KACHEL_HOEHE - hn - 17.0) / 2.0).floor();
        name.setFrame(rect(KACHEL_HOEHE + 12.0, oben, tb, hn));
        halter.addSubview(&name);
        let wer = text(
            mtm,
            &wer_und_was(album),
            12.0,
            normal,
            &NSColor::secondaryLabelColor(),
        );
        wer.setFrame(rect(KACHEL_HOEHE + 12.0, oben + hn + 1.0, tb, 16.0));
        halter.addSubview(&wer);
        let ansage = format!("{}, {}", album_titel(album), album_kuenstler(album));
        let auf = Self::oeffner(app, &album.id, &ansage);
        auf.setFrame(rect(0.0, 0.0, b, KACHEL_HOEHE));
        halter.addSubview(&auf);
        let play = abspielknopf(
            mtm,
            &format!("{} abspielen", album_titel(album)),
            Self::spieler(app, &album.id),
        );
        play.setFrame(rect(b - 42.0, 14.0, 36.0, 36.0));
        halter.knopf_setzen(play);
        halter
    }

    fn albumbild(&self, app: &Rc<App>, katalog: &Katalog, a: u32, kante: f64) -> Retained<Schwebe> {
        let mtm = app.mtm;
        let album = katalog.album_an(a);
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, mittel) = unsafe { (NSFontWeightRegular, NSFontWeightMedium) };
        let halter = Schwebe::neu(mtm);
        let cover = CoverBild::neu(mtm, 8.0);
        cover.setFrame(rect(0.0, 0.0, kante, kante));
        app.cover_zeigen(&cover, Some(&album.id), &album.id, MITTEL);
        halter.addSubview(&cover);
        let name = text(
            mtm,
            album_titel(album),
            13.0,
            mittel,
            &NSColor::labelColor(),
        );
        name.setFrame(rect(0.0, kante + 6.0, kante, 18.0));
        halter.addSubview(&name);
        let wer = text(
            mtm,
            &wer_und_was(album),
            12.0,
            normal,
            &NSColor::secondaryLabelColor(),
        );
        wer.setFrame(rect(0.0, kante + 24.0, kante, 16.0));
        halter.addSubview(&wer);
        let ansage = format!("{}, {}", album_titel(album), album_kuenstler(album));
        let auf = Self::oeffner(app, &album.id, &ansage);
        auf.setFrame(rect(0.0, 0.0, kante, kante + 42.0));
        halter.addSubview(&auf);
        let play = abspielknopf(
            mtm,
            &format!("{} abspielen", album_titel(album)),
            Self::spieler(app, &album.id),
        );
        play.setFrame(rect(kante - 46.0, kante - 46.0, 38.0, 38.0));
        halter.knopf_setzen(play);
        halter
    }

    /// Mix-Kachel: Cover, darauf ein Block in der Songfarbe mit dem Namen.
    fn mixbild(&self, app: &Rc<App>, m: &Mix) -> Retained<Schwebe> {
        let mtm = app.mtm;
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, fett) = unsafe { (NSFontWeightRegular, NSFontWeightBold) };
        let halter = Schwebe::neu(mtm);
        let cover = CoverBild::neu(mtm, 10.0);
        cover.setFrame(rect(0.0, 0.0, MIXKANTE, MIXKANTE - 56.0));
        app.cover_zeigen(
            &cover,
            m.titelbild.album_id.as_ref(),
            &m.titelbild.id,
            MITTEL,
        );
        halter.addSubview(&cover);
        let grund = app.farbe(&m.titelbild, None);
        let block = Farbflaeche::neu(mtm, grund, 0.0);
        block.setFrame(rect(0.0, MIXKANTE - 56.0, MIXKANTE, 56.0));
        halter.addSubview(&block);
        let name = absatz(mtm, &m.name, 17.0, fett, &NSColor::labelColor());
        name.setMaximumNumberOfLines(2);
        let h = super::hilfen::hoehe(&name, MIXKANTE - 16.0).min(44.0);
        name.setFrame(rect(
            8.0,
            MIXKANTE - 56.0 + (56.0 - h) / 2.0,
            MIXKANTE - 16.0,
            h,
        ));
        halter.addSubview(&name);
        let wer = text(
            mtm,
            &m.kuenstler.join(", "),
            12.0,
            normal,
            &NSColor::secondaryLabelColor(),
        );
        wer.setFrame(rect(0.0, MIXKANTE + 5.0, MIXKANTE, 16.0));
        halter.addSubview(&wer);
        let (a, schluessel) = (Rc::downgrade(app), m.schluessel.clone());
        let auf = flaechenknopf(mtm, &format!("Mix {}: {}", m.name, m.satz), move || {
            if let Some(app) = a.upgrade() {
                app.zeigen(Ansicht::Mix(schluessel.clone()));
            }
        });
        auf.setToolTip(Some(&ns(&m.satz)));
        auf.setFrame(rect(0.0, 0.0, MIXKANTE, MIXKANTE + 24.0));
        halter.addSubview(&auf);
        let ids: Vec<Kennung> = m.titel.iter().map(|t| t.id.clone()).collect();
        let a = Rc::downgrade(app);
        let play = abspielknopf(mtm, &format!("{} abspielen", m.name), move || {
            if let Some(app) = a.upgrade() {
                app.spiele_reihe(&ids);
            }
        });
        play.setFrame(rect(MIXKANTE - 46.0, 8.0, 38.0, 38.0));
        halter.knopf_setzen(play);
        halter
    }
}

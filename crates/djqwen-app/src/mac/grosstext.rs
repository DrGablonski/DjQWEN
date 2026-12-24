//! „Jetzt läuft“ als Songtext: links Cover, Titel und Künstler, rechts große Zeilen.
//! Den farbigen Grund zeichnet die Bühne darunter.

use std::cell::RefCell;
use std::rc::Rc;

use djqwen_app::logik::katalog::{kuenstlername, titelname};
use djqwen_modell::Kennung;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSBox, NSBoxType, NSColor, NSFontWeightBold, NSFontWeightMedium,
    NSTextAlignment, NSTextField, NSTitlePosition,
};
use objc2_foundation::NSRect;

use super::app::{App, Schwach};
use super::bilder::{CoverBild, GROSS};
use super::hilfen::{Rahmen, absatz, hoehe, ns, rect, text};
use super::liedtext::Liedansicht;

pub struct Grosstext {
    pub ansicht: Retained<Rahmen>,
    cover: Retained<CoverBild>,
    /// Feine Kante, damit sich das Cover vom gleichfarbigen Grund abhebt.
    kante: Retained<NSBox>,
    titel: Retained<NSTextField>,
    kuenstler: Retained<NSTextField>,
    pub lied: Liedansicht,
    gezeigt: RefCell<Option<(Kennung, String)>>,
}

impl Grosstext {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Self {
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (mittel, fett) = unsafe { (NSFontWeightMedium, NSFontWeightBold) };
        let ansicht = Rahmen::neu(mtm);
        ansicht.setAccessibilityLabel(Some(&ns("Songtext groß")));
        let cover = CoverBild::neu(mtm, 14.0);
        let titel = absatz(mtm, "", 22.0, fett, &NSColor::labelColor());
        titel.setMaximumNumberOfLines(2);
        let kuenstler = text(mtm, "", 15.0, mittel, &NSColor::secondaryLabelColor());
        let lied = Liedansicht::neu(mtm, app, true);
        let kante = NSBox::new(mtm);
        kante.setBoxType(NSBoxType::Custom);
        kante.setTitlePosition(NSTitlePosition::NoTitle);
        kante.setCornerRadius(14.0);
        kante.setBorderWidth(1.0);
        kante.setBorderColor(&NSColor::tertiaryLabelColor());
        kante.setFillColor(&NSColor::clearColor());
        ansicht.addSubview(&cover);
        ansicht.addSubview(&kante);
        ansicht.addSubview(&titel);
        ansicht.addSubview(&kuenstler);
        ansicht.addSubview(&lied.rollen);
        ansicht.setHidden(true);
        Self {
            ansicht,
            cover,
            kante,
            titel,
            kuenstler,
            lied,
            gezeigt: RefCell::default(),
        }
    }

    pub fn ordnen(&self, r: NSRect) {
        self.ansicht.setFrame(r);
        let (b, h) = (r.size.width, r.size.height);
        if b >= 640.0 {
            let spalte = (b * 0.36).min(360.0).round();
            let kante = (spalte - 56.0).min(h - 120.0).max(96.0).round();
            let oben = ((h - kante - 92.0) / 2.0).max(8.0).round();
            let x = (32.0 + (spalte - 56.0 - kante) / 2.0).round();
            self.cover.setFrame(rect(x, oben, kante, kante));
            let hoch = hoehe(&self.titel, kante).min(56.0);
            self.titel
                .setFrame(rect(x, oben + kante + 14.0, kante, hoch));
            self.kuenstler
                .setFrame(rect(x, oben + kante + 18.0 + hoch, kante, 20.0));
            self.lied.ordnen(rect(spalte, 0.0, b - spalte - 8.0, h));
        } else {
            // Schmal: Cover und Titel als Kopfzeile, darunter der Text.
            self.cover.setFrame(rect(20.0, 10.0, 56.0, 56.0));
            self.titel.setFrame(rect(88.0, 16.0, b - 104.0, 28.0));
            self.kuenstler.setFrame(rect(88.0, 44.0, b - 104.0, 20.0));
            self.lied.ordnen(rect(4.0, 78.0, b - 8.0, h - 78.0));
        }
        self.kante.setFrame(self.cover.frame());
        self.kante.setCornerRadius(14.0);
        self.titel.setAlignment(if b >= 640.0 {
            NSTextAlignment::Center
        } else {
            NSTextAlignment::Natural
        });
        self.kuenstler.setAlignment(self.titel.alignment());
    }

    /// Je Bild auf den Stand bringen.
    pub fn stand(&self, app: &Rc<App>, position: f64) {
        let t = app.aktuell();
        let schluessel = t.as_ref().map(|t| (t.id.clone(), titelname(t).to_owned()));
        if *self.gezeigt.borrow() != schluessel {
            *self.gezeigt.borrow_mut() = schluessel;
            if let Some(t) = &t {
                app.cover_zeigen(&self.cover, t.album_id.as_ref(), &t.id, GROSS);
                self.titel.setStringValue(&ns(titelname(t)));
                self.kuenstler.setStringValue(&ns(kuenstlername(t)));
                self.ordnen(self.ansicht.frame());
            }
        }
        self.lied.stand(app, position);
    }
}

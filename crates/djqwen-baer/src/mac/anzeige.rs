//! Die Anzeige vorn am Pult als Ebenenbaum: zwei Cover und ein LED-Pegel.
//!
//! Gezeichnet wird in Feldkoordinaten ([`FELD_BREITE`] × [`FELD_HOEHE`]); eine einzige
//! projektive Transformation passt das Feld an das Trapez im Bärenbild an. Je Bildtakt
//! ändern sich nur Ebeneneigenschaften, nichts wird neu gemalt.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::NSImage;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColor, CGImage, CGMutablePath, CGPath};
use objc2_quartz_core::{
    CALayer, CAReplicatorLayer, CATransaction, CATransform3D, kCAFilterTrilinear,
    kCAGravityResizeAspectFill,
};

use crate::logik::pult::{
    BAENDER, COVER, ECKENRADIUS, FELD_BREITE, FELD_HOEHE, Farbe, PEGEL_BIS, PEGEL_VON, Pegel,
    Platz, STUFE_HOEHE, STUFE_LUECKE, STUFEN, Wechsel, cover_mitte, ecken, homographie,
    leuchtfarbe, mischen, stufen,
};

const RUNDUNG: f64 = 9.0;

/// Ein Cover, wie es gerade vorliegt.
#[derive(Clone, Copy)]
pub enum Cover<'a> {
    Cg(&'a CGImage),
    Ns(&'a NSImage),
}

impl Cover<'_> {
    fn inhalt(self) -> (*const c_void, *const AnyObject) {
        let zeiger: *const c_void = match self {
            Self::Cg(b) => (b as *const CGImage).cast(),
            Self::Ns(b) => (b as *const NSImage).cast(),
        };
        (zeiger, zeiger.cast())
    }
}

/// Alles, was die Anzeige je Bildtakt wissen muss.
pub struct Anzeigestand<'a> {
    /// Lage `(x, y, breite, höhe)` des **vollen** Bärenbildes (1240 × 1100) in der
    /// Elternebene, Ursprung oben links.
    pub rahmen: (f64, f64, f64, f64),
    /// Cover des laufenden Titels; `None` zeigt ein Notensymbol.
    pub laufend: Option<Cover<'a>>,
    pub naechster: Option<Cover<'a>>,
    /// Songfarben als sRGB 0..1.
    pub farbe: Farbe,
    pub farbe_naechste: Farbe,
    /// Bis zu 24 Frequenzbänder 0..1.
    pub pegel: &'a [f32],
    pub spielt: bool,
    /// Fortschritt der Mischung, sonst `None`.
    pub mischung: Option<f32>,
    /// „Bewegung reduzieren“.
    pub ruhig: bool,
    /// Sekunden seit dem letzten Aufruf.
    pub dt: f64,
}

fn rect(x: f64, y: f64, b: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(b, h))
}

fn srgb(f: Farbe, deckung: f64) -> CFRetained<CGColor> {
    CGColor::new_srgb(f[0], f[1], f[2], deckung)
}

fn flaeche(r: CGRect, rundung: f64, farbe: &CGColor) -> Retained<CALayer> {
    let e = CALayer::layer();
    e.setFrame(r);
    e.setCornerRadius(rundung);
    e.setBackgroundColor(Some(farbe));
    e
}

/// Schlichter Platzhalter: zwei verbundene Achtelnoten.
fn noten() -> Retained<CALayer> {
    let grund = flaeche(
        rect(0.0, 0.0, COVER, COVER),
        RUNDUNG,
        &srgb([0.17, 0.17, 0.19], 1.0),
    );
    let tinte = srgb([0.56, 0.56, 0.59], 1.0);
    let steigung = (-9.0_f64 / 38.0).atan();
    for (x, y) in [(36.0, 78.0), (74.0, 69.0)] {
        let kopf = flaeche(rect(x, y, 22.0, 17.0), 8.5, &tinte);
        kopf.setTransform(CATransform3D::new_rotation(-0.35, 0.0, 0.0, 1.0));
        grund.addSublayer(&kopf);
    }
    grund.addSublayer(&flaeche(rect(53.0, 43.0, 5.0, 43.0), 0.0, &tinte));
    grund.addSublayer(&flaeche(rect(91.0, 34.0, 5.0, 43.0), 0.0, &tinte));
    let balken = flaeche(CGRect::ZERO, 1.5, &tinte);
    balken.setBounds(rect(0.0, 0.0, 44.2, 11.0));
    balken.setPosition(CGPoint::new(74.5, 43.5));
    balken.setTransform(CATransform3D::new_rotation(steigung, 0.0, 0.0, 1.0));
    grund.addSublayer(&balken);
    grund
}

struct Karte {
    halter: Retained<CALayer>,
    bild: Retained<CALayer>,
    leer: Retained<CALayer>,
    zuletzt: Cell<*const c_void>,
    platz: Cell<Option<Platz>>,
}

impl Karte {
    fn neu(auf: &CALayer) -> Self {
        let halter = CALayer::layer();
        halter.setBounds(rect(0.0, 0.0, COVER, COVER));
        let pfad = CGMutablePath::new();
        // SAFETY: der Pfad lebt, die Nulltransformation ist erlaubt.
        unsafe {
            CGMutablePath::add_rounded_rect(
                Some(&pfad),
                std::ptr::null(),
                rect(0.0, 0.0, COVER, COVER),
                RUNDUNG,
                RUNDUNG,
            );
        }
        let pfad: &CGPath = &pfad;
        halter.setShadowPath(Some(pfad));
        halter.setShadowOpacity(0.55);
        halter.setShadowRadius(7.0);
        halter.setShadowOffset(CGSize::new(0.0, 4.0));

        let leer = noten();
        let bild = CALayer::layer();
        bild.setFrame(rect(0.0, 0.0, COVER, COVER));
        bild.setCornerRadius(RUNDUNG);
        bild.setMasksToBounds(true);
        // SAFETY: Systemkonstanten.
        unsafe {
            bild.setContentsGravity(kCAGravityResizeAspectFill);
            bild.setMinificationFilter(kCAFilterTrilinear);
        }
        // Der Rand liegt über dem Inhalt.
        let rand = CALayer::layer();
        rand.setFrame(rect(0.0, 0.0, COVER, COVER));
        rand.setCornerRadius(RUNDUNG);
        rand.setBorderWidth(1.3);
        rand.setBorderColor(Some(&srgb([1.0, 1.0, 1.0], 0.2)));
        halter.addSublayer(&leer);
        halter.addSublayer(&bild);
        halter.addSublayer(&rand);
        auf.addSublayer(&halter);
        Self {
            halter,
            bild,
            leer,
            zuletzt: Cell::new(std::ptr::null()),
            platz: Cell::new(None),
        }
    }

    fn zeigen(&self, cover: Option<Cover<'_>>) {
        let (zeiger, inhalt) = cover.map_or((std::ptr::null(), std::ptr::null()), Cover::inhalt);
        if self.zuletzt.replace(zeiger) != zeiger {
            // SAFETY: CGImage und NSImage sind als Ebeneninhalt erlaubt, die Ebene hält sie.
            unsafe { self.bild.setContents(inhalt.as_ref()) };
            self.leer.setHidden(!zeiger.is_null());
        }
    }

    fn stellen(&self, p: Platz) {
        if self.platz.replace(Some(p)) == Some(p) {
            return;
        }
        self.halter
            .setPosition(CGPoint::new(cover_mitte(p.lage), FELD_HOEHE / 2.0));
        self.halter.setOpacity(p.deckung as f32);
        self.halter.setHidden(p.deckung <= 0.001);
    }
}

struct Saeule {
    leuchtend: Retained<CAReplicatorLayer>,
    punkt: Retained<CALayer>,
    spitze: Retained<CALayer>,
    stand: Cell<(usize, Option<usize>)>,
}

/// Pult-Anzeige; `ebene()` über die Ebene des Bären legen.
pub struct Pultanzeige {
    ebene: Retained<CALayer>,
    feld: Retained<CALayer>,
    pegel_ebene: Retained<CALayer>,
    saeulen: Vec<Saeule>,
    laufend: Karte,
    naechster: Karte,
    kopie: Karte,
    pegel: RefCell<Pegel>,
    wechsel: RefCell<Wechsel>,
    rahmen: Cell<(f64, f64, f64, f64)>,
    farbe: Cell<[u8; 3]>,
    helligkeit: Cell<f64>,
}

const SCHRITT: f64 = STUFE_HOEHE + STUFE_LUECKE;

/// Eine Säule aus Segmenten, von unten nach oben vervielfältigt.
fn stapel(
    x: f64,
    unten: f64,
    breite: f64,
    farbe: &CGColor,
) -> (Retained<CAReplicatorLayer>, Retained<CALayer>) {
    let stapel = CAReplicatorLayer::layer();
    stapel.setFrame(rect(0.0, 0.0, FELD_BREITE, FELD_HOEHE));
    stapel.setInstanceTransform(CATransform3D::new_translation(0.0, -SCHRITT, 0.0));
    let punkt = flaeche(
        rect(x, unten - STUFE_HOEHE, breite, STUFE_HOEHE),
        3.0,
        farbe,
    );
    stapel.addSublayer(&punkt);
    (stapel, punkt)
}

impl Default for Pultanzeige {
    fn default() -> Self {
        Self::neu()
    }
}

impl Pultanzeige {
    pub fn neu() -> Self {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let ebene = CALayer::layer();
        let feld = CALayer::layer();
        feld.setAnchorPoint(CGPoint::new(0.0, 0.0));
        feld.setBounds(rect(0.0, 0.0, FELD_BREITE, FELD_HOEHE));
        feld.setPosition(CGPoint::new(0.0, 0.0));
        feld.setCornerRadius(ECKENRADIUS);
        feld.setMasksToBounds(true);
        ebene.addSublayer(&feld);

        let pegel_ebene = CALayer::layer();
        pegel_ebene.setFrame(rect(0.0, 0.0, FELD_BREITE, FELD_HOEHE));
        feld.addSublayer(&pegel_ebene);
        let abstand = (PEGEL_BIS - PEGEL_VON) / BAENDER as f64;
        let breite = (abstand * 0.64).round();
        let hoehe = STUFEN as f64 * SCHRITT - STUFE_LUECKE;
        let unten = ((FELD_HOEHE + hoehe) / 2.0).round();
        let aus = srgb([1.0, 1.0, 1.0], 0.06);
        let saeulen = (0..BAENDER)
            .map(|i| {
                let x = PEGEL_VON + i as f64 * abstand + (abstand - breite) / 2.0;
                let (grund, _) = stapel(x, unten, breite, &aus);
                grund.setInstanceCount(STUFEN as isize);
                let (leuchtend, punkt) = stapel(x, unten, breite, &aus);
                let spitze = flaeche(rect(x, unten - STUFE_HOEHE, breite, STUFE_HOEHE), 3.0, &aus);
                spitze.setHidden(true);
                pegel_ebene.addSublayer(&grund);
                pegel_ebene.addSublayer(&leuchtend);
                pegel_ebene.addSublayer(&spitze);
                Saeule {
                    leuchtend,
                    punkt,
                    spitze,
                    stand: Cell::new((1, None)),
                }
            })
            .collect();

        // Das wandernde Cover liegt über dem alten.
        let laufend = Karte::neu(&feld);
        let kopie = Karte::neu(&feld);
        let naechster = Karte::neu(&feld);
        CATransaction::commit();
        Self {
            ebene,
            feld,
            pegel_ebene,
            saeulen,
            laufend,
            naechster,
            kopie,
            pegel: RefCell::default(),
            wechsel: RefCell::default(),
            rahmen: Cell::new((0.0, 0.0, 0.0, 0.0)),
            farbe: Cell::new([0; 3]),
            helligkeit: Cell::new(-1.0),
        }
    }

    pub fn ebene(&self) -> &CALayer {
        &self.ebene
    }

    pub fn aktualisieren(&self, s: &Anzeigestand<'_>) {
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.anpassen(s.rahmen);

        let stellung = self
            .wechsel
            .borrow_mut()
            .vorruecken(s.mischung, s.ruhig, s.dt);
        self.laufend.zeigen(s.laufend);
        self.naechster.zeigen(s.naechster);
        self.kopie.zeigen(s.naechster);
        self.laufend.stellen(stellung.laufend);
        self.naechster.stellen(stellung.naechster);
        self.kopie.stellen(Platz {
            lage: 0.0,
            deckung: stellung.kopie,
        });

        self.faerben(leuchtfarbe(mischen(
            s.farbe,
            s.farbe_naechste,
            stellung.farbanteil,
        )));
        self.ausschlagen(s);
        CATransaction::commit();
    }

    /// Das Feld auf das Trapez im Bild abbilden.
    fn anpassen(&self, rahmen: (f64, f64, f64, f64)) {
        if self.rahmen.replace(rahmen) == rahmen {
            return;
        }
        let [a, b, c, d, e, f, g, h] = homographie(FELD_BREITE, FELD_HOEHE, ecken(rahmen));
        self.feld.setTransform(CATransform3D {
            m11: a,
            m12: d,
            m13: 0.0,
            m14: g,
            m21: b,
            m22: e,
            m23: 0.0,
            m24: h,
            m31: 0.0,
            m32: 0.0,
            m33: 1.0,
            m34: 0.0,
            m41: c,
            m42: f,
            m43: 0.0,
            m44: 1.0,
        });
    }

    fn faerben(&self, farbe: Farbe) {
        let stufe = farbe.map(|c| (c * 255.0).round() as u8);
        if self.farbe.replace(stufe) == stufe {
            return;
        }
        let voll = srgb(farbe, 1.0);
        let hell = srgb(mischen(farbe, [1.0; 3], 0.45), 1.0);
        for s in &self.saeulen {
            s.punkt.setBackgroundColor(Some(&voll));
            s.spitze.setBackgroundColor(Some(&hell));
        }
    }

    fn ausschlagen(&self, s: &Anzeigestand<'_>) {
        // In der Pause sinkt der Pegel auf die Ruhepunkte und dimmt.
        let ziel = if s.spielt { 1.0 } else { 0.38 };
        let alt = self.helligkeit.get();
        let neu = if alt < 0.0 {
            ziel
        } else if ziel > alt {
            (alt + s.dt * 2.5).min(ziel)
        } else {
            (alt - s.dt * 1.2).max(ziel)
        };
        if neu != alt {
            self.helligkeit.set(neu);
            self.pegel_ebene.setOpacity(neu as f32);
        }
        let mut pegel = self.pegel.borrow_mut();
        pegel.vorruecken(if s.spielt { s.pegel } else { &[] }, s.dt);
        for (saeule, band) in self.saeulen.iter().zip(pegel.baender) {
            let (an, spitze) = stufen(band);
            let (alt_an, alt_spitze) = saeule.stand.replace((an, spitze));
            if an != alt_an {
                saeule.leuchtend.setInstanceCount(an as isize);
            }
            if spitze != alt_spitze {
                saeule.spitze.setHidden(spitze.is_none());
                if let Some(i) = spitze {
                    let unten = saeule.punkt.frame().origin;
                    saeule.spitze.setPosition(CGPoint::new(
                        saeule.spitze.position().x,
                        unten.y + STUFE_HOEHE / 2.0 - i as f64 * SCHRITT,
                    ));
                }
            }
        }
    }
}

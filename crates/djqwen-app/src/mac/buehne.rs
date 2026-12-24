//! Die Bühne: flache Songfarbe, harte Übergangskante, Wellenform und der Bär am Pult.
//!
//! Nichts wird je Bild neu gemalt: Die Wellen sind Formebenen, die nur verschoben werden,
//! der Bär ist eine Ebene, deren Inhalt wechselt, die Pultanzeige ändert nur Eigenschaften.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;

use djqwen_app::logik::farbe::{Buehnenfarbe, Rgb, tinte};
use djqwen_app::logik::takt::{BILDER, Clip, Stand, Taktgeber};
use djqwen_app::logik::uebergang::{Stand as Lauf, Uebergang};
use djqwen_app::logik::welle::Welle;
use djqwen_baer::{Anzeigestand, BAENDER, Bild, Cover, Film, Pultanzeige, VOLL_BREITE, VOLL_HOEHE};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityGroupRole, NSAttributedStringNSExtendedStringDrawing, NSColor,
    NSFontWeightBold, NSFontWeightMedium, NSFontWeightSemibold, NSImage, NSTextField, NSView,
};
use objc2_core_foundation::{CFRetained, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_quartz_core::{CACurrentMediaTime, CALayer, CAShapeLayer, kCAFilterTrilinear};

use super::hilfen::{Rahmen, farbe, ns, ohne_animation, rect, schrift, text};

/// Abstand und Breite der Wellenbalken in Punkten.
const RASTER: f64 = 7.0;
const BALKEN: f64 = 3.0;
/// Lagen im vollen Bärenbild (1240 × 1100), als Anteile: Unterkante des Pults, Bügel des
/// Kopfhörers, halbe Breite von Kopf und Pult.
const FUSS: f64 = 1065.0 / 1100.0;
const KOPF: f64 = 0.105;
const KOPF_HALB: f64 = 0.24;
const PULT_HALB: f64 = 0.36;
const ARM_HALB: f64 = 0.31;
/// So lange ist der Wechsel mindestens zu sehen, auch bei einem harten Schnitt.
const WECHSEL_MINDESTENS: f64 = 0.9;
/// Höchste Bildhöhe in Punkten; darüber würde der Film sichtbar weich.
const HOECHSTENS: f64 = 760.0;
/// Breite, auf der sich beide Wellenformen im Übergang höchstens überlappen.
const UEBERLAPPUNG: f64 = 380.0;

/// Darstellungswünsche des Systems.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Bedienungshilfen {
    pub ruhig: bool,
    pub kontrast: bool,
}

/// Ein Titel, wie die Bühne ihn zeigt.
pub struct BuehnenTitel {
    /// Fortlaufend, damit gebaute Wellen und Titelblöcke eindeutig bleiben.
    nummer: u64,
    titel: String,
    kuenstler: String,
    meta: String,
    pub farbe: Buehnenfarbe,
    welle: Welle,
}

impl BuehnenTitel {
    pub fn neu(
        titel: &str,
        kuenstler: &str,
        meta: &str,
        farbe: Buehnenfarbe,
        welle: Welle,
    ) -> Self {
        thread_local! {
            static NUMMER: Cell<u64> = const { Cell::new(0) };
        }
        let nummer = NUMMER.with(|n| {
            n.set(n.get() + 1);
            n.get()
        });
        Self {
            nummer,
            titel: titel.into(),
            kuenstler: kuenstler.into(),
            meta: meta.into(),
            farbe,
            welle,
        }
    }
}

/// Was die Bühne in diesem Bild zeigt.
#[derive(Clone)]
pub struct Buehnenbild {
    pub aktuell: Rc<BuehnenTitel>,
    /// Der nächste Titel während eines Übergangs.
    pub kommend: Option<(Rc<BuehnenTitel>, Uebergang)>,
    pub position: f64,
    pub position_ziel: f64,
    pub spielt: bool,
    pub takt: Taktgeber,
    /// Cover am Pult: links der laufende, rechts der nächste Titel.
    pub cover: Retained<NSImage>,
    pub naechster: Option<(Retained<NSImage>, Rc<BuehnenTitel>)>,
    pub baender: [f32; BAENDER],
    /// Verdeckt oder im Dock wird nichts dekodiert.
    pub sichtbar: bool,
}

/// Schrift ohne Wortzwischenräume (Chinesisch, Japanisch, Koreanisch) darf überall
/// umbrechen.
fn bricht_ueberall(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(u32::from(c), 0x3040..=0x30ff | 0x3400..=0x9fff | 0xac00..=0xd7af))
}

/// Berechnete Lage aller Teile der Bühne.
#[derive(Clone, Copy, Default, Debug)]
struct Lage {
    /// Größte Titelschrift in diesem Fenster.
    schrift_max: f64,
    breite: f64,
    hoehe: f64,
    /// Sichtbarer Bereich neben Seitenleiste und Inspektor.
    links: f64,
    oben: f64,
    sicht_breite: f64,
    rand: f64,
    mitte: f64,
    /// Volles Bärenbild.
    baer: (f64, f64, f64, f64),
    /// Der Titel steht neben dem Bären statt darüber (sehr breite Fenster).
    daneben: bool,
    titel_breite: f64,
    boden: f64,
    welle_y: f64,
    welle_h: f64,
}

/// Ein Wellenband: Ausschnitt plus verschiebbare Balkenform.
struct Band {
    schnitt: Retained<CALayer>,
    form: Retained<CAShapeLayer>,
    /// Titel, erster Balken, Balkenzahl und Höhe der gebauten Form.
    inhalt: Cell<(u64, i64, i64, i64)>,
}

impl Band {
    fn neu(auf: &CALayer) -> Self {
        let schnitt = CALayer::layer();
        schnitt.setMasksToBounds(true);
        let form = CAShapeLayer::layer();
        schnitt.addSublayer(&form);
        auf.addSublayer(&schnitt);
        Self {
            schnitt,
            form,
            inhalt: Cell::new((0, 0, 0, 0)),
        }
    }

    /// Das Band auf `von..bis` zeigen, mit Titelposition `balken` unter `kopf`.
    #[allow(clippy::too_many_arguments)]
    fn zeigen(
        &self,
        l: &Lage,
        (von, bis): (f64, f64),
        titel: &BuehnenTitel,
        balken: f64,
        kopf: f64,
        versatz: f64,
        tinte: Rgb,
        deckung: f64,
    ) {
        let h = l.welle_h;
        let r = rect(von, l.welle_y - h / 2.0, bis - von, h);
        // Die Teilebene rechnet in Bühnenkoordinaten, egal wo der Ausschnitt liegt.
        self.schnitt.setFrame(r);
        self.schnitt.setBounds(r);
        self.schnitt.setHidden(bis - von < 1.0);
        let (alt, start, anzahl, alt_h) = self.inhalt.get();
        let zuerst = balken as i64 - (kopf / RASTER) as i64 - 4;
        let zuletzt = balken as i64 + ((l.breite - kopf) / RASTER) as i64 + 4;
        if alt != titel.nummer || zuerst < start || zuletzt > start + anzahl || alt_h != h as i64 {
            let start = zuerst - 40;
            let anzahl = zuletzt - start + 240;
            self.form
                .setPath(Some(&wellenpfad(&titel.welle, start, anzahl, h)));
            self.inhalt.set((titel.nummer, start, anzahl, h as i64));
        }
        self.form
            .setFillColor(Some(&farbe(tinte, deckung).CGColor()));
        self.form
            .setPosition(CGPoint::new(kopf - balken * RASTER + versatz, l.welle_y));
    }

    fn verstecken(&self) {
        self.schnitt.setHidden(true);
    }
}

fn wellenpfad(welle: &Welle, start: i64, anzahl: i64, hoehe: f64) -> CFRetained<CGPath> {
    let pfad = CGMutablePath::new();
    for i in start..start + anzahl {
        let a = welle.ausschlag(i);
        if a <= 0.0 {
            continue;
        }
        let h = (a * hoehe).max(BALKEN);
        let r = CGRect::new(
            CGPoint::new(i as f64 * RASTER - BALKEN / 2.0, -h / 2.0),
            CGSize::new(BALKEN, h),
        );
        // SAFETY: der Pfad lebt, die Nulltransformation ist erlaubt.
        unsafe {
            CGMutablePath::add_rounded_rect(
                Some(&pfad),
                std::ptr::null::<CGAffineTransform>(),
                r,
                BALKEN / 2.0,
                BALKEN / 2.0,
            );
        }
    }
    // Ein veränderlicher Pfad ist auch ein Pfad.
    // SAFETY: CGMutablePath ist eine Unterart von CGPath.
    unsafe { CFRetained::cast_unchecked(pfad) }
}

/// Oberkante des Titelblocks.
fn titel_oben(l: &Lage) -> f64 {
    l.oben + (l.rand * 0.45).max(10.0)
}

/// Größe von Bär, Titelspalte und Welle. Sie hängt nur am Fenster, nie am Titel: So bleibt
/// der Bär beim Songwechsel ruhig stehen.
fn baer_setzen(l: &mut Lage) {
    let breit = VOLL_BREITE as f64 / VOLL_HOEHE as f64;
    // Das Pult passt in jedem Fall ins Fenster.
    let grenze = (l.sicht_breite * 0.46 / PULT_HALB / breit).min(HOECHSTENS);
    let titel_unten = titel_oben(l) + 2.0 * l.schrift_max * 1.19 + 52.0;
    // Darunter: Unter dem Platz für zwei Titelzeilen beginnt der Kopfhörer.
    let darunter = ((l.boden - titel_unten + 8.0) / (FUSS - KOPF))
        .min(grenze)
        .max(180.0);
    // Daneben: Der Titel steht links vom Kopf, der Bär darf höher hinauf.
    let hoch = ((l.boden - l.oben - 12.0) / FUSS).min(grenze);
    let spalte = l.sicht_breite / 2.0 - hoch * breit * KOPF_HALB - l.rand * 1.5;
    l.daneben = spalte >= 250.0 && hoch > darunter * 1.15;
    let h = if l.daneben { hoch } else { darunter }.round();
    // Darüber: jeder Titel passt in eine Hälfte, so stehen in der Übergangsmitte beide da.
    l.titel_breite = if l.daneben {
        spalte
    } else {
        (l.sicht_breite / 2.0 - l.rand * 1.6).max(250.0)
    }
    .floor();
    let b = (h * breit).round();
    l.baer = (l.mitte - b / 2.0, l.boden - h * FUSS, b, h);
    // Die Welle läuft auf Höhe der Schultern, hinter Bär und Pultkante.
    l.welle_h = (l.hoehe * 0.15).min(h * 0.22).clamp(48.0, 132.0).round();
    l.welle_y = (l.boden - h * 0.43)
        .max(titel_unten + l.welle_h / 2.0 + 8.0)
        .min(l.boden - l.welle_h / 2.0)
        .round();
}

/// Eine Farbfläche mit Titelblock und Wellen.
struct Feld {
    ansicht: Retained<Rahmen>,
    titel: Retained<NSTextField>,
    kuenstler: Retained<NSTextField>,
    meta: Retained<NSTextField>,
    gespielt: Band,
    kommend: Band,
    /// Die andere Welle, die im Übergang hineinragt.
    geist: Band,
    /// Wofür der Titelblock gerade gesetzt ist.
    gesetzt: Cell<(u64, i64, i64, bool)>,
    gefaerbt: Cell<Option<(Rgb, bool)>>,
    /// Breite und Höhe des Titels sowie seine Schriftgröße.
    block: Cell<(f64, f64, f64)>,
}

impl Feld {
    fn neu(mtm: MainThreadMarker) -> Self {
        let ansicht = Rahmen::neu(mtm);
        ansicht.setWantsLayer(true);
        ansicht.setClipsToBounds(true);
        let ebene = ansicht.layer().expect("layergestützte Ansicht");
        let gespielt = Band::neu(&ebene);
        let kommend = Band::neu(&ebene);
        let geist = Band::neu(&ebene);
        let schwarz = NSColor::labelColor();
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (fett, halb, mittel) =
            unsafe { (NSFontWeightBold, NSFontWeightSemibold, NSFontWeightMedium) };
        let titel = NSTextField::wrappingLabelWithString(&ns(""), mtm);
        titel.setFont(Some(&schrift(56.0, fett)));
        titel.setMaximumNumberOfLines(2);
        if let Some(zelle) = titel.cell() {
            zelle.setTruncatesLastVisibleLine(true);
        }
        titel.setSelectable(false);
        let kuenstler = text(mtm, "", 22.0, halb, &schwarz);
        let meta = text(mtm, "", 13.0, mittel, &schwarz);
        ansicht.addSubview(&titel);
        ansicht.addSubview(&kuenstler);
        ansicht.addSubview(&meta);
        Self {
            ansicht,
            titel,
            kuenstler,
            meta,
            gespielt,
            kommend,
            geist,
            gesetzt: Cell::new((0, 0, 0, false)),
            gefaerbt: Cell::new(None),
            block: Cell::new((0.0, 0.0, 0.0)),
        }
    }

    /// Titelblock bemessen (nur wenn sich etwas geändert hat).
    fn setzen(&self, l: &Lage, t: &BuehnenTitel, kommt: bool, grund: Rgb, h: Bedienungshilfen) {
        if self.gefaerbt.replace(Some((grund, h.kontrast))) != Some((grund, h.kontrast)) {
            let schrift_farbe = tinte(grund, h.kontrast);
            if let Some(e) = self.ansicht.layer() {
                e.setBackgroundColor(Some(&farbe(grund, 1.0).CGColor()));
            }
            self.titel.setTextColor(Some(&farbe(schrift_farbe, 1.0)));
            self.kuenstler
                .setTextColor(Some(&farbe(schrift_farbe, 1.0)));
            let leise = if h.kontrast { 1.0 } else { 0.86 };
            self.meta.setTextColor(Some(&farbe(schrift_farbe, leise)));
        }

        let schluessel = (t.nummer, l.titel_breite as i64, l.schrift_max as i64, kommt);
        if self.gesetzt.get() == schluessel {
            return;
        }
        self.gesetzt.set(schluessel);
        self.kuenstler.setStringValue(&ns(&t.kuenstler));
        let meta = match (kommt, t.meta.is_empty()) {
            (false, _) => t.meta.clone(),
            (true, true) => "Kommt rein".into(),
            (true, false) => format!("Kommt rein  ·  {}", t.meta),
        };
        self.meta.setStringValue(&ns(&meta));

        let breite = l.titel_breite;
        // SAFETY: Schriftgewicht ist eine Systemkonstante.
        let fett = unsafe { NSFontWeightBold };
        let mut groesse = l.schrift_max;
        let laengstes = if bricht_ueberall(&t.titel) {
            ""
        } else {
            t.titel
                .split_whitespace()
                .max_by_key(|w| w.chars().count())
                .unwrap_or_default()
        };
        loop {
            self.titel.setFont(Some(&schrift(groesse, fett)));
            self.titel.setStringValue(&ns(laengstes));
            let wort = self.titel.sizeThatFits(CGSize::new(10_000.0, 10_000.0));
            self.titel.setStringValue(&ns("Ag"));
            let zeilenhoehe = self
                .titel
                .sizeThatFits(CGSize::new(10_000.0, 10_000.0))
                .height;
            self.titel.setStringValue(&ns(&t.titel));
            let ganz = self.titel.sizeThatFits(CGSize::new(breite, 10_000.0));
            let ungekuerzt = self
                .titel
                .attributedStringValue()
                .boundingRectWithSize_options_context(
                    CGSize::new(breite - 4.0, 10_000.0),
                    objc2_app_kit::NSStringDrawingOptions::UsesLineFragmentOrigin,
                    None,
                )
                .size
                .height;
            if groesse <= 28.0 || (wort.width <= breite && ungekuerzt <= zeilenhoehe * 2.3) {
                let hoehe = ganz.height.min(zeilenhoehe * 2.2).ceil();
                self.block.set((breite, hoehe, groesse));
                break;
            }
            groesse -= 2.0;
        }
    }

    fn titel_deckung(&self, deckung: f64) {
        for t in [&self.titel, &self.kuenstler, &self.meta] {
            if t.alphaValue() != deckung {
                t.setAlphaValue(deckung);
            }
        }
    }

    fn legen(&self, l: &Lage, x: f64) {
        let (breite, hoehe, groesse) = self.block.get();
        // Große Schrift hat Luft an der Seite; optisch bündig ausrichten.
        let versatz = -(groesse * 0.035).round();
        let y = titel_oben(l);
        self.titel.setFrame(rect(x + versatz, y, breite, hoehe));
        self.kuenstler
            .setFrame(rect(x - 2.0, y + hoehe + 2.0, breite, 28.0));
        self.meta
            .setFrame(rect(x - 2.0, y + hoehe + 33.0, breite + 24.0, 18.0));
    }
}

/// Ein sehr kurzer Wechsel, den die Bühne in ihrem eigenen Maß zu Ende zeigt.
struct Nachlauf {
    von: Rc<BuehnenTitel>,
    nach: Rc<BuehnenTitel>,
    cover: Retained<NSImage>,
    nach_cover: Retained<NSImage>,
    position: f64,
    bild: Uebergang,
    fertig: bool,
}

/// Eine der zwei Bildebenen des Bären.
struct Baerbild {
    ebene: Retained<CALayer>,
    zeigt: Cell<Option<(Clip, usize)>>,
    /// Die letzten Bilder festhalten, solange Core Animation sie noch zeigen kann.
    halten: RefCell<VecDeque<Bild>>,
}

impl Baerbild {
    fn neu(auf: &CALayer) -> Self {
        let ebene = CALayer::layer();
        // SAFETY: Systemkonstante.
        ebene.setMinificationFilter(unsafe { kCAFilterTrilinear });
        ebene.setHidden(true);
        auf.addSublayer(&ebene);
        Self {
            ebene,
            zeigt: Cell::new(None),
            halten: RefCell::default(),
        }
    }

    /// Das Bild anlegen, sobald es entpackt ist; bis dahin bleibt das vorige stehen.
    fn anlegen(&self, film: &Film, schluessel: (Clip, usize)) {
        if self.zeigt.get() == Some(schluessel) {
            return;
        }
        let Some(bild) = film.holen(schluessel) else {
            return;
        };
        // SAFETY: die Ebene und `halten` halten die Fläche fest.
        unsafe { self.ebene.setContents(Some(bild.inhalt())) };
        self.zeigt.set(Some(schluessel));
        let mut h = self.halten.borrow_mut();
        h.push_back(bild);
        if h.len() > 3 {
            h.pop_front();
        }
    }

    fn hat(&self, clip: Clip) -> bool {
        self.zeigt.get().is_some_and(|z| z.0 == clip)
    }

    fn deckung(&self, d: f64) {
        self.ebene
            .setHidden(d <= 0.001 || self.zeigt.get().is_none());
        if self.ebene.opacity() != d as f32 {
            self.ebene.setOpacity(d as f32);
        }
    }

    fn leeren(&self) {
        self.zeigt.set(None);
    }
}

pub struct Buehne {
    pub ansicht: Retained<Rahmen>,
    a: Feld,
    b: Feld,
    baer_ansicht: Retained<Rahmen>,
    schatten: Retained<CALayer>,
    schattenmass: Cell<(f64, f64)>,
    /// Zwei Ebenen zum Überblenden; `vorn` zeigt den laufenden Clip.
    baer: [Baerbild; 2],
    vorn: Cell<usize>,
    blendet: Cell<bool>,
    pult: Pultanzeige,
    film: Film,
    lage: Cell<Lage>,
    zuletzt: Cell<f64>,
    nachlauf: RefCell<Option<Nachlauf>>,
    nachlauf_zeit: Cell<f64>,
    ansage: RefCell<String>,
    /// Nur der farbige Grund: darüber liegt der große Songtext.
    nur_grund: Cell<bool>,
}

impl Buehne {
    /// `filme` ist der Ordner mit den Clips; fehlt er, bleibt die Bühne ohne Bär.
    pub fn neu(mtm: MainThreadMarker, filme: &Path) -> Self {
        let ansicht = Rahmen::neu(mtm);
        ansicht.setWantsLayer(true);
        ansicht.setClipsToBounds(true);
        let a = Feld::neu(mtm);
        let b = Feld::neu(mtm);
        b.ansicht.setHidden(true);
        let baer_ansicht = Rahmen::neu(mtm);
        baer_ansicht.setWantsLayer(true);
        let ebene = baer_ansicht.layer().expect("layergestützte Ansicht");
        let schatten = CALayer::layer();
        schatten.setShadowColor(Some(&NSColor::blackColor().CGColor()));
        schatten.setShadowOffset(CGSize::new(0.0, 0.0));
        ebene.addSublayer(&schatten);
        let baer = [Baerbild::neu(&ebene), Baerbild::neu(&ebene)];
        let pult = Pultanzeige::neu();
        pult.ebene().setZPosition(3.0);
        pult.ebene().setHidden(true);
        ebene.addSublayer(pult.ebene());
        ansicht.addSubview(&a.ansicht);
        ansicht.addSubview(&b.ansicht);
        ansicht.addSubview(&baer_ansicht);
        ansicht.setAccessibilityElement(true);
        // SAFETY: Systemkonstante.
        ansicht.setAccessibilityRole(Some(unsafe { NSAccessibilityGroupRole }));
        Self {
            ansicht,
            a,
            b,
            baer_ansicht,
            schatten,
            schattenmass: Cell::default(),
            baer,
            vorn: Cell::new(0),
            blendet: Cell::new(false),
            pult,
            film: Film::oeffnen(filme),
            lage: Cell::default(),
            zuletzt: Cell::new(0.0),
            nachlauf: RefCell::default(),
            nachlauf_zeit: Cell::new(0.0),
            ansage: RefCell::default(),
            nur_grund: Cell::new(false),
        }
    }

    /// Ansicht, deren Aussehen über hell oder dunkel entscheidet.
    pub fn als_ansicht(&self) -> &NSView {
        &self.ansicht
    }

    fn lage_bestimmen(&self, unten_frei: f64) -> Lage {
        let b = self.ansicht.bounds().size;
        let rand_ = self.ansicht.safeAreaInsets();
        let links = rand_.left;
        let oben = rand_.top;
        let sicht_breite = (b.width - rand_.left - rand_.right).max(200.0);
        let rand = (sicht_breite * 0.05).clamp(22.0, 52.0).round();
        let mut l = Lage {
            schrift_max: (sicht_breite * 0.062)
                .min(b.height * 0.07)
                .clamp(30.0, 72.0)
                .round(),
            breite: b.width,
            hoehe: b.height,
            links,
            oben,
            sicht_breite,
            rand,
            mitte: (links + sicht_breite / 2.0).round(),
            boden: b.height - unten_frei - 10.0,
            ..Lage::default()
        };
        baer_setzen(&mut l);
        l
    }

    pub fn nur_grund(&self, an: bool) {
        if self.nur_grund.replace(an) != an {
            self.a.ansicht.setHidden(an);
            self.baer_ansicht.setHidden(an);
            if an {
                self.b.ansicht.setHidden(true);
            }
        }
    }

    /// Alles auf den Stand bringen.
    pub fn zeigen(&self, s: &Buehnenbild, h: Bedienungshilfen, dunkelmodus: bool, unten_frei: f64) {
        let gedehnt = self.dehnen(s);
        let s = gedehnt.as_ref().unwrap_or(s);
        ohne_animation(|| self.zeichnen(s, h, dunkelmodus, unten_frei));
    }

    /// Sehr kurze Mischungen (Schnitt mit Echo) wären nur ein Zucken: Farbband und Cover
    /// wandern dann in [`WECHSEL_MINDESTENS`] Sekunden, auch wenn der Ton schon weiter ist.
    fn dehnen(&self, s: &Buehnenbild) -> Option<Buehnenbild> {
        let jetzt = CACurrentMediaTime();
        let dt = (jetzt - self.nachlauf_zeit.replace(jetzt)).clamp(0.0, 0.1);
        let mut lauf = self.nachlauf.borrow_mut();
        if let Some((ziel, u)) = &s.kommend
            && u.dauer < WECHSEL_MINDESTENS
            && !u.wird_abgebrochen()
            && lauf.as_ref().is_none_or(|n| n.nach.nummer != ziel.nummer)
            && let Some((nach_cover, _)) = &s.naechster
        {
            *lauf = Some(Nachlauf {
                von: s.aktuell.clone(),
                nach: ziel.clone(),
                cover: s.cover.clone(),
                nach_cover: nach_cover.clone(),
                position: s.position,
                bild: Uebergang::neu(WECHSEL_MINDESTENS),
                fertig: false,
            });
        }
        let n = lauf.as_mut()?;
        let gewechselt = s.aktuell.nummer == n.nach.nummer;
        if !(gewechselt || s.aktuell.nummer == n.von.nummer) || (n.fertig && s.kommend.is_none()) {
            *lauf = None;
            return None;
        }
        n.fertig = n.fertig || n.bild.vorruecken(dt) == Lauf::Fertig;
        if n.fertig {
            return None;
        }
        Some(Buehnenbild {
            aktuell: n.von.clone(),
            kommend: Some((n.nach.clone(), n.bild)),
            position: n.position,
            position_ziel: if gewechselt {
                s.position
            } else {
                s.position_ziel
            },
            cover: n.cover.clone(),
            naechster: Some((n.nach_cover.clone(), n.nach.clone())),
            ..s.clone()
        })
    }
    fn zeichnen(&self, s: &Buehnenbild, h: Bedienungshilfen, dunkelmodus: bool, unten_frei: f64) {
        let l = self.lage_bestimmen(unten_frei);
        if l.breite < 50.0 || l.hoehe < 50.0 {
            return;
        }
        let grund = |t: &BuehnenTitel| t.farbe.grund(dunkelmodus);
        let alt = &*s.aktuell;
        let voll = rect(0.0, 0.0, l.breite, l.hoehe);
        for v in [&*self.a.ansicht, &*self.baer_ansicht] {
            if v.frame() != voll {
                v.setFrame(voll);
            }
        }
        if let Some(e) = self.ansicht.layer() {
            e.setBackgroundColor(Some(&farbe(grund(alt), 1.0).CGColor()));
        }
        if self.nur_grund.get() {
            return;
        }
        self.a.setzen(&l, alt, false, grund(alt), h);
        if let Some((z, _)) = &s.kommend {
            self.b.setzen(&l, z, true, grund(z), h);
        }

        self.lage.set(l);
        let x = l.links + l.rand;
        self.a.legen(&l, x);

        let kopf = l.mitte;
        let (voller, leiser) = if h.kontrast {
            (0.85, 0.5)
        } else {
            (0.52, 0.24)
        };
        let balken = |pos: f64, t: &BuehnenTitel| {
            let b = t.welle.balken(pos);
            if h.ruhig { b.floor() } else { b }
        };

        // Kante: rechts von der Mitte und links davon wird getrennt umgerechnet.
        let kante = s.kommend.as_ref().map(|(ziel, u)| {
            let f = u.kante();
            let x = if f >= 0.5 {
                kopf + (l.breite - kopf) * (f - 0.5) * 2.0
            } else {
                kopf * f * 2.0
            };
            (&**ziel, *u, x.round())
        });
        let ta = tinte(grund(alt), h.kontrast);
        let pa = balken(s.position, alt);
        // Rechte Grenze der sichtbaren alten Fläche.
        let grenze = match kante {
            Some((_, _, x)) if !h.ruhig => x,
            _ => l.breite,
        };
        self.a
            .gespielt
            .zeigen(&l, (0.0, kopf.min(grenze)), alt, pa, kopf, 0.0, ta, voller);
        self.a
            .kommend
            .zeigen(&l, (kopf, grenze.max(kopf)), alt, pa, kopf, 0.0, ta, leiser);

        let ueberblenden = kante.filter(|_| h.ruhig).map(|(_, u, _)| {
            if u.wird_abgebrochen() {
                1.0 - u.kante()
            } else {
                u.fortschritt()
            }
        });
        self.a
            .titel_deckung(ueberblenden.map_or(1.0, |t| (1.0 - (t - 0.35) / 0.15).clamp(0.0, 1.0)));
        self.b
            .titel_deckung(ueberblenden.map_or(1.0, |t| ((t - 0.5) / 0.15).clamp(0.0, 1.0)));

        match kante {
            None => {
                self.b.ansicht.setHidden(true);
                self.a.geist.verstecken();
            }
            Some((z, u, kx)) => {
                let tb = tinte(grund(z), h.kontrast);
                let pb = balken(s.position_ziel, z);
                self.b.ansicht.setHidden(false);
                // Bei „Bewegung reduzieren“ wird überblendet statt geschoben.
                let von = if h.ruhig { 0.0 } else { kx };
                self.b.ansicht.setAlphaValue(ueberblenden.unwrap_or(1.0));
                self.b
                    .ansicht
                    .setFrame(rect(von, 0.0, l.breite - von, l.hoehe));
                self.b.ansicht.setBoundsOrigin(CGPoint::new(von, 0.0));
                // Weiter außen als links: beim Mixen hebt er den Arm.
                let rechts = l.mitte + l.baer.2 * ARM_HALB + l.rand * 0.5;
                let bx = match (l.daneben, h.ruhig) {
                    // Neben dem Bären bleibt der neue Titel rechts und wechselt am Ende.
                    (true, _) => rechts.max(kx + l.rand),
                    (false, true) => x,
                    (false, false) => (kx + l.rand).max(x),
                };
                if l.daneben {
                    let rest = ((1.0 - u.fortschritt()) / 0.12).clamp(0.0, 1.0);
                    self.b.titel_deckung(rest);
                }
                self.b.legen(&l, bx);
                self.b
                    .gespielt
                    .zeigen(&l, (von, kopf.max(von)), z, pb, kopf, 0.0, tb, voller);
                self.b
                    .kommend
                    .zeigen(&l, (kopf.max(von), l.breite), z, pb, kopf, 0.0, tb, leiser);
                let breite = if h.ruhig {
                    0.0
                } else {
                    UEBERLAPPUNG.min(l.sicht_breite * 0.5) * u.ueberlappung()
                };
                // Alte Welle ragt in die neue Farbe, neue in die alte.
                self.b.geist.zeigen(
                    &l,
                    (kx, (kx + breite).min(l.breite)),
                    alt,
                    pa,
                    kopf,
                    RASTER / 2.0,
                    tb,
                    leiser + 0.14,
                );
                self.a.geist.zeigen(
                    &l,
                    ((kx - breite).max(0.0), kx),
                    z,
                    pb,
                    kopf,
                    RASTER / 2.0,
                    ta,
                    leiser + 0.14,
                );
            }
        }

        self.baer_zeigen(s, h, &l, dunkelmodus, grund(alt));
        self.ansagen(s);
    }

    fn baer_zeigen(
        &self,
        s: &Buehnenbild,
        h: Bedienungshilfen,
        l: &Lage,
        dunkelmodus: bool,
        farbe_jetzt: Rgb,
    ) {
        let jetzt = CACurrentMediaTime();
        let dt = (jetzt - self.zuletzt.replace(jetzt)).clamp(0.0, 0.1);
        let vorhanden = self.film.masse().zip(self.film.ersatz(s.takt.jetzt().clip));
        let Some((masse, _)) = vorhanden else {
            self.schatten.setHidden(true);
            return;
        };
        let (bx, by, bb, bh) = l.baer;

        // Weicher Bodenschatten unter dem Pult.
        let sb = (bb * PULT_HALB * 2.0).round();
        let sh = (bh * 0.045).max(10.0).round();
        self.schatten
            .setFrame(rect(l.mitte - sb / 2.0, l.boden - sh * 0.55, sb, sh));
        if self.schattenmass.replace((sb, sh)) != (sb, sh) {
            // SAFETY: die Nulltransformation ist erlaubt.
            let oval =
                unsafe { CGPath::with_ellipse_in_rect(rect(0.0, 0.0, sb, sh), std::ptr::null()) };
            self.schatten.setShadowPath(Some(&oval));
            self.schatten.setShadowRadius(sh * 0.6);
        }
        self.schatten
            .setShadowOpacity(if dunkelmodus { 0.55 } else { 0.26 });
        self.schatten.setHidden(false);

        if !s.sichtbar {
            self.film.wuenschen(&[]);
            return;
        }

        // Welche Bilder: der laufende Clip und beim Überblenden der vorige.
        let bild = |stand: Stand| {
            let clip = self.film.ersatz(stand.clip)?;
            let n = self.film.bilder(clip);
            let i = if h.ruhig {
                n / 2
            } else {
                stand.bild() * n / BILDER
            };
            Some((clip, i, n))
        };
        let Some(nun) = bild(s.takt.jetzt()) else {
            return;
        };
        let vorher = s
            .takt
            .vorher()
            .and_then(|(stand, t)| Some((bild(stand)?, t)))
            .filter(|((clip, i, _), _)| (*clip, *i) != (nun.0, nun.1));
        // Ein kleines Vorausfenster, dringendstes zuerst.
        let voraus = if h.ruhig { 1 } else { 5 };
        let fenster =
            |(clip, i, n): (Clip, usize, usize)| (0..voraus).map(move |k| (clip, (i + k) % n));
        let mut wunsch: Vec<(Clip, usize)> = fenster(nun).collect();
        if let Some((v, _)) = vorher {
            wunsch.splice(
                1.min(wunsch.len())..,
                fenster(v).chain(fenster(nun).skip(1)),
            );
        }
        self.film.wuenschen(&wunsch);

        // Beginnt eine Überblendung, tauschen die Ebenen die Rollen.
        if s.takt.vorher().is_some() != self.blendet.replace(s.takt.vorher().is_some())
            && vorher.is_some()
        {
            self.vorn.set(1 - self.vorn.get());
            self.baer[self.vorn.get()].leeren();
        }
        let vorn = &self.baer[self.vorn.get()];
        let hinten = &self.baer[1 - self.vorn.get()];
        let (x, y, b, hoehe) = masse.im_rahmen((bx, by, bb, bh));
        let r = rect(x, y, b, hoehe);
        for e in [vorn, hinten] {
            if e.ebene.frame() != r {
                e.ebene.setFrame(r);
            }
        }
        vorn.ebene.setZPosition(2.0);
        hinten.ebene.setZPosition(1.0);
        vorn.anlegen(&self.film, (nun.0, nun.1));
        match vorher {
            Some((v, t)) => {
                hinten.anlegen(&self.film, (v.0, v.1));
                // Erst kommt der neue ganz, dann geht der alte: so scheint nie der
                // Grund durch den Bären.
                let da = vorn.hat(nun.0);
                vorn.deckung(if da { (2.0 * t).min(1.0) } else { 0.0 });
                hinten.deckung(if da { (2.0 * (1.0 - t)).min(1.0) } else { 1.0 });
            }
            None => {
                let da = vorn.hat(nun.0);
                vorn.deckung(if da { 1.0 } else { 0.0 });
                hinten.deckung(if da { 0.0 } else { 1.0 });
            }
        }

        let da = self.baer_bereit();
        self.pult.ebene().setHidden(!da);
        if !da {
            return;
        }
        let farbton = |f: Rgb| [f.r, f.g, f.b];
        let naechste = s
            .naechster
            .as_ref()
            .map_or(farbe_jetzt, |(_, t)| t.farbe.grund(dunkelmodus));
        let mischung = s.kommend.as_ref().map(|(_, u)| {
            // Eine zurückgenommene Mischung fährt mit der Kante zurück.
            if u.wird_abgebrochen() {
                (1.0 - u.kante()) as f32
            } else {
                u.fortschritt() as f32
            }
        });
        self.pult.aktualisieren(&Anzeigestand {
            rahmen: (bx, by, bb, bh),
            laufend: Some(Cover::Ns(&s.cover)),
            naechster: s.naechster.as_ref().map(|(c, _)| Cover::Ns(c)),
            farbe: farbton(farbe_jetzt),
            farbe_naechste: farbton(naechste),
            pegel: if h.ruhig { &[] } else { &s.baender },
            spielt: s.spielt,
            mischung,
            ruhig: h.ruhig,
            dt,
        });
    }

    /// Ist ein Bärenbild da? (Für Schnappschüsse und Selbsttest.)
    pub fn baer_bereit(&self) -> bool {
        self.baer.iter().any(|b| b.zeigt.get().is_some())
    }

    /// Ohne Filme gibt es nichts abzuwarten.
    pub fn hat_baer(&self) -> bool {
        self.film.masse().is_some()
    }

    pub fn baer_vergessen(&self) {
        for b in &self.baer {
            b.leeren();
        }
    }

    fn ansagen(&self, s: &Buehnenbild) {
        let a = &s.aktuell;
        let mut t = format!("Bühne. {} von {}.", a.titel, a.kuenstler);
        if !a.meta.is_empty() {
            t.push_str(&format!(" {}.", a.meta.replace("  ·  ", ", ")));
        }
        if let Some((z, _)) = &s.kommend {
            t.push_str(&format!(" Übergang zu {} von {}.", z.titel, z.kuenstler));
        }
        if self.hat_baer() {
            t.push_str(if s.spielt {
                " Der Bär legt auf."
            } else {
                " Pause, der Bär wartet."
            });
        }
        if *self.ansage.borrow() != t {
            self.ansicht.setAccessibilityLabel(Some(&ns(&t)));
            *self.ansage.borrow_mut() = t;
        }
    }
}

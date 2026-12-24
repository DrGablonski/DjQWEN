//! Albumseite, Künstlerseite und Suchtreffer: eine Liste mit Kopf, Zwischenüberschriften,
//! Albumkacheln und Titeln. Nur die sichtbaren Zeilen werden gebaut.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use djqwen_app::logik::katalog::{
    Katalog, album_kuenstler, album_titel, album_zeile, kuenstlername, titelname,
};
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::text::{anzahl, dauer_lang, zeit};
use djqwen_modell::Kennung;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSColor, NSControlTextEditingDelegate, NSFontWeightBold, NSFontWeightRegular,
    NSFontWeightSemibold, NSScrollView, NSTableColumn, NSTableColumnResizingOptions, NSTableView,
    NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSTableViewStyle, NSView,
};
use objc2_foundation::{
    NSEdgeInsets, NSIndexSet, NSInteger, NSMutableIndexSet, NSObject, NSObjectProtocol, NSRect,
};

use super::app::{App, Schwach};
use super::bilder::{CoverBild, GROSS, KLEIN};
use super::flaechen::Farbflaeche;
use super::hilfen::{
    Fueller, Knopf, Rahmen, Tabelle, absatz, hoehe, knopf, kontextmenue, ns, rect, symbol, text,
};
use super::mediathek::rollen_auf;
use super::zellen::{Inhalt, TAFEL, Tafel, Zelle};

/// Mehr Treffer zeigt die Suche nicht; wer mehr will, tippt genauer.
const HOECHSTENS_TITEL: usize = 500;
const HOECHSTENS_ALBEN: usize = 8;
const HOECHSTENS_INTERPRETEN: usize = 5;
/// So weit läuft die Kopffarbe unten in den Hintergrund aus.
const AUSLAUF: f64 = 56.0;

/// Die Fläche reicht über den Zeilenrand hinaus: seitlich bis zum Rand, oben bis unter
/// die Symbolleiste.
fn flaeche_ordnen(f: Option<&Farbflaeche>, g: objc2_foundation::NSSize) {
    if let Some(f) = f {
        f.setFrame(rect(-200.0, -200.0, g.width + 400.0, g.height + 200.0));
    }
}

enum Zeile {
    AlbumKopf(u32),
    InterpretKopf(String),
    MixKopf(String),
    Ueberschrift(String),
    /// Eine Reihe Albumkacheln.
    Kacheln(Vec<u32>),
    Interpret(String),
    Album(u32),
    Titel(u32),
    Hinweis(String),
}

struct Teile {
    rollen: Retained<NSScrollView>,
    liste: Retained<Tabelle>,
    _menue: Retained<Fueller>,
}

pub struct SeiteIvars {
    app: Schwach,
    teile: OnceCell<Teile>,
    katalog: RefCell<Arc<Katalog>>,
    zeilen: RefCell<Vec<Zeile>>,
    ansicht: RefCell<Option<Ansicht>>,
    veraltet: Cell<bool>,
    breite: Cell<f64>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQSeite"]
    #[ivars = SeiteIvars]
    pub struct Seite;

    unsafe impl NSObjectProtocol for Seite {}

    unsafe impl NSTableViewDataSource for Seite {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn anzahl_(&self, _t: &NSTableView) -> NSInteger {
            abfangen("numberOfRowsInTableView", || -> NSInteger {
            self.ivars().zeilen.borrow().len() as NSInteger
        }).unwrap_or(0)
        }
    }

    unsafe impl NSControlTextEditingDelegate for Seite {}

    unsafe impl NSTableViewDelegate for Seite {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn zelle(
            &self,
            t: &NSTableView,
            _s: Option<&NSTableColumn>,
            zeile: NSInteger,
        ) -> Option<Retained<NSView>> {
            abfangen("tableView", || -> Option<Retained<NSView>> {
            usize::try_from(zeile)
                .ok()
                .and_then(|z| self.ansicht_fuer(t, z))
        }).unwrap_or(None)
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn hoehe_(&self, _t: &NSTableView, zeile: NSInteger) -> f64 {
            abfangen("tableView", || -> f64 {
            self.zeilenhoehe(usize::try_from(zeile).unwrap_or(0))
        }).unwrap_or(0.0)
        }

        #[unsafe(method(tableView:shouldSelectRow:))]
        fn waehlbar(&self, _t: &NSTableView, zeile: NSInteger) -> bool {
            abfangen("tableView", || -> bool {
            usize::try_from(zeile).is_ok_and(|z| {
                matches!(
                    self.ivars().zeilen.borrow().get(z),
                    Some(Zeile::Titel(_) | Zeile::Album(_) | Zeile::Interpret(_))
                )
            })
        }).unwrap_or(false)
        }
    }

    impl Seite {
        #[unsafe(method(geklickt:))]
        fn geklickt(&self, _s: Option<&AnyObject>) {
            abfangen("geklickt", || {
            let Some(t) = self.ivars().teile.get() else { return };
            self.oeffnen(t.liste.clickedRow(), false);
        });
        }

        #[unsafe(method(doppelt:))]
        fn doppelt(&self, _s: Option<&AnyObject>) {
            abfangen("doppelt", || {
            let Some(t) = self.ivars().teile.get() else { return };
            let zeile = t.liste.clickedRow();
            let titel = usize::try_from(zeile).is_ok_and(|z| {
                matches!(self.ivars().zeilen.borrow().get(z), Some(Zeile::Titel(_)))
            });
            if titel {
                self.oeffnen(zeile, true);
            }
        });
        }
    }
);

impl Seite {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SeiteIvars {
            app,
            teile: OnceCell::new(),
            katalog: RefCell::default(),
            zeilen: RefCell::default(),
            ansicht: RefCell::default(),
            veraltet: Cell::new(true),
            breite: Cell::new(800.0),
        });
        // SAFETY: init von NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.aufbauen(mtm);
        this
    }

    fn aufbauen(&self, mtm: MainThreadMarker) {
        let ziel: &AnyObject = self;
        let liste = Tabelle::neu(mtm);
        liste.setStyle(NSTableViewStyle::Inset);
        liste.setHeaderView(None);
        liste.setAllowsMultipleSelection(true);
        liste.setIntercellSpacing(objc2_foundation::NSSize::new(0.0, 2.0));
        let spalte = NSTableColumn::initWithIdentifier(mtm.alloc(), &ns("inhalt"));
        spalte.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
        liste.addTableColumn(&spalte);
        liste.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
        );
        // SAFETY: Datenquelle, Delegierter und Ziel leben so lange wie die Oberfläche.
        unsafe {
            liste.setDataSource(Some(ProtocolObject::from_ref(self)));
            liste.setDelegate(Some(ProtocolObject::from_ref(self)));
            liste.setTarget(Some(ziel));
            liste.setAction(Some(sel!(geklickt:)));
            liste.setDoubleAction(Some(sel!(doppelt:)));
        }
        let app = self.ivars().app.clone();
        let t = objc2::rc::Weak::from_retained(&liste);
        liste.bei_eingabe(move || {
            if let (Some(app), Some(t)) = (app.upgrade(), t.load())
                && let Some(ui) = app.ui()
            {
                ui.seite.oeffnen(t.selectedRow(), true);
            }
        });
        let app = self.ivars().app.clone();
        let t = objc2::rc::Weak::from_retained(&liste);
        let (menue, fueller) = kontextmenue(mtm, move |m| {
            if let (Some(app), Some(t)) = (app.upgrade(), t.load())
                && let Some(ui) = app.ui()
            {
                ui.seite.menue_fuellen(&app, m, t.clickedRow());
            }
        });
        // SAFETY: ein gewöhnliches Kontextmenü.
        unsafe {
            liste.setMenu(Some(&menue));
        }

        let rollen = NSScrollView::new(mtm);
        rollen.setDocumentView(Some(&liste));
        rollen.setHasVerticalScroller(true);
        rollen.setAutomaticallyAdjustsContentInsets(false);
        rollen.setHidden(true);
        let _ = self.ivars().teile.set(Teile {
            rollen,
            liste,
            _menue: fueller,
        });
    }

    pub fn ansicht(&self) -> Retained<NSView> {
        Retained::into_super(self.ivars().teile.get().expect("aufgebaut").rollen.clone())
    }

    pub fn ordnen(&self, r: NSRect, oben: f64, unten: f64) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        if t.rollen.frame() != r {
            t.rollen.setFrame(r);
        }
        let alt = t.rollen.contentInsets();
        if alt.top != oben || alt.bottom != unten {
            t.rollen.setContentInsets(NSEdgeInsets {
                top: oben,
                left: 0.0,
                bottom: unten,
                right: 0.0,
            });
            rollen_auf(&t.rollen, 0.0);
        }
        t.liste.sizeLastColumnToFit();
        if (self.ivars().breite.get() - r.size.width).abs() > 0.5 {
            // Die Kachelreihen und Köpfe hängen an der Breite.
            self.ivars().breite.set(r.size.width);
            if !t.rollen.isHidden() {
                let stand = self.rollstand();
                self.zeilen_bauen();
                self.rollen_zu(stand);
            }
        }
    }

    pub fn bestand_neu(&self) {
        self.ivars().veraltet.set(true);
        let sichtbar = self
            .ivars()
            .teile
            .get()
            .is_some_and(|t| !t.rollen.isHidden());
        let a = self.ivars().ansicht.borrow().clone();
        if sichtbar {
            self.zeigen(a.as_ref());
        }
    }

    pub fn zeigen(&self, a: Option<&Ansicht>) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        let a = a.filter(|a| {
            matches!(
                a,
                Ansicht::Album(_) | Ansicht::Interpret(_) | Ansicht::Suche | Ansicht::Mix(_)
            )
        });
        t.rollen.setHidden(a.is_none());
        let Some(a) = a else { return };
        let gewechselt = self.ivars().ansicht.borrow().as_ref() != Some(a);
        let veraltet = self.ivars().veraltet.replace(false);
        if veraltet && let Some(app) = self.ivars().app.upgrade() {
            *self.ivars().katalog.borrow_mut() = app.katalog();
        }
        if gewechselt {
            // SAFETY: ohne Absender.
            unsafe { t.liste.deselectAll(None) };
        }
        *self.ivars().ansicht.borrow_mut() = Some(a.clone());
        if gewechselt || veraltet {
            self.zeilen_bauen();
        }
    }

    pub fn rollstand(&self) -> f64 {
        self.ivars().teile.get().map_or(0.0, |t| {
            let c = t.rollen.contentView();
            c.bounds().origin.y + c.contentInsets().top
        })
    }

    pub fn rollen_zu(&self, stand: f64) {
        if let Some(t) = self.ivars().teile.get() {
            rollen_auf(&t.rollen, stand);
        }
    }

    pub fn markierung_auffrischen(&self) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        if t.rollen.isHidden() {
            return;
        }
        let sichtbar = t.liste.rowsInRect(t.liste.visibleRect());
        let zeilen = NSMutableIndexSet::new();
        {
            let alle = self.ivars().zeilen.borrow();
            for z in sichtbar.location..sichtbar.location + sichtbar.length {
                if matches!(alle.get(z), Some(Zeile::Titel(_))) {
                    zeilen.addIndex(z);
                }
            }
        }
        t.liste
            .reloadDataForRowIndexes_columnIndexes(&zeilen, &NSIndexSet::indexSetWithIndex(0));
    }

    fn zeilen_bauen(&self) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        let katalog = self.ivars().katalog.borrow().clone();
        let je_reihe = (((self.ivars().breite.get() - 32.0) / TAFEL.0).floor() as usize).max(1);
        let mut z = Vec::new();
        match self.ivars().ansicht.borrow().as_ref() {
            Some(Ansicht::Album(id)) => {
                if let Some(a) = katalog.album_stelle(id) {
                    z.push(Zeile::AlbumKopf(a));
                    let titel = katalog.titel_von_album(id);
                    let scheibe = |i: u32| katalog.titel_an(i).scheibe.unwrap_or(1);
                    let mehrere = titel.iter().any(|&i| scheibe(i) != scheibe(titel[0]));
                    let mut letzte = None;
                    for i in titel {
                        if mehrere && letzte != Some(scheibe(i)) {
                            letzte = Some(scheibe(i));
                            z.push(Zeile::Ueberschrift(format!("CD {}", scheibe(i))));
                        }
                        z.push(Zeile::Titel(i));
                    }
                }
            }
            Some(Ansicht::Interpret(name)) => {
                if let Some(k) = katalog.interpret(name) {
                    z.push(Zeile::InterpretKopf(k.name.clone()));
                    if !k.alben.is_empty() {
                        z.push(Zeile::Ueberschrift("Alben".into()));
                        z.extend(k.alben.chunks(je_reihe).map(|r| Zeile::Kacheln(r.to_vec())));
                    }
                    if !k.titel.is_empty() {
                        z.push(Zeile::Ueberschrift("Titel".into()));
                        z.extend(k.titel.iter().map(|&i| Zeile::Titel(i)));
                    }
                }
            }
            Some(Ansicht::Mix(schluessel)) => {
                if let Some(app) = self.ivars().app.upgrade()
                    && let Some(m) = app
                        .mixe
                        .borrow()
                        .iter()
                        .find(|m| m.schluessel == *schluessel)
                {
                    z.push(Zeile::MixKopf(schluessel.clone()));
                    z.extend(
                        m.titel
                            .iter()
                            .filter_map(|t| katalog.stelle(&t.id))
                            .map(Zeile::Titel),
                    );
                }
            }
            Some(Ansicht::Suche) => {
                if let Some(app) = self.ivars().app.upgrade() {
                    let text = app.suchtext.borrow().clone();
                    let treffer = katalog.suchen(&text);
                    if !treffer.interpreten.is_empty() {
                        z.push(Zeile::Ueberschrift("Künstler".into()));
                        z.extend(treffer.interpreten.iter().take(HOECHSTENS_INTERPRETEN).map(
                            |&i| Zeile::Interpret(katalog.interpreten[i as usize].name.clone()),
                        ));
                    }
                    if !treffer.alben.is_empty() {
                        z.push(Zeile::Ueberschrift("Alben".into()));
                        z.extend(
                            treffer
                                .alben
                                .iter()
                                .take(HOECHSTENS_ALBEN)
                                .map(|&a| Zeile::Album(a)),
                        );
                    }
                    if !treffer.titel.is_empty() {
                        z.push(Zeile::Ueberschrift("Titel".into()));
                        z.extend(
                            treffer
                                .titel
                                .iter()
                                .take(HOECHSTENS_TITEL)
                                .map(|&i| Zeile::Titel(i)),
                        );
                        if treffer.titel.len() > HOECHSTENS_TITEL {
                            z.push(Zeile::Hinweis(
                                "Es gibt noch mehr Treffer. Tipp genauer, um sie zu finden.".into(),
                            ));
                        }
                    }
                    if z.is_empty() {
                        z.push(Zeile::Hinweis(format!(
                            "Nichts gefunden. Mit der Eingabetaste wird „{text}“ zum Wunsch."
                        )));
                    }
                }
            }
            _ => {}
        }
        *self.ivars().zeilen.borrow_mut() = z;
        t.liste.reloadData();
    }

    fn zeilenhoehe(&self, z: usize) -> f64 {
        let zeilen = self.ivars().zeilen.borrow();
        let schmal = self.ivars().breite.get() < 620.0;
        match zeilen.get(z) {
            Some(Zeile::AlbumKopf(_)) => {
                if schmal {
                    196.0
                } else {
                    252.0
                }
            }
            Some(Zeile::InterpretKopf(_)) => 148.0,
            Some(Zeile::MixKopf(_)) => {
                if schmal {
                    196.0
                } else {
                    252.0
                }
            }
            Some(Zeile::Ueberschrift(_)) => 34.0,
            Some(Zeile::Kacheln(_)) => TAFEL.1 + 8.0,
            Some(Zeile::Album(_)) => 44.0,
            Some(Zeile::Titel(_)) => {
                if matches!(
                    self.ivars().ansicht.borrow().as_ref(),
                    Some(Ansicht::Album(_))
                ) {
                    30.0
                } else {
                    40.0
                }
            }
            _ => 30.0,
        }
    }

    /// Titel ab der Zeile abspielen oder die Seite zur Zeile öffnen.
    fn oeffnen(&self, zeile: NSInteger, abspielen: bool) {
        let (Ok(z), Some(app)) = (usize::try_from(zeile), self.ivars().app.upgrade()) else {
            return;
        };
        let katalog = self.ivars().katalog.borrow().clone();
        let zeilen = self.ivars().zeilen.borrow();
        // Album und Mix laufen von der gewählten Zeile an weiter.
        let album = matches!(
            self.ivars().ansicht.borrow().as_ref(),
            Some(Ansicht::Album(_) | Ansicht::Mix(_))
        );
        match zeilen.get(z) {
            Some(Zeile::Titel(i)) if abspielen => {
                // Auf der Albumseite läuft das Album von hier an weiter.
                let ids: Vec<Kennung> = if album {
                    zeilen[z..]
                        .iter()
                        .filter_map(|r| match r {
                            Zeile::Titel(i) => Some(katalog.titel_an(*i).id.clone()),
                            _ => None,
                        })
                        .collect()
                } else {
                    vec![katalog.titel_an(*i).id.clone()]
                };
                drop(zeilen);
                if album {
                    app.spiele_reihe(&ids);
                } else {
                    app.spiele(&ids[0]);
                }
            }
            Some(Zeile::Album(a)) => {
                let id = katalog.album_an(*a).id.clone();
                drop(zeilen);
                app.zeigen(Ansicht::Album(id));
            }
            Some(Zeile::Interpret(n)) => {
                let n = n.clone();
                drop(zeilen);
                app.zeigen(Ansicht::Interpret(n));
            }
            _ => {}
        }
    }

    /// Wie Eingabetaste auf der Zeile (für den Selbsttest).
    pub fn zeile_oeffnen(&self, zeile: usize) {
        self.oeffnen(zeile as NSInteger, true);
    }

    /// Die erste Zeile mit einem Titel.
    pub fn erste_titelzeile(&self) -> Option<usize> {
        self.ivars()
            .zeilen
            .borrow()
            .iter()
            .position(|z| matches!(z, Zeile::Titel(_)))
    }

    /// Die gewählten Titel der Seite.
    pub fn gewaehlte(&self) -> Vec<Kennung> {
        let Some(t) = self.ivars().teile.get() else {
            return Vec::new();
        };
        if t.rollen.isHidden() {
            return Vec::new();
        }
        let katalog = self.ivars().katalog.borrow().clone();
        let zeilen = self.ivars().zeilen.borrow();
        let wahl = t.liste.selectedRowIndexes();
        zeilen
            .iter()
            .enumerate()
            .filter(|(z, _)| wahl.containsIndex(*z))
            .filter_map(|(_, r)| match r {
                Zeile::Titel(i) => Some(katalog.titel_an(*i).id.clone()),
                _ => None,
            })
            .collect()
    }

    fn menue_fuellen(&self, app: &Rc<App>, menue: &objc2_app_kit::NSMenu, zeile: NSInteger) {
        let (Ok(z), Some(t)) = (usize::try_from(zeile), self.ivars().teile.get()) else {
            return;
        };
        let katalog = self.ivars().katalog.borrow().clone();
        match self.ivars().zeilen.borrow().get(z) {
            Some(Zeile::Titel(_)) => {}
            Some(Zeile::Album(a)) => {
                app.albummenue(menue, &katalog.album_an(*a).id);
                return;
            }
            _ => return,
        }
        if !t.liste.isRowSelected(zeile) {
            t.liste
                .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(z), false);
        }
        app.titelmenue(menue, self.gewaehlte(), None);
    }

    fn ansicht_fuer(&self, t: &NSTableView, z: usize) -> Option<Retained<NSView>> {
        let mtm = MainThreadMarker::from(self);
        let app = self.ivars().app.upgrade()?;
        let katalog = self.ivars().katalog.borrow().clone();
        let zeilen = self.ivars().zeilen.borrow();
        let zelle = |kennung: &str| {
            // SAFETY: ohne Besitzer; die Kennung benennt nur unsere Zellen.
            unsafe { t.makeViewWithIdentifier_owner(&ns(kennung), None) }
                .and_then(|v| v.downcast::<Zelle>().ok())
                .unwrap_or_else(|| Zelle::neu(mtm, kennung))
        };
        let als_ansicht = |z: Retained<Zelle>| -> Retained<NSView> {
            Retained::into_super(Retained::into_super(z))
        };
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let halbfett = unsafe { NSFontWeightSemibold };
        Some(match zeilen.get(z)? {
            Zeile::AlbumKopf(a) => self.albumkopf(&app, &katalog, *a),
            Zeile::InterpretKopf(n) => self.interpretkopf(&app, &katalog, n),
            Zeile::MixKopf(s) => self.mixkopf(&app, &katalog, s),
            Zeile::Ueberschrift(u) => {
                let halter = Rahmen::neu(mtm);
                let feld = text(mtm, u, 15.0, halbfett, &NSColor::labelColor());
                halter.addSubview(&feld);
                halter.beim_ordnen(move |v| {
                    let g = v.bounds().size;
                    feld.setFrame(rect(4.0, g.height - 24.0, g.width - 8.0, 20.0));
                });
                Retained::into_super(halter)
            }
            Zeile::Hinweis(h) => {
                let z = zelle("hinweis");
                z.setzen(&Inhalt {
                    haupt: h,
                    ..Inhalt::default()
                });
                als_ansicht(z)
            }
            Zeile::Kacheln(alben) => {
                let halter = Rahmen::neu(mtm);
                let mit_kuenstler = false;
                for (n, &a) in alben.iter().enumerate() {
                    let tafel = Tafel::neu(mtm, self.ivars().app.clone());
                    tafel.zeigen(&app, katalog.album_an(a), mit_kuenstler);
                    tafel.setFrame(rect(n as f64 * TAFEL.0, 0.0, TAFEL.0, TAFEL.1));
                    halter.addSubview(&tafel);
                }
                Retained::into_super(halter)
            }
            Zeile::Interpret(n) => {
                let z = zelle("interpret");
                let zahl = katalog
                    .interpret(n)
                    .map(|k| anzahl(k.titel.len(), "Titel", "Titel"));
                z.setzen(&Inhalt {
                    haupt: n,
                    rechts: zahl.as_deref(),
                    zeichen: Some("music.mic"),
                    ..Inhalt::default()
                });
                als_ansicht(z)
            }
            Zeile::Album(a) => {
                let album = katalog.album_an(*a);
                let z = zelle("albumzeile");
                let unter = album_zeile(album);
                z.setzen(&Inhalt {
                    haupt: album_titel(album),
                    unter: Some(&unter),
                    cover: 36.0,
                    ..Inhalt::default()
                });
                app.cover_zeigen(z.cover(), Some(&album.id), &album.id, KLEIN);
                als_ansicht(z)
            }
            Zeile::Titel(i) => {
                let titel = katalog.titel_an(*i);
                let laeuft = app
                    .regie
                    .borrow()
                    .aktuell()
                    .is_some_and(|a| a.id == titel.id);
                let lang = (titel.dauer > 0.0).then(|| zeit(titel.dauer));
                let zeichen = laeuft.then_some("speaker.wave.2.fill");
                let ansicht = self.ivars().ansicht.borrow();
                let z = if let Some(Ansicht::Album(id)) = ansicht.as_ref() {
                    let z = zelle("albumtitel");
                    let nummer = titel.nummer.map(|n| n.to_string()).unwrap_or_default();
                    // Gäste und Sampler: Künstler nur nennen, wenn er abweicht.
                    let gast = katalog
                        .album(id)
                        .filter(|a| album_kuenstler(a) != kuenstlername(titel))
                        .map(|_| kuenstlername(titel));
                    let haupt = match gast {
                        Some(g) => format!("{}  —  {g}", titelname(titel)),
                        None => titelname(titel).to_owned(),
                    };
                    z.setzen(&Inhalt {
                        haupt: &haupt,
                        rechts: lang.as_deref(),
                        nummer: Some(&nummer),
                        zeichen,
                        betont: laeuft,
                        ..Inhalt::default()
                    });
                    z
                } else {
                    let z = zelle("titel");
                    let unter = match ansicht.as_ref() {
                        Some(Ansicht::Suche) => {
                            format!("{} · {}", kuenstlername(titel), titel.album)
                        }
                        _ => titel.album.clone(),
                    };
                    z.setzen(&Inhalt {
                        haupt: titelname(titel),
                        unter: Some(&unter),
                        rechts: lang.as_deref(),
                        zeichen,
                        cover: 32.0,
                        betont: laeuft,
                        ..Inhalt::default()
                    });
                    app.cover_zeigen(z.cover(), titel.album_id.as_ref(), &titel.id, KLEIN);
                    z
                };
                z.setAccessibilityLabel(
                    laeuft
                        .then(|| ns(&format!("{}, läuft", titelname(titel))))
                        .as_deref(),
                );
                als_ansicht(z)
            }
        })
    }

    fn albumkopf(&self, app: &Rc<App>, katalog: &Katalog, stelle: u32) -> Retained<NSView> {
        let mtm = MainThreadMarker::from(self);
        let album = katalog.album_an(stelle).clone();
        let titel = katalog.titel_von_album(&album.id);
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, fett) = unsafe { (NSFontWeightRegular, NSFontWeightBold) };
        let halter = Rahmen::neu(mtm);
        let cover = CoverBild::neu(mtm, 12.0);
        cover.setAccessibilityLabel(Some(&ns(&format!("Cover von {}", album_titel(&album)))));
        app.cover_zeigen(&cover, Some(&album.id), &album.id, GROSS);
        let name = absatz(mtm, album_titel(&album), 32.0, fett, &NSColor::labelColor());
        name.setMaximumNumberOfLines(2);
        name.setToolTip(Some(&ns(album_titel(&album))));
        let kuenstler = self.verweis(app, album_kuenstler(&album));
        let mut teile = Vec::new();
        teile.extend(album.jahr.map(|j| j.to_string()));
        teile.extend(album.genres.first().cloned());
        teile.extend((!album.zusatz.is_empty()).then(|| album.zusatz.clone()));
        teile.push(anzahl(titel.len(), "Titel", "Titel"));
        let gesamt = katalog.gesamtdauer(&titel);
        if gesamt > 0.0 {
            teile.push(dauer_lang(gesamt));
        }
        let angaben = text(
            mtm,
            &teile.join("  ·  "),
            13.0,
            normal,
            &NSColor::labelColor(),
        );
        let ids: Rc<[Kennung]> = katalog.kennungen(&titel).into();
        let knoepfe = self.spielknoepfe(app, ids);
        let grund = self.kopfflaeche(app, katalog, &titel);
        if let Some(f) = &grund {
            halter.addSubview(f);
        }
        halter.addSubview(&cover);
        halter.addSubview(&name);
        halter.addSubview(&kuenstler);
        halter.addSubview(&angaben);
        for k in &knoepfe {
            halter.addSubview(k);
        }
        halter.beim_ordnen(move |v| {
            let g = v.bounds().size;
            flaeche_ordnen(grund.as_deref(), g);
            let k = if g.width < 580.0 { 160.0 } else { 220.0 };
            cover.setFrame(rect(4.0, 12.0, k, k));
            let x = k + 24.0;
            let b = (g.width - x - 4.0).max(80.0);
            name.setPreferredMaxLayoutWidth(b);
            let h = hoehe(&name, b).min(78.0);
            // Unten bündig mit dem Cover.
            let mut y = 12.0 + k - 30.0;
            let mut links = x;
            for k in &knoepfe {
                let w = k.intrinsicContentSize().width + 8.0;
                k.setFrame(rect(links, y, w, 30.0));
                links += w + 8.0;
            }
            y -= 30.0;
            angaben.setFrame(rect(x, y, b, 17.0));
            y -= 24.0;
            kuenstler.setFrame(rect(
                x - 2.0,
                y,
                kuenstler.intrinsicContentSize().width.min(b),
                22.0,
            ));
            y -= h + 4.0;
            name.setFrame(rect(x, y.max(8.0), b, h));
        });
        Retained::into_super(halter)
    }

    /// Der Künstlername als anklickbarer Text.
    fn verweis(&self, app: &Rc<App>, name: &str) -> Retained<Knopf> {
        let mtm = MainThreadMarker::from(self);
        let (a, n) = (Rc::downgrade(app), name.to_owned());
        let k = knopf(mtm, name, move || {
            if let Some(app) = a.upgrade() {
                app.zeigen(Ansicht::Interpret(n.clone()));
            }
        });
        k.setBordered(false);
        k.setContentTintColor(Some(&NSColor::labelColor()));
        k.setFont(Some(&super::hilfen::schrift(16.0, unsafe {
            NSFontWeightSemibold
        })));
        k.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        k.setToolTip(Some(&ns(&format!("Alles von {name}"))));
        k
    }

    fn spielknoepfe(&self, app: &Rc<App>, ids: Rc<[Kennung]>) -> Vec<Retained<Knopf>> {
        let mtm = MainThreadMarker::from(self);
        let bauen = |titel: &str, bild: &str, tun: fn(&Rc<App>, &[Kennung])| {
            let (a, i) = (Rc::downgrade(app), ids.clone());
            let k = knopf(mtm, titel, move || {
                if let Some(app) = a.upgrade() {
                    tun(&app, &i);
                }
            });
            k.setImage(symbol(bild, 12.0, unsafe { NSFontWeightSemibold }).as_deref());
            k.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
            k.setControlSize(objc2_app_kit::NSControlSize::Large);
            k
        };
        vec![
            bauen("Abspielen", "play.fill", |a, i| a.spiele_reihe(i)),
            bauen("Zufällig", "shuffle", |a, i| a.zufaellig(i)),
            bauen(
                "Als Nächstes",
                "text.line.first.and.arrowtriangle.forward",
                |a, i| a.als_naechstes(i),
            ),
        ]
    }

    /// Die ruhige Fläche in der Farbe des ersten Titels.
    fn kopfflaeche(
        &self,
        app: &Rc<App>,
        katalog: &Katalog,
        titel: &[u32],
    ) -> Option<Retained<Farbflaeche>> {
        let erster = katalog.titel_an(*titel.first()?).clone();
        let f = app.farbe(&erster, None);
        Some(Farbflaeche::neu(MainThreadMarker::from(self), f, AUSLAUF))
    }

    /// Kopf eines Mixes: Titelbild, Name, Satz und die Spielknöpfe.
    fn mixkopf(&self, app: &Rc<App>, katalog: &Katalog, schluessel: &str) -> Retained<NSView> {
        let mtm = MainThreadMarker::from(self);
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, fett) = unsafe { (NSFontWeightRegular, NSFontWeightBold) };
        let halter = Rahmen::neu(mtm);
        let mixe = app.mixe.borrow().clone();
        let Some(m) = mixe.iter().find(|m| m.schluessel == schluessel) else {
            return Retained::into_super(halter);
        };
        let titel: Vec<u32> = m
            .titel
            .iter()
            .filter_map(|t| katalog.stelle(&t.id))
            .collect();
        let grund = katalog
            .stelle(&m.titelbild.id)
            .and_then(|i| self.kopfflaeche(app, katalog, &[i]));
        let cover = CoverBild::neu(mtm, 12.0);
        app.cover_zeigen(
            &cover,
            m.titelbild.album_id.as_ref(),
            &m.titelbild.id,
            GROSS,
        );
        let name = absatz(mtm, &m.name, 32.0, fett, &NSColor::labelColor());
        name.setMaximumNumberOfLines(2);
        let satz = text(mtm, &m.satz, 13.0, normal, &NSColor::labelColor());
        let mut teile = vec![anzahl(titel.len(), "Titel", "Titel")];
        let gesamt = katalog.gesamtdauer(&titel);
        if gesamt > 0.0 {
            teile.push(dauer_lang(gesamt));
        }
        let angaben = text(
            mtm,
            &teile.join("  ·  "),
            13.0,
            normal,
            &NSColor::labelColor(),
        );
        let ids: Rc<[Kennung]> = katalog.kennungen(&titel).into();
        let knoepfe = self.spielknoepfe(app, ids);
        if let Some(f) = &grund {
            halter.addSubview(f);
        }
        halter.addSubview(&cover);
        halter.addSubview(&name);
        halter.addSubview(&satz);
        halter.addSubview(&angaben);
        for k in &knoepfe {
            halter.addSubview(k);
        }
        halter.beim_ordnen(move |v| {
            let g = v.bounds().size;
            flaeche_ordnen(grund.as_deref(), g);
            let k = if g.width < 580.0 { 160.0 } else { 220.0 };
            cover.setFrame(rect(4.0, 12.0, k, k));
            let x = k + 24.0;
            let b = (g.width - x - 4.0).max(80.0);
            name.setPreferredMaxLayoutWidth(b);
            let h = hoehe(&name, b).min(78.0);
            let mut y = 12.0 + k - 30.0;
            let mut links = x;
            for k in &knoepfe {
                let w = k.intrinsicContentSize().width + 8.0;
                k.setFrame(rect(links, y, w, 30.0));
                links += w + 8.0;
            }
            y -= 30.0;
            angaben.setFrame(rect(x, y, b, 17.0));
            y -= 22.0;
            satz.setFrame(rect(x, y, b, 17.0));
            y -= h + 6.0;
            name.setFrame(rect(x, y.max(8.0), b, h));
        });
        Retained::into_super(halter)
    }

    fn interpretkopf(&self, app: &Rc<App>, katalog: &Katalog, name: &str) -> Retained<NSView> {
        let mtm = MainThreadMarker::from(self);
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, fett) = unsafe { (NSFontWeightRegular, NSFontWeightBold) };
        let halter = Rahmen::neu(mtm);
        let Some(k) = katalog.interpret(name) else {
            return Retained::into_super(halter);
        };
        let titel = text(mtm, &k.name, 34.0, fett, &NSColor::labelColor());
        titel.setToolTip(Some(&ns(&k.name)));
        let angaben = text(
            mtm,
            &format!(
                "{}  ·  {}  ·  {}",
                anzahl(k.alben.len(), "Album", "Alben"),
                anzahl(k.titel.len(), "Titel", "Titel"),
                dauer_lang(katalog.gesamtdauer(&k.titel))
            ),
            13.0,
            normal,
            &NSColor::secondaryLabelColor(),
        );
        let knoepfe = self.spielknoepfe(app, katalog.kennungen(&k.titel).into());
        let grund = self.kopfflaeche(app, katalog, &k.titel);
        if let Some(f) = &grund {
            halter.addSubview(f);
        }
        halter.addSubview(&titel);
        halter.addSubview(&angaben);
        for k in &knoepfe {
            halter.addSubview(k);
        }
        halter.beim_ordnen(move |v| {
            flaeche_ordnen(grund.as_deref(), v.bounds().size);
            let b = v.bounds().size.width - 8.0;
            titel.setFrame(rect(4.0, 14.0, b, 36.0));
            angaben.setFrame(rect(4.0, 52.0, b, 17.0));
            let mut x = 4.0;
            for k in &knoepfe {
                let w = k.intrinsicContentSize().width + 8.0;
                k.setFrame(rect(x, 80.0, w, 30.0));
                x += w + 8.0;
            }
        });
        Retained::into_super(halter)
    }
}

//! Mediathek: Titeltabelle (sortierbar, Spalten wählbar, auch für Playlists), Künstlerliste
//! und Albumraster. Alle drei zeigen nur, was sichtbar ist, und bleiben so auch bei sehr
//! vielen Titeln flüssig.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, OnceCell, RefCell};
use std::sync::Arc;

use djqwen_app::logik::katalog::{Katalog, albumname, kuenstlername, titelname};
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::text::{anzahl, zeit};
use djqwen_modell::{Kennung, Titel};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSCollectionView, NSCollectionViewDataSource, NSCollectionViewDelegate,
    NSCollectionViewFlowLayout, NSCollectionViewItem, NSColor, NSControlStateValueOn,
    NSControlTextEditingDelegate, NSEvent, NSFontWeightRegular,
    NSIndexPathNSCollectionViewAdditions, NSResponder, NSScrollView, NSTableCellView,
    NSTableColumn, NSTableColumnResizingOptions, NSTableView, NSTableViewColumnAutoresizingStyle,
    NSTableViewDataSource, NSTableViewDelegate, NSTableViewStyle, NSTextAlignment, NSTextField,
    NSView, NSViewController,
};
use objc2_foundation::{
    NSArray, NSEdgeInsets, NSIndexPath, NSIndexSet, NSInteger, NSMutableIndexSet, NSObject,
    NSObjectProtocol, NSPoint, NSRect, NSSize, NSSortDescriptor,
};

use super::app::{App, Schwach};
use super::bilder::KLEIN;
use super::hilfen::{Fueller, Tabelle, kontextmenue, ns, punkt, rect, text};
use super::zellen::{Inhalt, TAFEL, Tafel, Zelle};

/// Kennung, Kopfzeile, Breite, Mindestbreite, anfangs sichtbar.
const SPALTEN: [(&str, &str, f64, f64, bool); 13] = [
    ("titel", "Titel", 260.0, 150.0, true),
    ("kuenstler", "Künstler", 160.0, 90.0, true),
    ("album", "Album", 160.0, 80.0, true),
    ("nummer", "Nr.", 40.0, 36.0, false),
    ("jahr", "Jahr", 50.0, 44.0, false),
    ("genre", "Genre", 100.0, 60.0, false),
    ("dauer", "Länge", 52.0, 44.0, true),
    ("bpm", "BPM", 46.0, 40.0, true),
    ("tonart", "Tonart", 68.0, 56.0, true),
    ("format", "Format", 56.0, 44.0, false),
    ("gespielt", "Gespielt", 64.0, 56.0, false),
    ("favorit", "Favorit", 52.0, 44.0, false),
    ("quelle", "Quelle", 70.0, 56.0, true),
];
const KACHEL: &str = "album";

define_class!(
    /// Eine Albumkachel im Raster.
    #[unsafe(super(NSCollectionViewItem, NSViewController, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQAlbumKachel"]
    struct AlbumKachel;

    impl AlbumKachel {
        #[unsafe(method(loadView))]
        fn load_view(&self) {
            abfangen("loadView", || {
            let mtm = MainThreadMarker::from(self);
            let app = super::app::SELBST.with_borrow(Clone::clone);
            self.setView(&Tafel::neu(mtm, app));
        });
        }

        #[unsafe(method(setSelected:))]
        fn set_selected(&self, ja: bool) {
            abfangen("setSelected", || {
            // SAFETY: Weiterreichen an die Oberklasse.
            let () = unsafe { msg_send![super(self), setSelected: ja] };
            let v = self.view();
            v.setWantsLayer(true);
            if let Some(e) = v.layer() {
                e.setCornerRadius(14.0);
                let f = if ja {
                    NSColor::unemphasizedSelectedContentBackgroundColor()
                } else {
                    NSColor::clearColor()
                };
                e.setBackgroundColor(Some(&f.CGColor()));
            }
        });
        }
    }
);

pub struct RasterIvars {
    app: Schwach,
}

define_class!(
    /// Albumraster, bei dem die Eingabetaste das gewählte Album öffnet.
    #[unsafe(super(NSCollectionView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQRaster"]
    #[ivars = RasterIvars]
    struct Raster;

    impl Raster {
        #[unsafe(method(keyDown:))]
        fn taste(&self, e: &NSEvent) {
            abfangen("keyDown", || {
            if matches!(e.keyCode(), 36 | 76)
                && let Some(app) = self.ivars().app.upgrade()
                && let Some(pfad) = self.selectionIndexPaths().anyObject()
            {
                let katalog = app.katalog();
                if let Some(&a) = katalog.alben_sortiert.get(pfad.item() as usize) {
                    app.zeigen(Ansicht::Album(katalog.album_an(a).id.clone()));
                }
                return;
            }
            // SAFETY: Weiterreichen an NSCollectionView.
            unsafe { msg_send![super(self), keyDown: e] }
        });
        }
    }
);

struct Teile {
    titel_rollen: Retained<NSScrollView>,
    titel: Retained<Tabelle>,
    kuenstler_rollen: Retained<NSScrollView>,
    kuenstler: Retained<Tabelle>,
    alben_rollen: Retained<NSScrollView>,
    alben: Retained<Raster>,
    /// Hinweis bei einer leeren Playlist.
    leer: Retained<NSTextField>,
    _fueller: [Retained<Fueller>; 2],
}

pub struct MediathekIvars {
    app: Schwach,
    teile: OnceCell<Teile>,
    katalog: RefCell<Arc<Katalog>>,
    /// Die Titel der Tabelle als Stellen im Katalog.
    zeilen: RefCell<Vec<u32>>,
    ansicht: RefCell<Option<Ansicht>>,
    sortierung: RefCell<Option<(String, bool)>>,
    /// Die Zeilen passen nicht mehr zu Katalog oder Ansicht.
    veraltet: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQMediathek"]
    #[ivars = MediathekIvars]
    pub struct Mediathek;

    unsafe impl NSObjectProtocol for Mediathek {}

    unsafe impl NSTableViewDataSource for Mediathek {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn anzahl_(&self, t: &NSTableView) -> NSInteger {
            abfangen("numberOfRowsInTableView", || -> NSInteger {
            if self.ist_titelliste(t) {
                self.ivars().zeilen.borrow().len() as NSInteger
            } else {
                self.ivars().katalog.borrow().interpreten.len() as NSInteger
            }
        }).unwrap_or(0)
        }

        #[unsafe(method(tableView:sortDescriptorsDidChange:))]
        fn sortiert(&self, t: &NSTableView, _alt: &NSArray<NSSortDescriptor>) {
            abfangen("tableView", || {
            let erste = t
                .sortDescriptors()
                .firstObject()
                .and_then(|d| d.key().map(|k| (k.to_string(), d.ascending())));
            let auswahl = self.gewaehlte();
            *self.ivars().sortierung.borrow_mut() = erste;
            self.neu_berechnen();
            self.waehlen(&auswahl);
        });
        }
    }

    unsafe impl NSControlTextEditingDelegate for Mediathek {}

    unsafe impl NSTableViewDelegate for Mediathek {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn zelle(
            &self,
            t: &NSTableView,
            spalte: Option<&NSTableColumn>,
            zeile: NSInteger,
        ) -> Option<Retained<NSTableCellView>> {
            abfangen("tableView", || -> Option<Retained<NSTableCellView>> {
            self.zelle_(t, spalte, zeile)
        }).unwrap_or(None)
        }
    }

    unsafe impl NSCollectionViewDataSource for Mediathek {
        #[unsafe(method(collectionView:numberOfItemsInSection:))]
        fn alben_anzahl(&self, _c: &NSCollectionView, _a: NSInteger) -> NSInteger {
            abfangen("collectionView", || -> NSInteger {
            self.ivars().katalog.borrow().alben_sortiert.len() as NSInteger
        }).unwrap_or(0)
        }

        #[unsafe(method_id(collectionView:itemForRepresentedObjectAtIndexPath:))]
        fn kachel(
            &self,
            c: &NSCollectionView,
            pfad: &NSIndexPath,
        ) -> Retained<NSCollectionViewItem> {
            let kachel = c.makeItemWithIdentifier_forIndexPath(&ns(KACHEL), pfad);
            let katalog = self.ivars().katalog.borrow().clone();
            let tafel = kachel.view().downcast::<Tafel>();
            if let (Ok(tafel), Some(&a), Some(app)) = (
                tafel,
                katalog.alben_sortiert.get(pfad.item() as usize),
                self.ivars().app.upgrade(),
            ) {
                tafel.zeigen(&app, katalog.album_an(a), true);
            }
            kachel
        }
    }

    unsafe impl NSCollectionViewDelegate for Mediathek {}

    impl Mediathek {
        #[unsafe(method(titelDoppelt:))]
        fn titel_doppelt(&self, _s: Option<&AnyObject>) {
            abfangen("titelDoppelt", || {
            let Some(t) = self.ivars().teile.get() else { return };
            if let Some(id) = self.kennung_in(t.titel.clickedRow())
                && let Some(app) = self.ivars().app.upgrade()
            {
                app.spiele(&id);
            }
        });
        }

        #[unsafe(method(kuenstlerKlick:))]
        fn kuenstler_klick(&self, _s: Option<&AnyObject>) {
            abfangen("kuenstlerKlick", || {
            let Some(t) = self.ivars().teile.get() else { return };
            self.interpret_oeffnen(t.kuenstler.clickedRow());
        });
        }
    }
);

impl Mediathek {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(MediathekIvars {
            app,
            teile: OnceCell::new(),
            katalog: RefCell::default(),
            zeilen: RefCell::default(),
            ansicht: RefCell::default(),
            sortierung: RefCell::default(),
            veraltet: Cell::new(true),
        });
        // SAFETY: init von NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.aufbauen(mtm);
        this
    }

    fn aufbauen(&self, mtm: MainThreadMarker) {
        let ziel: &AnyObject = self;
        let rollen = |dokument: &NSView| {
            let r = NSScrollView::new(mtm);
            r.setDocumentView(Some(dokument));
            r.setHasVerticalScroller(true);
            r.setAutomaticallyAdjustsContentInsets(false);
            r.setHidden(true);
            r
        };
        let tabelle = |ansage: &str| {
            let t = Tabelle::neu(mtm);
            t.setStyle(NSTableViewStyle::Inset);
            t.setUsesAlternatingRowBackgroundColors(true);
            t.setRowHeight(28.0);
            t.setAccessibilityLabel(Some(&ns(ansage)));
            // SAFETY: Datenquelle und Delegierter leben so lange wie die Oberfläche.
            unsafe {
                t.setDataSource(Some(ProtocolObject::from_ref(self)));
                t.setDelegate(Some(ProtocolObject::from_ref(self)));
                t.setTarget(Some(ziel));
            }
            t
        };

        let titel = tabelle("Titel");
        titel.setAllowsMultipleSelection(true);
        for (kennung, name, breite, mindest, sichtbar) in SPALTEN {
            let s = NSTableColumn::initWithIdentifier(mtm.alloc(), &ns(kennung));
            s.setTitle(&ns(name));
            s.setWidth(breite);
            s.setMinWidth(mindest);
            s.setHidden(!sichtbar);
            s.setResizingMask(
                NSTableColumnResizingOptions::AutoresizingMask
                    | NSTableColumnResizingOptions::UserResizingMask,
            );
            s.setSortDescriptorPrototype(Some(&NSSortDescriptor::sortDescriptorWithKey_ascending(
                Some(&ns(kennung)),
                true,
            )));
            titel.addTableColumn(&s);
        }
        titel.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
        );
        let pruefbetrieb = self
            .ivars()
            .app
            .upgrade()
            .is_some_and(|a| a.optionen.pruefbetrieb());
        if !pruefbetrieb {
            // Sichtbare Spalten und ihre Breiten bleiben erhalten.
            titel.setAutosaveName(Some(&ns("DJQTitelspalten")));
            titel.setAutosaveTableColumns(true);
        }
        // SAFETY: Ziel gesetzt in `tabelle`.
        unsafe { titel.setDoubleAction(Some(sel!(titelDoppelt:))) };
        let app = self.ivars().app.clone();
        let t = objc2::rc::Weak::from_retained(&titel);
        titel.bei_eingabe(move || {
            let (Some(app), Some(t)) = (app.upgrade(), t.load()) else {
                return;
            };
            if let Some(ui) = app.ui() {
                let ids = ui.mediathek.gewaehlte();
                if ids.len() == 1 {
                    app.spiele(&ids[0]);
                } else if t.numberOfSelectedRows() > 1 {
                    app.spiele_reihe(&ids);
                }
            }
        });

        // Kontextmenü: gilt für die ganze Auswahl, wenn die angeklickte Zeile dazugehört.
        let app = self.ivars().app.clone();
        let t = objc2::rc::Weak::from_retained(&titel);
        let (menue, zeilenmenue) = kontextmenue(mtm, move |m| {
            let (Some(app), Some(t)) = (app.upgrade(), t.load()) else {
                return;
            };
            let Some(ui) = app.ui() else { return };
            let zeile = t.clickedRow();
            if zeile < 0 {
                return;
            }
            if !t.isRowSelected(zeile) {
                t.selectRowIndexes_byExtendingSelection(
                    &NSIndexSet::indexSetWithIndex(zeile as usize),
                    false,
                );
            }
            let playlist = match app.ansicht() {
                Ansicht::Playlist(p) => Some(p),
                _ => None,
            };
            app.titelmenue(m, ui.mediathek.gewaehlte(), playlist);
        });
        // SAFETY: ein gewöhnliches Kontextmenü.
        unsafe {
            titel.setMenu(Some(&menue));
        }

        // Kopfzeile: Spalten ein- und ausblenden.
        let t = objc2::rc::Weak::from_retained(&titel);
        let (kopfmenue, kopffueller) = kontextmenue(mtm, move |m| {
            let Some(t) = t.load() else { return };
            let mtm = MainThreadMarker::from(&*t);
            for spalte in t.tableColumns().iter() {
                if spalte.identifier().to_string() == "titel" {
                    continue;
                }
                let s = objc2::rc::Weak::from_retained(&spalte);
                let tabelle = objc2::rc::Weak::from_retained(&t);
                let p = punkt(mtm, m, &spalte.title().to_string(), move || {
                    if let (Some(s), Some(t)) = (s.load(), tabelle.load()) {
                        s.setHidden(!s.isHidden());
                        t.sizeToFit();
                    }
                });
                if !spalte.isHidden() {
                    p.setState(NSControlStateValueOn);
                }
            }
        });
        if let Some(kopf) = titel.headerView() {
            // SAFETY: ein gewöhnliches Kontextmenü.
            unsafe {
                kopf.setMenu(Some(&kopfmenue));
            }
        }

        let kuenstlerliste = tabelle("Künstler");
        kuenstlerliste.setRowHeight(34.0);
        kuenstlerliste.setHeaderView(None);
        let s = NSTableColumn::initWithIdentifier(mtm.alloc(), &ns("interpret"));
        kuenstlerliste.addTableColumn(&s);
        kuenstlerliste.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
        );
        // SAFETY: Ziel gesetzt in `tabelle`.
        unsafe { kuenstlerliste.setAction(Some(sel!(kuenstlerKlick:))) };
        let app = self.ivars().app.clone();
        let t = objc2::rc::Weak::from_retained(&kuenstlerliste);
        kuenstlerliste.bei_eingabe(move || {
            if let (Some(app), Some(t)) = (app.upgrade(), t.load())
                && let Some(ui) = app.ui()
            {
                ui.mediathek.interpret_oeffnen(t.selectedRow());
            }
        });

        let raster = NSCollectionViewFlowLayout::new(mtm);
        raster.setItemSize(NSSize::new(TAFEL.0, TAFEL.1));
        raster.setMinimumInteritemSpacing(12.0);
        raster.setMinimumLineSpacing(16.0);
        raster.setSectionInset(NSEdgeInsets {
            top: 16.0,
            left: 20.0,
            bottom: 20.0,
            right: 20.0,
        });
        let alben = Raster::alloc(mtm).set_ivars(RasterIvars {
            app: self.ivars().app.clone(),
        });
        // SAFETY: initWithFrame: ist der vorgesehene Initialisierer.
        let alben: Retained<Raster> =
            unsafe { msg_send![super(alben), initWithFrame: rect(0.0, 0.0, 400.0, 400.0)] };
        alben.setCollectionViewLayout(Some(&raster));
        alben.setSelectable(true);
        alben.setAccessibilityLabel(Some(&ns("Alben")));
        // SAFETY: die Klasse passt zur Kennung; Quelle und Delegierter leben mit der App.
        unsafe {
            alben.registerClass_forItemWithIdentifier(Some(AlbumKachel::class()), &ns(KACHEL));
            alben.setDataSource(Some(ProtocolObject::from_ref(self)));
            alben.setDelegate(Some(ProtocolObject::from_ref(self)));
        }

        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let leer = text(
            mtm,
            "Noch leer. Füge Titel über das Kontextmenü hinzu.",
            13.0,
            unsafe { NSFontWeightRegular },
            &NSColor::secondaryLabelColor(),
        );
        leer.setAlignment(NSTextAlignment::Center);
        leer.setHidden(true);

        let titel_rollen = rollen(&titel);
        titel_rollen.setHasHorizontalScroller(true);
        titel_rollen.setAutohidesScrollers(true);
        let _ = self.ivars().teile.set(Teile {
            titel_rollen,
            titel,
            kuenstler_rollen: rollen(&kuenstlerliste),
            kuenstler: kuenstlerliste,
            alben_rollen: rollen(&alben),
            alben,
            leer,
            _fueller: [zeilenmenue, kopffueller],
        });
    }

    pub fn ansichten(&self) -> [Retained<NSView>; 4] {
        let t = self.ivars().teile.get().expect("aufgebaut");
        [
            Retained::into_super(t.titel_rollen.clone()),
            Retained::into_super(t.kuenstler_rollen.clone()),
            Retained::into_super(t.alben_rollen.clone()),
            Retained::into_super(Retained::into_super(t.leer.clone())),
        ]
    }

    fn rollflaechen(&self) -> Option<[&NSScrollView; 3]> {
        let t = self.ivars().teile.get()?;
        Some([&t.titel_rollen, &t.kuenstler_rollen, &t.alben_rollen])
    }

    pub fn ordnen(&self, r: NSRect, oben: f64, unten: f64) {
        let (Some(t), Some(flaechen)) = (self.ivars().teile.get(), self.rollflaechen()) else {
            return;
        };
        for s in flaechen {
            let groesse_neu = s.frame() != r;
            if groesse_neu {
                s.setFrame(r);
            }
            let alt = s.contentInsets();
            if alt.top != oben || alt.bottom != unten {
                s.setContentInsets(NSEdgeInsets {
                    top: oben,
                    left: 0.0,
                    bottom: unten,
                    right: 0.0,
                });
                s.setScrollerInsets(NSEdgeInsets {
                    top: 0.0,
                    left: 0.0,
                    bottom: 0.0,
                    right: 0.0,
                });
                rollen_auf(s, 0.0);
            }
        }
        t.leer.setFrame(rect(
            r.origin.x + 20.0,
            r.origin.y + (r.size.height * 0.45).round(),
            r.size.width - 40.0,
            20.0,
        ));
        t.titel.sizeToFit();
        t.kuenstler.sizeLastColumnToFit();
        if let Some(l) = t.alben.collectionViewLayout() {
            l.invalidateLayout();
        }
    }

    /// Der Katalog hat sich geändert; gebaut wird erst beim nächsten Zeigen.
    pub fn bestand_neu(&self) {
        self.ivars().veraltet.set(true);
    }

    pub fn zeigen(&self, a: Option<&Ansicht>) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        let titel = matches!(a, Some(Ansicht::Titel | Ansicht::Playlist(_)));
        t.titel_rollen.setHidden(!titel);
        t.kuenstler_rollen.setHidden(a != Some(&Ansicht::Kuenstler));
        t.alben_rollen.setHidden(a != Some(&Ansicht::Alben));
        t.leer.setHidden(true);
        let Some(a) = a.filter(|a| {
            matches!(
                a,
                Ansicht::Titel | Ansicht::Playlist(_) | Ansicht::Alben | Ansicht::Kuenstler
            )
        }) else {
            return;
        };
        let gewechselt = self.ivars().ansicht.borrow().as_ref() != Some(a);
        let veraltet = self.ivars().veraltet.replace(false);
        if gewechselt {
            // Eine Playlist beginnt in ihrer eigenen Reihenfolge.
            if matches!(a, Ansicht::Playlist(_)) {
                *self.ivars().sortierung.borrow_mut() = None;
                t.titel.setSortDescriptors(&NSArray::new());
            }
            // SAFETY: ohne Absender.
            unsafe { t.titel.deselectAll(None) };
        }
        *self.ivars().ansicht.borrow_mut() = Some(a.clone());
        if veraltet && let Some(app) = self.ivars().app.upgrade() {
            *self.ivars().katalog.borrow_mut() = app.katalog();
        }
        if gewechselt || veraltet {
            self.neu_berechnen();
            t.kuenstler.reloadData();
            t.alben.reloadData();
        }
        t.leer
            .setHidden(!(titel && self.ivars().zeilen.borrow().is_empty()));
    }

    fn neu_berechnen(&self) {
        let ivars = self.ivars();
        let katalog = ivars.katalog.borrow().clone();
        let mut zeilen: Vec<u32> = match ivars.ansicht.borrow().as_ref() {
            Some(Ansicht::Playlist(id)) => katalog.titel_von_playlist(id),
            _ => (0..katalog.anzahl() as u32).collect(),
        };
        if let Some((spalte, auf)) = ivars.sortierung.borrow().as_ref() {
            katalog.sortieren(&mut zeilen, spalte, *auf);
        }
        *ivars.zeilen.borrow_mut() = zeilen;
        if let Some(t) = ivars.teile.get() {
            t.titel.reloadData();
        }
    }

    /// Nur die sichtbaren Zeilen neu füllen (Lautsprecher am laufenden Titel).
    pub fn markierung_auffrischen(&self) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        if t.titel_rollen.isHidden() {
            return;
        }
        let sichtbar = t.titel.rowsInRect(t.titel.visibleRect());
        if sichtbar.length == 0 {
            return;
        }
        let zeilen = NSMutableIndexSet::new();
        for z in sichtbar.location..sichtbar.location + sichtbar.length {
            zeilen.addIndex(z);
        }
        let spalten = NSIndexSet::indexSetWithIndexesInRange(objc2_foundation::NSRange::new(
            0,
            t.titel.numberOfColumns() as usize,
        ));
        t.titel
            .reloadDataForRowIndexes_columnIndexes(&zeilen, &spalten);
    }

    fn flaeche_von(&self, a: &Ansicht) -> Option<&NSScrollView> {
        let [titel, kuenstler, alben] = self.rollflaechen()?;
        match a {
            Ansicht::Titel | Ansicht::Playlist(_) => Some(titel),
            Ansicht::Kuenstler => Some(kuenstler),
            Ansicht::Alben => Some(alben),
            _ => None,
        }
    }

    pub fn rollstand(&self, a: &Ansicht) -> f64 {
        self.flaeche_von(a).map_or(0.0, |s| {
            let c = s.contentView();
            c.bounds().origin.y + c.contentInsets().top
        })
    }

    pub fn rollen_zu(&self, a: &Ansicht, stand: f64) {
        if let Some(s) = self.flaeche_von(a) {
            rollen_auf(s, stand);
        }
    }

    fn kennung_in(&self, zeile: NSInteger) -> Option<Kennung> {
        let z = usize::try_from(zeile).ok()?;
        let stelle = *self.ivars().zeilen.borrow().get(z)?;
        Some(self.ivars().katalog.borrow().titel_an(stelle).id.clone())
    }

    fn interpret_oeffnen(&self, zeile: NSInteger) {
        let katalog = self.ivars().katalog.borrow().clone();
        let name = usize::try_from(zeile)
            .ok()
            .and_then(|z| katalog.interpreten.get(z))
            .map(|i| i.name.clone());
        if let (Some(name), Some(app)) = (name, self.ivars().app.upgrade()) {
            app.zeigen(Ansicht::Interpret(name));
        }
    }

    /// Die gewählten Titel der sichtbaren Liste.
    pub fn gewaehlte(&self) -> Vec<Kennung> {
        let Some(t) = self.ivars().teile.get() else {
            return Vec::new();
        };
        if t.titel_rollen.isHidden() {
            return Vec::new();
        }
        let wahl = t.titel.selectedRowIndexes();
        let mut ids = Vec::new();
        let mut z = wahl.firstIndex();
        while z != objc2_foundation::NSNotFound as usize && ids.len() < 1000 {
            ids.extend(self.kennung_in(z as NSInteger));
            z = wahl.indexGreaterThanIndex(z);
        }
        ids
    }

    /// Titel wieder auswählen, ohne die Liste zu verschieben.
    pub fn waehlen(&self, ids: &[Kennung]) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        if ids.is_empty() || t.titel_rollen.isHidden() {
            return;
        }
        let katalog = self.ivars().katalog.borrow().clone();
        let stellen: std::collections::HashSet<u32> =
            ids.iter().filter_map(|i| katalog.stelle(i)).collect();
        let wahl = NSMutableIndexSet::new();
        for (z, s) in self.ivars().zeilen.borrow().iter().enumerate() {
            if stellen.contains(s) {
                wahl.addIndex(z);
            }
        }
        t.titel.selectRowIndexes_byExtendingSelection(&wahl, false);
    }

    fn zelle_(
        &self,
        t: &NSTableView,
        spalte: Option<&NSTableColumn>,
        zeile: NSInteger,
    ) -> Option<Retained<NSTableCellView>> {
        let zeile = usize::try_from(zeile).ok()?;
        let kennung = spalte?.identifier().to_string();
        let mtm = MainThreadMarker::from(self);
        // SAFETY: ohne Besitzer; die Kennung benennt nur unsere Zellen.
        let zelle = unsafe { t.makeViewWithIdentifier_owner(&ns(&kennung), None) }
            .and_then(|v| v.downcast::<Zelle>().ok())
            .unwrap_or_else(|| Zelle::neu(mtm, &kennung));
        let katalog = self.ivars().katalog.borrow().clone();
        let app = self.ivars().app.upgrade()?;
        if self.ist_titelliste(t) {
            let stelle = *self.ivars().zeilen.borrow().get(zeile)?;
            titelzelle(&app, &katalog, katalog.titel_an(stelle), &kennung, &zelle);
        } else {
            let i = katalog.interpreten.get(zeile)?;
            let rechts = format!(
                "{}  ·  {}",
                anzahl(i.alben.len(), "Album", "Alben"),
                anzahl(i.titel.len(), "Titel", "Titel")
            );
            zelle.setzen(&Inhalt {
                haupt: &i.name,
                rechts: Some(&rechts),
                zeichen: Some("music.mic"),
                ..Inhalt::default()
            });
        }
        Some(Retained::into_super(zelle))
    }

    fn ist_titelliste(&self, t: &NSTableView) -> bool {
        self.ivars()
            .teile
            .get()
            .is_none_or(|teile| std::ptr::addr_eq(&*teile.titel, t))
    }

    pub fn titeltabelle(&self) -> Retained<NSTableView> {
        Retained::into_super(self.ivars().teile.get().expect("aufgebaut").titel.clone())
    }

    /// Die Titel in der angezeigten Reihenfolge.
    pub fn zeilen(&self) -> Vec<Kennung> {
        let katalog = self.ivars().katalog.borrow().clone();
        katalog.kennungen(&self.ivars().zeilen.borrow())
    }
}

/// An diese Stelle rollen; der Versatz schließt Symbolleiste und Spaltenkopf ein.
pub fn rollen_auf(s: &NSScrollView, stand: f64) {
    s.layoutSubtreeIfNeeded();
    let ausschnitt = s.contentView();
    let oben = ausschnitt.contentInsets().top;
    let hoehe = s.documentView().map_or(0.0, |d| d.frame().size.height);
    let grenze = (hoehe + oben + ausschnitt.contentInsets().bottom
        - ausschnitt.bounds().size.height)
        .max(0.0);
    ausschnitt.scrollToPoint(NSPoint::new(0.0, stand.clamp(0.0, grenze) - oben));
    s.reflectScrolledClipView(&ausschnitt);
}

fn titelzelle(app: &std::rc::Rc<App>, katalog: &Katalog, t: &Titel, spalte: &str, zelle: &Zelle) {
    let strich = |o: Option<String>| o.unwrap_or_else(|| "–".into());
    let laeuft = app.regie.borrow().aktuell().is_some_and(|a| a.id == t.id);
    let wert = match spalte {
        "titel" => {
            zelle.setzen(&Inhalt {
                haupt: titelname(t),
                zeichen: laeuft.then_some("speaker.wave.2.fill"),
                cover: 22.0,
                betont: laeuft,
                ..Inhalt::default()
            });
            app.cover_zeigen(zelle.cover(), t.album_id.as_ref(), &t.id, KLEIN);
            // SAFETY: die Zelle ist ein NSTableCellView.
            zelle.setAccessibilityLabel(
                laeuft
                    .then(|| ns(&format!("{}, läuft", titelname(t))))
                    .as_deref(),
            );
            return;
        }
        "kuenstler" => kuenstlername(t).to_owned(),
        "album" => albumname(t).to_owned(),
        "nummer" => strich(t.nummer.map(|n| n.to_string())),
        "jahr" => strich(t.jahr.map(|j| j.to_string())),
        "genre" => strich(t.genres.first().cloned()),
        "dauer" => strich((t.dauer > 0.0).then(|| zeit(t.dauer))),
        "bpm" => strich(katalog.bpm(t).map(|b| format!("{b:.0}"))),
        "tonart" => strich(katalog.tonart(t).map(|k| k.name().to_owned())),
        "format" => t.format.to_uppercase(),
        "gespielt" => t.gespielt.to_string(),
        "favorit" => {
            zelle.setzen(&Inhalt {
                zeichen: t.favorit.then_some("star.fill"),
                ..Inhalt::default()
            });
            // SAFETY: die Zelle ist ein NSTableCellView.
            zelle.setAccessibilityLabel(Some(&ns(if t.favorit {
                "Favorit"
            } else {
                "kein Favorit"
            })));
            return;
        }
        _ => strich(t.quelle().map(|q| q.name().to_owned())),
    };
    zelle.setzen(&Inhalt {
        haupt: &wert,
        ..Inhalt::default()
    });
}

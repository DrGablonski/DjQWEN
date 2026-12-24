//! Inspektor rechts: „Als Nächstes“ (ziehbar, mit Kontextmenü) samt DJ-Reglern, oder der
//! Songtext zum laufenden Titel.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, OnceCell};

use djqwen_app::logik::katalog::{kuenstlername, titelname};
use djqwen_app::logik::navigation::Ansicht;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSBox, NSBoxType, NSColor, NSControlTextEditingDelegate, NSDragOperation,
    NSDraggingInfo, NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold,
    NSPasteboardItem, NSPasteboardType, NSPasteboardWriting, NSScrollView, NSSegmentSwitchTracking,
    NSSegmentedControl, NSSlider, NSTableCellView, NSTableColumn, NSTableView,
    NSTableViewDataSource, NSTableViewDelegate, NSTableViewDropOperation, NSTableViewStyle,
    NSTextField, NSUserInterfaceItemIdentification, NSView,
};
use objc2_foundation::{NSArray, NSIndexSet, NSInteger, NSObject, NSObjectProtocol};

use super::app::{App, Schwach};
use super::bilder::{CoverBild, KLEIN};
use super::hilfen::{Fueller, Rahmen, kontextmenue, nebentext, ns, punkt, rect, strich, text};
use super::liedtext::Liedansicht;

const ZEILE: f64 = 58.0;
/// Eigener Ablagetyp für das Umsortieren innerhalb der Liste.
const ZIEHTYP: &str = "com.gho.djqwen.vorschau.zeile";

struct Regler {
    name: Retained<NSTextField>,
    regler: Retained<NSSlider>,
    wenig: Retained<NSTextField>,
    viel: Retained<NSTextField>,
}

struct Teile {
    ansicht: Retained<Rahmen>,
    wahl: Retained<NSSegmentedControl>,
    rollen: Retained<NSScrollView>,
    tabelle: Retained<NSTableView>,
    leer: Retained<NSTextField>,
    linie: Retained<NSBox>,
    dj: Retained<NSTextField>,
    regler: Vec<Regler>,
    lied: Liedansicht,
    _menue: Retained<Fueller>,
}

pub struct InspektorIvars {
    /// Eintragsnummern der angezeigten Zeilen.
    nummern: std::cell::RefCell<Vec<u64>>,
    app: Schwach,
    teile: OnceCell<Teile>,
    songtext: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQInspektor"]
    #[ivars = InspektorIvars]
    pub struct Inspektor;

    unsafe impl NSObjectProtocol for Inspektor {}

    unsafe impl NSTableViewDataSource for Inspektor {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn anzahl(&self, _t: &NSTableView) -> NSInteger {
            abfangen("numberOfRowsInTableView", || -> NSInteger {
            self.ivars()
                .app
                .upgrade()
                .map_or(0, |a| a.regie.borrow().kommend().len() as NSInteger)
        }).unwrap_or(0)
        }

        #[unsafe(method_id(tableView:pasteboardWriterForRow:))]
        fn ziehen(
            &self,
            _t: &NSTableView,
            zeile: NSInteger,
        ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            abfangen("tableView", || -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            let nummer = usize::try_from(zeile)
                .ok()
                .and_then(|z| self.ivars().nummern.borrow().get(z).copied())?;
            let ablage = NSPasteboardItem::new();
            ablage.setString_forType(&ns(&nummer.to_string()), &ns(ZIEHTYP));
            Some(ProtocolObject::from_retained(ablage))
        }).unwrap_or(None)
        }

        #[unsafe(method(tableView:validateDrop:proposedRow:proposedDropOperation:))]
        fn pruefen(
            &self,
            _t: &NSTableView,
            _info: &ProtocolObject<dyn NSDraggingInfo>,
            _zeile: NSInteger,
            art: NSTableViewDropOperation,
        ) -> NSDragOperation {
            if art == NSTableViewDropOperation::Above {
                NSDragOperation::Move
            } else {
                NSDragOperation::None
            }
        }

        #[unsafe(method(tableView:acceptDrop:row:dropOperation:))]
        fn ablegen(
            &self,
            _t: &NSTableView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            nach: NSInteger,
            _art: NSTableViewDropOperation,
        ) -> bool {
            abfangen("tableView", || -> bool {
            self.ablegen_(info, nach)
        }).unwrap_or(false)
        }
    }

    unsafe impl NSControlTextEditingDelegate for Inspektor {}

    unsafe impl NSTableViewDelegate for Inspektor {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn zelle(
            &self,
            _t: &NSTableView,
            _spalte: Option<&NSTableColumn>,
            zeile: NSInteger,
        ) -> Option<Retained<NSTableCellView>> {
            abfangen("tableView", || -> Option<Retained<NSTableCellView>> {
            usize::try_from(zeile)
                .ok()
                .and_then(|z| self.zelle_bauen(z))
        }).unwrap_or(None)
        }
    }

    impl Inspektor {
        /// Ein Klick spielt (Ziehen löst ihn nicht aus).
        #[unsafe(method(doppelklick:))]
        fn doppelklick(&self, _s: Option<&AnyObject>) {
            abfangen("doppelklick", || {
            self.auf_zeile(|app, i| {
                let id = app.regie.borrow().kommend().get(i).map(|e| e.titel.id.clone());
                if let Some(id) = id {
                    app.spiele(&id);
                }
            });
        });
        }

        #[unsafe(method(seiteGewaehlt:))]
        fn seite_gewaehlt(&self, s: &NSSegmentedControl) {
            abfangen("seiteGewaehlt", || {
            self.seite_waehlen(s.selectedSegment() == 1);
            if let Some(app) = self.ivars().app.upgrade() {
                app.darstellen();
            }
        });
        }

        #[unsafe(method(reglerGeaendert:))]
        fn regler_geaendert(&self, r: &NSSlider) {
            abfangen("reglerGeaendert", || {
            let Some(app) = self.ivars().app.upgrade() else {
                return;
            };
            let wert = r.doubleValue();
            let welcher = r.tag();
            app.vorgaben_aendern(|v| match welcher {
                0 => v.energie = wert,
                1 => v.neugier = wert,
                _ => v.gerede = wert,
            });
        });
        }
    }
);

impl Inspektor {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(InspektorIvars {
            app,
            teile: OnceCell::new(),
            songtext: Cell::new(false),
            nummern: Default::default(),
        });
        // SAFETY: init von NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.aufbauen(mtm);
        this
    }

    fn ablegen_(&self, info: &ProtocolObject<dyn NSDraggingInfo>, nach: NSInteger) -> bool {
        let von = info
            .draggingPasteboard()
            .stringForType(&ns(ZIEHTYP))
            .and_then(|s| s.to_string().parse::<u64>().ok());
        let (Some(von), Ok(nach), Some(app)) =
            (von, usize::try_from(nach), self.ivars().app.upgrade())
        else {
            return false;
        };
        app.liste_aendern("Umsortieren", |s| {
            s.stelle(von).is_some_and(|von| s.verschieben(von, nach))
        })
    }

    fn aufbauen(&self, mtm: MainThreadMarker) {
        let ziel: &AnyObject = self;
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, mittel, halb) = unsafe {
            (
                NSFontWeightRegular,
                NSFontWeightMedium,
                NSFontWeightSemibold,
            )
        };
        let haupt = NSColor::labelColor();

        let ansicht = Rahmen::neu(mtm);
        let namen = NSArray::from_retained_slice(&[ns("Als Nächstes"), ns("Songtext")]);
        // SAFETY: Ziel und Aktion passen zusammen.
        let wahl = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &namen,
                NSSegmentSwitchTracking::SelectOne,
                Some(ziel),
                Some(sel!(seiteGewaehlt:)),
                mtm,
            )
        };
        wahl.setSelectedSegment(0);
        wahl.setAccessibilityLabel(Some(&ns("Ansicht rechts")));
        let tabelle = NSTableView::new(mtm);
        let spalte = NSTableColumn::initWithIdentifier(mtm.alloc(), &ns("song"));
        tabelle.addTableColumn(&spalte);
        tabelle.setHeaderView(None);
        tabelle.setRowHeight(ZEILE);
        tabelle.setStyle(NSTableViewStyle::Inset);
        tabelle.setBackgroundColor(&NSColor::clearColor());
        tabelle.setColumnAutoresizingStyle(
            objc2_app_kit::NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle,
        );
        tabelle.setAccessibilityLabel(Some(&ns("Als Nächstes")));
        let typ: Retained<NSPasteboardType> = ns(ZIEHTYP);
        tabelle.registerForDraggedTypes(&NSArray::from_retained_slice(&[typ]));
        tabelle.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);
        // SAFETY: Datenquelle und Delegierter leben so lange wie die Oberfläche.
        unsafe {
            tabelle.setDataSource(Some(ProtocolObject::from_ref(self)));
            tabelle.setDelegate(Some(ProtocolObject::from_ref(self)));
            tabelle.setTarget(Some(ziel));
            tabelle.setAction(Some(sel!(doppelklick:)));
        }
        let app = self.ivars().app.clone();
        let (menue, fueller) = kontextmenue(mtm, move |m| {
            if let Some(app) = app.upgrade()
                && let Some(ui) = app.ui()
            {
                ui.inspektor.menue_fuellen(&app, m);
            }
        });
        // SAFETY: ein gewöhnliches Kontextmenü.
        unsafe {
            tabelle.setMenu(Some(&menue));
        }

        let rollen = NSScrollView::new(mtm);
        rollen.setDocumentView(Some(&tabelle));
        rollen.setHasVerticalScroller(true);
        rollen.setDrawsBackground(false);
        rollen.setAutomaticallyAdjustsContentInsets(false);
        let leer = nebentext(mtm, "Die Liste ist leer.", 12.0, normal);
        leer.setAlignment(objc2_app_kit::NSTextAlignment::Center);

        let linie = NSBox::new(mtm);
        linie.setBoxType(NSBoxType::Separator);
        let dj = text(mtm, "DJ", 13.0, halb, &haupt);
        let regler = [
            ("Energie", "ruhig", "wild"),
            ("Vertraut bis Neu", "vertraut", "neu"),
            ("Gerede", "still", "gesprächig"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, wenig, viel))| {
            // SAFETY: Ziel und Aktion passen zusammen.
            let r = unsafe {
                NSSlider::sliderWithValue_minValue_maxValue_target_action(
                    0.5,
                    0.0,
                    1.0,
                    Some(ziel),
                    Some(sel!(reglerGeaendert:)),
                    mtm,
                )
            };
            r.setTag(i as NSInteger);
            r.setAccessibilityLabel(Some(&ns(name)));
            let viel = nebentext(mtm, viel, 11.0, normal);
            viel.setAlignment(objc2_app_kit::NSTextAlignment::Right);
            Regler {
                name: text(mtm, name, 11.0, mittel, &haupt),
                regler: r,
                wenig: nebentext(mtm, wenig, 11.0, normal),
                viel,
            }
        })
        .collect::<Vec<_>>();
        let lied = Liedansicht::neu(mtm, self.ivars().app.clone(), false);
        lied.rollen.setHidden(true);

        for v in [
            &**wahl as &NSView,
            &rollen,
            &leer,
            &linie,
            &dj,
            &lied.rollen,
        ] {
            ansicht.addSubview(v);
        }
        for r in &regler {
            ansicht.addSubview(&r.name);
            ansicht.addSubview(&r.regler);
            ansicht.addSubview(&r.wenig);
            ansicht.addSubview(&r.viel);
        }
        let schwach = self.ivars().app.clone();
        ansicht.beim_ordnen(move |_| {
            if let Some(app) = schwach.upgrade()
                && let Some(ui) = app.ui()
            {
                ui.inspektor.ordnen();
            }
        });
        let _ = self.ivars().teile.set(Teile {
            ansicht,
            wahl,
            rollen,
            tabelle,
            leer,
            linie,
            dj,
            regler,
            lied,
            _menue: fueller,
        });
    }

    pub fn ansicht(&self) -> Retained<Rahmen> {
        self.ivars().teile.get().expect("aufgebaut").ansicht.clone()
    }

    pub fn zeigt_songtext(&self) -> bool {
        self.ivars().songtext.get()
    }

    pub fn seite_waehlen(&self, songtext: bool) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        self.ivars().songtext.set(songtext);
        t.wahl.setSelectedSegment(NSInteger::from(songtext));
        t.lied.rollen.setHidden(!songtext);
        t.lied.vergessen();
        t.rollen.setHidden(songtext);
        t.linie.setHidden(songtext);
        t.dj.setHidden(songtext);
        for r in &t.regler {
            for v in [&**r.name as &NSView, &r.regler, &r.wenig, &r.viel] {
                v.setHidden(songtext);
            }
        }
        self.leer_pruefen();
    }

    /// Den Songtext auf die Abspielposition bringen.
    pub fn liedstand(&self, position: f64) {
        let (Some(t), Some(app)) = (self.ivars().teile.get(), self.ivars().app.upgrade()) else {
            return;
        };
        t.lied.stand(&app, position);
    }

    pub fn liedansicht(&self) -> &Liedansicht {
        &self.ivars().teile.get().expect("aufgebaut").lied
    }

    fn ordnen(&self) {
        let Some(t) = self.ivars().teile.get() else {
            return;
        };
        let b = t.ansicht.bounds().size;
        let oben = t.ansicht.safeAreaInsets().top + 6.0;
        let innen = b.width - 32.0;
        let je = 58.0;
        let dj_hoehe = 40.0 + je * t.regler.len() as f64 + 6.0;
        let dj_oben = b.height - dj_hoehe;
        let breit = t.wahl.intrinsicContentSize().width.min(innen);
        t.wahl
            .setFrame(rect(((b.width - breit) / 2.0).round(), oben, breit, 24.0));
        let liste_ab = oben + 32.0;
        t.rollen
            .setFrame(rect(0.0, liste_ab, b.width, dj_oben - liste_ab));
        t.leer.setFrame(rect(16.0, liste_ab + 24.0, innen, 16.0));
        t.lied
            .ordnen(rect(0.0, liste_ab, b.width, b.height - liste_ab));
        t.tabelle.sizeLastColumnToFit();
        t.linie.setFrame(rect(16.0, dj_oben, innen, 1.0));
        t.dj.setFrame(rect(16.0, dj_oben + 12.0, innen, 17.0));
        for (i, r) in t.regler.iter().enumerate() {
            let y = dj_oben + 36.0 + je * i as f64;
            r.name.setFrame(rect(16.0, y, innen, 14.0));
            r.regler.setFrame(rect(14.0, y + 17.0, innen + 4.0, 18.0));
            r.wenig.setFrame(rect(16.0, y + 37.0, innen / 2.0, 14.0));
            r.viel
                .setFrame(rect(16.0 + innen / 2.0, y + 37.0, innen / 2.0, 14.0));
        }
    }

    pub fn tabelle(&self) -> Retained<NSTableView> {
        self.ivars().teile.get().expect("aufgebaut").tabelle.clone()
    }

    fn leer_pruefen(&self) {
        if let (Some(t), Some(app)) = (self.ivars().teile.get(), self.ivars().app.upgrade()) {
            let leer = app.regie.borrow().kommend().is_empty();
            t.leer.setHidden(!leer || self.ivars().songtext.get());
        }
    }

    /// Liste und Regler auf den Stand bringen.
    pub fn neu_laden(&self) {
        let (Some(t), Some(app)) = (self.ivars().teile.get(), self.ivars().app.upgrade()) else {
            return;
        };
        // Die Auswahl bleibt am Eintrag, nicht an der Zeile.
        let gewaehlt = usize::try_from(t.tabelle.selectedRow())
            .ok()
            .and_then(|z| self.ivars().nummern.borrow().get(z).copied());
        *self.ivars().nummern.borrow_mut() = app
            .regie
            .borrow()
            .kommend()
            .iter()
            .map(|e| e.nummer)
            .collect();
        t.tabelle.reloadData();
        if let Some(n) = gewaehlt {
            match self.ivars().nummern.borrow().iter().position(|x| *x == n) {
                Some(z) => t.tabelle.selectRowIndexes_byExtendingSelection(
                    &NSIndexSet::indexSetWithIndex(z),
                    false,
                ),
                // SAFETY: ohne Absender.
                None => unsafe { t.tabelle.deselectAll(None) },
            }
        }
        self.leer_pruefen();
        let v = app.vorgaben.borrow();
        for (r, wert) in t.regler.iter().zip([v.energie, v.neugier, v.gerede]) {
            if (r.regler.doubleValue() - wert).abs() > 0.001 {
                r.regler.setDoubleValue(wert);
            }
        }
    }

    /// Ist die Liste gerade fokussiert und eine Zeile gewählt?
    pub fn auswahl_im_fokus(&self) -> bool {
        self.ivars().teile.get().is_some_and(|t| {
            t.tabelle.selectedRow() >= 0
                && t.tabelle
                    .window()
                    .and_then(|w| w.firstResponder())
                    .is_some_and(|r| std::ptr::addr_eq(&*r, &*t.tabelle))
        })
    }

    /// Die angeklickte, sonst die gewählte Zeile.
    fn zeile(&self) -> Option<usize> {
        let t = self.ivars().teile.get()?;
        let zeile = if t.tabelle.clickedRow() >= 0 {
            t.tabelle.clickedRow()
        } else {
            t.tabelle.selectedRow()
        };
        usize::try_from(zeile).ok()
    }

    pub fn auf_zeile(&self, f: impl FnOnce(&std::rc::Rc<App>, usize)) {
        if let (Some(i), Some(app)) = (self.zeile(), self.ivars().app.upgrade()) {
            f(&app, i);
        }
    }

    fn menue_fuellen(&self, app: &std::rc::Rc<App>, menue: &objc2_app_kit::NSMenu) {
        let (Some(t), Some(i)) = (self.ivars().teile.get(), self.zeile()) else {
            return;
        };
        let Some((id, nummer)) = app
            .regie
            .borrow()
            .kommend()
            .get(i)
            .map(|e| (e.titel.id.clone(), e.nummer))
        else {
            return;
        };
        t.tabelle
            .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(i), false);
        let katalog = app.katalog();
        let Some(titel) = katalog.titel(&id).cloned() else {
            return;
        };
        let mtm = app.mtm;
        let a = std::rc::Rc::downgrade(app);
        let eintrag = |name: &str, tun: super::kontext::Tat| {
            let a = a.clone();
            punkt(mtm, menue, name, move || {
                if let Some(app) = a.upgrade() {
                    tun(&app);
                }
            })
        };
        let k = id.clone();
        eintrag("Jetzt spielen", Box::new(move |a| a.spiele(&k)));
        eintrag(
            "Als Nächstes spielen",
            Box::new(move |a| {
                a.liste_aendern("Als Nächstes spielen", |s| {
                    s.stelle(nummer).is_some_and(|i| s.verschieben(i, 0))
                });
            }),
        );
        eintrag(
            "Aus der Liste entfernen",
            Box::new(move |a| {
                a.liste_aendern("Entfernen", |s| {
                    s.stelle(nummer).is_some_and(|i| s.entfernen(i))
                });
            }),
        );
        strich(mtm, menue);
        if let Some(album) = titel
            .album_id
            .clone()
            .filter(|i| katalog.album(i).is_some())
        {
            eintrag(
                "Zum Album",
                Box::new(move |a| a.zeigen(Ansicht::Album(album.clone()))),
            );
        }
        let name = kuenstlername(&titel).to_owned();
        eintrag(
            "Zum Künstler",
            Box::new(move |a| a.zeigen(Ansicht::Interpret(name.clone()))),
        );
        let favorit = titel.favorit;
        let k = id.clone();
        let p = eintrag("Favorit", Box::new(move |a| a.favorit_setzen(&k, !favorit)));
        if favorit {
            p.setState(objc2_app_kit::NSControlStateValueOn);
        }
        eintrag("Infos", Box::new(move |a| a.infos_zeigen(&id)));
    }

    fn zelle_bauen(&self, zeile: usize) -> Option<Retained<NSTableCellView>> {
        let mtm = MainThreadMarker::from(self);
        let app = self.ivars().app.upgrade()?;
        let (titel, grund) = {
            let r = app.regie.borrow();
            let e = r.kommend().get(zeile)?;
            (r.katalog().titel(&e.titel.id)?.clone(), e.grund.clone())
        };
        // SAFETY: Schriftgewichte sind Systemkonstanten.
        let (normal, mittel) = unsafe { (NSFontWeightRegular, NSFontWeightMedium) };
        let zelle = NSTableCellView::new(mtm);
        zelle.setIdentifier(Some(&ns("eintrag")));
        let inhalt = Rahmen::neu(mtm);
        let bild = CoverBild::neu(mtm, 6.0);
        bild.setAccessibilityElement(false);
        app.cover_zeigen(&bild, titel.album_id.as_ref(), &titel.id, KLEIN);
        let name = text(mtm, titelname(&titel), 13.0, mittel, &NSColor::labelColor());
        let kuenstler = nebentext(mtm, kuenstlername(&titel), 11.0, normal);
        let warum = nebentext(mtm, &grund, 11.0, normal);
        inhalt.addSubview(&bild);
        inhalt.addSubview(&name);
        inhalt.addSubview(&kuenstler);
        inhalt.addSubview(&warum);
        for v in [&name, &kuenstler, &warum] {
            v.setToolTip(Some(&v.stringValue()));
        }
        inhalt.beim_ordnen(move |v| {
            let b = v.bounds().size.width;
            bild.setFrame(rect(0.0, 10.0, 38.0, 38.0));
            name.setFrame(rect(46.0, 5.0, b - 46.0, 17.0));
            kuenstler.setFrame(rect(46.0, 23.0, b - 46.0, 14.0));
            warum.setFrame(rect(46.0, 38.0, b - 46.0, 15.0));
        });
        inhalt.setAutoresizingMask(
            objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable
                | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        inhalt.setFrame(zelle.bounds());
        zelle.addSubview(&inhalt);
        zelle.setAccessibilityLabel(Some(&ns(&format!(
            "{}, {}. {}",
            titelname(&titel),
            kuenstlername(&titel),
            grund
        ))));
        Some(zelle)
    }
}

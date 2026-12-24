//! Die Seitenleiste als native Quellenliste mit höchstens zwei Ebenen.

use djqwen_app::logik::protokoll::abfangen;
use std::cell::{Cell, OnceCell, RefCell};

use djqwen_app::logik::katalog::Katalog;
use djqwen_app::logik::navigation::Ansicht;
use djqwen_modell::Kennung;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAccessibility, NSControlTextEditingDelegate, NSImage, NSImageView, NSLayoutConstraint,
    NSMenu, NSOutlineView, NSOutlineViewDataSource, NSOutlineViewDelegate, NSScrollView,
    NSTableCellView, NSTableColumn, NSTableViewStyle, NSTextField,
};
use objc2_foundation::{
    NSArray, NSIndexSet, NSInteger, NSNotification, NSObject, NSObjectProtocol, NSString,
};

use super::app::{App, Schwach};
use super::hilfen::{Fueller, kontextmenue, ns, punkt, strich};
use super::kontext::eigene_playlist;

/// Ein Eintrag; die Zeichenkette dient AppKit als Identität.
struct Knoten {
    objekt: Retained<NSString>,
    name: String,
    symbol: &'static str,
    ansicht: Option<Ansicht>,
    kinder: Vec<usize>,
}

pub struct SeitenIvars {
    app: Schwach,
    knoten: RefCell<Vec<Knoten>>,
    wurzeln: RefCell<Vec<usize>>,
    liste: OnceCell<Retained<NSOutlineView>>,
    rollen: OnceCell<Retained<NSScrollView>>,
    menue: OnceCell<Retained<Fueller>>,
    /// Verhindert, dass eigenes Markieren wieder als Klick zählt.
    still: Cell<bool>,
}

fn knotenliste(playlisten: &[(Kennung, String)]) -> (Vec<Knoten>, Vec<usize>) {
    let neu = |name: &str, symbol, ansicht, kinder| Knoten {
        objekt: NSString::from_str(name),
        name: name.to_owned(),
        symbol,
        ansicht,
        kinder,
    };
    let mut k = vec![
        neu("Start", "house", Some(Ansicht::Start), vec![]),
        neu("Jetzt läuft", "play.circle", Some(Ansicht::Buehne), vec![]),
        neu("Mediathek", "", None, vec![3, 4, 5]),
        neu("Titel", "music.note", Some(Ansicht::Titel), vec![]),
        neu("Alben", "square.stack", Some(Ansicht::Alben), vec![]),
        neu("Künstler", "music.mic", Some(Ansicht::Kuenstler), vec![]),
    ];
    let mut wurzeln = vec![0, 1, 2];
    // Ohne Playlists bliebe eine leere Überschrift; angelegt wird dann über das Titelmenü.
    if !playlisten.is_empty() {
        let gruppe = k.len();
        wurzeln.push(gruppe);
        k.push(neu(
            "Playlists",
            "",
            None,
            (gruppe + 1..=gruppe + playlisten.len()).collect(),
        ));
    }
    for (id, name) in playlisten {
        k.push(neu(
            name,
            "music.note.list",
            Some(Ansicht::Playlist(id.clone())),
            vec![],
        ));
    }
    (k, wurzeln)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DJQSeitenleiste"]
    #[ivars = SeitenIvars]
    pub struct Seitenleiste;

    unsafe impl NSObjectProtocol for Seitenleiste {}

    unsafe impl NSOutlineViewDataSource for Seitenleiste {
        #[unsafe(method(outlineView:numberOfChildrenOfItem:))]
        fn anzahl(&self, _o: &NSOutlineView, item: Option<&AnyObject>) -> NSInteger {
            abfangen("outlineView", || -> NSInteger {
                match item {
                    None => self.ivars().wurzeln.borrow().len() as NSInteger,
                    Some(i) => self.knoten(i, |k| k.kinder.len() as NSInteger).unwrap_or(0),
                }
            })
            .unwrap_or(0)
        }

        #[unsafe(method_id(outlineView:child:ofItem:))]
        fn kind(
            &self,
            _o: &NSOutlineView,
            index: NSInteger,
            item: Option<&AnyObject>,
        ) -> Retained<AnyObject> {
            let ivars = self.ivars();
            let stelle = item
                .and_then(|i| self.knoten(i, |k| k.kinder[index as usize]))
                .unwrap_or_else(|| ivars.wurzeln.borrow()[index as usize]);
            let objekt = ivars.knoten.borrow()[stelle].objekt.clone();
            Retained::into_super(Retained::into_super(objekt))
        }

        #[unsafe(method(outlineView:isItemExpandable:))]
        fn ausklappbar(&self, _o: &NSOutlineView, item: &AnyObject) -> bool {
            abfangen("outlineView", || -> bool {
                self.knoten(item, |k| !k.kinder.is_empty()).unwrap_or(false)
            })
            .unwrap_or(false)
        }
    }

    unsafe impl NSControlTextEditingDelegate for Seitenleiste {}

    unsafe impl NSOutlineViewDelegate for Seitenleiste {
        #[unsafe(method(outlineView:isGroupItem:))]
        fn ist_gruppe(&self, _o: &NSOutlineView, item: &AnyObject) -> bool {
            abfangen("outlineView", || -> bool {
                self.knoten(item, |k| k.ansicht.is_none()).unwrap_or(false)
            })
            .unwrap_or(false)
        }

        #[unsafe(method(outlineView:shouldSelectItem:))]
        fn waehlbar(&self, _o: &NSOutlineView, item: &AnyObject) -> bool {
            abfangen("outlineView", || -> bool {
                self.knoten(item, |k| k.ansicht.is_some()).unwrap_or(false)
            })
            .unwrap_or(false)
        }

        #[unsafe(method_id(outlineView:viewForTableColumn:item:))]
        fn zelle(
            &self,
            _o: &NSOutlineView,
            _s: Option<&NSTableColumn>,
            item: &AnyObject,
        ) -> Option<Retained<NSTableCellView>> {
            abfangen("outlineView", || -> Option<Retained<NSTableCellView>> {
                self.knoten(item, |k| self.zelle_bauen(k))
            })
            .unwrap_or(None)
        }

        #[unsafe(method(outlineViewSelectionDidChange:))]
        fn gewaehlt(&self, _n: &NSNotification) {
            abfangen("outlineViewSelectionDidChange", || {
                let ivars = self.ivars();
                let Some(o) = ivars.liste.get() else { return };
                if ivars.still.get() {
                    return;
                }
                let ansicht = o
                    .itemAtRow(o.selectedRow())
                    .and_then(|i| self.knoten(&i, |k| k.ansicht.clone()).flatten());
                if let (Some(a), Some(app)) = (ansicht, ivars.app.upgrade()) {
                    app.zeigen(a);
                }
            });
        }
    }
);

impl Seitenleiste {
    pub fn neu(mtm: MainThreadMarker, app: Schwach) -> Retained<Self> {
        let (knoten, wurzeln) = knotenliste(&[]);
        let this = Self::alloc(mtm).set_ivars(SeitenIvars {
            app: app.clone(),
            knoten: RefCell::new(knoten),
            wurzeln: RefCell::new(wurzeln),
            liste: OnceCell::new(),
            rollen: OnceCell::new(),
            menue: OnceCell::new(),
            still: Cell::new(false),
        });
        // SAFETY: init von NSObject.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };

        let liste = NSOutlineView::new(mtm);
        let spalte = NSTableColumn::initWithIdentifier(mtm.alloc(), &ns("name"));
        liste.addTableColumn(&spalte);
        // SAFETY: die Spalte gehört zur Liste.
        unsafe { liste.setOutlineTableColumn(Some(&spalte)) };
        liste.setHeaderView(None);
        liste.setStyle(NSTableViewStyle::SourceList);
        liste.setFloatsGroupRows(false);
        liste.setAccessibilityLabel(Some(&ns("Seitenleiste")));
        // SAFETY: Datenquelle und Delegierter leben so lange wie die Oberfläche.
        unsafe {
            liste.setDataSource(Some(ProtocolObject::from_ref(&*this)));
            liste.setDelegate(Some(ProtocolObject::from_ref(&*this)));
        }
        let l = objc2::rc::Weak::from_retained(&liste);
        let (menue, fueller) = kontextmenue(mtm, move |m| {
            if let (Some(app), Some(l)) = (app.upgrade(), l.load())
                && let Some(ui) = app.ui()
            {
                ui.seitenleiste.menue_fuellen(&app, m, l.clickedRow());
            }
        });
        // SAFETY: ein gewöhnliches Kontextmenü.
        unsafe {
            liste.setMenu(Some(&menue));
        }
        let _ = this.ivars().menue.set(fueller);
        let rollen = NSScrollView::new(mtm);
        rollen.setDocumentView(Some(&liste));
        rollen.setHasVerticalScroller(true);
        rollen.setDrawsBackground(false);
        liste.reloadData();
        // SAFETY: nil klappt alles aus.
        unsafe { liste.expandItem_expandChildren(None, true) };
        liste.sizeLastColumnToFit();
        let _ = this.ivars().liste.set(liste);
        let _ = this.ivars().rollen.set(rollen);
        this.markieren(&Ansicht::Buehne);
        this
    }

    /// Die Playlists haben sich geändert.
    pub fn neu_aufbauen(&self, katalog: &Katalog) {
        let playlisten: Vec<(Kennung, String)> = katalog
            .bestand
            .playlists
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let gleich = {
            let k = self.ivars().knoten.borrow();
            let alt = k.iter().filter_map(|k| match &k.ansicht {
                Some(Ansicht::Playlist(id)) => Some((id, &k.name)),
                _ => None,
            });
            alt.eq(playlisten.iter().map(|(i, n)| (i, n)))
        };
        let Some(liste) = self.ivars().liste.get() else {
            return;
        };
        if gleich {
            return;
        }
        let (knoten, wurzeln) = knotenliste(&playlisten);
        self.ivars().still.set(true);
        // Erst leeren, damit die Liste keine alten Einträge mehr anfragt.
        let alt = (
            self.ivars().knoten.replace(knoten),
            self.ivars().wurzeln.replace(wurzeln),
        );
        liste.reloadData();
        // SAFETY: nil klappt alles aus.
        unsafe { liste.expandItem_expandChildren(None, true) };
        drop(alt);
        self.ivars().still.set(false);
    }

    pub fn ansicht(&self) -> Retained<NSScrollView> {
        self.ivars().rollen.get().expect("aufgebaut").clone()
    }

    pub fn liste(&self) -> Retained<NSOutlineView> {
        self.ivars().liste.get().expect("aufgebaut").clone()
    }

    /// Die passende Zeile hervorheben; Seiten ohne Eintrag lassen die Liste ohne Auswahl.
    pub fn markieren(&self, a: &Ansicht) {
        let ivars = self.ivars();
        let Some(o) = ivars.liste.get() else { return };
        let objekt = ivars
            .knoten
            .borrow()
            .iter()
            .find(|k| k.ansicht.as_ref() == Some(a))
            .map(|k| k.objekt.clone());
        ivars.still.set(true);
        match objekt {
            Some(objekt) => {
                let item: &AnyObject = &objekt;
                // SAFETY: der Eintrag ist einer unserer Knoten.
                let zeile = unsafe { o.rowForItem(Some(item)) };
                if zeile >= 0 && o.selectedRow() != zeile {
                    o.selectRowIndexes_byExtendingSelection(
                        &NSIndexSet::indexSetWithIndex(zeile as usize),
                        false,
                    );
                }
            }
            // SAFETY: ohne Absender.
            None => unsafe { o.deselectAll(None) },
        }
        ivars.still.set(false);
    }

    fn knoten<R>(&self, item: &AnyObject, f: impl FnOnce(&Knoten) -> R) -> Option<R> {
        self.ivars()
            .knoten
            .borrow()
            .iter()
            .find(|k| std::ptr::addr_eq(&*k.objekt, item))
            .map(f)
    }

    fn menue_fuellen(&self, app: &std::rc::Rc<App>, menue: &NSMenu, zeile: NSInteger) {
        let Some(liste) = self.ivars().liste.get() else {
            return;
        };
        let Some(item) = liste.itemAtRow(zeile) else {
            return;
        };
        let (ansicht, name) = match self.knoten(&item, |k| (k.ansicht.clone(), k.name.clone())) {
            Some(k) => k,
            None => return,
        };
        let mtm = MainThreadMarker::from(self);
        let a = std::rc::Rc::downgrade(app);
        let mit = |titel: &str, tun: super::kontext::Tat| {
            let a = a.clone();
            punkt(mtm, menue, titel, move || {
                if let Some(app) = a.upgrade() {
                    tun(&app);
                }
            });
        };
        match ansicht {
            Some(Ansicht::Playlist(id)) => {
                let k = app.katalog();
                let ids = k.kennungen(&k.titel_von_playlist(&id));
                let l = ids.clone();
                mit("Abspielen", Box::new(move |a| a.spiele_reihe(&l)));
                mit("Zufällig abspielen", Box::new(move |a| a.zufaellig(&ids)));
                if eigene_playlist(&id) {
                    strich(mtm, menue);
                    let i = id.clone();
                    mit(
                        "Umbenennen …",
                        Box::new(move |a| a.playlist_umbenennen(i.clone())),
                    );
                    mit(
                        "Löschen …",
                        Box::new(move |a| a.playlist_loeschen(id.clone())),
                    );
                }
            }
            None if name == "Playlists" => {
                mit("Neue Playlist …", Box::new(|a| a.neue_playlist(Vec::new())));
            }
            _ => {}
        }
    }

    fn zelle_bauen(&self, k: &Knoten) -> Retained<NSTableCellView> {
        let mtm = MainThreadMarker::from(self);
        let zelle = NSTableCellView::new(mtm);
        let name = NSTextField::labelWithString(&ns(&k.name), mtm);
        name.setTranslatesAutoresizingMaskIntoConstraints(false);
        name.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        name.setToolTip(Some(&ns(&k.name)));
        zelle.addSubview(&name);
        // SAFETY: die Ansichten sind Kinder der Zelle.
        unsafe { zelle.setTextField(Some(&name)) };
        let mut zwang = vec![
            name.centerYAnchor()
                .constraintEqualToAnchor(&zelle.centerYAnchor()),
            name.trailingAnchor()
                .constraintLessThanOrEqualToAnchor(&zelle.trailingAnchor()),
        ];
        if let Some(bild) = (!k.symbol.is_empty())
            .then(|| {
                NSImage::imageWithSystemSymbolName_accessibilityDescription(&ns(k.symbol), None)
            })
            .flatten()
        {
            let ansicht = NSImageView::imageViewWithImage(&bild, mtm);
            ansicht.setTranslatesAutoresizingMaskIntoConstraints(false);
            zelle.addSubview(&ansicht);
            // SAFETY: die Ansicht ist Kind der Zelle.
            unsafe { zelle.setImageView(Some(&ansicht)) };
            zwang.extend([
                ansicht
                    .leadingAnchor()
                    .constraintEqualToAnchor_constant(&zelle.leadingAnchor(), 2.0),
                ansicht
                    .centerYAnchor()
                    .constraintEqualToAnchor(&zelle.centerYAnchor()),
                ansicht.widthAnchor().constraintEqualToConstant(20.0),
                name.leadingAnchor()
                    .constraintEqualToAnchor_constant(&ansicht.trailingAnchor(), 6.0),
            ]);
        } else {
            zwang.push(
                name.leadingAnchor()
                    .constraintEqualToAnchor_constant(&zelle.leadingAnchor(), 2.0),
            );
        }
        NSLayoutConstraint::activateConstraints(&NSArray::from_retained_slice(&zwang));
        zelle
    }
}

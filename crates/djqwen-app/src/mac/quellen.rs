//! Verbinden, Abgleichen und Entfernen von Quellen: alles im Hintergrund, die Oberfläche
//! zeigt nur den Stand.

use super::hilfen::ns;
use block2::RcBlock;
use djqwen_app::logik::protokoll::abfangen;
use objc2_app_kit::{NSAlert, NSAlertSecondButtonReturn};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use djqwen_app::logik::anschluss::{Anschluss, Quelleneintrag, Tresor};
use djqwen_app::logik::auftrag::Spur;
use djqwen_app::logik::regie::Sitzung;
use djqwen_modell::{Bibliothek, Fehler, QuellenArt, Zugang};

use super::app::App;

/// Stand des laufenden Abgleichs, vom Arbeitsthread beschrieben.
#[derive(Default)]
pub struct Fortgang {
    pub art: Mutex<Option<QuellenArt>>,
    pub fertig: AtomicUsize,
    pub gesamt: AtomicUsize,
    abbruch: AtomicBool,
}

impl Fortgang {
    pub fn art(&self) -> Option<QuellenArt> {
        *self.art.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn setzen(&self, art: Option<QuellenArt>) {
        *self.art.lock().unwrap_or_else(|e| e.into_inner()) = art;
    }
}

/// Alle Bibliotheken eines Servers und die Ids der gewählten.
pub type Auswahl = (Vec<Bibliothek>, Vec<String>);

#[derive(Default)]
pub struct Lage {
    /// Die Mediathek wird gerade geöffnet.
    pub oeffnet: Cell<bool>,
    pub oeffnen_fehler: RefCell<Option<String>>,
    pub anmelden: Cell<bool>,
    /// Laufende und wartende Abgleiche.
    pub abgleiche: Cell<usize>,
    pub fortgang: Arc<Fortgang>,
    pub eintraege: RefCell<Vec<Quelleneintrag>>,
    /// Nur Quellen mit mehr als einer Bibliothek: alle und die gewählten.
    pub bibliotheken: RefCell<HashMap<QuellenArt, Auswahl>>,
    /// Quellen, deren neuer Stand zurückgehalten wurde, weil zu viel fehlte.
    pub verlust: RefCell<HashSet<QuellenArt>>,
    /// Woran die letzte Anmeldung gescheitert ist.
    pub meldung: RefCell<Option<Fehler>>,
}

impl Lage {
    pub fn beschaeftigt(&self) -> bool {
        self.oeffnet.get() || self.anmelden.get() || self.abgleiche.get() > 0
    }
}

/// Alle Dateien unter `ordner` zusammenzählen.
fn umfang(ordner: &Path) -> u64 {
    std::fs::read_dir(ordner)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => umfang(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Die Dateien darin löschen, die Ordner selbst bleiben.
fn leeren(ordner: &Path) {
    for e in std::fs::read_dir(ordner).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            leeren(&e.path());
        } else {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

impl App {
    /// Die Teile des Zwischenspeichers, die gefahrlos gelöscht werden können.
    fn zwischenspeicher(cache: &Path) -> [PathBuf; 2] {
        [cache.join("cover"), cache.join("strom")]
    }

    /// Mediathek öffnen, Bestand zeigen, danach alle Quellen abgleichen.
    pub fn start_laden(self: &Rc<Self>, daten: PathBuf, cache: PathBuf, tresor: Arc<dyn Tresor>) {
        self.lage.oeffnet.set(true);
        let app = Rc::downgrade(self);
        let nur_lesen = self.optionen.serverprobe;
        self.dienst.auftrag(
            Spur::Abgleich,
            move || {
                Anschluss::oeffnen(&daten, &cache, tresor).map(|a| {
                    let a = if nur_lesen { a.nur_lesend() } else { a };
                    let vorgaben = a.vorgaben();
                    let eintraege = a.eintraege();
                    let katalog = a.katalog();
                    let sitzung = a
                        .mediathek
                        .warteschlange()
                        .and_then(|v| serde_json::from_value::<Sitzung>(v).ok());
                    (Arc::new(a), vorgaben, eintraege, katalog, sitzung)
                })
            },
            move |ergebnis| {
                let Some(app) = app.upgrade() else { return };
                app.lage.oeffnet.set(false);
                match ergebnis {
                    Some(Ok((anschluss, vorgaben, eintraege, katalog, sitzung))) => {
                        let _ = app.anschluss.set(anschluss.clone());
                        app.wiedergabe_anschliessen(&anschluss);
                        if let Some(s) = sitzung {
                            app.sitzung_vormerken(s);
                        }
                        app.vorgaben_anwenden(&vorgaben);
                        *app.vorgaben.borrow_mut() = vorgaben;
                        let arten: Vec<QuellenArt> = eintraege.iter().map(|e| e.art).collect();
                        *app.lage.eintraege.borrow_mut() = eintraege;
                        app.katalog_setzen(Arc::new(katalog));
                        for art in arten {
                            app.abgleichen(art);
                            if art != QuellenArt::Ordner {
                                app.bibliotheken_laden(art, |_, _| {});
                            }
                        }
                    }
                    e => {
                        let text = match e {
                            Some(Err(e)) => e.to_string(),
                            _ => "Die Mediathek ließ sich nicht öffnen.".into(),
                        };
                        *app.lage.oeffnen_fehler.borrow_mut() = Some(text);
                        app.quellen_anzeigen();
                    }
                }
            },
        );
        self.quellen_anzeigen();
    }

    /// Verbinden-Seite und Einstellungen auf den Stand bringen.
    pub fn quellen_anzeigen(&self) {
        if let Some(ui) = self.ui() {
            ui.verbinden.auffrischen();
            ui.einstellungen.auffrischen();
        }
    }

    pub fn ordner_verbinden(self: &Rc<Self>, ordner: &Path) {
        self.quelle_verbinden(Zugang {
            art: QuellenArt::Ordner,
            adresse: ordner.to_string_lossy().into_owned(),
            benutzer: String::new(),
            geheimnis: djqwen_modell::Geheimnis::Keins,
        });
    }

    /// Anmelden; bei Erfolg folgt der Abgleich.
    pub fn quelle_verbinden(self: &Rc<Self>, zugang: Zugang) {
        let Some(anschluss) = self.anschluss().cloned() else {
            return;
        };
        if self.lage.anmelden.replace(true) {
            return;
        }
        *self.lage.meldung.borrow_mut() = None;
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Neben,
            move || {
                let e = anschluss.verbinden(&zugang);
                (e, anschluss.eintraege())
            },
            move |ergebnis| {
                let Some(app) = app.upgrade() else { return };
                app.lage.anmelden.set(false);
                match ergebnis {
                    Some((Ok(e), eintraege)) => {
                        *app.lage.eintraege.borrow_mut() = eintraege;
                        if let Some(ui) = app.ui() {
                            ui.verbinden.zuruecksetzen();
                        }
                        if e.art == QuellenArt::Ordner {
                            app.abgleichen(e.art);
                        } else {
                            let art = e.art;
                            app.bibliotheken_laden(art, move |app, waehlbar| {
                                if waehlbar {
                                    app.bibliotheken_fragen(art);
                                } else {
                                    app.abgleichen(art);
                                }
                            });
                        }
                    }
                    Some((Err(e), _)) => *app.lage.meldung.borrow_mut() = Some(e),
                    None => {
                        *app.lage.meldung.borrow_mut() = Some(Fehler::Unlesbar(
                            "Das Verbinden ist unerwartet gescheitert.".into(),
                        ));
                    }
                }
                app.quellen_anzeigen();
            },
        );
        self.quellen_anzeigen();
    }

    /// Die Bibliotheken eines Servers erfragen; `dann` erfährt, ob es etwas zu wählen gibt.
    pub fn bibliotheken_laden(
        self: &Rc<Self>,
        art: QuellenArt,
        dann: impl FnOnce(&Rc<Self>, bool) + 'static,
    ) {
        let Some(anschluss) = self.anschluss().cloned() else {
            return;
        };
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Neben,
            move || anschluss.bibliotheken(art).ok(),
            move |ergebnis| {
                let Some(app) = app.upgrade() else { return };
                let waehlbar = match ergebnis.flatten() {
                    Some(b) if b.0.len() > 1 => {
                        app.lage.bibliotheken.borrow_mut().insert(art, b);
                        true
                    }
                    Some(_) => {
                        app.lage.bibliotheken.borrow_mut().remove(&art);
                        false
                    }
                    // Nicht erreichbar: den bisherigen Stand behalten.
                    None => false,
                };
                app.quellen_anzeigen();
                dann(&app, waehlbar);
            },
        );
    }

    /// Die Auswahl merken (`None` = Vorschläge) und die Quelle neu laden.
    pub fn bibliotheken_setzen(self: &Rc<Self>, art: QuellenArt, auswahl: Option<Vec<String>>) {
        let Some(anschluss) = self.anschluss().cloned() else {
            return;
        };
        if let Some(ids) = &auswahl
            && let Some(b) = self.lage.bibliotheken.borrow_mut().get_mut(&art)
        {
            b.1 = ids.clone();
        }
        // Dieselbe Spur wie der Abgleich: so liest er die neue Auswahl sicher.
        self.dienst.auftrag(
            Spur::Abgleich,
            move || {
                let _ = anschluss.bibliotheken_waehlen(art, auswahl.as_deref());
            },
            |_| {},
        );
        self.abgleichen(art);
    }

    /// Den Bestand einer Quelle neu laden; mehrere laufen nacheinander.
    pub fn abgleichen(self: &Rc<Self>, art: QuellenArt) {
        self.abgleich_starten(art, false);
    }

    /// Den zurückgehaltenen Stand auf ausdrücklichen Wunsch übernehmen.
    pub fn abgleichen_trotzdem(self: &Rc<Self>, art: QuellenArt) {
        self.abgleich_starten(art, true);
    }

    /// Fragen, ob wirklich so viel wegfallen soll; „Behalten“ ist vorgewählt.
    fn verlust_fragen(self: &Rc<Self>, art: QuellenArt, text: &str) {
        let Some(ui) = self.ui() else { return };
        if ui.fenster.attachedSheet().is_some() || !ui.fenster.isVisible() {
            // Dann steht es in den Einstellungen.
            return;
        }
        let frage = NSAlert::new(self.mtm);
        frage.setMessageText(&ns(&format!("{}: Musik fehlt", art.name())));
        frage.setInformativeText(&ns(text));
        frage.addButtonWithTitle(&ns("Behalten"));
        frage
            .addButtonWithTitle(&ns("Trotzdem übernehmen"))
            .setHasDestructiveAction(true);
        let app = Rc::downgrade(self);
        let block = RcBlock::new(move |antwort| {
            abfangen("Verlustfrage", || {
                if antwort == NSAlertSecondButtonReturn
                    && let Some(app) = app.upgrade()
                {
                    app.abgleichen_trotzdem(art);
                }
            });
        });
        frage.beginSheetModalForWindow_completionHandler(&ui.fenster, Some(&block));
    }

    fn abgleich_starten(self: &Rc<Self>, art: QuellenArt, trotzdem: bool) {
        self.lage.verlust.borrow_mut().remove(&art);
        let Some(anschluss) = self.anschluss().cloned() else {
            return;
        };
        self.lage.abgleiche.set(self.lage.abgleiche.get() + 1);
        let fortgang = self.lage.fortgang.clone();
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Abgleich,
            move || {
                fortgang.fertig.store(0, Ordering::Relaxed);
                fortgang.gesamt.store(0, Ordering::Relaxed);
                fortgang.abbruch.store(false, Ordering::Relaxed);
                fortgang.setzen(Some(art));
                let melden = |f: djqwen_modell::Fortschritt| {
                    fortgang.fertig.store(f.fertig, Ordering::Relaxed);
                    fortgang.gesamt.store(f.gesamt, Ordering::Relaxed);
                    !fortgang.abbruch.load(Ordering::Relaxed)
                };
                let ergebnis = if trotzdem {
                    anschluss.abgleichen_trotzdem(art, &melden)
                } else {
                    anschluss.abgleichen(art, &melden)
                };
                let verlust = match &ergebnis {
                    Err(Fehler::Verlust(text)) => Some(text.clone()),
                    _ => None,
                };
                let katalog = ergebnis.is_ok().then(|| anschluss.katalog());
                fortgang.setzen(None);
                (katalog, anschluss.eintraege(), verlust)
            },
            move |ergebnis| {
                let Some(app) = app.upgrade() else { return };
                app.lage.abgleiche.set(app.lage.abgleiche.get() - 1);
                if let Some((katalog, eintraege, verlust)) = ergebnis {
                    if let Some(text) = verlust {
                        app.lage.verlust.borrow_mut().insert(art);
                        app.verlust_fragen(art, &text);
                    }
                    *app.lage.eintraege.borrow_mut() = eintraege;
                    if let Some(k) = katalog {
                        app.bilder.erneut_versuchen();
                        app.lieder.borrow_mut().clear();
                        if !k.ist_leer() {
                            app.verbinden_offen.set(false);
                        }
                        app.katalog_setzen(Arc::new(k));
                    }
                }
                app.quellen_anzeigen();
            },
        );
        self.quellen_anzeigen();
    }

    pub fn abgleich_abbrechen(&self) {
        self.lage.fortgang.abbruch.store(true, Ordering::Relaxed);
    }

    pub fn alles_abgleichen(self: &Rc<Self>) {
        let arten: Vec<QuellenArt> = self.lage.eintraege.borrow().iter().map(|e| e.art).collect();
        for a in arten {
            self.abgleichen(a);
        }
    }

    /// Die Adresse zu Hause prüfen und speichern, danach damit abgleichen.
    pub fn zuhause_setzen(self: &Rc<Self>, art: QuellenArt, adresse: String) {
        let Some(anschluss) = self.anschluss().cloned() else {
            return;
        };
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Abgleich,
            move || {
                let ergebnis = anschluss
                    .zuhause_setzen(art, &adresse)
                    .map_err(|e| format!("Adresse zu Hause: {e}"));
                if let Err(e) = &ergebnis {
                    anschluss.vermerken(art, e.clone());
                }
                (ergebnis.is_ok(), anschluss.eintraege())
            },
            move |e| {
                let (Some(app), Some((ok, eintraege))) = (app.upgrade(), e) else {
                    return;
                };
                *app.lage.eintraege.borrow_mut() = eintraege;
                if ok {
                    app.abgleichen(art);
                }
                app.quellen_anzeigen();
            },
        );
    }

    pub fn quelle_entfernen(self: &Rc<Self>, art: QuellenArt) {
        let Some(anschluss) = self.anschluss().cloned() else {
            return;
        };
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Abgleich,
            move || {
                let ok = anschluss.entfernen(art).is_ok();
                (ok, anschluss.katalog(), anschluss.eintraege())
            },
            move |ergebnis| {
                let Some(app) = app.upgrade() else { return };
                app.lage.bibliotheken.borrow_mut().remove(&art);
                if let Some((ok, katalog, eintraege)) = ergebnis {
                    *app.lage.eintraege.borrow_mut() = eintraege;
                    if ok {
                        app.regie.borrow_mut().vergessen(art);
                        app.bilder.vergessen();
                        app.katalog_setzen(Arc::new(katalog));
                    }
                }
                app.quellen_anzeigen();
            },
        );
    }

    /// Größe des Zwischenspeichers bestimmen und an `dann` geben.
    pub fn speicher_messen(&self, cache: PathBuf, dann: impl FnOnce(u64) + 'static) {
        self.dienst.auftrag(
            Spur::Neben,
            move || {
                Self::zwischenspeicher(&cache)
                    .iter()
                    .map(|o| umfang(o))
                    .sum::<u64>()
            },
            move |n| dann(n.unwrap_or(0)),
        );
    }

    /// Cover und geladene Titel wegwerfen; alles lässt sich neu holen.
    pub fn speicher_leeren(self: &Rc<Self>, cache: PathBuf, dann: impl FnOnce() + 'static) {
        let app = Rc::downgrade(self);
        self.dienst.auftrag(
            Spur::Neben,
            move || {
                Self::zwischenspeicher(&cache)
                    .iter()
                    .for_each(|o| leeren(o))
            },
            move |_| {
                if let Some(app) = app.upgrade() {
                    app.bilder.vergessen();
                    app.anzeigen(0.0);
                }
                dann();
            },
        );
    }
}

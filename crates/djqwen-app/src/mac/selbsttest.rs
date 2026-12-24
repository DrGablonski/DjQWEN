//! `--selbsttest`: die Bedienung in der laufenden App durchspielen und prüfen, ob sich der
//! Zustand so ändert wie erwartet. Jeder Schritt läuft über dieselben Wege wie ein Klick.
//!
//! Drei Läufe: mit `--beispiel` (Bedienung), mit `--daten` und `--testordner` (echte
//! Musik aus einem Ordner) und mit `--viele <n>` (Tempo bei großem Bestand). Prüfläufe
//! legen Zugangsdaten nur im Speicher ab.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

use djqwen_app::logik::anschluss::Tresor;
use djqwen_app::logik::beispiel;
use djqwen_app::logik::katalog::{album_titel, titelname};
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::regie::{Einschlafen, Eintrag, Wiederholen};
use djqwen_modell::{Kennung, QuellenArt};
use objc2::runtime::{AnyObject, Sel};
use objc2::sel;
use objc2_app_kit::{NSApplication, NSTextView};
use objc2_foundation::{NSArray, NSIndexSet, NSSortDescriptor, NSString};

use super::app::{App, Ui};
use super::schluessel::Schluesselbund;
use super::steuerung::Steuerung;

/// So lange darf Hintergrundarbeit höchstens dauern.
const GEDULD: usize = 100;

#[derive(Default)]
pub struct Selbsttest {
    schritt: Cell<usize>,
    fehler: Cell<usize>,
    gewartet: Cell<usize>,
    merk_liste: RefCell<Vec<Eintrag>>,
    merk_titel: RefCell<Option<Kennung>>,
    merk_zahl: Cell<usize>,
    merk_zeit: Cell<f64>,
    /// Prozessorzeit und Uhr zu Beginn einer Messung.
    messung: Cell<Option<(u64, Instant)>>,
    /// Während des Übergangs war die Stimme zu hören.
    gesprochen: Cell<bool>,
}

unsafe extern "C" {
    /// Verbrauchte Prozessorzeit des Programms in Mikrosekunden (`CLOCKS_PER_SEC`).
    fn clock() -> u64;
}

fn prozessorzeit() -> u64 {
    // SAFETY: ohne Argumente und Nebenwirkungen.
    unsafe { clock() }
}

/// Musikdateien im Testordner.
fn dateien(ordner: &Path) -> usize {
    std::fs::read_dir(ordner)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                dateien(&p)
            } else {
                usize::from(
                    p.extension()
                        .is_some_and(|x| ["wav", "flac", "mp3", "m4a"].iter().any(|e| x == *e)),
                )
            }
        })
        .sum()
}

impl Selbsttest {
    fn pruefe(&self, name: &str, ok: bool) {
        println!("{} {name}", if ok { "ok    " } else { "FEHLER" });
        if !ok {
            self.fehler.set(self.fehler.get() + 1);
        }
    }

    /// Jeder Knopf, Regler und jede Zeile braucht für VoiceOver einen Namen.
    fn vorlesbar(&self, app: &App, ort: &str) {
        let (zahl, stumm) = super::bedienhilfen::pruefen(app.mtm);
        self.pruefe(
            &format!("VoiceOver, {ort}: {zahl} Elemente benannt {stumm:?}"),
            stumm.is_empty() && zahl > 0,
        );
    }

    /// Die Seiten nacheinander ansehen; danach wieder die Titelliste.
    fn alle_vorlesbar(&self, app: &Rc<App>, ui: &Ui) {
        let album = beispiel::album_id(2);
        let interpret = app.katalog().album(&album).map(|a| a.kuenstler.clone());
        let mut seiten = vec![
            (Ansicht::Start, "Start"),
            (Ansicht::Buehne, "Jetzt läuft"),
            (Ansicht::Titel, "Titel"),
            (Ansicht::Alben, "Alben"),
            (Ansicht::Kuenstler, "Künstler"),
            (Ansicht::Album(album), "Albumseite"),
        ];
        if let Some(n) = interpret {
            seiten.push((Ansicht::Interpret(n), "Künstlerseite"));
        }
        for (ansicht, ort) in seiten {
            app.zeigen(ansicht);
            ui.fenster.layoutIfNeeded();
            self.vorlesbar(app, ort);
        }
        app.zeigen(Ansicht::Buehne);
        ui.inspektor_spalte.setCollapsed(false);
        ui.inspektor.seite_waehlen(true);
        app.darstellen();
        self.vorlesbar(app, "Songtext");
        ui.inspektor.seite_waehlen(false);
        app.suchen("an", false);
        self.vorlesbar(app, "Suche");
        app.suchen("", false);
        ui.einstellungen.oeffnen();
        for n in 0..3 {
            ui.einstellungen.reiter_waehlen(n);
            self.vorlesbar(app, &format!("Einstellungen {}", n + 1));
        }
        ui.einstellungen.schliessen();
        app.infos_zeigen(&beispiel::titel_id(4));
        self.vorlesbar(app, "Infos");
        ui.infos.schliessen();
        app.zeigen(Ansicht::Titel);
    }

    fn fertig(&self, app: &App) {
        println!("Selbsttest fertig: {} Fehler", self.fehler.get());
        NSApplication::sharedApplication(app.mtm).terminate(None);
    }

    fn aktuell(&self, app: &App) -> Option<Kennung> {
        app.aktuell().map(|t| t.id.clone())
    }

    pub fn weiter(&self, app: &Rc<App>, steuerung: &Steuerung) {
        let Some(ui) = app.ui() else { return };
        // Erst weitermachen, wenn im Hintergrund nichts mehr läuft.
        if (app.lage.beschaeftigt()
            || app.cover_offen() > 0
            || !app.lieder_unterwegs.borrow().is_empty())
            && self.gewartet.get() < GEDULD
        {
            self.gewartet.set(self.gewartet.get() + 1);
            steuerung.pruefen_in(0.2);
            return;
        }
        self.gewartet.set(0);
        let i = self.schritt.get();
        self.schritt.set(i + 1);
        let pause = if app.optionen.viele > 0 {
            self.gross(app, ui, i)
        } else if app.optionen.beispiel {
            self.beispiel(app, ui, steuerung, i)
        } else {
            self.echt(app, ui, i)
        };
        match pause {
            Some(p) => steuerung.pruefen_in(p),
            None => self.fertig(app),
        }
    }

    /// Ein großer Bestand darf nirgends spürbar hängen.
    fn gross(&self, app: &Rc<App>, ui: &Ui, i: usize) -> Option<f64> {
        let messen = |name: &str, f: &dyn Fn()| {
            let beginn = Instant::now();
            f();
            ui.fenster.layoutIfNeeded();
            ui.fenster.displayIfNeeded();
            let ms = beginn.elapsed().as_millis();
            println!("       {name}: {ms} ms");
            self.pruefe(&format!("{name} ohne spürbares Hängen"), ms < 700);
        };
        match i {
            0 => {
                messen("Titelliste öffnen", &|| app.zeigen(Ansicht::Titel));
                self.pruefe(
                    "Alle Titel da",
                    ui.mediathek.zeilen().len() == app.optionen.viele,
                );
                let t = ui.mediathek.titeltabelle();
                for spalte in ["titel", "kuenstler", "bpm", "jahr"] {
                    let s = NSSortDescriptor::sortDescriptorWithKey_ascending(
                        Some(&NSString::from_str(spalte)),
                        true,
                    );
                    messen(&format!("Sortieren nach {spalte}"), &|| {
                        t.setSortDescriptors(&NSArray::from_retained_slice(std::slice::from_ref(
                            &s,
                        )));
                    });
                }
                messen("Ans Ende rollen", &|| {
                    t.scrollRowToVisible(app.optionen.viele as isize - 1);
                });
                messen("Suchen", &|| app.suchen("a", false));
                messen("Weitertippen", &|| app.suchen("an", false));
                messen("Alben", &|| app.zeigen(Ansicht::Alben));
                messen("Künstler", &|| app.zeigen(Ansicht::Kuenstler));
                messen("Zur Bühne", &|| app.zeigen(Ansicht::Buehne));
                Some(0.5)
            }
            _ => None,
        }
    }

    fn beispiel(&self, app: &Rc<App>, ui: &Ui, steuerung: &Steuerung, i: usize) -> Option<f64> {
        let nsapp = NSApplication::sharedApplication(app.mtm);
        let ziel: &AnyObject = steuerung;
        let tun = |aktion: Sel| {
            // SAFETY: die Steuerung kennt alle hier genutzten Aktionen.
            unsafe { nsapp.sendAction_to_from(aktion, Some(ziel), None) };
        };
        let lieder = || app.regie.borrow().lieder();
        let spielt = || app.regie.borrow().spielt();
        let mischt = || app.regie.borrow().mischt();
        let mut pause = 0.4;
        match i {
            0 => {
                // Alle Menüpunkte einmal prüfen lassen.
                if let Some(haupt) = nsapp.mainMenu() {
                    let punkte = haupt.itemArray();
                    for p in punkte.iter() {
                        if let Some(m) = p.submenu() {
                            m.update();
                        }
                    }
                    self.pruefe("Menüleiste mit sieben Menüs", punkte.count() == 7);
                } else {
                    self.pruefe("Menüleiste vorhanden", false);
                }
                self.pruefe("Die Beispiele spielen von Beginn an", spielt());
                tun(sel!(wiedergabe:));
                self.pruefe("Leertaste hält an", !spielt());
                tun(sel!(wiedergabe:));
                self.pruefe("und spielt weiter", spielt());
                *self.merk_titel.borrow_mut() = self.aktuell(app);
                tun(sel!(mixen:));
                self.pruefe("Jetzt mixen startet", mischt());
                pause = 1.5;
            }
            1 => {
                tun(sel!(abbrechen:));
                pause = 1.0;
            }
            2 => {
                self.pruefe(
                    "Abbrechen behält den Titel",
                    app.regie.borrow().mischung().is_none()
                        && self.aktuell(app) == *self.merk_titel.borrow(),
                );
                tun(sel!(mixen:));
                pause = app.regie.borrow().dauer_mix + 1.0;
            }
            3 => {
                self.pruefe(
                    "Übergang wechselt den Titel",
                    self.aktuell(app) != *self.merk_titel.borrow(),
                );
                *self.merk_titel.borrow_mut() = self.aktuell(app);
                tun(sel!(naechster:));
                pause = 2.0;
            }
            4 => {
                self.pruefe(
                    "Nächster Titel",
                    self.aktuell(app) != *self.merk_titel.borrow(),
                );
                // Nach vier Sekunden springt „zurück“ erst an den Anfang.
                if app.regie.borrow().position() > 4.0 {
                    tun(sel!(vorheriger:));
                }
                tun(sel!(vorheriger:));
                pause = 2.0;
            }
            5 => {
                self.pruefe(
                    "Vorheriger Titel",
                    self.aktuell(app) == *self.merk_titel.borrow(),
                );
                tun(sel!(lauter:));
                tun(sel!(leiser:));
                *self.merk_liste.borrow_mut() = app.regie.borrow().kommend().to_vec();
                app.suchen("Mehr davon, aber etwas schneller", true);
                pause = 0.8;
            }
            6 => {
                self.vorlesbar(app, "Wunsch");
                self.pruefe("Popover: Anders", ui.wunsch.druecken("Anders"));
                self.pruefe("Popover: Übernehmen", ui.wunsch.druecken("Übernehmen"));
                self.pruefe(
                    "Liste geändert",
                    app.regie.borrow().kommend() != *self.merk_liste.borrow(),
                );
                self.pruefe(
                    "Danach meint Cmd-Z die Liste, nicht das Suchfeld",
                    ui.fenster
                        .firstResponder()
                        .is_none_or(|r| r.downcast::<NSTextView>().is_err()),
                );
                pause = 0.8;
            }
            7 => {
                if let Some(um) = ui.fenster.undoManager() {
                    self.pruefe("Widerrufen möglich", um.canUndo());
                    um.undo();
                    self.pruefe(
                        "Widerrufen stellt die Liste her",
                        app.regie.borrow().kommend() == *self.merk_liste.borrow(),
                    );
                    um.redo();
                    self.pruefe(
                        "Wiederholen",
                        app.regie.borrow().kommend() != *self.merk_liste.borrow(),
                    );
                }
                let t = ui.inspektor.tabelle();
                t.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(2), false);
                let dritter = lieder().get(2).cloned();
                ui.inspektor.auf_zeile(|a, z| {
                    a.liste_aendern("Als Nächstes spielen", |r| r.verschieben(z, 0));
                });
                self.pruefe("Als Nächstes spielen", lieder().first() == dritter.as_ref());
                let vorher = lieder().len();
                t.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(0), false);
                tun(sel!(ausListe:));
                self.pruefe("Entfernen", lieder().len() + 1 == vorher);
            }
            8 => {
                let l = ui.seitenleiste.liste();
                let mut gesehen = Vec::new();
                for zeile in 0..l.numberOfRows() {
                    l.selectRowIndexes_byExtendingSelection(
                        &NSIndexSet::indexSetWithIndex(zeile as usize),
                        false,
                    );
                    gesehen.push(app.ansicht());
                }
                self.pruefe(
                    "Seitenleiste erreicht alle Ansichten",
                    [
                        Ansicht::Start,
                        Ansicht::Buehne,
                        Ansicht::Titel,
                        Ansicht::Alben,
                        Ansicht::Kuenstler,
                        Ansicht::Playlist("app:3".into()),
                    ]
                    .iter()
                    .all(|a| gesehen.contains(a)),
                );
                self.alle_vorlesbar(app, ui);
                tun(sel!(zeigeTitel:));
            }
            9 => {
                let t = ui.mediathek.titeltabelle();
                let nach_bpm = NSSortDescriptor::sortDescriptorWithKey_ascending(
                    Some(&NSString::from_str("bpm")),
                    true,
                );
                t.setSortDescriptors(&NSArray::from_retained_slice(&[nach_bpm]));
                let k = app.katalog();
                let z = ui.mediathek.zeilen();
                let bpm = |id: &Kennung| k.titel(id).and_then(|t| k.bpm(t)).unwrap_or(0.0);
                self.pruefe(
                    "Sortieren nach BPM",
                    z.len() == k.anzahl() && z.windows(2).all(|p| bpm(&p[0]) <= bpm(&p[1])),
                );
                // Auswahl und Rollposition müssen einen neuen Bestand überstehen.
                let wahl = z[40].clone();
                t.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(40), false);
                t.scrollRowToVisible(45);
                ui.fenster.layoutIfNeeded();
                let stand = ui.mediathek.rollstand(&Ansicht::Titel);
                app.katalog_setzen(std::sync::Arc::new(k.mit_favorit(&wahl, true)));
                self.pruefe(
                    "Auswahl bleibt nach neuem Bestand",
                    ui.mediathek.gewaehlte() == vec![wahl],
                );
                self.pruefe(
                    "Rollposition bleibt",
                    (ui.mediathek.rollstand(&Ansicht::Titel) - stand).abs() < 1.0 && stand > 0.0,
                );
            }
            10 => {
                app.suchen("Zitrone", false);
                self.pruefe(
                    "Suche zeigt Treffer beim Tippen",
                    app.ansicht() == Ansicht::Suche,
                );
                if let Some(z) = ui.seite.erste_titelzeile() {
                    ui.seite.zeile_oeffnen(z);
                }
                pause = 2.0;
            }
            11 => {
                self.pruefe(
                    "Treffer abspielen",
                    self.aktuell(app) == Some(beispiel::titel_id(1)),
                );
                app.suchen("", false);
                self.pruefe(
                    "Leeres Suchfeld führt zurück",
                    app.ansicht() == Ansicht::Titel,
                );
                let album = beispiel::album_id(2);
                app.zeigen(Ansicht::Album(album.clone()));
                let name = app
                    .katalog()
                    .album(&album)
                    .map(|a| album_titel(a).to_owned());
                self.pruefe(
                    "Albumseite",
                    name.is_some_and(|n| ui.fenster.title().to_string() == n),
                );
                if let Some(z) = ui.seite.erste_titelzeile() {
                    ui.seite.zeile_oeffnen(z);
                }
                pause = 2.0;
            }
            12 => {
                let k = app.katalog();
                let titel = k.kennungen(&k.titel_von_album(&beispiel::album_id(2)));
                self.pruefe(
                    "Album läuft ab dem gewählten Titel",
                    self.aktuell(app) == titel.first().cloned(),
                );
                self.pruefe("Rest des Albums folgt", lieder().starts_with(&titel[1..]));
                let name = k.album(&beispiel::album_id(2)).map(|a| a.kuenstler.clone());
                if let Some(n) = name {
                    app.zeigen(Ansicht::Interpret(n.clone()));
                    self.pruefe("Künstlerseite", ui.fenster.title().to_string() == n);
                }
                tun(sel!(zurueckSeite:));
                self.pruefe("Zurück", matches!(app.ansicht(), Ansicht::Album(_)));
                tun(sel!(vorSeite:));
                self.pruefe("Vorwärts", matches!(app.ansicht(), Ansicht::Interpret(_)));
                let playlist: Kennung = "app:1".into();
                let vorher = app.katalog().titel_von_playlist(&playlist).len();
                app.zur_playlist(&playlist, &[beispiel::titel_id(58)]);
                self.pruefe(
                    "Zu Playlist hinzufügen",
                    app.katalog().titel_von_playlist(&playlist).len() == vorher + 1,
                );
                app.aus_playlist(&playlist, &[beispiel::titel_id(58)]);
                self.pruefe(
                    "Aus Playlist entfernen",
                    app.katalog().titel_von_playlist(&playlist).len() == vorher,
                );
                let t = beispiel::titel_id(4);
                let war = app.katalog().titel(&t).is_some_and(|t| t.favorit);
                app.favorit_setzen(&t, !war);
                self.pruefe(
                    "Favorit umschalten",
                    app.katalog().titel(&t).is_some_and(|t| t.favorit != war),
                );
                app.infos_zeigen(&t);
                self.pruefe(
                    "Infos offen",
                    ui.infos.fenster().is_some_and(|f| f.isVisible()),
                );
                ui.infos.schliessen();
                app.spiele(&beispiel::titel_id(0));
                app.zeigen(Ansicht::Buehne);
                pause = 2.0;
            }
            13 => {
                // Auf der Bühne schaltet der Knopf den großen Songtext.
                tun(sel!(songtextZeigen:));
                self.pruefe("Großer Songtext offen", app.grosser_text.get());
                app.springen_zu(30.0);
                pause = 1.0;
            }
            14 => {
                // Ab 14 s alle 7,5 s eine Zeile: bei 30 s ist es die dritte.
                self.pruefe(
                    "Großer Text läuft mit",
                    ui.grosstext.lied.aktive_zeile() == Some(2),
                );
                self.pruefe("Zeile anklickbar", ui.grosstext.lied.zeile_klicken(4));
                self.pruefe(
                    "Klick springt dorthin",
                    (app.regie.borrow().position() - 44.0).abs() < 1.5,
                );
                tun(sel!(songtextZeigen:));
                self.pruefe("Zurück zur Bühne", !app.grosser_text.get());
                app.zeigen(Ansicht::Titel);
                tun(sel!(songtextZeigen:));
                self.pruefe("Songtext im Inspektor", ui.inspektor.zeigt_songtext());
                app.springen_zu(30.0);
                pause = 1.0;
            }
            15 => {
                self.pruefe(
                    "Text im Inspektor läuft mit",
                    ui.inspektor.liedansicht().aktive_zeile() == Some(2),
                );
                tun(sel!(songtextZeigen:));
                self.pruefe("Zurück zur Liste", !ui.inspektor.zeigt_songtext());

                app.zeigen(Ansicht::Start);
                self.pruefe("Startseite", ui.fenster.title().to_string() == "Start");
                self.pruefe("Startseite mit Kacheln", ui.start.elemente() >= 7);

                tun(sel!(zufall:));
                self.pruefe("Zufall an", app.regie.borrow().zufall());
                tun(sel!(zufall:));
                self.pruefe("Zufall aus", !app.regie.borrow().zufall());
                tun(sel!(wiederholen:));
                self.pruefe(
                    "Wiederholen: alle",
                    app.regie.borrow().wiederholen() == Wiederholen::Alle,
                );
                tun(sel!(wiederholen:));
                tun(sel!(wiederholen:));
                self.pruefe(
                    "Wiederholen: aus",
                    app.regie.borrow().wiederholen() == Wiederholen::Aus,
                );
                let herz = |app: &App| {
                    app.aktuell()
                        .and_then(|t| app.katalog().titel(&t.id).map(|t| t.favorit))
                };
                let war = herz(app);
                tun(sel!(favorit:));
                self.pruefe("Herz setzt den Favoriten", herz(app) != war);
                tun(sel!(favorit:));

                let timer = nsapp
                    .mainMenu()
                    .into_iter()
                    .flat_map(|m| m.itemArray().to_vec())
                    .filter_map(|p| p.submenu())
                    .find_map(|m| m.itemWithTitle(&NSString::from_str("Einschlaftimer")))
                    .and_then(|p| p.submenu());
                if let Some(t) = &timer {
                    t.performActionForItemAtIndex(1);
                }
                self.pruefe(
                    "Einschlaftimer aus dem Menü",
                    app.regie.borrow().einschlafen() == Some(Einschlafen::Minuten(30)),
                );
                app.einschlafen(None);

                let mixe = app.mixe.borrow().clone();
                println!("       {} Mixe", mixe.len());
                if let Some(m) = mixe.first() {
                    app.zeigen(Ansicht::Mix(m.schluessel.clone()));
                    self.pruefe("Mixseite", ui.fenster.title().to_string() == m.name);
                    if let Some(z) = ui.seite.erste_titelzeile() {
                        ui.seite.zeile_oeffnen(z);
                    }
                    *self.merk_titel.borrow_mut() = m.titel.first().map(|t| t.id.clone());
                }
                pause = 2.0;
            }
            16 => {
                if !app.mixe.borrow().is_empty() {
                    self.pruefe(
                        "Mix läuft ab dem gewählten Titel",
                        self.aktuell(app) == *self.merk_titel.borrow(),
                    );
                }
                app.spiele(&beispiel::titel_id(0));
                app.zeigen(Ansicht::Buehne);
                pause = 2.0;
            }
            17 => {
                let l = ui.seitenleiste.liste();
                self.pruefe("Seitenleiste hat Playlists", l.numberOfRows() >= 9);
                tun(sel!(seitenleiste:));
                tun(sel!(inspektor:));
                pause = 1.0;
            }
            18 => {
                self.pruefe("Seitenleiste ausgeblendet", ui.leisten_spalte.isCollapsed());
                tun(sel!(seitenleiste:));
                tun(sel!(inspektor:));
                tun(sel!(einstellungen:));
                pause = 1.0;
            }
            19 => {
                self.pruefe("Seitenleiste wieder da", !ui.leisten_spalte.isCollapsed());
                self.pruefe(
                    "Einstellungen offen",
                    ui.einstellungen.fenster().is_some_and(|f| f.isVisible()),
                );
                for reiter in 0..3 {
                    ui.einstellungen.reiter_waehlen(reiter);
                }
                ui.einstellungen.schliessen();
                self.pruefe("Bärenbild liegt an", ui.buehne.baer_bereit());
                let ok = Schluesselbund.ablegen("selbsttest", "probe").is_ok()
                    && Schluesselbund.holen("selbsttest") == Ok(Some("probe".into()))
                    && Schluesselbund.entfernen("selbsttest").is_ok()
                    && Schluesselbund.holen("selbsttest") == Ok(None);
                self.pruefe("Schlüsselbund: ablegen, lesen, entfernen", ok);
            }
            _ => return None,
        }
        Some(pause)
    }

    /// Echter Ton über das Standardgerät (vorher stumm stellen): spielen, mischen,
    /// ansagen, anhalten, springen. Ohne Testtitel „Takt …“ wird das übersprungen.
    fn ton(&self, app: &Rc<App>, i: usize) -> Option<f64> {
        let katalog = app.katalog();
        let takt: Vec<Kennung> = {
            let mut t: Vec<_> = katalog
                .bestand
                .titel
                .iter()
                .filter(|t| t.titel.starts_with("Takt "))
                .collect();
            t.sort_by(|a, b| a.titel.cmp(&b.titel));
            t.iter().map(|t| t.id.clone()).collect()
        };
        if takt.len() < 3 {
            println!("       Kein Testton im Ordner: Ton wird nicht geprüft.");
            self.schritt.set(18);
            app.quelle_entfernen(QuellenArt::Ordner);
            return Some(1.5);
        }
        let stand = || app.regie.borrow().stand();
        let melden = |was: &str| {
            let s = stand();
            let titel = app.aktuell().map(|t| t.titel.clone()).unwrap_or_default();
            println!(
                "       {was}: „{titel}“ bei {:.1}/{:.0} s, spielt {}, lädt {}, Tempo {:.3}, Meldung {:?}",
                s.position,
                s.dauer,
                s.spielt,
                s.laedt,
                s.tempo,
                app.regie.borrow().fehler
            );
        };
        let cpu = || {
            let (zeit, beginn) = self.messung.get().unwrap_or((0, Instant::now()));
            (prozessorzeit().saturating_sub(zeit)) as f64 / 1e4 / beginn.elapsed().as_secs_f64()
        };
        let messen = || self.messung.set(Some((prozessorzeit(), Instant::now())));
        let mut pause = 1.5;
        match i {
            0 => {
                app.vorgaben_aendern(|v| {
                    v.ansagen = true;
                    v.gerede = 1.0;
                    v.automatisch = true;
                    v.dauer_mix = 6.0;
                });
                println!(
                    "       Deutsche Stimmen: {}",
                    super::stimme::stimmen()
                        .iter()
                        .map(|s| s.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                app.zeigen(Ansicht::Buehne);
                app.spiele_reihe(&takt);
                pause = 6.0;
            }
            1 => {
                melden("Start");
                let s = stand();
                self.pruefe(
                    "Ton läuft über das Gerät",
                    s.spielt && !s.laedt && s.position > 2.0,
                );
                self.pruefe(
                    "Pegel kommt an",
                    app.regie.borrow().baender().iter().any(|&b| b > 0.05),
                );
                messen();
                pause = 8.0;
            }
            2 => {
                println!("       CPU beim Spielen: {:.0} %", cpu());
                let analysiert = app
                    .aktuell()
                    .and_then(|t| katalog.analyse(&t.id))
                    .map(|a| (a.bpm, a.tonart.map(|t| t.camelot())));
                println!("       Analyse des laufenden Titels: {analysiert:?}");
                self.pruefe(
                    "Analyse ohne Neustart da",
                    analysiert.is_some_and(|a| a.0 > 0.0),
                );
                *self.merk_titel.borrow_mut() = self.aktuell(app);
                app.mixen_oder_abbrechen();
                messen();
                pause = 3.0;
            }
            3 => {
                melden("Im Übergang");
                self.pruefe("Mischung läuft im Ton", stand().mischung.is_some());
                pause = 12.0;
            }
            4 => {
                println!("       CPU rund um den Übergang: {:.0} %", cpu());
                melden("Nach dem Übergang");
                self.pruefe(
                    "Übergang hat gewechselt",
                    self.aktuell(app) != *self.merk_titel.borrow()
                        && app.regie.borrow().mischung().is_none(),
                );
                *self.merk_titel.borrow_mut() = self.aktuell(app);
                // Kurz vor das Ende: die Ansage wird bestellt und in den Übergang gelegt.
                let dauer = stand().dauer;
                app.springen_zu((dauer - 36.0).max(0.0));
                self.gesprochen.set(false);
                self.merk_zahl.set(0);
                pause = 0.25;
            }
            5 => {
                self.gesprochen
                    .set(self.gesprochen.get() || app.regie.borrow().ansage_laeuft());
                let n = self.merk_zahl.get() + 1;
                self.merk_zahl.set(n);
                let gewechselt = self.aktuell(app) != *self.merk_titel.borrow();
                if !gewechselt && n < 160 {
                    // Noch einmal in diesen Schritt.
                    self.schritt.set(8 + i);
                    return Some(0.25);
                }
                melden("Mit Ansage");
                self.pruefe("Von selbst gemischt", gewechselt);
                self.pruefe("Ansage war zu hören", self.gesprochen.get());
                pause = 2.0;
            }
            6 => {
                app.umschalten();
                pause = 0.5;
            }
            7 => {
                self.merk_zeit.set(stand().position);
                // Länger als die Ruhezeit: das Gerät wird freigegeben.
                pause = 24.0;
            }
            8 => {
                melden("Angehalten");
                let sperren = std::process::Command::new("/usr/bin/pmset")
                    .args(["-g", "assertions"])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_default();
                let eigene: Vec<&str> = sperren
                    .lines()
                    .filter(|z| z.contains("djqwen") || z.contains("SpeakerDevice"))
                    .collect();
                println!("       Sperren während der langen Pause: {eigene:?}");
                self.pruefe(
                    "Angehalten darf der Mac schlafen",
                    !sperren.contains("djqwen-vorschau"),
                );
                self.pruefe(
                    "Pause hält die Stelle",
                    !stand().spielt && (stand().position - self.merk_zeit.get()).abs() < 0.2,
                );
                app.umschalten();
                app.springen_zu(20.0);
            }
            _ => {
                melden("Nach dem Sprung");
                let s = stand();
                self.pruefe("Springen", s.spielt && (20.5..25.0).contains(&s.position));
                app.sitzung_sichern();
                app.quelle_entfernen(QuellenArt::Ordner);
            }
        }
        Some(pause)
    }

    fn echt(&self, app: &Rc<App>, ui: &Ui, i: usize) -> Option<f64> {
        let Some(ordner) = app.optionen.testordner.clone() else {
            self.pruefe("--testordner fehlt", false);
            return None;
        };
        let erwartet = dateien(&ordner);
        let titel_mit = |wort: &str| {
            let k = app.katalog();
            k.suchen(wort).titel.first().map(|&s| k.titel_an(s).clone())
        };
        let mut pause = 0.5;
        match i {
            0 => {
                self.pruefe(
                    "Ohne Quelle steht die Verbinden-Seite da",
                    app.zeigt_verbinden(),
                );
                ui.verbinden.karte_waehlen(0);
                ui.verbinden.druecken_verbinden();
                self.pruefe(
                    "Fehlende Adresse wird gemeldet",
                    ui.verbinden.fehlertext().contains("Adresse"),
                );
                ui.verbinden.ausfuellen("127.0.0.1:1", "niemand", "falsch");
                ui.verbinden.druecken_verbinden();
                pause = 1.0;
            }
            1 => {
                let text = ui.verbinden.fehlertext();
                println!("       Meldung: {text}");
                self.pruefe(
                    "Unerreichbarer Server: Fehler am Feld",
                    !text.is_empty() && !text.contains("falsch"),
                );
                ui.verbinden.karte_waehlen(2);
                app.ordner_verbinden(&ordner);
                pause = 1.5;
            }
            2 => {
                let k = app.katalog();
                println!(
                    "       {} Titel, {} Alben",
                    k.anzahl(),
                    k.bestand.alben.len()
                );
                self.pruefe(
                    "Alle Dateien geladen",
                    k.anzahl() == erwartet && erwartet > 0,
                );
                self.pruefe("Verbinden-Seite ist weg", !app.zeigt_verbinden());
                app.zeigen(Ansicht::Start);
                self.pruefe("Startseite mit Alben", ui.start.elemente() >= 4);
                app.zeigen(Ansicht::Titel);
                self.pruefe("Titelliste", ui.mediathek.zeilen().len() == erwartet);
                if let Some(a) = titel_mit("Mit Text").and_then(|t| t.album_id.clone()) {
                    app.zeigen(Ansicht::Album(a));
                }
                pause = 2.0;
            }
            3 => {
                let album = titel_mit("Mit Text").and_then(|t| t.album_id.clone());
                self.pruefe(
                    "Cover aus dem Ordner",
                    album.is_some_and(|a| {
                        matches!(app.bilder.farben(&a), super::bilder::Farben::Bekannt(_))
                    }),
                );
                if let Some(t) = titel_mit("Mit Text") {
                    app.spiele(&t.id);
                }
                app.zeigen(Ansicht::Buehne);
                if ui.inspektor_spalte.isCollapsed() {
                    ui.inspektor_spalte.setCollapsed(false);
                }
                ui.inspektor.seite_waehlen(true);
                app.darstellen();
                pause = 2.5;
            }
            4 => {
                app.springen_zu(5.0);
                pause = 1.0;
            }
            5 => {
                self.pruefe(
                    "LRC-Datei läuft mit",
                    ui.inspektor.liedansicht().aktive_zeile() == Some(1),
                );
                if let Some(t) = titel_mit("Mit Text") {
                    app.favorit_setzen(&t.id, true);
                }
                pause = 1.0;
            }
            6 => {
                self.pruefe(
                    "Favorit gespeichert",
                    titel_mit("Mit Text").is_some_and(|t| t.favorit),
                );
                if let Some(t) = titel_mit("Mit Text") {
                    app.infos_zeigen(&t.id);
                    self.pruefe(
                        "Infos zum Titel",
                        ui.infos.fenster().is_some_and(|f| f.isVisible()),
                    );
                    println!("       {}", titelname(&t));
                }
                ui.infos.schliessen();
                self.merk_zahl.set(app.lage.eintraege.borrow().len());
                app.abgleichen(QuellenArt::Ordner);
                pause = 1.5;
            }
            7 => {
                self.pruefe(
                    "Neu abgleichen ohne Fehler",
                    app.lage
                        .eintraege
                        .borrow()
                        .iter()
                        .all(|e| e.fehler.is_empty() && e.letzter > 0)
                        && self.merk_zahl.get() == 1,
                );
                self.pruefe(
                    "Favorit übersteht den Abgleich",
                    titel_mit("Mit Text").is_some_and(|t| t.favorit),
                );
            }
            8..=17 => return self.ton(app, i - 8),
            18 => {
                self.pruefe("Entfernen leert den Bestand", app.katalog().ist_leer());
                self.pruefe(
                    "und zeigt wieder die Verbinden-Seite",
                    app.zeigt_verbinden(),
                );
                self.pruefe("Nichts läuft mehr", app.aktuell().is_none());
            }
            _ => return None,
        }
        Some(pause)
    }
}

//! `--schnappschuss <ordner>`: die eigenen Fenster in festen Zuständen als PNG ablegen.
//!
//! Aufgenommen wird nur, was zu dieser App gehört, samt Glas. Dafür ist keine
//! Bildschirmaufnahme-Freigabe nötig. Mit `--beispiel` entstehen die Seiten der
//! Oberfläche, mit `--daten` und `--testordner` die mit echter Musik.

use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use djqwen_app::logik::anschluss::{Geheimnisart, Quelleneintrag, jetzt};
use djqwen_app::logik::beispiel;
use djqwen_app::logik::navigation::Ansicht;
use djqwen_app::logik::regie::{Ereignis, Regie};
use djqwen_app::logik::spielwerk::Probelauf;
use djqwen_app::logik::takt::Clip;
use djqwen_modell::{Bibliothek, Kennung, QuellenArt};
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSBitmapImageFileType, NSBitmapImageRep, NSWindow,
};
use objc2_core_foundation::{CFRetained, CGRect};
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSDictionary, NSPoint, NSSize, NSString};

use super::app::{App, Ui};
use super::steuerung::Steuerung;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Zustand {
    Start,
    Mix,
    GrossText,
    GrossOhne,
    Server,
    Buehne,
    Mitte,
    Pause,
    /// Mischung bei so viel Prozent.
    Mischung(u8),
    Ansage,
    LangerTitel,
    Wunsch,
    Titel,
    Alben,
    Kuenstler,
    Album,
    Interpret,
    Playlist,
    Suche,
    TextMit,
    TextOhne,
    TextInstrumental,
    TextKeiner,
    Infos,
    Reiter(usize),
    // Mit echter Musik.
    Leer,
    Fehler,
    Laden,
    /// Eine echte Mischung, mitten drin aufgenommen.
    Live,
}

use Zustand::*;

const GROSS: (f64, f64) = (1280.0, 800.0);
const KLEIN: (f64, f64) = (900.0, 600.0);
const BREIT: (f64, f64) = (1460.0, 620.0);

/// Zustand, Name, Fenstergröße, dunkel.
type Aufnahme = (Zustand, &'static str, (f64, f64), bool);

const BEISPIELE: [Aufnahme; 53] = [
    (Start, "start", GROSS, false),
    (Start, "start", GROSS, true),
    (Start, "start", KLEIN, false),
    (Mix, "mixseite", GROSS, false),
    (GrossText, "grosstext", GROSS, false),
    (GrossText, "grosstext", GROSS, true),
    (GrossText, "grosstext", KLEIN, false),
    (GrossOhne, "grosstext-ohne-marken", GROSS, false),
    (Buehne, "buehne", GROSS, false),
    (Mitte, "uebergang", GROSS, false),
    (Wunsch, "wunsch", GROSS, false),
    (Titel, "titel", GROSS, false),
    (Alben, "alben", GROSS, false),
    (Kuenstler, "kuenstler", GROSS, false),
    (Album, "albumseite", GROSS, false),
    (Interpret, "kuenstlerseite", GROSS, false),
    (Playlist, "playlist", GROSS, false),
    (Suche, "suche", GROSS, false),
    (TextMit, "songtext", GROSS, false),
    (TextOhne, "songtext-ohne-marken", GROSS, false),
    (TextInstrumental, "songtext-instrumental", GROSS, false),
    (TextKeiner, "songtext-keiner", GROSS, false),
    (Infos, "infos", GROSS, false),
    (Reiter(0), "einstellungen-musik", GROSS, false),
    (Reiter(1), "einstellungen-dj", GROSS, false),
    (Reiter(2), "einstellungen-extras", GROSS, false),
    (Buehne, "buehne", GROSS, true),
    (Titel, "titel", GROSS, true),
    (Album, "albumseite", GROSS, true),
    (TextMit, "songtext", GROSS, true),
    (Suche, "suche", GROSS, true),
    (Reiter(1), "einstellungen-dj", GROSS, true),
    (Buehne, "buehne", KLEIN, false),
    (Mitte, "uebergang", KLEIN, true),
    (Titel, "titel", KLEIN, false),
    (Alben, "alben", KLEIN, false),
    (Album, "albumseite", KLEIN, false),
    (Interpret, "kuenstlerseite", KLEIN, true),
    (TextMit, "songtext", KLEIN, false),
    (Wunsch, "wunsch", KLEIN, true),
    (Infos, "infos", KLEIN, true),
    (Buehne, "buehne", KLEIN, true),
    (Buehne, "buehne-breit", BREIT, false),
    (Buehne, "buehne-breit", BREIT, true),
    (Pause, "buehne-pause", GROSS, false),
    (Pause, "buehne-pause", KLEIN, true),
    (Mischung(30), "buehne-mix30", GROSS, false),
    (Mischung(70), "buehne-mix70", GROSS, true),
    (Mischung(30), "buehne-mix30", BREIT, false),
    (Ansage, "buehne-ansage", GROSS, false),
    (LangerTitel, "buehne-langer-titel", GROSS, false),
    (LangerTitel, "buehne-langer-titel", KLEIN, true),
    (LangerTitel, "buehne-langer-titel", BREIT, false),
];

const ECHT: [Aufnahme; 18] = [
    (Leer, "verbinden", GROSS, false),
    (Leer, "verbinden", KLEIN, true),
    (Fehler, "verbinden-fehler", GROSS, false),
    (Laden, "echt-titel", GROSS, false),
    (Start, "echt-start", GROSS, false),
    (Start, "echt-start", KLEIN, true),
    (GrossText, "echt-grosstext", GROSS, false),
    (Alben, "echt-alben", GROSS, false),
    (Album, "echt-albumseite", GROSS, false),
    (Interpret, "echt-kuenstlerseite", GROSS, false),
    (Buehne, "echt-buehne", GROSS, false),
    (Buehne, "echt-buehne", KLEIN, true),
    (TextMit, "echt-songtext", GROSS, true),
    (Infos, "echt-infos", GROSS, false),
    (Reiter(0), "echt-einstellungen-musik", GROSS, false),
    (Kuenstler, "echt-kuenstler", KLEIN, false),
    (Leer, "verbinden-mit-musik", GROSS, true),
    // Zuletzt: setzt eine erfundene Server-Quelle ein.
    (Server, "einstellungen-server", GROSS, false),
];

/// Die Seiten nach einer Serverprobe, mit der echten Musik.
const PROBE: [Aufnahme; 17] = [
    (Start, "probe-start", GROSS, false),
    (Alben, "probe-alben", GROSS, false),
    (Album, "probe-albumseite", GROSS, false),
    (Kuenstler, "probe-kuenstler", GROSS, false),
    (Interpret, "probe-kuenstlerseite", GROSS, false),
    (Titel, "probe-titel", GROSS, false),
    (Buehne, "probe-jetzt-laeuft", GROSS, false),
    (Buehne, "probe-jetzt-laeuft", GROSS, true),
    (Live, "probe-mischung", GROSS, true),
    (GrossText, "probe-grosstext", GROSS, true),
    (TextMit, "probe-songtext", GROSS, false),
    (Infos, "probe-infos", GROSS, false),
    (Reiter(0), "probe-einstellungen-musik", GROSS, false),
    (Start, "probe-start", KLEIN, false),
    (Alben, "probe-alben", KLEIN, true),
    (Buehne, "probe-jetzt-laeuft", KLEIN, false),
    (Album, "probe-albumseite", KLEIN, false),
];

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFArrayCreate(
        alloc: *const c_void,
        werte: *const *const c_void,
        anzahl: isize,
        rueckrufe: *const c_void,
    ) -> *const c_void;
    fn CFRelease(o: *const c_void);
}

unsafe extern "C" {
    fn dlsym(handle: *mut c_void, name: *const u8) -> *mut c_void;
}

type Aufnehmen = unsafe extern "C" fn(CGRect, *const c_void, u32) -> *mut CGImage;

/// Die Fenster mit diesen Nummern zusammen abbilden.
fn fensterbild(nummern: &[u32]) -> Option<CFRetained<CGImage>> {
    // Im SDK nicht mehr angeboten, zur Laufzeit aber vorhanden; für eigene Fenster erlaubt.
    // SAFETY: RTLD_DEFAULT (-2) mit nullterminiertem Namen.
    let adresse = unsafe {
        dlsym(
            -2isize as *mut c_void,
            c"CGWindowListCreateImageFromArray".as_ptr().cast(),
        )
    };
    if adresse.is_null() {
        return None;
    }
    // SAFETY: die Signatur entspricht der dokumentierten C-Funktion.
    let aufnehmen: Aufnehmen = unsafe { std::mem::transmute::<*mut c_void, Aufnehmen>(adresse) };
    let werte: Vec<*const c_void> = nummern
        .iter()
        .map(|&n| n as usize as *const c_void)
        .collect();
    // SAFETY: Feld aus Fensternummern ohne Rückrufe, wie von der Funktion verlangt.
    unsafe {
        let feld = CFArrayCreate(
            std::ptr::null(),
            werte.as_ptr(),
            werte.len() as isize,
            std::ptr::null(),
        );
        // CGRectNull, Rahmen und Schatten weglassen (1), beste Auflösung (8).
        let null = CGRect::new(
            NSPoint::new(f64::INFINITY, f64::INFINITY),
            NSSize::new(0.0, 0.0),
        );
        let bild = aufnehmen(null, feld, 1 | 8);
        CFRelease(feld);
        std::ptr::NonNull::new(bild).map(|p| CFRetained::from_raw(p))
    }
}

fn speichern(bild: &CGImage, pfad: &Path) -> bool {
    let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), bild);
    // SAFETY: leeres Eigenschaftenverzeichnis ist erlaubt.
    let daten = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    };
    daten.is_some_and(|d| {
        d.writeToFile_atomically(&NSString::from_str(&pfad.to_string_lossy()), true)
    })
}

pub struct Schnappschuss {
    ordner: PathBuf,
    /// Mit `DJQ_NUR` nur Aufnahmen, deren Name das enthält.
    nur: String,
    /// Nach der Serverprobe: ein Titel mit Songtext, falls es einen gab.
    probe: Option<Option<Kennung>>,
    schritt: Cell<usize>,
    /// 0 = einstellen, sonst so oft schon gewartet.
    phase: Cell<usize>,
    fehler: Cell<usize>,
}

impl Schnappschuss {
    pub fn neu(ordner: PathBuf) -> Self {
        if let Err(e) = std::fs::create_dir_all(&ordner) {
            eprintln!("Schnappschuss-Ordner: {e}");
        }
        Self {
            ordner,
            nur: std::env::var("DJQ_NUR").unwrap_or_default(),
            probe: None,
            schritt: Cell::new(0),
            phase: Cell::new(0),
            fehler: Cell::new(0),
        }
    }

    pub fn probe(ordner: PathBuf, mit_text: Option<Kennung>) -> Self {
        Self {
            probe: Some(mit_text),
            ..Self::neu(ordner)
        }
    }

    fn liste(&self, app: &App) -> &'static [Aufnahme] {
        if self.probe.is_some() {
            &PROBE
        } else if app.optionen.beispiel {
            &BEISPIELE
        } else {
            &ECHT
        }
    }

    /// Abwechselnd einen Zustand einstellen und, sobald alles geladen ist, aufnehmen.
    pub fn weiter(&self, app: &Rc<App>, steuerung: &Steuerung) {
        let Some(ui) = app.ui() else { return };
        let liste = self.liste(app);
        while liste
            .get(self.schritt.get())
            .is_some_and(|a| !a.1.contains(&self.nur))
        {
            self.schritt.set(self.schritt.get() + 1);
        }
        let Some(&(zustand, name, groesse, dunkel)) = liste.get(self.schritt.get()) else {
            println!(
                "Schnappschüsse fertig: {} Fehler, Ordner {}",
                self.fehler.get(),
                self.ordner.display()
            );
            if self.probe.is_some() {
                println!(
                    "Fehler: {}",
                    self.fehler.get() + super::serverprobe::fehlerzahl()
                );
            }
            NSApplication::sharedApplication(app.mtm).terminate(None);
            return;
        };
        let phase = self.phase.get();
        if phase == 0 {
            self.einstellen(app, ui, dunkel, groesse, zustand);
            self.phase.set(1);
            steuerung.spaeter(1.0);
            return;
        }
        // Echte Musik: die Mischung erst in der Mitte aufnehmen, sonst erst danach.
        let mischung = app.regie.borrow().stand().mischung;
        let unreif = match zustand {
            Live => mischung.is_none_or(|m| m < 0.4),
            _ => self.probe.is_some() && mischung.is_some(),
        };
        if unreif && phase < 80 {
            self.phase.set(phase + 1);
            steuerung.spaeter(0.25);
            return;
        }
        if unreif && zustand == Live {
            println!("FEHLER Keine Mischung für die Aufnahme.");
            self.fehler.set(self.fehler.get() + 1);
        }
        let wartet = app.lage.beschaeftigt()
            || app.cover_offen() > 0
            || !app.lieder_unterwegs.borrow().is_empty();
        if wartet && phase < 40 {
            self.phase.set(phase + 1);
            steuerung.spaeter(0.25);
            return;
        }
        // Noch einmal zeichnen, damit auch das entpackte Bärenbild steht.
        app.darstellen();
        ui.fenster.displayIfNeeded();
        objc2_quartz_core::CATransaction::flush();
        let fenster: Vec<Retained<NSWindow>> = match zustand {
            Reiter(_) | Server => ui.einstellungen.fenster().into_iter().collect(),
            Infos => ui.infos.fenster().into_iter().collect(),
            _ => ui
                .wunsch
                .fenster()
                .into_iter()
                .chain([ui.fenster.clone()])
                .collect(),
        };
        for f in &fenster {
            f.displayIfNeeded();
        }
        let nummern: Vec<u32> = fenster.iter().map(|f| f.windowNumber() as u32).collect();
        let datei = self.ordner.join(format!(
            "{name}-{}-{}x{}.png",
            if dunkel { "dunkel" } else { "hell" },
            groesse.0 as u32,
            groesse.1 as u32
        ));
        let gelungen = !nummern.is_empty()
            && fensterbild(&nummern).is_some_and(|bild| speichern(&bild, &datei));
        println!(
            "{}: {}",
            datei.display(),
            if gelungen { "ok" } else { "FEHLER" }
        );
        if !gelungen {
            self.fehler.set(self.fehler.get() + 1);
        }
        self.schritt.set(self.schritt.get() + 1);
        self.phase.set(0);
        steuerung.spaeter(0.1);
    }

    fn einstellen(
        &self,
        app: &Rc<App>,
        ui: &Ui,
        dunkel: bool,
        (b, h): (f64, f64),
        zustand: Zustand,
    ) {
        ui.wunsch.schliessen();
        ui.wunsch.festhalten();
        ui.infos.schliessen();
        ui.einstellungen.schliessen();
        // SAFETY: Systemkonstanten.
        let art = unsafe {
            if dunkel {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            }
        };
        let art = NSAppearance::appearanceNamed(art);
        NSApplication::sharedApplication(app.mtm).setAppearance(art.as_deref());
        ui.fenster.setAppearance(art.as_deref());
        let alt = ui.fenster.frame();
        let mut neu = alt;
        neu.size = NSSize::new(b, h);
        neu.origin.y += alt.size.height - h;
        ui.fenster.setFrame_display(neu, true);
        ui.fenster.center();
        let text = matches!(zustand, TextMit | TextOhne | TextInstrumental | TextKeiner);
        ui.inspektor_spalte.setCollapsed(b < 1080.0 && !text);
        ui.leisten_spalte.setCollapsed(false);
        ui.inspektor.seite_waehlen(text);
        if let Some(s) = ui.suche.borrow().as_ref() {
            s.searchField().setStringValue(&NSString::from_str(""));
        }

        // Jeder Beispielzustand beginnt an derselben Stelle.
        if app.optionen.beispiel {
            let werk = Probelauf::zum_zeigen(zustand == Ansage);
            let mut r = Regie::beispiel(app.katalog(), Box::new(werk));
            let nummer = match zustand {
                TextOhne | GrossOhne => Some(beispiel::TEXT_OHNE_MARKEN),
                TextInstrumental => Some(beispiel::TEXT_INSTRUMENTAL),
                TextKeiner => Some(beispiel::TEXT_FEHLT),
                // „Abendbrot bei offenem Fenster“
                LangerTitel => Some(14),
                _ => None,
            };
            r.umschalten();
            if let Some(n) = nummer {
                r.spiele(&beispiel::titel_id(n));
                for _ in 0..100 {
                    r.vorruecken(0.03);
                }
            }
            r.springen(if matches!(zustand, TextMit | GrossText) {
                53.0
            } else {
                64.0
            });
            r.takt.stellen(Clip::Groove, 0.5);
            if zustand == Mitte {
                r.mixen();
                for _ in 0..100 {
                    r.vorruecken(0.03);
                }
                r.takt.stellen(Clip::Mix, 2.5);
            }
            if let Mischung(prozent) = zustand {
                // Ohne Bildtakt steht sie beim Warten aufs Bild. Kurz genug, dass beide
                // Titel noch nicht zu Ende sind: dahinter gäbe es keine Welle.
                r.dauer_mix = 20.0;
                r.mixen();
                for _ in 0..u32::from(prozent) * 2 {
                    r.vorruecken(0.1);
                }
            }
            if zustand == Pause {
                r.umschalten();
            }
            *app.regie.borrow_mut() = r;
        }
        app.grosser_text
            .set(matches!(zustand, GrossText | GrossOhne));
        ui.grosstext.lied.vergessen();
        ui.buehne.baer_vergessen();
        app.nach(Ereignis::ALLES);
        ui.start.bestand_neu();

        let katalog = app.katalog();
        // Bei echter Musik: der Titel mit Text, sonst der erste.
        let mit_text = match &self.probe {
            Some(id) => id
                .as_ref()
                .and_then(|i| katalog.titel(i))
                .or_else(|| katalog.bestand.titel.first())
                .cloned(),
            None => katalog
                .suchen("Mit Text")
                .titel
                .first()
                .map(|&s| katalog.titel_an(s).clone()),
        };
        let album: Option<Kennung> = if app.optionen.beispiel {
            Some(beispiel::album_id(2))
        } else {
            mit_text.as_ref().and_then(|t| t.album_id.clone())
        };
        let interpret = album
            .as_deref()
            .and_then(|a| katalog.album(a))
            .map(|a| a.kuenstler.clone());
        let ansicht = match zustand {
            Titel | Laden => Ansicht::Titel,
            Alben => Ansicht::Alben,
            Kuenstler => Ansicht::Kuenstler,
            Album => album.clone().map_or(Ansicht::Alben, Ansicht::Album),
            Interpret => interpret.map_or(Ansicht::Kuenstler, Ansicht::Interpret),
            Playlist => Ansicht::Playlist("app:1".into()),
            Start => Ansicht::Start,
            Mix => app
                .mixe
                .borrow()
                .first()
                .map_or(Ansicht::Start, |m| Ansicht::Mix(m.schluessel.clone())),
            _ => Ansicht::Buehne,
        };
        app.verbinden_offen.set(false);
        app.zeigen(ansicht);
        ui.fenster.layoutIfNeeded();
        app.inhalt_ordnen();
        match zustand {
            Wunsch => app.suchen("Mehr davon, aber etwas schneller", true),
            Suche => {
                let wort = "an";
                if let Some(s) = ui.suche.borrow().as_ref() {
                    s.searchField().setStringValue(&NSString::from_str(wort));
                }
                app.suchen(wort, false);
            }
            Infos => {
                let id = if app.optionen.beispiel {
                    Some(beispiel::titel_id(4))
                } else {
                    mit_text.map(|t| t.id.clone())
                };
                if let Some(id) = id {
                    app.infos_zeigen(&id);
                }
            }
            Reiter(n) => {
                ui.einstellungen.oeffnen();
                if let Some(f) = ui.einstellungen.fenster() {
                    f.setAppearance(art.as_deref());
                }
                ui.einstellungen.reiter_waehlen(n);
            }
            Leer => {
                app.verbinden_offen.set(true);
                ui.verbinden.karte_waehlen(0);
                app.anzeigen(0.0);
            }
            Fehler => {
                app.verbinden_offen.set(true);
                app.anzeigen(0.0);
                ui.verbinden.ausfuellen("127.0.0.1:1", "maria", "geheim");
                ui.verbinden.druecken_verbinden();
            }
            Laden => {
                if let Some(o) = app.optionen.testordner.clone() {
                    app.ordner_verbinden(&o);
                }
            }
            Buehne | GrossText if !app.optionen.beispiel => {
                if let Some(t) = mit_text {
                    app.spiele(&t.id);
                    // Den kurzen Übergang zu Ende laufen lassen.
                    for _ in 0..100 {
                        app.regie.borrow_mut().vorruecken(0.05);
                    }
                    app.springen_zu(10.0);
                }
            }
            Server => {
                *app.lage.eintraege.borrow_mut() = vec![Quelleneintrag {
                    art: QuellenArt::Jellyfin,
                    adresse: "https://musik.example.org".into(),
                    benutzer: "maria".into(),
                    geheimnis: Geheimnisart::Schluessel,
                    zuhause: "http://192.168.1.10:8096".into(),
                    server: String::new(),
                    letzter: jetzt(),
                    fehler: String::new(),
                }];
                let bibliothek = |id: &str, name: &str, anzahl| Bibliothek {
                    id: id.into(),
                    name: name.into(),
                    anzahl,
                    vorschlag: id == "m",
                };
                app.lage.bibliotheken.borrow_mut().insert(
                    QuellenArt::Jellyfin,
                    (
                        vec![
                            bibliothek("m", "Musik", 12_480),
                            bibliothek("h", "Hörbücher", 3_211),
                        ],
                        vec!["m".into()],
                    ),
                );
                ui.einstellungen.oeffnen();
                if let Some(f) = ui.einstellungen.fenster() {
                    f.setAppearance(art.as_deref());
                }
                ui.einstellungen.reiter_waehlen(0);
                ui.einstellungen.auffrischen();
            }
            TextMit if !app.optionen.beispiel => {
                app.springen_zu(30.0);
            }
            Live => {
                app.regie.borrow_mut().dauer_mix = 16.0;
                app.mixen_oder_abbrechen();
            }
            _ => {}
        }
        app.darstellen();
    }
}
